use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::common::{normalize_api_path, route_service_for};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::rust_lang::{is_rust_identifier, RustSource};

const PREFILTER_TOKENS: &[&str] = &[
    "axum",
    "actix_web",
    "actix",
    "rocket",
    ".route(",
    ".nest(",
    "#[get(",
    "#[post(",
    "#[put(",
    "#[delete(",
    "#[patch(",
    "#[head(",
    "#[route(",
    "web::resource(",
    "web::scope(",
];

const HTTP_VERBS: &[&str] = &["get", "post", "put", "delete", "patch", "head", "options", "any"];

fn rocket_param_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<([A-Za-z_][A-Za-z0-9_]*)(?:\.\.)?>").unwrap())
}

fn join_route_paths(prefix: &str, path: &str) -> String {
    let p = prefix.trim();
    let s = path.trim();
    if p.is_empty() || p == "/" {
        return if s.starts_with('/') {
            s.to_string()
        } else {
            format!("/{s}")
        };
    }
    if s.is_empty() || s == "/" {
        return if p.starts_with('/') {
            p.to_string()
        } else {
            format!("/{p}")
        };
    }
    format!("{}/{}", p.trim_end_matches('/'), s.trim_start_matches('/'))
}

fn norm_rust_route(path: &str) -> String {
    let converted = rocket_param_re().replace_all(path, "{$1}");
    normalize_api_path(&converted)
}

fn extract_handler_path(rs: &RustSource, start: usize, stop: usize) -> Vec<String> {
    let mut segs = Vec::new();
    let mut i = start;
    while i < stop {
        let t = rs.text(i);
        if t == "::" {
            i += 1;
            continue;
        }
        if is_rust_identifier(t) {
            segs.push(t.to_string());
            i += 1;
            continue;
        }
        break;
    }
    segs
}

fn extract_handler_name(rs: &RustSource, start: usize, stop: usize) -> String {
    extract_handler_path(rs, start, stop).pop().unwrap_or_default()
}

fn rust_module_path(rel: &str) -> Vec<&str> {
    let mut module: Vec<_> = rel.trim_end_matches(".rs").split('/').collect();
    if matches!(module.last(), Some(&("mod" | "lib" | "main"))) {
        module.pop();
    }
    module
}

fn crate_source_path<'a, 'b>(module: &'a [&'b str]) -> &'a [&'b str] {
    module
        .iter()
        .rposition(|&part| part == "src")
        .map_or(&[], |index| &module[..=index])
}

fn extract_axum_method_router(rs: &RustSource, start: usize, stop: usize) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut i = start;
    while i < stop {
        let low = rs.text(i).to_ascii_lowercase();
        if HTTP_VERBS.contains(&low.as_str())
            && i + 1 < stop
            && rs.text(i + 1) == "("
            && let Some(&close_p) = rs.closes.get(&(i + 1))
        {
            if i >= 2 && rs.text(i - 1) == "::" && rs.text(i - 2) == "web" {
                if close_p + 3 < stop
                    && rs.text(close_p + 1) == "."
                    && rs.text(close_p + 2) == "to"
                    && rs.text(close_p + 3) == "("
                {
                    let to_args = rs.parts(close_p + 3);
                    let handler = to_args
                        .first()
                        .map(|&(a, b)| extract_handler_name(rs, a, b))
                        .unwrap_or_default();
                    let method = if low == "any" {
                        "ANY".to_string()
                    } else {
                        low.to_ascii_uppercase()
                    };
                    out.push((method, handler));
                    i = rs.closes.get(&(close_p + 3)).copied().unwrap_or(close_p + 3) + 1;
                    continue;
                }
                i = close_p + 1;
                continue;
            }
            let args = rs.parts(i + 1);
            let handler = args
                .first()
                .map(|&(a, b)| extract_handler_name(rs, a, b))
                .unwrap_or_default();
            let method = if low == "any" {
                "ANY".to_string()
            } else {
                low.to_ascii_uppercase()
            };
            out.push((method, handler));
            i = close_p + 1;
            continue;
        }
        if let Some(&close_idx) = rs.closes.get(&i) {
            i = close_idx + 1;
            continue;
        }
        i += 1;
    }
    out
}

fn extract_attr_routes(rs: &RustSource) -> Vec<(String, String, String, usize)> {
    let mut out = Vec::new();
    let n = rs.tokens.len();
    let mut i = 0usize;
    while i < n {
        if rs.text(i) != "#" || i + 1 >= n || rs.text(i + 1) != "[" {
            i += 1;
            continue;
        }
        let Some(&bracket_close) = rs.closes.get(&(i + 1)) else {
            i += 1;
            continue;
        };
        let mut macro_idx = i + 2;
        let mut macro_name = rs.text(macro_idx).to_ascii_lowercase();
        while macro_idx + 2 < bracket_close && rs.text(macro_idx + 1) == "::" {
            macro_idx += 2;
            macro_name = rs.text(macro_idx).to_ascii_lowercase();
        }
        let is_route_macro = macro_name == "route" || HTTP_VERBS.contains(&macro_name.as_str());
        if is_route_macro && macro_idx + 1 < bracket_close && rs.text(macro_idx + 1) == "(" {
            let args = rs.parts(macro_idx + 1);
            if let Some(&(p_start, p_end)) = args.first()
                && let Some(raw_path) = rs.string(p_start, p_end)
            {
                let mut methods = Vec::new();
                if macro_name == "route" {
                    for &(a_start, a_end) in &args[1..] {
                        if a_end - a_start >= 3
                            && rs.text(a_start) == "method"
                            && rs.text(a_start + 1) == "="
                            && let Some(m_val) = rs.string(a_start + 2, a_end)
                        {
                            methods.push(m_val.to_ascii_uppercase());
                        }
                    }
                    if methods.is_empty() {
                        methods.push("ANY".to_string());
                    }
                } else if macro_name == "any" {
                    methods.push("ANY".to_string());
                } else {
                    methods.push(macro_name.to_ascii_uppercase());
                }
                let line = rs.line(macro_idx);
                let mut k = bracket_close + 1;
                let mut handler = String::new();
                while k < n {
                    let t = rs.text(k);
                    if t == "#"
                        && k + 1 < n
                        && rs.text(k + 1) == "["
                        && let Some(&c_idx) = rs.closes.get(&(k + 1))
                    {
                        k = c_idx + 1;
                        continue;
                    }
                    if t == "pub" {
                        k += 1;
                        if k < n
                            && rs.text(k) == "("
                            && let Some(&c_idx) = rs.closes.get(&k)
                        {
                            k = c_idx + 1;
                        }
                        continue;
                    }
                    if matches!(t, "async" | "unsafe" | "const" | "default") {
                        k += 1;
                        continue;
                    }
                    if t == "fn" && k + 1 < n && is_rust_identifier(rs.text(k + 1)) {
                        handler = rs.text(k + 1).to_string();
                    }
                    break;
                }
                for method in methods {
                    out.push((method, raw_path.clone(), handler.clone(), line));
                }
            }
        }
        i = bracket_close + 1;
    }
    out
}

fn extract_routes_in_range(rs: &RustSource, start: usize, stop: usize) -> Vec<(String, String, String, usize)> {
    let mut out = Vec::new();
    let mut i = start;
    while i < stop {
        if rs.text(i) == "." && i + 2 < stop && rs.text(i + 1) == "nest" && rs.text(i + 2) == "(" {
            let call_open = i + 2;
            let args = rs.parts(call_open);
            if args.len() >= 2
                && let Some(prefix) = rs.string(args[0].0, args[0].1)
            {
                for (method, sub_path, handler, line) in extract_routes_in_range(rs, args[1].0, args[1].1) {
                    out.push((method, join_route_paths(&prefix, &sub_path), handler, line));
                }
            }
            i = rs.closes.get(&call_open).copied().unwrap_or(call_open) + 1;
            continue;
        }
        if rs.text(i) == "." && i + 2 < stop && rs.text(i + 1) == "route" && rs.text(i + 2) == "(" {
            let call_open = i + 2;
            let args = rs.parts(call_open);
            if args.len() >= 2
                && let Some(raw_path) = rs.string(args[0].0, args[0].1)
            {
                let line = rs.line(i + 1);
                for (method, handler) in extract_axum_method_router(rs, args[1].0, args[1].1) {
                    out.push((method, raw_path.clone(), handler, line));
                }
            }
            i = rs.closes.get(&call_open).copied().unwrap_or(call_open) + 1;
            continue;
        }
        i += 1;
    }
    out
}

fn collect_local_routers(rs: &RustSource) -> HashMap<String, Vec<(String, String, String, usize)>> {
    let mut routers = HashMap::new();
    let n = rs.tokens.len();
    let mut i = 0usize;
    while i < n {
        if rs.text(i) == "let" {
            let mut k = i + 1;
            if k < n && rs.text(k) == "mut" {
                k += 1;
            }
            if k < n && is_rust_identifier(rs.text(k)) {
                let var_name = rs.text(k).to_string();
                let mut eq = k + 1;
                while eq < n && !matches!(rs.text(eq), "=" | ";") {
                    if let Some(&c_idx) = rs.closes.get(&eq) {
                        eq = c_idx + 1;
                        continue;
                    }
                    eq += 1;
                }
                if eq < n && rs.text(eq) == "=" {
                    let mut semi = eq + 1;
                    while semi < n && rs.text(semi) != ";" {
                        if let Some(&c_idx) = rs.closes.get(&semi) {
                            semi = c_idx + 1;
                            continue;
                        }
                        semi += 1;
                    }
                    let found = extract_routes_in_range(rs, eq + 1, semi);
                    if !found.is_empty() {
                        routers.insert(var_name, found);
                    }
                    i = semi + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    routers
}

type RouteTuple = (String, String, String, usize);
type HandlerPrefix = (Vec<String>, String);

fn collect_scope_prefixes(rs: &RustSource) -> (Vec<HandlerPrefix>, Vec<RouteTuple>) {
    let mut service_prefixes = Vec::new();
    let mut inline_routes = Vec::new();
    let n = rs.tokens.len();
    let mut i = 0usize;
    while i < n {
        if rs.text(i) == "web"
            && i + 3 < n
            && rs.text(i + 1) == "::"
            && rs.text(i + 2) == "scope"
            && rs.text(i + 3) == "("
            && let Some(&scope_close) = rs.closes.get(&(i + 3))
        {
            let args = rs.parts(i + 3);
            let prefix = args.first().and_then(|&(a, b)| rs.string(a, b));
            let mut k = scope_close + 1;
            if let Some(pref) = prefix {
                while k < n && rs.text(k) == "." {
                    let method_tok = rs.text(k + 1);
                    if k + 2 >= n || rs.text(k + 2) != "(" {
                        break;
                    }
                    let Some(&call_close) = rs.closes.get(&(k + 2)) else {
                        break;
                    };
                    let call_args = rs.parts(k + 2);
                    if method_tok == "service"
                        && let Some(&(a, b)) = call_args.first()
                    {
                        let path = extract_handler_path(rs, a, b);
                        if !path.is_empty() {
                            service_prefixes.push((path, pref.clone()));
                        }
                    } else if method_tok == "route"
                        && call_args.len() >= 2
                        && let Some(sub) = rs.string(call_args[0].0, call_args[0].1)
                    {
                        let line = rs.line(k + 1);
                        let full = join_route_paths(&pref, &sub);
                        for (m, h) in extract_axum_method_router(rs, call_args[1].0, call_args[1].1) {
                            inline_routes.push((m, full.clone(), h, line));
                        }
                    }
                    k = call_close + 1;
                }
            }
            i = k;
            continue;
        }
        i += 1;
    }
    (service_prefixes, inline_routes)
}

fn collect_rocket_mounts(rs: &RustSource) -> Vec<HandlerPrefix> {
    let mut prefixes = Vec::new();
    let n = rs.tokens.len();
    let mut i = 0usize;
    while i < n {
        if rs.text(i) == "." && i + 2 < n && rs.text(i + 1) == "mount" && rs.text(i + 2) == "(" {
            let call_open = i + 2;
            let args = rs.parts(call_open);
            if args.len() >= 2
                && let Some(prefix) = rs.string(args[0].0, args[0].1)
            {
                let (a_start, a_end) = args[1];
                for j in a_start..a_end {
                    if rs.text(j) == "routes"
                        && j + 2 < a_end
                        && rs.text(j + 1) == "!"
                        && rs.text(j + 2) == "["
                        && rs.closes.contains_key(&(j + 2))
                    {
                        for (h_start, h_end) in rs.parts(j + 2) {
                            let path = extract_handler_path(rs, h_start, h_end);
                            if !path.is_empty() {
                                prefixes.push((path, prefix.clone()));
                            }
                        }
                        break;
                    }
                }
            }
            i = rs.closes.get(&call_open).copied().unwrap_or(call_open) + 1;
            continue;
        }
        i += 1;
    }
    prefixes
}

pub struct RustWebAdapter;

impl RustWebAdapter {
    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        cache.prepare_texts(&files.rust_files);
        for fp in &files.rust_files {
            let src = cache.text_ref(fp);
            if PREFILTER_TOKENS.iter().any(|tok| src.contains(tok)) {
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
        if files.rust_files.is_empty() {
            return facts;
        }
        cache.prepare_texts(&files.rust_files);

        let mut candidate_fps = Vec::new();
        for fp in &files.rust_files {
            let src = cache.text_ref(fp);
            if PREFILTER_TOKENS.iter().any(|tok| src.contains(tok)) {
                candidate_fps.push(fp.clone());
            }
        }
        if candidate_fps.is_empty() {
            return facts;
        }
        cache.prepare_rust(&candidate_fps);
        let candidates: Vec<_> = candidate_fps
            .into_iter()
            .map(|fp| (rel_path(&fp, root), cache.shared_rust(&fp)))
            .collect();

        let modules: Vec<_> = candidates.iter().map(|(rel, _)| rust_module_path(rel)).collect();
        let attr_routes: Vec<_> = candidates.iter().map(|(_, rs)| extract_attr_routes(rs)).collect();
        let mut definitions: HashMap<&str, Vec<usize>> = HashMap::new();
        for (file, routes) in attr_routes.iter().enumerate() {
            for (_, _, handler, _) in routes {
                let files = definitions.entry(handler).or_default();
                if files.last() != Some(&file) {
                    files.push(file);
                }
            }
        }
        let mut prefixes: HashMap<(usize, &str), Vec<String>> = HashMap::new();
        let mut scope_inlines: Vec<Vec<RouteTuple>> = Vec::with_capacity(candidates.len());
        for (origin, (_, rs)) in candidates.iter().enumerate() {
            let (svc_prefixes, inline_routes) = collect_scope_prefixes(rs);
            let origin_module = &modules[origin];
            let crate_root = crate_source_path(origin_module);
            for (path, prefix) in collect_rocket_mounts(rs).into_iter().chain(svc_prefixes) {
                let Some((handler, qualifier)) = path.split_last() else { continue };
                let Some((&handler, files)) = definitions.get_key_value(handler.as_str()) else { continue };
                let mut target = origin_module.clone();
                let mut components = qualifier.iter().map(String::as_str).peekable();
                let explicit = matches!(components.peek(), Some(&("crate" | "self" | "super")));
                match components.peek() {
                    Some(&"crate") => {
                        target.truncate(crate_root.len());
                        components.next();
                    }
                    Some(&"self") => {
                        components.next();
                    }
                    _ => {
                        while components.next_if_eq(&"super").is_some() {
                            target.pop();
                        }
                    }
                }
                target.extend(components);
                let resolved = if target == *origin_module && files.contains(&origin) {
                    Some(origin)
                } else {
                    files.iter().copied().find(|&file| modules[file] == target)
                };
                let resolved = resolved.or_else(|| {
                    if explicit {
                        return None;
                    }
                    let mut matches = files.iter().copied().filter(|&file| {
                        let module = &modules[file];
                        crate_source_path(module) == crate_root
                            && module.len() >= qualifier.len()
                            && module[module.len() - qualifier.len()..] == *qualifier
                    });
                    let file = matches.next()?;
                    matches.next().is_none().then_some(file)
                });
                if let Some(file) = resolved {
                    prefixes.entry((file, handler)).or_default().push(prefix);
                }
            }
            scope_inlines.push(inline_routes);
        }

        let mut seen: HashSet<(String, String, String, usize, String)> = HashSet::new();
        let mut emit = |method: String, raw_path: String, rel: &str, line: usize, handler: String| {
            let norm = norm_rust_route(&raw_path);
            let key = (method.clone(), norm.clone(), rel.to_string(), line, handler.clone());
            if !seen.insert(key) {
                return;
            }
            let mut route = RouteDef::new(method, raw_path, norm, rel, line);
            route.service = route_service_for(rel, config);
            route.handler = handler;
            facts.routes.push(route);
        };

        for (file, ((rel, rs), scope_inline)) in candidates.iter().zip(scope_inlines).enumerate() {
            for (method, raw_path, handler, line) in &attr_routes[file] {
                if let Some(mounts) = prefixes.get(&(file, handler.as_str())) {
                    for prefix in mounts {
                        emit(method.clone(), join_route_paths(prefix, raw_path), rel, *line, handler.clone());
                    }
                } else {
                    emit(method.clone(), raw_path.clone(), rel, *line, handler.clone());
                }
            }

            let scope_lines: HashSet<usize> = scope_inline.iter().map(|&(_, _, _, l)| l).collect();
            for (method, full_path, handler, line) in scope_inline {
                emit(method, full_path, rel, line, handler);
            }

            let local_routers = collect_local_routers(rs);
            let mut consumed_ranges: Vec<(usize, usize)> = Vec::new();
            let mut nested_vars: HashSet<String> = HashSet::new();
            let n = rs.tokens.len();
            let mut i = 0usize;
            while i < n {
                if rs.text(i) == "."
                    && i + 2 < n
                    && rs.text(i + 1) == "nest"
                    && rs.text(i + 2) == "("
                    && let Some(&call_close) = rs.closes.get(&(i + 2))
                {
                    let args = rs.parts(i + 2);
                    if args.len() >= 2
                        && let Some(prefix) = rs.string(args[0].0, args[0].1)
                    {
                        let (a_start, a_end) = args[1];
                        let inline = extract_routes_in_range(rs, a_start, a_end);
                        if !inline.is_empty() {
                            consumed_ranges.push((a_start, a_end));
                            for (method, sub_path, handler, line) in inline {
                                emit(method, join_route_paths(&prefix, &sub_path), rel, line, handler);
                            }
                        } else {
                            let var = extract_handler_name(rs, a_start, a_end);
                            if let Some(sub_routes) = local_routers.get(&var) {
                                nested_vars.insert(var);
                                for (method, sub_path, handler, line) in sub_routes {
                                    emit(
                                        method.clone(),
                                        join_route_paths(&prefix, sub_path),
                                        rel,
                                        *line,
                                        handler.clone(),
                                    );
                                }
                            }
                        }
                    }
                    i = call_close + 1;
                    continue;
                }
                i += 1;
            }

            let nested_lines: HashSet<usize> = nested_vars
                .iter()
                .filter_map(|v| local_routers.get(v))
                .flat_map(|routes| routes.iter().map(|&(_, _, _, l)| l))
                .collect();

            i = 0;
            while i < n {
                if rs.text(i) == "."
                    && i + 2 < n
                    && rs.text(i + 1) == "route"
                    && rs.text(i + 2) == "("
                    && let Some(&call_close) = rs.closes.get(&(i + 2))
                {
                    let line = rs.line(i + 1);
                    let in_consumed = consumed_ranges.iter().any(|&(lo, hi)| lo <= i && i < hi);
                    if !in_consumed && !scope_lines.contains(&line) && !nested_lines.contains(&line) {
                        let args = rs.parts(i + 2);
                        if args.len() >= 2
                            && let Some(raw_path) = rs.string(args[0].0, args[0].1)
                        {
                            for (method, handler) in extract_axum_method_router(rs, args[1].0, args[1].1) {
                                emit(method, raw_path.clone(), rel, line, handler);
                            }
                        }
                    }
                    i = call_close + 1;
                    continue;
                }
                i += 1;
            }
        }

        facts
    }
}
