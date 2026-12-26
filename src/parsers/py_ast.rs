use rustpython_parser::ast::{self, Constant, Expr, Ranged, Stmt};
use rustpython_parser::source_code::RandomLocator;
use rustpython_parser::text_size::TextSize;
use rustpython_parser::Parse;
use std::collections::HashMap;

fn compute_line_starts(source: &str) -> Vec<usize> {
    let bytes = source.as_bytes();
    let mut starts = Vec::with_capacity((bytes.len() / 32).max(1) + 1);
    starts.push(0);
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' || (bytes[i] == b'\r' && bytes.get(i + 1) != Some(&b'\n')) {
            starts.push(i + 1);
        }
        i += 1;
    }
    starts
}

#[derive(Clone, Debug)]
pub struct PyModule {
    pub source: String,
    pub suite: ast::Suite,
    line_starts: Vec<usize>,
}

impl PyModule {
    pub fn parse(source: &str, filename: &str) -> Result<Self, (usize, String)> {
        let suite = ast::Suite::parse(source, filename).map_err(|e| {
            let mut locator = RandomLocator::new(source);
            let line = locator.locate(e.offset).row.get() as usize;
            (line, e.error.to_string())
        })?;
        Ok(Self {
            source: source.to_string(),
            suite,
            line_starts: compute_line_starts(source),
        })
    }

    fn line_at(&self, offset: usize) -> usize {
        self.line_starts.partition_point(|&start| start <= offset).max(1)
    }

    fn col_at(&self, offset: usize) -> usize {
        let idx = self.line_starts.partition_point(|&start| start <= offset).saturating_sub(1);
        let start = self.line_starts[idx];
        let end = offset.min(self.source.len());
        self.source.get(start..end).map_or(1, |s| s.chars().count() + 1)
    }

    pub fn line_of(&self, range: ast::text_size::TextRange) -> usize {
        self.line_at(usize::from(range.start()))
    }

    pub fn end_line_of(&self, range: ast::text_size::TextRange) -> usize {
        let end = range.end();
        let offset = if end > TextSize::from(0) { end - TextSize::from(1) } else { end };
        self.line_at(usize::from(offset))
    }

    pub fn col_of(&self, range: ast::text_size::TextRange) -> usize {
        self.col_at(usize::from(range.start()))
    }

    pub fn end_col_of(&self, range: ast::text_size::TextRange) -> usize {
        self.col_at(usize::from(range.end()))
    }
}

pub fn ident(id: &ast::Identifier) -> &str {
    id.as_str()
}

pub fn const_str(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Constant(c) => match &c.value {
            Constant::Str(s) => Some(s.as_str()),
            _ => None,
        },
        _ => None,
    }
}

pub fn call_name(func: &Expr) -> &str {
    match func {
        Expr::Name(n) => ident(&n.id),
        Expr::Attribute(a) => ident(&a.attr),
        _ => "",
    }
}

pub fn call_owner(func: &Expr) -> &str {
    match func {
        Expr::Attribute(a) => match a.value.as_ref() {
            Expr::Name(n) => ident(&n.id),
            _ => "",
        },
        _ => "",
    }
}

pub fn kw_str<'a>(call: &'a ast::ExprCall, name: &str) -> Option<&'a str> {
    call.keywords.iter().find(|kw| kw.arg.as_ref().is_some_and(|a| ident(a) == name)).and_then(|kw| const_str(&kw.value))
}

pub fn methods_kw(call: &ast::ExprCall, default: &str) -> String {
    for kw in &call.keywords {
        if kw.arg.as_ref().is_some_and(|a| ident(a) == "methods") {
            let elts = match &kw.value {
                Expr::List(l) => &l.elts,
                Expr::Tuple(t) => &t.elts,
                Expr::Set(s) => &s.elts,
                _ => continue,
            };
            let ms: Vec<String> = elts.iter().filter_map(const_str).map(|s| s.to_ascii_uppercase()).collect();
            if !ms.is_empty() {
                return ms.join(",");
            }
        }
    }
    default.to_string()
}

pub fn is_const_name(name: &str) -> bool {
    name.len() >= 2 && name.chars().any(|c| c.is_alphabetic()) && name.chars().all(|c| !c.is_alphabetic() || c.is_uppercase())
}

pub fn walk_calls<'a>(suite: &'a [Stmt], out: &mut Vec<&'a ast::ExprCall>) {
    walk_calls_in_scope::<true>(suite, out);
}

pub(crate) fn walk_calls_in_scope<'a, const INCLUDE_NESTED: bool>(suite: &'a [Stmt], out: &mut Vec<&'a ast::ExprCall>) {
    for stmt in suite {
        walk_stmt_calls::<INCLUDE_NESTED>(stmt, out);
    }
}

fn walk_stmt_calls<'a, const INCLUDE_NESTED: bool>(stmt: &'a Stmt, out: &mut Vec<&'a ast::ExprCall>) {
    let walk_calls = walk_calls_in_scope::<INCLUDE_NESTED>;
    let walk_expr_calls = walk_expr_calls::<INCLUDE_NESTED>;
    match stmt {
        Stmt::FunctionDef(f) if INCLUDE_NESTED => {
            for d in &f.decorator_list {
                walk_expr_calls(d, out);
            }
            walk_calls(&f.body, out);
        }
        Stmt::AsyncFunctionDef(f) if INCLUDE_NESTED => {
            for d in &f.decorator_list {
                walk_expr_calls(d, out);
            }
            walk_calls(&f.body, out);
        }
        Stmt::ClassDef(c) if INCLUDE_NESTED => {
            for d in &c.decorator_list {
                walk_expr_calls(d, out);
            }
            for b in &c.bases {
                walk_expr_calls(b, out);
            }
            walk_calls(&c.body, out);
        }
        Stmt::Return(s) => {
            if let Some(v) = &s.value {
                walk_expr_calls(v, out);
            }
        }
        Stmt::Delete(s) => {
            for t in &s.targets {
                walk_expr_calls(t, out);
            }
        }
        Stmt::Assign(s) => {
            walk_expr_calls(&s.value, out);
            for t in &s.targets {
                walk_expr_calls(t, out);
            }
        }
        Stmt::AugAssign(s) => {
            walk_expr_calls(&s.target, out);
            walk_expr_calls(&s.value, out);
        }
        Stmt::AnnAssign(s) => {
            walk_expr_calls(&s.target, out);
            if let Some(v) = &s.value {
                walk_expr_calls(v, out);
            }
        }
        Stmt::For(s) => {
            walk_expr_calls(&s.iter, out);
            walk_calls(&s.body, out);
            walk_calls(&s.orelse, out);
        }
        Stmt::AsyncFor(s) => {
            walk_expr_calls(&s.iter, out);
            walk_calls(&s.body, out);
            walk_calls(&s.orelse, out);
        }
        Stmt::While(s) => {
            walk_expr_calls(&s.test, out);
            walk_calls(&s.body, out);
            walk_calls(&s.orelse, out);
        }
        Stmt::If(s) => {
            walk_expr_calls(&s.test, out);
            walk_calls(&s.body, out);
            walk_calls(&s.orelse, out);
        }
        Stmt::With(s) => {
            for item in &s.items {
                walk_expr_calls(&item.context_expr, out);
            }
            walk_calls(&s.body, out);
        }
        Stmt::AsyncWith(s) => {
            for item in &s.items {
                walk_expr_calls(&item.context_expr, out);
            }
            walk_calls(&s.body, out);
        }
        Stmt::Match(s) => {
            walk_expr_calls(&s.subject, out);
            for case in &s.cases {
                if let Some(guard) = &case.guard {
                    walk_expr_calls(guard, out);
                }
                walk_calls(&case.body, out);
            }
        }
        Stmt::Raise(s) => {
            if let Some(v) = &s.exc {
                walk_expr_calls(v, out);
            }
        }
        Stmt::Try(s) => {
            walk_calls(&s.body, out);
            for h in &s.handlers {
                let ast::ExceptHandler::ExceptHandler(h) = h;
                walk_calls(&h.body, out);
            }
            walk_calls(&s.orelse, out);
            walk_calls(&s.finalbody, out);
        }
        Stmt::TryStar(s) => {
            walk_calls(&s.body, out);
            for h in &s.handlers {
                let ast::ExceptHandler::ExceptHandler(h) = h;
                walk_calls(&h.body, out);
            }
            walk_calls(&s.orelse, out);
            walk_calls(&s.finalbody, out);
        }
        Stmt::Assert(s) => walk_expr_calls(&s.test, out),
        Stmt::Expr(s) => walk_expr_calls(&s.value, out),
        Stmt::TypeAlias(s) => walk_expr_calls(&s.value, out),
        _ => {}
    }
}

fn walk_expr_calls<'a, const INCLUDE_NESTED: bool>(expr: &'a Expr, out: &mut Vec<&'a ast::ExprCall>) {
    let walk_expr_calls = walk_expr_calls::<INCLUDE_NESTED>;
    match expr {
        Expr::Call(c) => {
            out.push(c);
            walk_expr_calls(&c.func, out);
            for a in &c.args {
                walk_expr_calls(a, out);
            }
            for kw in &c.keywords {
                walk_expr_calls(&kw.value, out);
            }
        }
        Expr::BoolOp(e) => {
            for v in &e.values {
                walk_expr_calls(v, out);
            }
        }
        Expr::NamedExpr(e) => {
            walk_expr_calls(&e.target, out);
            walk_expr_calls(&e.value, out);
        }
        Expr::BinOp(e) => {
            walk_expr_calls(&e.left, out);
            walk_expr_calls(&e.right, out);
        }
        Expr::UnaryOp(e) => walk_expr_calls(&e.operand, out),
        Expr::Lambda(e) if INCLUDE_NESTED => walk_expr_calls(&e.body, out),
        Expr::IfExp(e) => {
            walk_expr_calls(&e.test, out);
            walk_expr_calls(&e.body, out);
            walk_expr_calls(&e.orelse, out);
        }
        Expr::Dict(e) => {
            for k in e.keys.iter().flatten() {
                walk_expr_calls(k, out);
            }
            for v in &e.values {
                walk_expr_calls(v, out);
            }
        }
        Expr::Set(e) => {
            for v in &e.elts {
                walk_expr_calls(v, out);
            }
        }
        Expr::ListComp(e) => {
            walk_expr_calls(&e.elt, out);
            for g in &e.generators {
                walk_expr_calls(&g.iter, out);
            }
        }
        Expr::SetComp(e) => {
            walk_expr_calls(&e.elt, out);
            for g in &e.generators {
                walk_expr_calls(&g.iter, out);
            }
        }
        Expr::DictComp(e) => {
            walk_expr_calls(&e.key, out);
            walk_expr_calls(&e.value, out);
            for g in &e.generators {
                walk_expr_calls(&g.iter, out);
            }
        }
        Expr::GeneratorExp(e) => {
            walk_expr_calls(&e.elt, out);
            for g in &e.generators {
                walk_expr_calls(&g.iter, out);
            }
        }
        Expr::Await(e) => walk_expr_calls(&e.value, out),
        Expr::Yield(e) => {
            if let Some(v) = &e.value {
                walk_expr_calls(v, out);
            }
        }
        Expr::YieldFrom(e) => walk_expr_calls(&e.value, out),
        Expr::Compare(e) => {
            walk_expr_calls(&e.left, out);
            for c in &e.comparators {
                walk_expr_calls(c, out);
            }
        }
        Expr::FormattedValue(e) => walk_expr_calls(&e.value, out),
        Expr::JoinedStr(e) => {
            for v in &e.values {
                walk_expr_calls(v, out);
            }
        }
        Expr::Attribute(e) => walk_expr_calls(&e.value, out),
        Expr::Subscript(e) => {
            walk_expr_calls(&e.value, out);
            walk_expr_calls(&e.slice, out);
        }
        Expr::Starred(e) => walk_expr_calls(&e.value, out),
        Expr::List(e) => {
            for v in &e.elts {
                walk_expr_calls(v, out);
            }
        }
        Expr::Tuple(e) => {
            for v in &e.elts {
                walk_expr_calls(v, out);
            }
        }
        Expr::Slice(e) => {
            if let Some(v) = &e.lower {
                walk_expr_calls(v, out);
            }
            if let Some(v) = &e.upper {
                walk_expr_calls(v, out);
            }
            if let Some(v) = &e.step {
                walk_expr_calls(v, out);
            }
        }
        _ => {}
    }
}

pub fn iter_func_defs(suite: &[Stmt]) -> Vec<&Stmt> {
    let mut out = Vec::new();
    visit_func_defs(suite, false, &mut |stmt, _| out.push(stmt));
    out
}

pub fn visit_nested_func_defs<'a>(
    suite: &'a [Stmt],
    visit: &mut impl FnMut(&'a Stmt, &[&'a [Stmt]]),
) {
    visit_func_defs(suite, true, visit);
}

fn visit_func_defs<'a>(
    suite: &'a [Stmt],
    include_nested: bool,
    visit: &mut impl FnMut(&'a Stmt, &[&'a [Stmt]]),
) {
    fn rec<'a>(
        stmts: &'a [Stmt],
        scopes: &mut Vec<&'a [Stmt]>,
        include_nested: bool,
        visit: &mut impl FnMut(&'a Stmt, &[&'a [Stmt]]),
    ) {
        for stmt in stmts {
            let function_body = match stmt {
                Stmt::FunctionDef(f) => Some(f.body.as_slice()),
                Stmt::AsyncFunctionDef(f) => Some(f.body.as_slice()),
                _ => None,
            };
            if let Some(body) = function_body {
                visit(stmt, scopes);
                if include_nested {
                    scopes.push(body);
                    rec(body, scopes, include_nested, visit);
                    scopes.pop();
                }
                continue;
            }
            match stmt {
                Stmt::ClassDef(c) => rec(&c.body, scopes, include_nested, visit),
                Stmt::For(s) => {
                    rec(&s.body, scopes, include_nested, visit);
                    rec(&s.orelse, scopes, include_nested, visit);
                }
                Stmt::AsyncFor(s) => {
                    rec(&s.body, scopes, include_nested, visit);
                    rec(&s.orelse, scopes, include_nested, visit);
                }
                Stmt::While(s) => {
                    rec(&s.body, scopes, include_nested, visit);
                    rec(&s.orelse, scopes, include_nested, visit);
                }
                Stmt::If(s) => {
                    rec(&s.body, scopes, include_nested, visit);
                    rec(&s.orelse, scopes, include_nested, visit);
                }
                Stmt::With(s) => rec(&s.body, scopes, include_nested, visit),
                Stmt::AsyncWith(s) => rec(&s.body, scopes, include_nested, visit),
                Stmt::Match(s) => {
                    for case in &s.cases {
                        rec(&case.body, scopes, include_nested, visit);
                    }
                }
                Stmt::Try(s) => {
                    rec(&s.body, scopes, include_nested, visit);
                    for h in &s.handlers {
                        let ast::ExceptHandler::ExceptHandler(h) = h;
                        rec(&h.body, scopes, include_nested, visit);
                    }
                    rec(&s.orelse, scopes, include_nested, visit);
                    rec(&s.finalbody, scopes, include_nested, visit);
                }
                Stmt::TryStar(s) => {
                    rec(&s.body, scopes, include_nested, visit);
                    for h in &s.handlers {
                        let ast::ExceptHandler::ExceptHandler(h) = h;
                        rec(&h.body, scopes, include_nested, visit);
                    }
                    rec(&s.orelse, scopes, include_nested, visit);
                    rec(&s.finalbody, scopes, include_nested, visit);
                }
                _ => {}
            }
        }
    }
    rec(suite, &mut Vec::new(), include_nested, visit);
}

pub fn constructor_bindings(suite: &[Stmt]) -> impl Iterator<Item = (&str, &ast::ExprCall)> {
    suite.iter().filter_map(|stmt| {
        let (targets, value) = match stmt {
            Stmt::Assign(a) => (a.targets.as_slice(), Some(a.value.as_ref())),
            Stmt::AnnAssign(a) => (std::slice::from_ref(a.target.as_ref()), a.value.as_deref()),
            _ => return None,
        };
        let Some(Expr::Call(call)) = value else { return None };
        Some(targets.iter().filter_map(move |target| match target {
            Expr::Name(n) => Some((ident(&n.id), call)),
            _ => None,
        }))
    }).flatten()
}

pub fn constructor_receivers(suite: &[Stmt], names: &[&str]) -> std::collections::HashSet<String> {
    constructor_bindings(suite)
        .filter(|(_, call)| names.contains(&call_name(&call.func)))
        .map(|(name, _)| name.to_string())
        .collect()
}

pub fn collect_py_imports(
    suite: &[Stmt],
    cur_rel: &str,
    module_to_rel: &HashMap<String, String>,
) -> (HashMap<String, (String, String)>, HashMap<String, String>) {
    fn walk(
        stmts: &[Stmt],
        pkg_parts: &[&str],
        module_to_rel: &HashMap<String, String>,
        imports: &mut HashMap<String, (String, String)>,
        mod_aliases: &mut HashMap<String, String>,
    ) {
        for stmt in stmts {
            match stmt {
                Stmt::ImportFrom(node) => {
                    let mut mod_name = node.module.as_ref().map(ident).unwrap_or("").to_string();
                    let level = node.level.as_ref().map(|n| n.to_usize()).unwrap_or(0);
                    if level > 0 {
                        let up = level - 1;
                        if up > pkg_parts.len() {
                            continue;
                        }
                        let base = if up > 0 { &pkg_parts[..pkg_parts.len() - up] } else { pkg_parts };
                        let mut parts: Vec<&str> = base.to_vec();
                        if !mod_name.is_empty() {
                            parts.extend(mod_name.split('.'));
                        }
                        mod_name = parts.join(".");
                    }
                    let target_rel = if mod_name.is_empty() { None } else { module_to_rel.get(&mod_name).cloned() };
                    for alias in &node.names {
                        let local = alias.asname.as_ref().map(ident).unwrap_or_else(|| ident(&alias.name)).to_string();
                        let cand = if mod_name.is_empty() { ident(&alias.name).to_string() } else { format!("{mod_name}.{}", ident(&alias.name)) };
                        if let Some(sub_rel) = module_to_rel.get(&cand)
                            && target_rel.as_ref() != Some(sub_rel) {
                                mod_aliases.insert(local, sub_rel.clone());
                                continue;
                            }
                        if let Some(trel) = &target_rel {
                            imports.insert(local, (trel.clone(), ident(&alias.name).to_string()));
                        } else if let Some(fallback) = module_to_rel.get(ident(&alias.name)) {
                            mod_aliases.insert(local, fallback.clone());
                        }
                    }
                }
                Stmt::Import(node) => {
                    for alias in &node.names {
                        if let Some(trel) = module_to_rel.get(ident(&alias.name)) {
                            let local = alias.asname.as_ref().map(|a| ident(a).to_string()).unwrap_or_else(|| ident(&alias.name).rsplit('.').next().unwrap_or("").to_string());
                            mod_aliases.insert(local, trel.clone());
                        }
                    }
                }
                // Recurse into compound blocks in the same scope, never into nested defs/classes.
                Stmt::If(s) => {
                    walk(&s.body, pkg_parts, module_to_rel, imports, mod_aliases);
                    walk(&s.orelse, pkg_parts, module_to_rel, imports, mod_aliases);
                }
                Stmt::For(s) => {
                    walk(&s.body, pkg_parts, module_to_rel, imports, mod_aliases);
                    walk(&s.orelse, pkg_parts, module_to_rel, imports, mod_aliases);
                }
                Stmt::AsyncFor(s) => {
                    walk(&s.body, pkg_parts, module_to_rel, imports, mod_aliases);
                    walk(&s.orelse, pkg_parts, module_to_rel, imports, mod_aliases);
                }
                Stmt::While(s) => {
                    walk(&s.body, pkg_parts, module_to_rel, imports, mod_aliases);
                    walk(&s.orelse, pkg_parts, module_to_rel, imports, mod_aliases);
                }
                Stmt::With(s) => walk(&s.body, pkg_parts, module_to_rel, imports, mod_aliases),
                Stmt::AsyncWith(s) => walk(&s.body, pkg_parts, module_to_rel, imports, mod_aliases),
                Stmt::Match(s) => {
                    for case in &s.cases {
                        walk(&case.body, pkg_parts, module_to_rel, imports, mod_aliases);
                    }
                }
                Stmt::Try(s) => {
                    walk(&s.body, pkg_parts, module_to_rel, imports, mod_aliases);
                    for h in &s.handlers {
                        let ast::ExceptHandler::ExceptHandler(h) = h;
                        walk(&h.body, pkg_parts, module_to_rel, imports, mod_aliases);
                    }
                    walk(&s.orelse, pkg_parts, module_to_rel, imports, mod_aliases);
                    walk(&s.finalbody, pkg_parts, module_to_rel, imports, mod_aliases);
                }
                Stmt::TryStar(s) => {
                    walk(&s.body, pkg_parts, module_to_rel, imports, mod_aliases);
                    for h in &s.handlers {
                        let ast::ExceptHandler::ExceptHandler(h) = h;
                        walk(&h.body, pkg_parts, module_to_rel, imports, mod_aliases);
                    }
                    walk(&s.orelse, pkg_parts, module_to_rel, imports, mod_aliases);
                    walk(&s.finalbody, pkg_parts, module_to_rel, imports, mod_aliases);
                }
                _ => {}
            }
        }
    }

    let mut imports = HashMap::new();
    let mut mod_aliases = HashMap::new();
    let pkg_parts: Vec<&str> = cur_rel.trim_end_matches(".py").split('/').collect();
    let pkg_parts = if pkg_parts.is_empty() { pkg_parts } else { pkg_parts[..pkg_parts.len() - 1].to_vec() };
    walk(suite, &pkg_parts, module_to_rel, &mut imports, &mut mod_aliases);
    (imports, mod_aliases)
}

pub fn stmt_range(stmt: &Stmt) -> ast::text_size::TextRange {
    stmt.range()
}

pub fn expr_range(expr: &Expr) -> ast::text_size::TextRange {
    expr.range()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustpython_parser::ast::text_size::TextRange;

    #[test]
    fn match_guard_calls_are_collected() {
        let src = "match x:\n    case y if helper(y):\n        inner(y)\n";
        let module = PyModule::parse(src, "test.py").unwrap();
        let mut calls = Vec::new();
        walk_calls(&module.suite, &mut calls);
        let names: Vec<&str> = calls.iter().map(|c| call_name(&c.func)).collect();
        assert!(names.contains(&"helper"), "expected helper in {names:?}");
        assert!(names.contains(&"inner"), "expected inner in {names:?}");
    }

    #[test]
    fn line_and_col_match_random_locator_across_endings_and_utf8() {
        let src = "a = 'สวัสดี'\r\nb = '🚀'\rdef f():\n    return a + b\n";
        let module = PyModule::parse(src, "test.py").unwrap();
        let mut locator = RandomLocator::new(src);
        let mut valid_offsets: Vec<usize> = src.char_indices().map(|(i, _)| i).collect();
        valid_offsets.push(src.len());
        for &start in &valid_offsets {
            for &end in &valid_offsets {
                if end < start {
                    continue;
                }
                let range = TextRange::new(TextSize::from(start as u32), TextSize::from(end as u32));
                let expected_line = locator.locate(range.start()).row.get() as usize;
                let expected_col = locator.locate(range.start()).column.get() as usize;
                let expected_end_col = locator.locate(range.end()).column.get() as usize;
                assert_eq!(module.line_of(range), expected_line, "line_of {start}..{end}");
                assert_eq!(module.col_of(range), expected_col, "col_of {start}..{end}");
                assert_eq!(module.end_col_of(range), expected_end_col, "end_col_of {start}..{end}");
                let end_off = if range.end() > TextSize::from(0) { range.end() - TextSize::from(1) } else { range.end() };
                if src.is_char_boundary(usize::from(end_off)) {
                    let expected_end_line = locator.locate(end_off).row.get() as usize;
                    assert_eq!(module.end_line_of(range), expected_end_line, "end_line_of {start}..{end}");
                }
            }
        }
    }
}
