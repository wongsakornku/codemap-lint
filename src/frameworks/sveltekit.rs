//! SvelteKit `+server.(ts|js)` endpoint adapter.

use std::path::Path;

use crate::cache::FileCache;
use crate::constants::HTTP_VERBS;
use crate::discovery::rel_path;
use crate::frameworks::common::{normalize_api_path, route_service_for};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::js_source::JsSource;

fn is_sveltekit_server_file(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    matches!(
        name,
        "+server.ts" | "+server.js" | "+server.mts" | "+server.mjs" | "+server.cts" | "+server.cjs"
    ) && (rel.starts_with("src/routes/")
        || rel.contains("/src/routes/")
        || rel.starts_with("routes/")
        || rel.contains("/routes/"))
}

pub fn sveltekit_route_path(rel: &str) -> String {
    let after_routes = if let Some((_, rest)) = rel.split_once("/src/routes/") {
        rest
    } else if let Some(rest) = rel.strip_prefix("src/routes/") {
        rest
    } else if let Some((_, rest)) = rel.split_once("/routes/") {
        rest
    } else if let Some(rest) = rel.strip_prefix("routes/") {
        rest
    } else {
        rel
    };
    let dir = after_routes.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let mut segs = Vec::new();
    for seg in dir.split('/') {
        if seg.is_empty() || (seg.starts_with('(') && seg.ends_with(')')) {
            continue;
        }
        if let Some(inner) = seg.strip_prefix("[[").and_then(|s| s.strip_suffix("]]")) {
            let name = inner.split('=').next().unwrap_or(inner);
            if name.starts_with("...") {
                segs.push(format!("[[{name}]]"));
            } else {
                segs.push(format!("{{{name}}}"));
            }
        } else if let Some(inner) = seg.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let name = inner.split('=').next().unwrap_or(inner);
            if name.starts_with("...") {
                segs.push(format!("[{name}]"));
            } else {
                segs.push(format!("{{{name}}}"));
            }
        } else {
            segs.push(seg.to_string());
        }
    }
    if segs.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", segs.join("/"))
    }
}

fn exported_http_handlers(js: &JsSource) -> Vec<(String, String, usize)> {
    let mut found = Vec::new();
    let n = js.tokens.len();
    for i in 0..n {
        if js.text(i) != "export" {
            continue;
        }
        let next = js.text(i + 1);
        if next == "function" || (next == "async" && js.text(i + 2) == "function") {
            let name_idx = if next == "async" { i + 3 } else { i + 2 };
            let name = js.text(name_idx);
            if HTTP_VERBS.contains(&name) {
                found.push((
                    name.to_string(),
                    name.to_string(),
                    js.tokens.get(name_idx).map(|t| t.line).unwrap_or(0),
                ));
            }
        } else if matches!(next, "const" | "let" | "var") {
            let name = js.text(i + 2);
            if HTTP_VERBS.contains(&name) {
                found.push((
                    name.to_string(),
                    name.to_string(),
                    js.tokens.get(i + 2).map(|t| t.line).unwrap_or(0),
                ));
            }
        } else if next == "{" {
            if let Some(&close) = js.closes.get(&(i + 1)) {
                let mut pos = i + 2;
                while pos < close {
                    let sym = js.text(pos);
                    if sym == "," {
                        pos += 1;
                        continue;
                    }
                    if js.text(pos + 1) == "as" && pos + 2 < close {
                        let exported = js.text(pos + 2);
                        if HTTP_VERBS.contains(&exported) {
                            found.push((
                                exported.to_string(),
                                sym.to_string(),
                                js.tokens.get(pos + 2).map(|t| t.line).unwrap_or(0),
                            ));
                        }
                        pos += 3;
                    } else {
                        if HTTP_VERBS.contains(&sym) {
                            found.push((
                                sym.to_string(),
                                sym.to_string(),
                                js.tokens.get(pos).map(|t| t.line).unwrap_or(0),
                            ));
                        }
                        pos += 1;
                    }
                }
            }
        }
    }
    found
}

pub struct SvelteKitAdapter;

impl SvelteKitAdapter {
    pub fn name(&self) -> &'static str {
        "sveltekit"
    }

    pub fn detect(&self, files: &DiscoveredFiles, root: &Path) -> bool {
        files
            .ts_files
            .iter()
            .chain(files.js_non_vendor_files.iter())
            .any(|fp| is_sveltekit_server_file(&rel_path(fp, root)))
    }

    pub fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        let mut facts = LayerFacts::default();
        let targets: Vec<(String, String)> = files
            .ts_files
            .iter()
            .chain(files.js_non_vendor_files.iter())
            .filter_map(|fp| {
                let rel = rel_path(fp, root);
                is_sveltekit_server_file(&rel).then(|| (fp.clone(), rel))
            })
            .collect();
        if targets.is_empty() {
            return facts;
        }
        let fps: Vec<String> = targets.iter().map(|(fp, _)| fp.clone()).collect();
        cache.prepare_js(&fps);
        for (fp, rel) in targets {
            let js = cache.shared_js(&fp);
            let path = sveltekit_route_path(&rel);
            let norm = normalize_api_path(&path);
            let svc = route_service_for(&rel, config);
            for (verb, handler, line) in exported_http_handlers(&js) {
                let mut route = RouteDef::new(verb, path.clone(), norm.clone(), rel.clone(), line);
                route.service = svc.clone();
                route.handler = handler;
                route.handler_line = line;
                facts.routes.push(route);
            }
        }
        facts
    }
}
