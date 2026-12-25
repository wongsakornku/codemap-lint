//! TanStack Start / Router file-route adapter.

use regex::Regex;
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::constants::{DEFAULT_API_PREFIXES, HTTP_VERBS};
use crate::discovery::rel_path;
use crate::frameworks::common::normalize_api_path;
use crate::frameworks::node_web::LiteralPositions;
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::js_source::JsSource;

fn file_route_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\bcreateFileRoute\s*\(").unwrap())
}

fn matches_api_prefix(path: &str, api_prefixes: &[String]) -> bool {
    let prefs: Vec<&str> = if api_prefixes.is_empty() {
        DEFAULT_API_PREFIXES.to_vec()
    } else {
        api_prefixes.iter().map(|s| s.as_str()).collect()
    };
    for pref in prefs {
        let trimmed = pref.trim_end_matches('/');
        if path == trimmed || path.starts_with(&format!("{trimmed}/")) {
            return true;
        }
    }
    false
}

fn handler_methods(js: &JsSource, options_open: usize) -> Vec<(String, usize)> {
    if js.text(options_open) != "{" {
        return Vec::new();
    }
    let Some(server) = js.properties(options_open).get("server").copied() else {
        return Vec::new();
    };
    if js.text(server.0) != "{" {
        return Vec::new();
    }
    let Some(handlers) = js.properties(server.0).get("handlers").copied() else {
        return Vec::new();
    };
    if js.text(handlers.0) != "{" {
        return vec![("ANY".into(), js.tokens.get(handlers.0).map(|t| t.line).unwrap_or(0))];
    }
    let mut found = Vec::new();
    for (mut start, _end) in js.parts(handlers.0) {
        if js.text(start) == "async" {
            start += 1;
        }
        let name = js
            .tokens
            .get(start)
            .and_then(|t| t.literal(false))
            .unwrap_or_else(|| js.text(start).to_string());
        if HTTP_VERBS.contains(&name.as_str()) && matches!(js.text(start + 1), ":" | "(") {
            found.push((name, js.tokens.get(start).map(|t| t.line).unwrap_or(0)));
        }
    }
    found
}

fn replace_tanstack_params(path: &str) -> String {
    let chars: Vec<char> = path.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' && i > 0 && chars[i - 1] == '/' {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j > i + 1 && (j == chars.len() || chars[j] == '/') {
                out.push_str("{}");
                i = j;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

pub fn tanstack_file_routes(
    js: &JsSource,
    rel: &str,
    api_prefixes: &[String],
    literals: Option<&mut LiteralPositions>,
) -> Vec<RouteDef> {
    let mut routes = Vec::new();
    let mut local_lits = LiteralPositions::new();
    let collect = literals.is_some();
    for (index, token) in js.tokens.iter().enumerate() {
        if token.text != "createFileRoute" {
            continue;
        }
        let opening = js.call_opening(index + 1);
        if opening < 0 {
            continue;
        }
        let opening = opening as usize;
        let args = js.parts(opening);
        let Some(literal) = args.first().and_then(|span| js.literal(*span, false)).cloned() else {
            continue;
        };
        let mut path = literal.literal(false).unwrap_or_default();
        if !path.starts_with('/') {
            path = format!("/{path}");
        }
        if !matches_api_prefix(&path, api_prefixes) {
            continue;
        }
        if collect {
            local_lits.entry(literal.line).or_default().insert(literal.column);
        }
        let close = js.closes.get(&opening).copied().unwrap_or(opening);
        let options = js.call_opening(close + 1);
        let option_args = if options >= 0 { js.parts(options as usize) } else { Vec::new() };
        if option_args.is_empty() {
            continue;
        }
        let norm = normalize_api_path(&replace_tanstack_params(&path));
        for (verb, line) in handler_methods(js, option_args[0].0) {
            routes.push(RouteDef::new(verb, path.clone(), norm.clone(), rel, line));
        }
    }
    if let Some(dst) = literals {
        for (line, columns) in local_lits {
            dst.entry(line).or_default().extend(columns);
        }
    }
    routes
}

pub struct TanStackStartAdapter;

impl TanStackStartAdapter {
    pub fn name(&self) -> &'static str {
        "tanstack"
    }

    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        files
            .ts_files
            .iter()
            .chain(files.js_non_vendor_files.iter())
            .any(|fp| file_route_re().is_match(&cache.read_text(fp)))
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
            let src = cache.read_text(fp);
            if !file_route_re().is_match(&src) {
                continue;
            }
            let rel = rel_path(fp, root);
            let mut literals = LiteralPositions::new();
            facts.routes.extend(tanstack_file_routes(
                &cache.shared_js(fp),
                &rel,
                &config.api_prefixes,
                Some(&mut literals),
            ));
            if let Some(route_literals) = route_literals.as_mut() {
                if !literals.is_empty() {
                    let by_line = route_literals.entry(rel).or_default();
                    for (line, columns) in literals {
                        by_line.entry(line).or_default().extend(columns);
                    }
                }
            }
        }
        facts
    }
}
