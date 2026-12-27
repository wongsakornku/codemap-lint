//! Django URL patterns and Django Ninja route adapter.

use regex::Regex;
use rustpython_parser::ast::{Expr, Operator, Stmt};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::common::{build_module_map, join_route_path, normalize_api_path, route_service_for};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::py_ast::{
    call_name, call_owner, const_str, constructor_receivers, ident, iter_func_defs, walk_calls,
};

const NINJA_VERBS: &[&str] = &["get", "post", "put", "delete", "patch", "head", "options"];

fn ninja_dec_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)@\s*[\w.]+\.(?:get|post|put|delete|patch|head|options)\s*\(").unwrap()
    })
}

fn has_django_marker(txt: &str) -> bool {
    txt.contains("from django")
        || txt.contains("import django")
        || txt.contains("from ninja")
        || txt.contains("import ninja")
        || txt.contains("from rest_framework")
}

fn extract_view_name(expr: &Expr) -> String {
    match expr {
        Expr::Name(n) => ident(&n.id).to_string(),
        Expr::Attribute(a) => format!("{}.{}", extract_view_name(&a.value), ident(&a.attr)),
        Expr::Call(c) => {
            let name = extract_view_name(&c.func);
            name.strip_suffix(".as_view").unwrap_or(&name).to_string()
        }
        _ => String::new(),
    }
}

fn clean_django_regex(raw: &str) -> String {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix('^') {
        s = rest;
    }
    if let Some(rest) = s.strip_suffix('$') {
        s = rest;
    }
    // Convert (?P<name>...) -> {name}
    static NAMED_RE: OnceLock<Regex> = OnceLock::new();
    let named_re = NAMED_RE.get_or_init(|| Regex::new(r"\(\?P<([A-Za-z_]\w*)>[^)]*\)").unwrap());
    named_re.replace_all(s, "{$1}").into_owned()
}

fn extract_include_module(expr: &Expr) -> Option<String> {
    let Expr::Call(call) = expr else { return None };
    if call_name(&call.func) != "include" {
        return None;
    }
    call.args.first().and_then(const_str).map(|s| s.to_string())
}

fn collect_pattern_expr(
    expr: &Expr,
    out_routes: &mut Vec<(String, String, usize)>,
    out_includes: &mut Vec<(String, String, usize)>,
    line_of: &dyn Fn(rustpython_parser::text_size::TextRange) -> usize,
) {
    match expr {
        Expr::List(list) => {
            for elt in &list.elts {
                let Expr::Call(call) = elt else { continue };
                let cname = call_name(&call.func);
                if cname != "path" && cname != "re_path" && cname != "url" {
                    continue;
                }
                let Some(raw_path) = call.args.first().and_then(const_str) else { continue };
                let cleaned = if cname == "path" {
                    raw_path.to_string()
                } else {
                    clean_django_regex(raw_path)
                };
                let line = line_of(call.range);
                if let Some(arg1) = call.args.get(1) {
                    if let Some(mod_name) = extract_include_module(arg1) {
                        out_includes.push((cleaned, mod_name, line));
                    } else {
                        out_routes.push((cleaned, extract_view_name(arg1), line));
                    }
                }
            }
        }
        Expr::BinOp(binop) if matches!(binop.op, Operator::Add) => {
            collect_pattern_expr(&binop.left, out_routes, out_includes, line_of);
            collect_pattern_expr(&binop.right, out_routes, out_includes, line_of);
        }
        _ => {}
    }
}

fn collect_urlpatterns_entries(
    suite: &[Stmt],
    out_routes: &mut Vec<(String, String, usize)>,
    out_includes: &mut Vec<(String, String, usize)>,
    line_of: &dyn Fn(rustpython_parser::text_size::TextRange) -> usize,
) {
    for stmt in suite {
        match stmt {
            Stmt::Assign(assign) => {
                let is_urlpatterns = assign
                    .targets
                    .iter()
                    .any(|t| matches!(t, Expr::Name(n) if ident(&n.id) == "urlpatterns"));
                if is_urlpatterns {
                    collect_pattern_expr(&assign.value, out_routes, out_includes, line_of);
                }
            }
            Stmt::AugAssign(aug)
                if matches!(aug.op, Operator::Add)
                    && matches!(aug.target.as_ref(), Expr::Name(n) if ident(&n.id) == "urlpatterns") =>
            {
                collect_pattern_expr(&aug.value, out_routes, out_includes, line_of);
            }
            _ => {}
        }
    }
}

fn resolve_include_prefixes(
    rel: &str,
    parent_includes: &HashMap<String, Vec<(String, String)>>,
    visited: &mut HashSet<String>,
) -> Vec<String> {
    let Some(parents) = parent_includes.get(rel) else {
        return vec![String::new()];
    };
    if !visited.insert(rel.to_string()) {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    for (parent_rel, pref) in parents {
        let ancestor_prefixes = resolve_include_prefixes(parent_rel, parent_includes, visited);
        for anc in ancestor_prefixes {
            out.push(join_route_path(&anc, pref));
        }
    }
    visited.remove(rel);
    if out.is_empty() {
        vec![String::new()]
    } else {
        out
    }
}

fn collect_py_imports(suite: &[Stmt]) -> HashMap<String, (String, String)> {
    // local alias -> (module_name, original_name)
    let mut imports = HashMap::new();
    for stmt in suite {
        match stmt {
            Stmt::Import(imp) => {
                for alias in &imp.names {
                    let mod_name = ident(&alias.name).to_string();
                    let local = alias
                        .asname
                        .as_ref()
                        .map(|a| ident(a).to_string())
                        .unwrap_or_else(|| mod_name.split('.').next().unwrap_or(&mod_name).to_string());
                    imports.insert(local, (mod_name, String::new()));
                }
            }
            Stmt::ImportFrom(imp) => {
                let base_mod = imp.module.as_ref().map(|m| ident(m).to_string()).unwrap_or_default();
                for alias in &imp.names {
                    let orig = ident(&alias.name).to_string();
                    let local = alias
                        .asname
                        .as_ref()
                        .map(|a| ident(a).to_string())
                        .unwrap_or_else(|| orig.clone());
                    let full_mod = if base_mod.is_empty() {
                        orig.clone()
                    } else {
                        format!("{base_mod}.{orig}")
                    };
                    imports.insert(local, (full_mod, orig));
                }
            }
            _ => {}
        }
    }
    imports
}

pub struct DjangoAdapter;

impl DjangoAdapter {
    pub fn name(&self) -> &'static str {
        "django"
    }

    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        cache.prepare_texts(&files.py_files);
        files
            .py_files
            .iter()
            .any(|fp| has_django_marker(cache.text_ref(fp)))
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
        let module_to_rel = build_module_map(&files.py_files, root);

        // 1. Django urlpatterns + include() prefix resolution
        let url_files: Vec<String> = files
            .py_files
            .iter()
            .filter(|fp| cache.text_ref(fp).contains("urlpatterns"))
            .cloned()
            .collect();
        if !url_files.is_empty() {
            cache.prepare_py_ast(&url_files);
            let mut file_routes: HashMap<String, Vec<(String, String, usize)>> = HashMap::new();
            let mut parent_includes: HashMap<String, Vec<(String, String)>> = HashMap::new();

            for fp in &url_files {
                let rel = rel_path(fp, root);
                let Some(module) = cache.parse_ast(fp) else { continue };
                let mut routes = Vec::new();
                let mut includes = Vec::new();
                collect_urlpatterns_entries(&module.suite, &mut routes, &mut includes, &|r| module.line_of(r));
                for (pref, mod_name, _) in includes {
                    if let Some(target_rel) = module_to_rel.get(&mod_name) {
                        parent_includes
                            .entry(target_rel.clone())
                            .or_default()
                            .push((rel.clone(), pref));
                    }
                }
                if !routes.is_empty() {
                    file_routes.insert(rel, routes);
                }
            }

            for (rel, routes) in file_routes {
                let svc = route_service_for(&rel, config);
                let mut visited = HashSet::new();
                let prefixes = resolve_include_prefixes(&rel, &parent_includes, &mut visited);
                for pref in prefixes {
                    for (raw_path, handler, line) in &routes {
                        let full = join_route_path(&pref, raw_path);
                        let full = if full.starts_with('/') { full } else { format!("/{full}") };
                        let mut route = RouteDef::new(
                            "ANY",
                            full.clone(),
                            normalize_api_path(&full),
                            rel.clone(),
                            *line,
                        );
                        route.service = svc.clone();
                        route.handler = handler.clone();
                        facts.routes.push(route);
                    }
                }
            }
        }

        // 2. Django Ninja (@api.get / @router.post + add_router)
        let ninja_files: Vec<String> = files
            .py_files
            .iter()
            .filter(|fp| {
                let txt = cache.text_ref(fp);
                (txt.contains("NinjaAPI") || txt.contains("add_router") || txt.contains("from ninja"))
                    || (ninja_dec_re().is_match(txt)
                        && !txt.contains("APIRouter")
                        && !txt.contains("FastAPI")
                        && !txt.contains("Flask")
                        && !txt.contains("Blueprint"))
            })
            .cloned()
            .collect();
        if !ninja_files.is_empty()
            && files.py_files.iter().any(|fp| {
                let txt = cache.text_ref(fp);
                txt.contains("from ninja") || txt.contains("import ninja") || txt.contains("NinjaAPI")
            })
        {
            cache.prepare_py_ast(&ninja_files);
            let mut scoped_prefixes: HashMap<(String, String), Vec<String>> = HashMap::new();
            let mut fallback_prefixes: HashMap<String, Vec<String>> = HashMap::new();
            for fp in &ninja_files {
                let caller_rel = rel_path(fp, root);
                let Some(module) = cache.parse_ast(fp) else { continue };
                let imports = collect_py_imports(&module.suite);
                let mut calls = Vec::new();
                walk_calls(&module.suite, &mut calls);
                for call in calls {
                    if call_name(&call.func) == "add_router" && call.args.len() >= 2
                        && let Some(pref) = const_str(&call.args[0]) {
                            let target = extract_view_name(&call.args[1]);
                            let var_name = target.rsplit('.').next().unwrap_or(&target).to_string();
                            let resolved_rel = if let Some((head, _)) = target.split_once('.') {
                                imports
                                    .get(head)
                                    .and_then(|(m, _)| module_to_rel.get(m))
                                    .or_else(|| module_to_rel.get(head))
                                    .cloned()
                            } else if let Some((full_mod, orig)) = imports.get(&target) {
                                let parent_mod = full_mod.rsplit_once('.').map(|(p, _)| p).unwrap_or(full_mod);
                                module_to_rel
                                    .get(parent_mod)
                                    .or_else(|| module_to_rel.get(orig))
                                    .cloned()
                            } else {
                                Some(caller_rel.clone())
                            };
                            if let Some(target_rel) = resolved_rel {
                                scoped_prefixes
                                    .entry((target_rel, var_name.clone()))
                                    .or_default()
                                    .push(pref.to_string());
                            } else {
                                fallback_prefixes
                                    .entry(var_name)
                                    .or_default()
                                    .push(pref.to_string());
                            }
                        }
                }
            }
            for fp in &ninja_files {
                let rel = rel_path(fp, root);
                let svc = route_service_for(&rel, config);
                let Some(module) = cache.parse_ast(fp) else { continue };
                let fastapi_owners = constructor_receivers(&module.suite, &["FastAPI", "APIRouter", "Flask", "Blueprint"]);
                let ninja_owners = constructor_receivers(&module.suite, &["NinjaAPI", "Router"]);
                for stmt in iter_func_defs(&module.suite) {
                    let (name, lineno, decorators) = match stmt {
                        Stmt::FunctionDef(f) => (ident(&f.name).to_string(), module.line_of(f.range), f.decorator_list.as_slice()),
                        Stmt::AsyncFunctionDef(f) => (ident(&f.name).to_string(), module.line_of(f.range), f.decorator_list.as_slice()),
                        _ => continue,
                    };
                    for dec in decorators {
                        let Expr::Call(call) = dec else { continue };
                        if !matches!(call.func.as_ref(), Expr::Attribute(_)) {
                            continue;
                        }
                        let attr = call_name(&call.func).to_ascii_lowercase();
                        if !NINJA_VERBS.contains(&attr.as_str()) {
                            continue;
                        }
                        let owner = call_owner(&call.func).to_string();
                        if fastapi_owners.contains(&owner) {
                            continue;
                        }
                        let Some(raw_path) = call.args.first().and_then(const_str) else { continue };
                        let is_ninja_owner = ninja_owners.contains(&owner)
                            || scoped_prefixes.contains_key(&(rel.clone(), owner.clone()));
                        if !is_ninja_owner && !raw_path.starts_with('/') {
                            continue;
                        }
                        let prefixes = scoped_prefixes
                            .get(&(rel.clone(), owner.clone()))
                            .or_else(|| is_ninja_owner.then(|| fallback_prefixes.get(&owner)).flatten())
                            .cloned()
                            .unwrap_or_else(|| vec![String::new()]);
                        for pref in prefixes {
                            let full = join_route_path(&pref, raw_path);
                            let full = if full.starts_with('/') { full } else { format!("/{full}") };
                            let mut route = RouteDef::new(
                                attr.to_ascii_uppercase(),
                                full.clone(),
                                normalize_api_path(&full),
                                rel.clone(),
                                module.line_of(call.range),
                            );
                            route.service = svc.clone();
                            route.handler = name.clone();
                            route.handler_line = lineno;
                            facts.routes.push(route);
                        }
                    }
                }
            }
        }

        facts
    }
}
