//! Recognize HTTP handlers attached to Vite's dev and preview Connect servers.

use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::cache::FileCache;
use crate::constants::HTTP_VERBS;
use crate::discovery::rel_path;
use crate::frameworks::common::{normalize_api_path, route_service_for};
use crate::frameworks::node_web::{function_body, LiteralPositions, NodeModule};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::js_source::{is_identifier, JsSource, Token};

const CONFIG_NAMES: &[&str] = &[
    "vite.config.js",
    "vite.config.ts",
    "vite.config.mjs",
    "vite.config.mts",
    "vite.config.cjs",
    "vite.config.cts",
];
const HOOKS: &[&str] = &["configureServer", "configurePreviewServer"];

fn js_text(js: &JsSource, index: isize) -> &str {
    if index < 0 {
        ""
    } else {
        js.text(index as usize)
    }
}

fn words_eq(js: &JsSource, start: usize, end: usize, expected: &[&str]) -> bool {
    js.words(start, end) == expected
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn local_helper(js: &JsSource, name: &str, at: usize) -> Option<(String, usize, usize)> {
    let mut scopes: Vec<(isize, usize)> = js
        .closes
        .iter()
        .filter(|(start, end)| **start < at && at < **end && js.text(**start) == "{")
        .map(|(start, end)| (*start as isize, *end))
        .collect();
    scopes.push((-1, js.tokens.len()));
    scopes.sort_by(|a, b| b.cmp(a));
    for (start, end) in scopes {
        let mut i = (start + 1) as usize;
        while i < end {
            let word = js.text(i);
            if js.text(i + 1) == name {
                if word == "function" {
                    return function_body(js, i);
                }
                if word == "const" && js.text(i + 2) == "=" {
                    return function_body(js, i + 3);
                }
            }
            i = js.closes.get(&i).copied().unwrap_or(i) + 1;
        }
    }
    None
}

fn hook_bodies(js: &JsSource) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if !HOOKS.contains(&token.text.as_str()) {
            continue;
        }
        let body = if js.text(i + 1) == "(" {
            function_body(js, i + 1)
        } else if js.text(i + 1) == ":" {
            let name = js.text(i + 2);
            function_body(js, i + 2).or_else(|| local_helper(js, name, i))
        } else {
            None
        };
        if let Some(body) = body {
            out.push(body);
        }
    }
    out
}

fn method_guards(js: &JsSource, req: &str, start: usize, end: usize) -> Vec<String> {
    let mut out = Vec::new();
    for i in start..end {
        if !words_eq(js, i, i + 7, &["if", "(", req, ".", "method", "=", "="]) {
            continue;
        }
        let value = i + if js.text(i + 7) == "=" { 8 } else { 7 };
        if let Some(literal) = js.literal((value, value + 1), false) {
            if let Some(verb) = literal.literal(false) {
                if HTTP_VERBS.contains(&verb.as_str()) {
                    out.push(verb);
                }
            }
        }
    }
    out
}

fn path_guard(js: &JsSource, req: &str, next_name: &str, start: usize, end: usize) -> Option<Token> {
    let mut aliases = HashSet::new();
    let mut paths = Vec::new();
    for i in start..end {
        if js.text(i) == "const"
            && is_identifier(js.text(i + 1))
            && words_eq(js, i + 2, i + 6, &["=", req, ".", "url"])
        {
            aliases.insert(js.text(i + 1).to_string());
        }
        if !words_eq(js, i, i + 2, &["if", "("]) {
            continue;
        }
        let mut value = i + 2;
        if words_eq(js, value, value + 3, &[req, ".", "url"]) {
            value += 3;
        } else if aliases.contains(js.text(value)) {
            value += 1;
        } else {
            continue;
        }
        if !words_eq(js, value, value + 2, &["!", "="]) {
            continue;
        }
        value += if js.text(value + 2) == "=" { 3 } else { 2 };
        if !words_eq(js, value + 1, value + 6, &[")", "return", next_name, "(", ")"]) {
            continue;
        }
        if let Some(path) = js.literal((value, value + 1), false) {
            if path.literal(false).unwrap_or_default().starts_with('/') {
                paths.push(path.clone());
            }
        }
    }
    if paths.len() == 1 {
        paths.into_iter().next()
    } else {
        None
    }
}

fn stack_routes(
    module: &NodeModule,
    stack: &[&str],
    start: usize,
    end: usize,
) -> Vec<(Token, String, bool, usize, usize)> {
    let js = &module.js;
    let mut use_pat: Vec<&str> = stack.to_vec();
    use_pat.extend([".", "use", "("]);
    let mut out = Vec::new();
    for i in (start + 1)..end {
        if js.words(i, i + use_pat.len()) != use_pat || js_text(js, i as isize - 1) == "." {
            continue;
        }
        let opening = i + use_pat.len() - 1;
        let parts = js.parts(opening);
        if parts.len() >= 2 {
            if let Some(mount) = js.literal(parts[0], false) {
                let path = mount.literal(false).unwrap_or_default();
                if path.starts_with('/') && !path.trim_matches('/').is_empty() {
                    out.push((mount.clone(), "ANY".into(), true, 0, 0));
                }
                continue;
            }
        }
        let first = opening + 1;
        if js.text(first) != "(" {
            continue;
        }
        let args = js.parts(first);
        let body = js.closes.get(&first).copied().unwrap_or(first) + 2;
        let body_end = js.closes.get(&body).copied().unwrap_or(body);
        if args.len() != 3 || js.words(body.saturating_sub(1), body + 1) != [ "=>", "{" ] || body_end <= body {
            continue;
        }
        let req = js.text(args[0].0).to_string();
        let next_name = js.text(args[2].0).to_string();
        let Some(path) = path_guard(js, &req, &next_name, body + 1, body_end) else {
            continue;
        };
        let mut methods: HashSet<String> = method_guards(js, &req, body + 1, body_end).into_iter().collect();
        for j in (body + 1)..body_end {
            if js_text(js, j as isize - 1) == "." || js.words(j + 1, j + 3) != ["(", req.as_str()] {
                continue;
            }
            if let Some(responder) = module.functions.get(js.text(j)) {
                if (responder.1, responder.2) != (start, end) {
                    methods.extend(method_guards(js, &responder.0, responder.1 + 1, responder.2));
                }
            }
        }
        let body_start_line = js.tokens.get(body).map(|t| t.line).unwrap_or(0);
        let body_end_line = js.tokens.get(body_end).map(|t| t.line).unwrap_or(0);
        let mut sorted: Vec<String> = methods.into_iter().collect();
        sorted.sort();
        for method in sorted {
            out.push((path.clone(), method, false, body_start_line, body_end_line));
        }
    }
    out
}

fn proxy_regex_meta(key: &str) -> bool {
    key.chars().any(|c| matches!(c, '\\' | '[' | ']' | '(' | ')' | '|' | '+' | '?' | '*'))
}

fn normalize_proxy_prefix(raw_key: &str) -> String {
    let mut key = raw_key.trim().to_string();
    if key.starts_with("^/") {
        key = key[1..].to_string();
        for suffix in ["(?:/.*)?", "/.*", ".*"] {
            if key.ends_with(suffix) {
                key.truncate(key.len() - suffix.len());
                break;
            }
        }
    }
    if !key.starts_with('/') || proxy_regex_meta(&key) {
        return String::new();
    }
    key.trim_end_matches('/').to_string()
}

fn proxy_block_open(js: &JsSource, span: (usize, usize)) -> isize {
    let (first, last) = span;
    if js.text(first) == "{" {
        return first as isize;
    }
    if last == first + 1 && is_identifier(js.text(first)) {
        let name = js.text(first);
        for (i, tok) in js.tokens.iter().enumerate() {
            if !matches!(tok.text.as_str(), "const" | "let" | "var") || js.text(i + 1) != name {
                continue;
            }
            let mut pos = i + 2;
            if js.text(pos) == ":" {
                let line = tok.line;
                while pos < js.tokens.len() && js.tokens[pos].line == line && !matches!(js.text(pos), "=" | ";") {
                    pos += 1;
                }
            }
            if js.words(pos, pos + 2) == ["=", "{"] {
                return (pos + 1) as isize;
            }
        }
    }
    -1
}

fn proxy_prefixes(js: &JsSource) -> (HashSet<String>, Vec<Token>) {
    let mut prefixes = HashSet::new();
    let mut lit_tokens = Vec::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if !matches!(token.text.as_str(), "server" | "preview") || js.words(i + 1, i + 3) != [":", "{"] {
            continue;
        }
        let props = js.properties(i + 2);
        let mut proxy_span = props.get("proxy").copied();
        if proxy_span.is_none() {
            for (start, end) in js.parts(i + 2) {
                if end == start + 1 && js.text(start) == "proxy" {
                    proxy_span = Some((start, end));
                    break;
                }
            }
        }
        let Some(proxy_span) = proxy_span else { continue };
        let proxy_open = proxy_block_open(js, proxy_span);
        if proxy_open < 0 || !js.closes.contains_key(&(proxy_open as usize)) {
            continue;
        }
        let proxy_open = proxy_open as usize;
        let proxy_end = js.closes[&proxy_open];
        for j in (proxy_open + 1)..proxy_end {
            if let Some(tok) = js.tokens.get(j) {
                if tok.literal(true).is_some() {
                    lit_tokens.push(tok.clone());
                }
            }
        }
        for (start, end) in js.parts(proxy_open) {
            if start + 2 < end && js.text(start + 1) == ":" {
                let raw_key = js.tokens.get(start).and_then(|t| t.literal(false)).unwrap_or_else(|| js.text(start).to_string());
                let pref = normalize_proxy_prefix(&raw_key);
                if !pref.is_empty() {
                    prefixes.insert(pref);
                }
            }
        }
    }
    (prefixes, lit_tokens)
}

pub struct ViteAdapter;

impl ViteAdapter {
    pub fn name(&self) -> &'static str {
        "vite"
    }

    pub fn detect(&self, files: &DiscoveredFiles, _cache: &mut FileCache) -> bool {
        files
            .js_non_vendor_files
            .iter()
            .chain(files.ts_files.iter())
            .any(|fp| CONFIG_NAMES.contains(&file_name(fp)))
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
        let mut sources_abs: IndexMap<String, String> = IndexMap::new();
        let mut sources: HashSet<String> = HashSet::new();
        for fp in files.js_non_vendor_files.iter().chain(files.ts_files.iter()) {
            let rel = rel_path(fp, root);
            sources.insert(rel.clone());
            sources_abs.insert(rel, fp.clone());
        }
        let mut modules: HashMap<String, NodeModule> = HashMap::new();
        let mut targets: HashSet<(String, String)> = HashSet::new();
        let mut routes: Vec<(String, Token, String, bool, usize, usize)> = Vec::new();
        for (rel, fp) in &sources_abs {
            if !CONFIG_NAMES.contains(&file_name(fp)) {
                continue;
            }
            let src = cache.read_text(fp);
            let has_hooks = src.contains("configureServer") || src.contains("configurePreviewServer");
            let has_proxy = src.contains("proxy");
            if !has_hooks && !has_proxy {
                continue;
            }
            let js = cache.shared_js(fp);
            if has_hooks && js.bindings(false).iter().any(|binding| binding.module == "vite") {
                let module = NodeModule::new(rel, js.clone(), &sources);
                for (server, start, end) in hook_bodies(&js) {
                    let stack = [server.as_str(), ".", "middlewares"];
                    for item in stack_routes(&module, &stack, start, end) {
                        routes.push((rel.clone(), item.0, item.1, item.2, item.3, item.4));
                    }
                    for j in (start + 1)..end {
                        if js.words(j + 1, j + 6) != ["(", server.as_str(), ".", "middlewares", ")"]
                            || js_text(&js, j as isize - 1) == "."
                        {
                            continue;
                        }
                        let name = js.text(j);
                        if let Some(target) = module.imports.get(name) {
                            targets.insert(target.clone());
                        } else if let Some(helper) = local_helper(&js, name, j) {
                            for item in stack_routes(&module, &[helper.0.as_str()], helper.1, helper.2) {
                                routes.push((rel.clone(), item.0, item.1, item.2, item.3, item.4));
                            }
                        }
                    }
                }
                modules.insert(rel.clone(), module);
            }
            if has_proxy {
                let (prefixes, lit_tokens) = proxy_prefixes(&js);
                facts.proxy_prefixes.extend(prefixes);
                if let Some(route_literals) = route_literals.as_mut() {
                    if !lit_tokens.is_empty() {
                        let file_lits = route_literals.entry(rel.clone()).or_default();
                        for tok in lit_tokens {
                            file_lits.entry(tok.line).or_default().insert(tok.column);
                        }
                    }
                }
            }
        }
        let mut target_list: Vec<(String, String)> = targets.into_iter().collect();
        target_list.sort();
        for (rel, exported) in target_list {
            if !sources_abs.contains_key(&rel) {
                continue;
            }
            if !modules.contains_key(&rel) {
                let fp = sources_abs.get(&rel).cloned().unwrap_or_default();
                modules.insert(rel.clone(), NodeModule::new(&rel, cache.shared_js(&fp), &sources));
            }
            let module = modules.get(&rel).unwrap();
            let exported_name = module.exports.get(&exported).cloned().unwrap_or_default();
            if let Some(helper) = module.functions.get(&exported_name).cloned() {
                for item in stack_routes(module, &[helper.0.as_str()], helper.1, helper.2) {
                    routes.push((rel.clone(), item.0, item.1, item.2, item.3, item.4));
                }
            }
        }
        for (rel, token, method, is_mount, handler_start, handler_end) in routes {
            let mut path = token.literal(false).unwrap_or_default();
            if is_mount {
                path = format!("{}/*", path.trim_end_matches('/'));
            }
            let mut route = RouteDef::new(method, path.clone(), normalize_api_path(&path), rel.clone(), token.line);
            route.service = route_service_for(&rel, config);
            route.handler_line = handler_start;
            route.handler_end_line = handler_end;
            facts.routes.push(route);
            if let Some(route_literals) = route_literals.as_mut() {
                route_literals
                    .entry(rel)
                    .or_default()
                    .entry(token.line)
                    .or_default()
                    .insert(token.column);
            }
        }
        facts
    }
}
