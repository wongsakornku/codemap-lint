use ast_grep_core::matcher::KindMatcher;
use ast_grep_core::tree_sitter::LanguageExt;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, OnceLock};

use crate::cache::FileCache;
use crate::constants::HTTP_VERBS;
use crate::discovery::rel_path;
use crate::frameworks::ast_grep::AstGrepLanguage;
use crate::frameworks::common::{join_url_prefix, normalize_api_path, posix_dirname, route_service_for};
use crate::models::{DiscoveredFiles, GoCall, LayerFacts, Location, ProjectConfig, RouteDef};
use crate::parsers::go_lang::{is_go_identifier, GoSource};

fn module_path_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?m)^\s*module[ \t]+(?:"([^"]+)"|([^\s"]+))"#).unwrap())
}

fn http_pattern_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:(?P<method>[A-Z]+)[ \t]+)?(?:[^/\s]+)?(?P<path>/\S*)$").unwrap())
}

fn version_tail_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"/v[0-9]+$").unwrap())
}

fn framework_of(path: &str) -> &'static str {
    let base = version_tail_re().replace(path, "");
    match base.as_ref() {
        "github.com/gin-gonic/gin" => "gin",
        "github.com/labstack/echo" => "echo",
        "github.com/go-chi/chi" => "chi",
        "github.com/gofiber/fiber" => "fiber",
        "github.com/gorilla/mux" => "gorilla",
        "github.com/danielgtaylor/huma" => "huma",
        p if p.starts_with("github.com/danielgtaylor/huma/") && p.contains("/adapters/") => "huma",
        "net/http" => "http",
        _ => "",
    }
}

fn constructors(framework: &str) -> &'static [&'static str] {
    match framework {
        "gin" => &["New", "Default"],
        "echo" => &["New"],
        "chi" => &["NewRouter", "NewMux"],
        "fiber" => &["New"],
        "gorilla" => &["NewRouter"],
        "huma" => &["New", "NewGroup"],
        "http" => &["NewServeMux"],
        _ => &[],
    }
}

fn router_types(framework: &str) -> &'static [&'static str] {
    match framework {
        "gin" => &["Engine", "RouterGroup", "IRouter", "IRoutes"],
        "echo" => &["Echo", "Group"],
        "chi" => &["Router", "Mux"],
        "fiber" => &["App", "Router", "Group"],
        "gorilla" => &["Router"],
        "huma" => &["API", "Group"],
        "http" => &["ServeMux"],
        _ => &[],
    }
}

fn is_http_verb(method: &str) -> bool {
    HTTP_VERBS.contains(&method) || method == "CONNECT" || method == "TRACE"
}

fn inline_route_methods(source: &str, go: &GoSource, has_chi: bool) -> HashMap<usize, usize> {
    // The token scan already handles stand-alone calls and assignments.
    if !(source.contains("Group") || has_chi && source.contains("Route"))
        || !go.tokens.iter().enumerate().any(|(i, token)| {
            (token.text == "Group" || has_chi && token.text == "Route")
                && go.text_before(i, 1) == "."
                && go
                    .closes
                    .get(&(i + 1))
                    .is_some_and(|close| go.text(close + 1) == ".")
        })
    {
        return HashMap::new();
    }

    static CALL: OnceLock<KindMatcher> = OnceLock::new();
    let language = AstGrepLanguage(tree_sitter_go::LANGUAGE.into());
    let matcher = CALL.get_or_init(|| {
        KindMatcher::try_new("call_expression", language.clone()).expect("valid Go call kind")
    });
    let ast = language.ast_grep(source);
    let calls: Vec<_> = ast
        .root()
        .find_all(matcher)
        .filter_map(|call| {
            let callee = call.field("function")?;
            let method = callee.field("field")?;
            let name = method.text();
            let route_method = is_http_verb(&name)
                || matches!(name.as_ref(), "Any" | "Handle")
                || has_chi
                    && (is_http_verb(&name.to_ascii_uppercase())
                        || matches!(
                            name.as_ref(),
                            "HandleFunc" | "Method" | "MethodFunc" | "Group" | "Route" | "Mount"
                        ));
            if !route_method {
                return None;
            }
            let mut receiver = callee.field("operand")?;
            if receiver.kind() != "call_expression" {
                return None;
            }
            let mut has_scope = false;
            while receiver.kind() == "call_expression" {
                let step = receiver.field("function")?;
                match step.field("field")?.text().as_ref() {
                    "Group" => has_scope = true,
                    "Route" if has_chi => has_scope = true,
                    "With" if has_chi => {}
                    _ => return None,
                }
                receiver = step.field("operand")?;
            }
            (has_scope && receiver.kind() == "identifier")
                .then(|| (receiver.range().start, method.range().start))
        })
        .collect();
    if calls.is_empty() {
        return HashMap::new();
    }
    let wanted: HashSet<_> = calls
        .iter()
        .flat_map(|&(receiver, method)| [receiver, method])
        .collect();
    let positions: HashMap<_, _> = GoSource::token_offsets(source)
        .enumerate()
        .filter_map(|(index, offset)| wanted.contains(&offset).then_some((offset, index)))
        .collect();
    let mut methods = HashMap::new();
    for (receiver, method) in calls {
        if let (Some(&receiver), Some(&method)) = (positions.get(&receiver), positions.get(&method)) {
            // A scope-setting call can itself be the receiver of a later call.
            let last = methods.entry(receiver).or_insert(method);
            *last = (*last).max(method);
        }
    }
    methods
}

fn title_case(upper: &str) -> String {
    let mut chars = upper.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
        None => String::new(),
    }
}

fn with_prefix(prefix: &str, path: &str) -> String {
    if path.is_empty() {
        return if prefix.is_empty() { "/".into() } else { prefix.to_string() };
    }
    format!("{}/{}", prefix.trim_end_matches('/'), path.trim_start_matches('/'))
}

fn posix_relpath(path: &str, start: &str) -> String {
    let path = if path.is_empty() { "." } else { path };
    let start = if start.is_empty() { "." } else { start };
    if path == start {
        return ".".into();
    }
    if start == "." {
        return path.to_string();
    }
    if let Some(rest) = path.strip_prefix(&format!("{start}/")) {
        return rest.to_string();
    }
    path.to_string()
}

fn package_imports(
    files: &DiscoveredFiles,
    root: &Path,
    cache: &mut FileCache,
    packages: &HashSet<String>,
) -> HashMap<String, String> {
    let mut modules = HashMap::new();
    for fp in &files.all_files {
        if Path::new(fp).file_name().and_then(|n| n.to_str()) != Some("go.mod") {
            continue;
        }
        if let Some(caps) = module_path_re().captures(cache.text_ref(fp)) {
            let module = caps.get(1).or_else(|| caps.get(2)).map(|m| m.as_str()).unwrap_or("");
            modules.insert(posix_dirname(&rel_path(fp, root)), module.to_string());
        }
    }
    let mut imports = HashMap::new();
    let mut package_list: Vec<_> = packages.iter().cloned().collect();
    package_list.sort();
    for package in package_list {
        let mut directory = package.clone();
        while !modules.contains_key(&directory) && !directory.is_empty() {
            directory = posix_dirname(&directory);
        }
        if let Some(module) = modules.get(&directory) {
            let relative = posix_relpath(if package.is_empty() { "." } else { &package }, if directory.is_empty() { "." } else { &directory });
            let path = if relative == "." { module.clone() } else { format!("{module}/{relative}") };
            imports.insert(path, package);
        }
    }
    imports
}

type RouterId = (String, usize);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct GoFunction {
    package: String,
    name: String,
}

impl GoFunction {
    fn node_id(&self) -> String {
        format!("go:{}:{}", self.package, self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Resource {
    package: String,
    name: String,
}

type FieldTypes = HashMap<(Resource, String), Resource>;

#[derive(Clone, Debug)]
struct Router {
    owner: RouterId,
    framework: String,
    prefix: String,
}

#[derive(Clone, Debug)]
enum Binding {
    Router(Router),
    Resource(Resource),
}

#[derive(Clone, Debug)]
enum ReturnKind {
    Framework(String),
    Resource(Resource),
}

#[derive(Clone, Debug)]
struct Endpoint {
    method: String,
    path: String,
    line: usize,
    handler: String,
}

#[derive(Clone, Debug)]
enum MountTarget {
    Router(RouterId),
    Function(GoFunction),
}

#[derive(Clone, Debug)]
struct Mount {
    router: Router,
    path: String,
    target: MountTarget,
}

#[derive(Clone, Debug)]
struct Registration {
    function: GoFunction,
    argument: usize,
    router: Router,
}

struct GoWebFile {
    rel: String,
    go: Arc<GoSource>,
    package: String,
    imports: HashMap<String, String>,
    local_imports: HashMap<String, String>,
    routers: HashMap<RouterId, String>,
    entry_frameworks: HashSet<String>,
    routes: HashMap<RouterId, Vec<Endpoint>>,
    mounts: Vec<Mount>,
    factories: HashMap<GoFunction, HashSet<RouterId>>,
    registrations: Vec<Registration>,
    router_parameters: HashMap<(GoFunction, usize), Router>,
    scopes: Vec<(usize, HashMap<String, Option<Binding>>)>,
    parameters: HashMap<usize, HashMap<String, Option<Binding>>>,
    functions: Vec<(usize, Option<GoFunction>)>,
    declarations: HashMap<usize, crate::parsers::go_lang::GoDeclaration>,
    returns: Arc<HashMap<GoFunction, ReturnKind>>,
    fields: Option<Arc<FieldTypes>>,
    calls: Vec<GoCall>,
}

impl GoWebFile {
    fn new(rel: String, go: Arc<GoSource>, packages: &HashMap<String, String>, package_names: &HashMap<String, String>) -> Self {
        let package = posix_dirname(&rel);
        let imports = go
            .imports
            .iter()
            .filter(|item| item.alias != "_" && item.alias != ".")
            .filter_map(|item| {
                let framework = framework_of(&item.path);
                if framework.is_empty() { None } else { Some((item.alias.clone(), framework.to_string())) }
            })
            .collect();
        let mut local_imports = HashMap::new();
        for item in &go.imports {
            if item.alias != "_" && item.alias != "."
                && let Some(pkg) = packages.get(&item.path) {
                    let alias = if item.explicit_alias {
                        item.alias.clone()
                    } else {
                        package_names.get(pkg).cloned().unwrap_or_else(|| item.alias.clone())
                    };
                    local_imports.insert(alias, pkg.clone());
                }
        }
        let declarations = go
            .declarations()
            .into_iter()
            .filter(|decl| decl.kind == "fn" || decl.kind == "method")
            .map(|decl| (decl.start, decl))
            .collect();
        Self {
            rel,
            go,
            package,
            imports,
            local_imports,
            routers: HashMap::new(),
            entry_frameworks: HashSet::new(),
            routes: HashMap::new(),
            mounts: Vec::new(),
            factories: HashMap::new(),
            registrations: Vec::new(),
            router_parameters: HashMap::new(),
            scopes: vec![(0, HashMap::new())],
            parameters: HashMap::new(),
            functions: Vec::new(),
            declarations,
            returns: Arc::default(),
            fields: None,
            calls: Vec::new(),
        }
    }

    fn new_router(&mut self, index: usize, framework: &str) -> Router {
        let owner = (self.rel.clone(), index);
        self.routers.insert(owner.clone(), framework.to_string());
        if self.go.text(1) == "main"
            && self.functions.last().and_then(|(_, f)| f.as_ref()) == Some(&GoFunction { package: self.package.clone(), name: "main".into() })
        {
            self.entry_frameworks.insert(framework.to_string());
        }
        Router { owner, framework: framework.to_string(), prefix: String::new() }
    }

    fn lookup(&self, name: &str) -> Option<Binding> {
        for (_, scope) in self.scopes.iter().rev() {
            if let Some(value) = scope.get(name) {
                return value.clone();
            }
        }
        None
    }

    fn bind(&mut self, name: &str, value: Option<Binding>, assign: bool) {
        if assign {
            for (_, scope) in self.scopes.iter_mut().rev() {
                if scope.contains_key(name) {
                    scope.insert(name.to_string(), value);
                    return;
                }
            }
        }
        self.scopes.last_mut().unwrap().1.insert(name.to_string(), value);
    }

    fn signature(&self, index: usize) -> Option<(usize, usize)> {
        let decl = self.declarations.get(&index);
        let mut parameters = decl.map(|d| d.name_index + 1).unwrap_or(index + 1);
        if self.go.text(parameters) == "[" {
            parameters = self.go.closes.get(&parameters).copied().unwrap_or(parameters) + 1;
        }
        if self.go.text(parameters) == "("
            && let Some(body) = self.go.function_body(parameters) {
                return Some((parameters, body));
            }
        None
    }

    fn type_of(&self, start: usize, end: usize) -> Option<ReturnKind> {
        let mut start = start;
        if self.go.text(start) == "*" {
            start += 1;
        }
        if start + 3 == end && self.go.text(start + 1) == "." {
            let words = self.go.words(start, end);
            if words.len() == 3 {
                let alias = words[0];
                let name = words[2];
                let framework = self.imports.get(alias).map(|s| s.as_str()).unwrap_or("");
                if router_types(framework).contains(&name) {
                    return Some(ReturnKind::Framework(framework.to_string()));
                }
                if let Some(pkg) = self.local_imports.get(alias) {
                    return Some(ReturnKind::Resource(Resource { package: pkg.clone(), name: name.to_string() }));
                }
            }
        }
        if start + 1 == end && is_go_identifier(self.go.text(start)) {
            return Some(ReturnKind::Resource(Resource { package: self.package.clone(), name: self.go.text(start).to_string() }));
        }
        None
    }

    fn return_types(&self) -> HashMap<GoFunction, ReturnKind> {
        let mut result = HashMap::new();
        for (index, decl) in &self.declarations {
            let Some((parameters, mut body)) = self.signature(*index) else { continue };
            let mut start = self.go.closes[&parameters] + 1;
            if self.go.text(start) == "(" {
                let parts = self.go.parts(start);
                if let Some((s, e)) = parts.first().copied() {
                    start = s;
                    body = e;
                }
            }
            if let Some(kind) = self.type_of(start, body) {
                result.insert(GoFunction { package: self.package.clone(), name: decl.name.clone() }, kind);
            }
        }
        result
    }

    fn field_types(&self) -> FieldTypes {
        let go = &self.go;
        let mut fields = HashMap::new();
        for decl in go.declarations().into_iter().filter(|decl| decl.kind == "struct") {
            let mut start = decl.name_index + 1;
            if go.text(start) == "[" {
                start = go.closes.get(&start).copied().unwrap_or(start) + 1;
            }
            start += 2; // Skip struct and its opening brace.
            let owner = Resource { package: self.package.clone(), name: decl.name };
            while start < decl.end {
                let mut end = start;
                while end < decl.end && go.tokens[end].line == go.tokens[start].line && go.text(end) != ";" {
                    end = go.closes.get(&end).copied().unwrap_or(end) + 1;
                }
                let mut type_start = start + 1;
                while type_start + 1 < end && go.text(type_start) == "," {
                    type_start += 2;
                }
                let type_end = end - usize::from(type_start < end && go.string(end - 1, end).is_some());
                if let Some(ReturnKind::Resource(kind)) = self.type_of(type_start, type_end) {
                    for index in (start..type_start).step_by(2) {
                        let name = go.text(index);
                        if is_go_identifier(name) {
                            fields.insert((owner.clone(), name.into()), kind.clone());
                        }
                    }
                }
                start = end + usize::from(go.text(end) == ";");
            }
        }
        fields
    }

    fn parameter_bindings(&mut self, parameters: usize, function: Option<&GoFunction>) -> HashMap<String, Option<Binding>> {
        let mut names: Vec<(usize, usize)> = Vec::new();
        let mut bindings = HashMap::new();
        for (argument, (start, end)) in self.go.parts(parameters).into_iter().enumerate() {
            let name = self.go.text(start);
            if !is_go_identifier(name) {
                continue;
            }
            names.push((argument, start));
            if end == start + 1 {
                continue;
            }
            let kind = self.type_of(start + 1, end);
            for (position, index) in names.drain(..) {
                let ident = self.go.text(index).to_string();
                match &kind {
                    Some(ReturnKind::Framework(framework)) => {
                        let router = self.new_router(index, framework);
                        if let Some(function) = function {
                            self.router_parameters.insert((function.clone(), position), router.clone());
                        }
                        bindings.insert(ident, Some(Binding::Router(router)));
                    }
                    Some(ReturnKind::Resource(resource)) => {
                        bindings.insert(ident, Some(Binding::Resource(resource.clone())));
                    }
                    None => {
                        bindings.insert(ident, None);
                    }
                }
            }
        }
        bindings
    }

    fn function_ref(&self, index: usize) -> Option<(GoFunction, usize)> {
        let name = self.go.text(index);
        if !is_go_identifier(name) {
            return None;
        }
        let mut end = index + 1;
        let bound = self.scopes.iter().any(|(_, scope)| scope.contains_key(name));
        if self.go.text(end) != "." {
            return (!bound).then(|| (GoFunction { package: self.package.clone(), name: name.into() }, end));
        }
        let member = self.go.text(end + 1);
        if !bound && is_go_identifier(member)
            && let Some(package) = self.local_imports.get(name)
        {
            return Some((GoFunction { package: package.clone(), name: member.into() }, end + 2));
        }
        let Some(Binding::Resource(mut receiver)) = self.lookup(name) else { return None };
        while self.go.text(end) == "." && is_go_identifier(self.go.text(end + 1)) {
            let member = self.go.text(end + 1);
            end += 2;
            if self.go.text(end) != "." {
                return Some((GoFunction { package: receiver.package, name: format!("{}.{member}", receiver.name) }, end));
            }
            receiver = self.fields.as_ref()?.get(&(receiver, member.into()))?.clone();
        }
        None
    }

    fn callee(&self, index: usize) -> Option<(GoFunction, usize)> {
        self.function_ref(index).filter(|(_, end)| self.go.text(*end) == "(")
    }

    fn handler(&self, args: &[(usize, usize)], path_arg: usize) -> String {
        if self.fields.is_none() || args.len() != path_arg + 2 {
            return String::new();
        }
        let (start, end) = args[path_arg + 1];
        self.function_ref(start)
            .filter(|(_, stop)| *stop == end)
            .map(|(function, _)| function.node_id())
            .unwrap_or_default()
    }

    fn call_result(&mut self, function: &GoFunction, index: usize) -> Option<Binding> {
        match self.returns.get(function).cloned() {
            Some(ReturnKind::Framework(framework)) => {
                let router = self.new_router(index, &framework);
                self.mounts.push(Mount {
                    router: router.clone(),
                    path: String::new(),
                    target: MountTarget::Function(function.clone()),
                });
                Some(Binding::Router(router))
            }
            Some(ReturnKind::Resource(resource)) => Some(Binding::Resource(resource)),
            None => None,
        }
    }

    fn value(&mut self, start: usize) -> (Option<Binding>, usize) {
        self.value_before(start, usize::MAX)
    }

    fn value_before(&mut self, start: usize, stop: usize) -> (Option<Binding>, usize) {
        let index = start + usize::from(self.go.text(start) == "&");
        let word = self.go.text(index).to_string();
        if !is_go_identifier(&word) {
            return (None, index);
        }
        let mut value = self.lookup(&word);
        let mut next_index = index + 1;
        let selector = self.go.text(index + 1) == ".";
        if let Some((function, opening)) = self.callee(index) {
            if self.go.closes.contains_key(&opening) {
                value = self.call_result(&function, index);
                next_index = self.go.closes[&opening] + 1;
            }
        } else if value.is_none() && selector {
            let member = self.go.text(index + 2).to_string();
            let opening = index + 3;
            let framework = self.imports.get(&word).cloned().unwrap_or_default();
            if self.go.closes.contains_key(&opening) && self.go.text(opening) == "(" && constructors(&framework).contains(&member.as_str()) {
                if framework == "huma" && member == "NewGroup" {
                    let args = self.go.parts(opening);
                    let mut prefix = String::new();
                    let mut parent_router = None;
                    if let Some(&(parent_start, parent_end)) = args.first()
                        && let (Some(Binding::Router(parent)), stop) = self.value(parent_start)
                        && parent.framework == "huma"
                        && stop == parent_end
                    {
                        prefix = parent.prefix.clone();
                        parent_router = Some(parent);
                    }
                    for &(s, e) in args.iter().skip(1) {
                        if let Some(p) = self.go.string(s, e) {
                            prefix = join_url_prefix(&prefix, &p);
                        }
                    }
                    if let Some(parent) = parent_router {
                        value = Some(Binding::Router(Router { prefix, ..parent }));
                    } else {
                        let mut router = self.new_router(index, "huma");
                        router.prefix = prefix;
                        value = Some(Binding::Router(router));
                    }
                } else {
                    value = Some(Binding::Router(self.new_router(index, &framework)));
                }
                next_index = self.go.closes[&opening] + 1;
            } else if self.local_imports.contains_key(&word) && self.go.text(opening) == "{" {
                value = Some(Binding::Resource(Resource {
                    package: self.local_imports[&word].clone(),
                    name: member,
                }));
                next_index = self.go.closes.get(&opening).copied().unwrap_or(opening) + 1;
            }
        } else if value.is_none() && self.go.text(next_index) == "{" && self.go.closes.contains_key(&next_index) {
            value = Some(Binding::Resource(Resource { package: self.package.clone(), name: word }));
            next_index = self.go.closes[&next_index] + 1;
        }

        while next_index < stop
            && value.is_some()
            && self.go.text(next_index) == "."
            && self.go.text(next_index + 2) == "("
        {
            let method = self.go.text(next_index + 1).to_string();
            let opening = next_index + 2;
            if !self.go.closes.contains_key(&opening) {
                break;
            }
            match value.clone() {
                Some(Binding::Resource(resource)) => {
                    value = self.call_result(
                        &GoFunction { package: resource.package, name: format!("{}.{}", resource.name, method) },
                        next_index,
                    );
                }
                Some(Binding::Router(router))
                    if router.framework == "chi" && matches!(method.as_str(), "Group" | "Route") =>
                {
                    let args = self.go.parts(opening);
                    value = self.chi_scope(router, &method, &args).map(Binding::Router);
                }
                Some(Binding::Router(router)) if method == "Group" => {
                    let args = self.go.parts(opening);
                    let path = args.first().and_then(|(s, e)| self.go.string(*s, *e));
                    value = path.map(|path| {
                        Binding::Router(Router {
                            prefix: join_url_prefix(&router.prefix, &path),
                            ..router
                        })
                    });
                }
                Some(Binding::Router(router)) if method == "PathPrefix" && router.framework == "gorilla" => {
                    let args = self.go.parts(opening);
                    let path = args.first().and_then(|(s, e)| self.go.string(*s, *e));
                    value = path.map(|path| {
                        Binding::Router(Router {
                            prefix: join_url_prefix(&router.prefix, &path),
                            ..router
                        })
                    });
                }
                Some(Binding::Router(router))
                    if (method == "With" && router.framework == "chi")
                        || (method == "Use" && router.framework == "fiber")
                        || (router.framework == "gorilla"
                            && matches!(
                                method.as_str(),
                                "Subrouter" | "NewRoute" | "Headers" | "Host" | "Schemes" | "Queries" | "Name"
                            )) =>
                {
                    value = Some(Binding::Router(router));
                }
                _ => value = None,
            }
            next_index = self.go.closes[&opening] + 1;
        }
        (value, next_index)
    }

    fn assignment(&mut self, index: usize) {
        let name = self.go.text_before(index, 1).to_string();
        if is_go_identifier(&name) && !matches!(self.go.text_before(index, 2), "." | ",") {
            let (value, _) = self.value(index + 1);
            self.bind(&name, value, self.go.text(index) == "=");
        }
    }

    fn registration(&mut self, function: GoFunction, opening: usize) {
        for (argument, (start, end)) in self.go.parts(opening).into_iter().enumerate() {
            if matches!(self.lookup(self.go.text(start)), Some(Binding::Router(_))) {
                let (router, stop) = self.value(start);
                if let Some(Binding::Router(router)) = router
                    && stop == end {
                        self.registrations.push(Registration { function: function.clone(), argument, router });
                    }
            }
        }
    }

    fn collect(
        &mut self,
        returns: Arc<HashMap<GoFunction, ReturnKind>>,
        fields: Option<Arc<FieldTypes>>,
        inline_methods: &HashMap<usize, usize>,
    ) {
        self.returns = returns;
        self.fields = fields;
        let n = self.go.tokens.len();
        for i in 0..n {
            let word = self.go.text(i);
            while self.scopes.len() > 1 && i >= self.scopes.last().unwrap().0 {
                self.scopes.pop();
            }
            while self.functions.last().is_some_and(|(end, _)| i >= *end) {
                self.functions.pop();
            }
            if word == "{" && self.go.closes.contains_key(&i) {
                let close = self.go.closes[&i];
                let bindings = self.parameters.remove(&i).unwrap_or_default();
                self.scopes.push((close, bindings));
            } else if word == "func" && !self.declarations.contains_key(&i) && self.go.text(i + 1) != "(" {
                continue;
            } else if word == "func" {
                if let Some((parameters, body)) = self.signature(i) {
                    let decl = self.declarations.get(&i).cloned();
                    let function = decl.as_ref().map(|d| GoFunction { package: self.package.clone(), name: d.name.clone() });
                    if !self.parameters.contains_key(&body) {
                        let mut bindings = self.parameter_bindings(parameters, function.as_ref());
                        if let Some(decl) = &decl
                            && decl.kind == "method" {
                                let name = self.go.text(i + 2).to_string();
                                let recv = decl.name.split('.').next().unwrap_or("").to_string();
                                bindings.insert(name, Some(Binding::Resource(Resource { package: self.package.clone(), name: recv })));
                            }
                        self.parameters.insert(body, bindings);
                    }
                    self.functions.push((self.go.closes[&body], function));
                }
            } else if word == ":=" || word == "=" {
                self.assignment(i);
            } else if word == "return" {
                if let Some((_, Some(function))) = self.functions.last().cloned() {
                    let (value, _) = self.value(i + 1);
                    if let Some(Binding::Router(router)) = value {
                        self.factories.entry(function).or_default().insert(router.owner);
                    }
                }
            } else if !matches!(self.go.text_before(i, 1), "." | "func") && matches!(self.go.text(i + 1), "." | "(") && is_go_identifier(word) {
                // A registration requires a router binding created in this file.
                let callee = if self.fields.is_some() || !self.routers.is_empty() {
                    self.callee(i)
                } else {
                    None
                };
                if self.fields.is_some()
                    && let (Some((_, Some(caller))), Some((callee, _))) = (self.functions.last(), &callee)
                    && caller != callee
                {
                    self.calls.push(GoCall {
                        source: caller.node_id(),
                        target: callee.node_id(),
                        site: Location::new(&self.rel, self.go.tokens[i].line),
                    });
                }
                let mut router = match self.lookup(word) {
                    Some(Binding::Router(router)) => Some(router),
                    _ => None,
                };
                let is_huma_import = self.imports.get(word).map(|s| s.as_str()) == Some("huma");
                if router.is_none()
                    && self.imports.get(word).map(|s| s.as_str()) == Some("http")
                    && matches!(self.go.text(i + 2), "Handle" | "HandleFunc")
                {
                    router = Some(self.new_router(i, "http"));
                }
                if let Some(router) = router && self.go.text(i + 1) == "." {
                    let line = self.go.tokens[i].line;
                    if matches!(router.framework.as_str(), "gin" | "chi")
                        && let Some(&method) = inline_methods.get(&i)
                    {
                        let selector = method - 1;
                        if let (Some(Binding::Router(group)), end) = self.value_before(i, selector)
                            && end == selector
                        {
                            self.call(group, method, line);
                        }
                    } else {
                        self.call(router, i + 2, line);
                    }
                } else if is_huma_import && self.go.text(i + 1) == "." {
                    let member = self.go.text(i + 2).to_string();
                    let mut open = i + 3;
                    if self.go.text(open) == "["
                        && let Some(&close) = self.go.closes.get(&open)
                    {
                        open = close + 1;
                    }
                    if self.go.text(open) == "(" && self.go.closes.contains_key(&open) {
                        let args = self.go.parts(open);
                        if matches!(member.as_str(), "Get" | "Post" | "Put" | "Patch" | "Delete" | "Head" | "Options") {
                            if args.len() >= 2
                                && let Some(raw_path) = self.go.string(args[1].0, args[1].1)
                            {
                                let (owner, prefix) = match self.value(args[0].0) {
                                    (Some(Binding::Router(r)), stop) if stop == args[0].1 => (r.owner, r.prefix),
                                    _ => (self.new_router(i, "huma").owner, String::new()),
                                };
                                let handler = if args.len() > 2 { self.handler(&args, 1) } else { String::new() };
                                self.routes.entry(owner).or_default().push(Endpoint {
                                    method: member.to_uppercase(),
                                    path: with_prefix(&prefix, &raw_path),
                                    line: self.go.tokens[i].line,
                                    handler,
                                });
                            }
                        } else if member == "Register" && args.len() >= 2 {
                            let (op_start, op_end) = args[1];
                            if let Some(brace) = (op_start..op_end)
                                .find(|&idx| self.go.text(idx) == "{" && self.go.closes.contains_key(&idx))
                            {
                                let mut method = String::new();
                                let mut raw_path = String::new();
                                for (s, e) in self.go.parts(brace) {
                                    if e > s + 2 && self.go.text(s + 1) == ":" {
                                        match self.go.text(s) {
                                            "Method" => method = self.method_name((s + 2, e)),
                                            "Path" => raw_path = self.go.string(s + 2, e).unwrap_or_default(),
                                            _ => {}
                                        }
                                    }
                                }
                                if !method.is_empty() && !raw_path.is_empty() {
                                    let (owner, prefix) = match self.value(args[0].0) {
                                        (Some(Binding::Router(r)), stop) if stop == args[0].1 => (r.owner, r.prefix),
                                        _ => (self.new_router(i, "huma").owner, String::new()),
                                    };
                                    let handler = if args.len() > 2 { self.handler(&args, 1) } else { String::new() };
                                    self.routes.entry(owner).or_default().push(Endpoint {
                                        method,
                                        path: with_prefix(&prefix, &raw_path),
                                        line: self.go.tokens[i].line,
                                        handler,
                                    });
                                }
                            }
                        }
                    }
                } else if !self.routers.is_empty() && let Some((function, opening)) = callee {
                    self.registration(function, opening);
                }
            }
        }
    }

    fn method_name(&self, span: (usize, usize)) -> String {
        let (start, end) = span;
        if let Some(name) = self.go.string(start, end) {
            return name.to_uppercase();
        }
        if end == start + 3 {
            let words = self.go.words(start, end);
            if words.len() == 3 && words[1] == "." && words[2].starts_with("Method")
                && matches!(self.imports.get(words[0]).map(|s| s.as_str()), Some("http" | "fiber")) {
                    return words[2][6..].to_uppercase();
                }
        }
        String::new()
    }

    fn chi_scope(
        &mut self,
        mut router: Router,
        method: &str,
        args: &[(usize, usize)],
    ) -> Option<Router> {
        let callback = if method == "Route" {
            let &(start, end) = args.first()?;
            router.prefix = join_url_prefix(&router.prefix, &self.go.string(start, end)?);
            args.get(1)?
        } else {
            args.first()?
        };
        let (start, _) = *callback;
        if self.go.text(start) == "func"
            && let Some((parameters, body)) = self.signature(start)
        {
            let receiver = self.go.text(parameters + 1).to_string();
            self.parameters.insert(
                body,
                HashMap::from([(receiver, Some(Binding::Router(router.clone())))]),
            );
        }
        Some(router)
    }

    fn call(&mut self, router: Router, method_index: usize, line: usize) {
        let method = self.go.text(method_index).to_string();
        let opening = method_index + 1;
        if self.go.text(opening) != "(" || !self.go.closes.contains_key(&opening) {
            return;
        }
        if router.framework == "chi" && method == "With" {
            let mut close = self.go.closes[&opening];
            while self.go.words(close + 1, close + 4) == [".", "With", "("] && self.go.closes.contains_key(&(close + 3)) {
                close = self.go.closes[&(close + 3)];
            }
            if self.go.text(close + 1) == "." {
                self.call(router, close + 2, line);
            }
            return;
        }

        let args = self.go.parts(opening);
        if args.is_empty() {
            return;
        }
        let framework = router.framework.clone();
        if framework == "chi" && (method == "Route" || method == "Group") {
            self.chi_scope(router, &method, &args);
            return;
        }

        if framework == "chi" && method == "Mount" && args.len() >= 2 {
            let path = self.go.string(args[0].0, args[0].1);
            let (start, end) = args[1];
            if let Some(path) = path {
                if let Some((callee, opening_call)) = self.callee(start)
                    && self.go.closes.get(&opening_call).copied() == Some(end.saturating_sub(1)) {
                        self.mounts.push(Mount { router, path, target: MountTarget::Function(callee) });
                        return;
                    }
                let (target, stop) = self.value(start);
                if let Some(Binding::Router(target)) = target
                    && stop == end {
                        self.mounts.push(Mount { router, path, target: MountTarget::Router(target.owner) });
                    }
            }
            return;
        }

        let mut path_arg = 0usize;
        let verbs: Vec<String>;
        let upper = method.to_uppercase();
        if framework == "gorilla" {
            if !matches!(method.as_str(), "Handle" | "HandleFunc" | "Path" | "Methods" | "NewRoute") {
                return;
            }
            let mut path: Option<String> = None;
            let mut handler = String::new();
            let mut verbs = Vec::new();
            let mut apply_step = |step: &str, step_open: usize| {
                let step_args = self.go.parts(step_open);
                match step {
                    "Handle" | "HandleFunc" => {
                        if let Some(p) = step_args.first().and_then(|(s, e)| self.go.string(*s, *e)) {
                            path = Some(p);
                        }
                        if step_args.len() > 1 {
                            handler = self.handler(&step_args, 0);
                        }
                    }
                    "Path" => {
                        if let Some(p) = step_args.first().and_then(|(s, e)| self.go.string(*s, *e)) {
                            path = Some(p);
                        }
                    }
                    "Handler" | "HandlerFunc" => {
                        if let Some(&(s, e)) = step_args.first() {
                            handler = self
                                .function_ref(s)
                                .filter(|(_, stop)| *stop == e)
                                .map(|(function, _)| function.node_id())
                                .unwrap_or_default();
                        }
                    }
                    "Methods" => {
                        for span in step_args {
                            let verb = self.method_name(span);
                            if !verb.is_empty() {
                                verbs.push(verb);
                            }
                        }
                    }
                    _ => {}
                }
            };
            apply_step(&method, opening);
            let mut pos = self.go.closes[&opening] + 1;
            while self.go.text(pos) == "." {
                let chained = self.go.text(pos + 1).to_string();
                let c_open = pos + 2;
                if self.go.text(c_open) != "(" || !self.go.closes.contains_key(&c_open) {
                    break;
                }
                apply_step(&chained, c_open);
                pos = self.go.closes[&c_open] + 1;
            }
            if let Some(raw_path) = path {
                let full_path = with_prefix(&router.prefix, &raw_path);
                if verbs.is_empty() {
                    verbs.push("ANY".to_string());
                }
                for verb in verbs {
                    self.routes.entry(router.owner.clone()).or_default().push(Endpoint {
                        method: verb,
                        path: full_path.clone(),
                        line,
                        handler: handler.clone(),
                    });
                }
            }
            return;
        }
        if framework == "http" {
            if method != "Handle" && method != "HandleFunc" {
                return;
            }
            if let Some(pattern) = self.go.string(args[0].0, args[0].1)
                && let Some(caps) = http_pattern_re().captures(pattern.trim()) {
                    let verb = caps.name("method").map(|m| m.as_str().to_string()).unwrap_or_else(|| "ANY".into());
                    let mut path = caps.name("path").map(|m| m.as_str().to_string()).unwrap_or_default();
                    if let Some(stripped) = path.strip_suffix("{$}") {
                        path = stripped.to_string();
                    }
                    let handler = self.handler(&args, 0);
                    self.routes.entry(router.owner).or_default().push(Endpoint { method: verb, path, line, handler });
                }
            return;
        }
        if matches!(
            (framework.as_str(), method.as_str()),
            ("gin", "Handle") | ("chi", "Method") | ("chi", "MethodFunc") | ("echo", "Add")
        ) {
            path_arg = 1;
            verbs = vec![self.method_name(args[0])];
        } else if matches!((framework.as_str(), method.as_str()), ("echo", "Match") | ("fiber", "Add")) {
            path_arg = 1;
            let (mut start, end) = args[0];
            while start < end && self.go.text(start) != "{" {
                start = self.go.closes.get(&start).copied().unwrap_or(start) + 1;
            }
            let methods = if start < end { self.go.parts(start) } else { vec![args[0]] };
            verbs = methods.into_iter().map(|span| self.method_name(span)).collect();
        } else if matches!(
            (framework.as_str(), method.as_str()),
            ("gin", "Any") | ("echo", "Any") | ("fiber", "All") | ("chi", "Handle") | ("chi", "HandleFunc")
        ) {
            verbs = vec!["ANY".into()];
        } else if is_http_verb(&upper)
            && method == if framework == "gin" || framework == "echo" { upper.clone() } else { title_case(&upper) }
        {
            verbs = vec![upper];
        } else {
            return;
        }
        if args.len() > path_arg
            && let Some(path) = self.go.string(args[path_arg].0, args[path_arg].1) {
                let path = with_prefix(&router.prefix, &path);
                let handler = self.handler(&args, path_arg);
                for verb in verbs {
                    if !verb.is_empty() {
                        self.routes.entry(router.owner.clone()).or_default().push(Endpoint {
                            method: verb,
                            path: path.clone(),
                            line,
                            handler: handler.clone(),
                        });
                    }
                }
            }
    }
}

pub struct GoWebAdapter;

impl GoWebAdapter {
    pub fn name(&self) -> &'static str {
        "go_web"
    }

    pub fn detect(&self, files: &DiscoveredFiles, _cache: &mut FileCache) -> bool {
        !files.go_files.is_empty()
    }

    pub fn extract_facts(&self, files: &DiscoveredFiles, root: &Path, cache: &mut FileCache, config: &ProjectConfig) -> LayerFacts {
        self.extract_facts_with(files, root, cache, config, false)
    }

    pub fn extract_facts_with(&self, files: &DiscoveredFiles, root: &Path, cache: &mut FileCache, config: &ProjectConfig, trace: bool) -> LayerFacts {
        const GO_WEB_IMPORTS: &[&str] = &[
            "github.com/gin-gonic/gin",
            "github.com/labstack/echo",
            "github.com/go-chi/chi",
            "github.com/gofiber/fiber",
            "github.com/gorilla/mux",
            "github.com/danielgtaylor/huma",
            "net/http",
        ];
        let mut facts = LayerFacts::default();
        if !trace
            && !files.go_files.iter().any(|fp| {
                let src = cache.text_ref(fp);
                GO_WEB_IMPORTS.iter().any(|imp| src.contains(imp))
            })
        {
            return facts;
        }
        let mut sources = Vec::new();
        cache.prepare_go(&files.go_files);
        for fp in &files.go_files {
            sources.push((rel_path(fp, root), cache.shared_go(fp)));
        }
        if !trace && !sources.iter().any(|(_, go)| go.imports.iter().any(|item| !framework_of(&item.path).is_empty())) {
            return facts;
        }
        let mut package_names = HashMap::new();
        for (rel, go) in &sources {
            if go.text(0) == "package" {
                package_names.insert(posix_dirname(rel), go.text(1).to_string());
            }
        }
        let packages = package_imports(files, root, cache, &package_names.keys().cloned().collect());
        let mut modules: Vec<GoWebFile> = sources
            .into_iter()
            .map(|(rel, go)| GoWebFile::new(rel, go, &packages, &package_names))
            .collect();
        let mut returns = HashMap::new();
        for module in &modules {
            returns.extend(module.return_types());
        }
        let returns = Arc::new(returns);
        let fields = if trace {
            let mut fields = HashMap::new();
            for module in &modules {
                fields.extend(module.field_types());
                for decl in module.declarations.values() {
                    let node = GoFunction { package: module.package.clone(), name: decl.name.clone() }.node_id();
                    let loc = Location::new(&module.rel, module.go.tokens[decl.start].line);
                    facts.go_definitions.entry(node).or_default().push(loc);
                }
            }
            Some(Arc::new(fields))
        } else {
            None
        };
        let mut owners = HashSet::new();
        let mut routes: HashMap<RouterId, Vec<Endpoint>> = HashMap::new();
        let mut mounts = Vec::new();
        let mut factories: HashMap<GoFunction, HashSet<RouterId>> = HashMap::new();
        let mut parameters: HashMap<(GoFunction, usize), Router> = HashMap::new();
        let mut registrations = Vec::new();
        // Keep cross-package router factories and receiver methods, even
        // in files that never import a web framework themselves.
        let factory_names: HashSet<_> = returns.iter()
            .filter(|(_, kind)| matches!(kind, ReturnKind::Framework(_)))
            .filter_map(|(func, _)| func.name.rsplit('.').next())
            .collect();
        let frameworks = || modules.iter().flat_map(|module| module.imports.values());
        let has_gin = frameworks().any(|framework| framework == "gin");
        let has_chi = frameworks().any(|framework| framework == "chi");
        for (fp, module) in files.go_files.iter().zip(&mut modules) {
            if !trace && module.imports.is_empty() && (factory_names.is_empty()
                || !module.go.tokens.iter().any(|t| factory_names.contains(t.text.as_str()))) {
                continue;
            }
            let inline_methods = if has_gin || has_chi {
                inline_route_methods(cache.text_ref(fp), &module.go, has_chi)
            } else {
                HashMap::new()
            };
            module.collect(returns.clone(), fields.clone(), &inline_methods);
            facts.go_calls.append(&mut module.calls);
            owners.extend(module.routers.keys().cloned());
            routes.extend(module.routes.clone());
            mounts.extend(module.mounts.clone());
            for (function, targets) in &module.factories {
                factories.entry(function.clone()).or_default().extend(targets.iter().cloned());
            }
            parameters.extend(module.router_parameters.clone());
            registrations.extend(module.registrations.clone());
        }

        for registration in registrations {
            if let Some(target) = parameters.get(&(registration.function.clone(), registration.argument))
                && target.framework == registration.router.framework {
                    mounts.push(Mount {
                        router: registration.router,
                        path: String::new(),
                        target: MountTarget::Router(target.owner.clone()),
                    });
                }
        }

        let mut children: HashMap<RouterId, Vec<(RouterId, String)>> = HashMap::new();
        let mut incoming = HashSet::new();
        for mount in &mounts {
            let targets: Vec<RouterId> = match &mount.target {
                MountTarget::Function(function) => {
                    let mut ids: Vec<_> = factories.get(function).into_iter().flatten().cloned().collect();
                    ids.sort();
                    ids
                }
                MountTarget::Router(id) => vec![id.clone()],
            };
            for target in targets {
                children
                    .entry(mount.router.owner.clone())
                    .or_default()
                    .push((target.clone(), join_url_prefix(&mount.router.prefix, &mount.path)));
                incoming.insert(target);
            }
        }

        let mut visited = HashSet::new();
        let mut seen = HashSet::new();
        let mut services = HashMap::new();

        let walk = |start: RouterId, mount_unresolved: bool, facts: &mut LayerFacts, visited: &mut HashSet<RouterId>, seen: &mut HashSet<(RouterId, String)>, services: &mut HashMap<String, String>| {
            let mut stack = vec![(start, String::new(), HashSet::<RouterId>::new())];
            while let Some((owner, prefix, ancestors)) = stack.pop() {
                if ancestors.contains(&owner) || !seen.insert((owner.clone(), prefix.clone())) {
                    continue;
                }
                visited.insert(owner.clone());
                let rel = owner.0.clone();
                services.entry(rel.clone()).or_insert_with(|| route_service_for(&rel, config));
                if let Some(owner_routes) = routes.get(&owner) {
                    for route in owner_routes {
                        let path = with_prefix(&prefix, &route.path);
                        let mut def = RouteDef::new(route.method.clone(), path.clone(), normalize_api_path(&path), rel.clone(), route.line);
                        def.service = services[&rel].clone();
                        def.mount_unresolved = mount_unresolved;
                        def.go_handler.clone_from(&route.handler);
                        facts.routes.push(def);
                    }
                }
                if let Some(kids) = children.get(&owner) {
                    for (child, subpath) in kids.iter().rev() {
                        let mut next_ancestors = ancestors.clone();
                        next_ancestors.insert(owner.clone());
                        stack.push((child.clone(), join_url_prefix(&prefix, subpath), next_ancestors));
                    }
                }
            }
        };

        let entry_frameworks: HashSet<String> = modules.iter().flat_map(|m| m.entry_frameworks.iter().cloned()).collect();
        let mut detached: HashSet<RouterId> = parameters
            .values()
            .filter(|router| entry_frameworks.contains(&router.framework))
            .map(|router| router.owner.clone())
            .collect();
        let factory_owners: HashSet<RouterId> = factories.values().flatten().cloned().collect();
        for module in &modules {
            for (owner, framework) in &module.routers {
                if factory_owners.contains(owner) && entry_frameworks.contains(framework) {
                    detached.insert(owner.clone());
                }
            }
        }

        let mut first: Vec<_> = owners.difference(&incoming).filter(|o| !detached.contains(*o)).cloned().collect();
        first.sort();
        for owner in first {
            walk(owner, false, &mut facts, &mut visited, &mut seen, &mut services);
        }
        let mut second: Vec<_> = owners.difference(&incoming).filter(|o| !visited.contains(*o)).cloned().collect();
        second.sort();
        for owner in second {
            let unresolved = detached.contains(&owner);
            walk(owner, unresolved, &mut facts, &mut visited, &mut seen, &mut services);
        }
        let mut third: Vec<_> = owners.difference(&visited).cloned().collect();
        third.sort();
        for owner in third {
            if !visited.contains(&owner) {
                let unresolved = detached.contains(&owner);
                walk(owner, unresolved, &mut facts, &mut visited, &mut seen, &mut services);
            }
        }
        facts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn huma_new_group_applies_prefix_to_routes() {
        let dir = std::env::temp_dir().join(format!("codemap-lint-huma-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fp = dir.join("routes.go");
        std::fs::write(
            &fp,
            r#"package routes

import (
	"github.com/danielgtaylor/huma/v2"
	"github.com/danielgtaylor/huma/v2/adapters/humafiber"
)

func Register(app any) {
	api := humafiber.New(app, huma.DefaultConfig("Book API", "1.0.0"))
	group := huma.NewGroup(api, "/v1")
	huma.Get(group, "/books", getAllBooks)
	huma.Get(group, "/books/{id}", getBookByID)
	nested := huma.NewGroup(group, "/admin")
	huma.Post(nested, "/reset", resetBooks)
	variadic := huma.NewGroup(api, "/v2", "/catalog")
	huma.Get[any, any](variadic, "/items/{id}", getItem)
	huma.Register(group, huma.Operation{Method: "POST", Path: "/sync"}, syncBooks)
}
"#,
        )
        .unwrap();
        let mut files = DiscoveredFiles::default();
        files.go_files.push(fp.to_string_lossy().into_owned());
        let mut cache = FileCache::new(None);
        let facts = GoWebAdapter.extract_facts(&files, &dir, &mut cache, &ProjectConfig::default());
        let routes: Vec<(&str, &str)> = facts.routes.iter().map(|r| (r.method.as_str(), r.path.as_str())).collect();
        assert!(routes.contains(&("GET", "/v1/books")), "{routes:?}");
        assert!(routes.contains(&("GET", "/v1/books/{id}")), "{routes:?}");
        assert!(routes.contains(&("POST", "/v1/admin/reset")), "{routes:?}");
        assert!(routes.contains(&("GET", "/v2/catalog/items/{id}")), "{routes:?}");
        assert!(routes.contains(&("POST", "/v1/sync")), "{routes:?}");
        assert!(!routes.contains(&("GET", "/books")), "{routes:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
