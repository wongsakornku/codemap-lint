use regex::Regex;
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use rustpython_parser::ast::{Expr, Stmt};

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::common::{build_module_map, join_route_path, normalize_api_path, route_service_for};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::py_ast::{
    call_name, call_owner, collect_py_imports, const_str, constructor_receivers, ident, iter_func_defs, kw_str, methods_kw,
    stmt_range, visit_nested_func_defs, walk_calls,
};

const FLASK_VERBS: &[&str] = &["get", "post", "put", "delete", "patch"];

fn flask_dec_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)@\s*[\w.]+\.(?:route|get|post|put|delete|patch)\s*\(").unwrap())
}

pub fn flask_route_label_from_decorators(decorators: &[Expr]) -> String {
    for dec in decorators {
        if let Expr::Call(call) = dec
            && let Expr::Attribute(attr) = call.func.as_ref() {
                let verb = ident(&attr.attr).to_ascii_lowercase();
                let path = call.args.first().and_then(const_str).or_else(|| kw_str(call, "rule"));
                if verb == "route"
                    && let Some(p) = path {
                        return format!("{} {p}", methods_kw(call, "GET"));
                    }
                if FLASK_VERBS.contains(&verb.as_str())
                    && let Some(p) = path {
                        return format!("{} {p}", verb.to_ascii_uppercase());
                    }
            }
    }
    String::new()
}

pub struct FlaskAdapter;

impl FlaskAdapter {
    pub fn name(&self) -> &'static str { "flask" }

    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        cache.prepare_texts(&files.py_files);
        files.py_files.iter().any(|fp| {
            let txt = cache.text_ref(fp);
            txt.contains("Flask(") || txt.contains("Blueprint(") || txt.contains("from flask") || txt.contains("import flask")
        })
    }

    pub fn extract_facts(&self, files: &DiscoveredFiles, root: &Path, cache: &mut FileCache, config: &ProjectConfig) -> LayerFacts {
        let mut facts = LayerFacts::default();
        if !self.detect(files, cache) {
            return facts;
        }
        cache.prepare_texts(&files.py_files);
        let mut file_bps: HashMap<String, HashMap<String, String>> = HashMap::new();
        let module_to_rel = build_module_map(&files.py_files, root);

        let bp_files: Vec<String> = files
            .py_files
            .iter()
            .filter(|fp| cache.text_ref(fp).contains("Blueprint"))
            .cloned()
            .collect();
        cache.prepare_py_ast(&bp_files);
        for fp in &bp_files {
            let rel = rel_path(fp, root);
            let Some(module) = cache.parse_ast(fp) else { continue };
            let mut bps = HashMap::new();
            for stmt in &module.suite {
                let Stmt::Assign(a) = stmt else { continue };
                if let Expr::Call(call) = a.value.as_ref()
                    && call_name(&call.func) == "Blueprint" {
                        let pref = kw_str(call, "url_prefix").unwrap_or("").trim_end_matches('/').to_string();
                        for t in &a.targets {
                            if let Expr::Name(n) = t {
                                bps.insert(ident(&n.id).to_string(), pref.clone());
                            }
                        }
                    }
            }
            if !bps.is_empty() {
                file_bps.insert(rel, bps);
            }
        }

        let mut reg_prefixes: HashMap<(String, String), Vec<String>> = HashMap::new();
        let reg_files: Vec<String> = files
            .py_files
            .iter()
            .filter(|fp| cache.text_ref(fp).contains("register_blueprint"))
            .cloned()
            .collect();
        cache.prepare_py_ast(&reg_files);
        for fp in &reg_files {
            let rel = rel_path(fp, root);
            let Some(module) = cache.parse_ast(fp) else { continue };
            let (imports, mod_aliases) = collect_py_imports(&module.suite, &rel, &module_to_rel);
            let mut scopes = Vec::new();
            visit_nested_func_defs(&module.suite, &mut |stmt, _| {
                let body = match stmt {
                    Stmt::FunctionDef(f) => f.body.as_slice(),
                    Stmt::AsyncFunctionDef(f) => f.body.as_slice(),
                    _ => return,
                };
                let (local_imports, local_aliases) = collect_py_imports(body, &rel, &module_to_rel);
                if !local_imports.is_empty() || !local_aliases.is_empty() {
                    scopes.push((stmt_range(stmt), local_imports, local_aliases));
                }
            });
            let mut calls = Vec::new();
            walk_calls(&module.suite, &mut calls);
            for call in calls {
                if call_name(&call.func) != "register_blueprint" || call.args.is_empty() {
                    continue;
                }
                let Some(reg_pref) = kw_str(call, "url_prefix") else { continue };
                let reg_pref = reg_pref.trim_end_matches('/').to_string();
                match &call.args[0] {
                    Expr::Name(n) => {
                        let name = ident(&n.id);
                        let resolved = scopes
                            .iter()
                            .rev()
                            .filter(|(range, _, _)| range.contains(call.range.start()))
                            .find_map(|(_, li, _)| li.get(name))
                            .or_else(|| imports.get(name));
                        if let Some((trel, rsym)) = resolved {
                            reg_prefixes.entry((trel.clone(), rsym.clone())).or_default().push(reg_pref);
                        } else if file_bps.get(&rel).is_some_and(|b| b.contains_key(name)) {
                            reg_prefixes.entry((rel.clone(), name.to_string())).or_default().push(reg_pref);
                        }
                    }
                    Expr::Attribute(a) => {
                        if let Expr::Name(n) = a.value.as_ref() {
                            let name = ident(&n.id);
                            let resolved = scopes
                                .iter()
                                .rev()
                                .filter(|(range, _, _)| range.contains(call.range.start()))
                                .find_map(|(_, _, lm)| lm.get(name))
                                .or_else(|| mod_aliases.get(name));
                            if let Some(trel) = resolved {
                                reg_prefixes.entry((trel.clone(), ident(&a.attr).to_string())).or_default().push(reg_pref);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        let route_files: Vec<String> = files
            .py_files
            .iter()
            .filter(|fp| {
                let txt = cache.text_ref(fp);
                if (txt.contains("APIRouter") || txt.contains("FastAPI")) && !txt.contains("Blueprint") && !txt.contains("Flask") {
                    false
                } else {
                    flask_dec_re().is_match(txt)
                }
            })
            .cloned()
            .collect();
        cache.prepare_py_ast(&route_files);
        for fp in &route_files {
            let rel = rel_path(fp, root);
            let svc = route_service_for(&rel, config);
            let Some(module) = cache.parse_ast(fp) else { continue };
            let bps = file_bps.get(&rel).cloned().unwrap_or_default();
            let (imports, _) = collect_py_imports(&module.suite, &rel, &module_to_rel);
            let fastapi_owners = constructor_receivers(&module.suite, &["FastAPI", "APIRouter"]);
            let flask_owners = constructor_receivers(&module.suite, &["Flask", "Blueprint"]);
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
                    if attr != "route" && !FLASK_VERBS.contains(&attr.as_str()) {
                        continue;
                    }
                    let raw_path = call.args.first().and_then(const_str).or_else(|| kw_str(call, "rule"));
                    let Some(raw_path) = raw_path else { continue };
                    let method = if attr == "route" { methods_kw(call, "GET") } else { attr.to_ascii_uppercase() };
                    let owner = call_owner(&call.func).to_string();
                    if fastapi_owners.contains(&owner) {
                        continue;
                    }
                    let (bp_rel, bp_sym) = if bps.contains_key(&owner) {
                        (rel.as_str(), owner.as_str())
                    } else if let Some((trel, rsym)) = imports.get(&owner) {
                        (trel.as_str(), rsym.as_str())
                    } else {
                        ("", "")
                    };
                    let is_known_bp = !bp_rel.is_empty()
                        && file_bps.get(bp_rel).and_then(|b| b.get(bp_sym)).is_some();
                    if !is_known_bp && !flask_owners.contains(&owner) && !raw_path.starts_with('/') {
                        continue;
                    }
                    let prefixes = if is_known_bp
                        && let Some(bp_pref) = file_bps.get(bp_rel).and_then(|b| b.get(bp_sym))
                    {
                        reg_prefixes
                            .get(&(bp_rel.to_string(), bp_sym.to_string()))
                            .cloned()
                            .unwrap_or_else(|| vec![bp_pref.clone()])
                    } else {
                        vec![String::new()]
                    };
                    for pref in prefixes {
                        let full_path = join_route_path(&pref, raw_path);
                        let mut route = RouteDef::new(method.clone(), full_path.clone(), normalize_api_path(&full_path), rel.clone(), module.line_of(call.range));
                        route.service = svc.clone();
                        route.handler = name.clone();
                        route.handler_line = lineno;
                        facts.routes.push(route);
                    }
                }
            }
        }
        facts
    }
}
