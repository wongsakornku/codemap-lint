use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::constants::{has_ext, JS_TS_EXTS};

fn ident_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z_$][\w$]*$").unwrap())
}

fn token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?s)(?P<comment>//[^\n]*|/\*.*?(?:\*/|$))|"(?:\\[\s\S]|[^"\\\n])*"|'(?:\\[\s\S]|[^'\\\n])*'|`(?:\\[\s\S]|[^`\\])*`|[A-Za-z_$][\w$]*|=>|\S"#,
        )
        .unwrap()
    })
}

fn regex_literal_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"/(?:\\[^\n]|[^/*\\\n])(?:\\[^\n]|\[(?:\\[^\n]|[^\]\\\n])*\]|[^/\\\[\n])*/[A-Za-z]*"#).unwrap())
}

pub const JS_CONTROL: &[&str] = &[
    "if", "for", "while", "switch", "catch", "else", "with", "function", "return", "throw", "new",
    "typeof", "delete", "await", "yield", "try", "finally", "do",
];
pub const JS_SKIP_PREFIXES: &[&str] = &[
    "return ", "return;", "import ", "if ", "if(", "for ", "for(", "while ", "while(", "throw ",
    "await ", "else ", "else{", "case ",
];

const REGEX_KEYWORDS: &[&str] = &[
    "return", "throw", "case", "yield", "await", "typeof", "void", "delete",
    "else", "in", "of", "instanceof", "do", "new",
];
const REGEX_PREFIX_CHARS: &str = "([{:;,=!?&|+-*%^~";

pub fn is_identifier(text: &str) -> bool {
    ident_re().is_match(text)
}

pub fn regex_literal_end(src: &str, start: usize, previous: &str) -> usize {
    if !previous.is_empty()
        && !REGEX_KEYWORDS.contains(&previous)
        && !REGEX_PREFIX_CHARS.contains(previous)
        && previous != "=>"
    {
        return start;
    }
    regex_literal_re()
        .find(&src[start..])
        .filter(|m| m.start() == 0)
        .map(|m| start + m.end())
        .unwrap_or(start)
}

/// Update `prev_tok` for JS regex-literal disambiguation and return how many bytes to advance (`2` for `=>`, else `1`).
pub(crate) fn update_prev_tok(bytes: &[u8], i: usize, prev_tok: &mut String) -> usize {
    let b = bytes[i];
    if b.is_ascii_whitespace() {
        return 1;
    }
    if b == b'=' && bytes.get(i + 1) == Some(&b'>') {
        prev_tok.clear();
        prev_tok.push_str("=>");
        return 2;
    }
    if b.is_ascii_alphanumeric() || b == b'_' || b == b'$' {
        let mut s = i;
        while s > 0 && (bytes[s - 1].is_ascii_alphanumeric() || bytes[s - 1] == b'_' || bytes[s - 1] == b'$') {
            s -= 1;
        }
        prev_tok.clear();
        if let Ok(word) = std::str::from_utf8(&bytes[s..=i]) {
            prev_tok.push_str(word);
        }
        return 1;
    }
    prev_tok.clear();
    if b.is_ascii() {
        prev_tok.push(b as char);
    }
    1
}

#[derive(Clone, Debug)]
pub struct Token {
    pub text: String,
    pub line: usize,
    pub column: usize,
}

impl Token {
    pub fn literal(&self, template: bool) -> Option<String> {
        self.literal_ref(template).map(str::to_owned)
    }

    pub(crate) fn literal_ref(&self, template: bool) -> Option<&str> {
        let bytes = self.text.as_bytes();
        if bytes.is_empty() {
            return None;
        }
        let first = bytes[0] as char;
        if first == '\'' || first == '"' || (first == '`' && (template || !self.text.contains("${"))) {
            if self.text.len() >= 2 && bytes[self.text.len() - 1] == bytes[0] {
                return Some(&self.text[1..self.text.len() - 1]);
            }
            return None;
        }
        None
    }
}

#[derive(Clone, Debug)]
pub struct ModuleBinding {
    pub local: String,
    pub module: String,
    pub member: String,
}

pub type LiteralPositions = HashMap<usize, HashSet<usize>>;

#[derive(Clone, Debug, Default)]
pub struct JsSource {
    pub tokens: Vec<Token>,
    pub closes: HashMap<usize, usize>,
}

impl JsSource {
    pub fn from_parts(tokens: Vec<Token>, closes: HashMap<usize, usize>) -> Self {
        Self { tokens, closes }
    }

    pub fn new(src: &str) -> Self {
        let mut tokens = Vec::new();
        let mut closes = HashMap::new();
        let mut stack: Vec<(char, usize)> = Vec::new();
        let mut cursor = 0usize;
        let bytes = src.as_bytes();
        let (mut line, mut line_start, mut offset) = (1, 0, 0);
        while cursor < src.len() {
            let Some(mat) = token_re().find_at(src, cursor) else {
                break;
            };
            let start = mat.start();
            cursor = mat.end();
            let value_raw = mat.as_str();
            if value_raw.starts_with("//") || value_raw.starts_with("/*") {
                continue;
            }
            let mut value = value_raw.to_string();
            if value == "/" {
                let previous = tokens.last().map(|t: &Token| t.text.as_str()).unwrap_or("");
                let end = regex_literal_end(src, start, previous);
                if end > start {
                    value = src[start..end].to_string();
                    cursor = end;
                }
            }
            for (index, &byte) in bytes[offset..start].iter().enumerate() {
                if byte == b'\n' {
                    line += 1;
                    line_start = offset + index + 1;
                }
            }
            offset = start;
            let index = tokens.len();
            match value.as_str() {
                "(" => stack.push((')', index)),
                "[" => stack.push((']', index)),
                "{" => stack.push(('}', index)),
                other => {
                    if let Some((closer, open_idx)) = stack.last().copied()
                        && other.starts_with(closer) && other.len() == 1 {
                            stack.pop();
                            closes.insert(open_idx, index);
                        }
                }
            }
            tokens.push(Token {
                text: value,
                line,
                column: start - line_start,
            });
        }
        Self { tokens, closes }
    }

    pub fn text(&self, index: usize) -> &str {
        self.tokens.get(index).map(|t| t.text.as_str()).unwrap_or("")
    }

    pub fn text_at(&self, index: isize) -> &str {
        if index < 0 {
            ""
        } else {
            self.text(index as usize)
        }
    }

    pub fn words(&self, start: usize, end: usize) -> Vec<&str> {
        if start >= end || start >= self.tokens.len() {
            return Vec::new();
        }
        self.tokens[start..end.min(self.tokens.len())].iter().map(|t| t.text.as_str()).collect()
    }

    pub fn words_are(&self, start: usize, end: usize, expected: &[&str]) -> bool {
        self.words(start, end) == expected
    }

    pub fn words_eq_at(&self, start: isize, end: isize, expected: &[&str]) -> bool {
        let len = self.tokens.len() as isize;
        let s = if start < 0 { (len + start).max(0) } else { start.min(len) };
        let e = if end < 0 { (len + end).max(0) } else { end.min(len) };
        if s >= e {
            expected.is_empty()
        } else {
            self.words(s as usize, e as usize) == expected
        }
    }

    pub fn properties(&self, opening: usize) -> HashMap<String, (usize, usize)> {
        let mut out = HashMap::new();
        if self.text(opening) != "{" {
            return out;
        }
        for (start, end) in self.parts(opening) {
            if start + 2 < end && self.text(start + 1) == ":" {
                let key = self.tokens.get(start).and_then(|t| t.literal(false)).unwrap_or_else(|| self.text(start).to_string());
                out.insert(key, (start + 2, end));
            }
        }
        out
    }

    pub fn literal_require(&self, start: usize, end: usize) -> Option<String> {
        if self.words(start, start + 2) == ["require", "("] && self.closes.get(&(start + 1)).copied() == Some(end.saturating_sub(1)) {
            let args = self.parts(start + 1);
            if args.len() == 1
                && let Some(module) = self.literal(args[0], false) {
                    return module.literal(false);
                }
        }
        None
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

    pub fn literal(&self, span: (usize, usize), template: bool) -> Option<&Token> {
        let (start, end) = span;
        if end == start + 1
            && let Some(tok) = self.tokens.get(start)
                && tok.literal(template).is_some() {
                    return Some(tok);
                }
        None
    }

    pub fn call_opening(&self, start: usize) -> isize {
        let mut start = start;
        if self.text(start) == "<" {
            let mut depth = 1;
            start += 1;
            while start < self.tokens.len() {
                let word = self.text(start);
                if word == ";" || word == "=" {
                    return -1;
                }
                depth += (word == "<") as i32 - (word == ">") as i32;
                start += 1;
                if depth == 0 {
                    break;
                }
            }
        }
        if self.text(start) == "(" && self.closes.contains_key(&start) {
            start as isize
        } else {
            -1
        }
    }

    pub fn bindings(&self, esm_only: bool) -> Vec<ModuleBinding> {
        let mut out = Vec::new();
        for (index, token) in self.tokens.iter().enumerate() {
            if token.text == "import" && !matches!(self.text(index + 1), "." | "(" | "type") {
                let start = index + 1;
                let mut end = start;
                if is_identifier(self.text(end)) {
                    end += 1;
                    if self.text(end) == "," {
                        end += 1;
                    }
                }
                if self.text(end) == "{" {
                    end = self.closes.get(&end).copied().unwrap_or(end) + 1;
                } else if self.text(end) == "*" && self.text(end + 1) == "as" {
                    end += 3;
                }
                if self.text(end) == "from"
                    && let Some(module) = self.literal((end + 1, end + 2), false) {
                        out.extend(self.collect_bindings(start, end, &module.literal(false).unwrap_or_default(), "as", "default"));
                    }
            } else if !esm_only && matches!(token.text.as_str(), "const" | "let" | "var") {
                start_require(self, index, &mut out);
            }
        }
        out
    }

    fn collect_bindings(&self, mut start: usize, end: usize, module: &str, alias: &str, default: &str) -> Vec<ModuleBinding> {
        let mut out = Vec::new();
        if is_identifier(self.text(start)) {
            out.push(ModuleBinding {
                local: self.text(start).to_string(),
                module: module.to_string(),
                member: default.to_string(),
            });
            start += 1;
            if self.text(start) == "," {
                start += 1;
            }
        }
        if self.text(start) == "{" && start < end {
            for (mut first, last) in self.parts(start) {
                if self.text(first) == "type"
                    && first + 1 < last
                    && self.text(first + 1) != alias
                {
                    first += 1;
                }
                let member = self.text(first).to_string();
                let local = if self.text(first + 1) == alias {
                    self.text(first + 2).to_string()
                } else {
                    member.clone()
                };
                if is_identifier(&member) && is_identifier(&local) && first < last {
                    out.push(ModuleBinding {
                        local,
                        module: module.to_string(),
                        member,
                    });
                }
            }
        } else if self.text(start) == "*" && self.text(start + 1) == "as" && start + 2 < end {
            out.push(ModuleBinding {
                local: self.text(start + 2).to_string(),
                module: module.to_string(),
                member: "*".into(),
            });
        }
        out
    }
}

fn start_require(js: &JsSource, index: usize, out: &mut Vec<ModuleBinding>) {
    let start = index + 1;
    let end = js.closes.get(&start).copied().unwrap_or(start) + 1;
    let mut assign = end;
    if js.text(assign) == ":" {
        let line = js.tokens[index].line;
        while assign < js.tokens.len() && js.tokens[assign].line == line && !matches!(js.text(assign), "=" | ";") {
            assign += 1;
        }
    }
    if js.text(assign) == "=" && js.text(assign + 1) == "require" && js.text(assign + 2) == "(" {
        let args = js.parts(assign + 2);
        if args.len() == 1
            && let Some(module) = js.literal(args[0], false) {
                let close = js.closes.get(&(assign + 2)).copied().unwrap_or(assign + 2);
                let member = if js.text(close + 1) == "." {
                    js.text(close + 2).to_string()
                } else {
                    "default".into()
                };
                out.extend(js.collect_bindings(start, end, &module.literal(false).unwrap_or_default(), ":", &member));
            }
    }
    let _ = end;
}

pub fn resolve_module(rel: &str, specifier: &str, sources: &HashSet<String>) -> String {
    if !(specifier.starts_with("./") || specifier.starts_with("../")) {
        return String::new();
    }
    let dir = rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let joined = normalize_posix(&format!("{dir}/{specifier}"));
    if sources.contains(&joined) {
        return joined;
    }
    let (stem, suffix) = split_ext(&joined);
    let rewritten: &[&str] = match suffix {
        ".js" => &[".ts", ".tsx"],
        ".mjs" => &[".mts"],
        ".cjs" => &[".cts"],
        _ => &[],
    };
    for ext in rewritten {
        let cand = format!("{stem}{ext}");
        if sources.contains(&cand) {
            return cand;
        }
    }
    for ext in JS_TS_EXTS {
        let cand = format!("{joined}{ext}");
        if sources.contains(&cand) {
            return cand;
        }
        let cand = format!("{joined}/index{ext}");
        if sources.contains(&cand) {
            return cand;
        }
    }
    String::new()
}

fn split_ext(path: &str) -> (&str, &str) {
    if let Some(idx) = path.rfind('.')
        && !path[idx..].contains('/') {
            return (&path[..idx], &path[idx..]);
        }
    (path, "")
}

pub(crate) fn normalize_posix(path: &str) -> String {
    let mut parts = Vec::new();
    for part in path.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            parts.pop();
        } else {
            parts.push(part);
        }
    }
    parts.join("/")
}

pub fn sources_set(files: &[String], root: &std::path::Path) -> HashSet<String> {
    files.iter().map(|fp| crate::discovery::rel_path(fp, root)).collect()
}

#[allow(dead_code)]
fn _has_js_ext(name: &str) -> bool {
    has_ext(name, JS_TS_EXTS)
}
