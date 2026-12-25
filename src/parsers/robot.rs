use regex::Regex;
use rustpython_parser::ast::{Constant, Expr, Ranged, Stmt};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::cache::FileCache;
use crate::constants::HTTP_VERBS;
use crate::frameworks::common::normalize_api_path;
use crate::models::{ApiCall, DiscoveredFiles, LayerFacts, OutlineItem};

static SEPARATOR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]*\t[ \t]*| {2,}").unwrap());
static PIPE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\|(?:\s|$)|\s\|(?:\s|$)").unwrap());
static HEADER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\*{3}\s*(.*?)\s*\*{3}$").unwrap());
static ASSIGN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[$@&]\{([^{}]+)\}\s*=?$").unwrap());
static PARAMETER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[$@&]\{([^{}]+)\}(?:=.*)?$").unwrap());
static BDD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:Given|When|Then|And|But)\s+").unwrap());
static VARIABLE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$\{([^{}]+)\}").unwrap());
static DYNAMIC_START_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[$@&%]\{").unwrap());
static DYNAMIC_ANY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[$@&%]\{").unwrap());
static CURDIR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\$\{CURDIR\}").unwrap());
static NAMED_ARG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z_]\w*=").unwrap());
static YAML_SCALAR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^([\w.-]+):[ \t]+(?:"([^"\\]*)"|'([^']*)'|([^#\s][^#]*?))[ \t]*(?:\s+#.*)?$"#).unwrap()
});

const CONTROL: &[&str] = &[
    "FOR", "WHILE", "IF", "ELSE IF", "ELSE", "END", "TRY", "EXCEPT", "FINALLY", "RETURN", "BREAK", "CONTINUE",
];

pub fn robot_name(name: &str, case_sensitive: bool) -> String {
    let compact: String = name.replace('_', "").split_whitespace().collect();
    if case_sensitive { compact } else { compact.to_lowercase() }
}

pub fn keyword_spellings(name: &str) -> Vec<String> {
    let stripped = BDD_RE.replace(name, "").into_owned();
    if stripped != name {
        vec![name.to_string(), stripped]
    } else {
        vec![name.to_string()]
    }
}

pub fn robot_node_id(path: &str, line: usize) -> String {
    format!("robot:{path}:{line}")
}

#[derive(Clone, Debug)]
pub struct RobotCall {
    pub line: usize,
    pub owner: usize,
    pub name: String,
    pub args: Vec<String>,
    pub phase: i32,
    pub conditional: bool,
    pub wrappers: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct RobotImport {
    pub line: usize,
    pub kind: String,
    pub name: String,
    pub alias: String,
}

#[derive(Clone, Debug, Default)]
pub struct RobotSource {
    pub definitions: Vec<OutlineItem>,
    pub imports: Vec<RobotImport>,
    pub calls: Vec<RobotCall>,
    pub variables: HashMap<String, String>,
    pub bindings: HashMap<usize, HashSet<String>>,
}

fn split_pipe_row(raw: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut start = 0;
    for m in PIPE_RE.find_iter(raw) {
        if m.start() == 0 {
            start = m.end();
            continue;
        }
        cells.push(raw[start..m.start()].trim().to_string());
        start = m.end();
    }
    let tail = raw[start..].trim().to_string();
    if !tail.is_empty() {
        cells.push(tail);
    }
    cells
}

fn rows(lines: &[String]) -> Vec<(usize, usize, Vec<String>)> {
    let mut out: Vec<(usize, usize, Vec<String>)> = Vec::new();
    for (idx, raw_line) in lines.iter().enumerate() {
        let line = idx + 1;
        let raw = raw_line.trim_end();
        let mut cells: Vec<String> = if raw.starts_with('|') && (raw.len() == 1 || raw.as_bytes()[1].is_ascii_whitespace()) {
            split_pipe_row(raw)
        } else {
            SEPARATOR_RE.split(raw).map(|s| s.to_string()).collect()
        };
        if let Some(pos) = cells.iter().position(|c| c.starts_with('#')) {
            cells.truncate(pos);
        }
        if !cells.iter().any(|c| !c.is_empty()) {
            continue;
        }
        let first = usize::from(cells[0].is_empty());
        if first < cells.len() && cells[first] == "..." && !out.is_empty() {
            let last = out.last_mut().unwrap();
            last.1 = line;
            last.2.extend(cells[first + 1..].iter().cloned());
        } else {
            out.push((line, line, cells));
        }
    }
    out
}

fn nested_calls(builtin: &str, args: &[String]) -> Vec<(Vec<String>, bool)> {
    let mut out = Vec::new();
    if builtin == "runkeywords" {
        let seps: Vec<usize> = args.iter().enumerate().filter(|(_, a)| a.as_str() == "AND").map(|(i, _)| i).collect();
        if seps.is_empty() {
            for arg in args {
                out.push((vec![arg.clone()], false));
            }
        } else {
            let mut start = 0;
            for sep in seps {
                out.push((args[start..sep].to_vec(), false));
                start = sep + 1;
            }
            out.push((args[start..].to_vec(), false));
        }
    } else if matches!(
        builtin,
        "runkeyword"
            | "runkeywordandcontinueonfailure"
            | "runkeywordandignoreerror"
            | "runkeywordandreturn"
            | "runkeywordandreturnstatus"
            | "runkeywordandwarnonfailure"
    ) {
        out.push((args.to_vec(), false));
    } else if matches!(builtin, "runkeywordif" | "runkeywordunless" | "waituntilkeywordsucceeds") {
        let mut start = if builtin == "waituntilkeywordsucceeds" { 2 } else { 1 };
        if start <= args.len() {
            if builtin == "runkeywordif" {
                for (i, arg) in args.iter().enumerate() {
                    if arg == "ELSE" || arg == "ELSE IF" {
                        if start <= i {
                            out.push((args[start..i].to_vec(), true));
                        }
                        start = i + if arg == "ELSE IF" { 2 } else { 1 };
                    }
                }
            }
            if start <= args.len() {
                out.push((args[start..].to_vec(), true));
            }
        }
    }
    out
}

fn expand_calls(line: usize, owner: usize, cells: &[String], phase: i32, conditional: bool) -> Vec<RobotCall> {
    let mut calls = Vec::new();
    let mut pending: Vec<(Vec<String>, bool, Vec<String>)> = vec![(cells.to_vec(), conditional, Vec::new())];
    while let Some((cur, cond, wrappers)) = pending.pop() {
        if cur.is_empty() || cur[0].is_empty() {
            continue;
        }
        let name = cur[0].clone();
        let args = cur[1..].to_vec();
        if wrappers.is_empty() && (CONTROL.contains(&name.as_str()) || name.eq_ignore_ascii_case("none")) {
            continue;
        }
        calls.push(RobotCall {
            line,
            owner,
            name: name.clone(),
            args: args.clone(),
            phase,
            conditional: cond,
            wrappers: wrappers.clone(),
        });
        let spellings = keyword_spellings(&name);
        let base = spellings.last().map(String::as_str).unwrap_or(&name);
        let rn = robot_name(base, false);
        let builtin = rn.strip_prefix("builtin.").unwrap_or(&rn);
        let children = nested_calls(builtin, &args);
        if !children.is_empty() {
            let mut ancestry = wrappers;
            ancestry.push(name);
            for (child, guarded) in children.into_iter().rev() {
                pending.push((child, cond || guarded, ancestry.clone()));
            }
        }
    }
    calls
}

pub fn parse_robot(lines: &[String]) -> RobotSource {
    let mut source = RobotSource::default();
    let mut section = String::new();
    let mut defaults: HashMap<String, (usize, Vec<String>)> = HashMap::new();
    let mut active_block = false;
    let mut blocks: Vec<(String, String, usize, usize, Vec<(usize, Vec<String>)>)> = Vec::new();

    for (line, end, cells) in rows(lines) {
        let head = &cells[0];
        if let Some(caps) = HEADER_RE.captures(head) {
            let raw_sec = caps[1].to_lowercase();
            section = match raw_sec.as_str() {
                "setting" => "settings",
                "variable" => "variables",
                "test case" => "test cases",
                "task" => "tasks",
                "keyword" => "keywords",
                other => other,
            }
            .to_string();
            active_block = false;
            continue;
        }
        if section == "settings" && cells.len() > 1 {
            let kind = head.to_lowercase();
            if matches!(kind.as_str(), "library" | "resource" | "variables") {
                let alias = if kind == "library" && cells.len() >= 4 && (cells[cells.len() - 2] == "AS" || cells[cells.len() - 2] == "WITH NAME") {
                    cells[cells.len() - 1].clone()
                } else {
                    String::new()
                };
                source.imports.push(RobotImport {
                    line,
                    kind,
                    name: cells[1].clone(),
                    alias,
                });
            } else if matches!(
                kind.as_str(),
                "test setup" | "test teardown" | "test template" | "task setup" | "task teardown" | "task template"
            ) {
                if let Some(slot) = kind.split_whitespace().last() {
                    defaults.insert(slot.to_string(), (line, cells[1..].to_vec()));
                }
            } else if kind == "suite setup" || kind == "suite teardown" {
                let phase = if kind == "suite setup" { -2 } else { 2 };
                source.calls.extend(expand_calls(line, 0, &cells[1..], phase, false));
            }
        } else if section == "variables" && cells.len() == 2 && head.starts_with("${") && head.ends_with('}') {
            let key = robot_name(&head[2..head.len() - 1], false);
            source.variables.entry(key).or_insert_with(|| cells[1].clone());
        } else if matches!(section.as_str(), "test cases" | "tasks" | "keywords") {
            let kind = match section.as_str() {
                "test cases" => "robot_test",
                "tasks" => "robot_task",
                _ => "robot_keyword",
            };
            if !head.is_empty() {
                blocks.push((kind.to_string(), head.clone(), line, end, Vec::new()));
                active_block = true;
            } else if active_block {
                if let Some(last) = blocks.last_mut() {
                    last.3 = end;
                    last.4.push((line, cells[1..].to_vec()));
                }
            }
        }
    }

    for (kind, name, start, end, block_rows) in blocks {
        let mut settings: HashMap<String, (usize, Vec<String>)> = HashMap::new();
        for (line, cells) in &block_rows {
            if let Some(first) = cells.first() {
                if first.starts_with('[') && first.ends_with(']') && first.len() >= 2 {
                    settings.insert(first[1..first.len() - 1].to_lowercase(), (*line, cells[1..].to_vec()));
                }
            }
        }
        let args = settings.get("arguments").map(|(_, v)| v.clone()).unwrap_or_default();
        let doc = settings.get("documentation").map(|(_, v)| v.join(" ")).unwrap_or_default();
        let mut bindings: HashSet<String> = args
            .iter()
            .filter_map(|a| PARAMETER_RE.captures(a).map(|c| robot_name(&c[1], false)))
            .collect();
        if kind == "robot_keyword" {
            for caps in VARIABLE_RE.captures_iter(&name) {
                let inner = caps[1].split(':').next().unwrap_or(&caps[1]);
                bindings.insert(robot_name(inner, false));
            }
        }
        source.bindings.insert(start, bindings.clone());
        let signature = if args.is_empty() {
            name.clone()
        } else {
            format!("{name}    {}", args.join("    "))
        };
        let mut item = OutlineItem::new(&kind, name, start, end);
        item.signature = signature;
        item.doc = doc;
        source.definitions.push(item);

        let mut hooks = if kind != "robot_keyword" { defaults.clone() } else { HashMap::new() };
        for (k, v) in &settings {
            hooks.insert(k.clone(), v.clone());
        }
        for hook in ["setup", "teardown"] {
            if let Some((line, cells)) = hooks.get(hook) {
                let phase = if hook == "setup" { -1 } else { 1 };
                source.calls.extend(expand_calls(*line, start, cells, phase, false));
            }
        }
        let template = if kind != "robot_keyword" {
            hooks.get("template").map(|(_, v)| v.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut block_depth = 0usize;
        for (line, mut cells) in block_rows {
            if cells.is_empty() || cells[0].is_empty() || cells[0].starts_with('[') {
                continue;
            }
            if cells[0] == "END" {
                block_depth = block_depth.saturating_sub(1);
                continue;
            }
            if matches!(cells[0].as_str(), "FOR" | "WHILE" | "TRY") || (cells[0] == "IF" && cells.len() == 2) {
                block_depth += 1;
                continue;
            }
            if !template.is_empty() && !template[0].eq_ignore_ascii_case("none") && !CONTROL.contains(&cells[0].as_str()) {
                let mut combined = template.clone();
                combined.extend(cells);
                source.calls.extend(expand_calls(line, start, &combined, 0, block_depth > 0));
                continue;
            }
            while !cells.is_empty() {
                if let Some(caps) = ASSIGN_RE.captures(&cells[0]) {
                    bindings.insert(robot_name(&caps[1], false));
                    cells.remove(0);
                } else {
                    break;
                }
            }
            let inline = cells.first().is_some_and(|c| c == "IF") && cells.len() >= 3;
            if inline {
                let mut begin = 2usize;
                for i in 2..cells.len() {
                    if cells[i] == "ELSE" || cells[i] == "ELSE IF" {
                        if begin < i {
                            source.calls.extend(expand_calls(line, start, &cells[begin..i], 0, true));
                        }
                        begin = i + if cells[i] == "ELSE IF" { 2 } else { 1 };
                    }
                }
                if begin < cells.len() {
                    source.calls.extend(expand_calls(line, start, &cells[begin..], 0, true));
                }
            } else {
                source.calls.extend(expand_calls(line, start, &cells, 0, block_depth > 0));
            }
        }
        source.bindings.insert(start, bindings);
    }

    source.calls.sort_by_key(|c| c.line);
    source
}

pub fn outline_robot(lines: &[String], detail: &str) -> Vec<OutlineItem> {
    let source = parse_robot(lines);
    let mut items: Vec<OutlineItem> = source
        .imports
        .iter()
        .map(|imp| OutlineItem::new(&imp.kind, &imp.name, imp.line, imp.line))
        .collect();
    for mut item in source.definitions {
        if detail == "structure" {
            item.signature.clear();
        }
        if detail != "docs" {
            item.doc.clear();
        }
        items.push(item);
    }
    items.sort_by_key(|i| i.start_line);
    items
}

fn yaml_strings(lines: &[String]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in lines {
        if let Some(caps) = YAML_SCALAR_RE.captures(line) {
            let key = robot_name(&caps[1], false);
            let value = caps
                .get(2)
                .or_else(|| caps.get(3))
                .or_else(|| caps.get(4))
                .map(|m| m.as_str())
                .unwrap_or("");
            let is_plain = caps.get(4).is_some();
            if !is_plain || !matches!(value.chars().next(), Some('[' | '{' | '|' | '>' | '!' | '&' | '*')) {
                out.insert(key, value.to_string());
            }
        }
    }
    out
}

fn python_keywords(path: &Path, cache: &mut FileCache) -> HashMap<String, HashSet<usize>> {
    let fp = path.to_string_lossy().to_string();
    let Some(module) = cache.parse_ast(&fp) else { return HashMap::new() };
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let body: &[Stmt] = module
        .suite
        .iter()
        .find_map(|stmt| {
            if let Stmt::ClassDef(cls) = stmt {
                if cls.name.as_str() == stem {
                    return Some(cls.body.as_slice());
                }
            }
            None
        })
        .unwrap_or(module.suite.as_slice());

    let auto = !body.iter().any(|stmt| {
        if let Stmt::Assign(assign) = stmt {
            let is_false = matches!(assign.value.as_ref(), Expr::Constant(c) if matches!(c.value, Constant::Bool(false)));
            let targets_auto = assign
                .targets
                .iter()
                .any(|t| matches!(t, Expr::Name(n) if n.id.as_str() == "ROBOT_AUTO_KEYWORDS"));
            is_false && targets_auto
        } else {
            false
        }
    });

    let mut result: HashMap<String, HashSet<usize>> = HashMap::new();
    for stmt in body {
        let (fn_name, decorators, range) = match stmt {
            Stmt::FunctionDef(f) => (f.name.as_str(), f.decorator_list.as_slice(), f.range()),
            Stmt::AsyncFunctionDef(f) => (f.name.as_str(), f.decorator_list.as_slice(), f.range()),
            _ => continue,
        };
        let mut name = if auto && !fn_name.starts_with('_') {
            fn_name.to_string()
        } else {
            String::new()
        };
        for dec in decorators {
            let func = match dec {
                Expr::Call(c) => c.func.as_ref(),
                other => other,
            };
            let tag = match func {
                Expr::Name(n) => n.id.as_str(),
                Expr::Attribute(a) => a.attr.as_str(),
                _ => "",
            };
            if tag == "not_keyword" {
                name.clear();
                break;
            }
            if tag == "keyword" {
                let mut custom = None;
                if let Expr::Call(c) = dec {
                    let arg = c.args.first().or_else(|| {
                        c.keywords
                            .iter()
                            .find(|kw| kw.arg.as_deref() == Some("name"))
                            .map(|kw| &kw.value)
                    });
                    if let Some(Expr::Constant(val)) = arg {
                        if let Constant::Str(s) = &val.value {
                            custom = Some(s.clone());
                        }
                    }
                }
                name = custom.unwrap_or_else(|| fn_name.to_string());
            }
        }
        if !name.is_empty() {
            let line = module.line_of(range);
            result.entry(robot_name(&name, false)).or_default().insert(line);
        }
    }
    result
}

fn unescaped_var_matches(text: &str) -> Vec<(usize, usize, String)> {
    VARIABLE_RE
        .captures_iter(text)
        .filter_map(|caps| {
            let m = caps.get(0)?;
            if m.start() > 0 && text.as_bytes()[m.start() - 1] == b'\\' {
                return None;
            }
            Some((m.start(), m.end(), caps[1].to_string()))
        })
        .collect()
}

fn embedded_matches(parts: &[String], name: &str) -> bool {
    if parts.is_empty() {
        return false;
    }
    let first = &parts[0];
    let last = &parts[parts.len() - 1];
    if !name.starts_with(first.as_str()) || !name.ends_with(last.as_str()) {
        return false;
    }
    let mut start = first.len();
    let stop = name.len().saturating_sub(last.len());
    if start > stop {
        return false;
    }
    for part in &parts[1..parts.len() - 1] {
        let Some(ch) = name[start..stop].chars().next() else {
            return false;
        };
        let search_start = start + ch.len_utf8();
        if search_start > stop {
            return false;
        }
        let Some(rel_idx) = name[search_start..stop].find(part.as_str()) else { return false };
        start = search_start + rel_idx + part.len();
    }
    start < stop
}

#[derive(Clone, Debug, Default)]
struct KeywordIndex {
    named: HashMap<String, HashSet<(PathBuf, usize)>>,
    embedded: HashMap<String, Vec<(Vec<String>, PathBuf, usize)>>,
}

impl KeywordIndex {
    fn add(&mut self, path: &Path, name: &str, line: usize) {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let qualifier = format!("{}.", robot_name(stem, false));
        let matches = unescaped_var_matches(name);
        if matches.is_empty() {
            let key = robot_name(name, false);
            self.named.entry(key.clone()).or_default().insert((path.to_path_buf(), line));
            self.named.entry(format!("{qualifier}{key}")).or_default().insert((path.to_path_buf(), line));
        } else if matches.iter().all(|(_, _, v)| !v.contains(':')) {
            let mut parts = Vec::new();
            let mut last = 0;
            for (m_start, m_end, _) in &matches {
                parts.push(robot_name(&name[last..*m_start], false));
                last = *m_end;
            }
            parts.push(robot_name(&name[last..], false));
            let pfx = parts[0].chars().next().map(|c| c.to_string()).unwrap_or_default();
            self.embedded.entry(pfx).or_default().push((parts.clone(), path.to_path_buf(), line));
            let mut qparts = parts;
            qparts[0] = format!("{qualifier}{}", qparts[0]);
            let qpfx = qualifier.chars().next().map(|c| c.to_string()).unwrap_or_default();
            self.embedded.entry(qpfx).or_default().push((qparts, path.to_path_buf(), line));
        }
    }

    fn merge(&mut self, other: &KeywordIndex) {
        for (k, v) in &other.named {
            self.named.entry(k.clone()).or_default().extend(v.iter().cloned());
        }
        for (k, v) in &other.embedded {
            self.embedded.entry(k.clone()).or_default().extend(v.iter().cloned());
        }
    }

    fn targets(&self, key: &str) -> HashSet<(PathBuf, usize)> {
        if let Some(found) = self.named.get(key) {
            return found.clone();
        }
        let mut out = HashSet::new();
        let first = key.chars().next().map(|c| c.to_string()).unwrap_or_default();
        for pfx in [first.as_str(), ""] {
            if let Some(entries) = self.embedded.get(pfx) {
                for (parts, path, line) in entries {
                    if embedded_matches(parts, key) {
                        out.insert((path.clone(), *line));
                    }
                }
            }
        }
        out
    }
}

fn http_keywords() -> HashMap<String, (&'static str, bool)> {
    let mut map = HashMap::new();
    for verb in HTTP_VERBS {
        for suffix in ["", " On Session", " Request"] {
            let key = robot_name(&format!("{verb}{suffix}"), false);
            map.insert(key, (*verb, !suffix.is_empty()));
        }
    }
    map
}

fn argument(call: &RobotCall, name: &str, position: usize) -> String {
    for arg in &call.args {
        if let Some((k, v)) = arg.split_once('=') {
            if k == name {
                return v.to_string();
            }
        }
    }
    let Some(arg) = call.args.get(position) else { return String::new() };
    if NAMED_ARG_RE.is_match(arg) {
        return String::new();
    }
    arg.clone()
}

fn split_url(url: &str) -> (String, String, String) {
    let (scheme, rest) = if let Some((s, r)) = url.split_once("://") {
        (s.to_lowercase(), r)
    } else if let Some(r) = url.strip_prefix("//") {
        (String::new(), r)
    } else {
        let path = url.split(&['?', '#'][..]).next().unwrap_or(url);
        return (String::new(), String::new(), path.to_string());
    };
    let (authority, path_rest) = match rest.find(&['/', '?', '#'][..]) {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port.split(']').next().map(|h| h.trim_start_matches('[')).unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let path = path_rest.split(&['?', '#'][..]).next().unwrap_or("");
    (scheme, host.to_lowercase(), path.to_string())
}

fn join_base_and_url(base: &str, rel: &str) -> String {
    let base_trimmed = base.trim_end_matches('/');
    let rel_trimmed = rel.trim_start_matches('/');
    format!("{base_trimmed}/{rel_trimmed}")
}

fn valid_session_base(base: &str) -> bool {
    let (scheme, host, _) = split_url(base);
    matches!(scheme.as_str(), "http" | "https") && !host.is_empty() && !DYNAMIC_ANY_RE.is_match(base)
}

fn destination(url: &str, base: &str, on_session: bool) -> (String, String, bool, bool) {
    if url.is_empty() || DYNAMIC_START_RE.is_match(url) {
        return (String::new(), String::new(), base.is_empty(), false);
    }
    let full = if !base.is_empty() && !url.to_lowercase().starts_with("http://") && !url.to_lowercase().starts_with("https://") && !url.starts_with("//") {
        join_base_and_url(base, url)
    } else {
        url.to_string()
    };
    let (scheme, host, mut path) = split_url(&full);
    if !scheme.is_empty() && scheme != "http" && scheme != "https" {
        return (String::new(), String::new(), false, false);
    }
    if (!scheme.is_empty() && host.is_empty()) || DYNAMIC_ANY_RE.is_match(&host) || (host.is_empty() && !on_session) {
        return (String::new(), String::new(), host.is_empty(), false);
    }
    if path.is_empty() {
        path = "/".to_string();
    } else if !path.starts_with('/') {
        path.insert(0, '/');
    }
    let dyn_path = DYNAMIC_ANY_RE.is_match(&path);
    let is_rel = host.is_empty();
    (normalize_api_path(&path), host, is_rel, dyn_path)
}

pub fn is_local_robot_request(call: &ApiCall) -> bool {
    if call.origin_dynamic || !call.unresolved_arguments.is_empty() {
        return false;
    }
    if call.is_relative || call.host == "localhost" {
        return true;
    }
    call.host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

pub struct RobotProject {
    pub sources: Vec<(PathBuf, RobotSource)>,
    source_map: HashMap<PathBuf, usize>,
    resources: HashMap<PathBuf, Vec<PathBuf>>,
    libraries: HashMap<PathBuf, Vec<(String, PathBuf)>>,
    requests_aliases: HashMap<PathBuf, HashSet<String>>,
    variables: HashMap<PathBuf, Vec<HashMap<String, String>>>,
    keywords: HashMap<PathBuf, KeywordIndex>,
    python_kws: HashMap<PathBuf, HashMap<String, HashSet<usize>>>,
    scopes: HashMap<PathBuf, Vec<PathBuf>>,
    indexes: HashMap<PathBuf, KeywordIndex>,
    effective_aliases: HashMap<PathBuf, HashSet<String>>,
    http_map: HashMap<String, (&'static str, bool)>,
}

impl RobotProject {
    pub fn new(discovered: &DiscoveredFiles, root: &Path, cache: &mut FileCache) -> Self {
        let mut sources = Vec::new();
        let mut source_map = HashMap::new();
        for fp in &discovered.robot_files {
            let abs = Path::new(fp);
            let rel = abs.strip_prefix(root).unwrap_or(abs).to_path_buf();
            let lines = cache.read_lines(fp);
            let src = parse_robot(&lines);
            let idx = sources.len();
            sources.push((rel.clone(), src));
            source_map.insert(rel, idx);
        }

        let py_paths: HashSet<PathBuf> = discovered
            .py_files
            .iter()
            .chain(discovered.py_test_files.iter())
            .map(|fp| {
                let abs = Path::new(fp);
                abs.strip_prefix(root).unwrap_or(abs).to_path_buf()
            })
            .collect();
        let yaml_paths: HashSet<PathBuf> = discovered
            .all_files
            .iter()
            .filter(|fp| fp.ends_with(".yaml") || fp.ends_with(".yml"))
            .map(|fp| {
                let abs = Path::new(fp);
                abs.strip_prefix(root).unwrap_or(abs).to_path_buf()
            })
            .collect();

        let mut resources: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        let mut libraries: HashMap<PathBuf, Vec<(String, PathBuf)>> = HashMap::new();
        let mut requests_aliases: HashMap<PathBuf, HashSet<String>> = HashMap::new();
        let mut variables: HashMap<PathBuf, Vec<HashMap<String, String>>> = HashMap::new();
        let mut keywords: HashMap<PathBuf, KeywordIndex> = HashMap::new();
        let mut python_kws: HashMap<PathBuf, HashMap<String, HashSet<usize>>> = HashMap::new();
        let mut yaml_values: HashMap<PathBuf, HashMap<String, String>> = HashMap::new();

        for (rel, src) in &sources {
            variables.entry(rel.clone()).or_default().push(src.variables.clone());
            for item in &src.definitions {
                if item.kind == "robot_keyword" {
                    keywords.entry(rel.clone()).or_default().add(rel, &item.name, item.start_line);
                }
            }
            for imp in &src.imports {
                if imp.kind == "library" && robot_name(&imp.name, false) == "requestslibrary" {
                    let alias = if imp.alias.is_empty() { &imp.name } else { &imp.alias };
                    requests_aliases.entry(rel.clone()).or_default().insert(robot_name(alias, false));
                    continue;
                }
                if let Some(target) = local_path(root, rel, &imp.name) {
                    if imp.kind == "resource" && source_map.contains_key(&target) {
                        resources.entry(rel.clone()).or_default().push(target);
                    } else if imp.kind == "library" && py_paths.contains(&target) {
                        if !python_kws.contains_key(&target) {
                            let kws = python_keywords(&root.join(&target), cache);
                            python_kws.insert(target.clone(), kws);
                        }
                        let alias = if imp.alias.is_empty() {
                            target.file_stem().and_then(|s| s.to_str()).unwrap_or("")
                        } else {
                            &imp.alias
                        };
                        libraries.entry(rel.clone()).or_default().push((robot_name(alias, false), target));
                    } else if imp.kind == "variables" && yaml_paths.contains(&target) {
                        if !yaml_values.contains_key(&target) {
                            let ylines = cache.read_lines(&root.join(&target).to_string_lossy());
                            yaml_values.insert(target.clone(), yaml_strings(&ylines));
                        }
                        if let Some(vals) = yaml_values.get(&target) {
                            variables.entry(rel.clone()).or_default().push(vals.clone());
                        }
                    }
                }
            }
        }

        Self {
            sources,
            source_map,
            resources,
            libraries,
            requests_aliases,
            variables,
            keywords,
            python_kws,
            scopes: HashMap::new(),
            indexes: HashMap::new(),
            effective_aliases: HashMap::new(),
            http_map: http_keywords(),
        }
    }

    pub fn python_library_files(&self, root: &Path) -> HashSet<String> {
        self.python_kws.keys().map(|p| root.join(p).to_string_lossy().to_string()).collect()
    }

    pub fn python_library_keywords(&self) -> &HashMap<PathBuf, HashMap<String, HashSet<usize>>> {
        &self.python_kws
    }

    fn source(&self, path: &Path) -> Option<&RobotSource> {
        self.source_map.get(path).map(|&i| &self.sources[i].1)
    }

    fn scope(&mut self, path: &Path) -> Vec<PathBuf> {
        if let Some(s) = self.scopes.get(path) {
            return s.clone();
        }
        let mut seen = HashSet::new();
        seen.insert(path.to_path_buf());
        let mut order = vec![path.to_path_buf()];
        let mut i = 0;
        while i < order.len() {
            let cur = order[i].clone();
            i += 1;
            if let Some(imps) = self.resources.get(&cur) {
                for imp in imps {
                    if seen.insert(imp.clone()) {
                        order.push(imp.clone());
                    }
                }
            }
        }
        self.scopes.insert(path.to_path_buf(), order.clone());
        order
    }

    fn index(&mut self, path: &Path) -> KeywordIndex {
        if let Some(idx) = self.indexes.get(path) {
            return idx.clone();
        }
        let sc = self.scope(path);
        let mut idx = KeywordIndex::default();
        for fp in sc {
            if let Some(k) = self.keywords.get(&fp) {
                idx.merge(k);
            }
        }
        self.indexes.insert(path.to_path_buf(), idx.clone());
        idx
    }

    pub fn keyword_targets(&mut self, path: &Path, name: &str) -> HashSet<(PathBuf, usize)> {
        let idx = self.index(path);
        let local = self.keywords.get(path).cloned();
        let sc = self.scope(path);
        for spelling in keyword_spellings(name) {
            let key = robot_name(&spelling, false);
            if DYNAMIC_ANY_RE.is_match(&key) {
                continue;
            }
            if let Some(loc) = &local {
                let t = loc.targets(&key);
                if !t.is_empty() {
                    return t;
                }
            }
            let t = idx.targets(&key);
            if !t.is_empty() {
                return t;
            }
            let mut libs = HashSet::new();
            for parent in &sc {
                if let Some(entries) = self.libraries.get(parent) {
                    for (alias, target) in entries {
                        let stripped = key.strip_prefix(&format!("{alias}.")).unwrap_or(&key);
                        if let Some(lines) = self.python_kws.get(target).and_then(|m| m.get(stripped)) {
                            for &line in lines {
                                libs.insert((target.clone(), line));
                            }
                        }
                    }
                }
            }
            if !libs.is_empty() {
                return libs;
            }
        }
        HashSet::new()
    }

    fn request_call(&mut self, path: &Path, name: &str) -> String {
        if !self.effective_aliases.contains_key(path) {
            let sc = self.scope(path);
            let mut aliases = HashSet::new();
            for fp in sc {
                if let Some(a) = self.requests_aliases.get(&fp) {
                    aliases.extend(a.iter().cloned());
                }
            }
            self.effective_aliases.insert(path.to_path_buf(), aliases);
        }
        if self.effective_aliases.get(path).is_none_or(HashSet::is_empty) {
            return String::new();
        }
        for spelling in keyword_spellings(name) {
            let key = robot_name(&spelling, false);
            let (qualifier, keyword) = match key.rsplit_once('.') {
                Some((q, k)) => (Some(q), k),
                None => (None, key.as_str()),
            };
            let alias_ok = qualifier.is_none_or(|q| self.effective_aliases[path].contains(q));
            if alias_ok && (keyword == "createsession" || self.http_map.contains_key(keyword)) {
                return if !self.keyword_targets(path, name).is_empty() {
                    String::new()
                } else {
                    keyword.to_string()
                };
            }
        }
        String::new()
    }

    pub fn calls(&mut self, path: &Path) -> Vec<RobotCall> {
        let Some(src) = self.source(path).cloned() else { return Vec::new() };
        let mut shadowed: HashMap<String, bool> = HashMap::new();
        let mut out = Vec::new();
        for call in src.calls {
            let mut skip = false;
            for wrapper in &call.wrappers {
                let is_shadowed = *shadowed.entry(wrapper.clone()).or_insert_with(|| {
                    let spellings = keyword_spellings(wrapper);
                    let base = spellings.last().map(String::as_str).unwrap_or(wrapper);
                    let qualified = robot_name(base, false).starts_with("builtin.");
                    !qualified && !self.keyword_targets(path, wrapper).is_empty()
                });
                if is_shadowed {
                    skip = true;
                    break;
                }
            }
            if !skip {
                out.push(call);
            }
        }
        out
    }

    fn resolve_value(&mut self, path: &Path, owner: usize, text: &str) -> String {
        let sc = self.scope(path);
        let Some(src) = self.source(path) else { return text.to_string() };
        let bindings = src.bindings.get(&owner).cloned().unwrap_or_default();
        let local_vars = src.variables.clone();
        let matches = unescaped_var_matches(text);
        if matches.is_empty() {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for (m_start, m_end, var_name) in matches {
            out.push_str(&text[last..m_start]);
            let key = robot_name(&var_name, false);
            if bindings.contains(&key) {
                out.push_str(&text[m_start..m_end]);
            } else if key == "empty" {
                // empty string
            } else if let Some(v) = local_vars.get(&key) {
                out.push_str(v);
            } else {
                let mut vals = HashSet::new();
                for parent in &sc {
                    if let Some(maps) = self.variables.get(parent) {
                        for m in maps {
                            if let Some(v) = m.get(&key) {
                                vals.insert(v.clone());
                            }
                        }
                    }
                }
                if vals.len() == 1 {
                    out.push_str(vals.iter().next().unwrap());
                } else {
                    out.push_str(&text[m_start..m_end]);
                }
            }
            last = m_end;
        }
        out.push_str(&text[last..]);
        out
    }

    pub fn requests(&mut self, path: &Path) -> Vec<ApiCall> {
        let Some(src) = self.source(path).cloned() else { return Vec::new() };
        let owners: HashMap<usize, String> = src.definitions.iter().map(|d| (d.start_line, d.name.clone())).collect();
        let mut sessions: HashMap<(usize, String), HashSet<String>> = HashMap::new();
        let mut calls = self.calls(path);
        calls.sort_by_key(|c| c.phase);
        let mut out = Vec::new();
        let path_posix = path.to_string_lossy().replace('\\', "/");

        for call in calls {
            let keyword = self.request_call(path, &call.name);
            if keyword.is_empty() {
                continue;
            }
            if keyword == "createsession" {
                let alias = self.resolve_value(path, call.owner, &argument(&call, "alias", 0));
                if !alias.is_empty() && !DYNAMIC_ANY_RE.is_match(&alias) {
                    let key = (call.owner, alias.clone());
                    let url = self.resolve_value(path, call.owner, &argument(&call, "url", 1));
                    if call.conditional {
                        let mut prior = sessions
                            .get(&key)
                            .or_else(|| sessions.get(&(0, alias)))
                            .cloned()
                            .unwrap_or_else(|| HashSet::from([String::new()]));
                        prior.insert(url);
                        sessions.insert(key, prior);
                    } else {
                        sessions.insert(key, HashSet::from([url]));
                    }
                }
                continue;
            }
            let Some(&(method, on_session)) = self.http_map.get(&keyword) else { continue };
            let is_legacy = keyword.ends_with("request");
            let raw = argument(&call, if is_legacy { "uri" } else { "url" }, usize::from(on_session));
            let url = self.resolve_value(path, call.owner, &raw);
            let mut base = String::new();
            let mut origin_dynamic = false;
            if on_session && !url.to_lowercase().starts_with("http://") && !url.to_lowercase().starts_with("https://") && !url.starts_with("//") {
                let alias = self.resolve_value(path, call.owner, &argument(&call, "alias", 0));
                let bases = sessions
                    .get(&(call.owner, alias.clone()))
                    .or_else(|| sessions.get(&(0, alias)));
                if let Some(bs) = bases {
                    if bs.len() == 1 {
                        base = bs.iter().next().cloned().unwrap_or_default();
                    }
                }
                origin_dynamic = !valid_session_base(&base);
            }
            let (norm, host, relative, dynamic) = destination(&url, if origin_dynamic { "" } else { &base }, on_session);
            let mut ac = ApiCall::new(raw, norm.clone(), path_posix.clone(), call.line, "robot");
            ac.method = Some(method.to_string());
            ac.enclosing_fn = owners.get(&call.owner).cloned().unwrap_or_default();
            ac.is_relative = relative;
            ac.dynamic = dynamic;
            ac.host = host;
            ac.origin_dynamic = origin_dynamic;
            ac.wrapper = call.name.clone();
            if norm.is_empty() {
                ac.unresolved_arguments = vec!["path".to_string()];
            }
            out.push(ac);
        }
        out
    }
}

fn local_path(root: &Path, source: &Path, name: &str) -> Option<PathBuf> {
    let parent = source.parent().unwrap_or_else(|| Path::new(""));
    let base_dir = root.join(parent).to_string_lossy().to_string();
    let expanded = CURDIR_RE.replace_all(name, regex::NoExpand(base_dir.as_str())).into_owned();
    if DYNAMIC_ANY_RE.is_match(&expanded) {
        return None;
    }
    let resolved = root.join(parent).join(expanded).canonicalize().ok()?;
    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    resolved.strip_prefix(&root_canon).ok().map(Path::to_path_buf)
}

pub fn extract_robot_facts(discovered: &DiscoveredFiles, root: &Path, cache: &mut FileCache) -> LayerFacts {
    let mut project = RobotProject::new(discovered, root, cache);
    let paths: Vec<PathBuf> = project.sources.iter().map(|(p, _)| p.clone()).collect();
    let mut facts = LayerFacts::default();
    for path in paths {
        facts.api_calls.extend(project.requests(&path));
    }
    facts
}

pub fn find_robot_symbols(
    query: &str,
    discovered: &DiscoveredFiles,
    root: &Path,
    cache: &mut FileCache,
    limit: usize,
    exact: bool,
    case_sensitive: bool,
) -> serde_json::Value {
    use indexmap::IndexMap;
    use serde_json::{json, Map, Value};

    let needle = robot_name(query, case_sensitive);
    let matches = |name: &str| -> bool {
        if case_sensitive {
            if exact { name == query } else { name.contains(query) }
        } else {
            let key = robot_name(name, false);
            !needle.is_empty() && if exact { key == needle } else { key.contains(&needle) }
        }
    };

    let mut defs: Vec<Value> = Vec::new();
    let mut imports: Vec<Value> = Vec::new();
    let mut calls_out: Vec<Value> = Vec::new();
    let mut truncated: Map<String, Value> = Map::new();
    let mut bump_trunc = |tag: &str| {
        let cur = truncated.get(tag).and_then(Value::as_u64).unwrap_or(0);
        truncated.insert(tag.to_string(), json!(cur + 1));
    };
    let mut call_locations = 0usize;

    let mut project = RobotProject::new(discovered, root, cache);
    let paths: Vec<PathBuf> = project.sources.iter().map(|(p, _)| p.clone()).collect();
    for fp in paths {
        let path_posix = fp.to_string_lossy().replace('\\', "/");
        let Some(source) = project.source(&fp).cloned() else { continue };
        let owners: HashMap<usize, String> = source.definitions.iter().map(|d| (d.start_line, d.name.clone())).collect();
        for item in &source.definitions {
            if matches(&item.name) {
                if limit == 0 || defs.len() < limit {
                    defs.push(json!({
                        "name": item.name,
                        "kind": item.kind,
                        "file": path_posix,
                        "line": item.start_line,
                    }));
                } else {
                    bump_trunc("robot_defs");
                }
            }
        }
        for item in &source.imports {
            if matches(&item.name) || (!item.alias.is_empty() && matches(&item.alias)) {
                if limit == 0 || imports.len() < limit {
                    imports.push(json!({
                        "name": item.name,
                        "file": path_posix,
                        "line": item.line,
                    }));
                } else {
                    bump_trunc("robot_imports");
                }
            }
        }
        let calls = project.calls(&fp);
        let mut by_line: IndexMap<usize, IndexMap<String, IndexMap<usize, ()>>> = IndexMap::new();
        for call in calls {
            if keyword_spellings(&call.name).iter().any(|n| matches(n)) {
                by_line
                    .entry(call.line)
                    .or_default()
                    .entry(call.name)
                    .or_default()
                    .insert(call.owner, ());
            }
        }
        for (line, by_name) in by_line {
            if limit > 0 && call_locations >= limit {
                bump_trunc("robot_calls");
                continue;
            }
            call_locations += 1;
            for (name, owner_lines) in by_name {
                let first_owner = owner_lines.keys().next().copied().unwrap_or(0);
                let owner_name = owners.get(&first_owner).cloned().unwrap_or_default();
                let mut item = json!({
                    "name": name,
                    "file": path_posix,
                    "line": line,
                    "owner": owner_name,
                });
                if owner_lines.len() > 1 {
                    item["owner_count"] = json!(owner_lines.len());
                }
                calls_out.push(item);
            }
        }
    }

    let mut out = Map::new();
    if !defs.is_empty() {
        out.insert("definitions".into(), Value::Array(defs));
    }
    if !imports.is_empty() {
        out.insert("imports".into(), Value::Array(imports));
    }
    if !calls_out.is_empty() {
        out.insert("calls".into(), Value::Array(calls_out));
    }
    out.insert("truncated".into(), Value::Object(truncated));
    Value::Object(out)
}
