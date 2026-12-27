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
    "replaceAll", "split",
];

fn js_def_pats() -> &'static [Regex] {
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

fn obj_arrow() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*([A-Za-z_$][\w$]*)\s*:\s*(?:async\s*)?(?:\([^)]*\)|[\w$]+)\s*(?::[^=]+)?=>").unwrap())
}
fn method_pat() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:async\s+)?([A-Za-z_$][\w$]*)\s*\([^;{}]*\)\s*\{").unwrap())
}
fn line_str() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#""(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|//.*$"#).unwrap())
}
fn iife_pat() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*[;!]?\s*\(\s*(?:async\s+)?(?:function\b[^)]*\)|\([^)]*\)\s*=>|[A-Za-z_$][\w$]*\s*=>)").unwrap())
}
fn class_header() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\bclass\s+[A-Za-z_$]").unwrap())
}
fn obj_assign() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"=\s*\{").unwrap())
}
fn preceding_token() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:[\w$]+|=>|\S)\s*$").unwrap())
}
fn valid_prefix_before() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:(?:[A-Za-z][A-Za-z0-9+.-]*:|\$\{[^}]+\}:)?//[^/?#\s]+|\$\{[^}]+\})").unwrap())
}
fn concat_expr() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z_$][\w$.]*(?:\([^()]*\))?").unwrap())
}
fn fetch_method_val() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"^["']?method["']?\s*:\s*["']([A-Za-z]+)["']"#).unwrap())
}
fn fetch_method_key() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"^["']?method["']?\s*:"#).unwrap())
}
fn verb_prefix() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\(\s*["'](GET|POST|PUT|DELETE|PATCH)["']\s*,\s*$"#).unwrap())
}
fn path_comparison() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:===?|!==?)\s*$").unwrap())
}
fn absolute_url() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:[A-Za-z][A-Za-z0-9+.-]*:)?//").unwrap())
}
fn ident_verb() -> &'static Regex {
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

fn js_block_end_cleaned(lines: &[String], start_idx: usize, cleaned: &[String]) -> usize {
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

fn prefixes_or_default(prefixes: &[String]) -> Vec<String> {
    if prefixes.is_empty() {
        DEFAULT_API_PREFIXES.iter().map(|s| s.to_string()).collect()
    } else {
        prefixes.to_vec()
    }
}

pub(crate) struct ApiRequestPatterns {
    prefixes: Vec<String>,
    call: Regex,
    literal: Regex,
}

impl ApiRequestPatterns {
    pub(crate) fn new(prefixes: &[String]) -> Self {
        let prefs = prefixes_or_default(prefixes);
        let escaped = prefs.iter().map(|p| regex::escape(p)).collect::<Vec<_>>().join("|");
        let call = Regex::new(&format!(
            r#"\b[A-Za-z_$][\w$.]*\(\s*(?:[A-Za-z0-9_.$]+\s*\+\s*)?[`"']([^`"'\n]*(?:{escaped})[^`"'\n]*)[`"']"#
        )).unwrap();
        let literal = Regex::new(&format!(r#"[`"']([^`"'\n]*(?:{escaped})[^`"'\n]*)[`"']"#)).unwrap();
        Self { prefixes: prefs, call, literal }
    }

    pub(crate) fn for_outline(api_prefixes: &[String]) -> Self {
        let mut prefixes = api_prefixes.to_vec();
        if !prefixes.iter().any(|prefix| prefix == "/") {
            prefixes.push("/".into());
        }
        Self::new(&prefixes)
    }

    pub(crate) fn outline_requests(
        &self, lines: &[String], rel: &str, fp: &str, cache: &mut FileCache,
        route_literals: Option<&LiteralPositions>,
    ) -> Vec<ApiCall> {
        extract_api_calls(
            lines, rel, fp, cache, self,
            ApiScanOptions { is_js_file: true, route_literals, ..ApiScanOptions::default() },
        )
    }
}

fn find_prefix_idx(raw: &str, prefixes: &[String]) -> isize {
    let mut best: isize = -1;
    let check_pref = |pref: &str, best: &mut isize| {
        let mut start = 0usize;
        while let Some(rel) = raw[start..].find(pref) {
            let idx = start + rel;
            let before = &raw[..idx];
            let candidate = if !pref.starts_with('/') && before.ends_with('/') {
                &before[..before.len() - 1]
            } else {
                before
            };
            if before.is_empty()
                || valid_prefix_before()
                    .find(candidate)
                    .is_some_and(|m| m.start() == 0 && m.end() == candidate.len())
            {
                if *best < 0 || (idx as isize) < *best {
                    *best = idx as isize;
                }
                break;
            }
            start = idx + raw[idx..].chars().next().map_or(1, char::len_utf8);
        }
    };
    if prefixes.is_empty() {
        for &pref in DEFAULT_API_PREFIXES {
            check_pref(pref, &mut best);
        }
    } else {
        for pref in prefixes {
            check_pref(pref, &mut best);
        }
    }
    best
}

fn is_absolute_url(url: &str) -> bool {
    absolute_url().is_match(url)
}

fn api_host(url: &str) -> String {
    if !is_absolute_url(url) {
        return String::new();
    }
    let rest = match url.find("//") {
        Some(i) => &url[i + 2..],
        None => return String::new(),
    };
    let hostport = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = hostport.rsplit('@').next().unwrap_or(hostport);
    if let Some(stripped) = hostport.strip_prefix('[')
        && let Some(end) = stripped.find(']') {
            return stripped[..end].to_ascii_lowercase();
        }
    hostport.split(':').next().unwrap_or("").to_ascii_lowercase()
}

fn url_path(url: &str) -> String {
    if !is_absolute_url(url) {
        return url.to_string();
    }
    let rest = match url.find("//") {
        Some(i) => &url[i + 2..],
        None => return "/".into(),
    };
    if let Some(slash) = rest.find('/') {
        rest[slash..].to_string()
    } else {
        "/".into()
    }
}

fn concat_url(line: &str, start: usize) -> Option<String> {
    let s = line.get(start..)?;
    let bytes = s.as_bytes();
    let q = *bytes.first()?;
    if q != b'\'' && q != b'"' {
        return None;
    }
    let mut end = 1;
    while end < bytes.len() {
        if bytes[end] == b'\\' && end + 1 < bytes.len() {
            end += 2;
            continue;
        }
        if bytes[end] == q {
            break;
        }
        end += 1;
    }
    if end >= bytes.len() || bytes[end] != q {
        return None;
    }
    let mut pos = end + 1;
    let skip_space = |start: usize| {
        s.len() - s[start..].trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}').len()
    };
    if bytes.get(skip_space(pos)) != Some(&b'+') {
        return None;
    }
    let mut url = s[1..end].to_string();
    while !url.contains('?') {
        let plus = skip_space(pos);
        if bytes.get(plus) != Some(&b'+') {
            break;
        }
        let p = skip_space(plus + 1);
        if p >= bytes.len() {
            break;
        }
        if bytes[p] == b'\'' || bytes[p] == b'"' {
            let q2 = bytes[p];
            let mut e = p + 1;
            let mut closed = false;
            while e < bytes.len() {
                if bytes[e] == b'\\' && e + 1 < bytes.len() {
                    e += 2;
                    continue;
                }
                if bytes[e] == q2 {
                    closed = true;
                    break;
                }
                e += 1;
            }
            if !closed {
                break;
            }
            url.push_str(&s[p + 1..e]);
            pos = e + 1;
        } else {
            let rest = &s[p..];
            let Some(m) = concat_expr().find(rest) else { break };
            if url.ends_with('/') || url.ends_with('=') {
                url.push_str("{}");
            } else {
                break;
            }
            pos = p + m.as_str().len();
        }
    }
    Some(url)
}

fn infer_fetch_method(lines: &[String], idx: usize, col: usize) -> Option<String> {
    let first = lines.get(idx)?.get(col..)?;
    let paren = first.find('(')?;
    let max_idx = lines.len().min(idx + 8);
    let mut end_line_idx = max_idx.saturating_sub(1);
    let mut end_byte = first.len();
    let mut depth = 0i32;
    let mut in_str: Option<u8> = None;
    let mut in_block = false;
    let mut found_end = false;
    let mut prev_tok = String::new();
    'outer: for (offset, line_slice) in lines[idx..max_idx].iter().enumerate() {
        let slice = if offset == 0 { &first[paren..] } else { line_slice.as_str() };
        let bytes = slice.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if in_block {
                if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    in_block = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if let Some(q) = in_str {
                if b == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if b == q {
                    in_str = None;
                    prev_tok.clear();
                    prev_tok.push(q as char);
                }
            } else if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
                break;
            } else if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                in_block = true;
                i += 2;
                continue;
            } else if b == b'/' {
                let re_end = crate::parsers::js_source::regex_literal_end(slice, i, &prev_tok);
                if re_end > i {
                    i = re_end;
                    prev_tok.clear();
                    prev_tok.push(')');
                    continue;
                }
                prev_tok.clear();
                prev_tok.push('/');
            } else if b == b'\'' || b == b'"' || b == b'`' {
                in_str = Some(b);
            } else if b == b'(' {
                depth += 1;
                prev_tok.clear();
                prev_tok.push('(');
            } else if b == b')' {
                depth -= 1;
                if depth == 0 {
                    end_line_idx = idx + offset;
                    end_byte = if offset == 0 { paren + i + 1 } else { i + 1 };
                    found_end = true;
                    break 'outer;
                }
                prev_tok.clear();
                prev_tok.push(')');
            } else if !b.is_ascii_whitespace() {
                i += crate::parsers::js_source::update_prev_tok(bytes, i, &mut prev_tok);
                continue;
            }
            i += 1;
        }
    }
    let has_method = if end_line_idx == idx {
        let slice = if found_end { &first[..end_byte] } else { first };
        slice.contains("method")
    } else {
        (idx..=end_line_idx).any(|li| {
            let s = if li == idx {
                first
            } else if li == end_line_idx && found_end {
                &lines[li][..end_byte]
            } else {
                lines[li].as_str()
            };
            s.contains("method")
        })
    };
    if has_method {
        let call_src = if end_line_idx == idx {
            std::borrow::Cow::Borrowed(if found_end { &first[..end_byte] } else { first })
        } else {
            let mut buf = String::with_capacity(128);
            for (li, line_val) in lines.iter().enumerate().take(end_line_idx + 1).skip(idx) {
                let s = if li == idx {
                    first
                } else if li == end_line_idx && found_end {
                    &line_val[..end_byte]
                } else {
                    line_val.as_str()
                };
                if li > idx {
                    buf.push('\n');
                }
                buf.push_str(s);
            }
            std::borrow::Cow::Owned(buf)
        };
        if let Some(opts) = top_level_fetch_options_method(&call_src) {
            return opts;
        }
    }
    let callee = first[..paren].trim_end();
    let name = callee.rsplit(['.', ' ', '\t']).next().unwrap_or("");
    let verb = name.to_ascii_lowercase();
    if name == "fetch" || name == "EventSource" || matches!(verb.as_str(), "get" | "head" | "options") {
        return Some("GET".into());
    }
    if matches!(verb.as_str(), "post" | "put" | "patch" | "delete") {
        return Some(verb.to_ascii_uppercase());
    }
    None
}

fn top_level_fetch_options_method(call_src: &str) -> Option<Option<String>> {
    let mut masked = String::with_capacity(call_src.len());
    let mut block = false;
    for (i, line) in call_src.lines().enumerate() {
        if i > 0 {
            masked.push('\n');
        }
        let (clean, next_block) = strip_js_comments(line, block);
        masked.push_str(&clean);
        block = next_block;
    }
    let open_paren = masked.find('(')?;
    let rest = &masked[open_paren + 1..];
    let bytes = rest.as_bytes();
    let mut i = 0;
    let mut paren_depth = 0i32;
    let mut brace_depth = 0i32;
    let mut bracket_depth = 0i32;
    let mut in_str: Option<u8> = None;
    let mut prev_tok = String::new();
    let mut arg_index = 0usize;
    let mut opts0_start: Option<usize> = None;
    let mut opts0: Option<(usize, usize)> = None;
    let mut opts1_start: Option<usize> = None;
    let mut opts1: Option<(usize, usize)> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_str {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                in_str = None;
                prev_tok.clear();
                prev_tok.push(q as char);
            }
            i += 1;
            continue;
        }
        if b == b'/' {
            let re_end = crate::parsers::js_source::regex_literal_end(rest, i, &prev_tok);
            if re_end > i {
                i = re_end;
                prev_tok.clear();
                prev_tok.push(')');
                continue;
            }
        }
        match b {
            b'\'' | b'"' | b'`' => {
                in_str = Some(b);
                i += 1;
                continue;
            }
            b'(' => paren_depth += 1,
            b')' => {
                if paren_depth == 0 {
                    break;
                }
                paren_depth -= 1;
            }
            b'[' => bracket_depth += 1,
            b']' => bracket_depth -= 1,
            b'{' => {
                if paren_depth == 0 && brace_depth == 0 && bracket_depth == 0 {
                    if arg_index == 0 && opts0_start.is_none() {
                        opts0_start = Some(i + 1);
                    } else if arg_index == 1 && opts1_start.is_none() {
                        opts1_start = Some(i + 1);
                    }
                }
                brace_depth += 1;
            }
            b'}' => {
                brace_depth -= 1;
                if brace_depth == 0 && paren_depth == 0 && bracket_depth == 0 {
                    if let Some(s) = opts0_start && opts0.is_none() {
                        opts0 = Some((s, i));
                    } else if let Some(s) = opts1_start && opts1.is_none() {
                        opts1 = Some((s, i));
                        break;
                    }
                }
            }
            b',' if paren_depth == 0 && brace_depth == 0 && bracket_depth == 0 => arg_index += 1,
            _ => {}
        }
        i += crate::parsers::js_source::update_prev_tok(bytes, i, &mut prev_tok);
    }
    let (start, end) = match (opts1, opts1_start, opts0, opts0_start) {
        (Some(span), _, _, _) => span,
        (None, Some(s), _, _) => (s, rest.len()),
        (None, None, Some(span), _) => span,
        (None, None, None, Some(s)) => (s, rest.len()),
        _ => return None,
    };
    let body = &rest[start..end];
    let bb = body.as_bytes();
    let mut j = 0;
    let mut d_paren = 0i32;
    let mut d_brace = 0i32;
    let mut d_bracket = 0i32;
    let mut in_s: Option<u8> = None;
    let mut p_tok = String::new();
    let mut seg_start = 0usize;
    while j <= bb.len() {
        let at_end = j == bb.len();
        let b = if at_end { b',' } else { bb[j] };
        if !at_end {
            if let Some(q) = in_s {
                if b == b'\\' && j + 1 < bb.len() {
                    j += 2;
                    continue;
                }
                if b == q {
                    in_s = None;
                    p_tok.clear();
                    p_tok.push(q as char);
                }
                j += 1;
                continue;
            }
            if b == b'/' {
                let re_end = crate::parsers::js_source::regex_literal_end(body, j, &p_tok);
                if re_end > j {
                    j = re_end;
                    p_tok.clear();
                    p_tok.push(')');
                    continue;
                }
            }
            match b {
                b'\'' | b'"' | b'`' => {
                    in_s = Some(b);
                    j += 1;
                    continue;
                }
                b'(' => d_paren += 1,
                b')' => d_paren -= 1,
                b'{' => d_brace += 1,
                b'}' => d_brace -= 1,
                b'[' => d_bracket += 1,
                b']' => d_bracket -= 1,
                _ => {}
            }
            if !(b == b',' && d_paren == 0 && d_brace == 0 && d_bracket == 0) {
                j += crate::parsers::js_source::update_prev_tok(bb, j, &mut p_tok);
                continue;
            }
        }
        if b == b',' && d_paren == 0 && d_brace == 0 && d_bracket == 0 {
            let prop = body[seg_start..j].trim();
            if let Some(m) = fetch_method_val().captures(prop) {
                return Some(Some(m[1].to_ascii_uppercase()));
            }
            if fetch_method_key().is_match(prop) {
                return Some(None);
            }
            seg_start = j + 1;
            p_tok.clear();
        }
        j += 1;
    }
    None
}

fn env_token_pat() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?s)//[^\n]*|/\*.*?(?:\*/|\z)|"(?:\\[\s\S]|[^"\\\n])*"|'(?:\\[\s\S]|[^'\\\n])*'|(?P<decl>const|let|var)|(?:process\.env|import\.meta\.env)(?:\.(?P<dot>_*[A-Z][A-Z0-9_]*)|\[\s*(?P<quote>['"])(?P<bracket>_*[A-Z][A-Z0-9_]*)['"]\s*\])|c\.env\.(?P<hono>_*[A-Z][A-Z0-9_]*)|(?P<delimiter>[`{}])"#,
        )
        .unwrap()
    })
}
fn env_binding_pat() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|,)\s*(_*[A-Z][A-Z0-9_]*)").unwrap())
}
fn env_binding_noncode() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?s)//[^\n]*|/\*.*?(?:\*/|\z)|"(?:\\[\s\S]|[^"\\\n])*"|'(?:\\[\s\S]|[^'\\\n])*'"#).unwrap())
}
fn template_text_pat() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)(?:\\[\s\S]|[^`\\$]|\$(?:[^\{]|$))*(\`|\$\{|\z)").unwrap())
}

pub fn extract_js_env_reads_cached(
    fp: &str,
    rel: &str,
    include_hono_c_env: bool,
    cache: &mut FileCache,
) -> HashMap<String, Vec<Location>> {
    {
        let src = cache.text_ref(fp);
        if !src.contains(".env") && !src.contains("?.env") {
            return HashMap::new();
        }
    }
    if let Some(oxc) = cache.shared_oxc(fp) {
        let mut reads: HashMap<String, Vec<Location>> = HashMap::new();
        for hit in &oxc.env_hits {
            if hit.is_hono && !include_hono_c_env {
                continue;
            }
            let loc = Location::new(rel, hit.line);
            let entry = reads.entry(hit.key.clone()).or_default();
            if entry.last() != Some(&loc) {
                entry.push(loc);
            }
        }
        return reads;
    }
    extract_js_env_reads(cache.text_ref(fp), rel, include_hono_c_env)
}

pub fn extract_js_env_reads(src: &str, rel: &str, include_hono_c_env: bool) -> HashMap<String, Vec<Location>> {
    if !src.contains("process.env") && !src.contains("import.meta.env") && (!include_hono_c_env || !src.contains("c.env.")) {
        return HashMap::new();
    }
    let mut hits: Vec<(usize, String)> = Vec::new();
    let mut interpolation_depths: Vec<i32> = Vec::new();
    let mut offset = 0usize;
    while let Some(mat) = env_token_pat().captures_at(src, offset) {
        let m = mat.get(0).unwrap();
        offset = m.end();
        let prev = src[..m.start()].chars().last();
        let next = src[m.end()..].chars().next();
        let ident_char = |ch: Option<char>| ch.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
        if let Some(delimiter) = mat.name("delimiter") {
            let d = delimiter.as_str();
            if d == "`" || (d == "}" && interpolation_depths.last() == Some(&0)) {
                if d == "}" {
                    interpolation_depths.pop();
                }
                if let Some(template) = template_text_pat().captures_at(src, offset) {
                    offset = template.get(0).unwrap().end();
                    if template.get(1).map(|g| g.as_str()) == Some("${") {
                        interpolation_depths.push(0);
                    }
                }
            } else if !interpolation_depths.is_empty() {
                let last = interpolation_depths.len() - 1;
                interpolation_depths[last] += if d == "{" { 1 } else { -1 };
            }
        }
        let key = mat.name("dot").or(mat.name("bracket")).or(if include_hono_c_env { mat.name("hono") } else { None });
        if let Some(key) = key {
            let hono = mat.name("hono").is_some();
            let bad_prev = if hono {
                prev.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '.')
            } else {
                ident_char(prev)
            };
            if !bad_prev && !ident_char(next) {
                hits.push((m.start(), key.as_str().to_string()));
            }
        } else if mat.name("decl").is_some() {
            if ident_char(prev) || ident_char(next) {
                continue;
            }
            let rest = &src[m.end()..];
            let Some(open) = rest.find('{') else { continue };
            if !rest[..open].chars().all(|c| c.is_whitespace()) {
                continue;
            }
            let after_open = &rest[open + 1..];
            let Some(close) = after_open.find('}') else { continue };
            if after_open[..close].contains('{') {
                continue;
            }
            let tail = after_open[close + 1..].trim_start();
            if !tail.starts_with('=') {
                continue;
            }
            let tail = tail[1..].trim_start();
            if !tail.starts_with("process.env") {
                continue;
            }
            let after_env = tail["process.env".len()..].chars().next();
            if ident_char(after_env) || after_env == Some('.') || tail["process.env".len()..].trim_start().starts_with('[') {
                continue;
            }
            let bindings = &after_open[..close];
            let cleaned = env_binding_noncode().replace_all(bindings, |caps: &regex::Captures| " ".repeat(caps[0].len()));
            let bind_start = m.end() + open + 1;
            let mut pos = 0usize;
            while let Some(binding) = env_binding_pat().captures_at(&cleaned, pos) {
                let key = binding.get(1).unwrap();
                let after = cleaned[key.end()..].trim_start();
                if after.is_empty() || after.starts_with([',', '=', ':']) {
                    hits.push((bind_start + key.start(), key.as_str().to_string()));
                }
                pos = key.end();
            }
        }
    }
    hits.sort_by_key(|(off, _)| *off);
    let mut reads: HashMap<String, Vec<Location>> = HashMap::new();
    let mut lineno = 1usize;
    let mut line_offset = 0usize;
    for (key_offset, key) in hits {
        lineno += src[line_offset..key_offset].bytes().filter(|b| *b == b'\n').count();
        line_offset = key_offset;
        let loc = Location::new(rel, lineno);
        let entry = reads.entry(key).or_default();
        if entry.last() != Some(&loc) {
            entry.push(loc);
        }
    }
    reads
}

fn axios_base(js: &JsSource, fields: &HashMap<String, (usize, usize)>, literals: &mut LiteralPositions) -> Option<String> {
    let span = *fields.get("baseURL")?;
    if let Some(base) = js.literal(span, true) {
        literals.entry(base.line).or_default().insert(base.column);
        return base.literal(true);
    }
    None
}

fn axios_clients(js: &JsSource) -> (AxiosClients, AxiosClients, LiteralPositions) {
    let bindings = js.bindings(false);
    let mut libraries: HashSet<String> = bindings
        .iter()
        .filter(|b| b.module == "axios" && (b.member == "default" || b.member == "*"))
        .map(|b| b.local.clone())
        .collect();
    let mut declared: HashSet<String> = bindings.iter().map(|b| b.local.clone()).collect();
    for (i, token) in js.tokens.iter().enumerate() {
        if matches!(token.text.as_str(), "const" | "let" | "var" | "function") {
            declared.insert(js.text(i + 1).to_string());
        }
    }
    if !declared.contains("axios") {
        libraries.insert("axios".into());
    }
    let mut clients: AxiosClients = libraries.iter().map(|name| (name.clone(), Some(String::new()))).collect();
    let mut literals = LiteralPositions::new();
    let mut configs: HashMap<String, usize> = HashMap::new();
    let mut exports: HashMap<String, String> = HashMap::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if token.text == "export" && js.text(i + 1) == "{" {
            for (start, end) in js.parts(i + 1) {
                if end > 0 {
                    exports.insert(js.text(end - 1).to_string(), js.text(start).to_string());
                }
            }
        }
        let direct = token.text == "export" && js.text(i + 1) == "default";
        let (mut name, rhs) = if direct {
            let name = js.text(i + 2).to_string();
            exports.insert("default".into(), name.clone());
            (name, i + 2)
        } else if matches!(token.text.as_str(), "const" | "let" | "var") && is_identifier(js.text(i + 1)) {
            let name = js.text(i + 1).to_string();
            let mut assign = i + 2;
            if js.text(assign) == ":" {
                while !matches!(js.text(assign), "=" | ";" | "{" | "") {
                    assign += 1;
                }
            }
            if js.text(assign) != "=" {
                continue;
            }
            let rhs = assign + 1;
            if js.text(rhs) == "{" {
                configs.insert(name.clone(), rhs);
            }
            if js.text_at(i as isize - 1) == "export" {
                exports.insert(name.clone(), name.clone());
            }
            (name, rhs)
        } else {
            continue;
        };
        if !libraries.contains(js.text(rhs)) || !js.words_are(rhs + 1, rhs + 4, &[".", "create", "("]) {
            continue;
        }
        let options = js.parts(rhs + 3);
        let mut base: Option<String> = Some(String::new());
        if let Some(&(start, end)) = options.first() {
            let obj = if end == start + 1 {
                *configs.get(js.text(start)).unwrap_or(&start)
            } else {
                start
            };
            let fields = js.properties(obj);
            if fields.contains_key("baseURL") {
                base = axios_base(js, &fields, &mut literals);
            } else if js.text(obj) != "{" {
                base = None;
            }
        }
        if direct {
            name = "default".into();
            exports.insert("default".into(), "default".into());
        }
        clients.insert(name, base);
    }
    let exported = exports
        .into_iter()
        .filter_map(|(key, name)| clients.get(&name).cloned().map(|base| (key, base)))
        .collect();
    (clients, exported, literals)
}

pub fn imported_axios_clients(files: &[String], root: &Path, cache: &mut FileCache) -> HashMap<String, AxiosClients> {
    let sources: HashMap<String, String> = files.iter().map(|fp| (rel_path(fp, root), fp.clone())).collect();
    let source_set: HashSet<String> = sources.keys().cloned().collect();
    let mut exports = HashMap::new();
    for (rel, fp) in &sources {
        let src = cache.read_text(fp);
        if src.contains("axios") && src.contains("create") && src.contains("export") {
            let js = cache.shared_js(fp);
            let (_, exported, _) = axios_clients(&js);
            if !exported.is_empty() {
                exports.insert(rel.clone(), exported);
            }
        }
    }
    let mut imports = HashMap::new();
    if !exports.is_empty() {
        for (rel, fp) in &sources {
            let src = cache.read_text(fp);
            if !src.contains("./") || (!src.contains("import") && !src.contains("require")) {
                continue;
            }
            let js = cache.shared_js(fp);
            for binding in js.bindings(false) {
                let target = resolve_module(rel, &binding.module, &source_set);
                if let Some(exported) = exports.get(&target)
                    && let Some(base) = exported.get(&binding.member) {
                        imports.entry(rel.clone()).or_insert_with(HashMap::new).insert(binding.local, base.clone());
                    }
            }
        }
    }
    imports
}

fn shadowed_wrapper_names(js: &JsSource, names: &HashSet<String>) -> HashSet<String> {
    let mut rebound = HashSet::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if matches!(token.text.as_str(), "const" | "let" | "var" | "function" | "class") {
            let start = i + 1;
            let end = js.closes.get(&start).copied().unwrap_or(start);
            for word in js.words(start, end + 1) {
                if names.contains(word) {
                    rebound.insert(word.to_string());
                }
            }
        }
        if names.contains(&token.text) && js.text(i + 1) == "=>" {
            rebound.insert(token.text.clone());
        }
        if token.text != "(" || !js.closes.contains_key(&i) || !matches!(js.text(js.closes[&i] + 1), "=>" | "{" | ":") {
            continue;
        }
        if matches!(js.text_at(i as isize - 1), "if" | "while" | "for" | "switch" | "with") {
            continue;
        }
        for (mut start, _) in js.parts(i) {
            if js.words_are(start, start + 3, &[".", ".", "."]) {
                start += 3;
            }
            let end = if matches!(js.text(start), "{" | "[") {
                js.closes.get(&start).copied().unwrap_or(start)
            } else {
                start
            };
            if !matches!(js.text(start + 1), "(" | ".") {
                for word in js.words(start, end + 1) {
                    if names.contains(word) {
                        rebound.insert(word.to_string());
                    }
                }
            }
        }
    }
    rebound
}

pub fn imported_http_wrappers(
    files: &[String],
    root: &Path,
    cache: &mut FileCache,
    rules: &[HttpWrapper],
) -> ImportedHttpWrappers {
    if rules.is_empty() {
        return HashMap::new();
    }
    let sources: HashMap<String, String> = files.iter().map(|fp| (rel_path(fp, root), fp.clone())).collect();
    let source_set: HashSet<String> = sources.keys().cloned().collect();
    let configured: HashMap<(String, String), HttpWrapper> = rules
        .iter()
        .map(|rule| ((rule.module.clone(), rule.symbol.clone()), rule.clone()))
        .collect();
    let mut imports = HashMap::new();
    for (rel, fp) in &sources {
        let source = cache.read_text(fp);
        if !source.contains("import") || !source.contains("./") {
            continue;
        }
        let js = cache.shared_js(fp);
        let mut bindings: HashMap<String, HttpWrapper> = HashMap::new();
        for binding in js.bindings(true) {
            let target = resolve_module(rel, &binding.module, &source_set);
            if let Some(rule) = configured.get(&(target, binding.member.clone())) {
                bindings.insert(binding.local, rule.clone());
            }
        }
        if !bindings.is_empty() {
            let names: HashSet<String> = bindings.keys().cloned().collect();
            for name in shadowed_wrapper_names(&js, &names) {
                bindings.remove(&name);
            }
            if !bindings.is_empty() {
                imports.insert(rel.clone(), bindings);
            }
        }
    }
    imports
}

fn axios_calls(
    js: &JsSource,
    route_literals: Option<&LiteralPositions>,
    imported: Option<&AxiosClients>,
) -> (Vec<(Token, String, Option<String>)>, LiteralPositions) {
    let (mut clients, _, mut literals) = axios_clients(js);
    if let Some(imported) = imported {
        for (k, v) in imported {
            clients.insert(k.clone(), v.clone());
        }
    }
    let mut calls = Vec::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if !clients.contains_key(&token.text) || js.text_at(i as isize - 1) == "." {
            continue;
        }
        let member = if js.text(i + 1) == "." { js.text(i + 2) } else { "" };
        if !member.is_empty() && !AXIOS_METHODS.contains(&member) && member != "request" {
            continue;
        }
        let opening = js.call_opening(i + if member.is_empty() { 1 } else { 3 });
        if opening < 0 {
            continue;
        }
        let args = js.parts(opening as usize);
        if args.is_empty() {
            continue;
        }
        let mut fields = js.properties(args[0].0);
        let mut method = if AXIOS_METHODS.contains(&member) {
            Some(member.to_ascii_uppercase())
        } else {
            Some("GET".into())
        };
        let mut base = clients.get(&token.text).cloned().unwrap_or(Some(String::new()));
        let url = if AXIOS_METHODS.contains(&member) || (member.is_empty() && js.text(args[0].0) != "{") {
            let options_index = if matches!(member, "post" | "put" | "patch") { 2 } else { 1 };
            fields = if args.len() > options_index {
                js.properties(args[options_index].0)
            } else {
                HashMap::new()
            };
            js.literal(args[0], true).cloned()
        } else {
            js.literal(*fields.get("url").unwrap_or(&(0, 0)), true).cloned()
        };
        if fields.contains_key("baseURL") {
            base = axios_base(js, &fields, &mut literals);
        }
        if !AXIOS_METHODS.contains(&member) && fields.contains_key("method") {
            let value = fields.get("method").and_then(|span| js.literal(*span, false));
            method = value.and_then(|v| v.literal(false)).map(|s| s.to_ascii_uppercase());
        }
        let Some(url) = url else { continue };
        if route_literals.is_some_and(|lits| lits.get(&url.line).is_some_and(|cols| cols.contains(&url.column))) {
            continue;
        }
        let mut path = url.literal(true).unwrap_or_default();
        literals.entry(url.line).or_default().insert(url.column);
        if !path.is_empty() && !is_absolute_url(&path) && !path.starts_with("${") {
            match &base {
                None => path = format!("${{baseURL}}/{}", path.trim_start_matches('/')),
                Some(base) if !base.is_empty() => {
                    path = join_url_prefix(base, &format!("/{}", path.trim_start_matches('/')));
                }
                _ => {}
            }
        }
        if !path.is_empty() {
            calls.push((token.clone(), path, method));
        }
    }
    (calls, literals)
}

fn class_request_calls(js: &JsSource) -> Vec<(Token, Token, String, Option<String>)> {
    static CLASS_FETCH_RE: OnceLock<Regex> = OnceLock::new();
    static QUERY_TAIL_RE: OnceLock<Regex> = OnceLock::new();
    let class_fetch = CLASS_FETCH_RE.get_or_init(|| Regex::new(r"^\$\{this\.([\w$]+)\}\$\{(.+)\}$").unwrap());
    let query_tail = QUERY_TAIL_RE.get_or_init(|| Regex::new(r"\$\{([\w$]+)\}$").unwrap());
    let mut calls = Vec::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if token.text != "class" || !is_identifier(js.text(i + 1)) || js.text(i + 2) != "{" {
            continue;
        }
        let start = i + 2;
        let end = js.closes.get(&start).copied().unwrap_or(start);
        let mut base_fields: HashMap<String, String> = HashMap::new();
        let mut methods: HashMap<String, String> = HashMap::new();
        let mut query_vars: HashMap<usize, HashSet<String>> = HashMap::new();
        let mut j = start + 1;
        while j < end {
            let name = js.text(j).to_string();
            if is_identifier(&name) && js.text(j + 1) == "="
                && let Some(value) = js.literal((j + 2, j + 3), false) {
                    base_fields.insert(name.clone(), value.literal(false).unwrap_or_default());
                }
            let opening = if is_identifier(&name) { js.call_opening(j + 1) } else { -1 };
            if opening >= 0 {
                let args = js.parts(opening as usize);
                let mut body = js.closes.get(&(opening as usize)).copied().unwrap_or(opening as usize) + 1;
                while !matches!(js.text(body), "{" | ";" | "=" | "" | "}") {
                    body += 1;
                }
                let body_end = js.closes.get(&body).copied().unwrap_or(body);
                if !args.is_empty() && body_end > body {
                    let endpoint = js.text(args[0].0).to_string();
                    let options = if args.len() > 1 { js.text(args[1].0).to_string() } else { String::new() };
                    for k in body + 1..body_end {
                        if !js.words_are(k, k + 2, &["fetch", "("]) {
                            continue;
                        }
                        let fetch_args = js.parts(k + 1);
                        let url = fetch_args.first().and_then(|span| js.literal(*span, true));
                        let Some(url) = url else { continue };
                        let lit = url.literal(true).unwrap_or_default();
                        if let Some(caps) = class_fetch.captures(&lit)
                            && caps.get(2).map(|m| m.as_str()) == Some(endpoint.as_str())
                                && fetch_args.len() > 1
                                && (js.words(fetch_args[1].0, fetch_args[1].1) == [options.as_str()]
                                    || js.words_are(fetch_args[1].0, fetch_args[1].0 + 5, &["{", ".", ".", ".", options.as_str()]))
                            {
                                methods.insert(name.clone(), caps[1].to_string());
                            }
                    }
                    let mut names = HashSet::new();
                    for k in body + 1..body_end {
                        if js.text(k) != "const" || js.text(k + 2) != "=" || js.text(k + 4) != "?" {
                            continue;
                        }
                        let query = js.literal((k + 5, k + 6), true);
                        let empty = js.literal((k + 7, k + 8), false);
                        if query.is_some_and(|q| q.literal(true).unwrap_or_default().starts_with('?'))
                            && js.text(k + 6) == ":"
                            && empty.is_some_and(|e| e.literal(false).as_deref() == Some(""))
                        {
                            names.insert(js.text(k + 1).to_string());
                        }
                    }
                    if !names.is_empty() {
                        for k in body + 1..body_end {
                            if js.words_are(k, k + 2, &["this", "."]) {
                                query_vars.insert(k, names.clone());
                            }
                        }
                    }
                    j = body_end;
                }
            }
            j = js.closes.get(&j).copied().unwrap_or(j) + 1;
        }
        if methods.is_empty() {
            continue;
        }
        for j in start + 1..end {
            if !js.words_are(j, j + 2, &["this", "."]) {
                continue;
            }
            let name = js.text(j + 2);
            let Some(field) = methods.get(name) else { continue };
            let base = base_fields.get(field).cloned().unwrap_or_default();
            let opening = js.call_opening(j + 3);
            if opening < 0 {
                continue;
            }
            let args = js.parts(opening as usize);
            let url = args.first().and_then(|span| js.literal(*span, true)).cloned();
            let Some(url) = url else { continue };
            let mut path = url.literal(true).unwrap_or_default();
            if !base.starts_with('/') || !path.starts_with('/') {
                continue;
            }
            let mut method = Some("GET".into());
            if args.len() > 1 {
                let fields = js.properties(args[1].0);
                if let Some(verb) = fields.get("method").and_then(|span| js.literal(*span, false)) {
                    method = Some(verb.literal(false).unwrap_or_default().to_ascii_uppercase());
                } else if fields.contains_key("method") || js.text(args[1].0) != "{" {
                    method = None;
                }
            }
            if let Some(names) = query_vars.get(&j)
                && let Some(caps) = query_tail.captures(&path)
                    && names.contains(&caps[1]) {
                        path = path[..caps.get(0).unwrap().start()].to_string();
                    }
            calls.push((js.tokens[j].clone(), url, join_url_prefix(&base, &path), method));
        }
    }
    calls
}

fn configured_http_calls(
    js: &JsSource,
    wrappers: &HashMap<String, HttpWrapper>,
    rel: &str,
    fp: &str,
    cache: &mut FileCache,
    literals: &mut LiteralPositions,
    include_enclosing_fn: bool,
) -> Vec<ApiCall> {
    let mut calls = Vec::new();
    for (i, token) in js.tokens.iter().enumerate() {
        let Some(rule) = wrappers.get(&token.text) else { continue };
        if matches!(js.text_at(i as isize - 1), "." | "new" | "function") {
            continue;
        }
        let start = if js.words_are(i + 1, i + 3, &["?", "."]) { i + 3 } else { i + 1 };
        let opening = js.call_opening(start);
        if opening < 0 {
            continue;
        }
        let close = js.closes.get(&(opening as usize)).copied().unwrap_or(opening as usize);
        if js.text(close + 1) == "{" {
            continue;
        }
        let args = js.parts(opening as usize);
        let spread = args
            .iter()
            .position(|(s, _)| js.words_are(*s, *s + 3, &[".", ".", "."]))
            .unwrap_or(args.len());
        let mut values: HashMap<&str, String> = HashMap::new();
        for (kind, index) in [("method", rule.method_arg), ("path", rule.path_arg)] {
            let spans = if index < spread {
                args.get(index).copied().into_iter().collect::<Vec<_>>()
            } else {
                args.get(spread..).unwrap_or(&[]).to_vec()
            };
            for (s, e) in &spans {
                for arg in js.tokens.get(*s..*e).unwrap_or(&[]) {
                    if arg.literal(true).is_some() {
                        literals.entry(arg.line).or_default().insert(arg.column);
                    }
                }
            }
            if index < spread
                && let Some(value) = args.get(index).and_then(|span| js.literal(*span, false))
                    && let Some(lit) = value.literal(false) {
                        values.insert(kind, lit);
                    }
        }
        let verb = values.get("method").cloned().unwrap_or_default();
        let method = if ident_verb().is_match(&verb) { Some(verb.to_ascii_uppercase()) } else { None };
        let raw = values.get("path").cloned().unwrap_or_default();
        let mut norm = String::new();
        let mut host = String::new();
        if !raw.contains('\\') && !raw.chars().any(|c| c.is_whitespace()) {
            if raw.starts_with('/') && !raw.starts_with("//") {
                norm = normalize_api_path(&raw);
            } else if raw.starts_with("http://") || raw.starts_with("https://") || raw.starts_with("//") {
                host = api_host(&raw);
                if !host.is_empty() {
                    norm = normalize_api_path(&url_path(&raw));
                }
            }
        }
        let mut unresolved = Vec::new();
        if method.is_none() {
            unresolved.push("method".into());
        }
        if norm.is_empty() {
            unresolved.push("path".into());
        }
        let mut call = ApiCall::new(if norm.is_empty() { String::new() } else { raw }, norm, rel, token.line, "call");
        call.method = method;
        call.enclosing_fn = if include_enclosing_fn { js_fn_at(fp, token.line, cache) } else { String::new() };
        call.is_relative = host.is_empty();
        call.host = host;
        call.wrapper = token.text.clone();
        call.unresolved_arguments = unresolved;
        calls.push(call);
    }
    calls
}

fn module_literals(js: &JsSource) -> LiteralPositions {
    let mut out = LiteralPositions::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if !(token.text.starts_with("'./")
            || token.text.starts_with("\"./")
            || token.text.starts_with("'../")
            || token.text.starts_with("\"../"))
        {
            continue;
        }
        if matches!(js.text_at(i as isize - 1), "from" | "import")
            || js.words_are(i.saturating_sub(2), i, &["require", "("])
            || js.words_are(i.saturating_sub(2), i, &["import", "("])
        {
            out.entry(token.line).or_default().insert(token.column);
        }
    }
    out
}

pub fn has_js_api_signal(src: &str, api_prefixes: &[String]) -> bool {
    let prefs = prefixes_or_default(api_prefixes);
    prefs.iter().any(|p| src.contains(p))
        || src.contains("axios")
        || (src.contains("class ") && src.contains("fetch") && src.contains("${this."))
}

pub(crate) fn extract_api_calls_pure(
    lines: &[String],
    rel: &str,
    patterns: &ApiRequestPatterns,
) -> Vec<ApiCall> {
    let ApiRequestPatterns { prefixes: api_prefixes, call: call_pat, literal: str_pat } = patterns;
    let mut out = Vec::new();
    let mut in_block = false;
    for (idx, raw_line) in lines.iter().enumerate() {
        let lineno = idx + 1;
        let line: std::borrow::Cow<'_, str> =
            if !in_block && !raw_line.contains("//") && !raw_line.contains("/*") {
                std::borrow::Cow::Borrowed(raw_line.as_str())
            } else {
                let (stripped, next) = strip_js_comments(raw_line, in_block);
                in_block = next;
                std::borrow::Cow::Owned(stripped)
            };
        if !api_prefixes.iter().any(|p| line.contains(p)) {
            continue;
        }
        let mut call_matches: HashMap<usize, regex::Captures> = HashMap::new();
        let mut raw_refs: Vec<(String, usize, &str)> = Vec::new();
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for m in call_pat.captures_iter(&line) {
            let start = m.get(0).unwrap().start();
            let g1 = m.get(1).unwrap();
            spans.push((g1.start(), g1.end()));
            raw_refs.push((g1.as_str().to_string(), start, "call"));
            call_matches.insert(start, m);
        }
        for m in str_pat.captures_iter(&line) {
            let g1 = m.get(1).unwrap();
            if spans.iter().any(|(a, b)| *a <= g1.start() && g1.start() < *b) {
                continue;
            }
            raw_refs.push((g1.as_str().to_string(), m.get(0).unwrap().start(), "ref"));
        }
        for (raw_cand, start, via) in raw_refs {
            let pref = find_prefix_idx(&raw_cand, api_prefixes);
            if pref < 0 {
                continue;
            }
            let mut path = raw_cand[pref as usize..].to_string();
            let lit_start = if via == "call" {
                call_matches.get(&start).and_then(|m| m.get(1)).map(|g| g.start().saturating_sub(1)).unwrap_or(usize::MAX)
            } else if via == "ref" {
                start
            } else {
                usize::MAX
            };
            let dyn_url = if lit_start != usize::MAX { concat_url(&line, lit_start) } else { None };
            let mut method = if via == "call" { infer_fetch_method(lines, idx, start) } else { None };
            if lit_start != usize::MAX
                && let Some(vm) = verb_prefix().captures(&line[..lit_start.min(line.len())]) {
                    method = Some(vm[1].to_string());
                }
            if let Some(dyn_url) = &dyn_url {
                let idxp = find_prefix_idx(dyn_url, api_prefixes);
                if idxp < 0 {
                    continue;
                }
                path = dyn_url[idxp as usize..].to_string();
            }
            let mut shown = path.clone();
            let mut is_rel = true;
            let mut host = String::new();
            let mut origin_dynamic = false;
            let mut via = via.to_string();
            if via == "ref" {
                if lit_start != usize::MAX && path_comparison().is_match(&line[..lit_start.min(line.len())]) {
                    via = "path_ref".into();
                }
                if (line.contains("//") || line.contains("${")) && lit_start != usize::MAX
                    && let Some(literal) = str_pat.captures(&line[lit_start..]) {
                        let raw_ref = literal.get(1).unwrap().as_str();
                        host = api_host(raw_ref);
                        origin_dynamic = raw_ref.starts_with("${");
                        is_rel = host.is_empty() && !origin_dynamic;
                        if is_absolute_url(raw_ref) {
                            shown = raw_ref.to_string();
                        }
                    }
            }
            if via == "call"
                && let Some(m) = call_matches.get(&start) {
                    let raw_full = m.get(1).unwrap().as_str();
                    host = api_host(raw_full);
                    let before = &line[start..m.get(1).unwrap().start()];
                    let callee = before.split('(').next().unwrap_or("").rsplit('.').next().unwrap_or("");
                    if PATH_PREDICATES.contains(&callee) {
                        via = "path_ref".into();
                        method = None;
                    }
                    let full_call = m.get(0).unwrap().as_str();
                    let prefix_part = full_call.find(raw_full).map(|i| &full_call[..i]).unwrap_or("");
                    origin_dynamic = raw_full.starts_with("${") || prefix_part.contains('+');
                    is_rel = host.is_empty() && !origin_dynamic;
                    if is_absolute_url(raw_full) {
                        shown = raw_full.to_string();
                    }
                }
            if dyn_url.as_ref().is_some_and(|d| is_absolute_url(d)) {
                shown = dyn_url.clone().unwrap();
            }
            let mut call = ApiCall::new(shown, normalize_api_path(&path), rel, lineno, via);
            call.method = method;
            call.is_relative = is_rel;
            call.dynamic = dyn_url.is_some();
            call.host = host;
            call.origin_dynamic = origin_dynamic;
            out.push(call);
        }
    }
    out
}

pub(crate) fn extract_api_calls_with_patterns(
    lines: &[String],
    rel: &str,
    fp: &str,
    cache: &mut FileCache,
    patterns: &ApiRequestPatterns,
    options: ApiScanOptions<'_>,
) -> Vec<ApiCall> {
    extract_api_calls(lines, rel, fp, cache, patterns, options)
}

pub fn extract_api_calls_from_lines(
    lines: &[String],
    rel: &str,
    fp: &str,
    cache: &mut FileCache,
    api_prefixes: &[String],
    options: ApiScanOptions<'_>,
) -> Vec<ApiCall> {
    extract_api_calls_with_patterns(lines, rel, fp, cache, &ApiRequestPatterns::new(api_prefixes), options)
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

fn extract_api_calls(
    lines: &[String],
    rel: &str,
    fp: &str,
    cache: &mut FileCache,
    patterns: &ApiRequestPatterns,
    options: ApiScanOptions<'_>,
) -> Vec<ApiCall> {
    let ApiRequestPatterns { prefixes: api_prefixes, call: call_pat, literal: str_pat } = patterns;
    let ApiScanOptions { is_js_file, include_enclosing_fn, route_literals, imported, http_wrappers } = options;
    let mut out = Vec::new();
    let mut client_literals = LiteralPositions::new();
    let mut module_literals_map = LiteralPositions::new();
    if is_js_file {
        let is_vue = rel.ends_with(".vue");
        let vue_src = if is_vue { lines.join("\n") } else { String::new() };
        let (has_prefix, has_axios, has_wrappers, has_modules, has_http) = {
            let src: &str = if is_vue { &vue_src } else { cache.text_ref(fp) };
            let has_prefix = api_prefixes.iter().any(|p| src.contains(p));
            let has_axios = imported.is_some_and(|m| !m.is_empty()) || src.contains("axios");
            let has_wrappers = src.contains("class ") && src.contains("fetch") && src.contains("${this.");
            let has_modules = has_prefix && src.contains("./") && ["import", "export", "require"].iter().any(|w| src.contains(w));
            let has_http = http_wrappers.is_some_and(|w| !w.is_empty());
            (has_prefix, has_axios, has_wrappers, has_modules, has_http)
        };
        if !(has_prefix || has_axios || has_wrappers || has_http) {
            return out;
        }
        if has_axios || has_modules || has_wrappers || has_http {
            let js = if is_vue { JsSource::new(&vue_src).into() } else { cache.shared_js(fp) };
            if has_modules {
                module_literals_map = module_literals(&js);
            }
            let mut calls = Vec::new();
            if has_axios {
                let (axios, lits) = axios_calls(&js, route_literals, imported);
                client_literals = lits;
                calls = axios;
            }
            if has_wrappers {
                for (token, url, path, method) in class_request_calls(&js) {
                    client_literals.entry(url.line).or_default().insert(url.column);
                    calls.push((token, path, method));
                }
            }
            for (token, raw, method) in calls {
                let idx = find_prefix_idx(&raw, api_prefixes);
                if idx < 0 {
                    continue;
                }
                let path = raw[idx as usize..].to_string();
                let mut call = ApiCall::new(
                    if is_absolute_url(&raw) { raw.clone() } else { path.clone() },
                    normalize_api_path(&path),
                    rel,
                    token.line,
                    "call",
                );
                call.method = method;
                call.enclosing_fn = if include_enclosing_fn { js_fn_at(fp, token.line, cache) } else { String::new() };
                call.is_relative = !is_absolute_url(&raw) && !raw.starts_with("${");
                call.dynamic = raw.contains("${");
                call.host = api_host(&raw);
                call.origin_dynamic = raw.starts_with("${");
                out.push(call);
            }
            if let Some(wrappers) = http_wrappers {
                out.extend(configured_http_calls(
                    &js, wrappers, rel, fp, cache, &mut client_literals, include_enclosing_fn,
                ));
            }
        }
        if !has_prefix {
            if has_http {
                out.sort_by_key(|c| c.line);
            }
            return out;
        }
    }
    let mut in_block = false;
    for (idx, raw_line) in lines.iter().enumerate() {
        let lineno = idx + 1;
        let line: std::borrow::Cow<'_, str> =
            if !in_block && !raw_line.contains("//") && !raw_line.contains("/*") {
                std::borrow::Cow::Borrowed(raw_line.as_str())
            } else {
                let (stripped, next) = strip_js_comments(raw_line, in_block);
                in_block = next;
                std::borrow::Cow::Owned(stripped)
            };
        if !api_prefixes.iter().any(|p| line.contains(p)) {
            continue;
        }
        let mut call_matches: HashMap<usize, regex::Captures> = HashMap::new();
        let mut raw_refs: Vec<(String, usize, &str)> = Vec::new();
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for m in call_pat.captures_iter(&line) {
            let start = m.get(0).unwrap().start();
            let g1 = m.get(1).unwrap();
            spans.push((g1.start(), g1.end()));
            raw_refs.push((g1.as_str().to_string(), start, "call"));
            call_matches.insert(start, m);
        }
        for m in str_pat.captures_iter(&line) {
            let g1 = m.get(1).unwrap();
            if spans.iter().any(|(a, b)| *a <= g1.start() && g1.start() < *b) {
                continue;
            }
            raw_refs.push((g1.as_str().to_string(), m.get(0).unwrap().start(), "ref"));
        }
        for (raw_cand, start, via) in raw_refs {
            let pref = find_prefix_idx(&raw_cand, api_prefixes);
            if pref < 0 {
                continue;
            }
            let mut path = raw_cand[pref as usize..].to_string();
            let lit_start = if via == "call" {
                call_matches.get(&start).and_then(|m| m.get(1)).map(|g| g.start().saturating_sub(1)).unwrap_or(usize::MAX)
            } else if via == "ref" {
                start
            } else {
                usize::MAX
            };
            if client_literals.get(&lineno).is_some_and(|c| c.contains(&lit_start))
                || module_literals_map.get(&lineno).is_some_and(|c| c.contains(&lit_start))
                || route_literals.is_some_and(|r| r.get(&lineno).is_some_and(|c| c.contains(&lit_start)))
            {
                continue;
            }
            let dyn_url = if lit_start != usize::MAX { concat_url(&line, lit_start) } else { None };
            let mut method = if via == "call" { infer_fetch_method(lines, idx, start) } else { None };
            if lit_start != usize::MAX
                && let Some(vm) = verb_prefix().captures(&line[..lit_start.min(line.len())]) {
                    method = Some(vm[1].to_string());
                }
            if let Some(dyn_url) = &dyn_url {
                let idxp = find_prefix_idx(dyn_url, api_prefixes);
                if idxp < 0 {
                    continue;
                }
                path = dyn_url[idxp as usize..].to_string();
            }
            let mut shown = path.clone();
            let mut is_rel = true;
            let mut host = String::new();
            let mut origin_dynamic = false;
            let mut via = via.to_string();
            if via == "ref" {
                if lit_start != usize::MAX && path_comparison().is_match(&line[..lit_start.min(line.len())]) {
                    via = "path_ref".into();
                }
                if (line.contains("//") || line.contains("${")) && lit_start != usize::MAX
                    && let Some(literal) = str_pat.captures(&line[lit_start..]) {
                        let raw_ref = literal.get(1).unwrap().as_str();
                        host = api_host(raw_ref);
                        origin_dynamic = raw_ref.starts_with("${");
                        is_rel = host.is_empty() && !origin_dynamic;
                        if is_absolute_url(raw_ref) {
                            shown = raw_ref.to_string();
                        }
                    }
            }
            if via == "call"
                && let Some(m) = call_matches.get(&start) {
                    let raw_full = m.get(1).unwrap().as_str();
                    host = api_host(raw_full);
                    let before = &line[start..m.get(1).unwrap().start()];
                    let callee = before.split('(').next().unwrap_or("").rsplit('.').next().unwrap_or("");
                    if PATH_PREDICATES.contains(&callee) {
                        via = "path_ref".into();
                        method = None;
                    }
                    let full_call = m.get(0).unwrap().as_str();
                    let prefix_part = full_call.find(raw_full).map(|i| &full_call[..i]).unwrap_or("");
                    origin_dynamic = raw_full.starts_with("${") || prefix_part.contains('+');
                    is_rel = host.is_empty() && !origin_dynamic;
                    if is_absolute_url(raw_full) {
                        shown = raw_full.to_string();
                    }
                }
            if dyn_url.as_ref().is_some_and(|d| is_absolute_url(d)) {
                shown = dyn_url.clone().unwrap();
            }
            let mut call = ApiCall::new(shown, normalize_api_path(&path), rel, lineno, via);
            call.method = method;
            call.enclosing_fn = if is_js_file && include_enclosing_fn { js_fn_at(fp, lineno, cache) } else { String::new() };
            call.is_relative = is_rel;
            call.dynamic = dyn_url.is_some();
            call.host = host;
            call.origin_dynamic = origin_dynamic;
            out.push(call);
        }
    }
    if !client_literals.is_empty() || http_wrappers.is_some_and(|w| !w.is_empty()) {
        out.sort_by_key(|c| c.line);
    }
    out
}

pub fn dom_def_pats() -> &'static [Regex] {
    static RE: OnceLock<Vec<Regex>> = OnceLock::new();
    RE.get_or_init(|| vec![
        Regex::new(r#"\bid\s*=\s*\\?["']([a-zA-Z][a-zA-Z0-9_-]*)\\?["']"#).unwrap(),
        Regex::new(r#"\.id\s*=\s*["']([a-zA-Z][a-zA-Z0-9_-]*)["']"#).unwrap(),
        Regex::new(r#"[{,]\s*id\s*:\s*["']([a-zA-Z][a-zA-Z0-9_-]*)["']"#).unwrap(),
    ])
}
pub fn dom_ref_pats() -> &'static [Regex] {
    static RE: OnceLock<Vec<Regex>> = OnceLock::new();
    RE.get_or_init(|| vec![
        Regex::new(r#"getElementById\(\s*["']([a-zA-Z][a-zA-Z0-9_-]*)["']\s*\)"#).unwrap(),
        Regex::new(r##"querySelector(?:All)?(?:\s*<(?:[^<>()\n]|<[^<>()\n]*>)+>)?\s*\(\s*["']#([a-zA-Z][a-zA-Z0-9_-]*)(?:["']\s*\)|[\s>+~.:,\[])"##).unwrap(),
        Regex::new(r##"(?:^|[^\w$])(?:\$|jQuery)\(\s*["']#([a-zA-Z][a-zA-Z0-9_-]*)(?:["']\s*\)|[\s>+~.:,\[])"##).unwrap(),
    ])
}

fn collect_dom(line: &str, rel: &str, lineno: usize, facts: &mut LayerFacts, need_refs: bool) {
    if line.contains("id") {
        for pat in dom_def_pats() {
            for caps in pat.captures_iter(line) {
                facts.dom_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel, lineno));
            }
        }
    }
    if need_refs && (line.contains("getElementById") || line.contains("querySelector") || line.contains("$(") || line.contains("jQuery(")) {
        let mut ids = Vec::new();
        for pat in dom_ref_pats() {
            for caps in pat.captures_iter(line) {
                facts.dom_refs.entry(caps[1].to_string()).or_default().push(Location::new(rel, lineno));
                ids.push(caps[1].to_string());
            }
        }
        let mut uniq = Vec::new();
        for id in &ids {
            if !uniq.contains(id) {
                uniq.push(id.clone());
            }
        }
        if uniq.len() >= 2 && (line.contains("||") || line.contains("??")) {
            facts.dom_fallback_groups.insert((rel.to_string(), lineno), uniq);
        }
    }
}

pub fn extract_js_facts(
    js_files: &[String],
    non_vendor_js: &[String],
    html_files: &[String],
    root: &Path,
    cache: &mut FileCache,
    config: &ProjectConfig,
    ctx: JsExtractContext<'_>,
) -> LayerFacts {
    let JsExtractContext {
        mode,
        include_enclosing_fn,
        route_literals,
        hono_files,
        axios_imports,
        http_imports,
    } = ctx;
    let mut facts = LayerFacts::default();
    let need_full = mode == "check";
    let need_find_or_check = mode == "check" || mode == "find" || mode == "trace";
    let env_files: HashSet<_> = if need_find_or_check { non_vendor_js.iter().cloned().collect() } else { HashSet::new() };
    let collect_js_defs = !config.duplicate_helpers.js.is_empty() && need_full;
    static WINDOW_DEF_RE: OnceLock<Regex> = OnceLock::new();
    static FN_DEF_RE: OnceLock<Regex> = OnceLock::new();
    let window_def = WINDOW_DEF_RE.get_or_init(|| Regex::new(r"window\.([a-zA-Z_][a-zA-Z0-9_]*)\s*=").unwrap());
    let fn_def = FN_DEF_RE.get_or_init(|| Regex::new(r"(?:async\s+)?function\s+([a-zA-Z_][a-zA-Z0-9_]*)\s*\(").unwrap());
    let api_patterns = ApiRequestPatterns::new(&config.api_prefixes);
    for fp in js_files {
        let rel = rel_path(fp, root);
        let lines = cache.shared_lines(fp);
        if env_files.contains(fp) {
            let hono = hono_files.is_some_and(|files| files.contains(&rel));
            let reads = extract_js_env_reads_cached(fp, &rel, hono, cache);
            for (k, locs) in reads {
                facts.env_reads.entry(k).or_default().extend(locs);
            }
        }
        let imported = axios_imports.and_then(|m| m.get(&rel));
        let wrappers = http_imports.and_then(|m| m.get(&rel));
        let has_signal = need_find_or_check
            && (imported.is_some()
                || wrappers.is_some()
                || has_js_api_signal(cache.text_ref(fp), &config.api_prefixes));
        if has_signal {
            facts.api_calls.extend(extract_api_calls_with_patterns(
                &lines,
                &rel,
                fp,
                cache,
                &api_patterns,
                ApiScanOptions {
                    is_js_file: true,
                    include_enclosing_fn,
                    route_literals: route_literals.and_then(|m| m.get(&rel)),
                    imported,
                    http_wrappers: wrappers,
                },
            ));
        }
        for (idx, line) in lines.iter().enumerate() {
            collect_dom(line, &rel, idx + 1, &mut facts, need_find_or_check);
            if need_full && (line.contains("window.") || line.contains("function")) {
                for caps in window_def.captures_iter(line) {
                    facts.handler_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel.clone(), idx + 1));
                }
                for caps in fn_def.captures_iter(line) {
                    facts.handler_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel.clone(), idx + 1));
                }
            }
            if collect_js_defs {
                let name = js_def(line);
                if !name.is_empty() {
                    facts.js_defs.entry(name).or_default().push(Location::new(rel.clone(), idx + 1));
                }
            }
        }
    }
    if !need_full {
        return facts;
    }
    static ASSIGN_PAT: OnceLock<Regex> = OnceLock::new();
    static INLINE_EV_PAT: OnceLock<Regex> = OnceLock::new();
    static HTML_WORD_PAT: OnceLock<Regex> = OnceLock::new();
    static WIN_READ_PAT: OnceLock<Regex> = OnceLock::new();
    static BARE_PAT: OnceLock<Regex> = OnceLock::new();
    static DECL_PAT: OnceLock<Regex> = OnceLock::new();
    let assign_pat = ASSIGN_PAT.get_or_init(|| Regex::new(r"\bwindow\.([A-Za-z_][A-Za-z0-9_]*)\s*=([^=]|$)").unwrap());
    for fp in non_vendor_js.iter().chain(html_files.iter()) {
        let rel = rel_path(fp, root);
        if !cache.text_ref(fp).contains("window.") {
            continue;
        }
        let lines = cache.shared_lines(fp);
        for (idx, line) in lines.iter().enumerate() {
            if line.contains("window.") {
                for caps in assign_pat.captures_iter(line) {
                    facts.window_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel.clone(), idx + 1));
                }
            }
        }
    }
    if !facts.window_defs.is_empty() {
        let html_blob = html_files.iter().map(|fp| cache.text_ref(fp).to_owned()).collect::<Vec<_>>().join("\n");
        let js_blob = non_vendor_js.iter().map(|fp| cache.text_ref(fp).to_owned()).collect::<Vec<_>>().join("\n");
        let js_no_assign = assign_pat.replace_all(&js_blob, "").into_owned();
        let inline_ev = INLINE_EV_PAT.get_or_init(|| Regex::new(r#"(?i)\bon[a-z]+\s*=\s*["'][^"']*?\b([A-Za-z_][A-Za-z0-9_]*)\("#).unwrap());
        let js_inline_calls: HashSet<String> = inline_ev.captures_iter(&js_blob).map(|c| c[1].to_string()).collect();
        let html_words: HashSet<String> = HTML_WORD_PAT.get_or_init(|| Regex::new(r"[A-Za-z_$][\w$]*").unwrap()).find_iter(&html_blob).map(|m| m.as_str().to_string()).collect();
        let window_reads: HashSet<String> = WIN_READ_PAT.get_or_init(|| Regex::new(r"\bwindow\.([A-Za-z_$][\w$]*)").unwrap()).captures_iter(&js_no_assign).map(|c| c[1].to_string()).collect();
        let mut bare_counts: HashMap<String, usize> = HashMap::new();
        for caps in BARE_PAT.get_or_init(|| Regex::new(r"(?:^|[^\w$.])([A-Za-z_$][\w$]*)").unwrap()).captures_iter(&js_no_assign) {
            *bare_counts.entry(caps[1].to_string()).or_default() += 1;
        }
        let mut decl_counts: HashMap<String, usize> = HashMap::new();
        for caps in DECL_PAT.get_or_init(|| Regex::new(r"(?:\bfunction\s*\*?\s*|\b(?:const|let|var)\s+)([A-Za-z_$][\w$]*)").unwrap()).captures_iter(&js_no_assign) {
            *decl_counts.entry(caps[1].to_string()).or_default() += 1;
        }
        for fn_name in facts.window_defs.keys().cloned().collect::<Vec<_>>() {
            if html_words.contains(&fn_name)
                || window_reads.contains(&fn_name)
                || bare_counts.get(&fn_name).copied().unwrap_or(0) > decl_counts.get(&fn_name).copied().unwrap_or(0)
                || js_inline_calls.contains(&fn_name)
            {
                facts.window_used.insert(fn_name);
            }
        }
    }
    facts
}

fn html_attr_str() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"\b(?:id|class|onclick|onchange|oninput|onsubmit|for|name|href|src|type|role|aria-[a-z-]+|data-[a-z-]+)\s*=\s*["'][^"']*["']"#).unwrap()
    })
}

pub(crate) fn outline_js_hooks(
    lines: &[String],
    rel: &str,
    fp: &str,
    cache: &mut FileCache,
    patterns: &ApiRequestPatterns,
    route_literals: &LiteralPositions,
) -> Vec<String> {
    let requests = patterns.outline_requests(lines, rel, fp, cache, Some(route_literals));
    let mut hooks = Vec::new();
    let mut linked = HashSet::new();
    if lines.iter().any(|line| line.contains("addEventListener")) {
        let js = if rel.ends_with(".vue") {
            JsSource::new(&lines.join("\n")).into()
        } else {
            cache.shared_js(fp)
        };
        for (index, token) in js.tokens.iter().enumerate() {
            if !matches!(token.text.as_str(), "getElementById" | "querySelector") {
                continue;
            }
            let Ok(opening) = usize::try_from(js.call_opening(index + 1)) else { continue };
            if js.closes.get(&opening) != Some(&(opening + 2)) {
                continue;
            }
            let Some(literal) = js.tokens[opening + 1].literal_ref(false) else { continue };
            let id = if token.text == "getElementById" {
                literal
            } else if let Some(id) = literal.strip_prefix('#') {
                id
            } else {
                continue;
            };
            if !id.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                || !id.chars().all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-'))
            {
                continue;
            }
            let mut after = opening + 3;
            if js.text(after) == "?" {
                after += 1;
            }
            if !js.words_are(after, after + 3, &[".", "addEventListener", "("]) {
                continue;
            }
            let args = js.parts(after + 2);
            let [event, (start, end), ..] = args.as_slice() else { continue };
            let Some(event) = js.literal(*event, false).and_then(|token| token.literal_ref(false)) else { continue };
            let callback_head = js.text(*start);
            if end - start == 1 && is_identifier(callback_head) {
                hooks.push(format!("#{id} -> {callback_head}()"));
                continue;
            }
            if !matches!(callback_head, "(" | "async" | "function") && js.text(start + 1) != "=>" {
                continue;
            }
            if *end <= *start || *start >= js.tokens.len() || *end > js.tokens.len() {
                continue;
            }
            let first = &js.tokens[*start];
            let last = &js.tokens[end - 1];
            let last_extra_lines = last.text.bytes().filter(|&b| b == b'\n').count();
            let last_end_line = last.line.saturating_add(last_extra_lines);
            let start_idx = first.line.saturating_sub(1);
            let end_idx = last_end_line.min(lines.len());
            if start_idx >= end_idx || start_idx >= lines.len() {
                continue;
            }
            let mut callback = lines[start_idx..end_idx].to_vec();
            let trunc_at = match last.text.rfind('\n') {
                Some(after_nl) => last.text.len() - after_nl - 1,
                None => last.column.saturating_add(last.text.len()),
            };
            if last_end_line <= lines.len()
                && let Some(last_line) = callback.last_mut()
                && trunc_at < last_line.len()
                && last_line.is_char_boundary(trunc_at)
            {
                last_line.truncate(trunc_at);
            }
            if first.column > 0
                && first.column <= callback[0].len()
                && callback[0].is_char_boundary(first.column)
            {
                callback[0].drain(..first.column);
            }
            let mut found_request = false;
            for call in extract_api_calls(
                &callback, rel, fp, cache, patterns, ApiScanOptions::default(),
            ) {
                if call.via == "call" && let Some(method) = call.method {
                    hooks.push(format!("#{id} -> {method} {}", call.raw));
                    linked.insert((first.line + call.line - 1, method, call.raw));
                    found_request = true;
                }
            }
            if !found_request {
                hooks.push(format!("#{id} -> {event}"));
            }
        }
    }
    for call in requests {
        if call.via == "call" && let Some(method) = call.method
        {
            let from_listener = (call.line, method, call.raw);
            if !linked.contains(&from_listener) {
                hooks.push(format!("-> {} {}", from_listener.1, from_listener.2));
            }
        }
    }
    hooks.into_iter().collect::<indexmap::IndexSet<_>>().into_iter().collect()
}

pub fn find_js_symbols(
    search: SymbolQuery<'_>,
    files: &[String],
    root: &Path,
    cache: &mut FileCache,
    exclude_keys: &HashSet<String>,
    covered_locs: &mut HashSet<(String, usize)>,
    api_prefixes: &[String],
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
    let mut defs = Vec::new();
    let mut str_refs = Vec::new();
    let mut props = Vec::new();
    let mut obj_keys = Vec::new();
    let mut seen_defs = HashSet::new();
    let mut seen_str = HashSet::new();
    let mut seen_prop = HashSet::new();
    static OBJ_KEYS_PY_RE: OnceLock<Regex> = OnceLock::new();
    static STR_PAT_RE: OnceLock<Regex> = OnceLock::new();
    static JS_PROP_RE: OnceLock<Regex> = OnceLock::new();
    let obj_keys_py = OBJ_KEYS_PY_RE.get_or_init(|| Regex::new(r"(?:^|[{,])\s*([A-Za-z_$][\w$]*)\s*:").unwrap());
    let str_pat = STR_PAT_RE.get_or_init(|| Regex::new(r#"["']([a-zA-Z_][a-zA-Z0-9_:-]{1,63})["']"#).unwrap());
    let js_prop = JS_PROP_RE.get_or_init(|| Regex::new(r"\.([A-Za-z_$][A-Za-z0-9_$]{1,63})\b").unwrap());
    let cs_finder = case_sensitive.then(|| memchr::memmem::Finder::new(query.as_bytes()));
    let ci_ac = (!case_sensitive && query.is_ascii()).then(|| {
        aho_corasick::AhoCorasick::builder()
            .ascii_case_insensitive(true)
            .build([query])
            .unwrap()
    });
    let line_hits = |text: &str| -> bool {
        if let Some(ref finder) = cs_finder {
            finder.find(text.as_bytes()).is_some()
        } else if let Some(ref ac) = ci_ac {
            ac.is_match(text)
        } else {
            text.to_lowercase().contains(&needle)
        }
    };
    for fp in files {
        let rel = rel_path(fp, root);
        let is_vue = fp.ends_with(".vue");
        let is_ts = is_vue || has_ext(fp, TS_EXTS);
        let is_js_like = is_ts || has_ext(fp, JS_EXTS);
        let owned_lines;
        let shared_lines;
        let lines: &[String] = if is_vue {
            owned_lines = vue_script_lines(cache.text_ref(fp));
            &owned_lines
        } else {
            shared_lines = cache.shared_lines(fp);
            &shared_lines
        };
        let mut in_block = false;
        for (idx, raw) in lines.iter().enumerate() {
            let lineno = idx + 1;
            let (code, next) = if is_js_like { strip_js_comments(raw, in_block) } else { (raw.clone(), false) };
            in_block = next;
            if !line_hits(raw) {
                continue;
            }
            if is_js_like {
                let mut keys = BTreeSet::new();
                for caps in obj_keys_py.captures_iter(&code) {
                    let end = caps.get(0).unwrap().end();
                    if code[end..].starts_with(':') {
                        continue;
                    }
                    keys.insert(caps[1].to_string());
                }
                for k in keys {
                    if match_name(&k) && !exclude_keys.contains(&k) {
                        obj_keys.push(json!({"name": k, "file": rel, "line": lineno}));
                    }
                }
            }
            let mut name = if is_ts {
                let t = ts_def(&code);
                if t.is_empty() { js_def(&code) } else { t }
            } else {
                js_def(&code)
            };
            if name.is_empty() && is_ts && code.contains('=') && code.contains('(')
                && let Some((ml, _)) = match_multiline_ts_arrow(lines, idx) {
                    name = ml;
                }
            if !name.is_empty() && match_name(&name) && seen_defs.insert((name.clone(), rel.clone(), lineno)) {
                defs.push(json!({"name": name, "file": rel, "line": lineno}));
            }
            let cleaned = js_line_str_clean(&code);
            let mut found_props = BTreeSet::new();
            for caps in js_prop.captures_iter(&cleaned) {
                let end = caps.get(0).unwrap().end();
                if cleaned[end..].trim_start().starts_with('(') {
                    continue;
                }
                found_props.insert(caps[1].to_string());
            }
            for p in found_props {
                if match_name(&p) && !exclude_keys.contains(&p) && seen_prop.insert((p.clone(), rel.clone(), lineno)) {
                    props.push(json!({"name": p, "file": rel, "line": lineno}));
                }
            }
            if !api_prefixes.iter().any(|p| code.contains(p)) {
                let cleaned_attr = html_attr_str().replace_all(&code, "");
                let mut found_str = BTreeSet::new();
                for caps in str_pat.captures_iter(&cleaned_attr) {
                    found_str.insert(caps[1].to_string());
                }
                for s in found_str {
                    if match_name(&s) && !exclude_keys.contains(&s) && seen_str.insert((s.clone(), rel.clone(), lineno)) {
                        str_refs.push(json!({"name": s, "file": rel, "line": lineno}));
                    }
                }
            }
        }
    }
    let names: HashSet<String> = defs.iter().filter_map(|d| d.get("name").and_then(|v| v.as_str()).map(|s| s.to_string())).collect();
    let mut calls = Vec::new();
    if !names.is_empty() {
        let mut sorted: Vec<_> = names.iter().cloned().collect();
        sorted.sort();
        let call_pat = Regex::new(&format!(
            r"(?:^|[^\w$])({})\s*\(",
            sorted.iter().map(|n| regex::escape(n)).collect::<Vec<_>>().join("|")
        ))
        .unwrap();
        let mut def_names_by_loc: HashMap<(String, usize), HashSet<String>> = HashMap::new();
        for d in &defs {
            if let (Some(name), Some(file), Some(line)) = (
                d.get("name").and_then(|v| v.as_str()),
                d.get("file").and_then(|v| v.as_str()),
                d.get("line").and_then(|v| v.as_u64()),
            ) {
                def_names_by_loc.entry((file.to_string(), line as usize)).or_default().insert(name.to_string());
            }
        }
        for fp in files {
            let rel = rel_path(fp, root);
            let is_vue = fp.ends_with(".vue");
            let is_js_like = is_vue || has_ext(fp, JS_TS_EXTS);
            let mut in_block = false;
            let owned_lines;
            let shared_lines;
            let scan_lines: &[String] = if is_vue {
                owned_lines = vue_script_lines(cache.text_ref(fp));
                &owned_lines
            } else {
                shared_lines = cache.shared_lines(fp);
                &shared_lines
            };
            for (idx, raw) in scan_lines.iter().enumerate() {
                let lineno = idx + 1;
                let (code, next) = if is_js_like { strip_js_comments(raw, in_block) } else { (raw.clone(), false) };
                in_block = next;
                if !line_hits(&code) {
                    continue;
                }
                let cleaned = js_line_str_clean(&code);
                let def_here = def_names_by_loc.get(&(rel.clone(), lineno));
                let mut found = BTreeSet::new();
                for caps in call_pat.captures_iter(&cleaned) {
                    found.insert(caps[1].to_string());
                }
                for n in found {
                    if def_here.is_some_and(|set| set.contains(&n)) {
                        continue;
                    }
                    calls.push(json!({"name": n, "file": rel, "line": lineno}));
                }
            }
        }
    }
    for bucket in [&defs, &calls, &str_refs, &props, &obj_keys] {
        for item in bucket {
            if let (Some(file), Some(line)) = (item.get("file").and_then(|v| v.as_str()), item.get("line").and_then(|v| v.as_u64())) {
                covered_locs.insert((file.to_string(), line as usize));
            }
        }
    }
    let mut trunc = serde_json::Map::new();
    json!({
        "definitions": cap_results(defs, limit, "js_defs", &mut trunc, &q, query, false),
        "calls": cap_results(calls, limit, "js_calls", &mut trunc, &q, query, false),
        "str_refs": cap_results(str_refs, limit, "js_str_refs", &mut trunc, &q, query, false),
        "props": cap_results(props, sub_limit(limit, 60), "js_props", &mut trunc, &q, query, false),
        "obj_keys": cap_results(obj_keys, limit, "js_obj_keys", &mut trunc, &q, query, false),
        "truncated": trunc,
    })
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
