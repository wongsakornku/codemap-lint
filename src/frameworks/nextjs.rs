//! Next.js App and Pages Router framework adapter.

use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::constants::{DEFAULT_API_PREFIXES, HTTP_VERBS};
use crate::discovery::rel_path;
use crate::frameworks::common::normalize_api_path;
use crate::frameworks::node_web::LiteralPositions;
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::js_source::{is_identifier, JsSource, Token};

const CONFIG_NAMES: &[&str] = &[
    "next.config.js",
    "next.config.mjs",
    "next.config.ts",
    "next.config.cjs",
    "next.config.mts",
    "next.config.cts",
];

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn normalize_rewrite_source(raw: &str) -> String {
    let trimmed = raw.trim();
    if !trimmed.starts_with('/') {
        return String::new();
    }
    let mut segs = Vec::new();
    for seg in trimmed[1..].split('/') {
        if seg.is_empty() {
            continue;
        }
        if seg.contains([':', '*', '(', '[']) {
            break;
        }
        segs.push(seg);
    }
    if segs.is_empty() {
        String::new()
    } else {
        format!("/{}", segs.join("/"))
    }
}

fn skip_to_body_brace(js: &JsSource, mut pos: usize) -> Option<(usize, usize)> {
    let n = js.tokens.len();
    let mut angle_depth = 0i32;
    let mut saw_colon = false;
    while pos < n {
        let t = js.text(pos);
        if t == "<" {
            angle_depth += 1;
        } else if t == ">" && angle_depth > 0 {
            angle_depth -= 1;
        } else if angle_depth == 0 {
            if t == ":" {
                saw_colon = true;
            } else if t == "{" {
                let &close = js.closes.get(&pos)?;
                if saw_colon && matches!(js.text(close + 1), "[" | "|" | "&" | "{") {
                    pos = close + 1;
                    continue;
                }
                return Some((pos, close));
            } else if t == ";" || t == "," {
                return None;
            }
        }
        pos += 1;
    }
    None
}

fn rewrite_prefixes(js: &JsSource) -> (HashSet<String>, Vec<Token>) {
    let mut prefixes = HashSet::new();
    let mut lit_tokens = Vec::new();
    let n = js.tokens.len();
    for (i, token) in js.tokens.iter().enumerate() {
        if token.text != "rewrites" || (i > 0 && js.text(i - 1) == ".") {
            continue;
        }
        let next = js.text(i + 1);
        let body_span: Option<(usize, usize)> = if next == "(" {
            let Some(&params_close) = js.closes.get(&(i + 1)) else {
                continue;
            };
            skip_to_body_brace(js, params_close + 1)
        } else if next == ":" {
            let mut pos = i + 2;
            if js.text(pos) == "async" {
                pos += 1;
            }
            let saw_fn = js.text(pos) == "function";
            if saw_fn {
                pos += 1;
            }
            let saw_params = js.text(pos) == "(";
            if saw_params
                && let Some(&params_close) = js.closes.get(&pos)
            {
                pos = params_close + 1;
            }
            if saw_fn {
                skip_to_body_brace(js, pos)
            } else if saw_params {
                let mut angle_depth = 0i32;
                let mut brace_depth = 0i32;
                let mut bracket_depth = 0i32;
                let mut paren_depth = 0i32;
                while pos < n {
                    let t = js.text(pos);
                    match t {
                        "<" => angle_depth += 1,
                        ">" if angle_depth > 0 => angle_depth -= 1,
                        "{" => brace_depth += 1,
                        "}" if brace_depth > 0 => brace_depth -= 1,
                        "[" => bracket_depth += 1,
                        "]" if bracket_depth > 0 => bracket_depth -= 1,
                        "(" => paren_depth += 1,
                        ")" if paren_depth > 0 => paren_depth -= 1,
                        "=>" if angle_depth == 0
                            && brace_depth == 0
                            && bracket_depth == 0
                            && paren_depth == 0 =>
                        {
                            pos += 1;
                            break;
                        }
                        ";" | ","
                            if angle_depth == 0
                                && brace_depth == 0
                                && bracket_depth == 0
                                && paren_depth == 0 =>
                        {
                            pos = n;
                            break;
                        }
                        _ => {}
                    }
                    pos += 1;
                }
                if pos < n && matches!(js.text(pos), "{" | "[" | "(") {
                    js.closes.get(&pos).map(|&end| (pos, end))
                } else {
                    None
                }
            } else if pos < n && matches!(js.text(pos), "{" | "[") {
                js.closes.get(&pos).map(|&end| (pos, end))
            } else {
                None
            }
        } else {
            None
        };

        let Some((body_start, body_end)) = body_span else {
            continue;
        };
        for idx in body_start..=body_end {
            if js.text(idx) != "{" {
                continue;
            }
            let props = js.properties(idx);
            let (Some(&source_span), Some(&dest_span)) = (props.get("source"), props.get("destination")) else {
                continue;
            };
            if let Some(src_tok) = js.literal(source_span, true) {
                lit_tokens.push(src_tok.clone());
                if let Some(val) = src_tok.literal(false) {
                    let pref = normalize_rewrite_source(&val);
                    if !pref.is_empty() {
                        prefixes.insert(pref);
                    }
                }
            }
            if let Some(dest_tok) = js.literal(dest_span, true) {
                lit_tokens.push(dest_tok.clone());
            }
        }
    }
    (prefixes, lit_tokens)
}

fn pages_api_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|/)pages/(api/.+)\.(?:tsx?|jsx?|mjs)$").unwrap())
}

fn next_route_file_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|/)app/(?:(.+)/)?route\.(?:ts|tsx|js|mjs)$").unwrap())
}

fn route_group_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\([^)]+\)$").unwrap())
}

fn pages_api_capture(path: &str) -> Option<String> {
    let caps = pages_api_re().captures(path)?;
    let group = caps.get(1)?.as_str();
    if group.ends_with(".d") {
        return None;
    }
    Some(group.to_string())
}

fn words_eq(js: &JsSource, start: isize, end: isize, expected: &[&str]) -> bool {
    let len = js.tokens.len() as isize;
    let s = if start < 0 { (len + start).max(0) } else { start.min(len) };
    let e = if end < 0 { (len + end).max(0) } else { end.min(len) };
    if s >= e {
        expected.is_empty()
    } else {
        js.words(s as usize, e as usize) == expected
    }
}

pub fn nextjs_route_path(rel: &str, api_prefixes: &[String]) -> Option<String> {
    let norm_rel = rel.replace('\\', "/");
    let app = next_route_file_re().captures(&norm_rel);
    let raw_sub = if let Some(pages) = pages_api_capture(&norm_rel) {
        pages.strip_suffix("/index").unwrap_or(&pages).to_string()
    } else if let Some(caps) = app {
        caps.get(1).map(|m| m.as_str().to_string()).unwrap_or_default()
    } else {
        return None;
    };
    let segs: Vec<&str> = raw_sub
        .split('/')
        .filter(|s| !s.is_empty() && !route_group_re().is_match(s))
        .collect();
    let url_path = if segs.is_empty() {
        "/".into()
    } else {
        format!("/{}", segs.join("/"))
    };
    let prefs: Vec<String> = if api_prefixes.is_empty() {
        DEFAULT_API_PREFIXES.iter().map(|s| s.to_string()).collect()
    } else {
        api_prefixes.to_vec()
    };
    for pref in prefs {
        let trimmed = pref.trim_end_matches('/');
        if url_path == trimmed || url_path.starts_with(&format!("{trimmed}/")) {
            return Some(url_path);
        }
    }
    None
}

fn value_exports(js: &JsSource) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if token.text != "export" {
            continue;
        }
        let start = i + 1;
        let kind = js.text(start);
        if kind == "default" {
            out.push((kind.to_string(), token.line));
        } else if kind == "{" {
            for (first, end) in js.parts(start) {
                let names = js.words(first, end);
                if names.len() == 1 || (names.len() == 3 && names[1] == "as") {
                    if is_identifier(names[names.len() - 1]) {
                        out.push((names[names.len() - 1].to_string(), js.tokens.get(first).map(|t| t.line).unwrap_or(0)));
                    }
                }
            }
        } else {
            let mut start = start;
            if kind == "async" {
                start += 1;
            }
            if matches!(js.text(start), "function" | "const" | "let" | "var") {
                let name = js.text(start + 1);
                if is_identifier(name) {
                    out.push((name.to_string(), token.line));
                }
            }
        }
    }
    out
}

fn pages_methods(js: &JsSource) -> Vec<(String, usize)> {
    let export_line = value_exports(js)
        .into_iter()
        .find(|(name, _)| name == "default")
        .map(|(_, line)| line)
        .unwrap_or(0);
    if export_line == 0 {
        return Vec::new();
    }
    let mut condition_end: isize = -1;
    let mut methods: Vec<(String, usize)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if token.text == "if" && js.text(i + 1) == "(" {
            condition_end = js.closes.get(&(i + 1)).copied().map(|v| v as isize).unwrap_or(-1);
        }
        if !matches!(token.text.as_str(), "req" | "request") || js.words(i + 1, i + 3) != [".", "method"] {
            continue;
        }
        let op = js.words(i + 3, i + 5);
        if op == ["=", "="] || op == ["!", "="] {
            let value = i + 5 + usize::from(js.text(i + 5) == "=");
            if (value as isize) >= condition_end {
                continue;
            }
            let mut body = (condition_end as usize) + 1;
            let braced = js.text(body) == "{";
            if braced {
                body += 1;
            }
            let returns = js.text(body) == "return";
            let response = body + usize::from(returns);
            let sets_status = matches!(js.text(response), "res" | "response")
                && js.words(response + 1, response + 4) == [".", "status", "("];
            let rejects = sets_status && js.words(response + 4, response + 8) == ["4", "0", "5", ")"];
            if op[0] == "!" {
                if !(words_eq(js, i as isize - 2, i as isize, &["if", "("])
                    && (value as isize) + 1 == condition_end
                    && returns
                    && rejects)
                {
                    continue;
                }
            } else if rejects || !(braced || returns || sets_status) {
                continue;
            }
            if let Some(verb) = js.literal((value, value + 1), false) {
                if let Some(name) = verb.literal(false) {
                    if HTTP_VERBS.contains(&name.as_str()) && seen.insert(name.clone()) {
                        methods.push((name, token.line));
                    }
                }
            }
        } else if words_eq(js, i as isize - 2, i as isize, &["switch", "("]) && js.text(i + 4) == "{" {
            let mut j = i + 5;
            let switch_end = js.closes.get(&(i + 4)).copied().unwrap_or(i);
            while j < switch_end {
                if js.text(j) == "case" {
                    if let Some(verb) = js.literal((j + 1, j + 2), false) {
                        if let Some(name) = verb.literal(false) {
                            if HTTP_VERBS.contains(&name.as_str()) && seen.insert(name.clone()) {
                                methods.push((name, js.tokens.get(j).map(|t| t.line).unwrap_or(0)));
                            }
                        }
                    }
                }
                j = js.closes.get(&j).copied().unwrap_or(j) + 1;
            }
        }
    }
    if methods.is_empty() {
        vec![("ANY".into(), export_line)]
    } else {
        methods
    }
}

pub struct NextJSAdapter;

impl NextJSAdapter {
    pub fn name(&self) -> &'static str {
        "nextjs"
    }

    pub fn detect(&self, files: &DiscoveredFiles, _cache: &mut FileCache) -> bool {
        files.ts_files.iter().chain(files.js_non_vendor_files.iter()).any(|fp| {
            let path = fp.replace('\\', "/");
            CONFIG_NAMES.contains(&file_name(fp))
                || next_route_file_re().is_match(&path)
                || pages_api_capture(&path).is_some()
        })
    }

    pub fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        self.extract_facts_with(files, root, cache, config, None)
    }

    pub fn extract_facts_with(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
        mut route_literals: Option<&mut HashMap<String, LiteralPositions>>,
    ) -> LayerFacts {
        let mut facts = LayerFacts::default();
        if !self.detect(files, cache) {
            return facts;
        }
        for fp in files.ts_files.iter().chain(files.js_non_vendor_files.iter()) {
            let rel = rel_path(fp, root);
            if CONFIG_NAMES.contains(&file_name(fp)) {
                let src = cache.read_text(fp);
                if src.contains("rewrites") {
                    let js = cache.shared_js(fp);
                    let (prefixes, lit_tokens) = rewrite_prefixes(&js);
                    facts.proxy_prefixes.extend(prefixes);
                    if let Some(route_literals) = route_literals.as_mut()
                        && !lit_tokens.is_empty()
                    {
                        let file_lits = route_literals.entry(rel.clone()).or_default();
                        for tok in lit_tokens {
                            file_lits.entry(tok.line).or_default().insert(tok.column);
                        }
                    }
                }
            }
            let Some(url_path) = nextjs_route_path(&rel, &config.api_prefixes) else {
                continue;
            };
            let norm = normalize_api_path(&url_path);
            let js = cache.shared_js(fp);
            let is_pages = pages_api_capture(&rel.replace('\\', "/")).is_some();
            let methods = if is_pages {
                pages_methods(&js)
            } else {
                value_exports(&js)
                    .into_iter()
                    .filter(|(name, _)| HTTP_VERBS.contains(&name.as_str()))
                    .collect()
            };
            for (method, line) in methods {
                let mut route = RouteDef::new(method.clone(), url_path.clone(), norm.clone(), rel.clone(), line);
                if !is_pages {
                    route.handler = method;
                    route.handler_line = line;
                }
                facts.routes.push(route);
            }
        }
        facts
    }
}
