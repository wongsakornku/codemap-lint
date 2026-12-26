use regex::Regex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, OnceLock};

use rustpython_parser::ast::{Arguments, Expr, ExprCall, Ranged, Stmt, StmtClassDef, text_size::TextSize};

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::common::{build_module_map, join_route_path, join_url_prefix, normalize_api_path, route_service_for};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::py_ast::{
    call_name, call_owner, collect_py_imports, const_str, constructor_bindings, constructor_receivers,
    ident, kw_str, methods_kw, visit_nested_func_defs, PyModule,
};

const FASTAPI_VERBS: &[&str] = &["get", "post", "put", "delete", "patch", "websocket", "options", "head"];

type Owner = (String, String);

fn keyword<'a>(call: &'a ExprCall, name: &str) -> Option<&'a Expr> {
    call.keywords.iter().find(|kw| kw.arg.as_ref().is_some_and(|arg| ident(arg) == name))
        .map(|kw| &kw.value)
}

fn assignment<'a>(body: &'a [Stmt], name: &str) -> Option<&'a Expr> {
    body.iter().rev().find_map(|stmt| {
        let (targets, value) = match stmt {
            Stmt::Assign(stmt) => (stmt.targets.as_slice(), Some(stmt.value.as_ref())),
            Stmt::AnnAssign(stmt) => (std::slice::from_ref(stmt.target.as_ref()), stmt.value.as_deref()),
            _ => return None,
        };
        targets.iter().any(|target| matches!(target, Expr::Name(n) if ident(&n.id) == name))
            .then_some(value).flatten()
    })
}

fn function_parts(stmt: &Stmt) -> Option<(&str, &Arguments, &[Stmt], Option<&Expr>)> {
    match stmt {
        Stmt::FunctionDef(f) => Some((ident(&f.name), &f.args, &f.body, f.returns.as_deref())),
        Stmt::AsyncFunctionDef(f) => Some((ident(&f.name), &f.args, &f.body, f.returns.as_deref())),
        _ => None,
    }
}

enum StaticDefault {
    String(String),
    Class(String, Box<StmtClassDef>),
    Provider(String, Box<Expr>),
}

/// Evaluate literal source defaults without importing modules or running application code.
struct PrefixDefaults<'a> {
    paths: HashMap<String, &'a str>,
    imports: &'a HashMap<String, String>,
    modules: HashMap<String, Arc<PyModule>>,
}

impl PrefixDefaults<'_> {
    fn module(&mut self, cache: &mut FileCache, rel: &str) -> Option<Arc<PyModule>> {
        if let Some(module) = self.modules.get(rel) {
            return Some(module.clone());
        }
        let module = cache.parse_ast(self.paths.get(rel)?)?;
        self.modules.insert(rel.into(), module.clone());
        Some(module)
    }

    fn member(&mut self, cache: &mut FileCache, rel: &str, name: &str, depth: usize) -> Option<StaticDefault> {
        if depth == 0 { return None; }
        let module = self.module(cache, rel)?;
        let suite = &module.suite;
        if let Some(expr) = assignment(suite, name) {
            return self.value(cache, rel, &[], expr, depth - 1);
        }
        for stmt in suite {
            if let Stmt::ClassDef(class) = stmt
                && ident(&class.name) == name
            {
                return Some(StaticDefault::Class(rel.into(), Box::new(class.clone())));
            }
            if let Some((symbol, _, _, Some(returns))) = function_parts(stmt)
                && symbol == name
            {
                return Some(StaticDefault::Provider(rel.into(), Box::new(returns.clone())));
            }
        }
        let (imports, _) = collect_py_imports(suite, rel, self.imports);
        let (target, symbol) = imports.get(name)?;
        self.member(cache, target, symbol, depth - 1)
    }

    fn value(
        &mut self, cache: &mut FileCache, rel: &str, local: &[Stmt], expr: &Expr, depth: usize,
    ) -> Option<StaticDefault> {
        if depth == 0 { return None; }
        if let Some(value) = const_str(expr) {
            return Some(StaticDefault::String(value.into()));
        }
        match expr {
            Expr::Name(name) => {
                let name = ident(&name.id);
                if let Some(value) = assignment(local, name) {
                    return self.value(cache, rel, local, value, depth - 1);
                }
                self.member(cache, rel, name, depth - 1)
            }
            Expr::Attribute(attr) => {
                let name = ident(&attr.attr);
                if let Expr::Name(owner) = attr.value.as_ref() {
                    let owner = ident(&owner.id);
                    if assignment(local, owner).is_none() {
                        let module = self.module(cache, rel)?;
                        let (_, aliases) = collect_py_imports(&module.suite, rel, self.imports);
                        if let Some(target) = aliases.get(owner) {
                            return self.member(cache, target, name, depth - 1);
                        }
                    }
                }
                let StaticDefault::Class(file, class) = self.value(cache, rel, local, &attr.value, depth - 1)? else {
                    return None;
                };
                self.field(cache, &file, &class, name, depth - 1)
            }
            Expr::Call(call) if call.args.is_empty() && call.keywords.is_empty() => {
                match self.value(cache, rel, local, &call.func, depth - 1)? {
                    value @ StaticDefault::Class(_, _) => Some(value),
                    // A settings provider may select a subclass at runtime.
                    StaticDefault::Provider(file, returns) => self.value(cache, &file, &[], &returns, depth - 1),
                    StaticDefault::String(_) => None,
                }
            }
            _ => None,
        }
    }

    fn field(&mut self, cache: &mut FileCache, rel: &str, class: &StmtClassDef, name: &str, depth: usize) -> Option<StaticDefault> {
        if depth == 0 { return None; }
        if let Some(value) = assignment(&class.body, name) {
            return self.value(cache, rel, &class.body, value, depth - 1);
        }
        for base in &class.bases {
            if let Some(StaticDefault::Class(file, class)) = self.value(cache, rel, &[], base, depth - 1)
                && let Some(value) = self.field(cache, &file, &class, name, depth - 1)
            {
                return Some(value);
            }
        }
        None
    }

    fn prefix(&mut self, cache: &mut FileCache, rel: &str, local: &[Stmt], expr: Option<&Expr>) -> String {
        match expr.and_then(|expr| self.value(cache, rel, local, expr, 32)) {
            Some(StaticDefault::String(value)) => value.trim_end_matches('/').into(),
            _ => String::new(),
        }
    }
}

struct Factory {
    constructor: TextSize,
    prefix_param: Option<String>,
    prefix_position: Option<usize>,
    default_prefix: String,
}

fn fastapi_dec_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)@\s*[\w.]+\.(?:get|post|put|delete|patch|websocket|options|head|api_route)\s*\(").unwrap())
}
fn add_route_lit() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"add_api_route\(\s*["']([^"']+)["'](.*)"#).unwrap())
}
fn add_route_loop() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"^\s*for\s+(\w+)\s+in\s+[\(\[](.*)[\)\]]\s*:"#).unwrap())
}

pub fn fastapi_route_label_from_decorators(decorators: &[Expr]) -> String {
    for dec in decorators {
        if let Expr::Call(call) = dec
            && let Expr::Attribute(attr) = call.func.as_ref() {
                let verb = ident(&attr.attr).to_ascii_lowercase();
                if FASTAPI_VERBS.contains(&verb.as_str())
                    && let Some(p) = call.args.first().and_then(const_str) {
                        return format!("{} {p}", verb.to_ascii_uppercase());
                    }
                if verb == "api_route"
                    && let Some(p) = call.args.first().and_then(const_str) {
                        return format!("{} {p}", methods_kw(call, "GET"));
                    }
            }
    }
    String::new()
}

fn methods_from_rest(rest: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    static INNER: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r#"methods\s*=\s*\[([^\]]*)\]"#).unwrap());
    if let Some(caps) = re.captures(rest) {
        let inner = INNER.get_or_init(|| Regex::new(r#"["'](\w+)["']"#).unwrap());
        let ms: Vec<String> = inner.captures_iter(&caps[1]).map(|c| c[1].to_ascii_uppercase()).collect();
        if !ms.is_empty() {
            return ms.join(",");
        }
    }
    "GET".into()
}

fn scan_add_api_routes(fp: &str, rel: &str, service: &str, cache: &mut FileCache) -> Vec<RouteDef> {
    static PATHS_RE: OnceLock<Regex> = OnceLock::new();
    let paths_re = PATHS_RE.get_or_init(|| Regex::new(r#"["'](/[^"']*)["']"#).unwrap());
    let mut out = Vec::new();
    let lines = cache.shared_lines(fp);
    for (i, line) in lines.iter().enumerate() {
        if let Some(caps) = add_route_lit().captures(line) {
            let path = caps[1].to_string();
            let mut route = RouteDef::new(methods_from_rest(&caps[2]), path.clone(), normalize_api_path(&path), rel, i + 1);
            route.service = service.to_string();
            out.push(route);
            continue;
        }
        let Some(lm) = add_route_loop().captures(line) else { continue };
        let var = lm[1].to_string();
        let paths: Vec<String> = paths_re.captures_iter(&lm[2]).map(|c| c[1].to_string()).collect();
        let mut matched_loop = false;
        for j in (i + 1)..lines.len().min(i + 4) {
            let line_j = &lines[j];
            let mut search_from = 0usize;
            while let Some(rel_pos) = line_j[search_from..].find("add_api_route(") {
                let pos = search_from + rel_pos;
                search_from = pos + "add_api_route(".len();
                let prev_ch = line_j[..pos].chars().next_back();
                if prev_ch.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let after_paren = line_j[search_from..].trim_start();
                if let Some(rest) = after_paren.strip_prefix(var.as_str())
                    && !rest.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_')
                {
                    let ms = methods_from_rest(rest);
                    for pth in &paths {
                        let mut route = RouteDef::new(ms.clone(), pth.clone(), normalize_api_path(pth), rel, j + 1);
                        route.service = service.to_string();
                        out.push(route);
                    }
                    matched_loop = true;
                    break;
                }
            }
            if matched_loop {
                break;
            }
        }
    }
    out
}

pub struct FastAPIAdapter;

impl FastAPIAdapter {
    pub fn name(&self) -> &'static str { "fastapi" }

    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        cache.prepare_texts(&files.py_files);
        files.py_files.iter().any(|fp| {
            let txt = cache.text_ref(fp);
            txt.contains("FastAPI") || txt.contains("APIRouter") || txt.contains("add_api_route")
        })
    }

    pub fn extract_facts(&self, files: &DiscoveredFiles, root: &Path, cache: &mut FileCache, config: &ProjectConfig) -> LayerFacts {
        let mut facts = LayerFacts::default();
        if !self.detect(files, cache) {
            return facts;
        }
        cache.prepare_texts(&files.py_files);
        let mut file_routers: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut flat_routers: HashMap<(String, String), String> = HashMap::new();
        let mut module_to_rel = build_module_map(&files.py_files, root);
        let mut suffixes = HashMap::<String, HashSet<String>>::new();
        for (module, rel) in &module_to_rel {
            for (index, _) in module.match_indices('.') {
                let suffix = &module[index + 1..];
                if suffix.contains('.') {
                    suffixes.entry(suffix.into()).or_default().insert(rel.clone());
                }
            }
        }
        for (suffix, paths) in suffixes {
            if paths.len() == 1 {
                module_to_rel.entry(suffix).or_insert_with(|| paths.into_iter().next().unwrap());
            }
        }
        let mut defaults = PrefixDefaults {
            paths: files.py_files.iter().map(|fp| (rel_path(fp, root), fp.as_str())).collect(),
            imports: &module_to_rel,
            modules: HashMap::new(),
        };
        let mut factories = HashMap::<Owner, Factory>::new();

        let router_files: Vec<String> = files
            .py_files
            .iter()
            .filter(|fp| cache.text_ref(fp).contains("APIRouter"))
            .cloned()
            .collect();
        cache.prepare_py_ast(&router_files);
        for fp in &router_files {
            let rel = rel_path(fp, root);
            let Some(module) = cache.parse_ast(fp) else { continue };
            let mut routers = HashMap::new();
            for (name, call) in constructor_bindings(&module.suite) {
                if call_name(&call.func) == "APIRouter" {
                    let prefix = defaults.prefix(cache, &rel, &[], keyword(call, "prefix"));
                    routers.insert(name.to_string(), prefix.clone());
                    flat_routers.insert((rel.clone(), name.to_string()), prefix);
                }
            }
            if !routers.is_empty() {
                file_routers.insert(rel.clone(), routers);
            }
            for stmt in &module.suite {
                let Some((name, args, body, _)) = function_parts(stmt) else { continue };
                let returned: HashSet<_> = body.iter().filter_map(|stmt| match stmt {
                    Stmt::Return(ret) => match ret.value.as_deref() {
                        Some(Expr::Name(name)) => Some(ident(&name.id)),
                        _ => None,
                    },
                    _ => None,
                }).collect();
                if returned.len() != 1 { continue; }
                let receiver = returned.into_iter().next().unwrap();
                let Some((_, call)) = constructor_bindings(body).find(|(local, call)| {
                    *local == receiver && call_name(&call.func) == "APIRouter"
                }) else { continue };
                let expr = keyword(call, "prefix");
                let param = match expr {
                    Some(Expr::Name(name)) if assignment(body, ident(&name.id)).is_none() => Some(ident(&name.id)),
                    _ => None,
                };
                let positional = args.posonlyargs.iter().chain(&args.args);
                let position = positional.clone().position(|arg| Some(ident(&arg.def.arg)) == param);
                let arg = positional.chain(&args.kwonlyargs).find(|arg| Some(ident(&arg.def.arg)) == param);
                let default_prefix = if let Some(arg) = arg {
                    defaults.prefix(cache, &rel, &[], arg.default.as_deref())
                } else {
                    defaults.prefix(cache, &rel, body, expr)
                };
                factories.insert((rel.clone(), name.into()), Factory {
                    constructor: call.range.start(), prefix_param: arg.and(param.map(str::to_string)),
                    prefix_position: position, default_prefix,
                });
            }
        }

        let mut mounted_prefixes: HashMap<Owner, Vec<String>> = HashMap::new();
        let mut nested_edges: HashMap<Owner, Vec<(Owner, String)>> = HashMap::new();
        let mut child_nodes: HashSet<Owner> = HashSet::new();
        let include_files: Vec<String> = files
            .py_files
            .iter()
            .filter(|fp| cache.text_ref(fp).contains("include_router"))
            .cloned()
            .collect();
        cache.prepare_py_ast(&include_files);
        for fp in &include_files {
            let rel = rel_path(fp, root);
            let Some(module) = cache.parse_ast(fp) else { continue };
            let (imports, mod_aliases) = collect_py_imports(&module.suite, &rel, &module_to_rel);
            let mut calls = Vec::new();
            crate::parsers::py_ast::walk_calls(&module.suite, &mut calls);
            let mut scopes = Vec::new();
            visit_nested_func_defs(&module.suite, &mut |stmt, _| {
                if let Some((_, _, body, _)) = function_parts(stmt) {
                    scopes.push((stmt.range(), body));
                }
            });
            for call in calls {
                if call_name(&call.func) != "include_router" || call.args.is_empty() {
                    continue;
                }
                let local = scopes.iter().rev().find(|(range, _)| range.contains(call.range.start()))
                    .map_or(&[][..], |(_, body)| *body);
                let mut inc_pref = defaults.prefix(cache, &rel, local, keyword(call, "prefix"));
                let arg = &call.args[0];
                let reference = if let Expr::Call(call) = arg { call.func.as_ref() } else { arg };
                let mut target = None;
                if let Expr::Name(n) = reference {
                    let name = ident(&n.id);
                    target = Some(imports.get(name).cloned().unwrap_or_else(|| (rel.clone(), name.into())));
                } else if let Expr::Attribute(a) = reference
                    && let Expr::Name(n) = a.value.as_ref()
                    && let Some(trel) = mod_aliases.get(ident(&n.id))
                {
                    target = Some((trel.clone(), ident(&a.attr).to_string()));
                }
                let Some(mut target) = target else { continue };
                if let Expr::Call(factory_call) = arg {
                    let Some(factory) = factories.get(&target) else { continue };
                    let override_expr = factory.prefix_param.as_deref().and_then(|name| keyword(factory_call, name))
                        .or_else(|| factory.prefix_position.and_then(|index| factory_call.args.get(index)));
                    let prefix = override_expr.map_or_else(|| factory.default_prefix.clone(), |expr| {
                        defaults.prefix(cache, &rel, local, Some(expr))
                    });
                    inc_pref = join_url_prefix(&inc_pref, &prefix);
                    target.1 = format!("<factory:{}>", target.1);
                } else if target.0 == rel && !flat_routers.contains_key(&target) {
                    continue;
                }
                let owner_name = call_owner(&call.func).to_string();
                if !owner_name.is_empty() && assignment(local, &owner_name).is_none()
                    && flat_routers.contains_key(&(rel.clone(), owner_name.clone()))
                {
                    nested_edges.entry((rel.clone(), owner_name)).or_default().push((target.clone(), inc_pref));
                    child_nodes.insert(target);
                } else {
                    mounted_prefixes.entry(target).or_default().push(inc_pref);
                }
            }
        }

        if !nested_edges.is_empty() {
            let mut queue = VecDeque::new();
            let mut seen_states = HashSet::new();
            for (rkey, mps) in &mounted_prefixes {
                if nested_edges.contains_key(rkey) {
                    let r_pref = flat_routers.get(rkey).cloned().unwrap_or_default();
                    for mp in mps {
                        let eff = join_url_prefix(mp, &r_pref);
                        if seen_states.insert((rkey.clone(), eff.clone())) {
                            queue.push_back((rkey.clone(), eff, HashSet::from([rkey.clone()])));
                        }
                    }
                }
            }
            for rkey in nested_edges.keys() {
                if !child_nodes.contains(rkey) && !mounted_prefixes.contains_key(rkey) {
                    let eff = flat_routers.get(rkey).cloned().unwrap_or_default();
                    if seen_states.insert((rkey.clone(), eff.clone())) {
                        queue.push_back((rkey.clone(), eff, HashSet::from([rkey.clone()])));
                    }
                }
            }
            while let Some((parent, parent_eff, ancestors)) = queue.pop_front() {
                for (child, edge_pref) in nested_edges.get(&parent).cloned().unwrap_or_default() {
                    if ancestors.contains(&child) { continue; }
                    let child_mount = join_url_prefix(&parent_eff, &edge_pref);
                    mounted_prefixes.entry(child.clone()).or_default().push(child_mount.clone());
                    let next_eff = join_url_prefix(&child_mount, flat_routers.get(&child).map(|s| s.as_str()).unwrap_or(""));
                    if seen_states.insert((child.clone(), next_eff.clone())) {
                        let mut branch = ancestors.clone();
                        branch.insert(child.clone());
                        queue.push_back((child, next_eff, branch));
                    }
                }
            }
        }

        let dec_candidates: Vec<(String, bool, bool)> = files
            .py_files
            .iter()
            .filter_map(|fp| {
                let txt = cache.text_ref(fp);
                let has_decorator = fastapi_dec_re().is_match(txt);
                let has_add_api = txt.contains("add_api_route");
                (has_decorator || has_add_api).then(|| (fp.clone(), has_decorator, has_add_api))
            })
            .collect();
        let dec_ast_files: Vec<String> = dec_candidates
            .iter()
            .filter(|(_, has_dec, _)| *has_dec)
            .map(|(fp, _, _)| fp.clone())
            .collect();
        cache.prepare_py_ast(&dec_ast_files);
        for (fp, has_decorator, has_add_api) in &dec_candidates {
            let rel = rel_path(fp, root);
            let svc = route_service_for(&rel, config);
            if *has_decorator
                && let Some(module) = cache.parse_ast(fp) {
                    let routers = file_routers.get(&rel).cloned().unwrap_or_default();
                    let flask_owners = constructor_receivers(&module.suite, &["Flask", "Blueprint"]);
                    let factory_prefixes: HashMap<_, _> = factories.iter()
                        .filter(|((file, _), _)| file == &rel)
                        .map(|((_, name), factory)| {
                            let prefixes = mounted_prefixes.get(&(rel.clone(), format!("<factory:{name}>")))
                                .cloned().unwrap_or_else(|| vec![factory.default_prefix.clone()]);
                            (factory.constructor, prefixes)
                        }).collect();
                    visit_nested_func_defs(&module.suite, &mut |stmt, scopes| {
                        let (name, lineno, decorators) = match stmt {
                            Stmt::FunctionDef(f) => (ident(&f.name).to_string(), module.line_of(f.range), f.decorator_list.as_slice()),
                            Stmt::AsyncFunctionDef(f) => (ident(&f.name).to_string(), module.line_of(f.range), f.decorator_list.as_slice()),
                            _ => return,
                        };
                        for dec in decorators {
                            let Expr::Call(call) = dec else { continue };
                            let Expr::Attribute(_) = call.func.as_ref() else { continue };
                            let verb_attr = call_name(&call.func).to_ascii_lowercase();
                            if !FASTAPI_VERBS.contains(&verb_attr.as_str()) && verb_attr != "api_route" {
                                continue;
                            }
                            let raw_path = call.args.first().and_then(const_str).or_else(|| kw_str(call, "path"));
                            let Some(raw_path) = raw_path else { continue };
                            let method = if verb_attr == "api_route" { methods_kw(call, "GET") } else { verb_attr.to_ascii_uppercase() };
                            let owner = call_owner(&call.func).to_string();
                            let local_router = scopes.iter().rev().find_map(|scope| {
                                constructor_bindings(scope)
                                    .filter(|(name, call)| {
                                        *name == owner
                                            && call.range.start() < stmt.range().start()
                                            && matches!(call_name(&call.func), "FastAPI" | "APIRouter" | "Flask" | "Blueprint")
                                    })
                                    .last()
                                    .map(|(_, call)| call)
                            });
                            let prefixes = if let Some(constructor) = local_router {
                                match call_name(&constructor.func) {
                                    "Flask" | "Blueprint" => continue,
                                    "APIRouter" => factory_prefixes.get(&constructor.range.start()).cloned()
                                        .unwrap_or_else(|| vec![kw_str(constructor, "prefix").unwrap_or("").trim_end_matches('/').into()]),
                                    _ => vec![String::new()],
                                }
                            } else if flask_owners.contains(&owner) {
                                continue;
                            } else if let Some(r_pref) = routers.get(&owner) {
                                if let Some(mounts) = mounted_prefixes.get(&(rel.clone(), owner.clone())) {
                                    mounts.iter().map(|mp| join_url_prefix(mp, r_pref)).collect::<Vec<_>>()
                                } else {
                                    vec![r_pref.clone()]
                                }
                            } else {
                                vec![String::new()]
                            };
                            let mut emitted = HashSet::new();
                            for pref in prefixes.into_iter().filter(|prefix| emitted.insert(prefix.clone())) {
                                let full_path = join_route_path(&pref, raw_path);
                                let mut route = RouteDef::new(method.clone(), full_path.clone(), normalize_api_path(&full_path), rel.clone(), module.line_of(call.range));
                                route.service = svc.clone();
                                route.handler = name.clone();
                                route.handler_line = lineno;
                                facts.routes.push(route);
                            }
                        }
                    });
                }
            if *has_add_api {
                facts.routes.extend(scan_add_api_routes(fp, &rel, &svc, cache));
            }
        }
        facts
    }
}
