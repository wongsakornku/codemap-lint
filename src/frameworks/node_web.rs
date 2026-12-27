//! Static route extraction for Express, Fastify, and Hono.

use indexmap::{IndexMap, IndexSet};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use crate::cache::FileCache;
use crate::constants::HTTP_VERBS;
use crate::discovery::rel_path;
use crate::frameworks::common::{file_name, join_url_prefix, normalize_api_path, posix_dirname, route_service_for};
use crate::models::{DiscoveredFiles, LayerFacts, OutlineItem, ProjectConfig, RouteDef};
use crate::parsers::js_source::{is_identifier, normalize_posix, resolve_module, JsSource, Token};

const PACKAGES: &[&str] = &["express", "fastify", "hono"];
const FASTMCP_PACKAGE: &str = "fastmcp";
const RAW_HTTP_MODULES: &[&str] = &["http", "node:http", "https", "node:https"];
const STATIC_ASSET_EXTS: &[&str] = &[
    ".html", ".htm", ".css", ".js", ".mjs", ".ico", ".png", ".jpg", ".svg", ".woff", ".woff2", ".map",
];

pub type LiteralPositions = HashMap<usize, HashSet<usize>>;
type Owner = (String, String);

#[derive(Clone, Debug)]
pub(crate) struct Mount {
    parent: Owner,
    module: String,
    name: String,
    prefix: String,
    factory: Option<&'static str>,
}

#[derive(Clone, Debug)]
pub(crate) struct Route {
    method: String,
    path: String,
    line: usize,
    handler: String,
    handler_line: usize,
    handler_end_line: usize,
    end_line: usize,
}

fn close_or(js: &JsSource, idx: usize) -> usize {
    js.closes.get(&idx).copied().unwrap_or(idx)
}

fn token_line(js: &JsSource, idx: usize) -> usize {
    js.tokens.get(idx).map(|t| t.line).unwrap_or(0)
}

fn span_literal(js: &JsSource, span: (usize, usize)) -> Option<&Token> {
    js.literal(span, false)
}

fn literal_value(js: &JsSource, span: (usize, usize)) -> Option<String> {
    span_literal(js, span).and_then(|t| t.literal(false))
}

fn quoted_package(src: &str, package: &str) -> bool {
    src.contains(&format!("'{package}'"))
        || src.contains(&format!("\"{package}\""))
        || src.contains(&format!("`{package}`"))
}

fn is_fastmcp_module(module: &str) -> bool {
    if module == FASTMCP_PACKAGE {
        return true;
    }
    let name = file_name(module);
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
    stem == "FastMCP"
}

pub fn maybe_imports_framework(src: &str) -> bool {
    (src.contains("import") || src.contains("require"))
        && (PACKAGES.iter().any(|p| quoted_package(src, p))
            || ((quoted_package(src, FASTMCP_PACKAGE) || src.contains("FastMCP")) && src.contains("getApp")))
}

fn has_fastmcp_get_app(js: &JsSource, fastmcp_imported: bool) -> bool {
    fastmcp_imported && js.tokens.iter().any(|tok| tok.text == "getApp")
}

fn has_framework_import(js: &JsSource) -> bool {
    let mut fastmcp_imported = false;
    for binding in js.bindings(false) {
        if PACKAGES.contains(&binding.module.as_str()) {
            return true;
        }
        if is_fastmcp_module(&binding.module)
            && (binding.module == FASTMCP_PACKAGE || binding.member == "FastMCP")
        {
            fastmcp_imported = true;
        }
    }
    for (i, token) in js.tokens.iter().enumerate() {
        if token.text == "import"
            && let Some(module) = literal_value(js, (i + 1, i + 2))
        {
            if PACKAGES.contains(&module.as_str()) {
                return true;
            }
            if module == FASTMCP_PACKAGE {
                fastmcp_imported = true;
            }
        }
        if token.text == "require" && js.text(i + 1) == "(" {
            let args = js.parts(i + 1);
            if let Some(first) = args.first()
                && let Some(package) = literal_value(js, *first)
            {
                if PACKAGES.contains(&package.as_str()) {
                    return true;
                }
                if package == FASTMCP_PACKAGE {
                    fastmcp_imported = true;
                }
            }
        }
    }
    has_fastmcp_get_app(js, fastmcp_imported)
}

pub fn maybe_raw_http_server(src: &str) -> bool {
    src.contains("createServer") && src.contains("http")
}

fn has_raw_http_server(js: &JsSource) -> bool {
    if !js.tokens.iter().any(|tok| tok.text == "createServer") {
        return false;
    }
    if js.bindings(false).iter().any(|b| RAW_HTTP_MODULES.contains(&b.module.as_str())) {
        return true;
    }
    for (i, token) in js.tokens.iter().enumerate() {
        if token.text == "require" && js.text(i + 1) == "(" {
            let args = js.parts(i + 1);
            if let Some(first) = args.first()
                && let Some(package) = literal_value(js, *first)
                    && RAW_HTTP_MODULES.contains(&package.as_str()) {
                        return true;
                    }
        }
    }
    false
}

fn methods_set() -> HashSet<&'static str> {
    let mut out: HashSet<&str> = HTTP_VERBS.iter().map(|v| match *v {
        "GET" => "get",
        "POST" => "post",
        "PUT" => "put",
        "PATCH" => "patch",
        "DELETE" => "delete",
        "HEAD" => "head",
        "OPTIONS" => "options",
        other => other,
    }).collect();
    out.insert("all");
    out
}

fn route_handler_info(js: &JsSource, args: &[(usize, usize)]) -> (String, usize, usize) {
    if args.len() < 2 {
        return (String::new(), 0, 0);
    }
    let (start, end) = args[args.len() - 1];
    if end == start + 1 && is_identifier(js.text(start)) {
        return (js.text(start).to_string(), 0, 0);
    }
    let mut idx = start;
    if js.text(idx) == "async" {
        idx += 1;
    }
    if js.text(idx) == "function" {
        idx += 1;
        if is_identifier(js.text(idx)) {
            idx += 1;
        }
    }
    if js.text(idx) == "(" && js.closes.contains_key(&idx) {
        idx = js.closes[&idx] + 1;
    } else if is_identifier(js.text(idx)) {
        idx += 1;
    } else {
        return (String::new(), 0, 0);
    }
    if js.text(idx) == ":" {
        while idx < end && !matches!(js.text(idx), "=>" | "{" | ";") {
            idx = close_or(js, idx) + 1;
        }
    }
    if js.text(idx) == "=>" {
        idx += 1;
    }
    if idx < end && js.text(idx) == "{" && js.closes.contains_key(&idx) {
        return (String::new(), token_line(js, idx), token_line(js, js.closes[&idx]));
    }
    if idx < end {
        return (String::new(), token_line(js, idx), token_line(js, end.saturating_sub(1)));
    }
    (String::new(), 0, 0)
}

fn ends_with_static_asset(raw: &str) -> bool {
    STATIC_ASSET_EXTS.iter().any(|ext| raw.ends_with(ext))
}

fn extract_raw_http_routes(js: &JsSource, literals: &mut LiteralPositions) -> Vec<Route> {
    let mut if_blocks: Vec<(usize, usize, isize, isize)> = Vec::new();
    for (k, tok) in js.tokens.iter().enumerate() {
        if tok.text == "if" && js.text(k + 1) == "(" && js.closes.contains_key(&(k + 1)) {
            let cond_open = k + 1;
            let cond_close = js.closes[&cond_open];
            let body_open = cond_close + 1;
            if js.text(body_open) == "{" && js.closes.contains_key(&body_open) {
                if_blocks.push((cond_open, cond_close, body_open as isize, js.closes[&body_open] as isize));
            } else {
                if_blocks.push((cond_open, cond_close, -1, -1));
            }
        }
    }

    let enclosing_if = |pos: usize| -> Option<(usize, usize, isize, isize)> {
        let mut found = None;
        for blk in &if_blocks {
            if blk.0 < pos && pos < blk.1 {
                found = Some(*blk);
            }
        }
        found
    };

    let if_methods = |cond_open: usize, cond_close: usize| -> Vec<String> {
        let mut verbs: Vec<String> = Vec::new();
        for m in (cond_open + 1)..cond_close {
            let eq = if js.text(m) == "method" && js.text_at(m as isize - 1) != "." {
                m + 1
            } else if is_identifier(js.text(m)) && js.words_are(m + 1, m + 3, &[".", "method"]) {
                m + 3
            } else {
                continue;
            };
            let lit_idx = if js.words_are(eq, eq + 3, &["=", "=", "="]) {
                eq + 3
            } else if js.words_are(eq, eq + 2, &["=", "="]) {
                eq + 2
            } else {
                continue;
            };
            if let Some(lit) = span_literal(js, (lit_idx, lit_idx + 1)) {
                let verb = lit.literal(false).unwrap_or_default().to_ascii_uppercase();
                if HTTP_VERBS.contains(&verb.as_str()) && !verbs.iter().any(|v| v == &verb) {
                    verbs.push(verb);
                }
            }
        }
        verbs
    };

    let mut routes = Vec::new();
    for (i, tok) in js.tokens.iter().enumerate() {
        let lhs_end = if tok.text == "pathname" && js.text_at(i as isize - 1) != "." {
            i
        } else if is_identifier(&tok.text)
            && (js.words_are(i + 1, i + 3, &[".", "pathname"])
                || js.words_are(i + 1, i + 3, &[".", "url"]))
        {
            i + 2
        } else {
            continue;
        };

        let mut matched_path = String::new();
        let mut path_tok: Option<&Token> = None;
        let eq = lhs_end + 1;
        let mut lit_idx: isize = -1;
        if js.words_are(eq, eq + 3, &["=", "=", "="]) {
            lit_idx = (eq + 3) as isize;
        } else if js.words_are(eq, eq + 2, &["=", "="]) {
            lit_idx = (eq + 2) as isize;
        }
        if lit_idx >= 0 {
            if let Some(cand) = span_literal(js, (lit_idx as usize, lit_idx as usize + 1)) {
                let raw = cand.literal(false).unwrap_or_default();
                if raw.starts_with('/') && raw != "/" && !ends_with_static_asset(&raw) {
                    matched_path = raw;
                    path_tok = Some(cand);
                }
            }
        } else if js.words_are(lhs_end + 1, lhs_end + 4, &[".", "startsWith", "("])
            && js.closes.contains_key(&(lhs_end + 3))
        {
            let args = js.parts(lhs_end + 3);
            if let Some(first) = args.first()
                && let Some(cand) = span_literal(js, *first) {
                    let raw = cand.literal(false).unwrap_or_default();
                    if raw.starts_with('/') && raw != "/" && !ends_with_static_asset(&raw) {
                        matched_path = format!("{}/*", raw.trim_end_matches('/'));
                        path_tok = Some(cand);
                    }
                }
        }

        let Some(path_tok) = path_tok else { continue };
        if matched_path.is_empty() {
            continue;
        }
        literals.entry(path_tok.line).or_default().insert(path_tok.column);
        let (verbs, h_start, h_end, end_line) = if let Some((cond_open, cond_close, body_open, body_close)) = enclosing_if(i) {
            let mut verbs = if_methods(cond_open, cond_close);
            if verbs.is_empty() {
                verbs.push("ANY".into());
            }
            let h_start = if body_open >= 0 { token_line(js, body_open as usize) } else { 0 };
            let h_end = if body_close >= 0 { token_line(js, body_close as usize) } else { 0 };
            let end_line = if h_end != 0 { h_end } else { path_tok.line };
            (verbs, h_start, h_end, end_line)
        } else {
            (vec!["ANY".into()], 0, 0, path_tok.line)
        };
        for verb in verbs {
            routes.push(Route {
                method: verb,
                path: matched_path.clone(),
                line: path_tok.line,
                handler: String::new(),
                handler_line: h_start,
                handler_end_line: h_end,
                end_line,
            });
        }
    }
    routes
}

fn manifest_detected(src: &str) -> bool {
    if !PACKAGES.iter().any(|package| src.contains(package)) {
        return false;
    }
    let Ok(manifest) = serde_json::from_str::<Value>(src) else {
        return false;
    };
    let Some(obj) = manifest.as_object() else {
        return false;
    };
    for key in ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"] {
        if let Some(group) = obj.get(key).and_then(|v| v.as_object())
            && PACKAGES.iter().any(|package| group.contains_key(*package)) {
                return true;
            }
    }
    false
}

fn shlex_split(script: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = script.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    while let Some(c) = chars.next() {
        match c {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '\\' if !in_single => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            c if c.is_whitespace() && !in_single && !in_double => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if in_single || in_double {
        return None;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    Some(out)
}

fn fastify_entries(rel: &str, src: &str, sources: &HashSet<String>) -> HashSet<String> {
    if !src.contains("fastify") {
        return HashSet::new();
    }
    let Ok(manifest) = serde_json::from_str::<Value>(src) else {
        return HashSet::new();
    };
    let Some(scripts) = manifest.get("scripts").and_then(|v| v.as_object()) else {
        return HashSet::new();
    };
    let mut entries = HashSet::new();
    for script in scripts.values() {
        let Some(script) = script.as_str() else { continue };
        if !script.contains("fastify") {
            continue;
        }
        let Some(words) = shlex_split(script) else { continue };
        if words.len() < 3 {
            continue;
        }
        for i in 0..words.len() - 2 {
            if words[i] == "fastify" && words[i + 1] == "start" && !words[i + 2].starts_with('-') {
                let mut specifier = words[i + 2].clone();
                if !(specifier.starts_with("./") || specifier.starts_with("../") || specifier.starts_with('/')) {
                    specifier = format!("./{specifier}");
                }
                let target = resolve_module(rel, &specifier, sources);
                if !target.is_empty() {
                    entries.insert(target);
                }
            }
        }
    }
    entries
}

pub(crate) fn function_body(js: &JsSource, mut start: usize) -> Option<(String, usize, usize)> {
    if js.text(start) == "async" {
        start += 1;
    }
    if js.text(start) == "function" {
        start += 1;
        if is_identifier(js.text(start)) {
            start += 1;
        }
    }
    let receiver = if js.text(start) == "(" {
        js.text(start + 1).to_string()
    } else {
        js.text(start).to_string()
    };
    let mut end = close_or(js, start) + 1;
    if js.text(end) == "=>" {
        end += 1;
    }
    if is_identifier(&receiver) && js.text(end) == "{" && js.closes.contains_key(&end) {
        return Some((receiver, end, js.closes[&end]));
    }
    None
}

pub(crate) struct NodeModule {
    pub rel: String,
    pub js: Arc<JsSource>,
    sources: HashSet<String>,
    chains: HashMap<usize, String>,
    pub tables: HashMap<String, usize>,
    pub loops: Vec<(usize, usize, String, String)>,
    pub imports: HashMap<String, Owner>,
    pub exports: HashMap<String, String>,
    pub receivers: HashMap<String, String>,
    pub express_routers: HashSet<String>,
    pub base_paths: HashMap<String, Token>,
    pub functions: HashMap<String, (String, usize, usize)>,
    packages: HashMap<String, (String, String)>,
    fastmcp_servers: HashSet<String>,
}

impl NodeModule {
    pub(crate) fn new(rel: &str, js: Arc<JsSource>, sources: &HashSet<String>) -> Self {
        let mut module = Self {
            rel: rel.to_string(),
            js,
            sources: sources.clone(),
            chains: HashMap::new(),
            tables: HashMap::new(),
            loops: Vec::new(),
            imports: HashMap::new(),
            exports: HashMap::new(),
            receivers: HashMap::new(),
            express_routers: HashSet::new(),
            base_paths: HashMap::new(),
            functions: HashMap::new(),
            packages: HashMap::new(),
            fastmcp_servers: HashSet::new(),
        };
        for binding in module.js.bindings(false) {
            if PACKAGES.contains(&binding.module.as_str())
                || matches!(
                    binding.module.as_str(),
                    "@fastify/autoload" | "fastify-plugin" | "path" | "node:path" | FASTMCP_PACKAGE
                )
                || (is_fastmcp_module(&binding.module) && binding.member == "FastMCP")
            {
                module.packages.insert(binding.local, (binding.module, binding.member));
            } else {
                let target = resolve_module(rel, &binding.module, &module.sources);
                if !target.is_empty() {
                    module.imports.insert(binding.local, (target, binding.member));
                }
            }
        }
        module.collect_declarations();
        let tables = module.tables.clone();
        for (i, token) in module.js.tokens.iter().enumerate() {
            if tables.contains_key(&token.text) && module.js.words_are(i + 1, i + 4, &[".", "forEach", "("]) {
                let args = module.js.parts(i + 3);
                if let Some(first) = args.first()
                    && let Some(body) = function_body(&module.js, first.0) {
                        module.loops.push((body.1, body.2, body.0, token.text.clone()));
                    }
            }
        }
        module
    }

    fn collect_declarations(&mut self) {
        let n = self.js.tokens.len();
        for i in 0..n {
            let word = self.js.tokens[i].text.clone();
            if matches!(word.as_str(), "const" | "let" | "var") && is_identifier(self.js.text(i + 1)) {
                let name = self.js.text(i + 1).to_string();
                if self.js.text_at(i as isize - 1) == "export" {
                    self.exports.insert(name.clone(), name.clone());
                }
                let mut equals = i + 2;
                if self.js.text(equals) == ":" {
                    let line = self.js.tokens[i].line;
                    while equals < self.js.tokens.len()
                        && self.js.tokens[equals].line == line
                        && !matches!(self.js.text(equals), "=" | ";")
                    {
                        equals += 1;
                    }
                }
                if self.js.text(equals) == "=" {
                    self.receiver(&name, equals + 1);
                    if word == "const" && self.js.text(equals + 1) == "[" {
                        self.tables.insert(name.clone(), equals + 1);
                    }
                    if let Some(body) = function_body(&self.js, equals + 1) {
                        self.functions.insert(name, body);
                    }
                }
            } else if word == "function" && is_identifier(self.js.text(i + 1)) {
                let name = self.js.text(i + 1).to_string();
                if let Some(body) = function_body(&self.js, i) {
                    self.functions.insert(name.clone(), body);
                    let preceding = i as isize - if self.js.text_at(i as isize - 1) == "async" { 2 } else { 1 };
                    if self.js.text_at(preceding) == "default" && self.js.text_at(preceding - 1) == "export" {
                        self.exports.insert("default".into(), name);
                    } else if self.js.text_at(preceding) == "export" {
                        self.exports.insert(name.clone(), name);
                    }
                }
            } else if word == "export" {
                if self.js.text(i + 1) == "{" {
                    self.export_members(i + 1);
                } else if self.js.text(i + 1) == "default" {
                    let start = i + 2;
                    if let Some(body) = function_body(&self.js, start) {
                        self.functions.insert("<default>".into(), body);
                        self.exports.insert("default".into(), "<default>".into());
                    } else if self.receiver("<default>", start) {
                        self.exports.insert("default".into(), "<default>".into());
                    } else if !matches!(self.js.text(start), "new" | "function") && is_identifier(self.js.text(start)) {
                        self.exports.insert("default".into(), self.js.text(start).to_string());
                    }
                }
            } else if word == "module" && self.js.words_are(i + 1, i + 4, &[".", "exports", "="]) {
                let start = i + 4;
                if self.js.text(start) == "{" {
                    self.export_members(start);
                } else if let Some(body) = function_body(&self.js, start) {
                    self.functions.insert("<default>".into(), body);
                    self.exports.insert("default".into(), "<default>".into());
                } else if self.receiver("<default>", start) {
                    self.exports.insert("default".into(), "<default>".into());
                } else if is_identifier(self.js.text(start)) {
                    self.exports.insert("default".into(), self.js.text(start).to_string());
                }
            } else if word == "exports" && self.js.text(i + 1) == "." && self.js.text(i + 3) == "=" {
                let name = self.js.text(i + 2).to_string();
                if let Some(body) = function_body(&self.js, i + 4) {
                    self.functions.insert(name.clone(), body);
                    self.exports.insert(name.clone(), name);
                } else if is_identifier(self.js.text(i + 4)) {
                    self.exports.insert(name, self.js.text(i + 4).to_string());
                }
            }
        }
    }

    fn export_members(&mut self, opening: usize) {
        for (start, end) in self.js.parts(opening) {
            let member = self.js.text(start).to_string();
            if end == start + 1 && is_identifier(&member) {
                self.exports.insert(member.clone(), member);
            } else if end == start + 3 && self.js.text(start + 1) == "as" {
                self.exports.insert(self.js.text(start + 2).to_string(), member);
            } else if end == start + 3 && self.js.text(start + 1) == ":" {
                self.exports.insert(member, self.js.text(start + 2).to_string());
            }
        }
    }

    fn receiver(&mut self, name: &str, mut start: usize) -> bool {
        let constructor = self.js.text(start) == "new";
        if constructor {
            start += 1;
        }
        let receiver = self.js.text(start).to_string();
        let (mut package, mut member) = self.packages.get(&receiver).cloned().unwrap_or_default();
        let mut after = start + 1;
        if self.js.words_are(start, start + 2, &["require", "("]) {
            let args = self.js.parts(start + 1);
            if args.len() == 1
                && let Some(literal) = span_literal(&self.js, args[0]) {
                    package = literal.literal(false).unwrap_or_default();
                    member = "default".into();
                    after = close_or(&self.js, start + 1) + 1;
                }
        }
        if self.js.text(after) == "." {
            member = self.js.text(after + 1).to_string();
            after += 2;
        }
        if self.js.text(after) == "<" {
            let mut depth = 1i32;
            while depth != 0 && !matches!(self.js.text(after + 1), "" | ";") {
                after += 1;
                depth += (self.js.text(after) == "<") as i32 - (self.js.text(after) == ">") as i32;
            }
            after += 1;
        }
        let is_fastmcp_get_app = self.fastmcp_servers.contains(&receiver)
            && self.js.words_are(start + 1, start + 4, &[".", "getApp", "("])
            && self.js.closes.contains_key(&(start + 3));
        let is_hono_base_path = self.receivers.get(&receiver).map(String::as_str) == Some("hono")
            && self.js.words_are(start + 1, start + 4, &[".", "basePath", "("])
            && self.js.closes.contains_key(&(start + 3));
        if is_fastmcp_get_app || is_hono_base_path {
            self.receivers.insert(name.to_string(), "hono".to_string());
            let mut joined_prefix = if is_hono_base_path {
                self.base_paths
                    .get(&receiver)
                    .and_then(|t| t.literal(false))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let mut base_tok: Option<Token> = if is_hono_base_path {
                self.base_paths.get(&receiver).cloned()
            } else {
                None
            };
            let mut tail = if is_fastmcp_get_app {
                self.js.closes[&(start + 3)] + 1
            } else {
                start + 1
            };
            let mut dynamic_base = false;
            while self.js.words_are(tail, tail + 3, &[".", "basePath", "("])
                && self.js.closes.contains_key(&(tail + 2))
            {
                let args = self.js.parts(tail + 2);
                if let Some(first) = args.first()
                    && let Some(path) = span_literal(&self.js, *first)
                    && let Some(val) = path.literal(false)
                {
                    if !dynamic_base {
                        if joined_prefix.is_empty() {
                            joined_prefix = val;
                            base_tok = Some(path.clone());
                        } else {
                            joined_prefix = join_url_prefix(&joined_prefix, &val);
                            base_tok = Some(Token {
                                text: format!("\"{joined_prefix}\""),
                                ..path.clone()
                            });
                        }
                    }
                } else {
                    dynamic_base = true;
                    joined_prefix.clear();
                    base_tok = None;
                }
                tail = self.js.closes[&(tail + 2)] + 1;
            }
            if let Some(tok) = base_tok {
                self.base_paths.insert(name.to_string(), tok);
            }
            if self.js.text(tail) == "." {
                self.chains.insert(tail, name.to_string());
            }
            return true;
        }
        if self.js.text(after) != "(" || !self.js.closes.contains_key(&after) {
            return false;
        }
        if is_fastmcp_module(&package) && member == "FastMCP" {
            self.fastmcp_servers.insert(name.to_string());
            return false;
        }
        let allowed = matches!(
            (package.as_str(), member.as_str()),
            ("express", "default")
                | ("express", "Router")
                | ("fastify", "default")
                | ("fastify", "fastify")
                | ("hono", "Hono")
                | ("hono", "default")
        );
        if allowed {
            self.receivers.insert(name.to_string(), package.clone());
            if package == "express" && member == "Router" {
                self.express_routers.insert(name.to_string());
            }
            let tail = self.js.closes[&after] + 1;
            if self.js.text(tail) == "." {
                self.chains.insert(tail, name.to_string());
            }
            if package == "hono" && self.js.words_are(tail, tail + 3, &[".", "basePath", "("]) {
                let args = self.js.parts(tail + 2);
                if let Some(first) = args.first()
                    && let Some(path) = span_literal(&self.js, *first) {
                        self.base_paths.insert(name.to_string(), path.clone());
                    }
            }
            return true;
        }
        false
    }

    pub(crate) fn target(&self, span: (usize, usize)) -> Option<Owner> {
        let (start, end) = span;
        let name = self.js.text(start);
        if is_identifier(name) && end == start + 1 {
            return Some(self.imports.get(name).cloned().unwrap_or_else(|| (String::new(), name.to_string())));
        }
        if end == start + 3 && self.js.text(start + 1) == "."
            && let Some((module, member)) = self.imports.get(name)
                && (member == "*" || member == "default") {
                    return Some((module.clone(), self.js.text(start + 2).to_string()));
                }
        if let Some(js_arg) = self.js.literal_require(start, end) {
            let module = resolve_module(&self.rel, &js_arg, &self.sources);
            if !module.is_empty() {
                return Some((module, "default".into()));
            }
        }
        None
    }

    fn autoload_mounts(&self, owner: &Owner, span: (usize, usize)) -> Option<Vec<Mount>> {
        let js = &self.js;
        let fields = js.properties(span.0);
        let &(start, end) = fields.get("dir")?;
        let (package, member) = self.packages.get(js.text(start))?;
        let after = if js.text(start + 1) == "." && js.text(start + 2) == "join" {
            start + 3
        } else if member == "join" {
            start + 1
        } else {
            return None;
        };
        if !matches!(package.as_str(), "path" | "node:path") || js.closes.get(&after) != Some(&(end - 1)) {
            return None;
        }
        let parts = js.parts(after);
        let &(first, last) = parts.first()?;
        if parts.len() < 2
            || !matches!(js.words(first, last).as_slice(), ["__dirname"] | ["import", ".", "meta", ".", "dirname"])
        {
            return None;
        }
        let dirs: Vec<String> = parts[1..].iter().map(|&part| literal_value(js, part)).collect::<Option<_>>()?;
        if dirs.iter().any(|dir| dir.starts_with('/')) {
            return None;
        }
        let path = [posix_dirname(&self.rel), dirs.join("/")].into_iter()
            .filter(|part| !part.is_empty()).collect::<Vec<_>>().join("/");
        path.split('/').try_fold(0usize, |depth, part| match part {
            "" | "." => Some(depth),
            ".." => depth.checked_sub(1),
            _ => Some(depth + 1),
        })?;
        let directory = normalize_posix(&path);
        if matches!(directory.as_str(), "" | "." | "..") || directory.starts_with("../") {
            return None;
        }
        let nested_prefix = fields.get("options").and_then(|&(open, _)| {
            js.properties(open).get("prefix").and_then(|&span| literal_value(js, span))
        }).unwrap_or_default();
        let folder_prefix = !fields.get("dirNameRoutePrefix").is_some_and(|&(start, end)| {
            js.words(start, end) == ["false"]
        });
        let directory = format!("{directory}/");
        let mut candidates: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for rel in &self.sources {
            if let Some(inside) = rel.strip_prefix(&directory) {
                let folder = inside.rsplit_once('/').map_or("", |(folder, _)| folder);
                candidates.entry(folder).or_default().push(rel.as_str());
            }
        }
        let mut mounts = Vec::new();
        for (folder, mut paths) in candidates {
            paths.retain(|rel| !file_name(rel).starts_with("autohooks.") && !rel.ends_with(".d.ts"));
            if paths.is_empty() {
                continue;
            }
            paths.sort_unstable();
            if let Some(index) = paths.iter().find(|rel| file_name(rel).starts_with("index.")) {
                paths = vec![index];
            }
            let prefix = if folder_prefix && !folder.is_empty() {
                join_url_prefix(&nested_prefix, &format!("/{folder}"))
            } else {
                nested_prefix.clone()
            };
            for rel in paths {
                mounts.push(Mount { parent: owner.clone(), module: rel.into(), name: "default".into(),
                                    prefix: prefix.clone(), factory: Some("fastify") });
            }
        }
        Some(mounts)
    }

    fn express_factory_mounts(&self) -> Vec<Mount> {
        if !self.receivers.iter().any(|(name, package)| package == "express" && !self.express_routers.contains(name)) {
            return Vec::new();
        }
        let js = &self.js;
        let mut mounts = Vec::new();
        for (index, token) in js.tokens.iter().enumerate() {
            let opening = if token.text == "require" && js.text(index + 1) == "(" {
                let Some(close) = js.closes.get(&(index + 1)) else { continue };
                close + 1
            } else if self.imports.contains_key(&token.text)
                && !matches!(js.text_at(index as isize - 1), "." | "function" | "new")
            {
                index + 1
            } else {
                continue;
            };
            if js.text(opening) != "(" || !js.closes.contains_key(&opening) {
                continue;
            }
            let args = js.parts(opening);
            let Some(&(start, end)) = args.first() else { continue };
            let app = js.text(start);
            if end == start + 1 && self.receivers.get(app).is_some_and(|pkg| pkg == "express")
                && !self.express_routers.contains(app)
                && let Some((module, name)) = self.target((index, opening))
            {
                mounts.push(Mount { parent: (self.rel.clone(), app.into()), module, name,
                                    prefix: String::new(), factory: Some("express") });
            }
        }
        mounts
    }

    fn calls(&self) -> Vec<(usize, String, usize)> {
        let mut chained = self.chains.clone();
        let mut out = Vec::new();
        for (i, token) in self.js.tokens.iter().enumerate() {
            let (receiver, dot) = if let Some(receiver) = chained.remove(&i) {
                (receiver, i)
            } else if self.js.text_at(i as isize - 1) != "." && self.js.text(i + 1) == "." {
                (token.text.clone(), i + 1)
            } else {
                continue;
            };
            let opening = dot + 2;
            if self.js.text(dot) != "." || self.js.text(opening) != "(" || !self.js.closes.contains_key(&opening) {
                continue;
            }
            let tail = self.js.closes[&opening] + 1;
            if self.js.text(tail) == "."
                && (self.js.text(dot + 1) != "route" || self.receivers.get(&receiver).map(|s| s.as_str()) != Some("express"))
            {
                chained.insert(tail, receiver.clone());
            }
            out.push((i, receiver, opening));
        }
        out
    }

    fn table_mounts(&self, owner: &Owner, index: usize, args: &[(usize, usize)]) -> Vec<(Mount, Token)> {
        let mut out = Vec::new();
        if args.len() != 2 {
            return out;
        }
        let (first, first_end) = args[0];
        let (second, second_end) = args[1];
        if first_end != first + 3 || second_end != second + 3 {
            return out;
        }
        let param = self.js.text(first);
        if self.js.text(second) != param || self.js.text(first + 1) != "." || self.js.text(second + 1) != "." {
            return out;
        }
        for (start, end, receiver, table) in &self.loops {
            if receiver != param || !(*start < index && index < *end) {
                continue;
            }
            let Some(&table_open) = self.tables.get(table) else { continue };
            for (row, row_end) in self.js.parts(table_open) {
                if self.js.text(row) != "{" || self.js.closes.get(&row).copied() != Some(row_end.saturating_sub(1)) {
                    continue;
                }
                let fields = self.js.properties(row);
                let path = fields
                    .get(self.js.text(first + 2))
                    .copied()
                    .and_then(|span| span_literal(&self.js, span).cloned());
                let target = fields
                    .get(self.js.text(second + 2))
                    .copied()
                    .and_then(|span| self.target(span));
                if let (Some(path), Some(target)) = (path, target)
                    && let Some(prefix) = path.literal(false)
                        && prefix.starts_with('/') {
                            out.push((
                                Mount {
                                    parent: owner.clone(),
                                    module: target.0,
                                    name: target.1,
                                    prefix,
                                    factory: None,
                                },
                                path,
                            ));
                        }
            }
        }
        out
    }

    fn methods(&self, span: (usize, usize)) -> Vec<String> {
        let spans = if span.0 < span.1 && self.js.text(span.0) == "[" {
            self.js.parts(span.0)
        } else {
            vec![span]
        };
        spans
            .into_iter()
            .filter_map(|part| span_literal(&self.js, part).map(|token| token.literal(false).unwrap_or_default()))
            .collect()
    }

    pub(crate) fn collect_routes(
        &mut self,
        routes: &mut IndexMap<Owner, Vec<Route>>,
        mounts: &mut Vec<Mount>,
        literals: &mut LiteralPositions,
        active_plugins: &HashMap<String, &'static str>,
    ) {
        for path in self.base_paths.values() {
            literals.entry(path.line).or_default().insert(path.column);
        }
        let mut scopes: HashMap<String, Vec<(String, usize, usize)>> = HashMap::new();
        for (name, (receiver, start, end)) in &self.functions {
            if active_plugins.contains_key(name) {
                scopes.entry(receiver.clone()).or_default().push((name.clone(), *start, *end));
            }
        }
        for scopes_for_receiver in scopes.values_mut() {
            scopes_for_receiver.sort_by_key(|a| std::cmp::Reverse(a.1));
        }
        let methods = methods_set();
        for (i, receiver, opening) in self.calls() {
            let mut name = receiver.clone();
            let mut package = self.receivers.get(&receiver).cloned();
            if let Some(scopes_for_receiver) = scopes.get(&receiver) {
                for (local, start, end) in scopes_for_receiver {
                    if *start < i && i < *end {
                        name = local.clone();
                        package = active_plugins.get(local).map(|name| (*name).into());
                        break;
                    }
                }
            }
            let Some(package) = package else { continue };
            let owner = (self.rel.clone(), name);
            let verb = self.js.text(opening.saturating_sub(1)).to_string();
            let args = self.js.parts(opening);
            if args.is_empty() {
                continue;
            }
            let mut path = span_literal(&self.js, args[0]).cloned();
            let mut route_methods: Vec<String> = Vec::new();
            let mut handler_name = String::new();
            let mut handler_line = 0usize;
            let mut handler_end_line = 0usize;
            let call_end_line = token_line(&self.js, self.js.closes[&opening]);
            let mut chain_routes: Vec<(String, usize, usize, String, usize, usize)> = Vec::new();
            if methods.contains(verb.as_str()) {
                route_methods = vec![verb.clone()];
                let info = route_handler_info(&self.js, &args);
                handler_name = info.0;
                handler_line = info.1;
                handler_end_line = info.2;
            } else if package == "express" && verb == "route" {
                let mut tail = self.js.closes[&opening] + 1;
                while self.js.text(tail) == "." && self.js.text(tail + 2) == "(" && self.js.closes.contains_key(&(tail + 2)) {
                    let chain_verb = self.js.text(tail + 1).to_string();
                    if methods.contains(chain_verb.as_str()) {
                        let chain_open = tail + 2;
                        let chain_args = self.js.parts(chain_open);
                        let (c_name, c_start, c_end) = route_handler_info(&self.js, &chain_args);
                        let c_line = token_line(&self.js, tail + 1);
                        let c_end_line = token_line(&self.js, self.js.closes[&chain_open]);
                        chain_routes.push((chain_verb.clone(), c_line, c_end_line, c_name, c_start, c_end));
                        route_methods.push(chain_verb);
                    }
                    tail = self.js.closes[&(tail + 2)] + 1;
                }
            } else if package == "fastify" && verb == "route" {
                let fields = self.js.properties(args[0].0);
                let url_span = fields.get("url").copied().or_else(|| fields.get("path").copied()).unwrap_or((0, 0));
                path = span_literal(&self.js, url_span).cloned();
                route_methods = self.methods(fields.get("method").copied().unwrap_or((0, 0)));
                if let Some(handler_span) = fields.get("handler").copied() {
                    let info = route_handler_info(&self.js, &[args[0], handler_span]);
                    handler_name = info.0;
                    handler_line = info.1;
                    handler_end_line = info.2;
                }
            } else if package == "hono" && verb == "on" && args.len() >= 2 {
                path = span_literal(&self.js, args[1]).cloned();
                route_methods = self.methods(args[0]);
            } else if (package.as_str(), verb.as_str()) == ("express", "use") || (package.as_str(), verb.as_str()) == ("hono", "route") {
                if package == "express" && path.is_none() {
                    for (mount, table_path) in self.table_mounts(&owner, i, &args) {
                        mounts.push(mount);
                        literals.entry(table_path.line).or_default().insert(table_path.column);
                    }
                }
                let skip = usize::from(path.is_some());
                for arg in args.iter().skip(skip) {
                    if let Some(target) = self.target(*arg) {
                        mounts.push(Mount {
                            parent: owner.clone(),
                            module: target.0,
                            name: target.1,
                            prefix: path.as_ref().and_then(|p| p.literal(false)).unwrap_or_default(),
                            factory: None,
                        });
                    }
                }
            } else if package == "fastify" && verb == "register" {
                let prefix = if args.len() > 1 {
                    self.js.properties(args[1].0).get("prefix").copied().unwrap_or((0, 0))
                } else {
                    (0, 0)
                };
                path = span_literal(&self.js, prefix).cloned();
                let mut target = self.target(args[0]);
                let (first, end) = args[0];
                let imported = self.packages.get(self.js.text(first)).map(|(package, _)| package.as_str());
                if imported == Some("@fastify/autoload") && end == first + 1 && args.len() > 1 {
                    mounts.extend(self.autoload_mounts(&owner, args[1]).unwrap_or_default());
                    continue;
                }
                if imported == Some("fastify-plugin") && self.js.closes.get(&(first + 1)) == Some(&(end - 1)) {
                    target = self.js.parts(first + 1).first().and_then(|&span| self.target(span));
                }
                if target.is_none()
                    && let Some(body) = function_body(&self.js, args[0].0)
                        && body.2 == args[0].1.saturating_sub(1) {
                            let inline = format!("<plugin:{opening}>");
                            self.functions.insert(inline.clone(), body);
                            target = Some((String::new(), inline));
                        }
                if let Some(target) = target {
                    mounts.push(Mount {
                        parent: owner.clone(),
                        module: target.0,
                        name: target.1,
                        prefix: path.as_ref().and_then(|p| p.literal(false)).unwrap_or_default(),
                        factory: Some("fastify"),
                    });
                }
            }
            if path.is_some() && (!route_methods.is_empty() || matches!(verb.as_str(), "use" | "route" | "register"))
                && let Some(path_tok) = &path {
                    literals.entry(path_tok.line).or_default().insert(path_tok.column);
                }
            let raw_path = path.as_ref().and_then(|p| p.literal(false));
            if package == "express" && matches!(raw_path.as_deref(), Some("*") | Some("/*")) {
                let handlers: HashSet<String> = self
                    .js
                    .tokens
                    .iter()
                    .enumerate()
                    .filter(|(j, t)| {
                        t.text == "getRequestHandler"
                            && self.js.text_at(*j as isize - 3) == "="
                            && self.js.text_at(*j as isize - 1) == "."
                    })
                    .map(|(j, _)| self.js.text_at(j as isize - 4).to_string())
                    .collect();
                let close = self.js.closes[&opening];
                let words = self.js.words(args[0].1, close);
                if handlers.iter().any(|h| words.iter().any(|w| *w == h)) {
                    continue;
                }
            }
            if !route_methods.is_empty()
                && let Some(raw_path) = raw_path
                    && (raw_path.starts_with('/') || raw_path.starts_with('*')) {
                        if !chain_routes.is_empty() {
                            let entry = routes.entry(owner.clone()).or_default();
                            for (method, c_line, c_end_line, c_name, c_start, c_end) in chain_routes {
                                if method.is_empty() {
                                    continue;
                                }
                                entry.push(Route {
                                    method: if matches!(method.as_str(), "all" | "ALL" | "*") {
                                        "ANY".into()
                                    } else {
                                        method.to_ascii_uppercase()
                                    },
                                    path: raw_path.clone(),
                                    line: c_line,
                                    handler: c_name,
                                    handler_line: c_start,
                                    handler_end_line: c_end,
                                    end_line: c_end_line,
                                });
                            }
                        } else {
                            let line = if self.js.text(i) == "." {
                                token_line(&self.js, opening.saturating_sub(1))
                            } else {
                                token_line(&self.js, i)
                            };
                            let entry = routes.entry(owner.clone()).or_default();
                            for method in route_methods {
                                if method.is_empty() {
                                    continue;
                                }
                                entry.push(Route {
                                    method: if matches!(method.as_str(), "all" | "ALL" | "*") {
                                        "ANY".into()
                                    } else {
                                        method.to_ascii_uppercase()
                                    },
                                    path: raw_path.clone(),
                                    line,
                                    handler: handler_name.clone(),
                                    handler_line,
                                    handler_end_line,
                                    end_line: call_end_line,
                                });
                            }
                        }
                    }
        }
    }
}

pub fn outline_node_routes(rel: &str, src: &str, js: &JsSource, _lines: &[String]) -> Vec<OutlineItem> {
    outline_node_routes_with_literals(rel, src, js, &mut LiteralPositions::new(), &[])
}

pub(crate) fn outline_node_routes_with_literals(
    rel: &str, src: &str, js: &JsSource, literals: &mut LiteralPositions, resolved: &[RouteDef],
) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    if !resolved.is_empty() || (maybe_imports_framework(src) && has_framework_import(js)) {
        let sources = HashSet::from([rel.to_string()]);
        let mut module = NodeModule::new(rel, Arc::new(js.clone()), &sources);
        let mut routes: IndexMap<Owner, Vec<Route>> = IndexMap::new();
        let mut mounts = Vec::new();
        let mut active = HashMap::new();
        if !resolved.is_empty()
            && let Some(entry) = module.exports.get("default").filter(|name| module.functions.contains_key(*name))
        {
            active.insert(entry.clone(), "fastify");
        }
        module.collect_routes(&mut routes, &mut mounts, literals, &active);
        for ((_, name), owner_routes) in routes {
            let prefix = module
                .base_paths
                .get(&name)
                .and_then(|base| base.literal(false))
                .unwrap_or_default();
            for route in owner_routes {
                let local_path = if route.path.starts_with('/') {
                    route.path.clone()
                } else {
                    format!("/{}", route.path)
                };
                let path = if prefix.is_empty() {
                    local_path
                } else {
                    join_url_prefix(&prefix, &local_path)
                };
                items.push(OutlineItem::new(
                    "route",
                    format!("{} {path}", route.method),
                    route.line,
                    if route.end_line != 0 { route.end_line } else { route.line },
                ));
            }
        }
    }
    if maybe_raw_http_server(src) && has_raw_http_server(js) {
        for route in extract_raw_http_routes(js, literals) {
            items.push(OutlineItem::new(
                "route",
                format!("{} {}", route.method, route.path),
                route.line,
                if route.end_line != 0 { route.end_line } else { route.line },
            ));
        }
    }
    if !resolved.is_empty() {
        let ends: HashMap<_, _> = items.iter().map(|item| (item.start_line, item.end_line)).collect();
        return resolved.iter().map(|route| OutlineItem::new(
            "route", format!("{} {}", route.method, route.path), route.line,
            ends.get(&route.line).copied().unwrap_or(route.handler_end_line.max(route.line)),
        )).collect();
    }
    items
}

struct RouteSpec<'a> {
    method: String,
    path: String,
    rel: &'a str,
    line: usize,
    service: String,
    mount_unresolved: bool,
    handler: String,
    handler_line: usize,
    handler_end_line: usize,
}

fn make_route(spec: RouteSpec<'_>) -> RouteDef {
    let mut route = RouteDef::new(spec.method, spec.path.clone(), normalize_api_path(&spec.path), spec.rel, spec.line);
    route.service = spec.service;
    route.mount_unresolved = spec.mount_unresolved;
    route.handler = spec.handler;
    route.handler_line = spec.handler_line;
    route.handler_end_line = spec.handler_end_line;
    route
}

pub struct NodeWebAdapter;

impl NodeWebAdapter {
    pub fn name(&self) -> &'static str {
        "node_web"
    }

    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        for fp in &files.all_files {
            if file_name(fp) == "package.json" && manifest_detected(cache.text_ref(fp)) {
                return true;
            }
        }
        for fp in files.js_non_vendor_files.iter().chain(files.ts_files.iter()) {
            let (check_fw, check_raw) = {
                let src = cache.text_ref(fp);
                (maybe_imports_framework(src), maybe_raw_http_server(src))
            };
            if check_fw || check_raw {
                if let Some(oxc) = cache.shared_oxc(fp) {
                    let fw_hit = check_fw
                        && (oxc.imports.iter().any(|m| PACKAGES.contains(&m.as_str()))
                            || (oxc.imports.iter().any(|m| is_fastmcp_module(m))
                                && cache.text_ref(fp).contains("getApp")
                                && has_framework_import(&cache.shared_js(fp))));
                    let raw_hit = check_raw
                        && oxc.has_create_server_call
                        && oxc.imports.iter().any(|m| RAW_HTTP_MODULES.contains(&m.as_str()));
                    if fw_hit || raw_hit {
                        return true;
                    }
                } else {
                    let js = cache.shared_js(fp);
                    if (check_fw && has_framework_import(&js)) || (check_raw && has_raw_http_server(&js)) {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        self.extract_facts_with(files, root, cache, config, None, None)
    }

    pub fn extract_facts_with(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
        mut route_literals: Option<&mut HashMap<String, LiteralPositions>>,
        mut hono_files: Option<&mut HashSet<String>>,
    ) -> LayerFacts {
        let mut facts = LayerFacts::default();
        let mut file_paths: IndexMap<String, String> = IndexMap::new();
        for fp in files.js_non_vendor_files.iter().chain(files.ts_files.iter()) {
            file_paths.insert(rel_path(fp, root), fp.clone());
        }
        if file_paths.is_empty() {
            return facts;
        }
        let sources: HashSet<String> = file_paths.keys().cloned().collect();
        let mut entries = HashSet::new();
        let mut package_dirs = HashSet::new();
        for fp in &files.all_files {
            if file_name(fp) == "package.json" {
                let manifest = rel_path(fp, root);
                package_dirs.insert(posix_dirname(&manifest));
                entries.extend(fastify_entries(&manifest, cache.text_ref(fp), &sources));
            }
        }
        let mut local_positions: HashMap<String, LiteralPositions> = HashMap::new();
        let mut any_framework = false;
        for (rel, fp) in &file_paths {
            let (check_raw, check_fw) = {
                let src = cache.text_ref(fp);
                (maybe_raw_http_server(src), !any_framework && maybe_imports_framework(src))
            };
            if !check_raw && !check_fw {
                continue;
            }
            let js = cache.shared_js(fp);
            if check_fw && has_framework_import(&js) {
                any_framework = true;
            }
            if check_raw && has_raw_http_server(&js) {
                let service = route_service_for(rel, config);
                let mut file_lits = LiteralPositions::new();
                for route in extract_raw_http_routes(&js, &mut file_lits) {
                    facts.routes.push(make_route(RouteSpec {
                        method: route.method,
                        path: route.path,
                        rel,
                        line: route.line,
                        service: service.clone(),
                        mount_unresolved: false,
                        handler: route.handler,
                        handler_line: route.handler_line,
                        handler_end_line: route.handler_end_line,
                    }));
                }
                if route_literals.is_some() && !file_lits.is_empty() {
                    local_positions.insert(rel.clone(), file_lits);
                }
            }
        }
        if entries.is_empty() && !any_framework {
            if let Some(dst) = route_literals.as_mut() {
                dst.extend(local_positions);
            }
            return facts;
        }
        let mut modules: IndexMap<String, NodeModule> = IndexMap::new();
        for (rel, fp) in &file_paths {
            let has_hint = {
                let src = cache.text_ref(fp);
                ["import", "require", "export", "register"].iter().any(|hint| src.contains(hint))
            };
            if has_hint {
                modules.insert(rel.clone(), NodeModule::new(rel, cache.shared_js(fp), &sources));
            }
        }
        if entries.is_empty() && !modules.values().any(|module| !module.receivers.is_empty()) {
            if let Some(dst) = route_literals.as_mut() {
                dst.extend(local_positions);
            }
            return facts;
        }
        let mut routes: IndexMap<Owner, Vec<Route>> = IndexMap::new();

        let resolve = |parent: &str, mount: &Mount, modules: &IndexMap<String, NodeModule>| -> Owner {
            if mount.module.is_empty() {
                return (parent.to_string(), mount.name.clone());
            }
            let name = modules
                .get(&mount.module)
                .and_then(|module| module.exports.get(&mount.name).cloned())
                .unwrap_or_default();
            (mount.module.clone(), name)
        };

        if let Some(hono) = hono_files.as_mut() {
            for (rel, module) in &modules {
                if module.receivers.values().any(|pkg| pkg == "hono") {
                    hono.insert(rel.clone());
                }
            }
        }

        let mut active_plugins: HashMap<String, HashMap<String, &'static str>> = HashMap::new();
        let mut entry_list: Vec<String> = entries.iter().cloned().collect();
        entry_list.sort();
        for rel in entry_list {
            if let Some(module) = modules.get(&rel)
                && let Some(entry) = module.exports.get("default")
                    && module.functions.contains_key(entry) {
                        active_plugins.entry(rel).or_default().insert(entry.clone(), "fastify");
                    }
        }
        let mut pending: Vec<String> = modules.keys().cloned().collect();
        let mut scanned = HashMap::new();
        let mut collected_mounts: IndexMap<String, Vec<Mount>> = IndexMap::new();
        while let Some(rel) = pending.pop() {
            if !modules.contains_key(&rel) {
                continue;
            }
            let active = active_plugins.get(&rel).cloned().unwrap_or_default();
            if scanned.get(&rel) == Some(&active) {
                continue;
            }
            scanned.insert(rel.clone(), active.clone());
            {
                let module = modules.get(&rel).unwrap();
                let mut owners: Vec<String> = module.receivers.keys().cloned().collect();
                owners.extend(active.keys().cloned());
                for name in owners {
                    routes.shift_remove(&(rel.clone(), name));
                }
            }
            let mut mounts = Vec::new();
            let mut literals = LiteralPositions::new();
            let module = modules.get_mut(&rel).unwrap();
            module.collect_routes(
                &mut routes,
                &mut mounts,
                &mut literals,
                &active,
            );
            mounts.extend(module.express_factory_mounts());
            if route_literals.is_some() && !literals.is_empty() {
                local_positions.insert(rel.clone(), literals);
            }
            collected_mounts.insert(rel.clone(), mounts.clone());
            for mount in mounts {
                if let Some(factory) = mount.factory {
                    let target = resolve(&rel, &mount, &modules);
                    if let Some(child_mod) = modules.get(&target.0)
                        && child_mod.functions.contains_key(&target.1)
                        && !active_plugins.get(&target.0).is_some_and(|scopes| scopes.contains_key(&target.1))
                    {
                        active_plugins.entry(target.0.clone()).or_default().insert(target.1, factory);
                        pending.push(target.0);
                    }
                }
            }
        }

        let mut children: HashMap<Owner, Vec<(Owner, String)>> = HashMap::new();
        let mut incoming: HashSet<Owner> = HashSet::new();
        let mut owners: IndexSet<Owner> = IndexSet::new();
        for (rel, module) in &modules {
            for name in module.receivers.keys() {
                owners.insert((rel.clone(), name.clone()));
            }
            if let Some(active) = active_plugins.get(rel) {
                for name in active.keys() {
                    owners.insert((rel.clone(), name.clone()));
                }
            }
        }
        for (rel, mounts) in &collected_mounts {
            for mount in mounts {
                let target = resolve(rel, mount, &modules);
                if owners.contains(&target) && mount.factory.is_none_or(|factory| {
                    active_plugins.get(&target.0).and_then(|scopes| scopes.get(&target.1)) == Some(&factory)
                }) {
                    children.entry(mount.parent.clone()).or_default().push((target.clone(), mount.prefix.clone()));
                    incoming.insert(target);
                }
            }
        }

        let mut seen: HashSet<(Owner, String)> = HashSet::new();
        let mut visited: HashSet<Owner> = HashSet::new();

        let walk = |start: Owner,
                    mount_unresolved: bool,
                    facts: &mut LayerFacts,
                    seen: &mut HashSet<(Owner, String)>,
                    visited: &mut HashSet<Owner>| {
            let mut stack = vec![(start, String::new(), HashSet::<Owner>::new())];
            while let Some((owner, mut prefix, ancestors)) = stack.pop() {
                if ancestors.contains(&owner) || !seen.insert((owner.clone(), prefix.clone())) {
                    continue;
                }
                visited.insert(owner.clone());
                let (rel, name) = owner.clone();
                if let Some(base) = modules.get(&rel).and_then(|m| m.base_paths.get(&name)) {
                    prefix = join_url_prefix(&prefix, &base.literal(false).unwrap_or_default());
                }
                let service = route_service_for(&rel, config);
                if let Some(owner_routes) = routes.get(&owner) {
                    for route in owner_routes {
                        let local_path = if route.path.starts_with('/') {
                            route.path.clone()
                        } else {
                            format!("/{}", route.path)
                        };
                        let path = if prefix.is_empty() {
                            local_path
                        } else {
                            format!("{}{local_path}", prefix.trim_end_matches('/'))
                        };
                        facts.routes.push(make_route(RouteSpec {
                            method: route.method.clone(),
                            path,
                            rel: &rel,
                            line: route.line,
                            service: service.clone(),
                            mount_unresolved,
                            handler: route.handler.clone(),
                            handler_line: route.handler_line,
                            handler_end_line: route.handler_end_line,
                        }));
                    }
                }
                if let Some(kids) = children.get(&owner) {
                    for (child, part) in kids.iter().rev() {
                        let mut next_anc = ancestors.clone();
                        next_anc.insert(owner.clone());
                        stack.push((child.clone(), join_url_prefix(&prefix, part), next_anc));
                    }
                }
            }
        };

        let express_routers: HashSet<Owner> = modules
            .iter()
            .flat_map(|(rel, module)| module.express_routers.iter().map(|name| (rel.clone(), name.clone())))
            .collect();
        let express_apps: HashSet<Owner> = modules
            .iter()
            .flat_map(|(rel, module)| {
                module.receivers.iter().filter(|(_, pkg)| pkg.as_str() == "express").map(|(name, _)| (rel.clone(), name.clone()))
            })
            .filter(|owner| !express_routers.contains(owner))
            .collect();

        let package_dir = |rel: &str| -> String {
            let mut directory = posix_dirname(rel);
            while !directory.is_empty() && !package_dirs.contains(&directory) {
                directory = posix_dirname(&directory);
            }
            directory
        };

        let app_packages: HashSet<String> = express_apps.iter().map(|(rel, _)| package_dir(rel)).collect();
        let detached_candidates: HashSet<Owner> = express_routers
            .iter()
            .filter(|owner| app_packages.contains(&package_dir(&owner.0)))
            .cloned()
            .collect();

        let mut first: Vec<Owner> = owners
            .iter()
            .filter(|owner| !incoming.contains(*owner) && !detached_candidates.contains(*owner))
            .cloned()
            .collect();
        first.sort();
        for owner in first {
            walk(owner, false, &mut facts, &mut seen, &mut visited);
        }
        let mut second: Vec<Owner> = owners
            .iter()
            .filter(|owner| !incoming.contains(*owner) && !visited.contains(*owner))
            .cloned()
            .collect();
        second.sort();
        for owner in second {
            let unresolved = detached_candidates.contains(&owner);
            walk(owner, unresolved, &mut facts, &mut seen, &mut visited);
        }
        let mut third: Vec<Owner> = owners.iter().filter(|owner| !visited.contains(*owner)).cloned().collect();
        third.sort();
        for owner in third {
            if !visited.contains(&owner) {
                let unresolved = detached_candidates.contains(&owner);
                walk(owner, unresolved, &mut facts, &mut seen, &mut visited);
            }
        }
        if let Some(dst) = route_literals.as_mut() {
            dst.extend(local_positions);
        }
        facts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_ignores_commented_out_framework_import_in_ts() {
        let dir = std::env::temp_dir().join(format!("codemap-lint-node-oxc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fp = dir.join("app.ts");
        std::fs::write(&fp, "// import express from \"express\";\nexport const x = 1;\n").unwrap();
        let mut files = DiscoveredFiles::default();
        files.ts_files.push(fp.to_string_lossy().into_owned());
        let mut cache = FileCache::new(None);
        assert!(!NodeWebAdapter.detect(&files, &mut cache));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fastmcp_get_app_extracts_hono_routes_and_ignores_plain_fastmcp() {
        let dir = std::env::temp_dir().join(format!("codemap-lint-fastmcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let plain_fp = dir.join("plain.ts");
        std::fs::write(
            &plain_fp,
            "import { FastMCP } from \"fastmcp\";\nconst server = new FastMCP({ name: \"x\" });\n",
        )
        .unwrap();
        let mut plain_files = DiscoveredFiles::default();
        plain_files.ts_files.push(plain_fp.to_string_lossy().into_owned());
        let mut cache = FileCache::new(None);
        assert!(!NodeWebAdapter.detect(&plain_files, &mut cache));

        let routes_fp = dir.join("custom-routes.ts");
        std::fs::write(
            &routes_fp,
            r#"import { FastMCP } from "fastmcp";
const server = new FastMCP({ name: "demo" });
const app = server.getApp();
app.get("/status", async (c) => c.json({ ok: true }));
app.get("/api/users", async (c) => c.json([]));
"#,
        )
        .unwrap();
        let mut files = DiscoveredFiles::default();
        files.ts_files.push(routes_fp.to_string_lossy().into_owned());
        assert!(NodeWebAdapter.detect(&files, &mut cache));
        let mut hono_files = HashSet::new();
        let facts = NodeWebAdapter.extract_facts_with(
            &files,
            &dir,
            &mut cache,
            &ProjectConfig::default(),
            None,
            Some(&mut hono_files),
        );
        let routes: Vec<(&str, &str)> = facts.routes.iter().map(|r| (r.method.as_str(), r.path.as_str())).collect();
        assert!(routes.contains(&("GET", "/status")), "{routes:?}");
        assert!(routes.contains(&("GET", "/api/users")), "{routes:?}");
        assert!(hono_files.contains("custom-routes.ts"), "{hono_files:?}");

        let rel_fp = dir.join("rel-routes.ts");
        std::fs::write(
            &rel_fp,
            r#"import { FastMCP } from "../FastMCP.js";
const server = new FastMCP<Record<string, unknown>>({ name: "demo" });
const app = server.getApp();
app.get("/health", async (c) => c.json({ ok: true }));
"#,
        )
        .unwrap();
        let mut rel_files = DiscoveredFiles::default();
        rel_files.ts_files.push(rel_fp.to_string_lossy().into_owned());
        assert!(NodeWebAdapter.detect(&rel_files, &mut cache));
        let rel_facts = NodeWebAdapter.extract_facts(&rel_files, &dir, &mut cache, &ProjectConfig::default());
        assert!(
            rel_facts.routes.iter().any(|r| r.method == "GET" && r.path == "/health"),
            "{:?}",
            rel_facts.routes
        );

        let bp_fp = dir.join("basepath.ts");
        std::fs::write(
            &bp_fp,
            r#"import { FastMCP } from "fastmcp";
const server = new FastMCP({ name: "demo" });
const app = server.getApp().basePath("/v1").basePath("/internal");
const api = app.basePath("/users");
api.get("/list", async (c) => c.json([]));
const dyn = app.basePath(prefixVar);
dyn.get("/items", async (c) => c.json([]));
"#,
        )
        .unwrap();
        let mut bp_files = DiscoveredFiles::default();
        bp_files.ts_files.push(bp_fp.to_string_lossy().into_owned());
        let bp_facts = NodeWebAdapter.extract_facts(&bp_files, &dir, &mut cache, &ProjectConfig::default());
        assert!(
            bp_facts.routes.iter().any(|r| r.method == "GET" && r.path == "/v1/internal/users/list"),
            "{:?}",
            bp_facts.routes
        );
        assert!(
            !bp_facts.routes.iter().any(|r| r.path == "/v1/internal/items"),
            "dynamic basePath must not reuse parent literal prefix: {:?}",
            bp_facts.routes
        );

        let false_rel_fp = dir.join("helper.ts");
        std::fs::write(
            &false_rel_fp,
            r#"import { helper } from "../FastMCP.js";
const app = helper.getApp();
"#,
        )
        .unwrap();
        let mut false_rel_files = DiscoveredFiles::default();
        false_rel_files.ts_files.push(false_rel_fp.to_string_lossy().into_owned());
        assert!(!NodeWebAdapter.detect(&false_rel_files, &mut cache));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
