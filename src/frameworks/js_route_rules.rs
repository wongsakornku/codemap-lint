use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

use ast_grep_core::matcher::KindMatcher;
use ast_grep_core::tree_sitter::{LanguageExt, StrDoc};
use ast_grep_core::{Node, Pattern};

use crate::constants::HTTP_VERBS;
use crate::frameworks::ast_grep::AstGrepLanguage;
use crate::frameworks::common::normalize_api_path;
use crate::models::{ConfidenceLevel, RouteDef};
use crate::parsers::js_source::{JsSource, is_identifier};

#[derive(Clone, Copy)]
pub(super) enum RouteLanguage {
    JavaScript,
    TypeScript,
}

pub(super) fn language(path: &str) -> Option<RouteLanguage> {
    match Path::new(path).extension()?.to_str()? {
        "js" | "mjs" | "cjs" => Some(RouteLanguage::JavaScript),
        "ts" | "mts" | "cts" => Some(RouteLanguage::TypeScript),
        _ => None,
    }
}

static JAVASCRIPT_PATTERNS: OnceLock<(Pattern, KindMatcher)> = OnceLock::new();
static TYPESCRIPT_PATTERNS: OnceLock<(Pattern, KindMatcher)> = OnceLock::new();

pub(super) fn scan(lang: RouteLanguage, text: &str, rel: &str, svc: &str, out: &mut Vec<RouteDef>) {
    if !text.contains("koa-router") && !text.contains("@koa/router") && !text.contains("elysia") {
        return;
    }

    let js = JsSource::new(text);
    let bindings = js.bindings(false);
    let koa_constructors = bindings
        .iter()
        .filter(|binding| matches!(binding.module.as_str(), "@koa/router" | "koa-router"))
        .map(|binding| binding.local.as_str())
        .collect();
    let koa_positions = koa_receiver_positions(&js, &koa_constructors);
    let elysia_constructors: HashSet<_> = bindings
        .iter()
        .filter(|binding| {
            binding.module == "elysia" && matches!(binding.member.as_str(), "default" | "Elysia")
        })
        .map(|binding| binding.local.as_str())
        .collect();
    if koa_positions.is_empty() && elysia_constructors.is_empty() {
        return;
    }

    let (patterns, grammar) = match lang {
        RouteLanguage::JavaScript => (&JAVASCRIPT_PATTERNS, tree_sitter_javascript::LANGUAGE),
        RouteLanguage::TypeScript => (
            &TYPESCRIPT_PATTERNS,
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        ),
    };
    let lang = AstGrepLanguage(grammar.into());
    let (route_call, declarator) = patterns.get_or_init(|| {
        (
            Pattern::try_new("$ROUTER.$METHOD($$$ARGS)", lang.clone())
                .expect("valid route call pattern"),
            KindMatcher::try_new("variable_declarator", lang.clone())
                .expect("valid variable declaration kind"),
        )
    });
    let ast = lang.ast_grep(text);
    let root = ast.root();
    let mut elysia_receivers = HashSet::new();
    if !elysia_constructors.is_empty() {
        for declaration in root.find_all(declarator) {
            if let (Some(name), Some(value)) =
                (declaration.field("name"), declaration.field("value"))
                && name.kind() == "identifier"
                && is_elysia_receiver(value, &elysia_constructors, &elysia_receivers)
            {
                elysia_receivers.insert(name.text().into_owned());
            }
        }
    }

    for call in root.find_all(route_call) {
        let env = call.get_env();
        let (Some(receiver), Some(method)) = (env.get_match("ROUTER"), env.get_match("METHOD"))
        else {
            continue;
        };
        let method_text = method.text();
        let verb = method_text.to_ascii_uppercase();
        if !method_text.bytes().all(|byte| byte.is_ascii_lowercase())
            || (verb != "ALL" && !HTTP_VERBS.contains(&verb.as_str()))
        {
            continue;
        }
        let receiver_start = receiver.range().start;
        let line_start = text[..receiver_start].rfind('\n').map_or(0, |idx| idx + 1);
        let is_koa = receiver.kind() == "identifier"
            && koa_positions
                .contains(&(receiver.start_pos().line() + 1, receiver_start - line_start));
        if !is_koa && !is_elysia_receiver(receiver.clone(), &elysia_constructors, &elysia_receivers)
        {
            continue;
        }
        let Some(path) = env
            .get_multiple_matches("ARGS")
            .into_iter()
            .find(|arg| arg.is_named() && arg.kind() != "comment")
        else {
            continue;
        };
        if path.is_missing()
            || !matches!(path.kind().as_ref(), "string" | "template_string")
            || path
                .children()
                .any(|child| child.kind() == "template_substitution")
        {
            continue;
        }
        let literal = path.text();
        if literal.as_bytes().first() != literal.as_bytes().last() {
            continue;
        }
        let Some(raw) = literal
            .get(1..literal.len().saturating_sub(1))
            .filter(|s| s.starts_with('/'))
        else {
            continue;
        };
        let method = if verb == "ALL" { "ANY" } else { &verb };
        let line = path.start_pos().line() + 1;
        let mut route = RouteDef::new(method, raw, normalize_api_path(raw), rel, line);
        route.service = svc.to_string();
        route.confidence = ConfidenceLevel::Medium;
        out.push(route);
    }
}

fn is_elysia_receiver(
    mut node: Node<'_, StrDoc<AstGrepLanguage>>,
    constructors: &HashSet<&str>,
    receivers: &HashSet<String>,
) -> bool {
    loop {
        match node.kind().as_ref() {
            "new_expression" => {
                return node
                    .field("constructor")
                    .is_some_and(|ctor| constructors.contains(ctor.text().as_ref()));
            }
            "identifier" => return receivers.contains(node.text().as_ref()),
            "call_expression" => {
                let Some(object) = node
                    .field("function")
                    .and_then(|callee| callee.field("object"))
                else {
                    return false;
                };
                node = object;
            }
            _ => return false,
        }
    }
}

fn koa_receiver_positions(js: &JsSource, constructors: &HashSet<&str>) -> HashSet<(usize, usize)> {
    if constructors.is_empty() {
        return HashSet::new();
    }
    let mut receivers = HashSet::new();
    for (index, token) in js.tokens.iter().enumerate() {
        if !matches!(token.text.as_str(), "const" | "let" | "var")
            || !is_identifier(js.text(index + 1))
        {
            continue;
        }
        let mut assign = index + 2;
        if js.text(assign) == ":" {
            while js.tokens.get(assign).is_some_and(|t| t.line == token.line)
                && !matches!(js.text(assign), "=" | ";")
            {
                assign += 1;
            }
        }
        if js.text(assign) != "=" {
            continue;
        }
        let constructor = assign + 1 + usize::from(js.text(assign + 1) == "new");
        let mut after_ctor = constructor + 1;
        if js.text(after_ctor) == "<" {
            let mut depth = 1i32;
            while depth != 0 && !matches!(js.text(after_ctor + 1), "" | ";") {
                after_ctor += 1;
                depth += (js.text(after_ctor) == "<") as i32 - (js.text(after_ctor) == ">") as i32;
            }
            after_ctor += 1;
        }
        if constructors.contains(js.text(constructor))
            && (js.text(after_ctor) == "("
                || js.words_are(after_ctor, after_ctor + 3, &[".", "default", "("]))
        {
            receivers.insert(js.text(index + 1));
        }
    }
    js.tokens
        .iter()
        .enumerate()
        .filter(|(index, token)| {
            receivers.contains(token.text.as_str()) && js.text(index + 1) == "."
        })
        .map(|(_, token)| (token.line, token.column))
        .collect()
}
