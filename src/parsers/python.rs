use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use rustpython_parser::ast::{self, Constant, Expr, Ranged, Stmt};

use crate::cache::FileCache;
use crate::constants::HTTP_VERBS;
use crate::discovery::rel_path;
use crate::frameworks::common::normalize_api_path;
use crate::frameworks::fastapi::fastapi_route_label_from_decorators;
use crate::frameworks::flask::flask_route_label_from_decorators;
use crate::models::{ApiCall, ConfigRead, LayerFacts, Location, OutlineItem, ProjectConfig, RouteDef};
use crate::parsers::common::{cap_outline_text, cap_results, collapse_ws, enclosing_fn, exact_text_pattern, sub_limit, SymbolQuery};
use crate::parsers::py_ast::{call_name, const_str, ident, is_const_name, visit_nested_func_defs, walk_calls, walk_calls_in_scope, PyModule};

fn env_read() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?:os\.environ\.get|os\.environ\.setdefault|os\.getenv|ENV_VARS\.get|_env_\w*|os\.environ\[)\(?\s*["']([A-Z][A-Z0-9_]*)["']"#).unwrap()
    })
}
fn dict_get() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?:\b[A-Za-z_][A-Za-z0-9_]*|\))\.get\(\s*["']([a-zA-Z0-9_]+)["']"#).unwrap())
}
fn top_def() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:async\s+def|def|class)\s+([A-Za-z_][A-Za-z0-9_]*)\b").unwrap())
}
fn sql_hint() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\b(?:SELECT|INSERT\s+INTO|UPDATE|DELETE\s+FROM|CREATE\s+(?:TABLE|INDEX)|ALTER\s+TABLE|PRAGMA|WHERE|ORDER\s+BY)\b|^\s*(?:AND|OR)\s").unwrap()
    })
}

fn strip_py_comment(line: &str) -> String {
    let mut in_sq = false;
    let mut in_dq = false;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if in_sq || in_dq {
            if ch == '\\' && i + 1 < chars.len() {
                i += 2;
                continue;
            }
            if (in_sq && ch == '\'') || (in_dq && ch == '"') {
                in_sq = false;
                in_dq = false;
            }
        } else if ch == '\'' {
            in_sq = true;
        } else if ch == '"' {
            in_dq = true;
        } else if ch == '#' {
            return chars[..i].iter().collect();
        }
        i += 1;
    }
    line.to_string()
}

fn route_label(decorators: &[Expr]) -> String {
    let fastapi = fastapi_route_label_from_decorators(decorators);
    if !fastapi.is_empty() {
        fastapi
    } else {
        flask_route_label_from_decorators(decorators)
    }
}

fn first_py_doc_line(body: &[Stmt]) -> String {
    let Some(Stmt::Expr(expr_stmt)) = body.first() else {
        return String::new();
    };
    let Some(doc) = const_str(&expr_stmt.value) else {
        return String::new();
    };
    for line in doc.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            return cap_outline_text(trimmed, 140);
        }
    }
    String::new()
}

fn python_fn_signature(source: &str, range: rustpython_parser::ast::text_size::TextRange, is_async: bool) -> String {
    let mut start = usize::from(range.start()).min(source.len());
    let mut end = usize::from(range.end()).min(source.len());
    while start < source.len() && !source.is_char_boundary(start) {
        start += 1;
    }
    while end > start && !source.is_char_boundary(end) {
        end -= 1;
    }
    let slice = &source[start..end];
    let bytes = slice.as_bytes();
    // Locate the `def` header line (skip decorators if range includes them).
    let mut pos = 0usize;
    let mut paren_open = None;
    while pos < bytes.len() {
        let line_start = pos;
        let line_end = bytes[pos..].iter().position(|&b| b == b'\n').map_or(bytes.len(), |off| pos + off);
        let trimmed = slice[line_start..line_end].trim_start();
        if trimmed.starts_with("def ") || trimmed.starts_with("async def ") {
            let offset = line_start + (slice[line_start..line_end].len() - trimmed.len());
            if let Some(rel_paren) = slice[offset..].find('(') {
                paren_open = Some(offset + rel_paren);
            }
            break;
        }
        pos = line_end.saturating_add(1);
    }
    let Some(open_pos) = paren_open else {
        return String::new();
    };
    let mut i = open_pos;
    let mut paren_depth = 0usize;
    let mut in_quote: Option<u8> = None;
    let mut triple = false;
    let mut close_pos = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if triple && i + 2 < bytes.len() && b == q && bytes[i + 1] == q && bytes[i + 2] == q {
                in_quote = None;
                triple = false;
                i += 3;
                continue;
            }
            if !triple && b == q {
                in_quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'\'' || b == b'"' {
            if i + 2 < bytes.len() && bytes[i + 1] == b && bytes[i + 2] == b {
                in_quote = Some(b);
                triple = true;
                i += 3;
                continue;
            }
            in_quote = Some(b);
            triple = false;
            i += 1;
            continue;
        }
        if b == b'(' {
            paren_depth += 1;
        } else if b == b')' {
            paren_depth -= 1;
            if paren_depth == 0 {
                close_pos = Some(i);
                break;
            }
        }
        i += 1;
    }
    let Some(close_pos) = close_pos else {
        return String::new();
    };
    // Strip inline comments inside params cleanly while collapsing whitespace.
    let raw_params = &slice[open_pos + 1..close_pos];
    let mut cleaned_params = String::with_capacity(raw_params.len());
    for line in raw_params.lines() {
        let stripped = strip_py_comment(line);
        let t = stripped.trim();
        if !t.is_empty() {
            if !cleaned_params.is_empty() && !cleaned_params.ends_with('(') && !t.starts_with(',') && !t.starts_with(')') {
                cleaned_params.push(' ');
            }
            cleaned_params.push_str(t);
        }
    }
    let params_norm = collapse_ws(&cleaned_params).trim_end_matches(',').trim().to_string();
    let mut sig = if is_async {
        format!("async ({params_norm})")
    } else {
        format!("({params_norm})")
    };

    // Scan optional return annotation `-> ...:` at top level.
    let mut j = close_pos + 1;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j + 1 < bytes.len() && bytes[j] == b'-' && bytes[j + 1] == b'>' {
        j += 2;
        let ret_start = j;
        let mut depth = 0usize;
        let mut q: Option<u8> = None;
        let mut ret_end = None;
        while j < bytes.len() {
            let b = bytes[j];
            if let Some(ch) = q {
                if b == b'\\' && j + 1 < bytes.len() {
                    j += 2;
                    continue;
                }
                if b == ch {
                    q = None;
                }
            } else {
                match b {
                    b'\'' | b'"' => q = Some(b),
                    b'#' => {
                        while j < bytes.len() && bytes[j] != b'\n' {
                            j += 1;
                        }
                        continue;
                    }
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                    b':' if depth == 0 => {
                        ret_end = Some(j);
                        break;
                    }
                    _ => {}
                }
            }
            j += 1;
        }
        if let Some(re) = ret_end {
            let ret_raw = &slice[ret_start..re];
            let mut ret_clean = String::new();
            for line in ret_raw.lines() {
                let s = strip_py_comment(line);
                let t = s.trim();
                if !t.is_empty() {
                    if !ret_clean.is_empty() {
                        ret_clean.push(' ');
                    }
                    ret_clean.push_str(t);
                }
            }
            let ret_norm = collapse_ws(&ret_clean);
            if !ret_norm.is_empty() {
                sig.push_str(" -> ");
                sig.push_str(&ret_norm);
            }
        }
    }
    cap_outline_text(&sig, 140)
}

pub fn outline_python_with_detail(abs_path: &str, cache: &mut FileCache, detail: &str) -> Vec<OutlineItem> {
    outline_python_items(abs_path, cache, detail, false, false, &[])
}

fn add_literal_emits(item: &mut OutlineItem, body: &[Stmt], include_emits: bool) {
    if !include_emits || item.extra.is_empty() {
        return;
    }
    let mut calls = Vec::new();
    walk_calls_in_scope::<false>(body, &mut calls);
    let mut seen = HashSet::new();
    for call in calls {
        if call_name(&call.func) == "emit"
            && let Some(event) = call.args.first().and_then(const_str)
            && !event.is_empty()
            && !event.chars().any(char::is_control)
            && seen.insert(event)
        {
            item.emits.push(event.to_owned());
        }
    }
}

pub(crate) fn outline_python_items(
    abs_path: &str,
    cache: &mut FileCache,
    detail: &str,
    include_emits: bool,
    include_signatures: bool,
    routes: &[RouteDef],
) -> Vec<OutlineItem> {
    let Some(module) = cache.parse_ast(abs_path) else { return Vec::new() };
    let include_emits = include_emits && module.source.contains("emit");
    let want_sig = include_signatures || matches!(detail, "signatures" | "docs");
    let want_doc = detail == "docs";
    let want_const = detail != "signatures";
    let mut items = Vec::new();
    let mut labels = HashMap::<usize, Vec<String>>::new();
    for route in routes.iter().filter(|route| route.handler_line > 0) {
        let label = format!("{} {}", route.method, route.path);
        let choices = labels.entry(route.handler_line).or_default();
        if !choices.contains(&label) {
            choices.push(label);
        }
    }
    let append_function = |out: &mut Vec<OutlineItem>, stmt: &Stmt, class: Option<&str>| {
        let (name, range, decorators, body, is_async) = match stmt {
            Stmt::FunctionDef(f) => (ident(&f.name), f.range, &f.decorator_list, &f.body, false),
            Stmt::AsyncFunctionDef(f) => (ident(&f.name), f.range, &f.decorator_list, &f.body, true),
            _ => return,
        };
        let start = module.line_of(range);
        let (kind, name) = class.map_or_else(|| ("fn", name.into()), |class| ("method", format!("{class}.{name}")));
        let mut item = OutlineItem::new(kind, name, start, module.end_line_of(range));
        item.extra = route_label(decorators);
        if want_sig {
            item.signature = python_fn_signature(&module.source, range, is_async);
        }
        if want_doc {
            item.doc = first_py_doc_line(body);
        }
        if let Some(labels) = labels.get(&start) {
            item.extra.clone_from(&labels[0]);
            add_literal_emits(&mut item, body, include_emits);
            out.extend(labels.iter().map(|label| {
                let mut route = item.clone();
                route.extra.clone_from(label);
                route
            }));
        } else {
            add_literal_emits(&mut item, body, include_emits);
            out.push(item);
        }
    };
    for stmt in &module.suite {
        match stmt {
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) => append_function(&mut items, stmt, None),
            Stmt::ClassDef(c) => {
                let mut cls_item = OutlineItem::new("class", ident(&c.name), module.line_of(c.range), module.end_line_of(c.range));
                if want_doc {
                    cls_item.doc = first_py_doc_line(&c.body);
                }
                items.push(cls_item);
                for sub in &c.body {
                    append_function(&mut items, sub, Some(ident(&c.name)));
                }
            }
            Stmt::Assign(a) if want_const => {
                for t in &a.targets {
                    if let Expr::Name(n) = t
                        && is_const_name(ident(&n.id)) {
                            items.push(OutlineItem::new("const", ident(&n.id), module.line_of(a.range), module.end_line_of(a.range)));
                        }
                }
            }
            Stmt::AnnAssign(a) if want_const => {
                if let Expr::Name(n) = a.target.as_ref()
                    && is_const_name(ident(&n.id)) {
                        items.push(OutlineItem::new("const", ident(&n.id), module.line_of(a.range), module.end_line_of(a.range)));
                    }
            }
            Stmt::TypeAlias(ta) => {
                if let Expr::Name(n) = ta.name.as_ref() {
                    items.push(OutlineItem::new("type", ident(&n.id), module.line_of(ta.range), module.end_line_of(ta.range)));
                }
            }
            _ => {}
        }
    }
    if !labels.is_empty() {
        let emitted: HashSet<_> = items.iter().map(|item| item.start_line).collect();
        if labels.keys().any(|line| !emitted.contains(line)) {
            // Local router factories can define endpoints inside their function body.
            visit_nested_func_defs(&module.suite, &mut |stmt, _| {
                use rustpython_parser::ast::Ranged;
                let line = module.line_of(stmt.range());
                if labels.contains_key(&line) && !emitted.contains(&line) {
                    append_function(&mut items, stmt, None);
                }
            });
            items.sort_by_key(|item| item.start_line);
        }
    }
    items
}

type RouteLabelFn<'a> = dyn Fn(&[String], usize) -> String + 'a;
type StrCandidate = ((usize, usize), usize, String, Vec<String>);

pub fn outline_python(abs_path: &str, cache: &mut FileCache, _route_label_fn: Option<&RouteLabelFn<'_>>) -> Vec<OutlineItem> {
    outline_python_with_detail(abs_path, cache, "structure")
}

pub fn fastapi_or_flask_route_label(_lines: &[String], _def_idx: usize) -> String {
    String::new()
}

fn fn_spans_from_module(module: &PyModule) -> Vec<(usize, usize, String)> {
    let mut spans = Vec::new();
    fn rec(module: &PyModule, stmts: &[Stmt], spans: &mut Vec<(usize, usize, String)>) {
        for stmt in stmts {
            match stmt {
                Stmt::FunctionDef(f) => {
                    spans.push((module.line_of(f.range), module.end_line_of(f.range), ident(&f.name).to_string()));
                    rec(module, &f.body, spans);
                }
                Stmt::AsyncFunctionDef(f) => {
                    spans.push((module.line_of(f.range), module.end_line_of(f.range), ident(&f.name).to_string()));
                    rec(module, &f.body, spans);
                }
                Stmt::ClassDef(c) => rec(module, &c.body, spans),
                Stmt::For(s) => { rec(module, &s.body, spans); rec(module, &s.orelse, spans); }
                Stmt::AsyncFor(s) => { rec(module, &s.body, spans); rec(module, &s.orelse, spans); }
                Stmt::While(s) => { rec(module, &s.body, spans); rec(module, &s.orelse, spans); }
                Stmt::If(s) => { rec(module, &s.body, spans); rec(module, &s.orelse, spans); }
                Stmt::With(s) => rec(module, &s.body, spans),
                Stmt::AsyncWith(s) => rec(module, &s.body, spans),
                Stmt::Try(s) => {
                    rec(module, &s.body, spans);
                    for h in &s.handlers {
                        let ast::ExceptHandler::ExceptHandler(h) = h;
                        rec(module, &h.body, spans);
                    }
                    rec(module, &s.orelse, spans);
                    rec(module, &s.finalbody, spans);
                }
                Stmt::TryStar(s) => {
                    rec(module, &s.body, spans);
                    for h in &s.handlers {
                        let ast::ExceptHandler::ExceptHandler(h) = h;
                        rec(module, &h.body, spans);
                    }
                    rec(module, &s.orelse, spans);
                    rec(module, &s.finalbody, spans);
                }
                Stmt::Match(s) => {
                    for case in &s.cases {
                        rec(module, &case.body, spans);
                    }
                }
                _ => {}
            }
        }
    }
    rec(module, &module.suite, &mut spans);
    spans.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    spans
}

pub fn py_fn_spans(fp: &str, cache: &mut FileCache) -> Vec<(usize, usize, String)> {
    cache.parse_ast(fp).map(|m| fn_spans_from_module(&m)).unwrap_or_default()
}

fn match_name(cand: &str, query: &str, query_lower: &str, exact: bool, case_sensitive: bool) -> bool {
    if case_sensitive {
        if exact { cand == query } else { cand.contains(query) }
    } else if exact {
        if query.is_ascii() && cand.is_ascii() {
            cand.eq_ignore_ascii_case(query)
        } else {
            cand.to_lowercase() == query_lower
        }
    } else if query_lower.is_ascii() && cand.is_ascii() {
        let qbytes = query_lower.as_bytes();
        cand.len() >= qbytes.len() && cand.as_bytes().windows(qbytes.len()).any(|w| w.eq_ignore_ascii_case(qbytes))
    } else {
        cand.to_lowercase().contains(query_lower)
    }
}

fn is_sql_text_const(value: &str) -> bool {
    sql_hint().is_match(value)
}

fn joined_sql(expr: &ast::ExprJoinedStr) -> bool {
    let parts: Vec<&str> = expr.values.iter().filter_map(const_str).collect();
    sql_hint().is_match(&parts.join(" "))
}

pub fn find_python_symbols(
    search: SymbolQuery<'_>,
    files: &[String],
    root: &Path,
    cache: &mut FileCache,
    exclude_dict_keys: &HashSet<String>,
    covered_locs: &mut HashSet<(String, usize)>,
) -> Value {
    let SymbolQuery { query, limit, exact, case_sensitive } = search;
    let q = query.to_lowercase();
    let text_pat = if exact { Some(exact_text_pattern(query, case_sensitive)) } else { None };
    static IS_WORD_RE: OnceLock<Regex> = OnceLock::new();
    let is_word = IS_WORD_RE.get_or_init(|| Regex::new(r"^\w+$").unwrap()).is_match(query);
    let word_pat = if is_word {
        let flags = if case_sensitive { "" } else { "(?i)" };
        Some(if exact {
            Regex::new(&format!(r"{flags}(?:^|[^\w]){}(?:[^\w]|$)", regex::escape(query))).unwrap()
        } else {
            Regex::new(&format!(r"{flags}(?:^|[^\w])[\w]*{}[\w]*(?:[^\w]|$)", regex::escape(query))).unwrap()
        })
    } else {
        None
    };
    let mut defs = Vec::new();
    let mut calls = Vec::new();
    let mut attrs = Vec::new();
    let mut dict_keys = Vec::new();
    let mut imports = Vec::new();
    let mut sql_refs = Vec::new();
    let mut const_refs = Vec::new();
    let mut args = Vec::new();
    let mut strs = Vec::new();
    let mut seen_defs = HashSet::new();
    let mut seen_calls = HashSet::new();
    let mut seen_consts = HashSet::new();
    let mut seen_attrs = HashSet::new();
    let mut seen_dkeys = HashSet::new();
    let mut seen_imports = HashSet::new();
    let mut seen_sql = HashSet::new();
    let mut seen_strs = HashSet::new();

    cache.prepare_py_ast(files);
    for fp in files {
        let Some(module) = cache.parse_ast(fp) else { continue };
        let rel = rel_path(fp, root);
        let mut const_def_lines = HashSet::new();
        for top in &module.suite {
            let mut targets = Vec::new();
            match top {
                Stmt::Assign(a) => {
                    for t in &a.targets {
                        if let Expr::Name(n) = t {
                            targets.push((ident(&n.id).to_string(), module.line_of(a.range)));
                        }
                    }
                }
                Stmt::AnnAssign(a) => {
                    if let Expr::Name(n) = a.target.as_ref() {
                        targets.push((ident(&n.id).to_string(), module.line_of(a.range)));
                    }
                }
                _ => {}
            }
            for (cname, clino) in targets {
                if is_const_name(&cname) && match_name(&cname, query, &q, exact, case_sensitive) {
                    if seen_defs.insert((rel.clone(), clino, cname.clone())) {
                        defs.push(json!({"name": cname, "kind": "Const", "file": rel, "line": clino}));
                    }
                    const_def_lines.insert((clino, cname));
                }
            }
        }

        let mut call_attr_locs = HashSet::new();
        let mut raw_attrs = Vec::new();
        let mut consumed: HashSet<(usize, usize)> = HashSet::new();
        let mut str_candidates: Vec<StrCandidate> = Vec::new();

        {
            let mut ctx = PyFindCtx {
                query,
                query_lower: &q,
                exact,
                case_sensitive,
                rel: &rel,
                word_pat: word_pat.as_ref(),
                excl: exclude_dict_keys,
                const_def_lines: &const_def_lines,
                defs: &mut defs,
                calls: &mut calls,
                args: &mut args,
                const_refs: &mut const_refs,
                raw_attrs: &mut raw_attrs,
                call_attr_locs: &mut call_attr_locs,
                dict_keys: &mut dict_keys,
                seen_defs: &mut seen_defs,
                seen_calls: &mut seen_calls,
                seen_consts: &mut seen_consts,
                seen_dkeys: &mut seen_dkeys,
                imports: &mut imports,
                seen_imports: &mut seen_imports,
                sql_refs: &mut sql_refs,
                seen_sql: &mut seen_sql,
                consumed: &mut consumed,
                str_candidates: &mut str_candidates,
            };
            ctx.walk_stmts(&module, &module.suite, "");
        }

        for (rkey, lineno, display, parts) in str_candidates {
            if consumed.contains(&rkey) {
                continue;
            }
            let hit = parts.iter().any(|text| {
                if let Some(pat) = &text_pat {
                    pat.is_match(text)
                } else if case_sensitive {
                    text.contains(query)
                } else {
                    text.to_lowercase().contains(&q)
                }
            });
            if hit && seen_strs.insert((rel.clone(), lineno)) {
                strs.push(json!({"name": display.chars().take(60).collect::<String>(), "file": rel, "line": lineno}));
            }
        }
        for (aname, alino) in raw_attrs {
            let sig = (rel.clone(), alino, aname.clone());
            if !call_attr_locs.contains(&sig) && seen_attrs.insert(sig) {
                attrs.push(json!({"name": aname, "file": rel, "line": alino}));
            }
        }
    }

    for bucket in [&defs, &calls, &attrs, &const_refs, &dict_keys, &args, &strs, &imports, &sql_refs] {
        for item in bucket {
            if let (Some(file), Some(line)) = (item.get("file").and_then(|v| v.as_str()), item.get("line").and_then(|v| v.as_u64())) {
                covered_locs.insert((file.to_string(), line as usize));
            }
        }
    }
    let mut trunc = serde_json::Map::new();
    json!({
        "definitions": cap_results(defs, limit, "py_defs", &mut trunc, &q, query, true),
        "calls": cap_results(calls, sub_limit(limit, 60), "py_calls", &mut trunc, &q, query, true),
        "attrs": cap_results(attrs, limit, "py_attrs", &mut trunc, &q, query, true),
        "const_refs": cap_results(const_refs, sub_limit(limit, 60), "py_const_refs", &mut trunc, &q, query, true),
        "dict_keys": cap_results(dict_keys, limit, "py_dict_keys", &mut trunc, &q, query, true),
        "args": cap_results(args, limit, "py_args", &mut trunc, &q, query, true),
        "strings": cap_results(strs, sub_limit(limit, 30), "py_strings", &mut trunc, &q, query, true),
        "imports": cap_results(imports, limit, "py_imports", &mut trunc, &q, query, true),
        "sql_refs": cap_results(sql_refs, limit, "py_sql_refs", &mut trunc, &q, query, true),
        "truncated": trunc,
    })
}

fn range_key(range: ast::text_size::TextRange) -> (usize, usize) {
    (usize::from(range.start()), usize::from(range.end()))
}

struct PyFindCtx<'a> {
    query: &'a str,
    query_lower: &'a str,
    exact: bool,
    case_sensitive: bool,
    rel: &'a str,
    word_pat: Option<&'a Regex>,
    excl: &'a HashSet<String>,
    const_def_lines: &'a HashSet<(usize, String)>,
    defs: &'a mut Vec<Value>,
    calls: &'a mut Vec<Value>,
    args: &'a mut Vec<Value>,
    const_refs: &'a mut Vec<Value>,
    raw_attrs: &'a mut Vec<(String, usize)>,
    call_attr_locs: &'a mut HashSet<(String, usize, String)>,
    dict_keys: &'a mut Vec<Value>,
    seen_defs: &'a mut HashSet<(String, usize, String)>,
    seen_calls: &'a mut HashSet<(String, usize, String)>,
    seen_consts: &'a mut HashSet<(String, usize, String)>,
    seen_dkeys: &'a mut HashSet<(String, usize, String)>,
    imports: &'a mut Vec<Value>,
    seen_imports: &'a mut HashSet<(String, usize, String)>,
    sql_refs: &'a mut Vec<Value>,
    seen_sql: &'a mut HashSet<(String, usize, String)>,
    consumed: &'a mut HashSet<(usize, usize)>,
    str_candidates: &'a mut Vec<StrCandidate>,
}

impl PyFindCtx<'_> {
    fn match_name(&self, name: &str) -> bool {
        match_name(name, self.query, self.query_lower, self.exact, self.case_sensitive)
    }

    fn record_dkey(&mut self, kv: &str, rkey: (usize, usize), lineno: usize) {
        self.consumed.insert(rkey);
        if self.match_name(kv) && !self.excl.contains(kv) && self.seen_dkeys.insert((self.rel.to_string(), lineno, kv.to_string())) {
            self.dict_keys.push(json!({"name": kv, "file": self.rel, "line": lineno}));
        }
    }

    fn scan_sql_range(&mut self, module: &PyModule, range: ast::text_size::TextRange) {
        let start = usize::from(range.start());
        let end = usize::from(range.end());
        let Some(slice) = module.source.get(start..end) else { return };
        let start_line = module.line_of(range);
        static WORD_RE: OnceLock<Regex> = OnceLock::new();
        let word_re = WORD_RE.get_or_init(|| Regex::new(r"\w+").unwrap());
        for (idx, line_text) in slice.split('\n').enumerate() {
            let lineno = start_line + idx;
            for m in word_re.find_iter(line_text) {
                if self.match_name(m.as_str())
                    && self.seen_sql.insert((self.rel.to_string(), lineno, m.as_str().to_string()))
                {
                    self.sql_refs.push(json!({"name": m.as_str(), "file": self.rel, "line": lineno}));
                }
            }
        }
    }

    fn walk_stmts(&mut self, module: &PyModule, stmts: &[Stmt], cls_ctx: &str) {
        if let Some(first) = stmts.first()
            && let Stmt::Expr(e) = first
                && const_str(&e.value).is_some() {
                    self.consumed.insert(range_key(e.value.range()));
                }
        for stmt in stmts {
            match stmt {
                Stmt::FunctionDef(f) => {
                    let raw = ident(&f.name);
                    let full = if cls_ctx.is_empty() { raw.to_string() } else { format!("{cls_ctx}.{raw}") };
                    if self.match_name(raw) || self.match_name(&full) {
                        let line = module.line_of(f.range);
                        if self.seen_defs.insert((self.rel.to_string(), line, full.clone())) {
                            self.defs.push(json!({"name": full, "kind": "FunctionDef", "file": self.rel, "line": line}));
                        }
                    }
                    for d in &f.decorator_list {
                        self.walk_expr(module, d);
                    }
                    for a in f.args.posonlyargs.iter().chain(f.args.args.iter()).chain(f.args.kwonlyargs.iter()) {
                        if self.match_name(ident(&a.def.arg)) {
                            self.args.push(json!({"name": ident(&a.def.arg), "file": self.rel, "line": module.line_of(a.def.range), "kind": "param"}));
                        }
                    }
                    self.walk_stmts(module, &f.body, "");
                }
                Stmt::AsyncFunctionDef(f) => {
                    let raw = ident(&f.name);
                    let full = if cls_ctx.is_empty() { raw.to_string() } else { format!("{cls_ctx}.{raw}") };
                    if self.match_name(raw) || self.match_name(&full) {
                        let line = module.line_of(f.range);
                        if self.seen_defs.insert((self.rel.to_string(), line, full.clone())) {
                            self.defs.push(json!({"name": full, "kind": "AsyncFunctionDef", "file": self.rel, "line": line}));
                        }
                    }
                    for d in &f.decorator_list {
                        self.walk_expr(module, d);
                    }
                    for a in f.args.posonlyargs.iter().chain(f.args.args.iter()).chain(f.args.kwonlyargs.iter()) {
                        if self.match_name(ident(&a.def.arg)) {
                            self.args.push(json!({"name": ident(&a.def.arg), "file": self.rel, "line": module.line_of(a.def.range), "kind": "param"}));
                        }
                    }
                    self.walk_stmts(module, &f.body, "");
                }
                Stmt::ClassDef(c) => {
                    let full = if cls_ctx.is_empty() { ident(&c.name).to_string() } else { format!("{cls_ctx}.{}", ident(&c.name)) };
                    if self.match_name(ident(&c.name)) || self.match_name(&full) {
                        let line = module.line_of(c.range);
                        if self.seen_defs.insert((self.rel.to_string(), line, full.clone())) {
                            self.defs.push(json!({"name": full, "kind": "ClassDef", "file": self.rel, "line": line}));
                        }
                    }
                    for d in &c.decorator_list {
                        self.walk_expr(module, d);
                    }
                    self.walk_stmts(module, &c.body, &full);
                }
                Stmt::Import(node) => {
                    for alias in &node.names {
                        let short = ident(&alias.name).rsplit('.').next().unwrap_or("");
                        let short_match = if self.case_sensitive {
                            short == self.query
                        } else if self.query.is_ascii() && short.is_ascii() {
                            short.eq_ignore_ascii_case(self.query)
                        } else {
                            short.to_lowercase() == self.query_lower
                        };
                        let matched = self.match_name(ident(&alias.name))
                            || (self.exact && short_match)
                            || alias.asname.as_ref().is_some_and(|a| self.match_name(ident(a)));
                        if matched {
                            let line = module.line_of(node.range);
                            if self.seen_imports.insert((self.rel.to_string(), line, ident(&alias.name).to_string())) {
                                self.imports.push(json!({"name": ident(&alias.name), "file": self.rel, "line": line}));
                            }
                        }
                    }
                }
                Stmt::ImportFrom(node) => {
                    let module_name = node.module.as_ref().map(ident).unwrap_or("");
                    let matched_names: Vec<&str> = node.names.iter().filter(|a| self.match_name(ident(&a.name)) || a.asname.as_ref().is_some_and(|n| self.match_name(ident(n)))).map(|a| ident(&a.name)).collect();
                    let short_mod = module_name.rsplit('.').next().unwrap_or("");
                    let mod_short = if self.case_sensitive {
                        short_mod == self.query
                    } else if self.query.is_ascii() && short_mod.is_ascii() {
                        short_mod.eq_ignore_ascii_case(self.query)
                    } else {
                        short_mod.to_lowercase() == self.query_lower
                    };
                    let mod_hit = !module_name.is_empty() && (self.match_name(module_name) || (self.exact && mod_short));
                    if mod_hit || !matched_names.is_empty() {
                        let label = if mod_hit { module_name.to_string() } else { format!("{module_name}.{}", matched_names.join(",")) };
                        let line = module.line_of(node.range);
                        if self.seen_imports.insert((self.rel.to_string(), line, label.clone())) {
                            self.imports.push(json!({"name": label, "file": self.rel, "line": line}));
                        }
                    }
                }
                Stmt::TypeAlias(ta) => {
                    if let Expr::Name(n) = ta.name.as_ref() {
                        let raw = ident(&n.id);
                        let full = if cls_ctx.is_empty() { raw.to_string() } else { format!("{cls_ctx}.{raw}") };
                        if self.match_name(raw) || self.match_name(&full) {
                            let line = module.line_of(ta.range);
                            if self.seen_defs.insert((self.rel.to_string(), line, full.clone())) {
                                self.defs.push(json!({"name": full, "kind": "TypeAlias", "file": self.rel, "line": line}));
                            }
                        }
                    }
                    self.walk_expr(module, &ta.value);
                }
                _ => {
                    walk_stmt_exprs(stmt, &mut |expr| {
                        self.walk_expr(module, expr);
                    });
                    match stmt {
                        Stmt::For(s) => {
                            self.walk_stmts(module, &s.body, cls_ctx);
                            self.walk_stmts(module, &s.orelse, cls_ctx);
                        }
                        Stmt::AsyncFor(s) => {
                            self.walk_stmts(module, &s.body, cls_ctx);
                            self.walk_stmts(module, &s.orelse, cls_ctx);
                        }
                        Stmt::If(s) => {
                            self.walk_stmts(module, &s.body, cls_ctx);
                            self.walk_stmts(module, &s.orelse, cls_ctx);
                        }
                        Stmt::While(s) => {
                            self.walk_stmts(module, &s.body, cls_ctx);
                            self.walk_stmts(module, &s.orelse, cls_ctx);
                        }
                        Stmt::With(s) => self.walk_stmts(module, &s.body, cls_ctx),
                        Stmt::AsyncWith(s) => self.walk_stmts(module, &s.body, cls_ctx),
                        Stmt::Try(s) => {
                            self.walk_stmts(module, &s.body, cls_ctx);
                            for h in &s.handlers {
                                let ast::ExceptHandler::ExceptHandler(h) = h;
                                self.walk_stmts(module, &h.body, cls_ctx);
                            }
                            self.walk_stmts(module, &s.orelse, cls_ctx);
                            self.walk_stmts(module, &s.finalbody, cls_ctx);
                        }
                        Stmt::TryStar(s) => {
                            self.walk_stmts(module, &s.body, cls_ctx);
                            for h in &s.handlers {
                                let ast::ExceptHandler::ExceptHandler(h) = h;
                                self.walk_stmts(module, &h.body, cls_ctx);
                            }
                            self.walk_stmts(module, &s.orelse, cls_ctx);
                            self.walk_stmts(module, &s.finalbody, cls_ctx);
                        }
                        Stmt::Match(s) => {
                            self.walk_expr(module, &s.subject);
                            for case in &s.cases {
                                self.walk_pattern(module, &case.pattern);
                                if let Some(guard) = &case.guard {
                                    self.walk_expr(module, guard);
                                }
                                self.walk_stmts(module, &case.body, cls_ctx);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn walk_pattern(&mut self, module: &PyModule, pat: &ast::Pattern) {
        match pat {
            ast::Pattern::MatchValue(p) => self.walk_expr(module, &p.value),
            ast::Pattern::MatchSequence(p) => {
                for sub in &p.patterns {
                    self.walk_pattern(module, sub);
                }
            }
            ast::Pattern::MatchMapping(p) => {
                for k in &p.keys {
                    self.walk_expr(module, k);
                }
                for sub in &p.patterns {
                    self.walk_pattern(module, sub);
                }
            }
            ast::Pattern::MatchClass(p) => {
                self.walk_expr(module, &p.cls);
                for sub in &p.patterns {
                    self.walk_pattern(module, sub);
                }
                for sub in &p.kwd_patterns {
                    self.walk_pattern(module, sub);
                }
            }
            ast::Pattern::MatchAs(p) => {
                if let Some(sub) = &p.pattern {
                    self.walk_pattern(module, sub);
                }
            }
            ast::Pattern::MatchOr(p) => {
                for sub in &p.patterns {
                    self.walk_pattern(module, sub);
                }
            }
            _ => {}
        }
    }

    fn walk_expr(&mut self, module: &PyModule, expr: &Expr) {
        match expr {
            Expr::Call(c) => {
                let line = module.line_of(c.range);
                let cname = call_name(&c.func).to_string();
                if matches!(c.func.as_ref(), Expr::Name(_)) && ["getattr", "hasattr", "setattr", "delattr"].contains(&cname.as_str())
                    && c.args.len() >= 2
                        && let Some(v) = const_str(&c.args[1])
                            && self.match_name(v) {
                                self.consumed.insert(range_key(c.args[1].range()));
                                self.raw_attrs.push((v.to_string(), line));
                            }
                if let Expr::Attribute(a) = c.func.as_ref() {
                    self.call_attr_locs.insert((self.rel.to_string(), line, ident(&a.attr).to_string()));
                    if ["get", "pop", "setdefault"].contains(&ident(&a.attr))
                        && let Some(arg0) = c.args.first()
                            && let Some(v) = const_str(arg0) {
                                self.record_dkey(v, range_key(arg0.range()), line);
                            }
                }
                if !cname.is_empty() && self.match_name(&cname) && self.seen_calls.insert((self.rel.to_string(), line, cname.clone())) {
                    self.calls.push(json!({"name": cname, "file": self.rel, "line": line}));
                }
                for kw in &c.keywords {
                    if let Some(arg) = &kw.arg
                        && self.match_name(ident(arg)) {
                            self.args.push(json!({"name": ident(arg), "file": self.rel, "line": module.line_of(kw.range), "kind": "kw"}));
                        }
                }
                self.walk_expr(module, &c.func);
                for a in &c.args { self.walk_expr(module, a); }
                for kw in &c.keywords { self.walk_expr(module, &kw.value); }
            }
            Expr::Name(n) => {
                if ident(&n.id).len() >= 3 && is_const_name(ident(&n.id)) && self.match_name(ident(&n.id)) {
                    let line = module.line_of(n.range);
                    if !self.const_def_lines.contains(&(line, ident(&n.id).to_string())) && self.seen_consts.insert((self.rel.to_string(), line, ident(&n.id).to_string())) {
                        self.const_refs.push(json!({"name": ident(&n.id), "file": self.rel, "line": line}));
                    }
                }
            }
            Expr::Attribute(a) => {
                let attr_name = ident(&a.attr);
                if self.match_name(attr_name) {
                    let line = module.line_of(a.range);
                    if attr_name.len() >= 3 && is_const_name(attr_name) && a.ctx == ast::ExprContext::Load {
                        if self.seen_consts.insert((self.rel.to_string(), line, attr_name.to_string())) {
                            self.const_refs.push(json!({"name": attr_name, "file": self.rel, "line": line}));
                        }
                    } else {
                        self.raw_attrs.push((attr_name.to_string(), line));
                    }
                }
                self.walk_expr(module, &a.value);
            }
            Expr::Dict(d) => {
                for k in d.keys.iter().flatten() {
                    if let Some(v) = const_str(k) {
                        self.record_dkey(v, range_key(k.range()), module.line_of(k.range()));
                    }
                }
                for v in &d.values { self.walk_expr(module, v); }
            }
            Expr::Subscript(s) => {
                if let Some(v) = const_str(&s.slice) {
                    self.record_dkey(v, range_key(s.slice.range()), module.line_of(s.range));
                }
                self.walk_expr(module, &s.value);
                self.walk_expr(module, &s.slice);
            }
            Expr::Constant(c) => {
                if let Constant::Str(val) = &c.value {
                    let line = module.line_of(c.range);
                    let rkey = range_key(c.range);
                    if self.word_pat.is_some() && is_sql_text_const(val) {
                        self.consumed.insert(rkey);
                        self.scan_sql_range(module, c.range);
                    } else {
                        self.str_candidates.push((rkey, line, val.clone(), vec![val.clone()]));
                    }
                }
            }
            Expr::JoinedStr(j) => {
                let line = module.line_of(j.range);
                let rkey = range_key(j.range);
                if self.word_pat.is_some() && joined_sql(j) {
                    self.consumed.insert(rkey);
                    self.scan_sql_range(module, j.range);
                } else {
                    let text = j.values.iter().map(|v| const_str(v).unwrap_or("{}")).collect::<String>();
                    let parts: Vec<String> = j.values.iter().filter_map(const_str).map(|s| s.to_string()).collect();
                    self.str_candidates.push((rkey, line, text, parts));
                }
                for v in &j.values {
                    if const_str(v).is_none() {
                        self.walk_expr(module, v);
                    }
                }
            }
            Expr::Compare(c) => {
                if let Some(v) = const_str(&c.left)
                    && c.ops.iter().any(|o| matches!(o, ast::CmpOp::In | ast::CmpOp::NotIn)) {
                        self.record_dkey(v, range_key(c.left.range()), module.line_of(c.range));
                    }
                self.walk_expr(module, &c.left);
                for x in &c.comparators { self.walk_expr(module, x); }
            }
            other => {
                visit_children(other, &mut |child| self.walk_expr(module, child));
            }
        }
    }
}

fn walk_stmt_exprs(stmt: &Stmt, f: &mut dyn FnMut(&Expr)) {
    match stmt {
        Stmt::Return(s) => { if let Some(v) = &s.value { f(v); } }
        Stmt::Delete(s) => { for t in &s.targets { f(t); } }
        Stmt::Assign(s) => { f(&s.value); for t in &s.targets { f(t); } }
        Stmt::AnnAssign(s) => { f(&s.target); if let Some(v) = &s.value { f(v); } }
        Stmt::AugAssign(s) => { f(&s.target); f(&s.value); }
        Stmt::Assert(s) => { f(&s.test); if let Some(m) = &s.msg { f(m); } }
        Stmt::Raise(s) => {
            if let Some(e) = &s.exc {
                f(e);
            }
            if let Some(c) = &s.cause {
                f(c);
            }
        }
        Stmt::Expr(s) => f(&s.value),
        Stmt::If(s) => f(&s.test),
        Stmt::While(s) => f(&s.test),
        Stmt::For(s) => { f(&s.iter); f(&s.target); }
        Stmt::AsyncFor(s) => { f(&s.iter); f(&s.target); }
        Stmt::With(s) => { for i in &s.items { f(&i.context_expr); } }
        Stmt::AsyncWith(s) => { for i in &s.items { f(&i.context_expr); } }
        Stmt::TypeAlias(s) => f(&s.value),
        _ => {}
    }
}

fn visit_children(expr: &Expr, f: &mut dyn FnMut(&Expr)) {
    match expr {
        Expr::BoolOp(e) => { for v in &e.values { f(v); } }
        Expr::NamedExpr(e) => { f(&e.target); f(&e.value); }
        Expr::BinOp(e) => { f(&e.left); f(&e.right); }
        Expr::UnaryOp(e) => f(&e.operand),
        Expr::Lambda(e) => f(&e.body),
        Expr::IfExp(e) => { f(&e.test); f(&e.body); f(&e.orelse); }
        Expr::Set(e) => { for v in &e.elts { f(v); } }
        Expr::List(e) => { for v in &e.elts { f(v); } }
        Expr::Tuple(e) => { for v in &e.elts { f(v); } }
        Expr::ListComp(e) => { f(&e.elt); for g in &e.generators { f(&g.iter); } }
        Expr::SetComp(e) => { f(&e.elt); for g in &e.generators { f(&g.iter); } }
        Expr::GeneratorExp(e) => { f(&e.elt); for g in &e.generators { f(&g.iter); } }
        Expr::DictComp(e) => { f(&e.key); f(&e.value); for g in &e.generators { f(&g.iter); } }
        Expr::Await(e) => f(&e.value),
        Expr::Yield(e) => { if let Some(v) = &e.value { f(v); } }
        Expr::YieldFrom(e) => f(&e.value),
        Expr::FormattedValue(e) => f(&e.value),
        Expr::Starred(e) => f(&e.value),
        Expr::Slice(e) => {
            if let Some(v) = &e.lower { f(v); }
            if let Some(v) = &e.upper { f(v); }
            if let Some(v) = &e.step { f(v); }
        }
        _ => {}
    }
}

pub fn extract_static_setting_keys(root: &Path, cache: &mut FileCache, config: &ProjectConfig) -> (HashSet<String>, HashSet<String>) {
    let mut keys = HashSet::new();
    let mut sources = HashSet::new();
    for spec in &config.settings.sources {
        let Some((path, symbol)) = spec.rsplit_once(':') else { continue };
        let file_rel = path.trim().replace('\\', "/");
        let abs = if Path::new(&file_rel).is_absolute() { file_rel.clone() } else { root.join(&file_rel).to_string_lossy().to_string() };
        if !Path::new(&abs).is_file() {
            continue;
        }
        sources.insert(file_rel);
        let Some(module) = cache.parse_ast(&abs) else { continue };
        for stmt in &module.suite {
            match stmt {
                Stmt::Assign(a) if a.targets.iter().any(|t| matches!(t, Expr::Name(n) if ident(&n.id) == symbol.trim())) => {
                    if let Expr::Dict(d) = a.value.as_ref() {
                        for k in d.keys.iter().flatten() {
                            if let Some(s) = const_str(k) { keys.insert(s.to_string()); }
                        }
                    }
                }
                Stmt::AnnAssign(a) if matches!(a.target.as_ref(), Expr::Name(n) if ident(&n.id) == symbol.trim()) => {
                    if let Some(Expr::Dict(d)) = a.value.as_deref() {
                        for k in d.keys.iter().flatten() {
                            if let Some(s) = const_str(k) { keys.insert(s.to_string()); }
                        }
                    }
                }
                Stmt::ClassDef(c) if ident(&c.name) == symbol.trim() => {
                    for sub in &c.body {
                        match sub {
                            Stmt::AnnAssign(a) => {
                                if let Expr::Name(n) = a.target.as_ref() { keys.insert(ident(&n.id).to_string()); }
                            }
                            Stmt::Assign(a) => {
                                for t in &a.targets {
                                    if let Expr::Name(n) = t
                                        && !ident(&n.id).starts_with('_') { keys.insert(ident(&n.id).to_string()); }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }
    (keys, sources)
}

fn path_from_ast(expr: &Expr) -> Option<String> {
    if let Some(v) = const_str(expr) {
        return if v.starts_with('/') { Some(v.to_string()) } else { None };
    }
    match expr {
        Expr::JoinedStr(j) => {
            let text: String = j.values.iter().map(|v| const_str(v).unwrap_or("{}")).collect();
            if text.starts_with('/') { Some(text) } else { None }
        }
        Expr::BinOp(b) if matches!(b.op, ast::Operator::Add) => {
            let left = path_from_ast(&b.left).or_else(|| const_str(&b.left).map(|s| s.to_string()));
            let right = path_from_ast(&b.right).or_else(|| const_str(&b.right).map(|s| s.to_string())).unwrap_or_else(|| "{}".into());
            if let Some(left) = left
                && (left.starts_with('/') || left.starts_with("{}")) {
                    return Some(left + &right);
                }
            None
        }
        _ => None,
    }
}

const PY_HTTP_MODULES: &[&str] = &["urllib.request", "urllib", "requests", "httpx", "aiohttp"];
const PY_HTTP_FUNCS: &[&str] = &["Request", "urlopen", "request"];
const PY_HTTP_SRC: &[&str] = &["urllib", "requests", "httpx", "aiohttp", "urlopen", "Request(", "request("];
const PY_PATH_PARAMS: &[&str] = &["path", "url", "endpoint", "route", "api_path"];

fn is_http_library_call(call: &ast::ExprCall, http_names: &HashSet<String>) -> bool {
    let attr = call_name(&call.func);
    let verbs: HashSet<String> = HTTP_VERBS.iter().map(|v| v.to_ascii_lowercase()).collect();
    if PY_HTTP_FUNCS.contains(&attr) || verbs.contains(&attr.to_ascii_lowercase()) {
        match call.func.as_ref() {
            Expr::Name(n) => http_names.contains(ident(&n.id)) || PY_HTTP_FUNCS.contains(&ident(&n.id)),
            Expr::Attribute(a) => {
                if let Expr::Name(n) = a.value.as_ref()
                    && http_names.contains(ident(&n.id)) { return true; }
                if let Expr::Attribute(inner) = a.value.as_ref()
                    && ["request", "requests", "httpx"].contains(&ident(&inner.attr)) { return true; }
                PY_HTTP_FUNCS.contains(&attr)
            }
            _ => false,
        }
    } else {
        false
    }
}

fn collect_http_names(suite: &[Stmt]) -> HashSet<String> {
    let mut names = HashSet::new();
    fn rec(stmts: &[Stmt], names: &mut HashSet<String>) {
        for stmt in stmts {
            match stmt {
                Stmt::Import(n) => {
                    for alias in &n.names {
                        if PY_HTTP_MODULES.contains(&ident(&alias.name)) || ident(&alias.name).starts_with("urllib") {
                            names.insert(alias.asname.as_ref().map(ident).unwrap_or_else(|| ident(&alias.name).split('.').next().unwrap_or("")).to_string());
                            names.insert(alias.asname.as_ref().map(ident).unwrap_or(ident(&alias.name)).to_string());
                        }
                    }
                }
                Stmt::ImportFrom(n) => {
                    if n.module.as_ref().is_some_and(|m| PY_HTTP_MODULES.contains(&ident(m)) || ident(m).starts_with("urllib")) {
                        for alias in &n.names {
                            names.insert(alias.asname.as_ref().map(ident).unwrap_or(ident(&alias.name)).to_string());
                        }
                    }
                }
                Stmt::FunctionDef(f) => rec(&f.body, names),
                Stmt::AsyncFunctionDef(f) => rec(&f.body, names),
                Stmt::ClassDef(c) => rec(&c.body, names),
                Stmt::If(s) => { rec(&s.body, names); rec(&s.orelse, names); }
                Stmt::Try(s) => rec(&s.body, names),
                _ => {}
            }
        }
    }
    rec(suite, &mut names);
    names
}

fn find_py_http_wrappers(files: &[String], cache: &mut FileCache) -> HashMap<String, (Option<usize>, usize)> {
    let mut wrappers = HashMap::new();
    let candidates: Vec<String> = files
        .iter()
        .filter(|fp| {
            let src = cache.text_ref(fp);
            ["urllib", "requests", "httpx", "aiohttp", "urlopen"].iter().any(|t| src.contains(t))
        })
        .cloned()
        .collect();
    cache.prepare_py_ast(&candidates);
    for fp in &candidates {
        let Some(module) = cache.parse_ast(fp) else { continue };
        let http_names = collect_http_names(&module.suite);
        for stmt in crate::parsers::py_ast::iter_func_defs(&module.suite) {
            let (name, args, body) = match stmt {
                Stmt::FunctionDef(f) => (ident(&f.name).to_string(), &f.args, &f.body),
                Stmt::AsyncFunctionDef(f) => (ident(&f.name).to_string(), &f.args, &f.body),
                _ => continue,
            };
            let mut params: Vec<String> = args.posonlyargs.iter().chain(args.args.iter()).map(|a| ident(&a.def.arg).to_string()).collect();
            if params.first().is_some_and(|p| p == "self" || p == "cls") {
                params.remove(0);
            }
            let Some(path_idx) = params.iter().position(|p| PY_PATH_PARAMS.contains(&p.as_str())) else { continue };
            let mut calls = Vec::new();
            walk_calls(body, &mut calls);
            if !calls.iter().any(|c| is_http_library_call(c, &http_names)) {
                continue;
            }
            let method_idx = params.iter().position(|p| p == "method");
            wrappers.insert(name, (method_idx, path_idx));
        }
    }
    wrappers
}

fn is_environ_ref(expr: &Expr) -> bool {
    match expr {
        Expr::Name(n) => ident(&n.id) == "environ",
        Expr::Attribute(a) => ident(&a.attr) == "environ" && matches!(a.value.as_ref(), Expr::Name(n) if ident(&n.id) == "os"),
        _ => false,
    }
}

fn expr_reads_env_param(expr: &Expr, param: &str) -> bool {
    match expr {
        Expr::Call(c) => {
            if c.args.first().is_some_and(|a| matches!(a, Expr::Name(n) if ident(&n.id) == param)) {
                match c.func.as_ref() {
                    Expr::Name(n) if ident(&n.id) == "getenv" => return true,
                    Expr::Attribute(a) if ident(&a.attr) == "getenv" && matches!(a.value.as_ref(), Expr::Name(n) if ident(&n.id) == "os") => return true,
                    Expr::Attribute(a) if matches!(ident(&a.attr), "get" | "setdefault") && is_environ_ref(&a.value) => return true,
                    _ => {}
                }
            }
            expr_reads_env_param(&c.func, param)
                || c.args.iter().any(|a| expr_reads_env_param(a, param))
                || c.keywords.iter().any(|k| expr_reads_env_param(&k.value, param))
        }
        Expr::Subscript(s) => {
            if is_environ_ref(&s.value) && matches!(s.slice.as_ref(), Expr::Name(n) if ident(&n.id) == param) {
                return true;
            }
            expr_reads_env_param(&s.value, param) || expr_reads_env_param(&s.slice, param)
        }
        Expr::BoolOp(b) => b.values.iter().any(|v| expr_reads_env_param(v, param)),
        Expr::BinOp(b) => expr_reads_env_param(&b.left, param) || expr_reads_env_param(&b.right, param),
        Expr::UnaryOp(u) => expr_reads_env_param(&u.operand, param),
        Expr::IfExp(i) => expr_reads_env_param(&i.test, param) || expr_reads_env_param(&i.body, param) || expr_reads_env_param(&i.orelse, param),
        Expr::Compare(c) => expr_reads_env_param(&c.left, param) || c.comparators.iter().any(|x| expr_reads_env_param(x, param)),
        Expr::Attribute(a) => expr_reads_env_param(&a.value, param),
        Expr::List(l) => l.elts.iter().any(|e| expr_reads_env_param(e, param)),
        Expr::Tuple(t) => t.elts.iter().any(|e| expr_reads_env_param(e, param)),
        Expr::Set(s) => s.elts.iter().any(|e| expr_reads_env_param(e, param)),
        Expr::Dict(d) => d.keys.iter().flatten().any(|k| expr_reads_env_param(k, param)) || d.values.iter().any(|v| expr_reads_env_param(v, param)),
        Expr::NamedExpr(n) => expr_reads_env_param(&n.value, param),
        Expr::Await(a) => expr_reads_env_param(&a.value, param),
        _ => false,
    }
}

fn stmts_read_env_param(stmts: &[Stmt], param: &str) -> bool {
    for stmt in stmts {
        if matches!(stmt, Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)) {
            continue;
        }
        let mut hit = false;
        walk_stmt_exprs(stmt, &mut |e| {
            if !hit && expr_reads_env_param(e, param) {
                hit = true;
            }
        });
        if hit {
            return true;
        }
        let sub = match stmt {
            Stmt::For(s) => stmts_read_env_param(&s.body, param) || stmts_read_env_param(&s.orelse, param),
            Stmt::AsyncFor(s) => stmts_read_env_param(&s.body, param) || stmts_read_env_param(&s.orelse, param),
            Stmt::If(s) => stmts_read_env_param(&s.body, param) || stmts_read_env_param(&s.orelse, param),
            Stmt::While(s) => stmts_read_env_param(&s.body, param) || stmts_read_env_param(&s.orelse, param),
            Stmt::With(s) => stmts_read_env_param(&s.body, param),
            Stmt::AsyncWith(s) => stmts_read_env_param(&s.body, param),
            Stmt::Try(s) => {
                stmts_read_env_param(&s.body, param)
                    || s.handlers.iter().any(|h| { let ast::ExceptHandler::ExceptHandler(h) = h; stmts_read_env_param(&h.body, param) })
                    || stmts_read_env_param(&s.orelse, param)
                    || stmts_read_env_param(&s.finalbody, param)
            }
            Stmt::TryStar(s) => {
                stmts_read_env_param(&s.body, param)
                    || s.handlers.iter().any(|h| { let ast::ExceptHandler::ExceptHandler(h) = h; stmts_read_env_param(&h.body, param) })
                    || stmts_read_env_param(&s.orelse, param)
                    || stmts_read_env_param(&s.finalbody, param)
            }
            Stmt::Match(s) => {
                expr_reads_env_param(&s.subject, param)
                    || s.cases.iter().any(|case| {
                        case.guard.as_deref().is_some_and(|g| expr_reads_env_param(g, param))
                            || stmts_read_env_param(&case.body, param)
                    })
            }
            _ => false,
        };
        if sub {
            return true;
        }
    }
    false
}

fn find_py_env_wrappers(files: &[String], cache: &mut FileCache) -> HashSet<String> {
    let mut wrappers = HashSet::new();
    let candidates: Vec<String> = files
        .iter()
        .filter(|fp| {
            let src = cache.text_ref(fp);
            src.contains("environ") || src.contains("getenv")
        })
        .cloned()
        .collect();
    cache.prepare_py_ast(&candidates);
    for fp in &candidates {
        let Some(module) = cache.parse_ast(fp) else { continue };
        for stmt in &module.suite {
            let (name, args, body) = match stmt {
                Stmt::FunctionDef(f) => (ident(&f.name), &f.args, &f.body),
                Stmt::AsyncFunctionDef(f) => (ident(&f.name), &f.args, &f.body),
                _ => continue,
            };
            if name.len() < 3 || ["get", "pop", "read", "load"].contains(&name) {
                continue;
            }
            let Some(first) = args.posonlyargs.first().or(args.args.first()) else { continue };
            let param = ident(&first.def.arg);
            if stmts_read_env_param(body, param) {
                wrappers.insert(name.to_string());
            }
        }
    }
    wrappers
}

pub fn extract_python_api_calls(files: &[String], root: &Path, cache: &mut FileCache) -> Vec<ApiCall> {
    let wrappers = find_py_http_wrappers(files, cache);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let candidates: Vec<String> = files
        .iter()
        .filter(|fp| {
            let src = cache.text_ref(fp);
            PY_HTTP_SRC.iter().any(|t| src.contains(t)) || wrappers.keys().any(|w| src.contains(w))
        })
        .cloned()
        .collect();
    cache.prepare_py_ast(&candidates);
    for fp in &candidates {
        let Some(module) = cache.parse_ast(fp) else { continue };
        let http_names = collect_http_names(&module.suite);
        let mut calls = Vec::new();
        walk_calls(&module.suite, &mut calls);
        let rel = rel_path(fp, root);
        for call in calls {
            let mut method = None;
            let mut path = None;
            let mut wrapper = String::new();
            let name = call_name(&call.func).to_string();
            let mut wrapper_args: Option<(String, Vec<&Expr>)> = None;
            if wrappers.contains_key(&name) {
                wrapper_args = Some((name.clone(), call.args.iter().collect()));
            } else if ["to_thread", "run_in_executor"].contains(&name.as_str()) && !call.args.is_empty() {
                let target = if name == "run_in_executor" && call.args.len() > 1 { &call.args[1] } else { &call.args[0] };
                let target_name = match target {
                    Expr::Name(n) => ident(&n.id).to_string(),
                    Expr::Attribute(a) => ident(&a.attr).to_string(),
                    _ => String::new(),
                };
                if wrappers.contains_key(&target_name) {
                    let start = if name == "run_in_executor" { 2 } else { 1 };
                    wrapper_args = Some((target_name, call.args.iter().skip(start).collect()));
                }
            }
            if let Some((wname, args)) = wrapper_args {
                let (method_idx, path_idx) = wrappers[&wname];
                wrapper = wname;
                if path_idx < args.len() {
                    path = path_from_ast(args[path_idx]);
                }
                if let Some(mi) = method_idx
                    && mi < args.len() {
                        method = const_str(args[mi]).map(|v| v.to_ascii_uppercase()).filter(|v| HTTP_VERBS.contains(&v.as_str()));
                    }
            } else if is_http_library_call(call, &http_names) && !call.args.is_empty() {
                path = path_from_ast(&call.args[0]);
                if HTTP_VERBS.iter().any(|v| v.eq_ignore_ascii_case(&name)) {
                    method = Some(name.to_ascii_uppercase());
                } else if name == "request" {
                    method = const_str(&call.args[0]).map(|v| v.to_ascii_uppercase()).filter(|v| HTTP_VERBS.contains(&v.as_str()));
                    path = call.args.get(1).and_then(path_from_ast).or(path);
                }
            }
            let Some(path) = path else { continue };
            let norm = normalize_api_path(&path);
            let line = module.line_of(call.range);
            if !seen.insert((rel.clone(), line, norm.clone(), method.clone())) {
                continue;
            }
            let mut api = ApiCall::new(path, norm, rel.clone(), line, "call");
            api.method = method;
            api.wrapper = wrapper;
            out.push(api);
        }
    }
    out
}

pub fn extract_python_facts(files: &[String], root: &Path, cache: &mut FileCache, config: &ProjectConfig, mode: &str) -> LayerFacts {
    let mut facts = LayerFacts::default();
    let need_full = mode == "check";
    let (known_keys, source_files) = extract_static_setting_keys(root, cache, config);
    facts.config_defs.extend(known_keys.iter().cloned());
    let strict_pat = if config.settings.strict_getters.is_empty() {
        None
    } else {
        let escaped = config.settings.strict_getters.iter().map(|g| regex::escape(g)).collect::<Vec<_>>().join("|");
        Some(Regex::new(&format!(r#"(?:{escaped})\(\s*(?:[^,)]+,\s*)?["']([a-zA-Z0-9_]+)["']"#)).unwrap())
    };
    let collect_top_defs = need_full && !config.duplicate_helpers.python.is_empty();
    cache.prepare_texts(files);
    let wrappers = find_py_env_wrappers(files, cache);
    let wrapper_pat = if wrappers.is_empty() {
        None
    } else {
        let names = wrappers.iter().map(|w| regex::escape(w)).collect::<Vec<_>>().join("|");
        Some(Regex::new(&format!(r#"(?:^|[^\w.])(?:{names})\(\s*["']([A-Z][A-Z0-9_]*)["']"#)).unwrap())
    };
    if !known_keys.is_empty() || strict_pat.is_some() {
        cache.prepare_py_ast(files);
    }
    let mut prefix_texts = Vec::new();
    let mut non_source_texts = Vec::new();
    for fp in files {
        let rel = rel_path(fp, root);
        let (has_env, has_wrapper, saved_src) = {
            let src = cache.text_ref(fp);
            let need_src = need_full && !known_keys.is_empty();
            (
                src.contains("environ") || src.contains("getenv") || src.contains("ENV_VARS") || src.contains("_env_"),
                wrapper_pat.is_some() && wrappers.iter().any(|w| src.contains(w)),
                need_src.then(|| src.to_owned()),
            )
        };
        if let Some(src) = saved_src {
            prefix_texts.push(src.clone());
            if !source_files.contains(&rel) {
                non_source_texts.push(src);
            }
        }
        let lines = cache.shared_lines(fp);
        if has_env || has_wrapper {
            for (idx, line) in lines.iter().enumerate() {
                let mut found = HashSet::new();
                let mut code = String::new();
                if line.contains("environ") || line.contains("getenv") || line.contains("ENV_VARS") || line.contains("_env_") {
                    code = strip_py_comment(line);
                    for caps in env_read().captures_iter(&code) {
                        found.insert(caps[1].to_string());
                    }
                }
                if has_wrapper
                    && let Some(pat) = &wrapper_pat
                        && wrappers.iter().any(|w| line.contains(w)) {
                            if code.is_empty() { code = strip_py_comment(line); }
                            for caps in pat.captures_iter(&code) {
                                found.insert(caps[1].to_string());
                            }
                        }
                for k in found {
                    facts.env_reads.entry(k).or_default().push(Location::new(rel.clone(), idx + 1));
                }
            }
        }
        if collect_top_defs {
            for (idx, line) in lines.iter().enumerate() {
                if let Some(caps) = top_def().captures(line) {
                    facts.py_top_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel.clone(), idx + 1));
                }
            }
        }
        if !known_keys.is_empty() || strict_pat.is_some() {
            let spans = py_fn_spans(fp, cache);
            for (idx, line) in lines.iter().enumerate() {
                let strict_here: HashSet<String> = strict_pat.as_ref().map(|p| p.captures_iter(line).map(|c| c[1].to_string()).collect()).unwrap_or_default();
                for key in &strict_here {
                    facts.config_strict_reads.insert(key.clone());
                    facts.config_reads.entry(key.clone()).or_default().push(ConfigRead {
                        file: rel.clone(),
                        line: idx + 1,
                        enclosing_fn: Some(enclosing_fn(&spans, idx + 1)),
                        via: None,
                    });
                }
                for caps in dict_get().captures_iter(line) {
                    let key = caps[1].to_string();
                    if strict_here.contains(&key) { continue; }
                    if known_keys.contains(&key) {
                        facts.config_reads.entry(key).or_default().push(ConfigRead {
                            file: rel.clone(),
                            line: idx + 1,
                            enclosing_fn: Some(enclosing_fn(&spans, idx + 1)),
                            via: Some("dict".into()),
                        });
                    } else if need_full && key.len() >= 8 && key.contains('_') {
                        facts.config_typo_candidates.entry(key).or_default().push(Location::new(rel.clone(), idx + 1));
                    }
                }
            }
        }
    }
    if need_full && !known_keys.is_empty() {
        static F_PREFIX_RE: OnceLock<Regex> = OnceLock::new();
        static QUOTED_KEY_RE: OnceLock<Regex> = OnceLock::new();
        let f_prefix_re = F_PREFIX_RE.get_or_init(|| Regex::new(r#"f["']([a-z][a-z0-9_]*_)\{"#).unwrap());
        let quoted_key_re = QUOTED_KEY_RE.get_or_init(|| Regex::new(r#"["'`]([a-z][a-z0-9_]*)["'`]"#).unwrap());
        let blob = non_source_texts.join("\n");
        let prefixes: HashSet<String> = f_prefix_re.captures_iter(&prefix_texts.join("\n")).map(|c| c[1].to_string()).collect();
        let quoted: HashSet<String> = quoted_key_re.captures_iter(&blob).map(|c| c[1].to_string()).collect();
        for k in &known_keys {
            if quoted.contains(k) || prefixes.iter().any(|p| k.starts_with(p)) {
                facts.config_used_keys.insert(k.clone());
            }
        }
    }
    if mode == "check" || mode == "find" || mode == "trace" {
        facts.api_calls.extend(extract_python_api_calls(files, root, cache));
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_in_file(fp: &str, root: &Path, cache: &mut FileCache, query: &str) -> Value {
        let excl = HashSet::new();
        let mut covered = HashSet::new();
        let sq = SymbolQuery { query, limit: 50, exact: true, case_sensitive: true };
        find_python_symbols(sq, &[fp.to_string()], root, cache, &excl, &mut covered)
    }

    #[test]
    fn match_pattern_trystar_and_type_alias_are_supported() {
        let src = "\
type UserId = int
match x:
    case mod.MyCls(consts.MY_CONST) if helper():
        def inner():
            return a
try:
    pass
except* ValueError:
    def nested():
        return 1
";
        let module = PyModule::parse(src, "sample.py").unwrap();
        let spans = fn_spans_from_module(&module);
        let span_names: Vec<&str> = spans.iter().map(|s| s.2.as_str()).collect();
        assert!(span_names.contains(&"inner"), "{span_names:?}");
        assert!(span_names.contains(&"nested"), "{span_names:?}");

        let dir = std::env::temp_dir().join(format!("codemap-lint-py4a-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fp = dir.join("sample.py");
        std::fs::write(&fp, src).unwrap();
        let fp_s = fp.to_string_lossy().into_owned();
        let mut cache = FileCache::new(None);
        let outlined = outline_python_items(&fp_s, &mut cache, "structure", false, false, &[]);
        assert!(outlined.iter().any(|i| i.kind == "type" && i.name == "UserId"), "{outlined:?}");

        let my_cls = find_in_file(&fp_s, &dir, &mut cache, "MyCls");
        assert!(
            my_cls["attrs"].as_array().is_some_and(|a| !a.is_empty()),
            "expected MyCls attr pattern match in {my_cls}"
        );
        let my_const = find_in_file(&fp_s, &dir, &mut cache, "MY_CONST");
        assert!(
            my_const["const_refs"].as_array().is_some_and(|a| !a.is_empty()),
            "expected MY_CONST pattern match in {my_const}"
        );

        let user_id = find_in_file(&fp_s, &dir, &mut cache, "UserId");
        assert!(
            user_id["definitions"]
                .as_array()
                .is_some_and(|a| a.iter().any(|d| d["kind"] == "TypeAlias" && d["name"] == "UserId")),
            "{user_id}"
        );

        let nested = find_in_file(&fp_s, &dir, &mut cache, "nested");
        assert!(
            nested["definitions"]
                .as_array()
                .is_some_and(|a| a.iter().any(|d| d["name"] == "nested")),
            "{nested}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
