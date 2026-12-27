use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::models::{ConfigRead, LayerFacts, Location, MavenEntry, OutlineItem, ProjectConfig, WebClientCall};
use crate::parsers::common::{cap_results, exact_text_pattern, SymbolQuery};

const SPRING_BUILTIN_PREFIXES: &[&str] = &["spring.", "server.", "logging.", "management."];
const SPRING_CLASS_BADGE_ANNS: &[&str] = &[
    "@RestController",
    "@Controller",
    "@Service",
    "@Repository",
    "@Component",
    "@Configuration",
];
const JAVA_CONTROL: &[&str] = &[
    "if", "for", "while", "switch", "catch", "try", "synchronized", "return", "new", "throw", "else",
];
const SIMPLE_CONFIG_TYPES: &[&str] = &[
    "String", "Int", "Integer", "Long", "Boolean", "Bool", "Double", "Float", "Short", "Byte", "Char",
    "Character", "Duration", "BigDecimal", "BigInteger", "UUID", "Instant", "LocalDate", "LocalDateTime",
    "OffsetDateTime", "Map", "List", "Set", "Collection", "Iterable", "Optional", "Object", "Number",
    "Void", "Unit", "Any",
];
const OPERATOR_NAMES: &[&str] = &[
    "block", "blockFirst", "blockLast", "blockOptional", "fromCallable", "fromIterable", "defer",
    "justOrEmpty", "just", "subscribeOn", "publishOn", "timeout", "retryWhen", "retry", "onErrorResume",
    "onErrorReturn", "switchIfEmpty", "zipWith", "then", "collectList", "flatMapMany", "flatMapIterable",
    "flatMap", "verifyComplete", "expectError", "expectErrorMatches", "verifyError", "subscribe",
];

macro_rules! re {
    ($name:ident, $pat:expr) => {
        fn $name() -> &'static Regex {
            static RE: OnceLock<Regex> = OnceLock::new();
            RE.get_or_init(|| Regex::new($pat).expect(stringify!($name)))
        }
    };
}

re!(
    java_class_re,
    r"^\s*(?:(?:public|protected|private|abstract|final|static|sealed|non-sealed)\s+)*(class|interface|enum|record)\s+([A-Za-z_][\w$]*)\b"
);
re!(
    kotlin_class_re,
    r"^\s*(?:(?:public|private|protected|internal|abstract|final|open|sealed|data|inner|enum|annotation|value|fun)\s+)*(class|interface|object)\s+([A-Za-z_][\w$]*)\b"
);
re!(
    java_method_re,
    r"^\s*(?:(?:public|protected|private|static|final|abstract|synchronized|native|strictfp|default)\s+)*(?:<[^>]+>\s+)?(?:[A-Za-z_][\w$.<>\[\],\s?]*\s+)?([A-Za-z_][\w$]*)\s*\("
);
re!(
    kotlin_fun_re,
    r"^\s*(?:(?:public|private|protected|internal|override|open|final|abstract|suspend|inline|tailrec|operator|infix|external)\s+)*fun\s+(?:<[^>]+>\s+)?(?:[A-Za-z_][\w$<>?]*\.)?([A-Za-z_][\w$]*|`[^`]+`)\s*\("
);
re!(
    java_import_re,
    r"^\s*import\s+(?:static\s+)?([A-Za-z_][\w$.*]+)(?:\s+as\s+[A-Za-z_][\w$]*)?\s*;?"
);
re!(
    value_pat,
    r#"@(?:[a-z]+:)?Value\(\s*(?:"""|["'])\\?\$\{([A-Za-z0-9_.-]+)(?::([^}"']*))?\}(?:"""|["'])\s*\)"#
);
re!(sys_env_pat, r#"\bSystem\.getenv\(\s*["']([A-Z][A-Z0-9_]*)["']\s*\)"#);
re!(
    property_source_re,
    r#"@(?:org\.springframework\.context\.annotation\.)?PropertySource\s*\(\s*(?:value\s*=\s*)?(?P<locations>"[^"\\]*"|\{[^{}]*\}|\[[^\[\]]*\])\s*[,)]"#
);
re!(property_location_re, r#""classpath:/?([\w./-]+\.properties)""#);
re!(
    conditional_property_re,
    r"@(?:org\.springframework\.boot\.autoconfigure\.condition\.)?ConditionalOnProperty\s*\("
);
re!(conditional_arg_re, r"\b(prefix|name|value)\s*=");
re!(property_key_literal_re, r#"^"([A-Za-z0-9_.-]+)"$"#);
re!(
    conditional_value_re,
    r#"^\s*("([A-Za-z0-9_.-]*)"|\[[^\[\]]*\]|\{[^{}]*\})\s*"#
);
re!(
    spring_method_map_re,
    r#"@(?:(Get|Post|Put|Delete|Patch|Request)Mapping|(Get|Post|Put|Delete|Patch|Http)Exchange)(?:\s*\(([^)]*)\))?"#
);
re!(
    http_exchange_method_re,
    r#"\bmethod\s*=\s*"(GET|POST|PUT|DELETE|PATCH|HEAD|OPTIONS)""#
);
re!(quoted_str_re, r#"^["']([^"']*)["']$"#);
re!(req_method_re, r"RequestMethod\.(GET|POST|PUT|DELETE|PATCH|HEAD|OPTIONS)\b");
re!(
    string_field_re,
    r#"^\s*(?:(?:public|private|protected|static)\s+)*final\s+(?:static\s+)?String\s+(\w+)\s*=\s*("[^"]*")\s*;"#
);
re!(path_arg_re, r"(?:^|,)\s*(?:path|value|url)\s*=\s*");
re!(kotlin_package_re, r"^\s*package\s+([\w.]+)\s*;?\s*$");
re!(kotlin_object_re, r"^\s*(?:public\s+|internal\s+)?object\s+(\w+)\s*\{");
re!(
    kotlin_const_re,
    r#"^\s*(?:public\s+|internal\s+)?const\s+val\s+(\w+)\s*(?::\s*String\s*)?=\s*("[^"\\$]*")\s*;?\s*$"#
);
re!(kotlin_import_re, r"^\s*import\s+([\w.]+)(?:\s+as\s+(\w+))?\s*;?\s*$");
re!(ann_name_re, r"^@(?:[a-z]+:)?([A-Za-z_][\w.]*)");
re!(
    yaml_dq_key_re,
    r#"^\s*"([A-Za-z0-9_.\[\]-]+)"\s*:\s*(.*)$"#
);
re!(
    yaml_sq_key_re,
    r#"^\s*'([A-Za-z0-9_.\[\]-]+)'\s*:\s*(.*)$"#
);
re!(yaml_bare_key_re, r"^\s*([A-Za-z0-9_.\[\]-]+)\s*:\s*(.*)$");
re!(props_key_re, r"^([A-Za-z0-9_.\[\]-]+)\s*[=:]");
re!(type_decl_re, r"\b(?:class|record|object|interface|enum)\b");
re!(class_name_re, r"\b(?:class|record|object)\s+([A-Za-z_][\w$]*)");
re!(config_type_re, r"\b(class|record|object)\s+([A-Za-z_][\w$]*)");
re!(kt_prop_re, r"\b(?:val|var)\s+([A-Za-z_][\w$]*)\s*:\s*([A-Za-z_][\w$]*)");
re!(
    java_field_re,
    r"^\s*(?:(?:public|protected|private|internal|static|final|volatile|transient|lateinit|open|const|override)\s+)*([A-Za-z_][\w$]*)\s+([A-Za-z_][\w$]*)\s*(?:=|;)"
);
re!(record_component_re, r"\b([A-Za-z_][\w$]*)\s+([A-Za-z_][\w$]*)\s*(?:,|$)");
re!(relax_camel_re, r"([a-z0-9])([A-Z])");
re!(props_named_re, r#"\b(?:prefix|value)\s*=\s*["']([^"']+)["']"#);
re!(props_positional_re, r#"^\s*["']([^"']+)["']"#);
re!(configuration_properties_re, r"@ConfigurationProperties\b");
re!(
    operator_re,
    r"\.\s*(block|blockFirst|blockLast|blockOptional|fromCallable|fromIterable|defer|justOrEmpty|just|subscribeOn|publishOn|timeout|retryWhen|retry|onErrorResume|onErrorReturn|switchIfEmpty|zipWith|then|collectList|flatMapMany|flatMapIterable|flatMap|verifyComplete|expectError|expectErrorMatches|verifyError|subscribe)\s*[({]"
);
re!(type_kt_re, r"\b(\w+)\s*:\s*([A-Z]\w*)\b");
re!(type_java_re, r"\b([A-Z]\w*)\s+([a-z]\w*)\s*[,;)=]");
re!(receiver_call_re, r"\b(\w+)\s*(?:\?\.|\.|::)\s*(\w+)\s*(?:\(|$)");
re!(bracket_tok_re, r"[(){}]");
re!(mapping_token_re, r#""[^"]*"|[\w.]+"#);
re!(path_token_re, r#"(?:[^,"]|"[^"]*")+"#);
re!(named_attr_split_re, r",\s*\w+\s*=");
re!(word_eq_re, r"^\w+\s*=");
re!(data_class_re, r"\bdata\s+class\b");
re!(suspend_fun_re, r"\bsuspend\s+fun\b");
re!(env_style_key_re, r"^[A-Z][A-Z0-9_]+$");
re!(const_val_re, r"\bconst\s+val\b");
re!(client_base_re, r#"\b(\w+)\s*=\s*[\w.()]*\.baseUrl\(\s*("[^"]*"|\w+)\s*\)"#);
re!(
    client_uri_re,
    r"\b(\w+)\s*\.\s*(get|post|put|patch|delete|head|options)\s*\(\s*\)\s*\.uri\s*\("
);
re!(client_literal_re, r#"^"([^"]*)"|(-?\d+|true|false)$"#);
re!(webclient_java_re, r"\bWebClient\s+(\w+)");
re!(webclient_kt_re, r"\b(\w+)\s*:\s*WebClient\b");
re!(value_field_re, r"^\s*(?:(?:private|final|protected)\s+)*String\s+(\w+)");
re!(uri_path_re, r#"^(?:\w+\s*->\s*\w+\.path\(\s*)?"([^"]*)""#);
re!(query_param_re, r#"\.queryParam\(\s*"([^"]+)"\s*,\s*([^)]*)\)"#);
re!(uri_placeholder_re, r"\{[^}]+\}");
re!(xml_comment_re, r"(?s)<!--.*?-->");
re!(artifact_tag_re, r"<(?:[\w.-]+:)?artifactId\b");
re!(gap_stop_re, r"[;{}]");

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SpringPath {
    Literal(String),
    Unresolved(String),
}

impl SpringPath {
    pub fn as_literal(&self) -> Option<&str> {
        match self {
            Self::Literal(s) => Some(s),
            Self::Unresolved(_) => None,
        }
    }
    pub fn expression(&self) -> Option<&str> {
        match self {
            Self::Unresolved(s) => Some(s),
            Self::Literal(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct JavaMember {
    pub lineno: usize,
    pub kind: String,
    pub name: String,
    pub class_prefixes: Vec<SpringPath>,
    pub end_line: usize,
    pub ann_entries: Vec<(usize, String)>,
}

pub fn join_spring_paths(prefix: &str, subpath: &str) -> String {
    let p = prefix.trim();
    let s = subpath.trim();
    if p.is_empty() {
        return if s.starts_with('/') {
            s.to_string()
        } else if s.is_empty() {
            "/".into()
        } else {
            format!("/{s}")
        };
    }
    if s.is_empty() {
        return if p.starts_with('/') { p.to_string() } else { format!("/{p}") };
    }
    let left = format!("/{}", p.trim_start_matches('/'));
    let left = left.trim_end_matches('/');
    let right = s.trim_start_matches('/');
    let joined = if right.is_empty() {
        left.to_string()
    } else {
        format!("{left}/{right}")
    };
    if joined.is_empty() { "/".into() } else { joined }
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c == '_' || c.is_alphabetic() => chars.all(|c| c == '_' || c.is_alphanumeric()),
        _ => false,
    }
}

fn prev_char(s: &str, byte_idx: usize) -> Option<char> {
    s.get(..byte_idx).and_then(|p| p.chars().next_back())
}

fn lookbehind_ok(s: &str, start: usize, forbidden: impl Fn(char) -> bool) -> bool {
    prev_char(s, start).map(|c| !forbidden(c)).unwrap_or(true)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn unique_paths(paths: impl IntoIterator<Item = SpringPath>) -> Vec<SpringPath> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for path in paths {
        if seen.insert(path.clone()) {
            out.push(path);
        }
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JvmMaskState {
    pub in_block_comment: bool,
    pub in_text_block: bool,
    pub is_kotlin: bool,
}

pub fn mask_jvm_comments_and_strings(line: &str, in_block_comment: bool) -> (String, String, bool) {
    let (code, masked, next) = mask_jvm_comments_and_strings_state(
        line,
        JvmMaskState {
            in_block_comment,
            in_text_block: false,
            is_kotlin: false,
        },
    );
    (code, masked, next.in_block_comment)
}

pub fn mask_jvm_comments_and_strings_state(line: &str, state: JvmMaskState) -> (String, String, JvmMaskState) {
    if !state.in_block_comment
        && !state.in_text_block
        && !line.contains("/*")
        && !line.contains("//")
        && !line.contains('"')
        && !line.contains('\'')
    {
        return (line.to_string(), line.to_string(), state);
    }
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let mut code_chars = Vec::with_capacity(n);
    let mut bracket_chars = Vec::with_capacity(n);
    let mut in_sq = false;
    let mut in_dq = false;
    let mut in_block = state.in_block_comment;
    let mut in_text_block = state.in_text_block;
    let mut i = 0;
    while i < n {
        let ch = chars[i];
        if in_block {
            if ch == '*' && i + 1 < n && chars[i + 1] == '/' {
                code_chars.extend([' ', ' ']);
                bracket_chars.extend([' ', ' ']);
                in_block = false;
                i += 2;
                continue;
            }
            code_chars.extend(std::iter::repeat_n(' ', ch.len_utf8()));
            bracket_chars.extend(std::iter::repeat_n(' ', ch.len_utf8()));
            i += 1;
            continue;
        }
        if in_text_block {
            if !state.is_kotlin && ch == '\\' && i + 1 < n {
                let next_ch = chars[i + 1];
                code_chars.push(ch);
                code_chars.push(next_ch);
                bracket_chars.extend(std::iter::repeat_n(' ', ch.len_utf8() + next_ch.len_utf8()));
                i += 2;
                continue;
            }
            if ch == '"' && i + 2 < n && chars[i + 1] == '"' && chars[i + 2] == '"' {
                code_chars.extend(['"', '"', '"']);
                bracket_chars.extend([' ', ' ', ' ']);
                in_text_block = false;
                i += 3;
                continue;
            }
            code_chars.push(ch);
            bracket_chars.extend(std::iter::repeat_n(' ', ch.len_utf8()));
            i += 1;
            continue;
        }
        if in_dq || in_sq {
            if ch == '\\' && i + 1 < n {
                let next_ch = chars[i + 1];
                code_chars.push(ch);
                code_chars.push(next_ch);
                bracket_chars.extend(std::iter::repeat_n(' ', ch.len_utf8() + next_ch.len_utf8()));
                i += 2;
                continue;
            }
            code_chars.push(ch);
            bracket_chars.extend(std::iter::repeat_n(' ', ch.len_utf8()));
            if (in_dq && ch == '"') || (in_sq && ch == '\'') {
                in_dq = false;
                in_sq = false;
            }
            i += 1;
            continue;
        }
        if ch == '/' && i + 1 < n {
            let nxt = chars[i + 1];
            if nxt == '*' {
                code_chars.extend([' ', ' ']);
                bracket_chars.extend([' ', ' ']);
                in_block = true;
                i += 2;
                continue;
            }
            if nxt == '/' {
                let rest = chars[i..].iter().map(|ch| ch.len_utf8()).sum();
                code_chars.extend(std::iter::repeat_n(' ', rest));
                bracket_chars.extend(std::iter::repeat_n(' ', rest));
                break;
            }
        }
        if ch == '"' && i + 2 < n && chars[i + 1] == '"' && chars[i + 2] == '"' {
            in_text_block = true;
            code_chars.extend(['"', '"', '"']);
            bracket_chars.extend([' ', ' ', ' ']);
            i += 3;
            continue;
        }
        if ch == '"' {
            in_dq = true;
            code_chars.push(ch);
            bracket_chars.push(' ');
        } else if ch == '\'' {
            in_sq = true;
            code_chars.push(ch);
            bracket_chars.push(' ');
        } else {
            code_chars.push(ch);
            bracket_chars.push(ch);
        }
        i += 1;
    }
    (
        code_chars.into_iter().collect(),
        bracket_chars.into_iter().collect(),
        JvmMaskState {
            in_block_comment: in_block,
            in_text_block,
            is_kotlin: state.is_kotlin,
        },
    )
}

pub fn jvm_source_lines(lines: &[String]) -> (Vec<String>, Vec<String>) {
    jvm_source_lines_lang(lines, false)
}

pub(crate) fn jvm_source_lines_lang(lines: &[String], is_kotlin: bool) -> (Vec<String>, Vec<String>) {
    let mut code_lines = Vec::with_capacity(lines.len());
    let mut masked_lines = Vec::with_capacity(lines.len());
    let mut state = JvmMaskState {
        is_kotlin,
        ..JvmMaskState::default()
    };
    for raw in lines {
        let (code, masked, next) = mask_jvm_comments_and_strings_state(raw, state);
        state = next;
        code_lines.push(code);
        masked_lines.push(masked);
    }
    (code_lines, masked_lines)
}

fn paren_end(brackets: &str, start: usize, mut depth: i32) -> (usize, i32) {
    let chars: Vec<(usize, char)> = brackets.char_indices().collect();
    let mut idx = chars.iter().position(|(b, _)| *b >= start).unwrap_or(chars.len());
    while idx < chars.len() {
        let (pos, ch) = chars[idx];
        if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth -= 1;
            if depth == 0 {
                let end = chars.get(idx + 1).map(|(b, _)| *b).unwrap_or(brackets.len());
                return (end, 0);
            }
        }
        let _ = pos;
        idx += 1;
    }
    (brackets.len(), depth)
}

fn peel_leading_annotations(code_line: &str, bracket_line: &str) -> (Vec<String>, String, String, i32) {
    let mut peeled = Vec::new();
    let chars: Vec<(usize, char)> = code_line.char_indices().collect();
    let n = code_line.len();
    let mut pos = 0;
    while pos < n {
        while pos < n && code_line[pos..].chars().next().is_some_and(|c| c.is_whitespace()) {
            pos += code_line[pos..].chars().next().unwrap().len_utf8();
        }
        if pos >= n || !code_line[pos..].starts_with('@') {
            break;
        }
        let Some(m) = ann_name_re().find(&code_line[pos..]) else { break };
        let name = ann_name_re().captures(&code_line[pos..]).and_then(|c| c.get(1)).map(|g| g.as_str()).unwrap_or("");
        if name == "interface" {
            break;
        }
        let j = pos + m.end();
        let mut k = j;
        while k < n && code_line[k..].chars().next().is_some_and(|c| c.is_whitespace()) {
            k += code_line[k..].chars().next().unwrap().len_utf8();
        }
        if k < n && code_line[k..].starts_with('(') {
            let (end, depth) = paren_end(bracket_line, k, 0);
            peeled.push(code_line[pos..end].trim().to_string());
            if depth != 0 {
                return (peeled, String::new(), String::new(), depth);
            }
            pos = end;
        } else {
            peeled.push(code_line[pos..j].trim().to_string());
            pos = j;
        }
        let _ = chars;
    }
    (peeled, code_line[pos..].to_string(), bracket_line.get(pos..).unwrap_or("").to_string(), 0)
}

pub fn parse_spring_properties(lines: &[String]) -> HashSet<String> {
    let mut keys = HashSet::new();
    for raw in lines {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        if let Some(caps) = props_key_re().captures(line) {
            keys.insert(caps[1].to_string());
        }
    }
    keys
}

fn strip_yaml_comment(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut in_sq = false;
    let mut in_dq = false;
    for (i, ch) in chars.iter().enumerate() {
        if *ch == '\'' && !in_dq {
            in_sq = !in_sq;
        } else if *ch == '"' && !in_sq {
            in_dq = !in_dq;
        } else if *ch == '#' && !in_sq && !in_dq && (i == 0 || chars[i - 1].is_whitespace()) {
            return chars[..i].iter().collect();
        }
    }
    line.to_string()
}

pub fn spring_yaml_key_lines(lines: &[String]) -> HashMap<String, Vec<usize>> {
    let mut keys: HashMap<String, Vec<usize>> = HashMap::new();
    let mut stack: Vec<(i32, String)> = Vec::new();
    let mut parsed: Vec<(usize, i32, String, String)> = Vec::new();
    let mut block_indent: Option<i32> = None;
    for (idx, raw) in lines.iter().enumerate() {
        let lineno = idx + 1;
        let cleaned = strip_yaml_comment(raw);
        let cleaned = cleaned.trim_end();
        let stripped = cleaned.trim();
        if stripped.is_empty() {
            continue;
        }
        if stripped == "---" || stripped == "..." {
            parsed.push((lineno, -1, String::new(), String::new()));
            block_indent = None;
            continue;
        }
        let indent = (cleaned.len() - cleaned.trim_start().len()) as i32;
        if let Some(bi) = block_indent
            && indent > bi {
                continue;
            }
        block_indent = None;
        if stripped.starts_with('-') {
            continue;
        }
        let caps = yaml_dq_key_re()
            .captures(cleaned)
            .or_else(|| yaml_sq_key_re().captures(cleaned))
            .or_else(|| yaml_bare_key_re().captures(cleaned));
        let Some(caps) = caps else { continue };
        let val = caps.get(2).map(|m| m.as_str()).unwrap_or("").trim().to_string();
        if val.starts_with('|') || val.starts_with('>') {
            block_indent = Some(indent);
        }
        parsed.push((lineno, indent, caps[1].to_string(), val));
    }
    for index in 0..parsed.len() {
        let (lineno, indent, key, val) = parsed[index].clone();
        while stack.last().is_some_and(|(i, _)| *i >= indent) {
            stack.pop();
        }
        if key.is_empty() {
            continue;
        }
        let mut parts: Vec<&str> = stack.iter().map(|(_, p)| p.as_str()).collect();
        parts.push(&key);
        let full_key = parts.join(".");
        let child_indent = parsed.get(index + 1).map(|p| p.1).unwrap_or(-1);
        let nested = val.is_empty() && child_indent > indent;
        if nested {
            stack.push((indent, key));
            continue;
        }
        keys.entry(full_key).or_default().push(lineno);
    }
    keys
}

fn relax_segment(name: &str) -> String {
    relax_camel_re().replace_all(name, "$1-$2").replace('_', "-").to_lowercase()
}

fn props_prefix(code: &str, start: usize) -> String {
    let bytes = code.as_bytes();
    let mut i = start;
    while i < bytes.len() && (bytes[i] as char).is_whitespace() {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'(' {
        return String::new();
    }
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut buf = String::new();
    for ch in code[i..].chars() {
        buf.push(ch);
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
    }
    let inside = if buf.len() >= 2 { &buf[1..buf.len() - 1] } else { "" };
    if let Some(caps) = props_named_re().captures(inside) {
        return caps[1].to_string();
    }
    props_positional_re()
        .captures(inside)
        .map(|c| c[1].to_string())
        .unwrap_or_default()
}

fn ctor_props(header: &str, kind: &str) -> Vec<(String, String)> {
    let found: Vec<(String, String)> = kt_prop_re()
        .captures_iter(header)
        .map(|c| (c[1].to_string(), c[2].to_string()))
        .collect();
    if !found.is_empty() || kind != "record" {
        return found;
    }
    let inner = if header.len() >= 2 { &header[1..header.len() - 1] } else { header };
    record_component_re()
        .captures_iter(inner)
        .filter(|c| !matches!(&c[1], "class" | "record" | "object"))
        .map(|c| (c[2].to_string(), c[1].to_string()))
        .collect()
}

fn line_fields(line: &str) -> Vec<(String, String)> {
    let found: Vec<(String, String)> = kt_prop_re()
        .captures_iter(line)
        .map(|c| (c[1].to_string(), c[2].to_string()))
        .collect();
    if !found.is_empty() {
        return found;
    }
    let Some(m) = java_field_re().captures(line) else { return Vec::new() };
    if matches!(&m[2], "class" | "record" | "object" | "interface" | "enum" | "fun") {
        return Vec::new();
    }
    vec![(m[2].to_string(), m[1].to_string())]
}

fn body_fields(code: &str, brackets: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    let code_lines: Vec<&str> = code.split('\n').collect();
    let bracket_lines: Vec<&str> = brackets.split('\n').collect();
    let mut brace = 0i32;
    let mut paren = 0i32;
    let mut index = 0;
    while index < code_lines.len() {
        let line = code_lines[index];
        let bline = bracket_lines.get(index).copied().unwrap_or("");
        if brace == 0 && paren == 0 && type_decl_re().is_match(line) {
            let base_brace = brace;
            let base_paren = paren;
            let mut seen_inner = false;
            while index < code_lines.len() {
                let nested = bracket_lines.get(index).copied().unwrap_or("");
                for ch in nested.chars() {
                    match ch {
                        '{' => brace += 1,
                        '}' => brace -= 1,
                        '(' => paren += 1,
                        ')' => paren -= 1,
                        _ => {}
                    }
                }
                if brace > base_brace || paren > base_paren {
                    seen_inner = true;
                }
                index += 1;
                if !seen_inner || (brace <= base_brace && paren <= base_paren) {
                    break;
                }
            }
            continue;
        }
        if brace == 0 && paren == 0 {
            fields.extend(line_fields(line));
        }
        for ch in bline.chars() {
            match ch {
                '{' => brace += 1,
                '}' => brace -= 1,
                '(' => paren += 1,
                ')' => paren -= 1,
                _ => {}
            }
        }
        index += 1;
    }
    fields
}

fn brace_end(brackets: &str, open_idx: usize) -> usize {
    let mut depth = 0i32;
    for (pos, ch) in brackets.char_indices() {
        if pos < open_idx {
            continue;
        }
        if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth -= 1;
            if depth == 0 {
                return pos;
            }
        }
    }
    brackets.len()
}

fn collect_config_types(code: &str, brackets: &str) -> HashMap<String, Vec<(String, String)>> {
    let mut types = HashMap::new();
    for caps in config_type_re().captures_iter(code) {
        let name = caps[2].to_string();
        if types.contains_key(&name) {
            continue;
        }
        let kind = caps[1].to_string();
        let pos = caps.get(0).unwrap().end();
        let mut cursor = pos;
        while cursor < brackets.len() && brackets[cursor..].chars().next().is_some_and(|c| c.is_whitespace()) {
            cursor += brackets[cursor..].chars().next().unwrap().len_utf8();
        }
        let mut props = Vec::new();
        let mut header_end = pos;
        if cursor < brackets.len() && brackets[cursor..].starts_with('(') {
            let (end, _) = paren_end(brackets, cursor, 0);
            header_end = end;
            props.extend(ctor_props(&code[cursor..header_end.min(code.len())], &kind));
        }
        let brace = brackets[header_end.min(brackets.len())..].find('{').map(|i| header_end + i);
        let gap = match brace {
            Some(b) if b <= code.len() => &code[header_end.min(code.len())..b],
            _ => "",
        };
        if brace.is_none() || gap_stop_re().is_match(gap) {
            types.insert(name, props);
            continue;
        }
        let brace = brace.unwrap();
        let body_end = brace_end(brackets, brace);
        let body_code = if brace < code.len() && body_end <= code.len() {
            &code[brace + 1..body_end]
        } else {
            ""
        };
        let body_br = if brace < brackets.len() && body_end <= brackets.len() {
            &brackets[brace + 1..body_end]
        } else {
            ""
        };
        props.extend(body_fields(body_code, body_br));
        types.insert(name, props);
    }
    types
}

fn field_paths(type_name: &str, types: &HashMap<String, Vec<(String, String)>>, seen: &HashSet<String>) -> Vec<Vec<String>> {
    if seen.contains(type_name) {
        return Vec::new();
    }
    let mut nested = seen.clone();
    nested.insert(type_name.to_string());
    let mut paths = Vec::new();
    for (field, typ) in types.get(type_name).into_iter().flatten() {
        if types.contains_key(typ) && !SIMPLE_CONFIG_TYPES.contains(&typ.as_str()) {
            for child in field_paths(typ, types, &nested) {
                let mut path = vec![field.clone()];
                path.extend(child);
                paths.push(path);
            }
        } else {
            paths.push(vec![field.clone()]);
        }
    }
    paths
}

fn leaf_key_forms(prefix: &str, parts: &[String]) -> HashSet<String> {
    let chains = [
        parts.to_vec(),
        parts.iter().map(|p| relax_segment(p)).collect::<Vec<_>>(),
        parts.iter().map(|p| relax_segment(p).replace('-', "_")).collect::<Vec<_>>(),
    ];
    let mut prefixes = vec![prefix.to_string()];
    let relaxed = prefix
        .split('.')
        .filter(|p| !p.is_empty())
        .map(relax_segment)
        .collect::<Vec<_>>()
        .join(".");
    let underscored = relaxed.replace('-', "_");
    for extra in [relaxed, underscored] {
        if !extra.is_empty() && !prefixes.contains(&extra) {
            prefixes.push(extra);
        }
    }
    let mut out = HashSet::new();
    for pre in prefixes {
        for chain in &chains {
            out.insert(format!("{pre}.{}", chain.join(".")));
        }
    }
    out
}

pub fn configuration_property_keys(lines: &[String]) -> HashSet<String> {
    configuration_property_keys_lang(lines, false)
}

pub fn configuration_property_keys_lang(lines: &[String], is_kotlin: bool) -> HashSet<String> {
    if !lines.iter().any(|l| l.contains("ConfigurationProperties")) {
        return HashSet::new();
    }
    let (code_lines, bracket_lines) = jvm_source_lines_lang(lines, is_kotlin);
    let code = code_lines.join("\n");
    let brackets = bracket_lines.join("\n");
    let types = collect_config_types(&code, &brackets);
    let mut keys = HashSet::new();
    for m in configuration_properties_re().find_iter(&code) {
        let prefix = props_prefix(&code, m.end());
        if prefix.is_empty() || prefix.contains("${") {
            continue;
        }
        let mut tail_end = (m.end() + 800).min(code.len());
        while tail_end > m.end() && !code.is_char_boundary(tail_end) {
            tail_end -= 1;
        }
        let Some(declared) = class_name_re().captures(&code[m.end()..tail_end]) else { continue };
        for parts in field_paths(&declared[1], &types, &HashSet::new()) {
            keys.extend(leaf_key_forms(&prefix, &parts));
        }
    }
    keys
}

pub fn conditional_property_reads(lines: &[String]) -> Vec<(usize, String)> {
    conditional_property_reads_lang(lines, false)
}

pub fn conditional_property_reads_lang(lines: &[String], is_kotlin: bool) -> Vec<(usize, String)> {
    let (code_lines, masks) = jvm_source_lines_lang(lines, is_kotlin);
    let code = code_lines.join("\n");
    let masked = masks.join("\n");
    let newlines: Vec<usize> = code.match_indices('\n').map(|(i, _)| i).collect();
    let mut out = Vec::new();
    for annotation in conditional_property_re().find_iter(&masked) {
        let (end, depth) = paren_end(&masked, annotation.end().saturating_sub(1), 0);
        if depth != 0 {
            continue;
        }
        let start = annotation.end();
        if start > code.len() || end == 0 || end - 1 > code.len() {
            continue;
        }
        let args = &code[start..end - 1];
        let masked_args = &masked[start.min(masked.len())..(end - 1).min(masked.len())];
        let mut names = HashSet::new();
        let mut prefix = String::new();
        let mut broke = false;
        for arg in conditional_arg_re().captures_iter(masked_args) {
            let arg_end = arg.get(0).unwrap().end();
            let value = match_conditional_value(&args[arg_end.min(args.len())..]);
            if &arg[1] == "prefix" {
                match value.as_ref().and_then(|v| v.1.clone()) {
                    Some(v) => {
                        prefix = if v.is_empty() { String::new() } else { format!("{}.", v.trim_end_matches('.')) };
                    }
                    None => {
                        broke = true;
                        break;
                    }
                }
            } else if let Some((raw, inner)) = value {
                let items: Vec<String> = if inner.is_some() {
                    vec![raw]
                } else {
                    let trimmed = raw[1..raw.len().saturating_sub(1)].trim_end().trim_end_matches(',');
                    trimmed.split(',').map(|s| s.to_string()).collect()
                };
                if items.iter().all(|item| property_key_literal_re().is_match(item.trim())) {
                    for item in items {
                        let t = item.trim();
                        names.insert(t[1..t.len() - 1].to_string());
                    }
                }
            }
        }
        if broke {
            continue;
        }
        if names.is_empty()
            && let Some((_, Some(v))) = match_conditional_value(args) {
                names.insert(v);
            }
        let lineno = newlines.partition_point(|&v| v <= annotation.start()) + 1;
        let mut sorted: Vec<_> = names.into_iter().collect();
        sorted.sort();
        for name in sorted {
            out.push((lineno, format!("{prefix}{name}")));
        }
    }
    out
}

fn match_conditional_value(s: &str) -> Option<(String, Option<String>)> {
    let caps = conditional_value_re().captures(s)?;
    let whole = caps.get(0)?;
    let rest = &s[whole.end()..];
    if !(rest.is_empty() || rest.starts_with(',')) {
        return None;
    }
    Some((caps[1].to_string(), caps.get(2).map(|m| m.as_str().to_string())))
}

fn class_strings(lines: &[String], start: usize, is_kotlin: bool) -> HashMap<String, String> {
    let mut fields = HashMap::new();
    let mut depth = 0i32;
    let mut mask_state = JvmMaskState {
        is_kotlin,
        ..JvmMaskState::default()
    };
    for line in lines.iter().skip(start) {
        let (code, brackets, next) = mask_jvm_comments_and_strings_state(line, mask_state);
        mask_state = next;
        if depth == 1
            && let Some(field) = string_field_re().captures(&code) {
                fields.insert(field[1].to_string(), field[2].to_string());
            }
        depth += brackets.chars().filter(|c| *c == '{').count() as i32;
        depth -= brackets.chars().filter(|c| *c == '}').count() as i32;
        if depth <= 0 && brackets.contains('}') {
            break;
        }
    }
    fields
}

pub(crate) fn resolve_mapping(ann: &str, fields: &HashMap<String, String>) -> String {
    if fields.is_empty() || !spring_method_map_re().is_match(ann) {
        return ann.to_string();
    }
    mapping_token_re()
        .replace_all(ann, |caps: &regex::Captures| {
            let tok = caps.get(0).unwrap().as_str();
            fields.get(tok).cloned().unwrap_or_else(|| tok.to_string())
        })
        .into_owned()
}

pub fn extract_spring_mapping_specs(ann_text: &str, default_method: Option<&str>) -> Vec<(String, SpringPath)> {
    let mut out = Vec::new();
    for m in spring_method_map_re().captures_iter(ann_text) {
        let kind = m.get(1).or_else(|| m.get(2)).unwrap().as_str().to_uppercase();
        let args = m.get(3).map(|g| g.as_str()).unwrap_or("").trim();
        let methods = if kind == "REQUEST" || kind == "HTTP" {
            let found: Vec<String> = req_method_re().captures_iter(args).map(|c| c[1].to_string()).collect();
            if !found.is_empty() {
                found
            } else if kind == "HTTP" {
                let by_str: Vec<String> = http_exchange_method_re()
                    .captures_iter(args)
                    .map(|c| c[1].to_string())
                    .collect();
                if !by_str.is_empty() {
                    by_str
                } else if let Some(d) = default_method {
                    vec![d.to_string()]
                } else {
                    vec!["ANY".into()]
                }
            } else if let Some(d) = default_method {
                vec![d.to_string()]
            } else {
                vec!["ANY".into()]
            }
        } else {
            vec![kind]
        };
        let named = path_arg_re().find(args);
        let value = if let Some(n) = named { &args[n.end()..] } else { args };
        let paths = if value.is_empty() || (named.is_none() && word_eq_re().is_match(value)) {
            vec![SpringPath::Literal(String::new())]
        } else {
            let mut value = named_attr_split_re().splitn(value, 2).next().unwrap_or(value).trim().to_string();
            if let Some(inner) = value
                .strip_prefix('{')
                .and_then(|s| s.strip_suffix('}'))
                .or_else(|| value.strip_prefix('[').and_then(|s| s.strip_suffix(']')))
            {
                value = inner.to_string();
            }
            let mut paths = Vec::new();
            for token in path_token_re().find_iter(&value) {
                let tok = token.as_str().trim();
                if let Some(lit) = quoted_str_re().captures(tok) {
                    paths.push(SpringPath::Literal(lit[1].to_string()));
                } else {
                    paths.push(SpringPath::Unresolved(tok.to_string()));
                }
            }
            paths
        };
        for path in paths {
            for verb in &methods {
                out.push((verb.clone(), path.clone()));
            }
        }
    }
    out
}

pub fn kotlin_string_constants(lines: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut package = String::new();
    let mut owner = String::new();
    let mut depth = 0i32;
    let (code, masks) = jvm_source_lines_lang(lines, true);
    let nonempty: Vec<usize> = code.iter().enumerate().filter(|(_, l)| !l.trim().is_empty()).map(|(i, _)| i).collect();
    for (index, &i) in nonempty.iter().enumerate() {
        let line = &code[i];
        let mask = &masks[i];
        if depth == 0 {
            owner.clear();
            if let Some(m) = kotlin_package_re().captures(line) {
                package = format!("{}.", &m[1]);
            } else if let Some(m) = kotlin_object_re().captures(mask) {
                owner = format!("{}.", &m[1]);
            }
        }
        if (depth == 0 || (depth == 1 && !owner.is_empty()))
            && let Some(m) = kotlin_const_re().captures(line) {
                let next_ok = index + 1 == nonempty.len() || !code[nonempty[index + 1]].trim_start().starts_with('+');
                if next_ok {
                    out.push((format!("{package}{owner}{}", &m[1]), m[2].to_string()));
                }
            }
        depth += mask.chars().filter(|c| *c == '{').count() as i32;
        depth -= mask.chars().filter(|c| *c == '}').count() as i32;
    }
    out
}

pub fn index_kotlin_string_constants(files: &[String], cache: &mut FileCache) -> HashMap<String, Vec<String>> {
    let mut constants: HashMap<String, Vec<String>> = HashMap::new();
    for fp in files {
        if fp.ends_with(".kt") && const_val_re().is_match(&cache.read_text(fp)) {
            for (name, value) in kotlin_string_constants(&cache.read_lines(fp)) {
                constants.entry(name).or_default().push(value);
            }
        }
    }
    constants
}

pub fn kotlin_mapping_imports(lines: &[String], constants: &HashMap<String, Vec<String>>) -> HashMap<String, String> {
    let mut fields = HashMap::new();
    for line in jvm_source_lines_lang(lines, true).0 {
        if let Some(m) = kotlin_import_re().captures(&line) {
            let target = m[1].to_string();
            let alias = m.get(2).map(|g| g.as_str().to_string());
            let short = alias.unwrap_or_else(|| target.rsplit('.').next().unwrap_or(&target).to_string());
            if let Some(values) = constants.get(&target)
                && values.len() == 1 {
                    fields.insert(short.clone(), values[0].clone());
                }
            let prefix = format!("{target}.");
            for (name, values) in constants {
                if values.len() == 1 && name.starts_with(&prefix) {
                    fields.insert(format!("{short}{}", &name[target.len()..]), values[0].clone());
                }
            }
        }
    }
    fields
}

fn java_block_end(lines: &[String], start_idx: usize, is_kotlin: bool) -> usize {
    let mut brace_depth = 0i32;
    let mut paren_depth = 0i32;
    let mut seen_open = false;
    let mut state = JvmMaskState {
        is_kotlin,
        ..JvmMaskState::default()
    };
    for idx in start_idx..lines.len() {
        let (_, cleaned, next) = mask_jvm_comments_and_strings_state(&lines[idx], state);
        state = next;
        for ch in cleaned.chars() {
            if ch == '(' {
                paren_depth += 1;
            } else if ch == ')' {
                paren_depth = (paren_depth - 1).max(0);
            } else if ch == '{' {
                brace_depth += 1;
                seen_open = true;
            } else if ch == '}' {
                brace_depth -= 1;
                if seen_open && brace_depth <= 0 {
                    return idx + 1;
                }
            } else if ch == ';' && !seen_open && paren_depth <= 0 {
                return idx + 1;
            }
        }
        if !seen_open && paren_depth <= 0 && idx == start_idx && cleaned.contains('=') && !cleaned.contains('{')
            && !lines[idx].trim_end().ends_with('=') {
                return idx + 1;
            }
        if !seen_open && paren_depth <= 0 && cleaned.trim_end().ends_with(')') && !cleaned.contains('{') {
            let mut nxt = String::new();
            for line in lines.iter().take(lines.len().min(idx + 4)).skip(idx + 1) {
                let s = line.trim();
                if !s.is_empty() && !s.starts_with("//") {
                    nxt = s.to_string();
                    break;
                }
            }
            if !nxt.starts_with('{') && !nxt.starts_with(':') && !nxt.starts_with('=') && !nxt.starts_with('.') {
                return idx + 1;
            }
        }
    }
    start_idx + 1
}

fn match_jvm_class(line: &str) -> Option<(String, String, String)> {
    if let Some(c) = java_class_re().captures(line) {
        return Some((c[1].to_string(), c[2].to_string(), c.get(0).unwrap().as_str().to_string()));
    }
    kotlin_class_re()
        .captures(line)
        .map(|c| (c[1].to_string(), c[2].to_string(), c.get(0).unwrap().as_str().to_string()))
}

pub fn iter_java_members(lines: &[String], include_end: bool, mapping_imports: Option<&HashMap<String, String>>) -> Vec<JavaMember> {
    iter_java_members_lang(lines, include_end, mapping_imports, false)
}

pub fn iter_java_members_lang(
    lines: &[String],
    include_end: bool,
    mapping_imports: Option<&HashMap<String, String>>,
    is_kotlin: bool,
) -> Vec<JavaMember> {
    let mut out = Vec::new();
    let mut pending_anns: Vec<(usize, String)> = Vec::new();
    let mut in_ann_parens = 0i32;
    let mut brace_depth = 0i32;
    type ClassFrame = (i32, String, Vec<SpringPath>, HashMap<String, String>);
    let mut class_stack: Vec<ClassFrame> = Vec::new();
    let has_fields = lines.iter().any(|l| l.contains("Mapping") || l.contains("Exchange")) && lines.iter().any(|l| string_field_re().is_match(l));
    let mut pending_class: Option<ClassFrame> = None;
    let mut mask_state = JvmMaskState {
        is_kotlin,
        ..JvmMaskState::default()
    };

    let advance = |delta: i32, brace_depth: &mut i32, pending_class: &mut Option<ClassFrame>, class_stack: &mut Vec<ClassFrame>| {
        let prev = *brace_depth;
        *brace_depth += delta;
        if let Some(pc) = pending_class.clone()
            && *brace_depth > prev && prev == pc.0 {
                class_stack.push((*brace_depth, pc.1, pc.2, pc.3));
                *pending_class = None;
            }
    };

    for (idx, raw) in lines.iter().enumerate() {
        let lineno = idx + 1;
        let was_in_text_block = mask_state.in_text_block;
        let (mut code_line, mut bracket_line, next_state) = mask_jvm_comments_and_strings_state(raw, mask_state);
        mask_state = next_state;
        if was_in_text_block {
            if mask_state.in_text_block {
                continue;
            }
            if in_ann_parens == 0 {
                let delta = bracket_line.chars().filter(|c| *c == '{').count() as i32
                    - bracket_line.chars().filter(|c| *c == '}').count() as i32;
                advance(delta, &mut brace_depth, &mut pending_class, &mut class_stack);
                if bracket_line.contains(';') {
                    pending_anns.clear();
                }
                continue;
            }
        }
        let mut stripped = code_line.trim().to_string();
        if stripped.is_empty() {
            continue;
        }
        while class_stack.last().is_some_and(|c| brace_depth < c.0) {
            class_stack.pop();
        }
        if in_ann_parens > 0 && !pending_anns.is_empty() {
            let (prev_ln, prev_txt) = pending_anns.last().cloned().unwrap();
            let (end, depth) = paren_end(&bracket_line, 0, in_ann_parens);
            in_ann_parens = depth;
            pending_anns.last_mut().unwrap().1 = format!("{prev_txt} {}", code_line[..end.min(code_line.len())].trim());
            let _ = prev_ln;
            code_line = code_line.get(end..).unwrap_or("").to_string();
            bracket_line = bracket_line.get(end..).unwrap_or("").to_string();
            stripped = code_line.trim().to_string();
            if stripped.is_empty() {
                continue;
            }
        }
        if stripped.starts_with('@') {
            let (peeled, rem_code, rem_bracket, open_parens) = peel_leading_annotations(&code_line, &bracket_line);
            for p_ann in peeled {
                pending_anns.push((lineno, p_ann));
            }
            if open_parens > 0 {
                in_ann_parens = open_parens;
                continue;
            }
            if rem_code.trim().is_empty() {
                continue;
            }
            code_line = rem_code;
            bracket_line = rem_bracket;
            stripped = code_line.trim().to_string();
        }
        let delta = bracket_line.chars().filter(|c| *c == '{').count() as i32 - bracket_line.chars().filter(|c| *c == '}').count() as i32;
        let has_open_brace = bracket_line.contains('{');
        let has_semi = bracket_line.contains(';');

        if let Some((mut kind, name, matched)) = match_jvm_class(&code_line) {
            if kind == "class" && data_class_re().is_match(&matched) {
                kind = "data class".into();
            }
            let end = if include_end { java_block_end(lines, idx, is_kotlin) } else { lineno };
            let mut fields = if has_fields { class_strings(lines, idx, is_kotlin) } else { HashMap::new() };
            let extras: Vec<(String, String)> = fields.iter().map(|(f, v)| (format!("{name}.{f}"), v.clone())).collect();
            fields.extend(extras);
            if let Some(imports) = mapping_imports {
                let mut merged = imports.clone();
                merged.extend(fields);
                fields = merged;
            }
            let ann_blob = pending_anns.iter().map(|(_, txt)| resolve_mapping(txt, &fields)).collect::<Vec<_>>().join(" ");
            let class_specs = extract_spring_mapping_specs(&ann_blob, None);
            let mut class_prefixes = unique_paths(class_specs.into_iter().map(|(_, p)| p));
            if class_prefixes.is_empty() {
                class_prefixes.push(SpringPath::Literal(String::new()));
            }
            out.push(JavaMember {
                lineno,
                kind,
                name: name.clone(),
                class_prefixes: class_prefixes.clone(),
                end_line: end,
                ann_entries: pending_anns.clone(),
            });
            pending_anns.clear();
            pending_class = None;
            let outer = brace_depth;
            advance(delta, &mut brace_depth, &mut pending_class, &mut class_stack);
            if brace_depth > outer {
                class_stack.push((outer + 1, name, class_prefixes, fields));
            } else if !has_open_brace && !has_semi {
                pending_class = Some((outer, name, class_prefixes, fields));
            }
            continue;
        }

        if !pending_anns.is_empty() && !class_stack.is_empty() {
            let fields = class_stack.last().unwrap().3.clone();
            pending_anns = pending_anns.into_iter().map(|(ln, txt)| (ln, resolve_mapping(&txt, &fields))).collect();
        }

        if let Some(kfm) = kotlin_fun_re().captures(&code_line)
            && (brace_depth == 0 || class_stack.last().is_some_and(|c| brace_depth == c.0)) {
                if pending_class.as_ref().is_some_and(|pc| brace_depth == pc.0) {
                    pending_class = None;
                }
                let mname = kfm[1].trim_matches('`').to_string();
                let end = if include_end { java_block_end(lines, idx, is_kotlin) } else { lineno };
                if let Some(cls) = class_stack.last().filter(|c| brace_depth == c.0) {
                    out.push(JavaMember {
                        lineno,
                        kind: "method".into(),
                        name: format!("{}.{}", cls.1, mname),
                        class_prefixes: cls.2.clone(),
                        end_line: end,
                        ann_entries: pending_anns.clone(),
                    });
                } else {
                    out.push(JavaMember {
                        lineno,
                        kind: "fn".into(),
                        name: mname,
                        class_prefixes: vec![SpringPath::Literal(String::new())],
                        end_line: end,
                        ann_entries: pending_anns.clone(),
                    });
                }
                pending_anns.clear();
                advance(delta, &mut brace_depth, &mut pending_class, &mut class_stack);
                continue;
            }

        let in_class_body = class_stack.last().is_some_and(|c| brace_depth == c.0);
        if in_class_body && !code_line.split('(').next().unwrap_or("").contains('=')
            && let Some(mm) = java_method_re().captures(&code_line) {
                let mname = mm[1].to_string();
                let cls = class_stack.last().unwrap();
                let before = &code_line[..mm.get(1).unwrap().start()];
                if !JAVA_CONTROL.contains(&mname.as_str()) && (mname == cls.1 || !before.trim().is_empty()) {
                    let end = if include_end { java_block_end(lines, idx, is_kotlin) } else { lineno };
                    out.push(JavaMember {
                        lineno,
                        kind: "method".into(),
                        name: format!("{}.{}", cls.1, mname),
                        class_prefixes: cls.2.clone(),
                        end_line: end,
                        ann_entries: pending_anns.clone(),
                    });
                    pending_anns.clear();
                    advance(delta, &mut brace_depth, &mut pending_class, &mut class_stack);
                    continue;
                }
            }

        pending_anns.clear();
        advance(delta, &mut brace_depth, &mut pending_class, &mut class_stack);
        let _ = stripped;
    }
    out
}

fn operators(lines: &[String], masked: &[String], start: usize, end: usize) -> Vec<Value> {
    let mut ops: Vec<Map<String, Value>> = Vec::new();
    let mut pending: Vec<Option<usize>> = Vec::new();
    for line in start..=end {
        if line == 0 || line > masked.len() {
            continue;
        }
        let brackets = &masked[line - 1];
        let mut matches = HashMap::new();
        for m in operator_re().captures_iter(brackets) {
            let whole = m.get(0).unwrap();
            matches.insert(whole.end() - 1, m[1].to_string());
        }
        if matches.is_empty() && pending.is_empty() {
            continue;
        }
        for token in bracket_tok_re().find_iter(brackets) {
            let ch = token.as_str();
            if ch == "(" || ch == "{" {
                let mut op_idx = None;
                if let Some(name) = matches.get(&token.start()) {
                    let mut op = Map::new();
                    op.insert("name".into(), json!(name));
                    op.insert("line".into(), json!(line));
                    op.insert("text".into(), json!(lines[line - 1].trim()));
                    ops.push(op);
                    op_idx = Some(ops.len() - 1);
                }
                pending.push(op_idx);
            } else if let Some(slot) = pending.pop()
                && let Some(i) = slot {
                    let op_line = ops[i].get("line").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    if line > op_line {
                        ops[i].insert("end".into(), json!(line));
                    }
                }
        }
    }
    ops.into_iter().map(Value::Object).collect()
}

#[derive(Clone, Debug)]
struct XmlElem {
    tag: String,
    text: String,
    children: Vec<XmlElem>,
}

impl XmlElem {
    fn find<'a>(&'a self, tag: &str) -> Option<&'a XmlElem> {
        self.children.iter().find(|c| c.tag == tag)
    }
    fn findall<'a>(&'a self, path: &str) -> Vec<&'a XmlElem> {
        let mut nodes = vec![self];
        for part in path.split('/') {
            let mut next = Vec::new();
            for node in nodes {
                if part == "*" {
                    next.extend(node.children.iter());
                } else {
                    next.extend(node.children.iter().filter(|c| c.tag == part));
                }
            }
            nodes = next;
        }
        nodes
    }
    fn findtext(&self, tag: &str) -> String {
        self.find(tag).map(|n| n.text.clone()).unwrap_or_default()
    }
    fn iter_tag<'a>(&'a self, tag: &str, out: &mut Vec<&'a XmlElem>) {
        if self.tag == tag {
            out.push(self);
        }
        for child in &self.children {
            child.iter_tag(tag, out);
        }
    }
}

fn local_tag(name: &str) -> String {
    name.rsplit('}').next().unwrap_or(name).rsplit(':').next().unwrap_or(name).to_string()
}

fn parse_xml(text: &str) -> Option<XmlElem> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    skip_xml_misc(&chars, &mut i);
    let root = parse_xml_elem(&chars, &mut i)?;
    skip_xml_misc(&chars, &mut i);
    if i != chars.len() {
        return None;
    }
    Some(root)
}

fn skip_xml_misc(chars: &[char], i: &mut usize) {
    loop {
        while *i < chars.len() && chars[*i].is_whitespace() {
            *i += 1;
        }
        if chars.get(*i) == Some(&'<') && chars.get(*i + 1) == Some(&'!') && chars.get(*i + 2) == Some(&'-') && chars.get(*i + 3) == Some(&'-') {
            *i += 4;
            while *i + 2 < chars.len() && !(chars[*i] == '-' && chars[*i + 1] == '-' && chars[*i + 2] == '>') {
                *i += 1;
            }
            *i = (*i + 3).min(chars.len());
            continue;
        }
        if chars.get(*i) == Some(&'<') && chars.get(*i + 1) == Some(&'?') {
            *i += 2;
            while *i + 1 < chars.len() && !(chars[*i] == '?' && chars[*i + 1] == '>') {
                *i += 1;
            }
            *i = (*i + 2).min(chars.len());
            continue;
        }
        if chars.get(*i) == Some(&'<') && chars.get(*i + 1) == Some(&'!') {
            *i += 2;
            while *i < chars.len() && chars[*i] != '>' {
                *i += 1;
            }
            *i = (*i + 1).min(chars.len());
            continue;
        }
        break;
    }
}

fn parse_xml_elem(chars: &[char], i: &mut usize) -> Option<XmlElem> {
    skip_xml_misc(chars, i);
    if chars.get(*i) != Some(&'<') || chars.get(*i + 1) == Some(&'/') {
        return None;
    }
    *i += 1;
    let start = *i;
    while *i < chars.len() && !chars[*i].is_whitespace() && chars[*i] != '>' && chars[*i] != '/' {
        *i += 1;
    }
    if start == *i {
        return None;
    }
    let raw_name: String = chars[start..*i].iter().collect();
    let tag = local_tag(&raw_name);
    let mut quote: Option<char> = None;
    while *i < chars.len() {
        let ch = chars[*i];
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            *i += 1;
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            *i += 1;
            continue;
        }
        if ch == '>' || ch == '/' {
            break;
        }
        *i += 1;
    }
    let mut self_close = false;
    if chars.get(*i) == Some(&'/') {
        self_close = true;
        *i += 1;
    }
    if chars.get(*i) != Some(&'>') {
        return None;
    }
    *i += 1;
    if self_close {
        return Some(XmlElem { tag, text: String::new(), children: Vec::new() });
    }
    let mut text = String::new();
    let mut children = Vec::new();
    let mut seen_child = false;
    loop {
        if *i >= chars.len() {
            return None;
        }
        if chars[*i] == '<' {
            if chars.get(*i + 1) == Some(&'/') {
                *i += 2;
                let cstart = *i;
                while *i < chars.len() && chars[*i] != '>' {
                    *i += 1;
                }
                let close: String = chars[cstart..*i].iter().collect();
                if local_tag(close.trim()) != tag {
                    return None;
                }
                if chars.get(*i) != Some(&'>') {
                    return None;
                }
                *i += 1;
                return Some(XmlElem { tag, text: text.trim().to_string(), children });
            }
            if chars.get(*i + 1) == Some(&'!') || chars.get(*i + 1) == Some(&'?') {
                skip_xml_misc(chars, i);
                continue;
            }
            let child = parse_xml_elem(chars, i)?;
            children.push(child);
            seen_child = true;
        } else {
            if !seen_child {
                text.push(chars[*i]);
            }
            *i += 1;
        }
    }
}

pub fn maven_entries(text: &str, rel: &str) -> Vec<MavenEntry> {
    let Some(project) = parse_xml(text) else { return Vec::new() };
    let clean = xml_comment_re().replace_all(text, |caps: &regex::Captures| "\n".repeat(caps[0].matches('\n').count())).into_owned();
    let tags: Vec<_> = artifact_tag_re().find_iter(&clean).collect();
    let mut nodes = Vec::new();
    project.iter_tag("artifactId", &mut nodes);
    let mut locations: HashMap<usize, usize> = HashMap::new();
    let mut line = 1usize;
    let mut offset = 0usize;
    for (idx, tag) in tags.iter().enumerate() {
        if idx >= nodes.len() {
            break;
        }
        line += clean[offset..tag.start()].matches('\n').count();
        offset = tag.start();
        locations.insert(idx, line);
    }
    let mut result = Vec::new();
    for path in ["dependencies/dependency", "build/plugins/plugin"] {
        for (node_i, node) in project.findall(path).into_iter().enumerate() {
            let Some(artifact) = node.find("artifactId") else { continue };
            if artifact.text.trim().is_empty() {
                continue;
            }
            let mut artifact_nodes = Vec::new();
            project.iter_tag("artifactId", &mut artifact_nodes);
            let loc_idx = artifact_nodes.iter().position(|n| std::ptr::eq(*n, artifact));
            let mut source_roots = BTreeMap::new();
            let mut executions = vec![node];
            executions.extend(node.findall("executions/execution"));
            for execution in executions {
                let sources: Vec<String> = execution
                    .findall("configuration/sourceDirs/*")
                    .into_iter()
                    .filter(|src| !src.text.trim().is_empty())
                    .map(|src| src.text.trim().strip_prefix("${project.basedir}/").unwrap_or(src.text.trim()).to_string())
                    .collect();
                if !sources.is_empty() {
                    let key = {
                        let id = execution.findtext("id");
                        if !id.is_empty() {
                            id
                        } else {
                            let phase = execution.findtext("phase");
                            if !phase.is_empty() { phase } else { "default".into() }
                        }
                    };
                    source_roots.insert(key, sources);
                }
            }
            result.push(MavenEntry {
                kind: node.tag.clone(),
                name: artifact.text.trim().to_string(),
                file: rel.to_string(),
                line: loc_idx.and_then(|i| locations.get(&i).copied()).unwrap_or(1),
                group: node.findtext("groupId"),
                source_roots,
            });
            let _ = node_i;
        }
    }
    result
}

pub fn outline_java(lines: &[String], mapping_imports: Option<&HashMap<String, String>>) -> Vec<OutlineItem> {
    outline_java_lang(lines, mapping_imports, false)
}

pub(crate) struct ResolvedJvmClass {
    pub(crate) prefixes: Vec<SpringPath>,
    pub(crate) anns: Vec<(usize, String)>,
    pub(crate) fields: HashMap<String, String>,
}

pub(crate) fn resolve_jvm_class_prefixes(
    ann_entries: &[(usize, String)],
    class_name: &str,
    lines: &[String],
    start_idx: usize,
    mapping_imports: Option<&HashMap<String, String>>,
    is_kotlin: bool,
) -> ResolvedJvmClass {
    let mut fields = class_strings(lines, start_idx, is_kotlin);
    let extras: Vec<(String, String)> = fields
        .iter()
        .map(|(f, v)| (format!("{class_name}.{f}"), v.clone()))
        .collect();
    fields.extend(extras);
    if let Some(imports) = mapping_imports {
        let mut merged = imports.clone();
        merged.extend(fields);
        fields = merged;
    }
    let resolved: Vec<(usize, String)> = ann_entries
        .iter()
        .map(|(ln, txt)| (*ln, resolve_mapping(txt, &fields)))
        .collect();
    let ann_blob = resolved
        .iter()
        .map(|(_, txt)| txt.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let class_specs = extract_spring_mapping_specs(&ann_blob, None);
    let mut class_prefixes = unique_paths(class_specs.into_iter().map(|(_, p)| p));
    if class_prefixes.is_empty() {
        class_prefixes.push(SpringPath::Literal(String::new()));
    }
    ResolvedJvmClass {
        prefixes: class_prefixes,
        anns: resolved,
        fields,
    }
}

pub(crate) fn build_jvm_outline_items(
    members: Vec<JavaMember>,
    lines: &[String],
    is_kotlin: bool,
) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    let masked = jvm_source_lines_lang(lines, is_kotlin).1;
    for member in members {
        let ann_blob = member.ann_entries.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(" ");
        if member.kind != "method" && member.kind != "fn" {
            let mut badges: Vec<String> = SPRING_CLASS_BADGE_ANNS.iter().filter(|a| ann_blob.contains(*a)).map(|s| s.to_string()).collect();
            badges.extend(member.class_prefixes.iter().filter_map(|p| p.as_literal()).filter(|p| !p.is_empty()).map(|s| s.to_string()));
            let mut item = OutlineItem::new(&member.kind, member.name, member.lineno, member.end_line);
            item.extra = badges.join(" ");
            items.push(item);
        } else {
            let specs = extract_spring_mapping_specs(&ann_blob, None);
            let mut badge_parts = Vec::new();
            if ann_blob.contains("@Deprecated") {
                badge_parts.push("@Deprecated".into());
            }
            for (verb, sub) in specs {
                for prefix in &member.class_prefixes {
                    let path = match (prefix.as_literal(), sub.as_literal()) {
                        (Some(p), Some(s)) => join_spring_paths(p, s),
                        _ => "(unresolved)".into(),
                    };
                    badge_parts.push(format!("{verb} {path}"));
                }
            }
            let suspend = lines.get(member.lineno - 1).is_some_and(|l| suspend_fun_re().is_match(l));
            let mut item = OutlineItem::new(&member.kind, member.name, member.lineno, member.end_line);
            item.extra = badge_parts.join(", ");
            item.suspend = suspend;
            item.operators = operators(lines, &masked, member.lineno, member.end_line);
            items.push(item);
        }
    }
    items
}

pub(crate) fn outline_java_lang(
    lines: &[String],
    mapping_imports: Option<&HashMap<String, String>>,
    is_kotlin: bool,
) -> Vec<OutlineItem> {
    let source = lines.join("\n");
    if !is_kotlin
        && let Some(items) = crate::parsers::ts_ast::outline_java_ast(&source, lines, mapping_imports)
    {
        return items;
    }
    let members = iter_java_members_lang(lines, true, mapping_imports, is_kotlin);
    build_jvm_outline_items(members, lines, is_kotlin)
}

pub fn jvm_dotted_call_pattern(query: &str, case_sensitive: bool) -> Option<Regex> {
    let parts: Vec<&str> = query.split('.').collect();
    if parts.len() < 2 || !parts.iter().all(|p| is_ident(p)) {
        return None;
    }
    let separator = r"\s*\??\.\s*";
    let receiver = parts[..parts.len() - 1].iter().map(|p| regex::escape(p)).collect::<Vec<_>>().join(separator);
    let flags = if case_sensitive { "" } else { "(?i)" };
    Regex::new(&format!(
        r"{flags}({receiver}){separator}({})\s*\(",
        regex::escape(parts[parts.len() - 1])
    ))
    .ok()
}

fn dotted_find_iter<'a>(pat: &'a Regex, source: &'a str) -> impl Iterator<Item = regex::Captures<'a>> {
    pat.captures_iter(source).filter(move |caps| {
        let start = caps.get(0).map(|m| m.start()).unwrap_or(0);
        lookbehind_ok(source, start, |c| is_word_char(c) || c == '$')
    })
}

fn query_hits_operator(query: &str, q: &str, exact: bool, case_sensitive: bool) -> bool {
    let probe = if case_sensitive { query } else { q };
    if exact {
        return OPERATOR_NAMES.iter().any(|name| if case_sensitive { *name == probe } else { name.to_lowercase() == probe });
    }
    if probe.len() < 3 {
        return false;
    }
    OPERATOR_NAMES.iter().any(|name| {
        let n = if case_sensitive { (*name).to_string() } else { name.to_lowercase() };
        n.contains(probe)
    })
}

fn field_types(masked: &[String]) -> HashMap<String, HashSet<String>> {
    let mut types: HashMap<String, HashSet<String>> = HashMap::new();
    for brackets in masked {
        for field in type_kt_re().captures_iter(brackets) {
            types.entry(field[1].to_string()).or_default().insert(field[2].to_string());
        }
        for field in type_java_re().captures_iter(brackets) {
            types.entry(field[2].to_string()).or_default().insert(field[1].to_string());
        }
    }
    types
}

fn joined_call(masked: &[String], line: usize) -> String {
    let code = masked.get(line - 1).cloned().unwrap_or_default();
    if line > 1 && code.trim_start().starts_with('.') {
        let previous = masked[line - 2].trim_end();
        if previous.chars().last().is_some_and(|c| c.is_alphanumeric()) {
            return format!("{previous}{code}");
        }
    }
    code
}

pub fn find_java_symbols(
    search: SymbolQuery<'_>,
    files: &[String],
    root: &Path,
    cache: &mut FileCache,
    covered_locs: &mut HashSet<(String, usize)>,
) -> Value {
    let SymbolQuery { query, limit, exact, case_sensitive } = search;
    let q = query.to_lowercase();
    let needle = if case_sensitive { query.to_string() } else { q.clone() };
    let match_name = |cand: &str| {
        if case_sensitive {
            if exact { cand == query } else { cand.contains(query) }
        } else {
            let cl = cand.to_lowercase();
            if exact { cl == q } else { cl.contains(&q) }
        }
    };
    let name_equals = |cand: &str| if case_sensitive { cand == query } else { cand.to_lowercase() == q };
    let wants_ops = query_hits_operator(query, &q, exact, case_sensitive);
    let wants_step = match_name("StepVerifier");
    let mut defs = Vec::new();
    let mut imports = Vec::new();
    let mut contexts = Vec::new();
    let mut methods_by_file: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    let mut lines_by_file: HashMap<String, Vec<String>> = HashMap::new();
    let mut exact_methods: Vec<(String, usize, String)> = Vec::new();
    let qualified = jvm_dotted_call_pattern(query, case_sensitive);

    for fp in files {
        let rel = rel_path(fp, root);
        let lines = cache.read_lines(fp);
        let text = cache.read_text(fp);
        let has_needle = if case_sensitive {
            lines.iter().any(|l| l.contains(&needle))
        } else {
            lines.iter().any(|l| l.to_lowercase().contains(&needle))
        };
        let qualified_hit = qualified.as_ref().is_some_and(|pat| dotted_find_iter(pat, &text).next().is_some());
        if !has_needle && !qualified_hit {
            continue;
        }
        lines_by_file.insert(rel.clone(), lines.clone());
        for member in iter_java_members_lang(&lines, false, None, rel.ends_with(".kt")) {
            let short_name = member.name.rsplit('.').next().unwrap_or(&member.name);
            if match_name(short_name) || match_name(&member.name) {
                defs.push(json!({"name": member.name, "kind": member.kind, "file": rel, "line": member.lineno}));
            }
            if member.kind != "method" && member.kind != "fn" {
                continue;
            }
            methods_by_file.entry(rel.clone()).or_default().push((member.lineno, member.name.clone()));
            if name_equals(short_name) || name_equals(&member.name) {
                exact_methods.push((rel.clone(), member.lineno, member.name.clone()));
            }
        }
        for (idx, line) in lines.iter().enumerate() {
            let hay = if case_sensitive { line.clone() } else { line.to_lowercase() };
            if !hay.contains(&needle) {
                continue;
            }
            if let Some(im) = java_import_re().captures(line) {
                let imp = im[1].to_string();
                let short_imp = imp.rsplit('.').next().unwrap_or(&imp);
                let short_hit = if case_sensitive { short_imp == query } else { short_imp.to_lowercase() == q };
                if match_name(&imp) || (exact && short_hit) {
                    imports.push(json!({"name": imp, "file": rel, "line": idx + 1}));
                }
            }
        }
    }

    let mut def_names: Vec<String> = defs.iter().filter_map(|d| d["name"].as_str().map(|n| n.rsplit('.').next().unwrap_or(n).to_string())).collect();
    def_names.sort();
    def_names.dedup();
    let mut candidates: HashMap<String, HashSet<String>> = HashMap::new();
    for definition in &defs {
        if definition["kind"] == "method"
            && let Some(name) = definition["name"].as_str() {
                candidates.entry(name.rsplit('.').next().unwrap_or(name).to_string()).or_default().insert(name.to_string());
            }
    }
    let mut calls = Vec::new();
    let call_pat = if def_names.is_empty() {
        None
    } else {
        let alt = def_names.iter().map(|n| regex::escape(n)).collect::<Vec<_>>().join("|");
        Regex::new(&format!(r"(?:`?({alt})`?\s*\(|::`?({alt})`?\b)")).ok()
    };
    let mut masks: HashMap<String, Vec<String>> = HashMap::new();

    if let Some(pat) = &qualified {
        for rel in lines_by_file.keys() {
            if !masks.contains_key(rel) {
                masks.insert(rel.clone(), jvm_source_lines_lang(&lines_by_file[rel], rel.ends_with(".kt")).1);
            }
            let source = masks[rel].join("\n");
            let newlines: Vec<usize> = source.match_indices('\n').map(|(i, _)| i).collect();
            let mut seen_lines = HashSet::new();
            for site in dotted_find_iter(pat, &source) {
                let name_start = site.get(2).map(|m| m.start()).unwrap_or(0);
                let lineno = newlines.partition_point(|&v| v <= name_start) + 1;
                if !seen_lines.insert(lineno) {
                    continue;
                }
                let receiver = site[1].chars().filter(|c| !c.is_whitespace() && *c != '?').collect::<String>();
                calls.push(json!({"name": site[2].to_string(), "receiver": receiver, "file": rel, "line": lineno}));
            }
        }
    }
    let text_pat = if exact { Some(exact_text_pattern(query, case_sensitive)) } else { None };
    let def_locs: HashSet<(String, usize)> = defs.iter().filter_map(|d| Some((d["file"].as_str()?.to_string(), d["line"].as_u64()? as usize))).collect();

    if qualified.is_none()
        && let Some(call_pat) = &call_pat {
            for (rel, lines) in &lines_by_file {
                let mut mask_state = JvmMaskState {
                    is_kotlin: rel.ends_with(".kt"),
                    ..JvmMaskState::default()
                };
                for (idx, raw_line) in lines.iter().enumerate() {
                    let lineno = idx + 1;
                    let (_code, bracket_line, next) = mask_jvm_comments_and_strings_state(raw_line, mask_state);
                    mask_state = next;
                    if def_locs.contains(&(rel.clone(), lineno)) {
                        continue;
                    }
                    let hay = if case_sensitive { bracket_line.clone() } else { bracket_line.to_lowercase() };
                    if !hay.contains(&needle) {
                        continue;
                    }
                    if text_pat.as_ref().is_some_and(|p| !p.is_match(&bracket_line)) {
                        continue;
                    }
                    let mut names = HashSet::new();
                    for caps in call_pat.captures_iter(&bracket_line) {
                        if let Some(n) = caps.get(1) {
                            if !lookbehind_ok(&bracket_line, n.start(), is_word_char) {
                                continue;
                            }
                            names.insert(n.as_str().to_string());
                        } else if let Some(n) = caps.get(2) {
                            names.insert(n.as_str().to_string());
                        }
                    }
                    for cname in names {
                        if !match_name(&cname) {
                            continue;
                        }
                        let mut call = json!({"name": cname, "file": rel, "line": lineno});
                        if candidates.get(&cname).map(|s| s.len()).unwrap_or(0) > 1 {
                            let mut list: Vec<_> = candidates[&cname].iter().cloned().collect();
                            list.sort();
                            call["candidates"] = json!(list);
                        }
                        calls.push(call);
                    }
                }
            }
        }

    let mut ends_by_file: HashMap<String, HashMap<usize, usize>> = HashMap::new();
    let owner = |rel: &str, line: usize, ends_by_file: &mut HashMap<String, HashMap<usize, usize>>| -> String {
        let methods = methods_by_file.get(rel).cloned().unwrap_or_default();
        let lines = &lines_by_file[rel];
        let ends = ends_by_file.entry(rel.to_string()).or_default();
        let mut idx = methods.partition_point(|(start, _)| *start <= line) as isize - 1;
        while idx >= 0 {
            let (start, name) = &methods[idx as usize];
            let end = *ends.entry(*start).or_insert_with(|| java_block_end(lines, start - 1, rel.ends_with(".kt")));
            if *start <= line && line <= end {
                return name.clone();
            }
            idx -= 1;
        }
        String::new()
    };

    let exact_call_idx: Vec<usize> = if qualified.is_some() {
        (0..calls.len()).collect()
    } else {
        calls.iter().enumerate().filter(|(_, c)| name_equals(c["name"].as_str().unwrap_or(""))).map(|(i, _)| i).collect()
    };
    let mut types_by_file: HashMap<String, HashMap<String, HashSet<String>>> = HashMap::new();

    if !exact_call_idx.is_empty() && exact_call_idx.len() <= 40 {
        for i in exact_call_idx {
            let rel = calls[i]["file"].as_str().unwrap_or("").to_string();
            let line = calls[i]["line"].as_u64().unwrap_or(0) as usize;
            let cname = calls[i]["name"].as_str().unwrap_or("").to_string();
            if !masks.contains_key(&rel) {
                masks.insert(rel.clone(), jvm_source_lines_lang(&lines_by_file[&rel], rel.ends_with(".kt")).1);
            }
            if !types_by_file.contains_key(&rel) {
                types_by_file.insert(rel.clone(), field_types(&masks[&rel]));
            }
            let receivers = if qualified.is_some() {
                vec![calls[i]["receiver"].as_str().unwrap_or("").rsplit('.').next().unwrap_or("").to_string()]
            } else {
                let code = joined_call(&masks[&rel], line);
                receiver_call_re()
                    .captures_iter(&code)
                    .filter(|site| site[2] == cname)
                    .map(|site| site[1].to_string())
                    .collect()
            };
            for receiver in receivers {
                if let Some(possible) = types_by_file[&rel].get(&receiver)
                    && possible.len() == 1 {
                        calls[i]["receiver_type"] = json!(possible.iter().next().unwrap());
                        if let Some(obj) = calls[i].as_object_mut() {
                            obj.remove("candidates");
                        }
                        break;
                    }
            }
            let own = owner(&rel, line, &mut ends_by_file);
            if !own.is_empty() {
                calls[i]["owner"] = json!(own);
            }
        }
    }

    let mut seen_contexts = HashSet::new();
    let add_context = |rel: &str,
                       lineno: usize,
                       name: &str,
                       end: usize,
                       ops: Vec<Value>,
                       with_calls: bool,
                       masks: &mut HashMap<String, Vec<String>>,
                       types_by_file: &mut HashMap<String, HashMap<String, HashSet<String>>>,
                       lines_by_file: &HashMap<String, Vec<String>>,
                       seen_contexts: &mut HashSet<(String, usize)>,
                       contexts: &mut Vec<Value>,
                       wants_step: bool| {
        if !seen_contexts.insert((rel.to_string(), lineno)) {
            return;
        }
        if !masks.contains_key(rel) {
            masks.insert(rel.to_string(), jvm_source_lines_lang(&lines_by_file[rel], rel.ends_with(".kt")).1);
        }
        if !types_by_file.contains_key(rel) {
            types_by_file.insert(rel.to_string(), field_types(&masks[rel]));
        }
        let mut edges = Vec::new();
        if with_calls {
            let mut seen_edges = HashSet::new();
            for line in lineno..=end {
                for site in receiver_call_re().captures_iter(&joined_call(&masks[rel], line)) {
                    let receiver = site[1].to_string();
                    let method = site[2].to_string();
                    let possible = types_by_file[rel].get(&receiver).cloned().unwrap_or_default();
                    if possible.len() != 1 {
                        continue;
                    }
                    if !seen_edges.insert((line, receiver.clone(), method.clone())) {
                        continue;
                    }
                    edges.push(json!({
                        "receiver": receiver,
                        "type": possible.iter().next().unwrap(),
                        "method": method,
                        "line": line,
                    }));
                }
            }
        }
        if ops.is_empty() && edges.is_empty() && !wants_step {
            seen_contexts.remove(&(rel.to_string(), lineno));
            return;
        }
        contexts.push(json!({
            "name": name,
            "file": rel,
            "line": lineno,
            "end": end,
            "operators": ops,
            "calls": edges,
        }));
    };

    for (rel, lineno, name) in &exact_methods {
        let lines = &lines_by_file[rel];
        let end = java_block_end(lines, lineno - 1, rel.ends_with(".kt"));
        if !masks.contains_key(rel) {
            masks.insert(rel.clone(), jvm_source_lines_lang(lines, rel.ends_with(".kt")).1);
        }
        let ops = operators(lines, &masks[rel], *lineno, end);
        add_context(rel, *lineno, name, end, ops, true, &mut masks, &mut types_by_file, &lines_by_file, &mut seen_contexts, &mut contexts, wants_step);
    }

    if wants_ops || wants_step {
        for (rel, methods) in &methods_by_file {
            let lines = &lines_by_file[rel];
            for (lineno, name) in methods {
                if seen_contexts.contains(&(rel.clone(), *lineno)) {
                    continue;
                }
                let end = java_block_end(lines, lineno - 1, rel.ends_with(".kt"));
                let body = lines[lineno - 1..end.min(lines.len())].join("\n");
                let probe = if case_sensitive { body.clone() } else { body.to_lowercase() };
                let step_hit = wants_step && body.contains("StepVerifier");
                if step_hit || (wants_ops && probe.contains(&needle)) {
                    if !masks.contains_key(rel) {
                        masks.insert(rel.clone(), jvm_source_lines_lang(lines, rel.ends_with(".kt")).1);
                    }
                    let ops = operators(lines, &masks[rel], *lineno, end);
                    if step_hit || ops.iter().any(|op| match_name(op["name"].as_str().unwrap_or(""))) {
                        add_context(rel, *lineno, name, end, ops, wants_ops, &mut masks, &mut types_by_file, &lines_by_file, &mut seen_contexts, &mut contexts, wants_step);
                    }
                }
            }
        }
    }

    for ctx in &contexts {
        if let Some(ops) = ctx["operators"].as_array() {
            for op in ops {
                covered_locs.insert((ctx["file"].as_str().unwrap_or("").to_string(), op["line"].as_u64().unwrap_or(0) as usize));
            }
        }
        if let Some(edges) = ctx["calls"].as_array() {
            for edge in edges {
                covered_locs.insert((ctx["file"].as_str().unwrap_or("").to_string(), edge["line"].as_u64().unwrap_or(0) as usize));
            }
        }
    }
    for bucket in [&defs, &calls, &imports] {
        for item in bucket {
            covered_locs.insert((item["file"].as_str().unwrap_or("").to_string(), item["line"].as_u64().unwrap_or(0) as usize));
        }
    }

    let mut trunc = Map::new();
    json!({
        "contexts": cap_results(contexts, limit, "java_contexts", &mut trunc, &q, query, true),
        "definitions": cap_results(defs, limit, "java_defs", &mut trunc, &q, query, true),
        "calls": cap_results(calls, limit, "java_calls", &mut trunc, &q, query, true),
        "imports": cap_results(imports, limit, "java_imports", &mut trunc, &q, query, true),
        "truncated": trunc,
    })
}

pub fn webclient_calls(lines: &[String], rel: &str) -> Vec<WebClientCall> {
    let (code_lines, masks) = jvm_source_lines_lang(lines, rel.ends_with(".kt"));
    let code = code_lines.join("\n");
    let mask = masks.join("\n");
    let mut bases: HashMap<String, HashSet<String>> = HashMap::new();
    let mut config_keys = HashMap::new();
    for value in value_pat().captures_iter(&code) {
        let end = value.get(0).unwrap().end();
        if let Some(field) = value_field_re().captures(&code[end..]) {
            config_keys.insert(field[1].to_string(), value[1].to_string());
        }
    }
    let mut clients: HashSet<String> = webclient_java_re().captures_iter(&mask).map(|c| c[1].to_string()).collect();
    clients.extend(webclient_kt_re().captures_iter(&mask).map(|c| c[1].to_string()));
    for m in client_base_re().captures_iter(&code) {
        bases.entry(m[1].to_string()).or_default().insert(m[2].to_string());
    }
    let mut calls = Vec::new();
    for m in client_uri_re().captures_iter(&mask) {
        if !clients.contains(&m[1]) && !bases.contains_key(&m[1]) {
            continue;
        }
        let (end, depth) = paren_end(&mask, m.get(0).unwrap().end(), 1);
        if depth != 0 {
            continue;
        }
        let args = code[m.get(0).unwrap().end()..end.saturating_sub(1)].trim();
        let Some(path) = uri_path_re().captures(args) else { continue };
        let template = path[1].to_string();
        let mut base = String::new();
        let mut base_url = None;
        let mut base_ref = None;
        if bases.get(&m[1]).map(|s| s.len()).unwrap_or(0) == 1 {
            let value = bases[&m[1]].iter().next().unwrap().clone();
            if value.starts_with('"') {
                base = value[1..value.len() - 1].to_string();
                base_url = Some(base.clone());
            } else {
                base_ref = Some(config_keys.get(&value).cloned().unwrap_or(value));
            }
        }
        let mut uri = template.clone();
        let values: Vec<&str> = if args.starts_with('"') {
            args[path.get(0).unwrap().end()..].split(',').skip(1).collect()
        } else {
            Vec::new()
        };
        for arg in values {
            let Some(literal) = client_literal_re().captures(arg.trim()) else { break };
            let lit = literal.get(0).unwrap().as_str().trim_matches('"').to_string();
            uri = uri_placeholder_re().replacen(&uri, 1, &lit).into_owned();
        }
        let mut query = Vec::new();
        for param in query_param_re().captures_iter(args) {
            query.push((param[1].to_string(), param[2].trim().to_string()));
        }
        let query_keys = if !query.is_empty() {
            if query.iter().all(|(_, v)| client_literal_re().is_match(v)) {
                uri.push('?');
                uri.push_str(&query.iter().map(|(k, v)| format!("{k}={}", v.trim_matches('"'))).collect::<Vec<_>>().join("&"));
            }
            query.into_iter().map(|(k, _)| k).collect()
        } else {
            Vec::new()
        };
        if !base.is_empty() && !uri.starts_with("http://") && !uri.starts_with("https://") {
            uri = format!("{}/{}", base.trim_end_matches('/'), uri.trim_start_matches('/'));
        }
        calls.push(WebClientCall {
            method: m[2].to_uppercase(),
            template,
            file: rel.to_string(),
            line: code[..m.get(0).unwrap().start()].matches('\n').count() + 1,
            base_url,
            base_ref,
            query_keys,
            uri,
        });
    }
    calls
}

fn property_source_files(lines: &[String], source: &Path, root: &Path) -> Vec<String> {
    let mut resources = root.join("src/main/resources");
    if let Ok(rel) = source.strip_prefix(root) {
        for parent in rel.ancestors().skip(1) {
            if parent.file_name().and_then(|s| s.to_str()) == Some("main")
                && parent.parent().and_then(|p| p.file_name()).and_then(|s| s.to_str()) == Some("src")
            {
                resources = root.join(parent).join("resources");
                break;
            }
        }
    }
    let mut out = Vec::new();
    let is_kt = source.extension().and_then(|s| s.to_str()) == Some("kt");
    for member in iter_java_members_lang(lines, false, None, is_kt) {
        if member.kind == "fn" || member.kind == "method" {
            continue;
        }
        for (_, annotation) in member.ann_entries {
            let Some(m) = property_source_re().captures(&annotation) else { continue };
            let locations = m.name("locations").map(|g| g.as_str()).unwrap_or("");
            for literal in locations.trim_matches(|c| c == '{' || c == '}' || c == '[' || c == ']').split(',') {
                if let Some(location) = property_location_re().captures(literal.trim()) {
                    let path = PathBuf::from(&location[1]);
                    if !path.is_absolute() && !path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
                        out.push(resources.join(path).to_string_lossy().to_string());
                    }
                }
            }
        }
    }
    out
}

pub fn extract_java_facts(
    java_files: &[String],
    spring_config_files: &[String],
    root: &Path,
    cache: &mut FileCache,
    _config: &ProjectConfig,
    resource_files: &[String],
    include_webclient: bool,
) -> LayerFacts {
    let mut facts = LayerFacts::default();
    let add_defs = |fp: &str, cache: &mut FileCache, facts: &mut LayerFacts| {
        let lines = cache.shared_lines(fp);
        let keys: Vec<String> = if fp.ends_with(".properties") {
            parse_spring_properties(&lines).into_iter().collect()
        } else {
            spring_yaml_key_lines(&lines).into_keys().collect()
        };
        for k in keys {
            if SPRING_BUILTIN_PREFIXES.iter().any(|p| k.starts_with(p)) {
                facts.config_used_keys.insert(k.clone());
            }
            facts.config_defs.insert(k);
        }
    };
    let mut config_files: HashSet<String> = spring_config_files.iter().cloned().collect();
    for fp in spring_config_files {
        add_defs(fp, cache, &mut facts);
    }
    let mut resources: Option<HashSet<String>> = None;
    for fp in java_files {
        let rel = rel_path(fp, root);
        let (has_prop_src, has_webclient, has_cfg_props, has_cond_prop, has_val, has_env) = {
            let src = cache.text_ref(fp);
            (
                src.contains("PropertySource"),
                include_webclient && src.contains("WebClient") && src.contains(".uri"),
                src.contains("ConfigurationProperties"),
                src.contains("ConditionalOnProperty"),
                src.contains("Value("),
                src.contains("System.getenv"),
            )
        };
        if !(has_prop_src || has_webclient || has_cfg_props || has_cond_prop || has_val || has_env) {
            continue;
        }
        let lines = cache.shared_lines(fp);
        if has_prop_src {
            if resources.is_none() {
                resources = Some(resource_files.iter().cloned().collect());
            }
            for resource in property_source_files(&lines, Path::new(fp), root) {
                if resources.as_ref().is_some_and(|r| r.contains(&resource)) && !config_files.contains(&resource) {
                    config_files.insert(resource.clone());
                    add_defs(&resource, cache, &mut facts);
                }
            }
        }
        if has_webclient {
            facts.webclient.extend(webclient_calls(&lines, &rel));
        }
        let is_kotlin = rel.ends_with(".kt");
        if has_cfg_props {
            for key in configuration_property_keys_lang(&lines, is_kotlin) {
                facts.config_used_keys.insert(key);
            }
        }
        if has_cond_prop {
            for (lineno, key) in conditional_property_reads_lang(&lines, is_kotlin) {
                facts.config_used_keys.insert(key.clone());
                facts.config_reads.entry(key).or_default().push(ConfigRead {
                    file: rel.clone(),
                    line: lineno,
                    enclosing_fn: None,
                    via: Some("@ConditionalOnProperty".into()),
                });
            }
        }
        if !has_val && !has_env {
            continue;
        }
        let mut mask_state = JvmMaskState {
            is_kotlin: fp.ends_with(".kt"),
            ..JvmMaskState::default()
        };
        for (idx, raw) in lines.iter().enumerate() {
            let lineno = idx + 1;
            if !mask_state.in_block_comment
                && !mask_state.in_text_block
                && !raw.contains("/*")
                && !raw.contains("\"\"\"")
                && !raw.contains("Value(")
                && !raw.contains("System.getenv")
            {
                continue;
            }
            let (line, masked, next) = mask_jvm_comments_and_strings_state(raw, mask_state);
            mask_state = next;
            if has_val && masked.contains("Value(") {
                for m in value_pat().captures_iter(&line) {
                    let start = m.get(0).unwrap().start();
                    if masked.as_bytes().get(start) != Some(&b'@') {
                        continue;
                    }
                    let key = m[1].to_string();
                    let has_default = m.get(2).is_some();
                    let is_env_style = env_style_key_re().is_match(&key);
                    facts.config_used_keys.insert(key.clone());
                    facts.config_reads.entry(key.clone()).or_default().push(ConfigRead {
                        file: rel.clone(),
                        line: lineno,
                        enclosing_fn: None,
                        via: Some("@Value".into()),
                    });
                    if is_env_style {
                        facts.env_reads.entry(key).or_default().push(Location::new(&rel, lineno));
                    } else if !has_default {
                        facts.config_strict_reads.insert(key);
                    }
                }
            }
            if has_env && masked.contains("System.getenv") {
                for m in sys_env_pat().captures_iter(&line) {
                    let start = m.get(0).unwrap().start();
                    if masked.as_bytes().get(start) == Some(&b'S') {
                        facts.env_reads.entry(m[1].to_string()).or_default().push(Location::new(&rel, lineno));
                    }
                }
            }
        }
    }
    if config_files.is_empty() {
        facts.config_strict_reads.clear();
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_exchange_url_and_no_cross_product() {
        let specs = extract_spring_mapping_specs(r#"@HttpExchange(url = "/api/users", method = "GET")"#, None);
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].0, "GET");
        assert_eq!(specs[0].1, SpringPath::Literal("/api/users".to_string()));
        assert!(extract_spring_mapping_specs(r#"@HttpMapping("/bad")"#, None).is_empty());
        assert!(extract_spring_mapping_specs(r#"@RequestExchange("/bad")"#, None).is_empty());
    }

    #[test]
    fn java_text_block_and_kotlin_raw_string_do_not_corrupt_members() {
        let java_lines: Vec<String> = vec![
            "@RestController",
            "public class FooController {",
            r#"    String doc = """"#,
            "        }",
            r#"        @GetMapping("/fake")"#,
            r#"        """;"#,
            r#"    @GetMapping("/real")"#,
            "    public String real() { return \"ok\"; }",
            "}",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let java_members = iter_java_members_lang(&java_lines, false, None, false);
        let real = java_members
            .iter()
            .find(|m| m.name == "FooController.real")
            .unwrap_or_else(|| panic!("real method preserved; got: {java_members:?}"));
        assert!(real.ann_entries.iter().any(|(_, a)| a.contains("/real")));
        assert!(!java_members.iter().any(|m| m.ann_entries.iter().any(|(_, a)| a.contains("/fake"))));

        let kt_lines: Vec<String> = vec![
            "@RestController",
            "class WinController {",
            "    val p = \"\"\"C:\\tmp\\\"\"\"",
            r#"    @GetMapping("/real")"#,
            "    fun real(): String = \"ok\"",
            "}",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let kt_members = iter_java_members_lang(&kt_lines, false, None, true);
        let kt_real = kt_members
            .iter()
            .find(|m| m.name == "WinController.real")
            .unwrap_or_else(|| panic!("kt real method preserved; got: {kt_members:?}"));
        assert!(kt_real.ann_entries.iter().any(|(_, a)| a.contains("/real")));
    }

    #[test]
    fn java_class_header_balanced_braces_and_text_block_in_annotation() {
        let header_lines: Vec<String> = vec![
            "@RestController",
            "public class ArrayController { private int[] nums = {1, 2};",
            r#"    @GetMapping("/arr")"#,
            "    public String arr() { return \"ok\"; }",
            "}",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let header_members = iter_java_members_lang(&header_lines, false, None, false);
        assert!(
            header_members.iter().any(|m| m.name == "ArrayController.arr"),
            "expected ArrayController.arr in {header_members:?}"
        );

        let ann_lines: Vec<String> = vec![
            "@RestController",
            r#"@RequestMapping(value = """"#,
            "/api/tb",
            r#"""")"#,
            "public class TbController {",
            r#"    @GetMapping("/ok")"#,
            "    public String ok() { return \"ok\"; }",
            "}",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let ann_members = iter_java_members_lang(&ann_lines, false, None, false);
        assert!(
            ann_members.iter().any(|m| m.name == "TbController.ok"),
            "expected TbController.ok in {ann_members:?}"
        );
    }

    #[test]
    fn unclosed_utf8_mapping_array_does_not_panic() {
        let specs = extract_spring_mapping_specs(r#"@GetMapping({"/café")"#, None);
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].0, "GET");
    }
}
