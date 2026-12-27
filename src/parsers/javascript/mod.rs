mod api_calls;
mod clients;
mod env;
mod symbols;

pub use api_calls::{extract_api_calls_from_lines, has_js_api_signal};
pub(crate) use api_calls::{
    extract_api_calls_pure, extract_api_calls_with_patterns, ApiRequestPatterns,
};
use api_calls::{api_host, extract_api_calls, is_absolute_url, url_path};
#[cfg(test)]
use api_calls::{find_prefix_idx, infer_fetch_method};
pub use clients::{imported_axios_clients, imported_http_wrappers};
use clients::{axios_calls, class_request_calls, configured_http_calls};
pub use env::{extract_js_env_reads, extract_js_env_reads_cached};
pub use symbols::{dom_def_pats, dom_ref_pats, extract_js_facts, find_js_symbols};
pub(crate) use symbols::outline_js_hooks;

use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::constants::{has_ext, DEFAULT_API_PREFIXES, JS_EXTS, JS_TS_EXTS, TS_EXTS};
use crate::discovery::rel_path;
use crate::frameworks::common::{join_url_prefix, normalize_api_path};
use crate::models::{ApiCall, HttpWrapper, LayerFacts, Location, OutlineItem, ProjectConfig};
use crate::parsers::common::{cap_results, enclosing_fn, sub_limit, SymbolQuery};
use crate::parsers::js_source::{is_identifier, regex_literal_end, resolve_module, JsSource, LiteralPositions, Token, JS_CONTROL, JS_SKIP_PREFIXES};
use crate::parsers::typescript::{match_multiline_ts_arrow, ts_def};
use crate::parsers::vue_sfc::vue_script_lines;

pub type AxiosClients = HashMap<String, Option<String>>;
pub type ImportedHttpWrappers = HashMap<String, HashMap<String, HttpWrapper>>;

const AXIOS_METHODS: &[&str] = &["get", "post", "put", "patch", "delete", "head", "options"];
const PATH_PREDICATES: &[&str] = &[
    "startsWith", "endsWith", "includes", "indexOf", "lastIndexOf", "match", "search", "replace",
    "replaceAll", "split", "URL",
];

pub(super) fn js_def_pats() -> &'static [Regex] {
    static RE: OnceLock<Vec<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        vec![
            Regex::new(r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)\s*\(").unwrap(),
            Regex::new(r"^\s*(?:export\s+)?(?:default\s+)?class\s+([A-Za-z_$][\w$]*)\b").unwrap(),
            Regex::new(r"^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s+)?(?:function\b|\([^)]*\)\s*=>|[A-Za-z_$][\w$]*\s*=>|\{)").unwrap(),
            Regex::new(r"^\s*window\.([A-Za-z_$][\w$]*)\s*=\s*(?:window\.[\w$]+\s*\|\|\s*)?(?:async\s+)?(?:function\b|\([^)]*\)\s*=>|[A-Za-z_$][\w$]*\s*=>|[A-Za-z_$][\w$]*\s*;)").unwrap(),
        ]
    })
}

pub(super) fn obj_arrow() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*([A-Za-z_$][\w$]*)\s*:\s*(?:async\s*)?(?:\([^)]*\)|[\w$]+)\s*(?::[^=]+)?=>").unwrap())
}
pub(super) fn method_pat() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:async\s+)?([A-Za-z_$][\w$]*)\s*\([^;{}]*\)\s*\{").unwrap())
}
pub(super) fn line_str() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#""(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|//.*$"#).unwrap())
}
pub(super) fn iife_pat() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*[;!]?\s*\(\s*(?:async\s+)?(?:function\b[^)]*\)|\([^)]*\)\s*=>|[A-Za-z_$][\w$]*\s*=>)").unwrap())
}
pub(super) fn class_header() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\bclass\s+[A-Za-z_$]").unwrap())
}
pub(super) fn obj_assign() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"=\s*\{").unwrap())
}
pub(super) fn preceding_token() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:[\w$]+|=>|\S)\s*$").unwrap())
}
pub(super) fn valid_prefix_before() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:(?:[A-Za-z][A-Za-z0-9+.-]*:|\$\{[^}]+\}:)?//[^/?#\s]+|\$\{[^}]+\})").unwrap())
}
pub(super) fn concat_expr() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z_$][\w$.]*(?:\([^()]*\))?").unwrap())
}
pub(super) fn fetch_method_val() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"^["']?method["']?\s*:\s*["']([A-Za-z]+)["']"#).unwrap())
}
pub(super) fn fetch_method_key() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"^["']?method["']?\s*:"#).unwrap())
}
pub(super) fn verb_prefix() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\(\s*["'](GET|POST|PUT|DELETE|PATCH)["']\s*,\s*$"#).unwrap())
}
pub(super) fn non_request_ref_prefix() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:===?|!==?|\broutePrefix\s*:|\breq\.url\s*=)\s*$").unwrap()
    })
}
pub(super) fn absolute_url() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:[A-Za-z][A-Za-z0-9+.-]*:)?//").unwrap())
}
pub(super) fn ident_verb() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z]+$").unwrap())
}

pub fn js_line_str_clean(line: &str) -> String {
    line_str().replace_all(line, "").into_owned()
}

pub fn is_class_or_obj_header(cleaned: &str) -> bool {
    if class_header().is_match(cleaned) {
        return true;
    }
    obj_assign().is_match(cleaned) && !cleaned.contains("=>") && !cleaned.contains("function")
}

pub fn strip_js_comments(line: &str, mut in_block: bool) -> (String, bool) {
    if !in_block && !line.contains("/*") && !line.contains("//") {
        return (line.to_string(), false);
    }
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let mut out: Vec<char> = Vec::with_capacity(n);
    let mut in_str: Option<char> = None;
    let mut i = 0usize;
    while i < n {
        let ch = chars[i];
        if in_block {
            if ch == '*' && i + 1 < n && chars[i + 1] == '/' {
                out.push(' ');
                out.push(' ');
                in_block = false;
                i += 2;
                continue;
            }
            out.extend(std::iter::repeat_n(' ', ch.len_utf8()));
            i += 1;
            continue;
        }
        if let Some(q) = in_str {
            if ch == '\\' && i + 1 < n {
                out.push(ch);
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            out.push(ch);
            if ch == q {
                in_str = None;
            }
            i += 1;
            continue;
        }
        if ch == '/' && i + 1 < n {
            let nxt = chars[i + 1];
            if nxt == '*' {
                out.push(' ');
                out.push(' ');
                in_block = true;
                i += 2;
                continue;
            }
            if nxt == '/' {
                out.extend(std::iter::repeat_n(' ', chars[i..].iter().map(|ch| ch.len_utf8()).sum()));
                break;
            }
            let so_far: String = out.iter().collect();
            let preceding = preceding_token()
                .find(&so_far)
                .map(|m| m.as_str().trim_end().to_string())
                .unwrap_or_default();
            let byte_i = chars[..i].iter().map(|c| c.len_utf8()).sum::<usize>();
            let end = regex_literal_end(line, byte_i, &preceding);
            if end > byte_i {
                out.extend(std::iter::repeat_n(' ', end - byte_i - 1));
                out.push('/');
                i += line[byte_i..end].chars().count();
                continue;
            }
        }
        if ch == '\'' || ch == '"' || ch == '`' {
            in_str = Some(ch);
        }
        out.push(ch);
        i += 1;
    }
    (out.into_iter().collect(), in_block)
}

pub fn js_def(line: &str) -> String {
    let s = line.trim_start();
    if s.is_empty() {
        return String::new();
    }
    let first = s.chars().next().unwrap();
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return String::new();
    }
    if JS_SKIP_PREFIXES.iter().any(|p| s.starts_with(p)) {
        return String::new();
    }
    if !s.contains('(') && !s.contains('=') && !s.contains("class") {
        return String::new();
    }
    if let Some(caps) = obj_arrow().captures(line) {
        return caps[1].to_string();
    }
    for pat in js_def_pats() {
        if let Some(caps) = pat.captures(line) {
            return caps[1].to_string();
        }
    }
    if s.contains('{')
        && let Some(caps) = method_pat().captures(line)
            && !JS_CONTROL.contains(&caps[1].as_ref()) {
                return caps[1].to_string();
            }
    String::new()
}

pub fn js_block_end(lines: &[String], start_idx: usize) -> usize {
    js_block_end_ex(lines, start_idx, None)
}

pub fn js_block_end_ex(lines: &[String], start_idx: usize, max_idx: Option<usize>) -> usize {
    let limit = max_idx.map(|m| m.min(lines.len())).unwrap_or(lines.len());
    if start_idx >= lines.len() {
        return start_idx + 1;
    }
    let first = js_line_str_clean(&lines[start_idx]);
    if !first.contains('{') {
        if first.contains(';') || first.contains("=>") {
            return start_idx + 1;
        }
        let mut opened = false;
        for (idx, line) in lines.iter().enumerate().take(limit).skip(start_idx + 1) {
            if !js_def(line).is_empty() {
                return start_idx + 1;
            }
            let cur = js_line_str_clean(line);
            if cur.contains('{') {
                opened = true;
                break;
            }
            if cur.contains(';') {
                return idx + 1;
            }
        }
        if !opened {
            return start_idx + 1;
        }
    }
    let mut depth = 0i32;
    let mut seen_open = false;
    for (idx, line) in lines.iter().enumerate().take(limit).skip(start_idx) {
        let cur = js_line_str_clean(line);
        let opens = cur.matches('{').count() as i32;
        let closes = cur.matches('}').count() as i32;
        if opens > 0 {
            seen_open = true;
        }
        depth += opens - closes;
        if seen_open && depth <= 0 {
            return idx + 1;
        }
    }
    start_idx + 1
}

pub fn js_fn_at(fp: &str, lineno: usize, cache: &mut FileCache) -> String {
    if let Some(spans) = cache.get_js_spans(fp) {
        return enclosing_fn(&spans, lineno);
    }
    if let Some(oxc) = cache.shared_oxc(fp) {
        cache.set_js_spans(fp, oxc.fn_spans.clone());
        return enclosing_fn(&oxc.fn_spans, lineno);
    }
    let lines = cache.read_lines(fp);
    let cleaned: Vec<String> = lines.iter().map(|line| js_line_str_clean(line)).collect();
    let mut spans = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let name = js_def(line);
        if !name.is_empty() {
            spans.push((idx + 1, js_block_end_cleaned(&lines, idx, &cleaned), name));
        }
    }
    cache.set_js_spans(fp, spans.clone());
    enclosing_fn(&spans, lineno)
}

pub(super) fn js_block_end_cleaned(lines: &[String], start_idx: usize, cleaned: &[String]) -> usize {
    let limit = lines.len();
    let first = &cleaned[start_idx];
    if !first.contains('{') {
        if first.contains(';') || first.contains("=>") {
            return start_idx + 1;
        }
        let mut found_open = false;
        for idx in start_idx + 1..limit {
            if !js_def(&lines[idx]).is_empty() {
                return start_idx + 1;
            }
            if cleaned[idx].contains('{') {
                found_open = true;
                break;
            }
            if cleaned[idx].contains(';') {
                return idx + 1;
            }
        }
        if !found_open {
            return start_idx + 1;
        }
    }
    let mut depth = 0i32;
    let mut seen_open = false;
    for (idx, cur) in cleaned.iter().enumerate().take(limit).skip(start_idx) {
        let opens = cur.matches('{').count() as i32;
        let closes = cur.matches('}').count() as i32;
        if opens > 0 {
            seen_open = true;
        }
        depth += opens - closes;
        if seen_open && depth <= 0 {
            return idx + 1;
        }
    }
    start_idx + 1
}

pub fn outline_js(lines: &[String]) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    let mut brace_depth = 0i32;
    let mut containers: Vec<(i32, &str)> = Vec::new();
    let mut pending: Option<(i32, &str)> = None;
    let mut in_block = false;
    for (idx, raw_line) in lines.iter().enumerate() {
        let (code_line, next) = strip_js_comments(raw_line, in_block);
        in_block = next;
        let cleaned = js_line_str_clean(&code_line);
        while containers.last().is_some_and(|(d, _)| *d > brace_depth) {
            containers.pop();
        }
        if let Some((depth, kind)) = pending
            && brace_depth > depth {
                containers.push((brace_depth, kind));
                pending = None;
            }
        let base_depth = if containers.first().is_some_and(|(_, k)| *k == "iife") {
            containers[0].0
        } else {
            0
        };
        let allow_decl = brace_depth == base_depth
            || (brace_depth == base_depth + 1 && containers.last().is_some_and(|(_, k)| *k == "class_or_obj"));
        let name = if allow_decl { js_def(&code_line) } else { String::new() };
        if !name.is_empty() {
            items.push(OutlineItem::new("fn", name.clone(), idx + 1, js_block_end(lines, idx)));
        }
        let delta = cleaned.matches('{').count() as i32 - cleaned.matches('}').count() as i32;
        if delta > 0 {
            let new_depth = brace_depth + delta;
            if !name.is_empty() {
                let kind = if brace_depth == base_depth && is_class_or_obj_header(&cleaned) {
                    "class_or_obj"
                } else {
                    "fn"
                };
                containers.push((new_depth, kind));
                pending = None;
            } else if pending.is_some_and(|(d, _)| brace_depth == d) {
                containers.push((new_depth, pending.unwrap().1));
                pending = None;
            } else if brace_depth == 0 {
                let kind = if iife_pat().is_match(&cleaned) { "iife" } else { "fn" };
                containers.push((new_depth, kind));
            }
        } else if !cleaned.contains('{') && !cleaned.contains(';') {
            if !name.is_empty() && brace_depth == base_depth && !cleaned.contains("=>") {
                pending = Some((brace_depth, if is_class_or_obj_header(&cleaned) { "class_or_obj" } else { "fn" }));
            } else if brace_depth == 0 && iife_pat().is_match(&cleaned) {
                pending = Some((brace_depth, "iife"));
            }
        }
        brace_depth = (brace_depth + delta).max(0);
    }
    items
}


#[derive(Default, Clone, Copy)]
pub struct ApiScanOptions<'a> {
    pub is_js_file: bool,
    pub include_enclosing_fn: bool,
    pub route_literals: Option<&'a LiteralPositions>,
    pub imported: Option<&'a AxiosClients>,
    pub http_wrappers: Option<&'a HashMap<String, HttpWrapper>>,
}

#[derive(Default, Clone, Copy)]
pub struct JsExtractContext<'a> {
    pub mode: &'a str,
    pub include_enclosing_fn: bool,
    pub route_literals: Option<&'a HashMap<String, LiteralPositions>>,
    pub hono_files: Option<&'a HashSet<String>>,
    pub axios_imports: Option<&'a HashMap<String, AxiosClients>>,
    pub http_imports: Option<&'a ImportedHttpWrappers>,
}

#[allow(dead_code)]
fn _js_ts(name: &str) -> bool { has_ext(name, JS_TS_EXTS) }

#[cfg(test)]
mod tests {
    use super::find_prefix_idx;

    #[test]
    fn find_prefix_idx_handles_multibyte_utf8() {
        let prefixes = vec!["é/".to_string()];
        assert_eq!(find_prefix_idx("fooé/bar", &prefixes), -1);
        assert_eq!(find_prefix_idx("é/bar", &prefixes), 0);
    }

    #[test]
    fn infer_fetch_method_scans_past_line_one_when_unclosed() {
        let lines: Vec<String> = vec![
            "fetch('/api/orders', {",
            "  headers: {",
            "    'X-A': '1',",
            "    'X-B': '2',",
            "  },",
            "  method: 'POST',",
            "  body: JSON.stringify({",
            "    a: 1,",
            "  }),",
            "});",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(super::infer_fetch_method(&lines, 0, 0).as_deref(), Some("POST"));
    }

    #[test]
    fn infer_fetch_method_ignores_comment_paren_and_nested_body_method() {
        let with_comment: Vec<String> = [
            "fetch('/api/x', { // close)",
            "  method: 'POST',",
            "});",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(super::infer_fetch_method(&with_comment, 0, 0).as_deref(), Some("POST"));

        let nested_body: Vec<String> = [
            "fetch('/api/x', {",
            "  body: JSON.stringify({ method: 'PUT' }),",
            "});",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(super::infer_fetch_method(&nested_body, 0, 0).as_deref(), Some("GET"));

        let commented_method: Vec<String> = [
            "fetch('/api/x', { /* method: 'DELETE' */ });",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(super::infer_fetch_method(&commented_method, 0, 0).as_deref(), Some("GET"));

        let single_arg_opts: Vec<String> = [
            "axios({ url: '/api/x', method: 'DELETE' });",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(super::infer_fetch_method(&single_arg_opts, 0, 0).as_deref(), Some("DELETE"));

        let regex_quote_before_method: Vec<String> = [
            "fetch('/api/x', {",
            "  body: s.replace(/'/g, ''),",
            "  method: 'PATCH',",
            "});",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(super::infer_fetch_method(&regex_quote_before_method, 0, 0).as_deref(), Some("PATCH"));
    }
}
