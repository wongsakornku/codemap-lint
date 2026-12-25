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
use crate::models::{ApiCall, LayerFacts, Location, OutlineItem, ProjectConfig, RouteDef};
use crate::parsers::common::{cap_results, enclosing_fn, exact_text_pattern, sub_limit};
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

fn cap_outline_text(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let keep = limit.saturating_sub(3);
    let mut out: String = text.chars().take(keep).collect();
    out.push_str("...");
    out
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

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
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
                    if let Expr::Name(n) = t {
                        if is_const_name(ident(&n.id)) {
                            items.push(OutlineItem::new("const", ident(&n.id), module.line_of(a.range), module.end_line_of(a.range)));
                        }
                    }
                }
            }
            Stmt::AnnAssign(a) if want_const => {
                if let Expr::Name(n) = a.target.as_ref() {
                    if is_const_name(ident(&n.id)) {
                        items.push(OutlineItem::new("const", ident(&n.id), module.line_of(a.range), module.end_line_of(a.range)));
                    }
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

pub fn outline_python(abs_path: &str, cache: &mut FileCache, _route_label_fn: Option<&dyn Fn(&[String], usize) -> String>) -> Vec<OutlineItem> {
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
    query: &str,
    files: &[String],
    root: &Path,
    cache: &mut FileCache,
    limit: usize,
    exclude_dict_keys: &HashSet<String>,
    exact: bool,
    case_sensitive: bool,
    covered_locs: &mut HashSet<(String, usize)>,
) -> Value {
    let q = query.to_lowercase();
    let text_pat = if exact { Some(exact_text_pattern(query, case_sensitive)) } else { None };
    let word_pat = if {
        static IS_WORD_RE: OnceLock<Regex> = OnceLock::new();
        IS_WORD_RE.get_or_init(|| Regex::new(r"^\w+$").unwrap()).is_match(query)
    } {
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
        let src_lines = cache.shared_lines(fp);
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
        let mut str_candidates: Vec<((usize, usize), usize, String, Vec<String>)> = Vec::new();

        fn dkey(
            kv: &str,
            rkey: (usize, usize),
            lineno: usize,
            rel: &str,
            query: &str,
            query_lower: &str,
            exact: bool,
            case_sensitive: bool,
            excl: &HashSet<String>,
            seen: &mut HashSet<(String, usize, String)>,
            dict_keys: &mut Vec<Value>,
            consumed: &mut HashSet<(usize, usize)>,
        ) {
            consumed.insert(rkey);
            if match_name(kv, query, query_lower, exact, case_sensitive) && !excl.contains(kv) && seen.insert((rel.to_string(), lineno, kv.to_string())) {
                dict_keys.push(json!({"name": kv, "file": rel, "line": lineno}));
            }
        }

        walk_find(&module, &module.suite, "", query, &q, exact, case_sensitive, &rel, &src_lines, word_pat.as_ref(), exclude_dict_keys, &const_def_lines, &mut defs, &mut calls, &mut args, &mut const_refs, &mut raw_attrs, &mut call_attr_locs, &mut dict_keys, &mut seen_defs, &mut seen_calls, &mut seen_consts, &mut seen_dkeys, &mut imports, &mut seen_imports, &mut sql_refs, &mut seen_sql, &mut consumed, &mut str_candidates, &mut dkey);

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

fn scan_sql_range(
    module: &PyModule,
    range: ast::text_size::TextRange,
    rel: &str,
    query: &str,
    query_lower: &str,
    exact: bool,
    case_sensitive: bool,
    seen_sql: &mut HashSet<(String, usize, String)>,
    sql_refs: &mut Vec<Value>,
) {
    let start = usize::from(range.start());
    let end = usize::from(range.end());
    let Some(slice) = module.source.get(start..end) else { return };
    let start_line = module.line_of(range);
    static WORD_RE: OnceLock<Regex> = OnceLock::new();
    let word_re = WORD_RE.get_or_init(|| Regex::new(r"\w+").unwrap());
    for (idx, line_text) in slice.split('\n').enumerate() {
        let lineno = start_line + idx;
        for m in word_re.find_iter(line_text) {
            if match_name(m.as_str(), query, query_lower, exact, case_sensitive)
                && seen_sql.insert((rel.to_string(), lineno, m.as_str().to_string()))
            {
                sql_refs.push(json!({"name": m.as_str(), "file": rel, "line": lineno}));
            }
        }
    }
}

fn walk_find(
    module: &PyModule,
    stmts: &[Stmt],
    cls_ctx: &str,
    query: &str,
    query_lower: &str,
    exact: bool,
    case_sensitive: bool,
    rel: &str,
    src_lines: &[String],
    word_pat: Option<&Regex>,
    excl: &HashSet<String>,
    const_def_lines: &HashSet<(usize, String)>,
    defs: &mut Vec<Value>,
    calls: &mut Vec<Value>,
    args: &mut Vec<Value>,
    const_refs: &mut Vec<Value>,
    raw_attrs: &mut Vec<(String, usize)>,
    call_attr_locs: &mut HashSet<(String, usize, String)>,
    dict_keys: &mut Vec<Value>,
    seen_defs: &mut HashSet<(String, usize, String)>,
    seen_calls: &mut HashSet<(String, usize, String)>,
    seen_consts: &mut HashSet<(String, usize, String)>,
    seen_dkeys: &mut HashSet<(String, usize, String)>,
    imports: &mut Vec<Value>,
    seen_imports: &mut HashSet<(String, usize, String)>,
    sql_refs: &mut Vec<Value>,
    seen_sql: &mut HashSet<(String, usize, String)>,
    consumed: &mut HashSet<(usize, usize)>,
    str_candidates: &mut Vec<((usize, usize), usize, String, Vec<String>)>,
    dkey: &mut dyn FnMut(&str, (usize, usize), usize, &str, &str, &str, bool, bool, &HashSet<String>, &mut HashSet<(String, usize, String)>, &mut Vec<Value>, &mut HashSet<(usize, usize)>),
) {
    if let Some(first) = stmts.first() {
        if let Stmt::Expr(e) = first {
            if const_str(&e.value).is_some() {
                consumed.insert(range_key(e.value.range()));
            }
        }
    }
    for stmt in stmts {
        match stmt {
            Stmt::FunctionDef(f) => {
                let raw = ident(&f.name);
                let full = if cls_ctx.is_empty() { raw.to_string() } else { format!("{cls_ctx}.{raw}") };
                if match_name(raw, query, query_lower, exact, case_sensitive) || match_name(&full, query, query_lower, exact, case_sensitive) {
                    let line = module.line_of(f.range);
                    if seen_defs.insert((rel.to_string(), line, full.clone())) {
                        defs.push(json!({"name": full, "kind": "FunctionDef", "file": rel, "line": line}));
                    }
                }
                for d in &f.decorator_list {
                    walk_expr_find(module, d, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey);
                }
                for a in f.args.posonlyargs.iter().chain(f.args.args.iter()).chain(f.args.kwonlyargs.iter()) {
                    if match_name(ident(&a.def.arg), query, query_lower, exact, case_sensitive) {
                        args.push(json!({"name": ident(&a.def.arg), "file": rel, "line": module.line_of(a.def.range), "kind": "param"}));
                    }
                }
                walk_find(module, &f.body, "", query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
            }
            Stmt::AsyncFunctionDef(f) => {
                let raw = ident(&f.name);
                let full = if cls_ctx.is_empty() { raw.to_string() } else { format!("{cls_ctx}.{raw}") };
                if match_name(raw, query, query_lower, exact, case_sensitive) || match_name(&full, query, query_lower, exact, case_sensitive) {
                    let line = module.line_of(f.range);
                    if seen_defs.insert((rel.to_string(), line, full.clone())) {
                        defs.push(json!({"name": full, "kind": "AsyncFunctionDef", "file": rel, "line": line}));
                    }
                }
                for d in &f.decorator_list {
                    walk_expr_find(module, d, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey);
                }
                for a in f.args.posonlyargs.iter().chain(f.args.args.iter()).chain(f.args.kwonlyargs.iter()) {
                    if match_name(ident(&a.def.arg), query, query_lower, exact, case_sensitive) {
                        args.push(json!({"name": ident(&a.def.arg), "file": rel, "line": module.line_of(a.def.range), "kind": "param"}));
                    }
                }
                walk_find(module, &f.body, "", query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
            }
            Stmt::ClassDef(c) => {
                let full = if cls_ctx.is_empty() { ident(&c.name).to_string() } else { format!("{cls_ctx}.{}", ident(&c.name)) };
                if match_name(ident(&c.name), query, query_lower, exact, case_sensitive) || match_name(&full, query, query_lower, exact, case_sensitive) {
                    let line = module.line_of(c.range);
                    if seen_defs.insert((rel.to_string(), line, full.clone())) {
                        defs.push(json!({"name": full, "kind": "ClassDef", "file": rel, "line": line}));
                    }
                }
                for d in &c.decorator_list {
                    walk_expr_find(module, d, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey);
                }
                walk_find(module, &c.body, &full, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
            }
            Stmt::Import(node) => {
                for alias in &node.names {
                    let short = ident(&alias.name).rsplit('.').next().unwrap_or("");
                    let short_match = if case_sensitive {
                        short == query
                    } else if query.is_ascii() && short.is_ascii() {
                        short.eq_ignore_ascii_case(query)
                    } else {
                        short.to_lowercase() == query_lower
                    };
                    let matched = match_name(ident(&alias.name), query, query_lower, exact, case_sensitive)
                        || (exact && short_match)
                        || alias.asname.as_ref().is_some_and(|a| match_name(ident(a), query, query_lower, exact, case_sensitive));
                    if matched {
                        let line = module.line_of(node.range);
                        if seen_imports.insert((rel.to_string(), line, ident(&alias.name).to_string())) {
                            imports.push(json!({"name": ident(&alias.name), "file": rel, "line": line}));
                        }
                    }
                }
            }
            Stmt::ImportFrom(node) => {
                let module_name = node.module.as_ref().map(ident).unwrap_or("");
                let matched_names: Vec<&str> = node.names.iter().filter(|a| match_name(ident(&a.name), query, query_lower, exact, case_sensitive) || a.asname.as_ref().is_some_and(|n| match_name(ident(n), query, query_lower, exact, case_sensitive))).map(|a| ident(&a.name)).collect();
                let short_mod = module_name.rsplit('.').next().unwrap_or("");
                let mod_short = if case_sensitive {
                    short_mod == query
                } else if query.is_ascii() && short_mod.is_ascii() {
                    short_mod.eq_ignore_ascii_case(query)
                } else {
                    short_mod.to_lowercase() == query_lower
                };
                let mod_hit = !module_name.is_empty() && (match_name(module_name, query, query_lower, exact, case_sensitive) || (exact && mod_short));
                if mod_hit || !matched_names.is_empty() {
                    let label = if mod_hit { module_name.to_string() } else { format!("{module_name}.{}", matched_names.join(",")) };
                    let line = module.line_of(node.range);
                    if seen_imports.insert((rel.to_string(), line, label.clone())) {
                        imports.push(json!({"name": label, "file": rel, "line": line}));
                    }
                }
            }
            _ => {
                walk_stmt_exprs(stmt, &mut |expr| {
                    walk_expr_find(module, expr, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey);
                });
                match stmt {
                    Stmt::For(s) => {
                        walk_find(module, &s.body, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
                        walk_find(module, &s.orelse, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
                    }
                    Stmt::AsyncFor(s) => {
                        walk_find(module, &s.body, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
                        walk_find(module, &s.orelse, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
                    }
                    Stmt::If(s) => {
                        walk_find(module, &s.body, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
                        walk_find(module, &s.orelse, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
                    }
                    Stmt::While(s) => {
                        walk_find(module, &s.body, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
                        walk_find(module, &s.orelse, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
                    }
                    Stmt::With(s) => walk_find(module, &s.body, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey),
                    Stmt::AsyncWith(s) => walk_find(module, &s.body, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey),
                    Stmt::Try(s) => {
                        walk_find(module, &s.body, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
                        for h in &s.handlers {
                            let ast::ExceptHandler::ExceptHandler(h) = h;
                            walk_find(module, &h.body, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
                        }
                        walk_find(module, &s.orelse, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
                        walk_find(module, &s.finalbody, cls_ctx, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, defs, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_defs, seen_calls, seen_consts, seen_dkeys, imports, seen_imports, sql_refs, seen_sql, consumed, str_candidates, dkey);
                    }
                    _ => {}
                }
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
        Stmt::Raise(s) => { if let Some(e) = &s.exc { f(e); } if let Some(c) = &s.cause { f(c); } }
        Stmt::Expr(s) => f(&s.value),
        Stmt::If(s) => f(&s.test),
        Stmt::While(s) => f(&s.test),
        Stmt::For(s) => { f(&s.iter); f(&s.target); }
        Stmt::AsyncFor(s) => { f(&s.iter); f(&s.target); }
        Stmt::With(s) => { for i in &s.items { f(&i.context_expr); } }
        Stmt::AsyncWith(s) => { for i in &s.items { f(&i.context_expr); } }
        _ => {}
    }
}

fn walk_expr_find(
    module: &PyModule,
    expr: &Expr,
    query: &str,
    query_lower: &str,
    exact: bool,
    case_sensitive: bool,
    rel: &str,
    src_lines: &[String],
    word_pat: Option<&Regex>,
    excl: &HashSet<String>,
    const_def_lines: &HashSet<(usize, String)>,
    calls: &mut Vec<Value>,
    args: &mut Vec<Value>,
    const_refs: &mut Vec<Value>,
    raw_attrs: &mut Vec<(String, usize)>,
    call_attr_locs: &mut HashSet<(String, usize, String)>,
    dict_keys: &mut Vec<Value>,
    seen_calls: &mut HashSet<(String, usize, String)>,
    seen_consts: &mut HashSet<(String, usize, String)>,
    seen_dkeys: &mut HashSet<(String, usize, String)>,
    sql_refs: &mut Vec<Value>,
    seen_sql: &mut HashSet<(String, usize, String)>,
    consumed: &mut HashSet<(usize, usize)>,
    str_candidates: &mut Vec<((usize, usize), usize, String, Vec<String>)>,
    dkey: &mut dyn FnMut(&str, (usize, usize), usize, &str, &str, &str, bool, bool, &HashSet<String>, &mut HashSet<(String, usize, String)>, &mut Vec<Value>, &mut HashSet<(usize, usize)>),
) {
    match expr {
        Expr::Call(c) => {
            let line = module.line_of(c.range);
            let cname = call_name(&c.func).to_string();
            if matches!(c.func.as_ref(), Expr::Name(_)) && ["getattr", "hasattr", "setattr", "delattr"].contains(&cname.as_str()) {
                if c.args.len() >= 2 {
                    if let Some(v) = const_str(&c.args[1]) {
                        if match_name(v, query, query_lower, exact, case_sensitive) {
                            consumed.insert(range_key(c.args[1].range()));
                            raw_attrs.push((v.to_string(), line));
                        }
                    }
                }
            }
            if let Expr::Attribute(a) = c.func.as_ref() {
                call_attr_locs.insert((rel.to_string(), line, ident(&a.attr).to_string()));
                if ["get", "pop", "setdefault"].contains(&ident(&a.attr)) {
                    if let Some(arg0) = c.args.first() {
                        if let Some(v) = const_str(arg0) {
                            dkey(v, range_key(arg0.range()), line, rel, query, query_lower, exact, case_sensitive, excl, seen_dkeys, dict_keys, consumed);
                        }
                    }
                }
            }
            if !cname.is_empty() && match_name(&cname, query, query_lower, exact, case_sensitive) && seen_calls.insert((rel.to_string(), line, cname.clone())) {
                calls.push(json!({"name": cname, "file": rel, "line": line}));
            }
            for kw in &c.keywords {
                if let Some(arg) = &kw.arg {
                    if match_name(ident(arg), query, query_lower, exact, case_sensitive) {
                        args.push(json!({"name": ident(arg), "file": rel, "line": module.line_of(kw.range), "kind": "kw"}));
                    }
                }
            }
            walk_expr_find(module, &c.func, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey);
            for a in &c.args { walk_expr_find(module, a, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey); }
            for kw in &c.keywords { walk_expr_find(module, &kw.value, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey); }
        }
        Expr::Name(n) => {
            if ident(&n.id).len() >= 3 && is_const_name(ident(&n.id)) && match_name(ident(&n.id), query, query_lower, exact, case_sensitive) {
                let line = module.line_of(n.range);
                if !const_def_lines.contains(&(line, ident(&n.id).to_string())) && seen_consts.insert((rel.to_string(), line, ident(&n.id).to_string())) {
                    const_refs.push(json!({"name": ident(&n.id), "file": rel, "line": line}));
                }
            }
        }
        Expr::Attribute(a) => {
            let attr_name = ident(&a.attr);
            if match_name(attr_name, query, query_lower, exact, case_sensitive) {
                let line = module.line_of(a.range);
                if attr_name.len() >= 3 && is_const_name(attr_name) && a.ctx == ast::ExprContext::Load {
                    if seen_consts.insert((rel.to_string(), line, attr_name.to_string())) {
                        const_refs.push(json!({"name": attr_name, "file": rel, "line": line}));
                    }
                } else {
                    raw_attrs.push((attr_name.to_string(), line));
                }
            }
            walk_expr_find(module, &a.value, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey);
        }
        Expr::Dict(d) => {
            for k in d.keys.iter().flatten() {
                if let Some(v) = const_str(k) {
                    dkey(v, range_key(k.range()), module.line_of(k.range()), rel, query, query_lower, exact, case_sensitive, excl, seen_dkeys, dict_keys, consumed);
                }
            }
            for v in &d.values { walk_expr_find(module, v, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey); }
        }
        Expr::Subscript(s) => {
            if let Some(v) = const_str(&s.slice) {
                dkey(v, range_key(s.slice.range()), module.line_of(s.range), rel, query, query_lower, exact, case_sensitive, excl, seen_dkeys, dict_keys, consumed);
            }
            walk_expr_find(module, &s.value, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey);
            walk_expr_find(module, &s.slice, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey);
        }
        Expr::Constant(c) => {
            if let Constant::Str(val) = &c.value {
                let line = module.line_of(c.range);
                let rkey = range_key(c.range);
                if word_pat.is_some() && is_sql_text_const(val) {
                    consumed.insert(rkey);
                    scan_sql_range(module, c.range, rel, query, query_lower, exact, case_sensitive, seen_sql, sql_refs);
                } else {
                    str_candidates.push((rkey, line, val.clone(), vec![val.clone()]));
                }
            }
        }
        Expr::JoinedStr(j) => {
            let line = module.line_of(j.range);
            let rkey = range_key(j.range);
            if word_pat.is_some() && joined_sql(j) {
                consumed.insert(rkey);
                scan_sql_range(module, j.range, rel, query, query_lower, exact, case_sensitive, seen_sql, sql_refs);
            } else {
                let text = j.values.iter().map(|v| const_str(v).unwrap_or("{}")).collect::<String>();
                let parts: Vec<String> = j.values.iter().filter_map(const_str).map(|s| s.to_string()).collect();
                str_candidates.push((rkey, line, text, parts));
            }
            for v in &j.values {
                if const_str(v).is_none() {
                    walk_expr_find(module, v, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey);
                }
            }
        }
        Expr::Compare(c) => {
            if let Some(v) = const_str(&c.left) {
                if c.ops.iter().any(|o| matches!(o, ast::CmpOp::In | ast::CmpOp::NotIn)) {
                    dkey(v, range_key(c.left.range()), module.line_of(c.range), rel, query, query_lower, exact, case_sensitive, excl, seen_dkeys, dict_keys, consumed);
                }
            }
            walk_expr_find(module, &c.left, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey);
            for x in &c.comparators { walk_expr_find(module, x, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey); }
        }
        other => {
            visit_children(other, &mut |child| walk_expr_find(module, child, query, query_lower, exact, case_sensitive, rel, src_lines, word_pat, excl, const_def_lines, calls, args, const_refs, raw_attrs, call_attr_locs, dict_keys, seen_calls, seen_consts, seen_dkeys, sql_refs, seen_sql, consumed, str_candidates, dkey));
        }
    }
    let _ = src_lines;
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
                                    if let Expr::Name(n) = t {
                                        if !ident(&n.id).starts_with('_') { keys.insert(ident(&n.id).to_string()); }
                                    }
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
            if let Some(left) = left {
                if left.starts_with('/') || left.starts_with("{}") {
                    return Some(left + &right);
                }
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
                if let Expr::Name(n) = a.value.as_ref() {
                    if http_names.contains(ident(&n.id)) { return true; }
                }
                if let Expr::Attribute(inner) = a.value.as_ref() {
                    if ["request", "requests", "httpx"].contains(&ident(&inner.attr)) { return true; }
                }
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
            Stmt::If(s) => stmts_read_env_param(&s.body, param) || stmts_read_env_param(&s.orelse, param),
            Stmt::While(s) => stmts_read_env_param(&s.body, param) || stmts_read_env_param(&s.orelse, param),
            Stmt::With(s) => stmts_read_env_param(&s.body, param),
            Stmt::Try(s) => {
                stmts_read_env_param(&s.body, param)
                    || s.handlers.iter().any(|h| { let ast::ExceptHandler::ExceptHandler(h) = h; stmts_read_env_param(&h.body, param) })
                    || stmts_read_env_param(&s.orelse, param)
                    || stmts_read_env_param(&s.finalbody, param)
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
                if let Some(mi) = method_idx {
                    if mi < args.len() {
                        method = const_str(args[mi]).map(|v| v.to_ascii_uppercase()).filter(|v| HTTP_VERBS.contains(&v.as_str()));
                    }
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
                if has_wrapper {
                    if let Some(pat) = &wrapper_pat {
                        if wrappers.iter().any(|w| line.contains(w)) {
                            if code.is_empty() { code = strip_py_comment(line); }
                            for caps in pat.captures_iter(&code) {
                                found.insert(caps[1].to_string());
                            }
                        }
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
                    facts.config_reads.entry(key.clone()).or_default().push(json!({"file": rel, "line": idx + 1, "fn": enclosing_fn(&spans, idx + 1)}));
                }
                for caps in dict_get().captures_iter(line) {
                    let key = caps[1].to_string();
                    if strict_here.contains(&key) { continue; }
                    if known_keys.contains(&key) {
                        facts.config_reads.entry(key).or_default().push(json!({"file": rel, "line": idx + 1, "fn": enclosing_fn(&spans, idx + 1), "via": "dict"}));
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
