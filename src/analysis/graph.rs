use indexmap::IndexSet;
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use serde_json::{json, Value};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

use crate::cache::FileCache;
use crate::constants::HTTP_VERBS;
use crate::discovery::rel_path;
use crate::frameworks::common::{normalize_api_path, route_match_key, RouteMatcher};
use crate::models::{DiscoveredFiles, LayerFacts, RouteDef};
use crate::parsers::html_templates::extract_html_script_lines;
use crate::parsers::javascript::outline_js;
use crate::parsers::js_source::{is_identifier, JsSource};
use crate::parsers::py_ast::{ident, PyModule};
use crate::parsers::rust_lang::{is_rust_identifier, turbofish_call_after, RUST_NON_CALLS};
use crate::parsers::typescript::outline_ts_react;
use crate::parsers::vue_sfc::vue_script_lines;

const JS_KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "typeof", "delete", "void", "await", "new", "function",
];

#[derive(Clone, Debug)]
pub struct GraphNode {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub file: String,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    pub kind: String,
    pub file: String,
    pub line: usize,
}

#[derive(Default)]
pub struct CallGraph {
    pub nodes: HashMap<String, GraphNode>,
    pub outgoing: HashMap<String, Vec<GraphEdge>>,
    pub incoming: HashMap<String, Vec<GraphEdge>>,
    pub by_name: HashMap<String, IndexSet<String>>,
    seen_edges: HashSet<(String, String, String, String, usize)>,
    route_matcher: OnceCell<Option<RouteMatcher>>,
}

impl CallGraph {
    fn add_node(&mut self, node: GraphNode) {
        if node.kind == "route" {
            self.route_matcher.take();
        }
        let should_insert = match self.nodes.get(&node.id) {
            None => true,
            Some(existing) => existing.file.is_empty() && !node.file.is_empty(),
        };
        if should_insert {
            self.nodes.insert(node.id.clone(), node.clone());
        }
        for alias in aliases_for(&node) {
            if alias.is_empty() {
                continue;
            }
            self.by_name.entry(alias).or_default().insert(node.id.clone());
        }
    }

    fn add_alias(&mut self, node_id: &str, alias: String) {
        if alias.is_empty() {
            return;
        }
        self.by_name.entry(alias).or_default().insert(node_id.to_string());
    }

    fn add_edge(&mut self, edge: GraphEdge) {
        let sig = (
            edge.source.clone(),
            edge.target.clone(),
            edge.kind.clone(),
            edge.file.clone(),
            edge.line,
        );
        if !self.seen_edges.insert(sig) {
            return;
        }
        self.outgoing.entry(edge.source.clone()).or_default().push(edge.clone());
        self.incoming.entry(edge.target.clone()).or_default().push(edge);
    }

    pub fn resolve(&self, query: &str) -> Vec<String> {
        let q = query.trim();
        if q.is_empty() {
            return Vec::new();
        }
        if self.nodes.contains_key(q) {
            return vec![q.to_string()];
        }
        if let Some(ids) = self.by_name.get(q) {
            return ids.iter().cloned().collect();
        }
        if q.starts_with('/') {
            let norm = normalize_api_path(q);
            let mut exact: Vec<_> = self
                .nodes
                .iter()
                .filter(|(_, n)| n.kind == "route" && n.label.ends_with(&format!(" {norm}")))
                .map(|(id, _)| id.clone())
                .collect();
            if !exact.is_empty() {
                exact.sort();
                return exact;
            }
            let matcher_opt = self.route_matcher.get_or_init(|| {
                let mut by_path: HashMap<String, HashSet<String>> = HashMap::new();
                for (nid, n) in &self.nodes {
                    if n.kind == "route"
                        && let Some((_, path)) = n.label.split_once(' ') {
                            by_path.entry(path.to_string()).or_default().insert(nid.clone());
                        }
                }
                (!by_path.is_empty()).then(|| RouteMatcher::new(by_path))
            });
            if let Some(matcher) = matcher_opt
                && let Some(matched) = matcher.match_path(&norm) {
                    let mut list: Vec<String> = matched.into_iter().collect();
                    list.sort();
                    return list;
                }
        }
        let ql = q.to_lowercase();
        let mut partial: Vec<_> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.label.to_lowercase() == ql)
            .map(|(id, _)| id.clone())
            .collect();
        if let Some(ids) = self.by_name.get(&format!("robot-name:{}", crate::parsers::robot::robot_name(q, false))) {
            partial.extend(ids.iter().cloned());
        }
        partial.sort();
        partial.dedup();
        partial
    }
}

fn aliases_for(node: &GraphNode) -> Vec<String> {
    let mut out = vec![node.id.clone(), node.label.clone()];
    if node.label.contains('.')
        && let Some(tail) = node.label.rsplit('.').next()
            && !out.contains(&tail.to_string()) {
                out.push(tail.to_string());
            }
    if node.label.contains("::")
        && let Some(tail) = node.label.rsplit("::").next()
            && !out.contains(&tail.to_string()) {
                out.push(tail.to_string());
            }
    if node.kind == "route"
        && let Some((_, path)) = node.label.split_once(' ')
            && !out.contains(&path.to_string()) {
                out.push(path.to_string());
            }
    out
}

struct PyPendingCall {
    src_id: String,
    rel: String,
    callee: String,
    self_qual: Option<String>,
    line: usize,
}

struct PyCallRef {
    name: String,
    receiver: Option<String>,
    is_attr: bool,
    line: usize,
}

struct PyIndexState<'a> {
    graph: &'a mut CallGraph,
    loc_to_node: &'a mut HashMap<(String, usize), String>,
    name_to_nodes: &'a mut HashMap<String, Vec<String>>,
    file_defs: &'a mut HashMap<String, HashMap<String, String>>,
    pending_calls: &'a mut Vec<PyPendingCall>,
}

fn walk_py_scope(
    module: &PyModule,
    stmts: &[Stmt],
    rel: &str,
    cls_stack: &mut Vec<String>,
    state: &mut PyIndexState<'_>,
) {
    for stmt in stmts {
        match stmt {
            Stmt::ClassDef(c) => {
                cls_stack.push(ident(&c.name).to_string());
                walk_py_scope(module, &c.body, rel, cls_stack, state);
                cls_stack.pop();
            }
            Stmt::FunctionDef(f) => {
                register_py_fn(module, ident(&f.name), module.line_of(f.range), &f.body, rel, cls_stack, state);
            }
            Stmt::AsyncFunctionDef(f) => {
                register_py_fn(module, ident(&f.name), module.line_of(f.range), &f.body, rel, cls_stack, state);
            }
            Stmt::If(s) => {
                walk_py_scope(module, &s.body, rel, cls_stack, state);
                walk_py_scope(module, &s.orelse, rel, cls_stack, state);
            }
            Stmt::For(s) => {
                walk_py_scope(module, &s.body, rel, cls_stack, state);
                walk_py_scope(module, &s.orelse, rel, cls_stack, state);
            }
            Stmt::While(s) => {
                walk_py_scope(module, &s.body, rel, cls_stack, state);
                walk_py_scope(module, &s.orelse, rel, cls_stack, state);
            }
            Stmt::With(s) => {
                walk_py_scope(module, &s.body, rel, cls_stack, state);
            }
            Stmt::AsyncWith(s) => {
                walk_py_scope(module, &s.body, rel, cls_stack, state);
            }
            Stmt::AsyncFor(s) => {
                walk_py_scope(module, &s.body, rel, cls_stack, state);
                walk_py_scope(module, &s.orelse, rel, cls_stack, state);
            }
            Stmt::Try(s) => {
                walk_py_scope(module, &s.body, rel, cls_stack, state);
                for h in &s.handlers {
                    let ast::ExceptHandler::ExceptHandler(h) = h;
                    walk_py_scope(module, &h.body, rel, cls_stack, state);
                }
                walk_py_scope(module, &s.orelse, rel, cls_stack, state);
                walk_py_scope(module, &s.finalbody, rel, cls_stack, state);
            }
            Stmt::TryStar(s) => {
                walk_py_scope(module, &s.body, rel, cls_stack, state);
                for h in &s.handlers {
                    let ast::ExceptHandler::ExceptHandler(h) = h;
                    walk_py_scope(module, &h.body, rel, cls_stack, state);
                }
                walk_py_scope(module, &s.orelse, rel, cls_stack, state);
                walk_py_scope(module, &s.finalbody, rel, cls_stack, state);
            }
            Stmt::Match(s) => {
                for case in &s.cases {
                    walk_py_scope(module, &case.body, rel, cls_stack, state);
                }
            }
            _ => {}
        }
    }
}

fn register_py_fn(
    module: &PyModule,
    name: &str,
    line: usize,
    body: &[Stmt],
    rel: &str,
    cls_stack: &[String],
    state: &mut PyIndexState<'_>,
) {
    let qual = if let Some(cls) = cls_stack.last() {
        format!("{cls}.{name}")
    } else {
        name.to_string()
    };
    let nid = format!("py:{rel}:{qual}");
    state.graph.add_node(GraphNode {
        id: nid.clone(),
        kind: "py_fn".into(),
        label: qual.clone(),
        file: rel.to_string(),
        line,
    });
    state.loc_to_node.insert((rel.to_string(), line), nid.clone());
    state.name_to_nodes.entry(name.to_string()).or_default().push(nid.clone());
    if qual != name {
        state.name_to_nodes.entry(qual.clone()).or_default().push(nid.clone());
    }
    let fdefs = state.file_defs.entry(rel.to_string()).or_default();
    fdefs.insert(name.to_string(), nid.clone());
    fdefs.insert(qual, nid.clone());

    for call in py_callees(module, body) {
        if call.is_attr {
            if matches!(call.receiver.as_deref(), Some("self" | "cls"))
                && let Some(cls) = cls_stack.last()
            {
                state.pending_calls.push(PyPendingCall {
                    src_id: nid.clone(),
                    rel: rel.to_string(),
                    self_qual: Some(format!("{cls}.{}", call.name)),
                    callee: call.name,
                    line: call.line,
                });
            }
            continue;
        }
        state.pending_calls.push(PyPendingCall {
            src_id: nid.clone(),
            rel: rel.to_string(),
            callee: call.name,
            self_qual: None,
            line: call.line,
        });
    }
}

enum PyNode<'a> {
    Stmt(&'a Stmt),
    Expr(&'a Expr),
    Handler(&'a ast::ExceptHandler),
    Keyword(&'a ast::Keyword),
}

fn push_stmts<'a>(stack: &mut Vec<PyNode<'a>>, stmts: &'a [Stmt]) {
    for s in stmts {
        stack.push(PyNode::Stmt(s));
    }
}

fn push_exprs<'a>(stack: &mut Vec<PyNode<'a>>, exprs: &'a [Expr]) {
    for e in exprs {
        stack.push(PyNode::Expr(e));
    }
}

/// Mirror Python's `_py_callees`: LIFO traversal over child nodes matching
/// `ast.iter_child_nodes` order, without descending into nested defs/classes.
fn py_callees(module: &PyModule, body: &[Stmt]) -> Vec<PyCallRef> {
    let mut out = Vec::new();
    let mut stack: Vec<PyNode<'_>> = body.iter().map(PyNode::Stmt).collect();
    while let Some(node) = stack.pop() {
        match node {
            PyNode::Stmt(stmt) => match stmt {
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => continue,
                Stmt::Return(s) => {
                    if let Some(v) = &s.value {
                        stack.push(PyNode::Expr(v));
                    }
                }
                Stmt::Delete(s) => push_exprs(&mut stack, &s.targets),
                Stmt::Assign(s) => {
                    push_exprs(&mut stack, &s.targets);
                    stack.push(PyNode::Expr(&s.value));
                }
                Stmt::AugAssign(s) => {
                    stack.push(PyNode::Expr(&s.target));
                    stack.push(PyNode::Expr(&s.value));
                }
                Stmt::AnnAssign(s) => {
                    stack.push(PyNode::Expr(&s.target));
                    stack.push(PyNode::Expr(&s.annotation));
                    if let Some(v) = &s.value {
                        stack.push(PyNode::Expr(v));
                    }
                }
                Stmt::For(s) => {
                    stack.push(PyNode::Expr(&s.target));
                    stack.push(PyNode::Expr(&s.iter));
                    push_stmts(&mut stack, &s.body);
                    push_stmts(&mut stack, &s.orelse);
                }
                Stmt::AsyncFor(s) => {
                    stack.push(PyNode::Expr(&s.target));
                    stack.push(PyNode::Expr(&s.iter));
                    push_stmts(&mut stack, &s.body);
                    push_stmts(&mut stack, &s.orelse);
                }
                Stmt::While(s) => {
                    stack.push(PyNode::Expr(&s.test));
                    push_stmts(&mut stack, &s.body);
                    push_stmts(&mut stack, &s.orelse);
                }
                Stmt::If(s) => {
                    stack.push(PyNode::Expr(&s.test));
                    push_stmts(&mut stack, &s.body);
                    push_stmts(&mut stack, &s.orelse);
                }
                Stmt::With(s) => {
                    for item in &s.items {
                        stack.push(PyNode::Expr(&item.context_expr));
                        if let Some(opt) = &item.optional_vars {
                            stack.push(PyNode::Expr(opt));
                        }
                    }
                    push_stmts(&mut stack, &s.body);
                }
                Stmt::AsyncWith(s) => {
                    for item in &s.items {
                        stack.push(PyNode::Expr(&item.context_expr));
                        if let Some(opt) = &item.optional_vars {
                            stack.push(PyNode::Expr(opt));
                        }
                    }
                    push_stmts(&mut stack, &s.body);
                }
                Stmt::Raise(s) => {
                    if let Some(e) = &s.exc {
                        stack.push(PyNode::Expr(e));
                    }
                    if let Some(c) = &s.cause {
                        stack.push(PyNode::Expr(c));
                    }
                }
                Stmt::Try(s) => {
                    push_stmts(&mut stack, &s.body);
                    for h in &s.handlers {
                        stack.push(PyNode::Handler(h));
                    }
                    push_stmts(&mut stack, &s.orelse);
                    push_stmts(&mut stack, &s.finalbody);
                }
                Stmt::TryStar(s) => {
                    push_stmts(&mut stack, &s.body);
                    for h in &s.handlers {
                        stack.push(PyNode::Handler(h));
                    }
                    push_stmts(&mut stack, &s.orelse);
                    push_stmts(&mut stack, &s.finalbody);
                }
                Stmt::Assert(s) => {
                    stack.push(PyNode::Expr(&s.test));
                    if let Some(m) = &s.msg {
                        stack.push(PyNode::Expr(m));
                    }
                }
                Stmt::Expr(s) => stack.push(PyNode::Expr(&s.value)),
                Stmt::Match(s) => {
                    stack.push(PyNode::Expr(&s.subject));
                    for case in &s.cases {
                        if let Some(g) = &case.guard {
                            stack.push(PyNode::Expr(g));
                        }
                        push_stmts(&mut stack, &case.body);
                    }
                }
                _ => {}
            },
            PyNode::Handler(h) => {
                let ast::ExceptHandler::ExceptHandler(h) = h;
                if let Some(t) = &h.type_ {
                    stack.push(PyNode::Expr(t));
                }
                push_stmts(&mut stack, &h.body);
            }
            PyNode::Keyword(kw) => {
                stack.push(PyNode::Expr(&kw.value));
            }
            PyNode::Expr(expr) => match expr {
                Expr::Call(c) => {
                    let line = module.line_of(c.range());
                    match c.func.as_ref() {
                        Expr::Name(n) => out.push(PyCallRef {
                            name: ident(&n.id).to_string(),
                            receiver: None,
                            is_attr: false,
                            line,
                        }),
                        Expr::Attribute(a) => {
                            let receiver = match a.value.as_ref() {
                                Expr::Name(r) => Some(ident(&r.id).to_string()),
                                _ => None,
                            };
                            out.push(PyCallRef {
                                name: ident(&a.attr).to_string(),
                                receiver,
                                is_attr: true,
                                line,
                            });
                        }
                        _ => {}
                    }
                    stack.push(PyNode::Expr(&c.func));
                    push_exprs(&mut stack, &c.args);
                    for kw in &c.keywords {
                        stack.push(PyNode::Keyword(kw));
                    }
                }
                Expr::BoolOp(e) => push_exprs(&mut stack, &e.values),
                Expr::NamedExpr(e) => {
                    stack.push(PyNode::Expr(&e.target));
                    stack.push(PyNode::Expr(&e.value));
                }
                Expr::BinOp(e) => {
                    stack.push(PyNode::Expr(&e.left));
                    stack.push(PyNode::Expr(&e.right));
                }
                Expr::UnaryOp(e) => stack.push(PyNode::Expr(&e.operand)),
                Expr::Lambda(e) => stack.push(PyNode::Expr(&e.body)),
                Expr::IfExp(e) => {
                    stack.push(PyNode::Expr(&e.test));
                    stack.push(PyNode::Expr(&e.body));
                    stack.push(PyNode::Expr(&e.orelse));
                }
                Expr::Dict(e) => {
                    for k in e.keys.iter().flatten() {
                        stack.push(PyNode::Expr(k));
                    }
                    push_exprs(&mut stack, &e.values);
                }
                Expr::Set(e) => push_exprs(&mut stack, &e.elts),
                Expr::ListComp(e) => {
                    stack.push(PyNode::Expr(&e.elt));
                    for g in &e.generators {
                        stack.push(PyNode::Expr(&g.target));
                        stack.push(PyNode::Expr(&g.iter));
                        push_exprs(&mut stack, &g.ifs);
                    }
                }
                Expr::SetComp(e) => {
                    stack.push(PyNode::Expr(&e.elt));
                    for g in &e.generators {
                        stack.push(PyNode::Expr(&g.target));
                        stack.push(PyNode::Expr(&g.iter));
                        push_exprs(&mut stack, &g.ifs);
                    }
                }
                Expr::DictComp(e) => {
                    stack.push(PyNode::Expr(&e.key));
                    stack.push(PyNode::Expr(&e.value));
                    for g in &e.generators {
                        stack.push(PyNode::Expr(&g.target));
                        stack.push(PyNode::Expr(&g.iter));
                        push_exprs(&mut stack, &g.ifs);
                    }
                }
                Expr::GeneratorExp(e) => {
                    stack.push(PyNode::Expr(&e.elt));
                    for g in &e.generators {
                        stack.push(PyNode::Expr(&g.target));
                        stack.push(PyNode::Expr(&g.iter));
                        push_exprs(&mut stack, &g.ifs);
                    }
                }
                Expr::Await(e) => stack.push(PyNode::Expr(&e.value)),
                Expr::Yield(e) => {
                    if let Some(v) = &e.value {
                        stack.push(PyNode::Expr(v));
                    }
                }
                Expr::YieldFrom(e) => stack.push(PyNode::Expr(&e.value)),
                Expr::Compare(e) => {
                    stack.push(PyNode::Expr(&e.left));
                    push_exprs(&mut stack, &e.comparators);
                }
                Expr::FormattedValue(e) => {
                    stack.push(PyNode::Expr(&e.value));
                    if let Some(fs) = &e.format_spec {
                        stack.push(PyNode::Expr(fs));
                    }
                }
                Expr::JoinedStr(e) => push_exprs(&mut stack, &e.values),
                Expr::Attribute(e) => stack.push(PyNode::Expr(&e.value)),
                Expr::Subscript(e) => {
                    stack.push(PyNode::Expr(&e.value));
                    stack.push(PyNode::Expr(&e.slice));
                }
                Expr::Starred(e) => stack.push(PyNode::Expr(&e.value)),
                Expr::List(e) => push_exprs(&mut stack, &e.elts),
                Expr::Tuple(e) => push_exprs(&mut stack, &e.elts),
                Expr::Slice(e) => {
                    if let Some(l) = &e.lower {
                        stack.push(PyNode::Expr(l));
                    }
                    if let Some(u) = &e.upper {
                        stack.push(PyNode::Expr(u));
                    }
                    if let Some(s) = &e.step {
                        stack.push(PyNode::Expr(s));
                    }
                }
                _ => {}
            },
        }
    }
    out
}

fn index_python(
    graph: &mut CallGraph,
    py_files: &[String],
    root: &Path,
    cache: &mut FileCache,
) -> HashMap<(String, usize), String> {
    let mut loc_to_node = HashMap::new();
    let mut name_to_nodes: HashMap<String, Vec<String>> = HashMap::new();
    let mut file_defs: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut pending_calls: Vec<PyPendingCall> = Vec::new();

    {
        let mut state = PyIndexState {
            graph,
            loc_to_node: &mut loc_to_node,
            name_to_nodes: &mut name_to_nodes,
            file_defs: &mut file_defs,
            pending_calls: &mut pending_calls,
        };
        for fp in py_files {
            let Some(module) = cache.parse_ast(fp) else { continue };
            let rel = rel_path(fp, root);
            let mut cls_stack = Vec::new();
            walk_py_scope(&module, &module.suite, &rel, &mut cls_stack, &mut state);
        }
    }

    for call in pending_calls {
        let target = if let Some(ref qual) = call.self_qual {
            file_defs.get(&call.rel).and_then(|m| m.get(qual)).cloned()
        } else {
            let mut tgt = file_defs
                .get(&call.rel)
                .and_then(|m| m.get(&call.callee))
                .cloned();
            if tgt.is_none()
                && let Some(cands) = name_to_nodes.get(&call.callee)
                && cands.len() == 1
            {
                tgt = Some(cands[0].clone());
            }
            tgt
        };
        if let Some(tgt) = target
            && tgt != call.src_id
        {
            graph.add_edge(GraphEdge {
                source: call.src_id,
                target: tgt,
                kind: "calls".into(),
                file: call.rel,
                line: call.line,
            });
        }
    }
    loc_to_node
}

fn js_direct_calls(source: &JsSource) -> impl Iterator<Item = (&str, usize)> {
    source.tokens.iter().enumerate().filter_map(|(index, token)| {
        let name = token.text.as_str();
        let previous = index.checked_sub(1).map_or("", |i| source.text(i));
        let after_name = index + 1;
        let opening = if source.words_are(after_name, after_name + 2, &["?", "."]) {
            after_name + 2
        } else {
            after_name
        };
        (!matches!(previous, "." | "function")
            && is_identifier(name)
            && !JS_KEYWORDS.contains(&name)
            && source.text(opening) == "(")
            .then_some((name, token.line))
    })
}

fn resolve_js_callee(
    callee: &str,
    rel: &str,
    file_defs: &HashMap<String, HashMap<String, String>>,
    name_to_nodes: &HashMap<String, Vec<String>>,
) -> Option<String> {
    if let Some(tgt) = file_defs.get(rel).and_then(|m| m.get(callee)) {
        return Some(tgt.clone());
    }
    if let Some(cands) = name_to_nodes.get(callee)
        && cands.len() == 1 {
            return Some(cands[0].clone());
        }
    None
}

#[allow(clippy::too_many_arguments)]
fn register_js_file(
    rel: &str,
    lines: &[String],
    is_ts: bool,
    inline_source: Option<JsSource>,
    fp: &str,
    graph: &mut CallGraph,
    cache: &mut FileCache,
    by_file_name: &mut HashMap<(String, String), String>,
    file_spans: &mut HashMap<String, Vec<(usize, usize, String)>>,
    name_to_nodes: &mut HashMap<String, Vec<String>>,
    file_defs: &mut HashMap<String, HashMap<String, String>>,
    pending: &mut Vec<(String, String, usize)>,
) {
    let items = if is_ts {
        outline_ts_react(lines, "")
    } else {
        outline_js(lines)
    };
    for it in items {
        if !matches!(it.kind.as_str(), "fn" | "hook" | "component" | "method") {
            continue;
        }
        let nid = format!("js:{rel}:{}", it.name);
        graph.add_node(GraphNode {
            id: nid.clone(),
            kind: "js_fn".into(),
            label: it.name.clone(),
            file: rel.to_string(),
            line: it.start_line,
        });
        by_file_name.insert((rel.to_string(), it.name.clone()), nid.clone());
        name_to_nodes.entry(it.name.clone()).or_default().push(nid.clone());
        file_defs.entry(rel.to_string()).or_default().insert(it.name.clone(), nid.clone());
        let start = it.start_line.max(1);
        if start <= lines.len() {
            let end = it.end_line.min(lines.len()).max(start);
            file_spans.entry(rel.to_string()).or_default().push((start, end, nid));
        }
    }
    if file_spans.contains_key(rel) {
        let collect_tokens = |source: &JsSource, pending: &mut Vec<(String, String, usize)>| {
            pending.extend(
                js_direct_calls(source).map(|(callee, line)| (rel.to_owned(), callee.to_owned(), line)),
            );
        };
        if let Some(source) = inline_source {
            collect_tokens(&source, pending);
        } else {
            let source = cache.shared_js(fp);
            collect_tokens(&source, pending);
        }
    }
}

type JsIndexResult = (
    HashMap<(String, String), String>,
    HashMap<String, Vec<(usize, usize, String)>>,
    HashMap<String, HashMap<String, String>>,
    HashMap<String, Vec<String>>,
);

fn index_js_ts(
    graph: &mut CallGraph,
    js_ts_files: &[String],
    html_files: &[String],
    root: &Path,
    cache: &mut FileCache,
) -> JsIndexResult {
    let mut by_file_name = HashMap::new();
    let mut file_spans: HashMap<String, Vec<(usize, usize, String)>> = HashMap::new();
    let mut name_to_nodes: HashMap<String, Vec<String>> = HashMap::new();
    let mut file_defs: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut pending: Vec<(String, String, usize)> = Vec::new();

    for fp in js_ts_files {
        let rel = rel_path(fp, root);
        let lines = cache.shared_lines(fp);
        let is_ts = rel.ends_with(".ts") || rel.ends_with(".tsx") || rel.ends_with(".mts") || rel.ends_with(".cts");
        register_js_file(
            &rel,
            &lines,
            is_ts,
            None,
            fp,
            graph,
            cache,
            &mut by_file_name,
            &mut file_spans,
            &mut name_to_nodes,
            &mut file_defs,
            &mut pending,
        );
    }

    for fp in html_files {
        if !cache.lowercase_text(fp).contains("<script") {
            continue;
        }
        let is_vue = fp.ends_with(".vue");
        let lines = {
            let raw_text = cache.text_ref(fp);
            if is_vue {
                vue_script_lines(raw_text)
            } else {
                extract_html_script_lines(raw_text)
            }
        };
        if lines.is_empty() || !lines.iter().any(|l| !l.trim().is_empty()) {
            continue;
        }
        let rel = rel_path(fp, root);
        let inline_source = JsSource::new(&lines.join("\n"));
        register_js_file(
            &rel,
            &lines,
            is_vue,
            Some(inline_source),
            fp,
            graph,
            cache,
            &mut by_file_name,
            &mut file_spans,
            &mut name_to_nodes,
            &mut file_defs,
            &mut pending,
        );
    }

    let span_indices: HashMap<String, SpanIndex> = file_spans
        .iter()
        .map(|(rel, spans)| (rel.clone(), SpanIndex::new(spans)))
        .collect();
    for (rel, callee, line) in pending {
        if let Some(target) = resolve_js_callee(&callee, &rel, &file_defs, &name_to_nodes)
            && let Some(src_id) = span_indices.get(&rel).and_then(|idx| idx.enclosing(line))
            && target != src_id
        {
            graph.add_edge(GraphEdge {
                source: src_id,
                target,
                kind: "calls".into(),
                file: rel,
                line,
            });
        }
    }
    (by_file_name, file_spans, file_defs, name_to_nodes)
}

struct SpanIndex {
    spans: Vec<(usize, usize, String)>,
    prefix_max_end: Vec<usize>,
}

impl SpanIndex {
    fn new(raw: &[(usize, usize, String)]) -> Self {
        let mut spans = raw.to_vec();
        spans.sort_unstable_by_key(|(start, end, _)| (*start, end.saturating_sub(*start)));
        let mut prefix_max_end = Vec::with_capacity(spans.len());
        let mut cur_max = 0usize;
        for &(_, end, _) in &spans {
            cur_max = cur_max.max(end);
            prefix_max_end.push(cur_max);
        }
        Self { spans, prefix_max_end }
    }

    fn enclosing(&self, line: usize) -> Option<String> {
        let hi = self.spans.partition_point(|(start, _, _)| *start <= line);
        let mut best_id: Option<&str> = None;
        let mut best_span = usize::MAX;
        for i in (0..hi).rev() {
            if self.prefix_max_end[i] < line {
                break;
            }
            let (start, end, ref nid) = self.spans[i];
            if line <= end && (end - start) < best_span {
                best_span = end - start;
                best_id = Some(nid.as_str());
            }
        }
        best_id.map(str::to_owned)
    }
}

fn enclosing_js_node(file_spans: &HashMap<String, Vec<(usize, usize, String)>>, rel: &str, line: usize) -> Option<String> {
    let mut best_id: Option<String> = None;
    let mut best_span = usize::MAX;
    for (start, end, nid) in file_spans.get(rel)? {
        if *start <= line && line <= *end && (end - start) < best_span {
            best_span = end - start;
            best_id = Some(nid.clone());
        }
    }
    best_id
}

fn index_rust(graph: &mut CallGraph, rust_files: &[String], root: &Path, cache: &mut FileCache) {
    let mut file_spans: HashMap<String, Vec<(usize, usize, String)>> = HashMap::new();
    let mut fn_by_file: HashMap<String, HashMap<String, Vec<String>>> = HashMap::new();
    let mut global_fns: HashMap<String, Vec<String>> = HashMap::new();
    let mut method_by_file: HashMap<String, HashMap<String, Vec<String>>> = HashMap::new();
    let mut qualified_nodes: HashMap<String, Vec<String>> = HashMap::new();
    let mut pending: Vec<(String, String, Option<String>, bool, bool, usize)> = Vec::new();

    for fp in rust_files {
        let rel = rel_path(fp, root);
        let rs = cache.shared_rust(fp);
        let mut decl_names: HashSet<usize> = HashSet::new();
        for decl in rs.declarations() {
            if !matches!(decl.kind.as_str(), "fn" | "method") {
                continue;
            }
            decl_names.insert(decl.name_index);
            let start_line = rs.line(decl.start);
            let end_line = rs.line(decl.end).max(start_line);
            let nid = format!("rs:{rel}:{}", decl.name);
            graph.add_node(GraphNode {
                id: nid.clone(),
                kind: "rs_fn".into(),
                label: decl.name.clone(),
                file: rel.clone(),
                line: start_line,
            });
            file_spans.entry(rel.clone()).or_default().push((start_line, end_line, nid.clone()));
            if decl.kind == "fn" {
                fn_by_file.entry(rel.clone()).or_default().entry(decl.name.clone()).or_default().push(nid.clone());
                global_fns.entry(decl.name.clone()).or_default().push(nid);
            } else {
                let short = decl.name.rsplit("::").next().unwrap_or(&decl.name).to_string();
                method_by_file.entry(rel.clone()).or_default().entry(short).or_default().push(nid.clone());
                qualified_nodes.entry(decl.name.clone()).or_default().push(nid);
            }
        }
        if file_spans.contains_key(&rel) {
            for (i, tok) in rs.tokens.iter().enumerate() {
                if decl_names.contains(&i)
                    || RUST_NON_CALLS.contains(&tok.text.as_str())
                    || !is_rust_identifier(&tok.text)
                {
                    continue;
                }
                if turbofish_call_after(&rs, i) {
                    let prev = if i > 0 { rs.text(i - 1) } else { "" };
                    let is_dot_call = prev == ".";
                    let is_self_dot = is_dot_call && i >= 2 && rs.text(i - 2) == "self";
                    let qualified_opt = if prev == "::" && i >= 2 && is_rust_identifier(rs.text(i - 2)) {
                        Some(format!("{}::{}", rs.text(i - 2), tok.text))
                    } else {
                        None
                    };
                    pending.push((rel.clone(), tok.text.clone(), qualified_opt, is_dot_call, is_self_dot, tok.line));
                }
            }
        }
    }

    let span_indices: HashMap<String, SpanIndex> = file_spans
        .iter()
        .map(|(rel, spans)| (rel.clone(), SpanIndex::new(spans)))
        .collect();
    for (rel, callee, qualified_opt, is_dot_call, is_self_dot, lineno) in pending {
        let Some(src_id) = span_indices.get(&rel).and_then(|idx| idx.enclosing(lineno)) else {
            continue;
        };
        let mut target: Option<String> = None;
        if is_dot_call {
            if is_self_dot
                && let Some(src_node) = graph.nodes.get(&src_id)
                && let Some((owner, _)) = src_node.label.rsplit_once("::")
            {
                let key = format!("{owner}::{callee}");
                target = qualified_nodes
                    .get(&key)
                    .filter(|v| v.len() == 1)
                    .map(|v| v[0].clone());
            }
            if target.is_none() {
                target = method_by_file
                    .get(&rel)
                    .and_then(|m| m.get(&callee))
                    .filter(|v| v.len() == 1)
                    .map(|v| v[0].clone());
            }
        } else {
            if let Some(ref qual) = qualified_opt {
                target = qualified_nodes
                    .get(qual)
                    .filter(|v| v.len() == 1)
                    .map(|v| v[0].clone());
            }
            if target.is_none() {
                target = fn_by_file
                    .get(&rel)
                    .and_then(|m| m.get(&callee))
                    .filter(|v| v.len() == 1)
                    .map(|v| v[0].clone())
                    .or_else(|| {
                        global_fns
                            .get(&callee)
                            .filter(|v| v.len() == 1)
                            .map(|v| v[0].clone())
                    });
            }
        }
        if let Some(tgt) = target
            && tgt != src_id
        {
            graph.add_edge(GraphEdge {
                source: src_id,
                target: tgt,
                kind: "calls".into(),
                file: rel,
                line: lineno,
            });
        }
    }
}

fn index_robot(
    graph: &mut CallGraph,
    project: &mut crate::parsers::robot::RobotProject,
    py_locs: &HashMap<(String, usize), String>,
) -> HashMap<(String, String), String> {
    use crate::parsers::robot::{robot_name, robot_node_id};
    let mut owners = HashMap::new();
    for (path, keywords) in project.python_library_keywords() {
        let file = path.to_string_lossy().replace('\\', "/");
        for (name, lines) in keywords {
            for &line in lines {
                if let Some(node) = py_locs.get(&(file.clone(), line)) {
                    graph.add_alias(node, format!("robot-name:{name}"));
                }
            }
        }
    }
    let paths: Vec<_> = project.sources.iter().map(|(p, _)| p.clone()).collect();
    for (path, src) in &project.sources {
        let file = path.to_string_lossy().replace('\\', "/");
        for item in &src.definitions {
            let node = robot_node_id(&file, item.start_line);
            graph.add_node(GraphNode {
                id: node.clone(),
                kind: item.kind.clone(),
                label: item.name.clone(),
                file: file.clone(),
                line: item.start_line,
            });
            graph.add_alias(&node, format!("robot-name:{}", robot_name(&item.name, false)));
            owners.insert((file.clone(), item.name.clone()), node);
        }
        if src.calls.iter().any(|c| c.owner == 0) {
            let suite_node = robot_node_id(&file, 0);
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(&file);
            graph.add_node(GraphNode {
                id: suite_node.clone(),
                kind: "robot_suite".into(),
                label: stem.to_string(),
                file: file.clone(),
                line: 0,
            });
            graph.add_alias(&suite_node, format!("robot-name:{}", robot_name(stem, false)));
            owners.insert((file.clone(), String::new()), suite_node);
        }
    }
    for path in paths {
        let file = path.to_string_lossy().replace('\\', "/");
        for call in project.calls(&path) {
            let targets = project.keyword_targets(&path, &call.name);
            if targets.len() != 1 {
                continue;
            }
            let (target, line) = targets.into_iter().next().unwrap();
            let target_file = target.to_string_lossy().replace('\\', "/");
            let node = if target.extension().is_some_and(|e| e == "py") {
                py_locs.get(&(target_file, line)).cloned()
            } else {
                Some(robot_node_id(&target_file, line))
            };
            if let Some(target_node) = node {
                graph.add_edge(GraphEdge {
                    source: robot_node_id(&file, call.owner),
                    target: target_node,
                    kind: "calls".into(),
                    file: file.clone(),
                    line: call.line,
                });
            }
        }
    }
    owners
}

pub fn build_call_graph(facts: &LayerFacts, discovered: &DiscoveredFiles, root: &Path, cache: &mut FileCache) -> CallGraph {
    let mut graph = CallGraph::default();
    let mut robot_project = (!discovered.robot_files.is_empty())
        .then(|| crate::parsers::robot::RobotProject::new(discovered, root, cache));
    let mut py_files = discovered.py_files.clone();
    if let Some(proj) = &robot_project {
        let lib_files = proj.python_library_files(root);
        let seen: HashSet<String> = py_files.iter().cloned().collect();
        for fp in &discovered.py_test_files {
            if lib_files.contains(fp) && !seen.contains(fp) {
                py_files.push(fp.clone());
            }
        }
    }
    cache.prepare_py_ast(&py_files);
    let py_locs = index_python(&mut graph, &py_files, root, cache);
    let robot_owners = robot_project
        .as_mut()
        .map(|proj| index_robot(&mut graph, proj, &py_locs))
        .unwrap_or_default();

    let mut js_seen = HashSet::new();
    let js_files: Vec<String> = discovered
        .js_non_vendor_files
        .iter()
        .chain(discovered.ts_files.iter())
        .filter(|fp| js_seen.insert((*fp).clone()))
        .cloned()
        .collect();
    cache.prepare_js(&js_files);
    let (js_names, js_spans, js_file_defs, js_name_nodes) = index_js_ts(&mut graph, &js_files, &discovered.html_files, root, cache);
    if !discovered.rust_files.is_empty() {
        cache.prepare_rust(&discovered.rust_files);
        index_rust(&mut graph, &discovered.rust_files, root, cache);
    }

    let go_nodes: HashSet<&str> = facts.go_definitions
        .iter()
        .filter(|(_, locations)| locations.len() == 1)
        .map(|(id, _)| id.as_str())
        .collect();

    let mut routes_by_key: HashMap<String, Vec<RouteDef>> = HashMap::new();
    for r in &facts.routes {
        if r.mount_unresolved {
            continue;
        }
        let key = route_match_key(&r.path, &r.norm);
        routes_by_key.entry(key).or_default().push(r.clone());
        let methods: Vec<String> = r
            .method
            .split(',')
            .map(|m| m.trim().to_ascii_uppercase())
            .filter(|m| !m.is_empty())
            .collect();
        for method in methods {
            let route_id = format!("route:{method} {}", r.norm);
            graph.add_node(GraphNode {
                id: route_id.clone(),
                kind: "route".into(),
                label: format!("{method} {}", r.norm),
                file: r.file.clone(),
                line: r.line,
            });
            let mut handler_id = go_nodes.contains(r.go_handler.as_str()).then(|| r.go_handler.clone());
            if r.handler_line > 0 && r.handler_end_line == 0 {
                handler_id = py_locs.get(&(r.file.clone(), r.handler_line)).cloned();
            }
            if handler_id.is_none() && !r.handler.is_empty() {
                let candidates = graph.resolve(&r.handler);
                let same_file: Vec<String> = candidates
                    .iter()
                    .filter(|c| graph.nodes.get(*c).is_some_and(|n| n.file == r.file))
                    .cloned()
                    .collect();
                if same_file.len() == 1 {
                    handler_id = Some(same_file[0].clone());
                } else if candidates.len() == 1 && r.handler_line == 0 && !HTTP_VERBS.contains(&r.handler.as_str()) {
                    handler_id = Some(candidates[0].clone());
                }
            }
            if handler_id.is_none() && !r.handler.is_empty() {
                let hid = format!("sym:{}:{}", r.file, r.handler);
                graph.add_node(GraphNode {
                    id: hid.clone(),
                    kind: "symbol".into(),
                    label: r.handler.clone(),
                    file: r.file.clone(),
                    line: if r.handler_line > 0 { r.handler_line } else { r.line },
                });
                handler_id = Some(hid);
            } else if handler_id.is_none() && r.handler_line > 0 && r.handler_end_line >= r.handler_line {
                let hid = format!("js:{}:<handler:{method} {}:{}>", r.file, r.norm, r.line);
                graph.add_node(GraphNode {
                    id: hid.clone(),
                    kind: "js_fn".into(),
                    label: format!("{method} {} handler", r.norm),
                    file: r.file.clone(),
                    line: r.handler_line,
                });
                let src_path = root.join(&r.file);
                if src_path.is_file() {
                    let src_str = src_path.to_string_lossy().to_string();
                    let source = cache.shared_js(&src_str);
                    for (callee, line) in js_direct_calls(&source)
                        .filter(|(_, line)| (r.handler_line..=r.handler_end_line).contains(line))
                    {
                        if let Some(target) = resolve_js_callee(callee, &r.file, &js_file_defs, &js_name_nodes)
                            && target != hid
                        {
                            graph.add_edge(GraphEdge {
                                source: hid.clone(),
                                target,
                                kind: "calls".into(),
                                file: r.file.clone(),
                                line,
                            });
                        }
                    }
                }
                handler_id = Some(hid);
            }
            if let Some(hid) = handler_id {
                graph.add_edge(GraphEdge {
                    source: route_id,
                    target: hid,
                    kind: "handles".into(),
                    file: r.file.clone(),
                    line: r.line,
                });
            }
        }
    }

    let mut go_ids: Vec<_> = go_nodes.iter().copied().collect();
    go_ids.sort_unstable();
    for id in go_ids {
        let loc = &facts.go_definitions[id][0];
        graph.add_node(GraphNode {
            id: id.into(),
            kind: "go_fn".into(),
            label: id.rsplit(':').next().unwrap_or(id).into(),
            file: loc.file.clone(),
            line: loc.line,
        });
    }
    for call in &facts.go_calls {
        if go_nodes.contains(call.source.as_str()) && go_nodes.contains(call.target.as_str()) {
            graph.add_edge(GraphEdge {
                source: call.source.clone(),
                target: call.target.clone(),
                kind: "calls".into(),
                file: call.site.file.clone(),
                line: call.site.line,
            });
        }
    }

    let matcher = RouteMatcher::new(
        routes_by_key
            .keys()
            .map(|k| (k.clone(), HashSet::from([k.clone()])))
            .collect(),
    );
    for call in &facts.api_calls {
        if call.via == "robot" {
            let Some(owner) = robot_owners.get(&(call.file.clone(), call.enclosing_fn.clone())) else { continue };
            let matched = if crate::parsers::robot::is_local_robot_request(call) {
                matcher.match_path(&call.norm)
            } else {
                None
            };
            let mut connected = false;
            if let Some(keys) = matched {
                let mut sorted_keys: Vec<String> = keys.into_iter().collect();
                sorted_keys.sort();
                for key in sorted_keys {
                    if let Some(routes) = routes_by_key.get(&key) {
                        for r in routes {
                            for method in r.method.split(',').map(|m| m.trim().to_ascii_uppercase()).filter(|m| !m.is_empty()) {
                                if let Some(cm) = &call.method
                                    && method != "ANY" && !cm.eq_ignore_ascii_case(&method) {
                                        continue;
                                    }
                                let route_id = format!("route:{method} {}", r.norm);
                                graph.add_edge(GraphEdge {
                                    source: owner.clone(),
                                    target: route_id,
                                    kind: "fetches".into(),
                                    file: call.file.clone(),
                                    line: call.line,
                                });
                                connected = true;
                            }
                        }
                    }
                }
            }
            if !connected {
                let method = call.method.clone().unwrap_or_else(|| "ANY".into());
                let dest = if !call.norm.is_empty() { &call.norm } else { &call.raw };
                let label = format!("{method} {dest}");
                let nid = format!("robot-request:{}:{}:{method}:{dest}", call.file, call.line);
                graph.add_node(GraphNode {
                    id: nid.clone(),
                    kind: "robot_request".into(),
                    label,
                    file: call.file.clone(),
                    line: call.line,
                });
                graph.add_edge(GraphEdge {
                    source: owner.clone(),
                    target: nid,
                    kind: "fetches".into(),
                    file: call.file.clone(),
                    line: call.line,
                });
            }
            continue;
        }
        if call.via == "path_ref" || call.origin_dynamic || !call.unresolved_arguments.is_empty() {
            continue;
        }
        let Some(keys) = matcher.match_path(&call.norm) else { continue };
        let caller_id = if !call.enclosing_fn.is_empty() {
            if let Some(existing) = js_names.get(&(call.file.clone(), call.enclosing_fn.clone())) {
                existing.clone()
            } else {
                let cid = format!("js:{}:{}", call.file, call.enclosing_fn);
                graph.add_node(GraphNode {
                    id: cid.clone(),
                    kind: "js_fn".into(),
                    label: call.enclosing_fn.clone(),
                    file: call.file.clone(),
                    line: call.line,
                });
                cid
            }
        } else if let Some(enc) = enclosing_js_node(&js_spans, &call.file, call.line) {
            enc
        } else {
            let cid = format!("site:{}:{}", call.file, call.line);
            graph.add_node(GraphNode {
                id: cid.clone(),
                kind: "symbol".into(),
                label: format!("{}:{}", call.file, call.line),
                file: call.file.clone(),
                line: call.line,
            });
            cid
        };
        let mut sorted_keys: Vec<String> = keys.into_iter().collect();
        sorted_keys.sort();
        for key in sorted_keys {
            if let Some(routes) = routes_by_key.get(&key) {
                for r in routes {
                    for method in r.method.split(',').map(|m| m.trim().to_ascii_uppercase()).filter(|m| !m.is_empty()) {
                        if let Some(cm) = &call.method
                            && method != "ANY" && !cm.eq_ignore_ascii_case(&method) {
                                continue;
                            }
                        let route_id = format!("route:{method} {}", r.norm);
                        graph.add_edge(GraphEdge {
                            source: caller_id.clone(),
                            target: route_id,
                            kind: "fetches".into(),
                            file: call.file.clone(),
                            line: call.line,
                        });
                    }
                }
            }
        }
    }
    graph
}

pub fn walk_chain(graph: &CallGraph, start_id: &str, max_depth: usize) -> Value {
    walk_chain_in_direction(graph, start_id, max_depth, false)
}

pub(crate) fn walk_chain_in_direction(graph: &CallGraph, start_id: &str, max_depth: usize, upstream: bool) -> Value {
    let node = graph.nodes.get(start_id).cloned().unwrap_or(GraphNode {
        id: start_id.into(),
        kind: "symbol".into(),
        label: start_id.into(),
        file: String::new(),
        line: 0,
    });
    let mut root = json!({
        "node": node.id,
        "kind": node.kind,
        "label": node.label,
        "file": node.file,
        "line": node.line,
        "depth": 0,
        "children": []
    });
    if max_depth == 0 {
        return root;
    }
    let mut visited = HashSet::from([start_id.to_string()]);
    let mut frontier = VecDeque::from([(start_id.to_string(), 0usize)]);
    let mut children_map: HashMap<String, Vec<Value>> = HashMap::new();
    while let Some((cur, depth)) = frontier.pop_front() {
        if depth >= max_depth {
            continue;
        }
        let edges = if upstream { &graph.incoming } else { &graph.outgoing };
        for edge in edges.get(&cur).into_iter().flatten() {
            let next_id = if upstream { &edge.source } else { &edge.target };
            if !visited.insert(next_id.clone()) {
                continue;
            }
            let nxt = graph.nodes.get(next_id);
            let child = json!({
                "node": next_id,
                "kind": nxt.map(|n| n.kind.clone()).unwrap_or_else(|| "symbol".into()),
                "label": nxt.map(|n| n.label.as_str()).unwrap_or(next_id),
                "edge": edge.kind,
                "file": nxt.filter(|n| !n.file.is_empty()).map(|n| n.file.clone()).unwrap_or(edge.file.clone()),
                "line": nxt.filter(|n| n.line > 0).map(|n| n.line).unwrap_or(edge.line),
                "depth": depth + 1,
                "children": []
            });
            children_map.entry(cur.clone()).or_default().push(child);
            frontier.push_back((next_id.clone(), depth + 1));
        }
    }
    fn attach(node: &mut Value, map: &HashMap<String, Vec<Value>>) {
        let id = node.get("node").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if let Some(kids) = map.get(&id) {
            let mut cloned = kids.clone();
            for child in &mut cloned {
                attach(child, map);
            }
            node["children"] = json!(cloned);
        }
    }
    attach(&mut root, &children_map);
    root
}

pub fn shortest_path(graph: &CallGraph, start_id: &str, end_id: &str, max_depth: usize) -> Option<Vec<Value>> {
    if start_id == end_id {
        return Some(Vec::new());
    }
    if max_depth < 1 {
        return None;
    }
    let mut prev: HashMap<String, (String, GraphEdge)> = HashMap::new();
    let mut q = VecDeque::from([(start_id.to_string(), 0usize)]);
    let mut seen = HashSet::from([start_id.to_string()]);
    while let Some((cur, depth)) = q.pop_front() {
        if depth >= max_depth {
            continue;
        }
        if let Some(edges) = graph.outgoing.get(&cur) {
            for edge in edges {
                if !seen.insert(edge.target.clone()) {
                    continue;
                }
                prev.insert(edge.target.clone(), (cur.clone(), edge.clone()));
                if edge.target == end_id {
                    let mut edges_out = Vec::new();
                    let mut at = end_id.to_string();
                    while at != start_id {
                        let (p, e) = prev.get(&at)?.clone();
                        edges_out.push(e);
                        at = p;
                    }
                    edges_out.reverse();
                    return Some(
                        edges_out
                            .into_iter()
                            .map(|e| {
                                json!({
                                    "from": graph.nodes.get(&e.source).map(|n| n.label.clone()).unwrap_or(e.source.clone()),
                                    "from_id": e.source,
                                    "to": graph.nodes.get(&e.target).map(|n| n.label.clone()).unwrap_or(e.target.clone()),
                                    "to_id": e.target,
                                    "kind": e.kind,
                                    "file": e.file,
                                    "line": e.line
                                })
                            })
                            .collect(),
                    );
                }
                q.push_back((edge.target.clone(), depth + 1));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_index_handles_inverted_span_without_panicking() {
        let idx = SpanIndex::new(&[(10, 5, "a".into()), (2, 4, "b".into())]);
        assert_eq!(idx.enclosing(3).as_deref(), Some("b"));
        assert_eq!(idx.enclosing(7), None);
    }
}
