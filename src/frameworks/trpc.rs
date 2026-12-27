//! tRPC router procedure definitions and client call adapter.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::cache::FileCache;
use crate::constants::JS_TS_EXTS;
use crate::discovery::rel_path;
use crate::frameworks::common::{normalize_api_path, route_service_for};
use crate::models::{ApiCall, DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::js_source::{resolve_module, JsSource};

fn has_trpc_marker(txt: &str) -> bool {
    txt.contains("@trpc/")
        || txt.contains("initTRPC")
        || txt.contains("createTRPCRouter")
        || txt.contains("TRPCRouterRecord")
        || txt.contains("publicProcedure")
        || txt.contains("protectedProcedure")
}

fn is_trpc_op(tok: &str) -> Option<(&'static str, bool)> {
    match tok {
        "useQuery" | "useInfiniteQuery" => Some(("GET", true)),
        "useMutation" => Some(("POST", true)),
        "useSubscription" => Some(("SUB", true)),
        "query" | "queryOptions" | "infiniteQueryOptions" => Some(("GET", false)),
        "mutate" | "mutationOptions" => Some(("POST", false)),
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

enum RouterEntry {
    Procedure {
        key: String,
        verb: &'static str,
        line: usize,
    },
    Ref {
        key: String,
        ident: String,
    },
}

struct RouterDef {
    file: String,
    svc: String,
    entries: Vec<RouterEntry>,
}

fn collect_router_entries(
    js: &JsSource,
    open_brace: usize,
    prefix: &str,
    entries: &mut Vec<RouterEntry>,
) {
    if js.text(open_brace) != "{" {
        return;
    }
    for (start, end) in js.parts(open_brace) {
        let raw_key = js.text(start);
        let key = raw_key.trim_matches(['"', '\'']);
        let full_key = if prefix.is_empty() {
            key.to_string()
        } else {
            format!("{prefix}.{key}")
        };
        // Shorthand sub-router reference (e.g. `createTRPCRouter({ postRouter })`)
        if start + 1 == end && is_ident_like(raw_key) {
            entries.push(RouterEntry::Ref {
                key: full_key,
                ident: raw_key.to_string(),
            });
            continue;
        }
        if key.is_empty() || js.text(start + 1) != ":" {
            continue;
        }
        let val_start = start + 2;
        if val_start >= end {
            continue;
        }
        if js.text(val_start) == "{" {
            collect_router_entries(js, val_start, &full_key, entries);
            continue;
        }
        // Check nested router({ ... }) / router<Ctx>({ ... }) / createTRPCRouter({ ... })
        if matches!(js.text(val_start), "router" | "createTRPCRouter" | "mergeRouters") {
            let open_paren = js.call_opening(val_start + 1);
            if open_paren >= 0 && js.text(open_paren as usize + 1) == "{" {
                collect_router_entries(js, open_paren as usize + 1, &full_key, entries);
                continue;
            }
        }
        if js.text(val_start + 1) == "." && js.text(val_start + 2) == "router" {
            let open_paren = js.call_opening(val_start + 3);
            if open_paren >= 0 && js.text(open_paren as usize + 1) == "{" {
                collect_router_entries(js, open_paren as usize + 1, &full_key, entries);
                continue;
            }
        }
        if let Some((verb, line)) = procedure_kind(js, val_start, end) {
            entries.push(RouterEntry::Procedure {
                key: full_key,
                verb,
                line,
            });
            continue;
        }
        // Identifier reference to a composed sub-router (e.g. `post: postRouter`)
        if val_start + 1 == end && is_ident_like(js.text(val_start)) {
            entries.push(RouterEntry::Ref {
                key: full_key,
                ident: js.text(val_start).to_string(),
            });
        }
    }
}

fn common_dir_prefix_len(a: &str, b: &str) -> usize {
    a.split('/')
        .zip(b.split('/'))
        .take_while(|(x, y)| x == y)
        .count()
}

fn resolve_trpc_module(rel: &str, specifier: &str, sources: &HashSet<String>) -> String {
    let direct = resolve_module(rel, specifier, sources);
    if !direct.is_empty() {
        return direct;
    }
    let Some(rest) = specifier
        .strip_prefix("~/")
        .or_else(|| specifier.strip_prefix("@/"))
    else {
        return String::new();
    };
    let rest = rest.trim_end_matches('/');
    if rest.is_empty() {
        return String::new();
    }
    let mut best: Option<(usize, &str)> = None;
    for cand in sources {
        let matched = [format!("src/{rest}"), rest.to_string()].iter().any(|base| {
            if cand == base {
                return true;
            }
            if cand.ends_with(&format!("/{base}")) {
                return true;
            }
            JS_TS_EXTS.iter().any(|ext| {
                let f = format!("{base}{ext}");
                let idx = format!("{base}/index{ext}");
                cand == &f
                    || cand.ends_with(&format!("/{f}"))
                    || cand == &idx
                    || cand.ends_with(&format!("/{idx}"))
            })
        });
        if matched {
            let score = common_dir_prefix_len(rel, cand);
            if best.is_none_or(|(bs, _)| score > bs) {
                best = Some((score, cand.as_str()));
            }
        }
    }
    best.map(|(_, p)| p.to_string()).unwrap_or_default()
}

fn collapse_relative_dir(rel: &str, specifier: &str) -> String {
    let base = rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let mut parts: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
    for seg in specifier.trim_end_matches('/').split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn resolve_trpc_module_variants(
    rel: &str,
    specifier: &str,
    sources: &HashSet<String>,
) -> Vec<String> {
    let direct = resolve_trpc_module(rel, specifier, sources);
    if !direct.is_empty() {
        return vec![direct];
    }
    let bases: Vec<String> = if let Some(rest) = specifier
        .strip_prefix("~/")
        .or_else(|| specifier.strip_prefix("@/"))
    {
        let rest = rest.trim_end_matches('/');
        if rest.is_empty() {
            return Vec::new();
        }
        vec![format!("src/{rest}"), rest.to_string()]
    } else if specifier.starts_with("./") || specifier.starts_with("../") {
        let collapsed = collapse_relative_dir(rel, specifier);
        if collapsed.is_empty() {
            return Vec::new();
        }
        vec![collapsed]
    } else {
        return Vec::new();
    };

    let mut matches: Vec<(usize, &str)> = Vec::new();
    for cand in sources {
        if !JS_TS_EXTS.iter().any(|ext| cand.ends_with(ext)) {
            continue;
        }
        let is_direct_child = bases.iter().any(|base| {
            let suffix = format!("/{base}/");
            let rest = if let Some(r) = cand.strip_prefix(&format!("{base}/")) {
                Some(r)
            } else {
                cand.rfind(&suffix).map(|idx| &cand[idx + suffix.len()..])
            };
            rest.is_some_and(|file_part| !file_part.is_empty() && !file_part.contains('/'))
        });
        if is_direct_child {
            matches.push((common_dir_prefix_len(rel, cand), cand.as_str()));
        }
    }
    let Some(best_score) = matches.iter().map(|(s, _)| *s).max() else {
        return Vec::new();
    };
    let mut out: Vec<String> = matches
        .into_iter()
        .filter(|(s, _)| *s == best_score)
        .map(|(_, c)| c.to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

type FileImports = HashMap<String, Vec<(String, String)>>;

fn collect_js_imports(
    js: &JsSource,
    rel: &str,
    sources: &HashSet<String>,
) -> FileImports {
    let mut out: FileImports = HashMap::new();
    let n = js.tokens.len();
    let mut i = 0;
    while i < n {
        if js.text(i) != "import" {
            i += 1;
            continue;
        }
        // Skip `import type ...`
        if js.text(i + 1) == "type" {
            i += 2;
            continue;
        }
        let mut names: Vec<(String, String)> = Vec::new();
        let mut pos = i + 1;
        if js.text(pos) == "{" {
            if let Some(&close) = js.closes.get(&pos) {
                let mut p = pos + 1;
                while p < close {
                    let sym = js.text(p);
                    if sym == "," || sym == "type" {
                        p += 1;
                        continue;
                    }
                    if is_ident_like(sym) {
                        if js.text(p + 1) == "as" && is_ident_like(js.text(p + 2)) {
                            names.push((js.text(p + 2).to_string(), sym.to_string()));
                            p += 3;
                        } else {
                            names.push((sym.to_string(), sym.to_string()));
                            p += 1;
                        }
                    } else {
                        p += 1;
                    }
                }
                pos = close + 1;
            }
        } else if is_ident_like(js.text(pos)) {
            names.push((js.text(pos).to_string(), "default".to_string()));
            pos += 1;
            if js.text(pos) == "," && js.text(pos + 1) == "{"
                && let Some(&close) = js.closes.get(&(pos + 1))
            {
                let mut p = pos + 2;
                while p < close {
                    let sym = js.text(p);
                    if sym == "," || sym == "type" {
                        p += 1;
                        continue;
                    }
                    if is_ident_like(sym) {
                        if js.text(p + 1) == "as" && is_ident_like(js.text(p + 2)) {
                            names.push((js.text(p + 2).to_string(), sym.to_string()));
                            p += 3;
                        } else {
                            names.push((sym.to_string(), sym.to_string()));
                            p += 1;
                        }
                    } else {
                        p += 1;
                    }
                }
                pos = close + 1;
            }
        }
        if !names.is_empty() && js.text(pos) == "from" {
            let raw = js.text(pos + 1);
            let spec = raw.trim_matches(['"', '\'']);
            let targets = resolve_trpc_module_variants(rel, spec, sources);
            if !targets.is_empty() {
                for (local, exported) in names {
                    let entry = out.entry(local).or_default();
                    for target in &targets {
                        entry.push((target.clone(), exported.clone()));
                    }
                }
            }
            i = pos + 2;
            continue;
        }
        i += 1;
    }
    out
}

#[derive(Default)]
struct FileReexports {
    /// exported_name -> (target_file, original_name)
    named: HashMap<String, (String, String)>,
    /// exported_name -> local_name (from `export { foo }` without `from`)
    local: HashMap<String, String>,
    /// target_files from `export * from '...'`
    star: Vec<String>,
}

fn collect_js_reexports(js: &JsSource, rel: &str, sources: &HashSet<String>) -> FileReexports {
    let mut out = FileReexports::default();
    let n = js.tokens.len();
    let mut i = 0;
    while i < n {
        if js.text(i) != "export" {
            i += 1;
            continue;
        }
        if js.text(i + 1) == "type" {
            i += 2;
            continue;
        }
        if js.text(i + 1) == "*" && js.text(i + 2) == "from" {
            let spec = js.text(i + 3).trim_matches(['"', '\'']);
            let target = resolve_trpc_module(rel, spec, sources);
            if !target.is_empty() {
                out.star.push(target);
            }
            i += 4;
            continue;
        }
        if js.text(i + 1) == "{"
            && let Some(&close) = js.closes.get(&(i + 1))
        {
            let mut pairs: Vec<(String, String)> = Vec::new();
            let mut p = i + 2;
            while p < close {
                let sym = js.text(p);
                if sym == "," || sym == "type" {
                    p += 1;
                    continue;
                }
                if is_ident_like(sym) || sym == "default" {
                    if js.text(p + 1) == "as" && is_ident_like(js.text(p + 2)) {
                        pairs.push((js.text(p + 2).to_string(), sym.to_string()));
                        p += 3;
                    } else {
                        pairs.push((sym.to_string(), sym.to_string()));
                        p += 1;
                    }
                } else {
                    p += 1;
                }
            }
            if js.text(close + 1) == "from" {
                let spec = js.text(close + 2).trim_matches(['"', '\'']);
                let target = resolve_trpc_module(rel, spec, sources);
                if !target.is_empty() {
                    for (exported, original) in pairs {
                        out.named.insert(exported, (target.clone(), original));
                    }
                }
                i = close + 3;
                continue;
            }
            for (exported, local) in pairs {
                out.local.insert(exported, local);
            }
            i = close + 1;
            continue;
        }
        i += 1;
    }
    out
}

fn find_assigned_router_name(js: &JsSource, anchor_idx: usize, is_call: bool) -> Option<String> {
    // Pattern A (is_call=true): `anchor_idx` is `router`/`createTRPCRouter` in `const foo = t.router<Ctx>({` or `const foo = router({`
    // Pattern B (is_call=false): `anchor_idx` is `{` in `const foo = {` or `const foo: Record<string, T> = {`
    let eq_idx = if is_call {
        if anchor_idx >= 3 && js.text(anchor_idx - 1) == "." && js.text(anchor_idx - 3) == "=" {
            anchor_idx - 3
        } else if anchor_idx >= 1 && js.text(anchor_idx - 1) == "=" {
            anchor_idx - 1
        } else {
            return None;
        }
    } else if anchor_idx >= 1 && js.text(anchor_idx - 1) == "=" {
        anchor_idx - 1
    } else {
        return None;
    };
    let mut name_idx = eq_idx.checked_sub(1)?;
    // Check `const name =`
    if is_ident_like(js.text(name_idx))
        && name_idx >= 1
        && matches!(js.text(name_idx - 1), "const" | "let" | "var")
    {
        return Some(js.text(name_idx).to_string());
    }
    // Walk back across type annotation `const name: TRPCRouterRecord =` or `const name: Record<string, T> =`
    let mut angle = 0i32;
    let mut paren = 0i32;
    let mut brace = 0i32;
    loop {
        let tok = js.text(name_idx);
        match tok {
            ">" => angle += 1,
            "<" => angle -= 1,
            ")" => paren += 1,
            "(" => paren -= 1,
            "}" => brace += 1,
            "{" => brace -= 1,
            ":" if angle == 0 && paren == 0 && brace == 0 => break,
            ";" | "=" if angle == 0 && paren == 0 && brace == 0 => return None,
            _ => {}
        }
        if name_idx == 0 {
            return None;
        }
        name_idx -= 1;
    }
    if name_idx >= 2
        && is_ident_like(js.text(name_idx - 1))
        && matches!(js.text(name_idx - 2), "const" | "let" | "var")
    {
        return Some(js.text(name_idx - 1).to_string());
    }
    None
}

struct ResolveTables<'a> {
    routers: &'a HashMap<(String, String), RouterDef>,
    imports_by_file: &'a HashMap<String, FileImports>,
    reexports_by_file: &'a HashMap<String, FileReexports>,
}

fn resolve_exported_router(
    file: &str,
    exported: &str,
    tables: &ResolveTables<'_>,
    seen: &mut HashSet<(String, String)>,
    depth: usize,
) -> Option<(String, String)> {
    if depth > 12 {
        return None;
    }
    let key = (file.to_string(), exported.to_string());
    if tables.routers.contains_key(&key) {
        return Some(key);
    }
    if !seen.insert(key) {
        return None;
    }
    if let Some(reex) = tables.reexports_by_file.get(file) {
        if let Some((target, orig)) = reex.named.get(exported)
            && let Some(found) = resolve_exported_router(target, orig, tables, seen, depth + 1)
        {
            return Some(found);
        }
        if let Some(local) = reex.local.get(exported)
            && let Some(targets) = tables.imports_by_file.get(file).and_then(|imps| imps.get(local))
        {
            for (target, orig) in targets {
                if let Some(found) = resolve_exported_router(target, orig, tables, seen, depth + 1) {
                    return Some(found);
                }
            }
        }
        for target in &reex.star {
            if let Some(found) = resolve_exported_router(target, exported, tables, seen, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}

fn resolve_router_refs(
    file: &str,
    ident: &str,
    tables: &ResolveTables<'_>,
) -> Vec<(String, String)> {
    let local_key = (file.to_string(), ident.to_string());
    if tables.routers.contains_key(&local_key) {
        return vec![local_key];
    }
    let Some(targets) = tables.imports_by_file.get(file).and_then(|m| m.get(ident)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen_out = HashSet::new();
    for (target, exported) in targets {
        let mut seen = HashSet::new();
        if let Some(found) = resolve_exported_router(target, exported, tables, &mut seen, 0)
            && seen_out.insert(found.clone())
        {
            out.push(found);
        }
    }
    out.sort();
    out
}

struct EmitCtx<'a> {
    tables: &'a ResolveTables<'a>,
    visiting: HashSet<(String, String)>,
    emitted: HashSet<(String, String)>,
    out: &'a mut Vec<RouteDef>,
}

fn emit_router_entries(def: &RouterDef, prefix: &str, depth: usize, ctx: &mut EmitCtx<'_>) {
    if depth > 16 {
        return;
    }
    for entry in &def.entries {
        match entry {
            RouterEntry::Procedure { key, verb, line } => {
                let full_key = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                let path = format!("/trpc/{full_key}");
                let mut route = RouteDef::new(
                    *verb,
                    path.clone(),
                    normalize_api_path(&path),
                    &def.file,
                    *line,
                );
                route.service = def.svc.clone();
                route.handler = full_key;
                route.handler_line = *line;
                ctx.out.push(route);
            }
            RouterEntry::Ref { key, ident } => {
                let next_prefix = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                for tk in resolve_router_refs(&def.file, ident, ctx.tables) {
                    if ctx.visiting.insert(tk.clone()) {
                        ctx.emitted.insert(tk.clone());
                        emit_router_entries(&ctx.tables.routers[&tk], &next_prefix, depth + 1, ctx);
                        ctx.visiting.remove(&tk);
                    }
                }
            }
        }
    }
}

fn extract_trpc_handler_endpoints(
    js: &JsSource,
    rel: &str,
    svc: &str,
    out: &mut Vec<RouteDef>,
) {
    for (i, token) in js.tokens.iter().enumerate() {
        if token.text != "fetchRequestHandler" {
            continue;
        }
        let call_open = js.call_opening(i + 1);
        if call_open < 0 {
            continue;
        }
        let open_brace = call_open as usize + 1;
        if js.text(open_brace) != "{" {
            continue;
        }
        for (start, end) in js.parts(open_brace) {
            if start + 2 >= end {
                continue;
            }
            let key = js.text(start).trim_matches(['"', '\'']);
            if key != "endpoint" || js.text(start + 1) != ":" {
                continue;
            }
            let raw = js.text(start + 2).trim_matches(['"', '\'']);
            if !raw.starts_with('/') {
                continue;
            }
            let line = js.tokens.get(start + 2).map(|t| t.line).unwrap_or(token.line);
            let mut route = RouteDef::new(
                "ANY",
                raw.to_string(),
                normalize_api_path(raw),
                rel,
                line,
            );
            route.service = svc.to_string();
            route.handler = "fetchRequestHandler".to_string();
            route.handler_line = line;
            out.push(route);
        }
    }
}

pub struct TrpcAdapter;

impl TrpcAdapter {
    pub fn name(&self) -> &'static str {
        "trpc"
    }

    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        cache.prepare_texts(&files.ts_files);
        cache.prepare_texts(&files.js_non_vendor_files);
        for fp in files.ts_files.iter().chain(files.js_non_vendor_files.iter()) {
            if !has_trpc_marker(cache.text_ref(fp)) {
                continue;
            }
            if let Some(oxc) = cache.shared_oxc(fp) {
                if oxc.has_trpc_ident || oxc.imports.iter().any(|m| m.starts_with("@trpc/")) {
                    return true;
                }
            } else {
                return true;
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

        // 1. Router procedure definitions (including cross-file composition and TRPCRouterRecord)
        let router_files: Vec<String> = all_js_ts
            .iter()
            .filter(|fp| {
                let txt = cache.text_ref(fp);
                txt.contains("router(")
                    || txt.contains("router<")
                    || txt.contains("createTRPCRouter(")
                    || txt.contains("createTRPCRouter<")
                    || txt.contains("TRPCRouterRecord")
                    || (txt.contains("Procedure")
                        && (txt.contains(".query(")
                            || txt.contains(".mutation(")
                            || txt.contains(".subscription(")))
            })
            .cloned()
            .collect();
        if !router_files.is_empty() {
            let rel_to_abs: HashMap<String, String> = all_js_ts
                .iter()
                .map(|fp| (rel_path(fp, root), fp.clone()))
                .collect();
            let sources: HashSet<String> = rel_to_abs.keys().cloned().collect();
            let mut routers: HashMap<(String, String), RouterDef> = HashMap::new();
            let mut router_order: Vec<(String, String)> = Vec::new();
            let mut anon_routers: Vec<RouterDef> = Vec::new();
            let mut imports_by_file: HashMap<String, FileImports> = HashMap::new();
            let mut reexports_by_file: HashMap<String, FileReexports> = HashMap::new();

            cache.prepare_js(&router_files);
            for fp in &router_files {
                let rel = rel_path(fp, root);
                let svc = route_service_for(&rel, config);
                let js = cache.shared_js(fp);
                let imps = collect_js_imports(&js, &rel, &sources);
                if !imps.is_empty() {
                    imports_by_file.insert(rel.clone(), imps);
                }
                let mut covered_spans: Vec<(usize, usize)> = Vec::new();
                for (i, token) in js.tokens.iter().enumerate() {
                    if covered_spans.iter().any(|&(lo, hi)| lo <= i && i <= hi) {
                        continue;
                    }
                    let call_open = if matches!(token.text.as_str(), "router" | "createTRPCRouter") {
                        js.call_opening(i + 1)
                    } else {
                        -1
                    };
                    if call_open >= 0 && js.text(call_open as usize + 1) == "{" {
                        let open = call_open as usize + 1;
                        if let Some(&close) = js.closes.get(&open) {
                            covered_spans.push((open, close));
                        }
                        let mut entries = Vec::new();
                        collect_router_entries(&js, open, "", &mut entries);
                        let def = RouterDef {
                            file: rel.clone(),
                            svc: svc.clone(),
                            entries,
                        };
                        if let Some(name) = find_assigned_router_name(&js, i, true) {
                            let key = (rel.clone(), name);
                            if !routers.contains_key(&key) {
                                router_order.push(key.clone());
                            }
                            routers.insert(key, def);
                        } else {
                            anon_routers.push(def);
                        }
                        continue;
                    }
                    // Plain object router (e.g. `export const postRouter = { ... } satisfies TRPCRouterRecord`)
                    if token.text == "{"
                        && let Some(name) = find_assigned_router_name(&js, i, false)
                        && let Some(&close) = js.closes.get(&i)
                    {
                        let has_record_hint = js.text(close + 1) == "satisfies"
                            && js.text(close + 2) == "TRPCRouterRecord";
                        let mut entries = Vec::new();
                        collect_router_entries(&js, i, "", &mut entries);
                        let has_proc = entries
                            .iter()
                            .any(|e| matches!(e, RouterEntry::Procedure { .. }));
                        if has_proc || (has_record_hint && !entries.is_empty()) {
                            covered_spans.push((i, close));
                            let def = RouterDef {
                                file: rel.clone(),
                                svc: svc.clone(),
                                entries,
                            };
                            let key = (rel.clone(), name);
                            if !routers.contains_key(&key) {
                                router_order.push(key.clone());
                            }
                            routers.insert(key, def);
                        }
                    }
                }
            }

            // Follow barrel re-exports lazily for imports that don't point directly to a router file.
            let mut pending: Vec<String> = imports_by_file
                .values()
                .flat_map(|imps| imps.values())
                .flat_map(|targets| targets.iter())
                .filter(|(target, sym)| !routers.contains_key(&(target.clone(), sym.clone())))
                .map(|(target, _)| target.clone())
                .collect();
            let mut scanned_barrels: HashSet<String> = HashSet::new();
            while let Some(rel) = pending.pop() {
                if !scanned_barrels.insert(rel.clone()) {
                    continue;
                }
                let Some(abs) = rel_to_abs.get(&rel) else {
                    continue;
                };
                let txt = cache.text_ref(abs);
                if !txt.contains("export") || (!txt.contains('{') && !txt.contains('*')) {
                    continue;
                }
                let js = cache.shared_js(abs);
                let reex = collect_js_reexports(&js, &rel, &sources);
                if !reex.local.is_empty() && !imports_by_file.contains_key(&rel) {
                    let imps = collect_js_imports(&js, &rel, &sources);
                    for targets in imps.values() {
                        for (t, _) in targets {
                            if !scanned_barrels.contains(t) {
                                pending.push(t.clone());
                            }
                        }
                    }
                    if !imps.is_empty() {
                        imports_by_file.insert(rel.clone(), imps);
                    }
                }
                for (t, _) in reex.named.values() {
                    if !scanned_barrels.contains(t) {
                        pending.push(t.clone());
                    }
                }
                for t in &reex.star {
                    if !scanned_barrels.contains(t) {
                        pending.push(t.clone());
                    }
                }
                if !reex.named.is_empty() || !reex.local.is_empty() || !reex.star.is_empty() {
                    reexports_by_file.insert(rel, reex);
                }
            }

            let tables = ResolveTables {
                routers: &routers,
                imports_by_file: &imports_by_file,
                reexports_by_file: &reexports_by_file,
            };

            // Identify child routers mounted under another router via `Ref`.
            let mut mounted: HashSet<(String, String)> = HashSet::new();
            for def in routers.values().chain(anon_routers.iter()) {
                for entry in &def.entries {
                    if let RouterEntry::Ref { ident, .. } = entry {
                        for target in resolve_router_refs(&def.file, ident, &tables) {
                            mounted.insert(target);
                        }
                    }
                }
            }

            // Emit from root (unmounted) routers and anonymous routers.
            let mut ctx = EmitCtx {
                tables: &tables,
                visiting: HashSet::new(),
                emitted: HashSet::new(),
                out: &mut facts.routes,
            };
            for key in &router_order {
                if mounted.contains(key) {
                    continue;
                }
                ctx.visiting.clear();
                ctx.visiting.insert(key.clone());
                ctx.emitted.insert(key.clone());
                emit_router_entries(&routers[key], "", 0, &mut ctx);
            }
            for def in &anon_routers {
                ctx.visiting.clear();
                emit_router_entries(def, "", 0, &mut ctx);
            }
            // Fallback for purely cyclic mounted routers so they aren't silently dropped.
            for key in &router_order {
                if ctx.emitted.contains(key) {
                    continue;
                }
                ctx.visiting.clear();
                ctx.visiting.insert(key.clone());
                ctx.emitted.insert(key.clone());
                emit_router_entries(&routers[key], "", 0, &mut ctx);
            }
        }

        // 1b. HTTP adapter endpoints (e.g. `fetchRequestHandler({ endpoint: '/api/trpc', ... })`)
        let handler_files: Vec<String> = all_js_ts
            .iter()
            .filter(|fp| cache.text_ref(fp).contains("fetchRequestHandler"))
            .cloned()
            .collect();
        if !handler_files.is_empty() {
            cache.prepare_js(&handler_files);
            for fp in &handler_files {
                let rel = rel_path(fp, root);
                let svc = route_service_for(&rel, config);
                let js = cache.shared_js(fp);
                extract_trpc_handler_endpoints(&js, &rel, &svc, &mut facts.routes);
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
                        || txt.contains(".queryOptions(")
                        || txt.contains(".infiniteQueryOptions(")
                        || txt.contains(".mutate(")
                        || txt.contains(".mutationOptions("))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_ignores_commented_out_trpc_import_in_ts() {
        let dir = std::env::temp_dir().join(format!("codemap-lint-trpc-oxc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fp = dir.join("router.ts");
        std::fs::write(&fp, "// import { initTRPC } from \"@trpc/server\";\nexport const x = 1;\n").unwrap();
        let mut files = DiscoveredFiles::default();
        files.ts_files.push(fp.to_string_lossy().into_owned());
        let mut cache = FileCache::new(None);
        assert!(!TrpcAdapter.detect(&files, &mut cache));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
