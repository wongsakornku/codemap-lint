mod config;
mod maven;
mod members;
mod symbols;

pub use config::{
    conditional_property_reads, configuration_property_keys, parse_spring_properties,
    spring_yaml_key_lines,
};
use config::{conditional_property_reads_lang, configuration_property_keys_lang};
pub use maven::maven_entries;
pub use members::{
    extract_spring_mapping_specs, index_kotlin_string_constants, iter_java_members,
    iter_java_members_lang, kotlin_mapping_imports, kotlin_string_constants,
};
use members::{class_strings, java_block_end, operators};
pub(crate) use members::resolve_mapping;
pub use symbols::{extract_java_facts, find_java_symbols, jvm_dotted_call_pattern, webclient_calls};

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
        pub(super) fn $name() -> &'static Regex {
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
