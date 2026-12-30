use regex::Regex;
use serde_json::json;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::models::{LayerFacts, Location, OutlineItem};
use crate::parsers::common::SymbolQuery;

fn go_comment() -> &'static str {
    r"//[^\n]*|/\*[\s\S]*?(?:\*/|\z)"
}

fn go_string() -> &'static str {
    r#"(?:"(?:\\[^\n]|[^"\\\n])*"|`[^`]*`)"#
}

fn go_rune() -> &'static str {
    r"'(?:\\[^\n]|[^'\\\n])*'"
}

fn noncode_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(&format!("{}|{}|{}", go_comment(), go_string(), go_rune())).unwrap())
}

fn token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(
            r"(?P<comment>{})|{}|{}|[^\W\d]\w*|:=|\S",
            go_comment(),
            go_string(),
            go_rune()
        ))
        .unwrap()
    })
}

fn is_comment_token(text: &str) -> bool {
    text.starts_with("//") || text.starts_with("/*")
}

fn ident_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[^\W\d]\w*$").unwrap())
}

fn go_escape_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\\([abfnrtv\\"']|[0-7]{3}|x[0-9a-fA-F]{2}|u[0-9a-fA-F]{4}|U[0-9a-fA-F]{8})"#).unwrap())
}

fn version_suffix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^v[0-9]+$").unwrap())
}

const NON_CALLS: &[&str] = &["if", "for", "switch", "select", "func", "return", "range", "go", "defer", "type"];

pub fn is_go_identifier(word: &str) -> bool {
    ident_re().is_match(word)
}

pub fn mask_go_comments_and_strings(lines: &[String]) -> Vec<String> {
    if lines.is_empty() {
        return Vec::new();
    }
    let joined = lines.join("\n");
    let masked = noncode_re().replace_all(&joined, |caps: &regex::Captures| {
        caps[0].chars().map(|ch| if ch == '\n' { '\n' } else { ' ' }).collect::<String>()
    });
    masked.split('\n').map(|s| s.to_string()).collect()
}

#[derive(Clone, Debug)]
pub struct GoToken {
    pub text: String,
    pub line: usize,
}

impl GoToken {
    pub fn string(&self) -> Option<String> {
        self.string_value().map(Cow::into_owned)
    }

    pub(crate) fn string_value(&self) -> Option<Cow<'_, str>> {
        let text = self.text.as_str();
        if text.len() < 2 {
            return None;
        }
        if text.starts_with('`') {
            let raw = &text[1..text.len() - 1];
            return Some(if raw.contains('\r') {
                Cow::Owned(raw.replace('\r', ""))
            } else {
                Cow::Borrowed(raw)
            });
        }
        if text.starts_with('"') {
            let inner = &text[1..text.len() - 1];
            if !inner.contains('\\') {
                return Some(Cow::Borrowed(inner));
            }
            return Some(go_escape_re().replace_all(inner, |caps: &regex::Captures| {
                decode_escape(caps.get(0).unwrap().as_str(), &caps[1])
            }));
        }
        None
    }
}

fn decode_escape(full: &str, value: &str) -> String {
    let simple = match value {
        "a" => Some('\u{0007}'),
        "b" => Some('\u{0008}'),
        "f" => Some('\u{000c}'),
        "n" => Some('\n'),
        "r" => Some('\r'),
        "t" => Some('\t'),
        "v" => Some('\u{000b}'),
        "\\" => Some('\\'),
        "\"" => Some('"'),
        "'" => Some('\''),
        _ => None,
    };
    if let Some(ch) = simple {
        return ch.to_string();
    }
    let number = if value.as_bytes().first().is_some_and(|b| b.is_ascii_digit()) {
        u32::from_str_radix(value, 8).unwrap_or(u32::MAX)
    } else {
        u32::from_str_radix(&value[1..], 16).unwrap_or(u32::MAX)
    };
    match char::from_u32(number) {
        Some(ch) if !(0xD800..=0xDFFF).contains(&number) => ch.to_string(),
        _ => full.to_string(),
    }
}

#[derive(Clone, Debug)]
pub struct GoImport {
    pub alias: String,
    pub path: String,
    pub line: usize,
    pub explicit_alias: bool,
}

#[derive(Clone, Debug)]
pub struct GoDeclaration {
    pub kind: String,
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub name_index: usize,
}

#[derive(Clone, Debug, Default)]
pub struct GoSource {
    pub tokens: Vec<GoToken>,
    pub closes: HashMap<usize, usize>,
    pub imports: Vec<GoImport>,
}

impl GoSource {
    pub(crate) fn token_offsets(source: &str) -> impl Iterator<Item = usize> + '_ {
        token_re()
            .find_iter(source)
            .filter(|token| !is_comment_token(token.as_str()))
            .map(|token| token.start())
    }

    pub fn new(source: &str) -> Self {
        let mut tokens = Vec::new();
        let mut closes = HashMap::new();
        let mut stack: Vec<(char, usize)> = Vec::new();
        let mut line = 1usize;
        let mut offset = 0usize;
        for mat in token_re().find_iter(source) {
            let start = mat.start();
            line += source[offset..start].bytes().filter(|b| *b == b'\n').count();
            offset = start;
            let value = mat.as_str();
            if is_comment_token(value) {
                continue;
            }
            let index = tokens.len();
            tokens.push(GoToken { text: value.to_string(), line });
            match value {
                "(" => stack.push((')', index)),
                "[" => stack.push((']', index)),
                "{" => stack.push(('}', index)),
                other => {
                    if let Some((closer, open_idx)) = stack.last().copied()
                        && other.len() == 1 && other.starts_with(closer) {
                            stack.pop();
                            closes.insert(open_idx, index);
                        }
                }
            }
        }
        let mut go = Self { tokens, closes, imports: Vec::new() };
        go.imports = go.collect_imports();
        go
    }

    pub fn text(&self, index: usize) -> &str {
        self.tokens.get(index).map(|t| t.text.as_str()).unwrap_or("")
    }

    pub fn text_before(&self, index: usize, n: usize) -> &str {
        if index < n { "" } else { self.text(index - n) }
    }

    pub fn words(&self, start: usize, end: usize) -> Vec<&str> {
        self.tokens.get(start..end.min(self.tokens.len())).unwrap_or(&[]).iter().map(|t| t.text.as_str()).collect()
    }

    pub fn string(&self, start: usize, end: usize) -> Option<String> {
        if start + 1 == end { self.tokens.get(start).and_then(GoToken::string) } else { None }
    }

    pub fn parts(&self, opening: usize) -> Vec<(usize, usize)> {
        let end = *self.closes.get(&opening).unwrap_or(&opening);
        let mut parts = Vec::new();
        let mut start = opening + 1;
        let mut index = opening + 1;
        while index < end {
            if self.text(index) == "," {
                if start < index {
                    parts.push((start, index));
                }
                start = index + 1;
            }
            index = self.closes.get(&index).copied().unwrap_or(index) + 1;
        }
        if start < end {
            parts.push((start, end));
        }
        parts
    }

    fn collect_imports(&self) -> Vec<GoImport> {
        let mut imports = Vec::new();
        let mut depth = 0usize;
        for i in 0..self.tokens.len() {
            let tok = self.tokens[i].text.as_str();
            if tok == "{" {
                depth += 1;
                continue;
            }
            if tok == "}" {
                depth = depth.saturating_sub(1);
                continue;
            }
            if depth == 0 && matches!(tok, "func" | "type" | "var" | "const") {
                break;
            }
            if tok != "import" {
                continue;
            }
            let grouped = self.text(i + 1) == "(";
            let start = i + if grouped { 2 } else { 1 };
            let end = if grouped {
                *self.closes.get(&(i + 1)).unwrap_or(&start)
            } else {
                (start + 2).min(self.tokens.len())
            };
            let mut alias = String::new();
            for item in self.tokens.get(start..end).unwrap_or(&[]) {
                if let Some(path) = item.string() {
                    let mut default = path.rsplit('/').next().unwrap_or(&path).to_string();
                    if version_suffix_re().is_match(&default) && path.contains('/') {
                        default = path.rsplit('/').nth(1).unwrap_or(&default).to_string();
                    }
                    imports.push(GoImport {
                        alias: if alias.is_empty() { default } else { alias.clone() },
                        path,
                        line: item.line,
                        explicit_alias: !alias.is_empty(),
                    });
                    alias.clear();
                    if !grouped {
                        break;
                    }
                } else {
                    alias = if item.text != ";" { item.text.clone() } else { String::new() };
                }
            }
        }
        imports
    }

    pub fn function_body(&self, parameters: usize) -> Option<usize> {
        let close = *self.closes.get(&parameters)?;
        let mut index = close + 1;
        if index >= self.tokens.len() || self.tokens[index].line != self.tokens[close].line {
            return None;
        }
        if self.text(index) != "{" {
            index = self.type_end(index);
        }
        if self.text(index) == "{"
            && self.closes.contains_key(&index)
            && index > 0
            && self.tokens[index].line == self.tokens[index - 1].line
        {
            Some(index)
        } else {
            None
        }
    }

    fn type_end(&self, start: usize) -> usize {
        let mut index = start;
        loop {
            let word = self.text(index);
            if word == "(" {
                return self.closes.get(&index).copied().unwrap_or(index) + 1;
            }
            if (word == "struct" || word == "interface") && self.text(index + 1) == "{" {
                return self.closes.get(&(index + 1)).copied().unwrap_or(index + 1) + 1;
            }
            if word == "[" || (word == "map" && self.text(index + 1) == "[") {
                let opening = index + usize::from(word == "map");
                index = self.closes.get(&opening).copied().unwrap_or(opening) + 1;
            } else if word == "*" || word == "chan" || self.words(index, index + 2) == ["<", "-"] {
                index += if word == "<" { 2 } else { 1 };
            } else if word == "func" && self.text(index + 1) == "(" && self.closes.contains_key(&(index + 1)) {
                index = self.closes[&(index + 1)] + 1;
                if matches!(self.text(index), "{" | ")" | ";" | "," | "") {
                    return index;
                }
            } else if is_go_identifier(word) && !matches!(word, "func" | "type" | "var" | "const" | "import") {
                index += 1;
                if self.text(index) == "." && is_go_identifier(self.text(index + 1)) {
                    index += 2;
                }
                if self.text(index) == "[" {
                    index = self.closes.get(&index).copied().unwrap_or(index) + 1;
                }
                return index;
            } else {
                return index;
            }
        }
    }

    pub fn declarations(&self) -> Vec<GoDeclaration> {
        let mut out = Vec::new();
        let mut i = 0usize;
        while i < self.tokens.len() {
            let word = self.text(i);
            if word == "func" {
                let mut index = i + 1;
                let mut receiver = String::new();
                if self.text(index) == "(" && self.closes.contains_key(&index) {
                    let close = self.closes[&index];
                    receiver = receiver_type(self, index + 1, close);
                    index = close + 1;
                }
                let name = self.text(index);
                if !is_go_identifier(name) {
                    i += 1;
                    continue;
                }
                let mut parameters = index + 1;
                if self.text(parameters) == "[" {
                    parameters = self.closes.get(&parameters).copied().unwrap_or(parameters) + 1;
                }
                if self.text(parameters) == "(" && self.closes.contains_key(&parameters) {
                    let body = self.function_body(parameters);
                    let end = if let Some(body) = body { self.closes[&body] } else { self.closes[&parameters] };
                    out.push(GoDeclaration {
                        kind: if receiver.is_empty() { "fn".into() } else { "method".into() },
                        name: if receiver.is_empty() { name.to_string() } else { format!("{receiver}.{name}") },
                        start: i,
                        end,
                        name_index: index,
                    });
                    i = end + 1;
                    continue;
                }
            } else if word == "type" {
                let mut index = i + 1;
                if self.text(index) == "(" {
                    let end = self.closes.get(&index).copied().unwrap_or(index);
                    index += 1;
                    while index < end {
                        if self.text(index) == ";" {
                            index += 1;
                            continue;
                        }
                        if let Some(item) = self.type_decl(index, index, end) {
                            index = item.end + 1;
                            out.push(item);
                        } else {
                            index += 1;
                        }
                    }
                    i = end + 1;
                    continue;
                }
                if let Some(item) = self.type_decl(i, index, self.tokens.len()) {
                    i = item.end + 1;
                    out.push(item);
                    continue;
                }
            }
            i = self.closes.get(&i).copied().unwrap_or(i) + 1;
        }
        out
    }

    fn type_decl(&self, start: usize, name_index: usize, stop: usize) -> Option<GoDeclaration> {
        let name = self.text(name_index);
        if !is_go_identifier(name) {
            return None;
        }
        let mut index = name_index + 1;
        if self.text(index) == "[" {
            index = self.closes.get(&index).copied().unwrap_or(index) + 1;
        }
        let kind = self.text(index);
        if (kind == "struct" || kind == "interface") && self.text(index + 1) == "{" {
            return Some(GoDeclaration {
                kind: kind.to_string(),
                name: name.to_string(),
                start,
                end: self.closes.get(&(index + 1)).copied().unwrap_or(index + 1),
                name_index,
            });
        }
        let mut end = name_index;
        while end + 1 < stop
            && self.tokens.get(end + 1).map(|t| t.line) == self.tokens.get(name_index).map(|t| t.line)
            && self.text(end + 1) != ";"
        {
            end = self.closes.get(&(end + 1)).copied().unwrap_or(end + 1);
        }
        Some(GoDeclaration {
            kind: "type".into(),
            name: name.to_string(),
            start,
            end,
            name_index,
        })
    }
}

fn receiver_type(go: &GoSource, start: usize, end: usize) -> String {
    let mut name = String::new();
    let mut index = start;
    while index < end {
        let word = go.text(index);
        if is_go_identifier(word) {
            name = word.to_string();
        }
        index = go.closes.get(&index).copied().unwrap_or(index) + 1;
    }
    name
}

pub fn outline_go_source(go: &GoSource) -> Vec<OutlineItem> {
    go.declarations()
        .into_iter()
        .map(|decl| {
            OutlineItem::new(
                &decl.kind,
                decl.name,
                go.tokens[decl.start].line,
                go.tokens[decl.end].line,
            )
        })
        .collect()
}

pub fn outline_go(lines: &[String]) -> Vec<OutlineItem> {
    let source = lines.join("\n");
    if let Some(items) = crate::parsers::ts_ast::outline_go_ast(&source) {
        return items;
    }
    let go = GoSource::new(&source);
    outline_go_source(&go)
}

pub fn find_go_symbols(
    search: SymbolQuery<'_>,
    files: &[String],
    root: &Path,
    cache: &mut FileCache,
    covered: &mut HashSet<(String, usize)>,
) -> serde_json::Value {
    let SymbolQuery { query, limit, exact, case_sensitive } = search;
    let needle = if case_sensitive { query.to_string() } else { query.to_lowercase() };
    let mut definitions = Vec::new();
    let mut calls = Vec::new();
    let mut imports = Vec::new();
    let mut seen: HashSet<(String, String, usize, String)> = HashSet::new();

    let matches = |names: &[&str]| {
        let values: Vec<String> = if case_sensitive {
            names.iter().map(|n| (*n).to_string()).collect()
        } else {
            names.iter().map(|n| n.to_lowercase()).collect()
        };
        if exact {
            values.iter().any(|name| name == &needle)
        } else {
            values.iter().any(|name| name.contains(&needle))
        }
    };

    let add = |section: &str, name: &str, rel: &str, line: usize, extra: &[(&str, String)], bucket: &mut Vec<serde_json::Value>, seen: &mut HashSet<(String, String, usize, String)>, covered: &mut HashSet<(String, usize)>| {
        let key = (section.to_string(), rel.to_string(), line, name.to_string());
        if seen.insert(key) {
            covered.insert((rel.to_string(), line));
            let mut obj = json!({"name": name, "file": rel, "line": line});
            for (k, v) in extra {
                obj[*k] = json!(v);
            }
            bucket.push(obj);
        }
    };

    for fp in files {
        let rel = rel_path(fp, root);
        let go = cache.shared_go(fp);
        let mut declaration_names = HashSet::new();
        for decl in go.declarations() {
            declaration_names.insert(decl.name_index);
            if matches(&[decl.name.as_str(), go.text(decl.name_index)]) {
                let line = go.tokens[decl.start].line;
                covered.insert((rel.clone(), go.tokens[decl.name_index].line));
                add(
                    "definitions",
                    &decl.name,
                    &rel,
                    line,
                    &[("kind", decl.kind.clone())],
                    &mut definitions,
                    &mut seen,
                    covered,
                );
            }
        }
        for item in &go.imports {
            let last = item.path.rsplit('/').next().unwrap_or(&item.path);
            let matched = if item.alias != "_" && item.alias != "." {
                matches(&[item.path.as_str(), item.alias.as_str(), last])
            } else {
                matches(&[item.path.as_str()])
            };
            if matched {
                add("imports", &item.path, &rel, item.line, &[("alias", item.alias.clone())], &mut imports, &mut seen, covered);
            }
        }
        for i in 0..go.tokens.len() {
            let token = &go.tokens[i];
            if declaration_names.contains(&i) || NON_CALLS.contains(&token.text.as_str()) || !is_go_identifier(&token.text) {
                continue;
            }
            let mut after = i + 1;
            if go.text(after) == "[" {
                after = go.closes.get(&after).copied().unwrap_or(after) + 1;
            }
            if go.text(after) != "(" {
                continue;
            }
            let mut start = i;
            while start >= 2 && go.text(start - 1) == "." && is_go_identifier(go.text(start - 2)) {
                start -= 2;
            }
            let name = go.words(start, i + 1).concat();
            if matches(&[name.as_str(), token.text.as_str()]) {
                add("calls", &name, &rel, token.line, &[], &mut calls, &mut seen, covered);
            }
        }
    }

    let mut truncated = serde_json::Map::new();
    if limit > 0 {
        for (section, hits) in [
            ("definitions", &mut definitions),
            ("calls", &mut calls),
            ("imports", &mut imports),
        ] {
            if hits.len() > limit {
                truncated.insert(format!("go_{section}"), json!(hits.len() - limit));
                hits.truncate(limit);
            }
        }
    }
    json!({"definitions": definitions, "calls": calls, "imports": imports, "truncated": truncated})
}

type GoEnvWrappers = HashMap<String, HashMap<String, HashSet<usize>>>;

fn record_env_read(facts: &mut LayerFacts, key: String, file: &str, line: usize) {
    let location = Location::new(file, line);
    let locations = facts.env_reads.entry(key).or_default();
    if !locations.contains(&location) {
        locations.push(location);
    }
}

pub fn extract_go_facts(go_files: &[String], root: &Path, cache: &mut FileCache) -> LayerFacts {
    let mut facts = LayerFacts::default();
    let mut wrappers: HashMap<PathBuf, GoEnvWrappers> = HashMap::new();
    for fp in go_files {
        let has_env = {
            let src = cache.text_ref(fp);
            src.contains("Getenv") || src.contains("LookupEnv")
        };
        if !has_env {
            continue;
        }
        let go = cache.shared_go(fp);
        let aliases: HashSet<String> = go
            .imports
            .iter()
            .filter(|item| item.path == "os" && item.alias != "_")
            .map(|item| item.alias.clone())
            .collect();
        let rel = rel_path(fp, root);
        let mut forwarded = Vec::new();
        for i in 0..go.tokens.len() {
            let token = &go.tokens[i];
            if token.text != "Getenv" && token.text != "LookupEnv" {
                continue;
            }
            if go.text(i + 1) != "(" {
                continue;
            }
            let receiver = if go.text_before(i, 1) == "." { go.text_before(i, 2) } else { "." };
            if !aliases.contains(receiver) {
                continue;
            }
            let args = go.parts(i + 1);
            let [(start, end)] = args.as_slice() else {
                continue;
            };
            if let Some(key) = go.string(*start, *end).filter(|key| !key.is_empty()) {
                record_env_read(&mut facts, key, &rel, token.line);
            } else if *end == *start + 1 && is_go_identifier(go.text(*start)) {
                forwarded.push((i, go.text(*start)));
            }
        }
        if forwarded.is_empty() {
            continue;
        }
        for decl in go.declarations().into_iter().filter(|decl| decl.kind == "fn") {
            let mut parameters = decl.name_index + 1;
            if go.text(parameters) == "[" {
                let Some(&close) = go.closes.get(&parameters) else {
                    continue;
                };
                parameters = close + 1;
            }
            let Some(body) = go.function_body(parameters) else {
                continue;
            };
            let param_parts = go.parts(parameters);
            let mut param_types: Vec<&str> = vec![""; param_parts.len()];
            let mut trailing_type = "";
            for (idx, &(start, end)) in param_parts.iter().enumerate().rev() {
                if end == start + 1 {
                    param_types[idx] = trailing_type;
                } else {
                    trailing_type = go.text(start + 1);
                    param_types[idx] = trailing_type;
                }
            }
            for (number, (start, end)) in param_parts.into_iter().enumerate() {
                if end > start
                    && param_types[number] == "string"
                    && forwarded.iter().any(|&(index, key)| body < index && index < decl.end && key == go.text(start))
                {
                    let directory = Path::new(fp).parent().unwrap_or(Path::new(""));
                    wrappers.entry(directory.to_path_buf()).or_default()
                        .entry(go.text(1).to_owned()).or_default()
                        .entry(decl.name.clone()).or_default()
                        .insert(number);
                }
            }
        }
    }

    // Resolve one hop through named functions in the same Go package.
    for fp in go_files {
        let directory = Path::new(fp).parent().unwrap_or(Path::new(""));
        let Some(packages) = wrappers.get(directory) else {
            continue;
        };
        let go = cache.shared_go(fp);
        let Some(group) = packages.get(go.text(1)) else {
            continue;
        };
        let rel = rel_path(fp, root);
        for (i, token) in go.tokens.iter().enumerate() {
            let Some(positions) = group.get(&token.text) else {
                continue;
            };
            if matches!(go.text_before(i, 1), "." | "func") || go.text(i + 1) != "(" {
                continue;
            }
            let args = go.parts(i + 1);
            for &number in positions {
                if let Some(&(start, end)) = args.get(number)
                    && let Some(key) = go.string(start, end).filter(|key| !key.is_empty())
                {
                    record_env_read(&mut facts, key, &rel, token.line);
                }
            }
        }
    }
    facts
}
