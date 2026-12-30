use ast_grep_core::matcher::KindMatcher;
use ast_grep_core::tree_sitter::LanguageExt;
use regex::Regex;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::ast_grep::AstGrepLanguage;
use crate::frameworks::common::{normalize_api_path, route_service_for};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef, UnresolvedRoute};
use crate::parsers::java_spring::{
    JavaMember, SpringPath,
    extract_spring_mapping_specs, index_kotlin_string_constants, iter_java_members_lang, join_spring_paths,
    jvm_source_lines_lang, kotlin_mapping_imports,
};

const WEBFLUX_ROUTER_HINT_TOKENS: &[&str] = &[
    "RouterFunctions",
    "RouterFunction",
    "coRouter",
    "router {",
    "router{",
];
const SPRING_HINT_TOKENS: &[&str] = &[
    "@RestController",
    "@Controller",
    "@RequestMapping",
    "@GetMapping",
    "@PostMapping",
    "@PutMapping",
    "@DeleteMapping",
    "@PatchMapping",
    "@HttpExchange",
    "@GetExchange",
    "@PostExchange",
    "@PutExchange",
    "@DeleteExchange",
    "@PatchExchange",
    "RouterFunctions",
    "RouterFunction",
    "coRouter",
    "router {",
    "router{",
];

fn mapping_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"@(?:(?:Get|Post|Put|Delete|Patch|Request)Mapping|(?:Get|Post|Put|Delete|Patch|Http)Exchange)\b").unwrap())
}

fn exchange_mapping_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"@(?:Get|Post|Put|Delete|Patch|Http)Exchange\b").unwrap())
}

fn is_controller(member: &JavaMember) -> bool {
    member.ann_entries.iter().any(|(_, annotation)| {
        let name = annotation.split('(').next().unwrap_or_default().trim();
        matches!(
            name.rsplit(['.', '@']).next(),
            Some("RestController" | "Controller")
        )
    })
}

struct JvmPackage<'a> {
    name: &'a str,
    imports: HashMap<&'a str, &'a str>,
}

impl<'a> JvmPackage<'a> {
    fn from_lines(lines: &'a [String]) -> Self {
        let mut package = Self {
            name: "",
            imports: HashMap::new(),
        };
        for line in lines {
            let mut words = line.split_whitespace().map(|word| word.trim_end_matches(';'));
            match (words.next(), words.next()) {
                (Some("package"), Some(name)) => package.name = name,
                (Some("import"), Some(path)) if path.contains('.') => {
                    let name = if words.next() == Some("as") {
                        words.next().unwrap_or_default()
                    } else {
                        path.rsplit('.').next().unwrap_or_default()
                    };
                    package.imports.insert(name, path);
                }
                _ => {}
            }
        }
        package
    }

    fn resolve(&self, ty: String) -> String {
        if ty.contains('.') {
            ty
        } else if let Some(imported) = self.imports.get(ty.as_str()) {
            (*imported).to_owned()
        } else {
            local_type(self.name, &ty)
        }
    }
}

fn local_type(package: &str, name: &str) -> String {
    if package.is_empty() {
        name.to_owned()
    } else {
        format!("{package}.{name}")
    }
}

fn implemented_contracts(lines: &[String], member: &JavaMember, is_kotlin: bool) -> Vec<String> {
    static TYPE_RE: OnceLock<Regex> = OnceLock::new();
    static IMPLEMENTS_RE: OnceLock<Regex> = OnceLock::new();
    let type_re = TYPE_RE.get_or_init(|| Regex::new(r"^\s*([A-Za-z_][\w.]*)").unwrap());
    let mut declaration = String::new();
    let mut depth = 0usize;
    let mut inherits = false;
    // Commas inside generic arguments and Kotlin constructor parameters do not separate types.
    'declaration: for line in lines.iter().skip(member.lineno - 1) {
        for ch in line.chars() {
            match ch {
                '<' | '(' | '[' => depth += 1,
                '>' | ')' | ']' => depth = depth.saturating_sub(1),
                '{' | ';' if depth == 0 => break 'declaration,
                ':' if is_kotlin && depth == 0 => {
                    inherits = true;
                    declaration.clear();
                }
                _ if depth == 0 => declaration.push(ch),
                _ => {}
            }
        }
        declaration.push(' ');
    }
    let types = if is_kotlin {
        if !inherits {
            return Vec::new();
        }
        declaration.as_str()
    } else {
        let implements_re = IMPLEMENTS_RE.get_or_init(|| Regex::new(r"\bimplements\s+").unwrap());
        let Some(keyword) = implements_re.find(&declaration) else {
            return Vec::new();
        };
        &declaration[keyword.end()..]
    };
    types
        .split(',')
        .filter_map(|ty| type_re.captures(ty).map(|m| m[1].to_string()))
        .collect()
}

fn dsl_nest_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?:"([^"\n]+)"|\bpath\(\s*"([^"]+)"\s*\))\s*\.nest\s*\{"#).unwrap())
}
fn kotlin_call_nest_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"\bnest\s*\(\s*(?:RequestPredicates\.)?path\(\s*"([^"]+)"\s*\)"#).unwrap()
    })
}
fn builder_path_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\.path\(\s*"([^"]+)"\s*,"#).unwrap())
}
fn webflux_verb_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(GET|POST|PUT|DELETE|PATCH|HEAD|OPTIONS)\s*\(\s*"([^"]*)"(?:\s*[,)])"#).unwrap())
}
fn composed_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"\b(?:route|andRoute)\s*\(\s*(?:RequestPredicates\.)?method\s*\(\s*(?:HttpMethod\.)?(GET|POST|PUT|DELETE|PATCH|HEAD|OPTIONS)\s*\)\s*\.and\s*\(\s*(?:RequestPredicates\.)?path\s*\(\s*"([^"]*)"\s*\)\s*\)"#,
        )
        .unwrap()
    })
}
fn handler_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*([\w.]*::\w+)\s*\)").unwrap())
}
fn accept_re() -> &'static str {
    r"(?:RequestPredicates\.)?accept\s*\(\s*([\w.]+)\s*\)"
}
fn accept_nest_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(&format!(r"\b{}\s*\.nest\s*\{{", accept_re())).unwrap())
}
fn accept_arg_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(&format!(r"^\s*{}\s*,", accept_re())).unwrap())
}
fn predicate_tail_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(&format!(r"^\s*(?:\.and\(\s*{}\s*\)\s*)?,", accept_re())).unwrap())
}

fn prev_is_ident(code: &str, start: usize) -> bool {
    code.get(..start)
        .and_then(|p| p.chars().next_back())
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[derive(Clone)]
enum EventKind {
    Accept,
    OpenBrace,
    OpenParen,
    Verb,
}

struct Event {
    pos: usize,
    kind: EventKind,
    a: String,
    b: String,
    c: String,
    d: String,
    open_pos: usize,
}

fn java_nest_events(code: &str, events: &mut Vec<Event>) {
    if !code.contains("nest") || !code.contains("path") {
        return;
    }

    static CALL: OnceLock<KindMatcher> = OnceLock::new();
    let language = AstGrepLanguage(tree_sitter_java::LANGUAGE.into());
    let matcher = CALL.get_or_init(|| {
        KindMatcher::try_new("method_invocation", language.clone())
            .expect("valid Java method invocation kind")
    });
    let ast = language.ast_grep(code);
    for call in ast.root().find_all(matcher) {
        if call.field("name").is_none_or(|name| name.text() != "nest") {
            continue;
        }
        let Some(arguments) = call.field("arguments") else {
            continue;
        };
        let mut args = arguments.children().filter(|node| node.is_named());
        let (Some(mut predicate), Some(_)) = (args.next(), args.next()) else {
            continue;
        };
        while predicate.kind() == "method_invocation"
            && predicate
                .field("name")
                .is_some_and(|name| name.text() == "and")
        {
            let Some(left) = predicate.field("object") else {
                break;
            };
            predicate = left;
        }
        if predicate.kind() != "method_invocation"
            || predicate
                .field("name")
                .is_none_or(|name| name.text() != "path")
            || predicate.field("object").is_some_and(|object| {
                let qualifier = object.field("field").unwrap_or(object);
                qualifier.text() != "RequestPredicates"
            })
        {
            continue;
        }
        let Some(path_args) = predicate.field("arguments") else {
            continue;
        };
        let mut path_args = path_args.children().filter(|node| node.is_named());
        let (Some(literal), None) = (path_args.next(), path_args.next()) else {
            continue;
        };
        let text = literal.text();
        let Some(prefix) = text.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
            continue;
        };
        if literal.kind() != "string_literal" || prefix.is_empty() || text.starts_with("\"\"\"") {
            continue;
        }
        let open_pos = arguments.range().start;
        events.push(Event {
            pos: open_pos,
            kind: EventKind::OpenParen,
            a: prefix.to_owned(),
            b: String::new(),
            c: String::new(),
            d: String::new(),
            open_pos,
        });
    }
}

pub fn extract_webflux_functional_routes(lines: &[String]) -> Vec<(usize, String, String, String, String)> {
    extract_webflux_functional_routes_lang(lines, false)
}

fn extract_webflux_functional_routes_lang(
    lines: &[String], is_kotlin: bool,
) -> Vec<(usize, String, String, String, String)> {
    let mut routes = Vec::new();
    let mut prefix_stack: Vec<(String, i32, String)> = Vec::new();
    let mut brace_depth = 0i32;
    let mut paren_depth = 0i32;
    let (code_lines, bracket_lines) = jvm_source_lines_lang(lines, is_kotlin);
    let code = code_lines.join("\n");
    let brackets = bracket_lines.join("\n");
    let newlines: Vec<usize> = code.match_indices('\n').map(|(i, _)| i).collect();

    let mut events = Vec::new();
    for m in accept_nest_re().captures_iter(&code) {
        let whole = m.get(0).unwrap();
        events.push(Event {
            pos: whole.start(),
            kind: EventKind::Accept,
            a: m[1].to_string(),
            b: String::new(),
            c: String::new(),
            d: String::new(),
            open_pos: whole.end() - 1,
        });
    }
    for m in dsl_nest_re().captures_iter(&code) {
        let whole = m.get(0).unwrap();
        let prefix = m.get(1).or_else(|| m.get(2)).map(|g| g.as_str()).unwrap_or("").to_string();
        events.push(Event {
            pos: whole.start(),
            kind: EventKind::OpenBrace,
            a: prefix,
            b: String::new(),
            c: String::new(),
            d: String::new(),
            open_pos: whole.end() - 1,
        });
    }
    if is_kotlin {
        for m in kotlin_call_nest_re().captures_iter(&code) {
            let whole = m.get(0).unwrap();
            let open = whole
                .as_str()
                .find('(')
                .map_or(whole.start(), |offset| whole.start() + offset);
            events.push(Event {
                pos: whole.start(),
                kind: EventKind::OpenParen,
                a: m[1].to_string(),
                b: String::new(),
                c: String::new(),
                d: String::new(),
                open_pos: open,
            });
        }
    } else {
        java_nest_events(&code, &mut events);
    }
    for m in builder_path_re().captures_iter(&code) {
        let whole = m.get(0).unwrap();
        let open = code[whole.start()..].find('(').map(|i| whole.start() + i).unwrap_or(whole.start());
        events.push(Event {
            pos: whole.start(),
            kind: EventKind::OpenParen,
            a: m[1].to_string(),
            b: String::new(),
            c: String::new(),
            d: String::new(),
            open_pos: open,
        });
    }
    for (pattern, composed) in [(webflux_verb_re(), false), (composed_re(), true)] {
        for m in pattern.captures_iter(&code) {
            let whole = m.get(0).unwrap();
            if !composed && prev_is_ident(&code, whole.start()) {
                continue;
            }
            if brackets.get(whole.start()..).and_then(|s| s.chars().next()).is_some_and(|c| c.is_whitespace()) {
                continue;
            }
            let mut handler = String::new();
            let mut accept = String::new();
            let mut pos = whole.end();
            let last = code[..pos].chars().last();
            if last == Some(',') {
                if let Some(pred) = accept_arg_re().captures(&code[pos..]) {
                    accept = pred[1].to_string();
                    pos += pred.get(0).unwrap().end();
                }
            } else if let Some(tail) = predicate_tail_re().captures(&code[pos..]) {
                accept = tail.get(1).map(|g| g.as_str().to_string()).unwrap_or_default();
                pos += tail.get(0).unwrap().end();
            } else if composed {
                continue;
            }
            if let Some(href) = handler_re().captures(&code[pos..]) {
                handler = href[1].to_string();
            }
            events.push(Event {
                pos: whole.start(),
                kind: EventKind::Verb,
                a: m[1].to_string(),
                b: m[2].to_string(),
                c: handler,
                d: accept,
                open_pos: 0,
            });
        }
    }

    events.sort_by_key(|e| e.pos);
    let mut cur_pos = 0usize;

    let advance_to = |target: usize,
                      cur_pos: &mut usize,
                      brace_depth: &mut i32,
                      paren_depth: &mut i32,
                      prefix_stack: &mut Vec<(String, i32, String)>| {
        while *cur_pos < target && *cur_pos < brackets.len() {
            let ch = brackets[*cur_pos..].chars().next().unwrap();
            match ch {
                '{' => *brace_depth += 1,
                '}' => *brace_depth = (*brace_depth - 1).max(0),
                '(' => *paren_depth += 1,
                ')' => *paren_depth = (*paren_depth - 1).max(0),
                _ => {}
            }
            *cur_pos += ch.len_utf8();
            while let Some((skind, close_depth, _)) = prefix_stack.last() {
                let cur = if skind != "paren" { *brace_depth } else { *paren_depth };
                if cur <= *close_depth {
                    prefix_stack.pop();
                } else {
                    break;
                }
            }
        }
    };

    for event in events {
        match event.kind {
            EventKind::OpenBrace | EventKind::Accept => {
                advance_to(event.open_pos, &mut cur_pos, &mut brace_depth, &mut paren_depth, &mut prefix_stack);
                let kind = if matches!(event.kind, EventKind::Accept) { "accept" } else { "brace" };
                prefix_stack.push((kind.into(), brace_depth, event.a));
                advance_to(event.open_pos + 1, &mut cur_pos, &mut brace_depth, &mut paren_depth, &mut prefix_stack);
            }
            EventKind::OpenParen => {
                advance_to(event.open_pos, &mut cur_pos, &mut brace_depth, &mut paren_depth, &mut prefix_stack);
                prefix_stack.push(("paren".into(), paren_depth, event.a));
                advance_to(event.open_pos + 1, &mut cur_pos, &mut brace_depth, &mut paren_depth, &mut prefix_stack);
            }
            EventKind::Verb => {
                advance_to(event.pos, &mut cur_pos, &mut brace_depth, &mut paren_depth, &mut prefix_stack);
                let mut prefix = String::new();
                let mut accept = event.d;
                for (scope, _, seg) in &prefix_stack {
                    if scope == "accept" {
                        if accept.is_empty() {
                            accept = seg.clone();
                        }
                        continue;
                    }
                    prefix = if prefix.is_empty() {
                        seg.clone()
                    } else {
                        join_spring_paths(&prefix, seg)
                    };
                }
                let full_path = join_spring_paths(&prefix, &event.b);
                let lineno = newlines.partition_point(|&v| v <= event.pos) + 1;
                routes.push((lineno, event.a, full_path, event.c, accept));
            }
        }
    }
    routes
}

pub struct SpringBootAdapter;

struct SpringFile {
    rel: String,
    service: String,
    package: String,
    members: Vec<JavaMember>,
    functional_routes: Vec<RouteDef>,
}

impl SpringBootAdapter {
    pub fn name(&self) -> &'static str {
        "spring"
    }

    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        files.java_files.iter().any(|fp| {
            let txt = cache.read_text(fp);
            SPRING_HINT_TOKENS.iter().any(|tok| txt.contains(tok))
        })
    }

    pub fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        let mut facts = LayerFacts::default();
        let constants = index_kotlin_string_constants(&files.java_files, cache);
        let mut spring_files = Vec::new();
        let mut published_contracts: HashMap<String, BTreeSet<String>> = HashMap::new();
        for fp in &files.java_files {
            let txt = cache.read_text(fp);
            let has_mapping = mapping_re().is_match(&txt);
            let has_functional = WEBFLUX_ROUTER_HINT_TOKENS
                .iter()
                .any(|tok| txt.contains(tok));
            let has_controller = txt.contains("@Controller")
                || txt.contains("RestController")
                || txt.contains(".Controller");
            if !has_mapping && !has_functional && !has_controller {
                continue;
            }
            let rel = rel_path(fp, root);
            let svc = route_service_for(&rel, config);
            let lines = cache.shared_lines(fp);
            let is_kotlin = fp.ends_with(".kt");
            let mut file = SpringFile {
                rel,
                service: svc,
                package: String::new(),
                members: Vec::new(),
                functional_routes: Vec::new(),
            };
            if has_mapping || has_controller {
                let imports = if !constants.is_empty() && is_kotlin {
                    Some(kotlin_mapping_imports(&lines, &constants))
                } else {
                    None
                };
                file.members = iter_java_members_lang(&lines, false, imports.as_ref(), is_kotlin);
                let (_, masked) = jvm_source_lines_lang(&lines, is_kotlin);
                let package = JvmPackage::from_lines(&masked);
                file.package = package.name.to_owned();
                for member in file
                    .members
                    .iter()
                    .filter(|m| m.kind != "method" && m.kind != "fn" && is_controller(m))
                {
                    for ty in implemented_contracts(&masked, member, is_kotlin) {
                        published_contracts
                            .entry(package.resolve(ty))
                            .or_default()
                            .insert(file.service.clone());
                    }
                }
                if !has_mapping {
                    file.members.clear();
                }
            }
            if has_functional {
                for (order, (rlineno, verb, full_path, handler, accept)) in
                    extract_webflux_functional_routes_lang(&lines, is_kotlin)
                        .into_iter()
                        .enumerate()
                {
                    let mut route = RouteDef::new(
                        &verb,
                        &full_path,
                        normalize_api_path(&full_path),
                        &file.rel,
                        rlineno,
                    );
                    route.handler = handler;
                    route.accept = accept;
                    route.order = (order + 1) as i64;
                    route.service = file.service.clone();
                    file.functional_routes.push(route);
                }
            }
            spring_files.push(file);
        }
        for SpringFile {
            rel,
            service,
            package,
            members,
            functional_routes,
        } in spring_files
        {
            let controllers: HashSet<_> = members
                .iter()
                .filter(|m| is_controller(m))
                .map(|m| m.name.as_str())
                .collect();
            let interfaces: HashSet<_> = members
                .iter()
                .filter(|m| m.kind == "interface")
                .map(|m| m.name.as_str())
                .collect();
            let local_services = [service.as_str()];
            for member in members.iter().filter(|m| m.kind == "method") {
                let owner = member.name.rsplit_once('.').map_or("", |(owner, _)| owner);
                let inherited_services: Vec<_> = if interfaces.contains(owner) {
                    published_contracts
                        .get(&local_type(&package, owner))
                        .into_iter()
                        .flatten()
                        .map(String::as_str)
                        .collect()
                } else {
                    Vec::new()
                };
                for (ann_lineno, ann_text) in &member.ann_entries {
                    let services = if exchange_mapping_re().is_match(ann_text)
                        && !controllers.contains(owner)
                    {
                        inherited_services.as_slice()
                    } else {
                        &local_services
                    };
                    if services.is_empty() {
                        continue;
                    }
                    let specs = extract_spring_mapping_specs(ann_text, None);
                    if specs.is_empty() {
                        continue;
                    }
                    let mut unresolved = Vec::new();
                    let mut seen = HashSet::new();
                    for path in member
                        .class_prefixes
                        .iter()
                        .chain(specs.iter().map(|(_, p)| p))
                    {
                        if let SpringPath::Unresolved(expr) = path
                            && seen.insert(expr.clone())
                        {
                            unresolved.push(expr.clone());
                        }
                    }
                    if !unresolved.is_empty() {
                        facts.unresolved_routes.push(UnresolvedRoute {
                            file: rel.clone(),
                            line: *ann_lineno,
                            enclosing_fn: member.name.clone(),
                            expressions: unresolved,
                        });
                    }
                    for (verb, subpath) in &specs {
                        for prefix in &member.class_prefixes {
                            let (Some(p), Some(s)) = (prefix.as_literal(), subpath.as_literal())
                            else {
                                continue;
                            };
                            let full_path = join_spring_paths(p, s);
                            for &service in services {
                                let mut route = RouteDef::new(
                                    verb,
                                    &full_path,
                                    normalize_api_path(&full_path),
                                    &rel,
                                    *ann_lineno,
                                );
                                route.handler = member.name.clone();
                                route.service = service.to_owned();
                                facts.routes.push(route);
                            }
                        }
                    }
                }
            }
            facts.routes.extend(functional_routes);
        }
        facts
    }
}
