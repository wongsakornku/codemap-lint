use regex::Regex;
use serde_json::json;
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::common::{normalize_api_path, route_service_for};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::java_spring::{
    extract_spring_mapping_specs, index_kotlin_string_constants, iter_java_members, join_spring_paths,
    jvm_source_lines, kotlin_mapping_imports, SpringPath,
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
fn dsl_nest_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?:"([^"\n]+)"|\bpath\(\s*"([^"]+)"\s*\))\s*\.nest\s*\{"#).unwrap())
}
fn java_nest_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\bnest\s*\(\s*(?:RequestPredicates\.)?path\(\s*"([^"]+)"\s*\)"#).unwrap())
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

pub fn extract_webflux_functional_routes(lines: &[String]) -> Vec<(usize, String, String, String, String)> {
    let mut routes = Vec::new();
    let mut prefix_stack: Vec<(String, i32, String)> = Vec::new();
    let mut brace_depth = 0i32;
    let mut paren_depth = 0i32;
    let (code_lines, bracket_lines) = jvm_source_lines(lines);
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
    for m in java_nest_re().captures_iter(&code) {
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

    pub fn extract_facts(&self, files: &DiscoveredFiles, root: &Path, cache: &mut FileCache, config: &ProjectConfig) -> LayerFacts {
        let mut facts = LayerFacts::default();
        let constants = index_kotlin_string_constants(&files.java_files, cache);
        for fp in &files.java_files {
            let txt = cache.read_text(fp);
            let has_mapping = mapping_re().is_match(&txt);
            let has_functional = WEBFLUX_ROUTER_HINT_TOKENS.iter().any(|tok| txt.contains(tok));
            if !has_mapping && !has_functional {
                continue;
            }
            let rel = rel_path(fp, root);
            let svc = route_service_for(&rel, config);
            let lines = cache.read_lines(fp);
            if has_mapping {
                let imports = if !constants.is_empty() && fp.ends_with(".kt") {
                    Some(kotlin_mapping_imports(&lines, &constants))
                } else {
                    None
                };
                for member in iter_java_members(&lines, false, imports.as_ref()) {
                    if member.kind != "method" || member.ann_entries.is_empty() {
                        continue;
                    }
                    for (ann_lineno, ann_text) in &member.ann_entries {
                        let specs = extract_spring_mapping_specs(ann_text, None);
                        if specs.is_empty() {
                            continue;
                        }
                        let mut unresolved = Vec::new();
                        let mut seen = std::collections::HashSet::new();
                        for path in member.class_prefixes.iter().chain(specs.iter().map(|(_, p)| p)) {
                            if let SpringPath::Unresolved(expr) = path
                                && seen.insert(expr.clone()) {
                                    unresolved.push(expr.clone());
                                }
                        }
                        if !unresolved.is_empty() {
                            facts.unresolved_routes.push(json!({
                                "file": rel,
                                "line": ann_lineno,
                                "fn": member.name,
                                "expressions": unresolved,
                            }));
                        }
                        for (verb, subpath) in &specs {
                            for prefix in &member.class_prefixes {
                                let (Some(p), Some(s)) = (prefix.as_literal(), subpath.as_literal()) else { continue };
                                let full_path = join_spring_paths(p, s);
                                let mut route = RouteDef::new(verb, &full_path, normalize_api_path(&full_path), &rel, *ann_lineno);
                                route.handler = member.name.clone();
                                route.service = svc.clone();
                                facts.routes.push(route);
                            }
                        }
                    }
                }
            }
            if has_functional {
                for (order, (rlineno, verb, full_path, handler, accept)) in extract_webflux_functional_routes(&lines).into_iter().enumerate() {
                    let mut route = RouteDef::new(&verb, &full_path, normalize_api_path(&full_path), &rel, rlineno);
                    route.handler = handler;
                    route.accept = accept;
                    route.order = (order + 1) as i64;
                    route.service = svc.clone();
                    facts.routes.push(route);
                }
            }
        }
        facts
    }
}
