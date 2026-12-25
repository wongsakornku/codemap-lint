"""Multi-hop cross-layer call graph and BFS / bidirectional shortest-path trace."""
from __future__ import annotations

import ast
import re
from collections import defaultdict, deque
from dataclasses import dataclass, field
from pathlib import Path
from typing import TYPE_CHECKING, Any

from code_map.core.cache import FileCache
from code_map.core.constants import HTTP_VERBS
from code_map.core.models import DiscoveredFiles, LayerFacts, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import RouteMatcher, normalize_api_path, route_match_key
from code_map.parsers.robot import robot_name

if TYPE_CHECKING:
    from code_map.parsers.robot_wiring import RobotProject

_CALL_NAME_RE = re.compile(r"\b([A-Za-z_$][\w$]*)\s*\(")
_JS_KEYWORDS = frozenset(
    {"if", "for", "while", "switch", "catch", "return", "typeof", "delete", "void", "await", "new", "function"}
)


@dataclass(frozen=True, slots=True)
class GraphNode:
    """Vertex in the lightweight multi-hop call graph."""

    id: str
    kind: str
    label: str
    file: str = ""
    line: int = 0


@dataclass(frozen=True, slots=True)
class GraphEdge:
    """Directed relationship between two GraphNodes."""

    source: str
    target: str
    kind: str  # "calls" | "handles" | "fetches"
    file: str = ""
    line: int = 0


@dataclass(slots=True)
class CallGraph:
    """In-memory adjacency lists and name indexes for BFS trace queries."""

    nodes: dict[str, GraphNode] = field(default_factory=dict)
    outgoing: dict[str, list[GraphEdge]] = field(default_factory=lambda: defaultdict(list))
    incoming: dict[str, list[GraphEdge]] = field(default_factory=lambda: defaultdict(list))
    by_name: dict[str, list[str]] = field(default_factory=lambda: defaultdict(list))
    _seen_edges: set[tuple[str, str, str, str, int]] = field(default_factory=set)
    _by_name_sets: dict[str, set[str]] = field(
        default_factory=lambda: defaultdict(set), init=False, repr=False, compare=False,
    )
    _route_matcher: RouteMatcher | None = field(default=None, init=False, repr=False, compare=False)

    def add_node(self, node: GraphNode) -> None:
        existing = self.nodes.get(node.id)
        if existing is None or (not existing.file and node.file):
            self.nodes[node.id] = node
        if node.kind == "route":
            self._route_matcher = None
        for alias in _aliases_for(node):
            self.add_alias(node.id, alias)

    def add_alias(self, node_id: str, alias: str) -> None:
        seen = self._by_name_sets[alias]
        if node_id not in seen:
            seen.add(node_id)
            self.by_name[alias].append(node_id)

    def add_edge(self, edge: GraphEdge) -> None:
        sig = (edge.source, edge.target, edge.kind, edge.file, edge.line)
        if sig in self._seen_edges:
            return
        self._seen_edges.add(sig)
        self.outgoing[edge.source].append(edge)
        self.incoming[edge.target].append(edge)

    def resolve(self, query: str) -> list[str]:
        """Resolve a user target string (node id, function name, or route/path) to node IDs."""
        q = query.strip()
        if not q:
            return []
        if q in self.nodes:
            return [q]
        if q in self.by_name:
            return list(self.by_name[q])
        if q.startswith("/"):
            norm = normalize_api_path(q)
            exact = [nid for nid, n in self.nodes.items() if n.kind == "route" and n.label.endswith(f" {norm}")]
            if exact:
                return sorted(exact)
            if self._route_matcher is None:
                by_path: dict[str, set[str]] = defaultdict(set)
                for nid, n in self.nodes.items():
                    if n.kind == "route" and " " in n.label:
                        by_path[n.label.split(" ", 1)[1]].add(nid)
                self._route_matcher = RouteMatcher(dict(by_path)) if by_path else None
            if self._route_matcher is not None:
                matched = self._route_matcher.match(norm)
                if matched:
                    return sorted(matched)
        q_lower = q.lower()
        partial = [nid for nid, n in self.nodes.items() if n.label.lower() == q_lower]
        return sorted(set(partial) | set(self.by_name.get(f"robot-name:{robot_name(q)}", ())))


def _aliases_for(node: GraphNode) -> tuple[str, ...]:
    out = [node.id, node.label]
    if node.kind in ("robot_keyword", "robot_task", "robot_test", "robot_suite"):
        return node.id, node.label, node.file, f"robot-name:{robot_name(node.label)}"
    if "." in node.label:
        out.append(node.label.rsplit(".", 1)[-1])
    if "::" in node.label:
        out.append(node.label.rsplit("::", 1)[-1])
    if node.kind == "route" and " " in node.label:
        out.append(node.label.split(" ", 1)[1])
    return tuple(dict.fromkeys(a for a in out if a))


_PY_LEAF_NODES = frozenset({
    ast.Name, ast.Constant, ast.Load, ast.Store, ast.Del, ast.arg, ast.alias,
    ast.Pass, ast.Break, ast.Continue, ast.Import, ast.ImportFrom,
    ast.Global, ast.Nonlocal,
    ast.Add, ast.Sub, ast.Mult, ast.MatMult, ast.Div, ast.Mod, ast.Pow,
    ast.LShift, ast.RShift, ast.BitOr, ast.BitXor, ast.BitAnd, ast.FloorDiv,
    ast.Invert, ast.Not, ast.UAdd, ast.USub, ast.And, ast.Or,
    ast.Eq, ast.NotEq, ast.Lt, ast.LtE, ast.Gt, ast.GtE,
    ast.Is, ast.IsNot, ast.In, ast.NotIn,
})


def _py_callees(fn_node: ast.AST) -> list[tuple[str, int]]:
    out: list[tuple[str, int]] = []
    out_append = out.append
    leaf_nodes = _PY_LEAF_NODES
    nested_defs = (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)
    call_cls = ast.Call
    name_cls = ast.Name
    attr_cls = ast.Attribute
    list_cls = list
    ast_cls = ast.AST
    stack: list[ast.AST] = []
    stack_append = stack.append
    stack_pop = stack.pop
    for fname in fn_node._fields:
        child = getattr(fn_node, fname, None)
        ct = type(child)
        if ct is list_cls:
            for item in child:
                if type(item) not in leaf_nodes and isinstance(item, ast_cls):
                    stack_append(item)
        elif ct not in leaf_nodes and isinstance(child, ast_cls):
            stack_append(child)
    while stack:
        node = stack_pop()
        t = type(node)
        if t in nested_defs:
            continue
        if t is call_cls:
            func = node.func
            ft = type(func)
            if ft is name_cls:
                out_append((func.id, node.lineno))
            elif ft is attr_cls:
                out_append((func.attr, node.lineno))
        for fname in node._fields:
            child = getattr(node, fname, None)
            ct = type(child)
            if ct is list_cls:
                for item in child:
                    if type(item) not in leaf_nodes and isinstance(item, ast_cls):
                        stack_append(item)
            elif ct not in leaf_nodes and isinstance(child, ast_cls):
                stack_append(child)
    return out


def _index_python(
    graph: CallGraph,
    py_files: list[str],
    root: Path,
    cache: FileCache,
) -> dict[tuple[str, int], str]:
    loc_to_node: dict[tuple[str, int], str] = {}
    name_to_nodes: dict[str, list[str]] = defaultdict(list)
    file_defs: dict[str, dict[str, str]] = defaultdict(dict)
    pending_calls: list[tuple[str, str, str, int]] = []
    cls_def = ast.ClassDef
    fn_defs = (ast.FunctionDef, ast.AsyncFunctionDef)
    suite_attrs = ("body", "orelse", "finalbody")
    add_node = graph.add_node

    for fp in py_files:
        tree = cache.parse_ast(fp)
        if tree is None or type(tree) is not ast.Module:
            continue
        rel = rel_path(fp, root)
        fdefs = file_defs[rel]
        stack: list[tuple[ast.AST, str]] = [(stmt, "") for stmt in reversed(tree.body)]
        stack_pop = stack.pop
        stack_append = stack.append
        while stack:
            node, cls_ctx = stack_pop()
            t = type(node)
            if t is cls_def:
                for stmt in reversed(node.body):
                    stack_append((stmt, node.name))
                continue
            if t in fn_defs:
                qual = f"{cls_ctx}.{node.name}" if cls_ctx else node.name
                nid = f"py:{rel}:{qual}"
                add_node(GraphNode(id=nid, kind="py_fn", label=qual, file=rel, line=node.lineno))
                loc_to_node[(rel, node.lineno)] = nid
                name_to_nodes[node.name].append(nid)
                if qual != node.name:
                    name_to_nodes[qual].append(nid)
                fdefs[node.name] = nid
                fdefs[qual] = nid
                for callee_name, lineno in _py_callees(node):
                    pending_calls.append((nid, rel, callee_name, lineno))
                continue
            for attr in suite_attrs:
                suite = getattr(node, attr, None)
                if suite:
                    for stmt in reversed(suite):
                        stack_append((stmt, cls_ctx))
            handlers = getattr(node, "handlers", None)
            if handlers:
                for handler in reversed(handlers):
                    for stmt in reversed(handler.body):
                        stack_append((stmt, cls_ctx))
            cases = getattr(node, "cases", None)
            if cases:
                for case in reversed(cases):
                    for stmt in reversed(case.body):
                        stack_append((stmt, cls_ctx))

    for src_id, rel, callee_name, lineno in pending_calls:
        target = file_defs.get(rel, {}).get(callee_name)
        if target is None:
            cands = name_to_nodes.get(callee_name, ())
            if len(cands) == 1:
                target = cands[0]
        if target is not None and target != src_id:
            graph.add_edge(GraphEdge(source=src_id, target=target, kind="calls", file=rel, line=lineno))
    return loc_to_node


def _resolve_js_callee(
    callee: str,
    rel: str,
    file_defs: dict[str, dict[str, str]],
    name_to_nodes: dict[str, list[str]],
) -> str | None:
    target = file_defs.get(rel, {}).get(callee)
    if target is None:
        cands = name_to_nodes.get(callee, ())
        if len(cands) == 1:
            target = cands[0]
    return target


def _index_js_ts(
    graph: CallGraph,
    js_ts_files: list[str],
    root: Path,
    cache: FileCache,
    html_files: list[str] | tuple[str, ...] = (),
) -> tuple[
    dict[tuple[str, str], str],
    dict[str, list[tuple[int, int, str]]],
    dict[str, dict[str, str]],
    dict[str, list[str]],
]:
    from code_map.parsers.javascript import outline_js
    from code_map.parsers.js_source import JSSource, is_identifier
    from code_map.parsers.typescript import outline_ts_react

    by_file_name: dict[tuple[str, str], str] = {}
    file_spans: dict[str, list[tuple[int, int, str]]] = defaultdict(list)
    name_to_nodes: dict[str, list[str]] = defaultdict(list)
    file_defs: dict[str, dict[str, str]] = defaultdict(dict)
    pending: list[tuple[str, str, int]] = []

    def _register(rel: str, lines: list[str], is_ts: bool, source: JSSource | None, fp: str) -> None:
        items = outline_ts_react(lines) if is_ts else outline_js(lines)
        for it in items:
            if it.kind not in ("fn", "hook", "component", "method"):
                continue
            nid = f"js:{rel}:{it.name}"
            graph.add_node(GraphNode(id=nid, kind="js_fn", label=it.name, file=rel, line=it.start_line))
            by_file_name[(rel, it.name)] = nid
            name_to_nodes[it.name].append(nid)
            file_defs[rel][it.name] = nid
            start = max(it.start_line, 1)
            end = min(max(it.end_line, start), len(lines))
            file_spans[rel].append((start, end, nid))

        if rel in file_spans:
            js_src = source if source is not None else cache.read_js(fp)
            for index, token in enumerate(js_src.tokens):
                if (
                    js_src.text(index + 1) == "(" and js_src.text(index - 1) != "function"
                    and token.text not in _JS_KEYWORDS and is_identifier(token.text)
                ):
                    pending.append((rel, token.text, token.line))

    for fp in js_ts_files:
        rel = rel_path(fp, root)
        lines = cache.read_lines(fp)
        _register(rel, lines, rel.endswith((".ts", ".tsx", ".mts", ".cts")), None, fp)

    if html_files:
        from code_map.parsers.html_templates import extract_html_script_lines
        from code_map.parsers.vue_sfc import vue_script_lines

        for fp in html_files:
            if "<script" not in cache.lowercase_text(fp):
                continue
            raw_text = cache.read_text(fp)
            is_vue = fp.endswith(".vue")
            lines = vue_script_lines(raw_text) if is_vue else extract_html_script_lines(raw_text)
            if not lines or not any(line.strip() for line in lines):
                continue
            rel = rel_path(fp, root)
            _register(rel, lines, is_vue, JSSource("\n".join(lines)), fp)

    for rel, callee, lineno in pending:
        target = _resolve_js_callee(callee, rel, file_defs, name_to_nodes)
        if target is None:
            continue
        src_id = _enclosing_js_node(file_spans, rel, lineno)
        if src_id is not None and target != src_id:
            graph.add_edge(GraphEdge(source=src_id, target=target, kind="calls", file=rel, line=lineno))
    return by_file_name, file_spans, file_defs, name_to_nodes


def _enclosing_js_node(file_spans: dict[str, list[tuple[int, int, str]]], rel: str, line: int) -> str | None:
    best_id: str | None = None
    best_span = 10**9
    for start, end, nid in file_spans.get(rel, ()):
        if start <= line <= end and (end - start) < best_span:
            best_span = end - start
            best_id = nid
    return best_id


def _index_robot(
    graph: CallGraph, project: RobotProject, python: dict[tuple[str, int], str],
) -> dict[tuple[str, str], str]:
    from code_map.parsers.robot_wiring import robot_node_id

    owners = {}
    for path, keywords in project.python_libraries.items():
        for name, lines in keywords.items():
            for line in lines:
                if node := python.get((path.as_posix(), line)):
                    graph.add_alias(node, f"robot-name:{name}")
    for path, source in project.sources.items():
        file = path.as_posix()
        for item in source.definitions:
            node = robot_node_id(file, item.start_line)
            graph.add_node(GraphNode(node, item.kind, item.name, file, item.start_line))
            owners[file, item.name] = node
        if any(call.owner == 0 for call in source.calls):
            suite = robot_node_id(file, 0)
            graph.add_node(GraphNode(suite, "robot_suite", path.stem, file))
            owners[file, ""] = suite
    for path in project.sources:
        file = path.as_posix()
        for call in project.calls(path):
            targets = project.keyword_targets(path, call.name)
            if len(targets) != 1:
                continue
            target, line = next(iter(targets))
            target_file = target.as_posix()
            node = python.get((target_file, line)) if target.suffix == ".py" else robot_node_id(target_file, line)
            if node is not None:
                graph.add_edge(GraphEdge(robot_node_id(file, call.owner), node, "calls", file, call.line))
    return owners


def _index_rust(
    graph: CallGraph,
    rust_files: list[str],
    root: Path,
    cache: FileCache,
) -> None:
    from code_map.parsers.rust_lang import _RUST_NON_CALLS, _turbofish_call_after, is_rust_identifier

    file_spans: dict[str, list[tuple[int, int, str]]] = defaultdict(list)
    fn_by_file: dict[str, dict[str, list[str]]] = defaultdict(lambda: defaultdict(list))
    global_fns: dict[str, list[str]] = defaultdict(list)
    method_by_file: dict[str, dict[str, list[str]]] = defaultdict(lambda: defaultdict(list))
    qualified_nodes: dict[str, list[str]] = defaultdict(list)
    pending: list[tuple[str, str, str | None, bool, bool, int]] = []

    for fp in rust_files:
        rel = rel_path(fp, root)
        rs = cache.read_rust(fp)
        decl_names: set[int] = set()
        for decl in rs.declarations():
            if decl.kind not in ("fn", "method"):
                continue
            decl_names.add(decl.name_index)
            start_line = rs.tokens[decl.start].line
            end_line = rs.tokens[decl.end].line
            nid = f"rs:{rel}:{decl.name}"
            graph.add_node(GraphNode(id=nid, kind="rs_fn", label=decl.name, file=rel, line=start_line))
            file_spans[rel].append((start_line, max(end_line, start_line), nid))
            if decl.kind == "fn":
                fn_by_file[rel][decl.name].append(nid)
                global_fns[decl.name].append(nid)
            else:
                short = decl.name.rsplit("::", 1)[-1]
                method_by_file[rel][short].append(nid)
                qualified_nodes[decl.name].append(nid)
        if rel in file_spans:
            for i, tok in enumerate(rs.tokens):
                if i in decl_names or tok.text in _RUST_NON_CALLS or not is_rust_identifier(tok.text):
                    continue
                if _turbofish_call_after(rs, i):
                    prev = rs.text(i - 1)
                    is_dot_call = prev == "."
                    is_self_dot = is_dot_call and rs.text(i - 2) == "self"
                    qualified_opt = (
                        f"{rs.text(i - 2)}::{tok.text}"
                        if prev == "::" and is_rust_identifier(rs.text(i - 2))
                        else None
                    )
                    pending.append((rel, tok.text, qualified_opt, is_dot_call, is_self_dot, tok.line))

    for rel, callee, qualified_opt, is_dot_call, is_self_dot, lineno in pending:
        src_id = _enclosing_js_node(file_spans, rel, lineno)
        if src_id is None:
            continue
        target: str | None = None
        if is_dot_call:
            if is_self_dot:
                src_node = graph.nodes.get(src_id)
                if src_node is not None and "::" in src_node.label:
                    owner = src_node.label.rsplit("::", 1)[0]
                    cands = qualified_nodes.get(f"{owner}::{callee}")
                    if cands and len(cands) == 1:
                        target = cands[0]
            if target is None:
                cands = method_by_file.get(rel, {}).get(callee)
                if cands and len(cands) == 1:
                    target = cands[0]
        else:
            if qualified_opt is not None:
                cands = qualified_nodes.get(qualified_opt)
                if cands and len(cands) == 1:
                    target = cands[0]
            if target is None:
                local = fn_by_file.get(rel, {}).get(callee)
                if local and len(local) == 1:
                    target = local[0]
                else:
                    cands = global_fns.get(callee)
                    if cands and len(cands) == 1:
                        target = cands[0]
        if target is not None and target != src_id:
            graph.add_edge(GraphEdge(source=src_id, target=target, kind="calls", file=rel, line=lineno))


def build_call_graph(
    facts: LayerFacts,
    discovered: DiscoveredFiles,
    root: Path,
    cache: FileCache,
) -> CallGraph:
    """Build a cross-layer directed graph connecting client callers, HTTP routes, and functions."""
    graph = CallGraph()
    robot = None
    py_files = discovered.py_files
    if discovered.robot_files:
        robot = cache.robot_project(discovered, root)
        library_files = {str(root / path) for path in robot.python_libraries}
        py_files = py_files + [fp for fp in discovered.py_test_files if fp in library_files]
    py_locs = _index_python(graph, py_files, root, cache)
    js_files = list(dict.fromkeys(discovered.js_non_vendor_files + discovered.ts_files))
    js_names, js_spans, js_file_defs, js_name_nodes = _index_js_ts(
        graph, js_files, root, cache, html_files=discovered.html_files,
    )
    if discovered.rust_files:
        _index_rust(graph, discovered.rust_files, root, cache)

    go_nodes = {node_id for node_id, locations in facts.go_definitions.items() if len(locations) == 1}
    routes_by_key: dict[str, list[RouteDef]] = defaultdict(list)
    for r in facts.routes:
        if r.mount_unresolved:
            continue
        key = route_match_key(r.path, r.norm)
        routes_by_key[key].append(r)
        methods = [m.strip().upper() for m in r.method.split(",") if m.strip()]
        for method in methods:
            route_id = f"route:{method} {r.norm}"
            graph.add_node(GraphNode(id=route_id, kind="route", label=f"{method} {r.norm}", file=r.file, line=r.line))
            handler_id = r.go_handler if r.go_handler in go_nodes else None
            if r.handler_line and not r.handler_end_line:
                handler_id = py_locs.get((r.file, r.handler_line))
            if handler_id is None and r.handler:
                candidates = graph.resolve(r.handler)
                same_file = [c for c in candidates if graph.nodes[c].file == r.file]
                if len(same_file) == 1:
                    handler_id = same_file[0]
                elif len(candidates) == 1 and not r.handler_line and r.handler not in HTTP_VERBS:
                    handler_id = candidates[0]
            if handler_id is None and r.handler:
                handler_id = f"sym:{r.file}:{r.handler}"
                graph.add_node(
                    GraphNode(
                        id=handler_id,
                        kind="symbol",
                        label=r.handler,
                        file=r.file,
                        line=r.handler_line or r.line,
                    )
                )
            elif handler_id is None and r.handler_line > 0 and r.handler_end_line >= r.handler_line:
                handler_id = f"js:{r.file}:<handler:{method} {r.norm}:{r.line}>"
                graph.add_node(
                    GraphNode(
                        id=handler_id,
                        kind="js_fn",
                        label=f"{method} {r.norm} handler",
                        file=r.file,
                        line=r.handler_line,
                    )
                )
                src_path = root / r.file
                if src_path.is_file():
                    file_lines = cache.read_lines(str(src_path))
                    end_lineno = min(r.handler_end_line, len(file_lines))
                    for lineno in range(r.handler_line, end_lineno + 1):
                        for m in _CALL_NAME_RE.finditer(file_lines[lineno - 1]):
                            callee = m.group(1)
                            if callee in _JS_KEYWORDS:
                                continue
                            target = _resolve_js_callee(callee, r.file, js_file_defs, js_name_nodes)
                            if target is not None and target != handler_id:
                                graph.add_edge(
                                    GraphEdge(source=handler_id, target=target, kind="calls", file=r.file, line=lineno)
                                )
            if handler_id is not None:
                graph.add_edge(GraphEdge(source=route_id, target=handler_id, kind="handles", file=r.file, line=r.line))

    for node_id in sorted(go_nodes):
        loc = facts.go_definitions[node_id][0]
        graph.add_node(GraphNode(node_id, "go_fn", node_id.rsplit(":", 1)[-1], loc.file, loc.line))
    for call in facts.go_calls:
        if call.source in go_nodes and call.target in go_nodes:
            graph.add_edge(GraphEdge(call.source, call.target, "calls", call.site.file, call.site.line))

    robot_owners = _index_robot(graph, robot, py_locs) if robot is not None else {}
    matcher = RouteMatcher({key: {key} for key in routes_by_key})
    for call in facts.api_calls:
        if call.via == "robot":
            from code_map.parsers.robot_wiring import is_local_robot_request

            owner = robot_owners.get((call.file, call.enclosing_fn))
            if owner is None:
                continue
            matched = (matcher.match(call.norm) or ()) if is_local_robot_request(call) else ()
            targets = {
                f"route:{method} {route.norm}"
                for key in matched for route in routes_by_key[key]
                for method in (verb.strip().upper() for verb in route.method.split(","))
                if method in (call.method, "ANY")
            }
            if not targets:
                node = f"robot-request:{call.file}:{call.line}:{call.method}:{call.norm or call.raw}"
                path = call.norm or call.raw or call.wrapper
                label = f"{call.method} {path}"
                graph.add_node(GraphNode(node, "robot_request", label, call.file, call.line))
                targets.add(node)
            for target in sorted(targets):
                graph.add_edge(GraphEdge(owner, target, "fetches", call.file, call.line))
            continue
        if call.via == "path_ref" or call.origin_dynamic or call.unresolved_arguments:
            continue
        matched_keys = matcher.match(call.norm)
        if not matched_keys:
            continue
        if call.enclosing_fn:
            caller_id = js_names.get((call.file, call.enclosing_fn))
            if caller_id is None:
                caller_id = f"js:{call.file}:{call.enclosing_fn}"
                graph.add_node(
                    GraphNode(id=caller_id, kind="js_fn", label=call.enclosing_fn, file=call.file, line=call.line)
                )
        else:
            caller_id = _enclosing_js_node(js_spans, call.file, call.line)
            if caller_id is None:
                caller_id = f"site:{call.file}:{call.line}"
                graph.add_node(
                    GraphNode(id=caller_id, kind="symbol", label=f"{call.file}:{call.line}", file=call.file, line=call.line)
                )
        for key in sorted(matched_keys):
            for r in routes_by_key[key]:
                methods = [m.strip().upper() for m in r.method.split(",") if m.strip()]
                for method in methods:
                    if call.method and method != "ANY" and call.method.upper() != method:
                        continue
                    route_id = f"route:{method} {r.norm}"
                    graph.add_edge(
                        GraphEdge(source=caller_id, target=route_id, kind="fetches", file=call.file, line=call.line)
                    )
    return graph


def walk_chain(
    graph: CallGraph,
    start_id: str,
    *,
    max_depth: int = 4,
    direction: str = "downstream",
) -> dict[str, Any]:
    """Depth-limited BFS tree from ``start_id`` with cycle deduplication."""
    node = graph.nodes[start_id]
    root_tree: dict[str, Any] = {
        "node": node.id,
        "kind": node.kind,
        "label": node.label,
        "file": node.file,
        "line": node.line,
        "depth": 0,
        "children": [],
    }
    if max_depth <= 0:
        return root_tree

    visited: set[str] = {start_id}
    frontier: deque[tuple[str, dict[str, Any]]] = deque([(start_id, root_tree)])
    while frontier:
        cur_id, tree_node = frontier.popleft()
        depth = tree_node["depth"]
        if depth >= max_depth:
            continue
        edges = graph.outgoing.get(cur_id, ()) if direction == "downstream" else graph.incoming.get(cur_id, ())
        for edge in edges:
            nxt_id = edge.target if direction == "downstream" else edge.source
            if nxt_id in visited:
                continue
            visited.add(nxt_id)
            nxt = graph.nodes.get(nxt_id, GraphNode(id=nxt_id, kind="symbol", label=nxt_id))
            child: dict[str, Any] = {
                "node": nxt.id,
                "kind": nxt.kind,
                "label": nxt.label,
                "edge": edge.kind,
                "file": nxt.file or edge.file,
                "line": nxt.line or edge.line,
                "depth": depth + 1,
                "children": [],
            }
            tree_node["children"].append(child)
            frontier.append((nxt_id, child))
    return root_tree


def shortest_path(
    graph: CallGraph,
    start_id: str,
    end_id: str,
    *,
    max_depth: int = 6,
) -> list[dict[str, Any]] | None:
    """Bidirectional BFS shortest path over directed graph edges."""
    if start_id == end_id:
        return []
    if max_depth < 1:
        return None

    fwd_parents: dict[str, tuple[str | None, GraphEdge | None]] = {start_id: (None, None)}
    bwd_parents: dict[str, tuple[str | None, GraphEdge | None]] = {end_id: (None, None)}
    fwd_layer = [start_id]
    bwd_layer = [end_id]

    steps = 0
    while steps < max_depth:
        fwd_layer, meet = _expand_bfs(graph, fwd_layer, fwd_parents, bwd_parents, forward=True)
        steps += 1
        if meet is not None:
            return _stitch_path(graph, meet, fwd_parents, bwd_parents)
        if not fwd_layer:
            return None
        if steps >= max_depth:
            break
        bwd_layer, meet = _expand_bfs(graph, bwd_layer, bwd_parents, fwd_parents, forward=False)
        steps += 1
        if meet is not None:
            return _stitch_path(graph, meet, fwd_parents, bwd_parents)
        if not bwd_layer:
            return None
    return None


def _expand_bfs(
    graph: CallGraph,
    layer: list[str],
    own: dict[str, tuple[str | None, GraphEdge | None]],
    other: dict[str, tuple[str | None, GraphEdge | None]],
    *,
    forward: bool,
) -> tuple[list[str], str | None]:
    nxt_layer: list[str] = []
    for cur in layer:
        edges = graph.outgoing.get(cur, ()) if forward else graph.incoming.get(cur, ())
        for edge in edges:
            nbr = edge.target if forward else edge.source
            if nbr in own:
                continue
            own[nbr] = (cur, edge)
            if nbr in other:
                return nxt_layer, nbr
            nxt_layer.append(nbr)
    return nxt_layer, None


def _stitch_path(
    graph: CallGraph,
    meeting: str,
    fwd_parents: dict[str, tuple[str | None, GraphEdge | None]],
    bwd_parents: dict[str, tuple[str | None, GraphEdge | None]],
) -> list[dict[str, Any]]:
    fwd_edges: list[GraphEdge] = []
    cur: str | None = meeting
    while cur is not None:
        parent, edge = fwd_parents[cur]
        if edge is None:
            break
        fwd_edges.append(edge)
        cur = parent
    fwd_edges.reverse()

    bwd_edges: list[GraphEdge] = []
    cur = meeting
    while cur is not None:
        parent, edge = bwd_parents[cur]
        if edge is None:
            break
        bwd_edges.append(edge)
        cur = parent

    def _edge_dict(edge: GraphEdge) -> dict[str, Any]:
        src = graph.nodes.get(edge.source)
        dst = graph.nodes.get(edge.target)
        return {
            "from": src.label if src else edge.source,
            "from_id": edge.source,
            "to": dst.label if dst else edge.target,
            "to_id": edge.target,
            "kind": edge.kind,
            "file": edge.file,
            "line": edge.line,
        }

    return [_edge_dict(e) for e in fwd_edges + bwd_edges]
