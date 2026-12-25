//! tRPC router procedure definitions and client call adapter.

use std::collections::HashSet;
use std::path::Path;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::common::{normalize_api_path, route_service_for};
use crate::models::{ApiCall, DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::js_source::JsSource;

fn has_trpc_marker(txt: &str) -> bool {
    txt.contains("@trpc/")
        || txt.contains("initTRPC")
        || txt.contains("createTRPCRouter")
        || txt.contains("publicProcedure")
}

fn is_trpc_op(tok: &str) -> Option<(&'static str, bool)> {
    match tok {
        "useQuery" | "useInfiniteQuery" => Some(("GET", true)),
        "useMutation" => Some(("POST", true)),
        "useSubscription" => Some(("SUB", true)),
        "query" => Some(("GET", false)),
        "mutate" => Some(("POST", false)),
        _ => None,
    }
}

fn is_ident_like(tok: &str) -> bool {
    let mut chars = tok.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_' || first == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn extract_trpc_client_calls(
    js: &JsSource,
    rel: &str,
    has_trpc_context: bool,
    out: &mut Vec<ApiCall>,
) {
    let n = js.tokens.len();
    let mut i = 0usize;
    while i < n {
        let root = js.text(i);
        if !matches!(root, "trpc" | "api" | "trpcClient") || js.text(i + 1) != "." {
            i += 1;
            continue;
        }
        // Skip chained property access like `foo.api.bar.query(`
        if i > 0 && js.text(i - 1) == "." {
            i += 1;
            continue;
        }
        let mut segs: Vec<&str> = Vec::new();
        let mut pos = i + 1;
        while pos + 1 < n && js.text(pos) == "." {
            let seg = js.text(pos + 1);
            if !is_ident_like(seg) {
                break;
            }
            segs.push(seg);
            pos += 2;
        }
        if segs.len() >= 2 && js.text(pos) == "(" {
            let op = *segs.last().unwrap();
            if let Some((method, is_react_hook)) = is_trpc_op(op) {
                let allow = is_react_hook || root != "api" || has_trpc_context;
                if allow {
                    let proc_path = segs[..segs.len() - 1].join(".");
                    let raw = format!("/trpc/{proc_path}");
                    let line = js.tokens.get(i).map(|t| t.line).unwrap_or(0);
                    let mut call = ApiCall::new(
                        raw.clone(),
                        normalize_api_path(&raw),
                        rel.to_string(),
                        line,
                        "trpc",
                    );
                    call.method = Some(method.to_string());
                    out.push(call);
                }
            }
        }
        i = pos.max(i + 1);
    }
}

fn procedure_kind(js: &JsSource, start: usize, end: usize) -> Option<(&'static str, usize)> {
    let mut depth = 0i32;
    for i in start..end {
        let t = js.text(i);
        match t {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth -= 1,
            "." if depth == 0 => {
                let next = js.text(i + 1);
                let verb = match next {
                    "query" => Some("GET"),
                    "mutation" => Some("POST"),
                    "subscription" => Some("SUB"),
                    _ => None,
                };
                if let Some(v) = verb
                    && js.text(i + 2) == "("
                {
                    return Some((v, js.tokens.get(i + 1).map(|tk| tk.line).unwrap_or(0)));
                }
            }
            _ => {}
        }
    }
    None
}

fn collect_router_object(
    js: &JsSource,
    open_brace: usize,
    prefix: &str,
    rel: &str,
    svc: &str,
    routes: &mut Vec<RouteDef>,
) {
    if js.text(open_brace) != "{" {
        return;
    }
    for (start, end) in js.parts(open_brace) {
        let key = js.text(start);
        if key.is_empty() || js.text(start + 1) != ":" {
            continue;
        }
        let val_start = start + 2;
        if val_start >= end {
            continue;
        }
        let full_key = if prefix.is_empty() {
            key.to_string()
        } else {
            format!("{prefix}.{key}")
        };
        if js.text(val_start) == "{" {
            collect_router_object(js, val_start, &full_key, rel, svc, routes);
            continue;
        }
        // Check nested router({ ... }) / createTRPCRouter({ ... })
        if matches!(js.text(val_start), "router" | "createTRPCRouter" | "mergeRouters")
            && js.text(val_start + 1) == "("
            && js.text(val_start + 2) == "{"
        {
            collect_router_object(js, val_start + 2, &full_key, rel, svc, routes);
            continue;
        }
        if js.text(val_start + 1) == "."
            && js.text(val_start + 2) == "router"
            && js.text(val_start + 3) == "("
            && js.text(val_start + 4) == "{"
        {
            collect_router_object(js, val_start + 4, &full_key, rel, svc, routes);
            continue;
        }
        if let Some((verb, line)) = procedure_kind(js, val_start, end) {
            let path = format!("/trpc/{full_key}");
            let mut route = RouteDef::new(verb, path.clone(), normalize_api_path(&path), rel, line);
            route.service = svc.to_string();
            route.handler = full_key;
            route.handler_line = line;
            routes.push(route);
        }
    }
}

pub struct TrpcAdapter;

impl TrpcAdapter {
    pub fn name(&self) -> &'static str {
        "trpc"
    }

    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        files
            .ts_files
            .iter()
            .chain(files.js_non_vendor_files.iter())
            .any(|fp| has_trpc_marker(cache.text_ref(fp)))
    }

    pub fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        let mut facts = LayerFacts::default();
        if !self.detect(files, cache) {
            return facts;
        }
        let all_js_ts: Vec<String> = files
            .ts_files
            .iter()
            .chain(files.js_non_vendor_files.iter())
            .cloned()
            .collect();

        // 1. Router procedure definitions
        let router_files: Vec<String> = all_js_ts
            .iter()
            .filter(|fp| {
                let txt = cache.text_ref(fp);
                txt.contains("router(") || txt.contains("createTRPCRouter(")
            })
            .cloned()
            .collect();
        if !router_files.is_empty() {
            cache.prepare_js(&router_files);
            for fp in &router_files {
                let rel = rel_path(fp, root);
                let svc = route_service_for(&rel, config);
                let js = cache.shared_js(fp);
                let mut covered_spans: Vec<(usize, usize)> = Vec::new();
                for (i, token) in js.tokens.iter().enumerate() {
                    if covered_spans.iter().any(|&(lo, hi)| lo <= i && i <= hi) {
                        continue;
                    }
                    let is_router_call = matches!(token.text.as_str(), "router" | "createTRPCRouter")
                        && js.text(i + 1) == "("
                        && js.text(i + 2) == "{";
                    if is_router_call {
                        let open = i + 2;
                        if let Some(&close) = js.closes.get(&open) {
                            covered_spans.push((open, close));
                        }
                        collect_router_object(&js, open, "", &rel, &svc, &mut facts.routes);
                    }
                }
            }
        }

        // Deduplicate nested procedures: if a nested router emitted `user.getById`,
        // avoid duplicate entries from outer re-traversal.
        if !facts.routes.is_empty() {
            let mut seen = HashSet::new();
            facts
                .routes
                .retain(|r| seen.insert((r.method.clone(), r.path.clone(), r.file.clone(), r.line)));
        }

        // 2. Client call sites (only when project uses tRPC)
        let client_files: Vec<String> = all_js_ts
            .iter()
            .filter(|fp| {
                let txt = cache.text_ref(fp);
                (txt.contains("trpc.") || txt.contains("trpcClient.") || txt.contains("api."))
                    && (txt.contains(".useQuery(")
                        || txt.contains(".useMutation(")
                        || txt.contains(".useInfiniteQuery(")
                        || txt.contains(".useSubscription(")
                        || txt.contains(".query(")
                        || txt.contains(".mutate("))
            })
            .cloned()
            .collect();
        if !client_files.is_empty() {
            cache.prepare_js(&client_files);
            for fp in &client_files {
                let txt = cache.text_ref(fp);
                let has_trpc_context = txt.contains("@trpc/") || txt.contains("createTRPC");
                let rel = rel_path(fp, root);
                let js = cache.shared_js(fp);
                extract_trpc_client_calls(&js, &rel, has_trpc_context, &mut facts.api_calls);
            }
        }

        facts
    }
}
