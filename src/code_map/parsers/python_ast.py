"""Python AST parser: --outline, --find symbols, env reads, and static config extraction."""
from __future__ import annotations

import ast
import json
import re
from pathlib import Path
from typing import Any, Callable

from code_map.core.cache import FileCache, atomic_write_text
from code_map.core.constants import DEFAULT_OUTPUT_LIMIT, HTTP_VERBS
from code_map.core.models import ApiCall, LayerFacts, Location, OutlineItem, ProjectConfig
from code_map.discovery import rel_path
from code_map.frameworks.common import iter_func_defs, normalize_api_path
from code_map.parsers.common import cap_results, enclosing_fn, exact_text_pattern, sub_limit

_ATTR_FUNCS = frozenset({"getattr", "hasattr", "setattr", "delattr"})
_LEAF_AST_NODES = frozenset({ast.Constant, ast.Name, ast.Import, ast.ImportFrom, ast.Load, ast.Store, ast.Del})
_TOP_DEF_PAT = re.compile(r"^(?:async\s+def|def|class)\s+([A-Za-z_][A-Za-z0-9_]*)\b")
_DICT_GET_PAT = re.compile(r"""(?:\b[A-Za-z_][A-Za-z0-9_]*|\))\.get\(\s*["']([a-zA-Z0-9_]+)["']""")
_ENV_READ_PAT = re.compile(
    r"""(?:os\.environ\.get|os\.environ\.setdefault|os\.getenv|ENV_VARS\.get|_env_\w*|os\.environ\[)\(?\s*["']([A-Z][A-Z0-9_]*)["']"""
)
_SQL_HINT_PAT = re.compile(
    r"\b(?:SELECT|INSERT\s+INTO|UPDATE|DELETE\s+FROM|CREATE\s+(?:TABLE|INDEX)|ALTER\s+TABLE|PRAGMA|WHERE|ORDER\s+BY)\b"
    r"|^\s*(?:AND|OR)\s"
)


def is_const_name(name: str) -> bool:
    return len(name) >= 2 and name.isupper() and any(c.isalpha() for c in name)


def _is_str(node: Any) -> bool:
    return isinstance(node, ast.Constant) and isinstance(node.value, str)


def _is_sql_text(node: ast.AST) -> bool:
    if isinstance(node, ast.Constant):
        return isinstance(node.value, str) and bool(_SQL_HINT_PAT.search(node.value))
    parts = [v.value for v in getattr(node, "values", []) if isinstance(v, ast.Constant) and isinstance(v.value, str)]
    return bool(_SQL_HINT_PAT.search(" ".join(parts)))


def _fn_spans(fp: str, cache: FileCache) -> list[tuple[int, int, str]]:
    tree = cache.parse_ast(fp)
    if tree is None:
        return []
    return sorted(
        (
            (n.lineno, getattr(n, "end_lineno", n.lineno) or n.lineno, n.name)
            for n in ast.walk(tree)
            if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
        ),
        key=lambda t: (t[0], -t[1]),
    )


def _strip_py_comment(line: str) -> str:
    """Strip an unquoted trailing `# ...` Python comment from a single line."""
    in_sq = False
    in_dq = False
    i = 0
    n = len(line)
    while i < n:
        ch = line[i]
        if in_sq or in_dq:
            if ch == "\\" and i + 1 < n:
                i += 2
                continue
            if (in_sq and ch == "'") or (in_dq and ch == '"'):
                in_sq = False
                in_dq = False
        else:
            if ch == "'":
                in_sq = True
            elif ch == '"':
                in_dq = True
            elif ch == "#":
                return line[:i]
        i += 1
    return line


def _cap_text(text: str, limit: int = 140) -> str:
    return text if len(text) <= limit else text[: limit - 3] + "..."


def _python_fn_signature(node: ast.FunctionDef | ast.AsyncFunctionDef) -> str:
    prefix = "async " if isinstance(node, ast.AsyncFunctionDef) else ""
    try:
        args_str = ast.unparse(node.args)
    except Exception:
        args_str = ""
    sig = f"{prefix}({args_str})"
    if node.returns is not None:
        try:
            sig += f" -> {ast.unparse(node.returns)}"
        except Exception:
            pass
    return _cap_text(sig)


def _first_doc_line(doc: str | None) -> str:
    if not doc:
        return ""
    for line in doc.splitlines():
        stripped = line.strip()
        if stripped:
            return _cap_text(stripped)
    return ""


def _literal_emits(node: ast.FunctionDef | ast.AsyncFunctionDef) -> tuple[str, ...]:
    events: dict[str, None] = {}
    pending: list[ast.AST] = list(reversed(node.body))
    while pending:
        child = pending.pop()
        if isinstance(child, (ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)):
            continue
        if isinstance(child, ast.Call) and child.args and _is_str(child.args[0]):
            callee = child.func
            if (
                isinstance(callee, ast.Name) and callee.id == "emit"
                or isinstance(callee, ast.Attribute) and callee.attr == "emit"
            ):
                event = child.args[0].value
                if event and event.isprintable():
                    events[event] = None
        pending.extend(reversed(list(ast.iter_child_nodes(child))))
    return tuple(events)


def outline_python(
    abs_path: Path,
    cache: FileCache,
    route_label_fn: Callable[[ast.AST], str] | None = None,
    *,
    detail: str = "structure",
    include_emits: bool = False,
    include_signatures: bool = False,
    route_labels: dict[int, list[str]] | None = None,
) -> list[OutlineItem]:
    """Extract top-level functions, classes, methods, and UPPER_CASE constants with line ranges."""
    tree = cache.parse_ast(str(abs_path))
    if tree is None or not isinstance(tree, ast.Module):
        return []
    want_sig = include_signatures or detail in ("signatures", "docs")
    want_doc = detail == "docs"
    want_const = detail != "signatures"
    include_emits = include_emits and "emit" in cache.read_text(str(abs_path))
    items: list[OutlineItem] = []

    def function_items(node: ast.FunctionDef | ast.AsyncFunctionDef) -> list[OutlineItem]:
        labels = (route_labels or {}).get(node.lineno) or [route_label_fn(node) if route_label_fn else ""]
        sig = _python_fn_signature(node) if want_sig else ""
        doc = _first_doc_line(ast.get_docstring(node)) if want_doc else ""
        emits = _literal_emits(node) if include_emits and any(labels) else ()
        return [
            OutlineItem("fn", node.name, node.lineno, node.end_lineno or node.lineno,
                        extra=label, signature=sig, doc=doc, emits=emits)
            for label in labels
        ]

    emitted_lines = set()
    for node in tree.body:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            emitted_lines.add(node.lineno)
            items.extend(function_items(node))
        elif isinstance(node, ast.ClassDef):
            end = getattr(node, "end_lineno", node.lineno) or node.lineno
            cls_doc = _first_doc_line(ast.get_docstring(node)) if want_doc else ""
            items.append(OutlineItem("class", node.name, node.lineno, end, doc=cls_doc))
            for sub in node.body:
                if isinstance(sub, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    emitted_lines.add(sub.lineno)
                    sub_end = getattr(sub, "end_lineno", sub.lineno) or sub.lineno
                    sub_route = route_label_fn(sub) if route_label_fn else ""
                    sub_sig = _python_fn_signature(sub) if want_sig else ""
                    sub_doc = _first_doc_line(ast.get_docstring(sub)) if want_doc else ""
                    items.append(
                        OutlineItem(
                            "method", f"{node.name}.{sub.name}", sub.lineno, sub_end,
                            extra=sub_route, signature=sub_sig, doc=sub_doc,
                            emits=_literal_emits(sub) if include_emits and sub_route else (),
                        )
                    )
        elif want_const and isinstance(node, (ast.Assign, ast.AnnAssign)):
            targets = node.targets if isinstance(node, ast.Assign) else [node.target]
            end = getattr(node, "end_lineno", node.lineno) or node.lineno
            for t in targets:
                if isinstance(t, ast.Name) and is_const_name(t.id):
                    items.append(OutlineItem("const", t.id, node.lineno, end))
    if route_labels and route_labels.keys() - emitted_lines:
        for node in iter_func_defs(tree.body):
            if node.lineno in route_labels and node.lineno not in emitted_lines:
                items.extend(function_items(node))
        items.sort(key=lambda item: item.start_line)
    return items


def _symbol_line_scores(lines: list[str], needle: str) -> list[int]:
    """Prefix sums for pruning statements when searching for an ASCII identifier.

    Keep normalized identifiers, escaped strings and adjacent string literals.
    Four quotes suffice for two literals, even across a line break.
    """
    scores = [0]
    for line in lines:
        if not line.isascii() or "\\" in line or needle in line.lower():
            scores.append(scores[-1] + 4)
        else:
            scores.append(scores[-1] + line.count("'") + line.count('"'))
    return scores


_ADJACENT_STR_RE = re.compile(r"""["'](?:\s|#[^\n]*\n)*[rRbBfFuU]{0,2}["']""")
_PY_ENV_WRAPPER_HINT_RE = re.compile(
    r"""\b(?:getenv|environ\.(?:get|setdefault))\s*\(\s*(?!["'])|\benviron\s*\[\s*(?!["'])"""
)


def find_python_symbols(
    query: str,
    files: list[str],
    root: Path,
    cache: FileCache,
    limit: int = DEFAULT_OUTPUT_LIMIT,
    exclude_dict_keys: set[str] | None = None,
    exact: bool = False,
    case_sensitive: bool = False,
    covered_locs: set[tuple[str, int]] | None = None,
) -> dict[str, Any]:
    """Search Python AST for definitions, calls, attrs, constants, dict keys, args, SQL refs, imports, and strings."""
    q = query.lower()
    excl = exclude_dict_keys or set()
    text_pat = exact_text_pattern(query, case_sensitive=case_sensitive) if exact else None

    def _match_name(cand: str) -> bool:
        if case_sensitive:
            return cand == query if exact else query in cand
        cl = cand.lower()
        return cl == q if exact else q in cl

    defs: list[dict[str, Any]] = []
    calls: list[dict[str, Any]] = []
    attrs: list[dict[str, Any]] = []
    dict_keys: list[dict[str, Any]] = []
    imports: list[dict[str, Any]] = []
    sql_refs: list[dict[str, Any]] = []
    const_refs: list[dict[str, Any]] = []
    args: list[dict[str, Any]] = []
    strs: list[dict[str, Any]] = []

    seen_defs: set[tuple[str, int, str]] = set()
    seen_calls: set[tuple[str, int, str]] = set()
    seen_consts: set[tuple[str, int, str]] = set()
    seen_attrs: set[tuple[str, int, str]] = set()
    seen_dkeys: set[tuple[str, int, str]] = set()
    seen_imports: set[tuple[str, int, str]] = set()
    seen_sql: set[tuple[str, int, str]] = set()
    seen_strs: set[tuple[str, int]] = set()

    if re.fullmatch(r"\w+", query):
        re_flags = 0 if case_sensitive else re.I
        word_pat = (
            re.compile(r"(?<!\w)" + re.escape(query) + r"(?!\w)", re_flags)
            if exact
            else re.compile(r"(?<![\w])[\w]*" + re.escape(query) + r"[\w]*(?![\w])", re_flags)
        )
    else:
        word_pat = None

    iter_children = ast.iter_child_nodes

    for fp in files:
        if query.isascii():
            src = cache.read_text(fp)
            if (
                src.isascii()
                and q not in cache.lowercase_text(fp)
                and "\\" not in src
                and _ADJACENT_STR_RE.search(src) is None
            ):
                continue
        tree = cache.parse_ast(fp)
        if tree is None or not isinstance(tree, ast.Module):
            continue
        rel = rel_path(fp, root)
        src_lines = cache.read_lines(fp)
        # splitlines() also splits on form feeds etc., unlike AST line numbers.
        scores = None
        if query.isascii() and word_pat and len(src_lines) >= 64:
            source = cache.read_text(fp)
            if len(src_lines) == source.count("\n") + (not source.endswith("\n")):
                scores = _symbol_line_scores(src_lines, q)

        const_def_lines: set[tuple[int, str]] = set()
        for top in tree.body:
            targets: list[tuple[str, int]] = []
            if isinstance(top, ast.Assign):
                targets = [(t.id, top.lineno) for t in top.targets if isinstance(t, ast.Name)]
            elif isinstance(top, ast.AnnAssign) and isinstance(top.target, ast.Name):
                targets = [(top.target.id, top.lineno)]
            for cname, clino in targets:
                if is_const_name(cname) and _match_name(cname):
                    sig = (rel, clino, cname)
                    if sig not in seen_defs:
                        seen_defs.add(sig)
                        defs.append({"name": cname, "kind": "Const", "file": rel, "line": clino})
                    const_def_lines.add((clino, cname))

        call_attr_locs: set[tuple[str, int, str]] = set()
        raw_attrs: list[tuple[str, int]] = []
        consumed: set[int] = set()
        str_candidates: list[ast.JoinedStr | ast.Constant] = []

        def _dkey(cnode: Any, lineno: int, _rel: str = rel, _consumed: set[int] = consumed) -> None:
            _consumed.add(id(cnode))
            kv = cnode.value
            if _match_name(kv) and kv not in excl:
                sig = (_rel, lineno, kv)
                if sig not in seen_dkeys:
                    seen_dkeys.add(sig)
                    dict_keys.append({"name": kv, "file": _rel, "line": lineno})

        stack: list[tuple[ast.AST, str]] = [(tree, "")]
        while stack:
            node, cls_ctx = stack.pop()
            cls = node.__class__
            child_cls = cls_ctx
            # Decorators precede a definition's lineno. Qualified class names
            # can also match via the enclosing class, outside this statement.
            if (
                scores is not None and isinstance(node, ast.stmt) and node.end_lineno
                and scores[node.end_lineno] - scores[node.lineno - 1] < 4
                and not getattr(node, "decorator_list", None)
                and not (cls_ctx and _match_name(cls_ctx))
            ):
                continue

            if cls in (ast.Module, ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef):
                body = node.body  # type: ignore[attr-defined]
                if body and body[0].__class__ is ast.Expr and body[0].value.__class__ is ast.Constant:
                    consumed.add(id(body[0].value))
                if cls is ast.ClassDef:
                    full_name = f"{cls_ctx}.{node.name}" if cls_ctx else node.name  # type: ignore[attr-defined]
                    if _match_name(node.name) or _match_name(full_name):  # type: ignore[attr-defined]
                        sig = (rel, node.lineno, full_name)  # type: ignore[attr-defined]
                        if sig not in seen_defs:
                            seen_defs.add(sig)
                            defs.append({"name": full_name, "kind": "ClassDef", "file": rel, "line": node.lineno})  # type: ignore[attr-defined]
                    child_cls = full_name
                elif cls is not ast.Module:
                    raw_name = node.name  # type: ignore[attr-defined]
                    full_name = f"{cls_ctx}.{raw_name}" if cls_ctx else raw_name
                    if _match_name(raw_name) or _match_name(full_name):
                        sig = (rel, node.lineno, full_name)  # type: ignore[attr-defined]
                        if sig not in seen_defs:
                            seen_defs.add(sig)
                            defs.append({"name": full_name, "kind": cls.__name__, "file": rel, "line": node.lineno})  # type: ignore[attr-defined]
                    child_cls = ""
            elif cls is ast.arg:
                if _match_name(node.arg):  # type: ignore[attr-defined]
                    args.append({"name": node.arg, "file": rel, "line": node.lineno, "kind": "param"})  # type: ignore[attr-defined]
            elif cls is ast.keyword:
                kw_arg = node.arg  # type: ignore[attr-defined]
                if kw_arg and _match_name(kw_arg):
                    args.append({"name": kw_arg, "file": rel, "line": getattr(node, "lineno", 0) or 0, "kind": "kw"})
            elif cls is ast.Call:
                cnode = node  # type: ignore[assignment]
                cname: str | None = None
                fcls = cnode.func.__class__  # type: ignore[attr-defined]
                if fcls is ast.Name:
                    cname = cnode.func.id  # type: ignore[attr-defined]
                    if cname in _ATTR_FUNCS and len(cnode.args) >= 2 and _is_str(cnode.args[1]) and _match_name(cnode.args[1].value):  # type: ignore[attr-defined]
                        consumed.add(id(cnode.args[1]))  # type: ignore[attr-defined]
                        raw_attrs.append((cnode.args[1].value, cnode.lineno))  # type: ignore[attr-defined]
                elif fcls is ast.Attribute:
                    cname = cnode.func.attr  # type: ignore[attr-defined]
                    call_attr_locs.add((rel, cnode.lineno, cname))  # type: ignore[attr-defined]
                    if cname in ("get", "pop", "setdefault") and cnode.args and _is_str(cnode.args[0]):  # type: ignore[attr-defined]
                        _dkey(cnode.args[0], cnode.lineno)  # type: ignore[attr-defined]
                if cname and _match_name(cname):
                    csig = (rel, cnode.lineno, cname)  # type: ignore[attr-defined]
                    if csig not in seen_calls:
                        seen_calls.add(csig)
                        calls.append({"name": cname, "file": rel, "line": cnode.lineno})  # type: ignore[attr-defined]
            elif cls is ast.Name:
                if node.ctx.__class__ is ast.Load and len(node.id) >= 3 and is_const_name(node.id) and _match_name(node.id):  # type: ignore[attr-defined]
                    if (node.lineno, node.id) not in const_def_lines:  # type: ignore[attr-defined]
                        sig = (rel, node.lineno, node.id)  # type: ignore[attr-defined]
                        if sig not in seen_consts:
                            seen_consts.add(sig)
                            const_refs.append({"name": node.id, "file": rel, "line": node.lineno})  # type: ignore[attr-defined]
            elif cls is ast.Attribute:
                attr_name = node.attr  # type: ignore[attr-defined]
                if _match_name(attr_name):
                    if len(attr_name) >= 3 and is_const_name(attr_name) and node.ctx.__class__ is ast.Load:  # type: ignore[attr-defined]
                        sig = (rel, node.lineno, attr_name)  # type: ignore[attr-defined]
                        if sig not in seen_consts:
                            seen_consts.add(sig)
                            const_refs.append({"name": attr_name, "file": rel, "line": node.lineno})  # type: ignore[attr-defined]
                    else:
                        raw_attrs.append((attr_name, node.lineno))  # type: ignore[attr-defined]
            elif cls is ast.Compare:
                if _is_str(node.left) and any(o.__class__ in (ast.In, ast.NotIn) for o in node.ops):  # type: ignore[attr-defined]
                    _dkey(node.left, node.lineno)  # type: ignore[attr-defined]
            elif cls is ast.Dict:
                for k in node.keys:  # type: ignore[attr-defined]
                    if _is_str(k):
                        _dkey(k, k.lineno)  # type: ignore[union-attr]
            elif cls is ast.Subscript:
                if _is_str(node.slice):  # type: ignore[attr-defined]
                    _dkey(node.slice, node.lineno)  # type: ignore[attr-defined]
            elif cls is ast.JoinedStr:
                for v in node.values:  # type: ignore[attr-defined]
                    if _is_str(v):
                        consumed.add(id(v))
                if word_pat and _is_sql_text(node):
                    consumed.add(id(node))
                    last = getattr(node, "end_lineno", node.lineno) or node.lineno  # type: ignore[attr-defined]
                    for lineno in range(node.lineno, last + 1):  # type: ignore[attr-defined]
                        text = src_lines[lineno - 1] if lineno <= len(src_lines) else ""
                        if lineno == last and getattr(node, "end_col_offset", None) is not None:
                            text = text[: node.end_col_offset]  # type: ignore[attr-defined]
                        if lineno == node.lineno:  # type: ignore[attr-defined]
                            text = text[node.col_offset :]  # type: ignore[attr-defined]
                        for m in word_pat.finditer(text):
                            sig = (rel, lineno, m.group(0))
                            if sig not in seen_sql:
                                seen_sql.add(sig)
                                sql_refs.append({"name": m.group(0), "file": rel, "line": lineno})
                else:
                    str_candidates.append(node)  # type: ignore[arg-type]
            elif cls is ast.Constant and isinstance(node.value, str):  # type: ignore[attr-defined]
                if word_pat and _is_sql_text(node):
                    consumed.add(id(node))
                    last = getattr(node, "end_lineno", node.lineno) or node.lineno  # type: ignore[attr-defined]
                    for lineno in range(node.lineno, last + 1):  # type: ignore[attr-defined]
                        text = src_lines[lineno - 1] if lineno <= len(src_lines) else ""
                        if lineno == last and getattr(node, "end_col_offset", None) is not None:
                            text = text[: node.end_col_offset]  # type: ignore[attr-defined]
                        if lineno == node.lineno:  # type: ignore[attr-defined]
                            text = text[node.col_offset :]  # type: ignore[attr-defined]
                        for m in word_pat.finditer(text):
                            sig = (rel, lineno, m.group(0))
                            if sig not in seen_sql:
                                seen_sql.add(sig)
                                sql_refs.append({"name": m.group(0), "file": rel, "line": lineno})
                else:
                    str_candidates.append(node)  # type: ignore[arg-type]
            elif cls is ast.Import:
                for alias in node.names:  # type: ignore[attr-defined]
                    short_alias = alias.name.rsplit(".", 1)[-1]
                    short_match = (short_alias == query) if case_sensitive else (short_alias.lower() == q)
                    matched = (
                        _match_name(alias.name)
                        or (exact and short_match)
                        or (alias.asname and _match_name(alias.asname))
                    )
                    if matched:
                        isig = (rel, node.lineno, alias.name)  # type: ignore[attr-defined]
                        if isig not in seen_imports:
                            seen_imports.add(isig)
                            imports.append({"name": alias.name, "file": rel, "line": node.lineno})  # type: ignore[attr-defined]
            elif cls is ast.ImportFrom:
                mod = node.module or ""  # type: ignore[attr-defined]
                matched_names = [
                    a.name for a in node.names if _match_name(a.name) or (a.asname and _match_name(a.asname))  # type: ignore[attr-defined]
                ]
                short_mod = mod.rsplit(".", 1)[-1]
                mod_short_match = (short_mod == query) if case_sensitive else (short_mod.lower() == q)
                mod_hit = bool(mod) and (_match_name(mod) or (exact and mod_short_match))
                if mod_hit or matched_names:
                    label = mod if mod_hit else f"{mod}.{','.join(matched_names)}"
                    isig = (rel, node.lineno, label)  # type: ignore[attr-defined]
                    if isig not in seen_imports:
                        seen_imports.add(isig)
                        imports.append({"name": label, "file": rel, "line": node.lineno})  # type: ignore[attr-defined]

            # Preserve iter_child_nodes order while avoiding field reflection
            # and context nodes for common expressions.
            if cls in _LEAF_AST_NODES:
                continue
            if cls is ast.Attribute or cls is ast.keyword or cls is ast.Expr:
                stack.append((node.value, child_cls))
            elif cls is ast.Call:
                stack.append((node.func, child_cls))
                for arg in node.args:
                    stack.append((arg, child_cls))
                for kw in node.keywords:
                    stack.append((kw, child_cls))
            else:
                for child in iter_children(node):
                    stack.append((child, child_cls))

        for snode in str_candidates:
            if id(snode) in consumed:
                continue
            if snode.__class__ is ast.JoinedStr:
                parts = [v for v in snode.values if _is_str(v)]  # type: ignore[attr-defined]
                hit = (
                    any(text_pat.search(v.value) for v in parts)  # type: ignore[attr-defined]
                    if text_pat is not None
                    else any((query in v.value) if case_sensitive else (q in v.value.lower()) for v in parts)  # type: ignore[attr-defined]
                )
                if hit and (rel, snode.lineno) not in seen_strs:
                    seen_strs.add((rel, snode.lineno))
                    text = "".join(v.value if _is_str(v) else "{}" for v in snode.values)  # type: ignore[attr-defined]
                    strs.append({"name": text[:60], "file": rel, "line": snode.lineno})
            else:
                val = snode.value  # type: ignore[attr-defined]
                hit = (
                    bool(text_pat.search(val))
                    if text_pat is not None
                    else ((query in val) if case_sensitive else (q in val.lower()))
                )
                if hit and (rel, snode.lineno) not in seen_strs:
                    seen_strs.add((rel, snode.lineno))
                    strs.append({"name": val[:60], "file": rel, "line": snode.lineno})

        for aname, alino in raw_attrs:
            sig = (rel, alino, aname)
            if sig not in call_attr_locs and sig not in seen_attrs:
                seen_attrs.add(sig)
                attrs.append({"name": aname, "file": rel, "line": alino})

    if covered_locs is not None:
        for bucket in (defs, calls, attrs, const_refs, dict_keys, args, strs, imports, sql_refs):
            for item in bucket:
                covered_locs.add((item["file"], item["line"]))

    calls_lim = sub_limit(limit, 60)
    const_lim = sub_limit(limit, 60)
    str_lim = sub_limit(limit, 30)
    trunc: dict[str, int] = {}
    return {
        "definitions": cap_results(defs, limit, "py_defs", trunc, q=q, raw_query=query),
        "calls": cap_results(calls, calls_lim, "py_calls", trunc, q=q, raw_query=query),
        "attrs": cap_results(attrs, limit, "py_attrs", trunc, q=q, raw_query=query),
        "const_refs": cap_results(const_refs, const_lim, "py_const_refs", trunc, q=q, raw_query=query),
        "dict_keys": cap_results(dict_keys, limit, "py_dict_keys", trunc, q=q, raw_query=query),
        "args": cap_results(args, limit, "py_args", trunc, q=q, raw_query=query),
        "strings": cap_results(strs, str_lim, "py_strings", trunc),
        "imports": cap_results(imports, limit, "py_imports", trunc, q=q, raw_query=query),
        "sql_refs": cap_results(sql_refs, limit, "py_sql_refs", trunc, q=q, raw_query=query),
        "truncated": trunc,
    }


def extract_static_setting_keys(root: Path, cache: FileCache, config: ProjectConfig) -> tuple[set[str], set[str]]:
    """Extract config/setting keys statically via AST without importing user code.

    Supports sources formatted as ``path/to/file.py:SYMBOL`` where SYMBOL is either a
    dict literal (``DEFAULT_SETTINGS = {...}``) or a class with annotated fields
    (e.g. Pydantic ``BaseModel`` / ``TypedDict`` / dataclass).
    Returns ``(known_keys, source_files_rel)``.
    """
    keys: set[str] = set()
    source_files: set[str] = set()
    for spec in config.settings.sources:
        if ":" not in spec:
            continue
        file_part, sym = spec.rsplit(":", 1)
        file_rel = file_part.strip().replace("\\", "/")
        sym = sym.strip()
        abs_fp = root / file_rel
        if not abs_fp.is_file():
            continue
        source_files.add(file_rel)
        tree = cache.parse_ast(str(abs_fp))
        if not isinstance(tree, ast.Module):
            continue
        for node in tree.body:
            if isinstance(node, ast.Assign):
                if any(isinstance(t, ast.Name) and t.id == sym for t in node.targets) and isinstance(node.value, ast.Dict):
                    for k in node.value.keys:
                        if _is_str(k):
                            keys.add(k.value)
            elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name) and node.target.id == sym:
                if isinstance(node.value, ast.Dict):
                    for k in node.value.keys:
                        if _is_str(k):
                            keys.add(k.value)
            elif isinstance(node, ast.ClassDef) and node.name == sym:
                for sub in node.body:
                    if isinstance(sub, ast.AnnAssign) and isinstance(sub.target, ast.Name):
                        keys.add(sub.target.id)
                    elif isinstance(sub, ast.Assign):
                        for t in sub.targets:
                            if isinstance(t, ast.Name) and not t.id.startswith("_"):
                                keys.add(t.id)
    return keys, source_files


def _collect_func_strings(tree: ast.Module) -> list[str]:
    """Collect string constants inside function/async-function bodies in a single AST pass."""
    out: list[str] = []
    stack: list[tuple[ast.AST, bool]] = [(tree, False)]
    while stack:
        node, in_func = stack.pop()
        if in_func and isinstance(node, ast.Constant) and isinstance(node.value, str):
            out.append(repr(node.value))
            continue
        next_in_func = in_func or isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
        for child in ast.iter_child_nodes(node):
            stack.append((child, next_in_func))
    return out


def _is_environ_ref(node: ast.AST) -> bool:
    return (isinstance(node, ast.Name) and node.id == "environ") or (
        isinstance(node, ast.Attribute)
        and node.attr == "environ"
        and isinstance(node.value, ast.Name)
        and node.value.id == "os"
    )


def _fn_reads_env_param(fn: ast.FunctionDef | ast.AsyncFunctionDef, param: str) -> bool:
    stack: list[ast.AST] = list(fn.body)
    while stack:
        node = stack.pop()
        t = type(node)
        if t is ast.FunctionDef or t is ast.AsyncFunctionDef or t is ast.ClassDef or t in _LEAF_AST_NODES:
            continue
        if t is ast.Call and node.args and type(node.args[0]) is ast.Name and node.args[0].id == param:
            func = node.func
            if type(func) is ast.Name and func.id == "getenv":
                return True
            if type(func) is ast.Attribute:
                if func.attr == "getenv" and type(func.value) is ast.Name and func.value.id == "os":
                    return True
                if func.attr in ("get", "setdefault") and _is_environ_ref(func.value):
                    return True
        elif t is ast.Subscript and _is_environ_ref(node.value):
            if type(node.slice) is ast.Name and node.slice.id == param:
                return True
        stack.extend(ast.iter_child_nodes(node))
    return False


def _cached_python_rows(
    fp: str,
    cache: FileCache,
    kind: str,
    extract: Callable[[ast.Module], list[Any]],
    valid_row: Callable[[Any], bool],
) -> list[Any]:
    entry = cache.python_wrapper_entry(fp, kind)
    if entry is not None:
        path, meta = entry
        try:
            stored_meta, rows = json.loads(path.read_bytes())
            if stored_meta == meta and isinstance(rows, list) and all(map(valid_row, rows)):
                return rows
        except (OSError, ValueError, TypeError, RecursionError):
            pass

    tree = cache.parse_ast(fp)
    if not isinstance(tree, ast.Module):
        return []
    rows = extract(tree)
    if entry is not None:
        try:
            atomic_write_text(path, json.dumps([meta, rows], separators=(",", ":")), fsync=False)
        except OSError:
            pass
    return rows


def _is_env_wrapper_name(name: Any) -> bool:
    return isinstance(name, str) and name.isidentifier() and len(name) >= 3 and name not in {"get", "pop", "read", "load"}


def _env_wrapper_names(tree: ast.Module, lines: list[str]) -> list[str]:
    names: list[str] = []
    for node in tree.body:
        if not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            continue
        if not _is_env_wrapper_name(node.name):
            continue
        pos_args = node.args.posonlyargs + node.args.args
        if not pos_args:
            continue
        end_line = node.end_lineno
        if end_line is not None:
            fn_text = "\n".join(lines[node.lineno - 1 : end_line])
            if "environ" not in fn_text and "getenv" not in fn_text:
                continue
        if _fn_reads_env_param(node, pos_args[0].arg):
            names.append(node.name)
    return names


def _find_py_env_wrappers(files: list[str], cache: FileCache) -> set[str]:
    """Find top-level Python functions that forward their first parameter to os.getenv/os.environ."""
    wrappers: set[str] = set()
    for fp in files:
        src = cache.read_text(fp)
        if "environ" not in src and "getenv" not in src:
            continue
        if src.isascii() and ("def " not in src or _PY_ENV_WRAPPER_HINT_RE.search(src) is None):
            continue
        wrappers.update(_cached_python_rows(
            fp, cache, "env",
            lambda tree, fp=fp: _env_wrapper_names(tree, cache.read_lines(fp)),
            _is_env_wrapper_name,
        ))
    return wrappers


_PY_HTTP_MODULES = frozenset({"urllib.request", "urllib", "requests", "httpx", "aiohttp"})
_PY_HTTP_FUNCS = frozenset({"Request", "urlopen", "request"})
_PY_HTTP_SRC_TOKENS = ("urllib", "requests", "httpx", "aiohttp", "urlopen", "Request(", "request(")
_PY_HTTP_VERBS = frozenset(v.lower() for v in HTTP_VERBS)
_PY_THREAD_FUNCS = frozenset({"to_thread", "run_in_executor"})
_PY_PATH_PARAM_NAMES = frozenset({"path", "url", "endpoint", "route", "api_path"})


def _const_str(node: ast.AST | None) -> str | None:
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    return None


def _path_from_ast(node: ast.AST | None) -> str | None:
    if node is None:
        return None
    if (value := _const_str(node)) is not None:
        return value if value.startswith("/") else None
    if isinstance(node, ast.JoinedStr):
        parts: list[str] = []
        for item in node.values:
            if isinstance(item, ast.Constant) and isinstance(item.value, str):
                parts.append(item.value)
            else:
                parts.append("{}")
        text = "".join(parts)
        return text if text.startswith("/") else None
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
        left = _path_from_ast(node.left) or _const_str(node.left)
        right = _path_from_ast(node.right) or _const_str(node.right) or "{}"
        if left and (left.startswith("/") or left.startswith("{}")):
            return left + right
    return None


def _call_attr(node: ast.Call) -> str:
    if isinstance(node.func, ast.Name):
        return node.func.id
    if isinstance(node.func, ast.Attribute):
        return node.func.attr
    return ""


def _is_http_library_call(node: ast.Call, http_names: set[str]) -> bool:
    attr = _call_attr(node)
    if attr in _PY_HTTP_FUNCS or attr.lower() in _PY_HTTP_VERBS:
        if isinstance(node.func, ast.Name):
            return node.func.id in http_names or node.func.id in _PY_HTTP_FUNCS
        if isinstance(node.func, ast.Attribute):
            receiver = node.func.value
            if isinstance(receiver, ast.Name) and receiver.id in http_names:
                return True
            if isinstance(receiver, ast.Attribute) and receiver.attr in {"request", "requests", "httpx"}:
                return True
            if attr in _PY_HTTP_FUNCS:
                return True
    return False


def _fn_uses_http(node: ast.AST, http_names: set[str]) -> bool:
    return any(isinstance(child, ast.Call) and _is_http_library_call(child, http_names) for child in ast.walk(node))


def _fn_param_names(node: ast.FunctionDef | ast.AsyncFunctionDef) -> list[str]:
    args = [a.arg for a in getattr(node.args, "posonlyargs", []) + node.args.args]
    if args and args[0] in {"self", "cls"}:
        args = args[1:]
    return args


def _http_wrapper_signature(
    node: ast.FunctionDef | ast.AsyncFunctionDef, http_names: set[str],
) -> tuple[int | None, int] | None:
    params = _fn_param_names(node)
    if not params:
        return None
    path_idx = next((i for i, name in enumerate(params) if name in _PY_PATH_PARAM_NAMES), None)
    if path_idx is None:
        return None
    if not _fn_uses_http(node, http_names):
        return None
    method_idx = next((i for i, name in enumerate(params) if name == "method"), None)
    return method_idx, path_idx


def _http_wrapper_rows(tree: ast.Module) -> list[tuple[str, int | None, int]]:
    http_names: set[str] = set()
    funcs: list[ast.FunctionDef | ast.AsyncFunctionDef] = []
    stack: list[ast.AST] = list(reversed(tree.body))
    while stack:
        node = stack.pop()
        t = type(node)
        if t is ast.Import:
            for alias in node.names:
                if alias.name in _PY_HTTP_MODULES or alias.name.startswith("urllib"):
                    http_names.add(alias.asname or alias.name.split(".")[0])
                    http_names.add(alias.asname or alias.name)
            continue
        if t is ast.ImportFrom:
            if node.module and (node.module in _PY_HTTP_MODULES or node.module.startswith("urllib")):
                for alias in node.names:
                    http_names.add(alias.asname or alias.name)
            continue
        if t is ast.FunctionDef or t is ast.AsyncFunctionDef:
            funcs.append(node)
            stack.extend(reversed(node.body))
            continue
        if t is ast.ClassDef:
            stack.extend(reversed(node.body))
            continue
        # Imports and defs only live in statement suites, never inside expressions.
        for attr in ("body", "orelse", "finalbody"):
            suite = getattr(node, attr, None)
            if suite:
                stack.extend(reversed(suite))
        handlers = getattr(node, "handlers", None)
        if handlers:
            for handler in reversed(handlers):
                stack.extend(reversed(handler.body))
        cases = getattr(node, "cases", None)
        if cases:
            for case in reversed(cases):
                stack.extend(reversed(case.body))
    rows: list[tuple[str, int | None, int]] = []
    for fn in funcs:
        if sig := _http_wrapper_signature(fn, http_names):
            rows.append((fn.name, *sig))
    return rows


def _valid_http_wrapper_row(row: Any) -> bool:
    if not isinstance(row, list) or len(row) != 3:
        return False
    name, method_idx, path_idx = row
    return (
        isinstance(name, str) and name.isidentifier()
        and type(path_idx) is int and path_idx >= 0
        and (method_idx is None or (type(method_idx) is int and method_idx >= 0 and method_idx != path_idx))
    )


def _find_py_http_wrappers(files: list[str], cache: FileCache) -> dict[str, tuple[int | None, int]]:
    wrappers: dict[str, tuple[int | None, int]] = {}
    for fp in files:
        src = cache.read_text(fp)
        if not any(token in src for token in ("urllib", "requests", "httpx", "aiohttp", "urlopen")):
            continue
        wrappers.update(
            (name, (method_idx, path_idx))
            for name, method_idx, path_idx in _cached_python_rows(
                fp, cache, "http", _http_wrapper_rows, _valid_http_wrapper_row,
            )
        )
    return wrappers


def _collect_http_names_and_calls(tree: ast.Module, source: str) -> tuple[set[str], list[ast.Call]]:
    """Collect imports and calls that could contain a path, excluding decorators."""
    # _path_from_ast requires a literal slash or a "{}" prefix. Keep escape
    # sequences too, and visit imports even in suites with no path literals.
    last_hint = [0]
    for lineno, line in enumerate(source.split("\n"), 1):
        hint = "/" in line or "\\" in line or "{" in line or "import" in line
        last_hint.append(lineno if hint else last_hint[-1])
    http_names: set[str] = set()
    calls: list[ast.Call] = []
    stack: list[ast.AST] = list(reversed(tree.body))
    while stack:
        node = stack.pop()
        t = type(node)
        if t in _LEAF_AST_NODES and t is not ast.Import and t is not ast.ImportFrom:
            continue
        if isinstance(node, (ast.stmt, ast.expr)) and node.end_lineno and last_hint[node.end_lineno] < node.lineno:
            continue
        if t is ast.Import:
            for alias in node.names:
                if alias.name in _PY_HTTP_MODULES or alias.name.startswith("urllib"):
                    http_names.add(alias.asname or alias.name.split(".")[0])
                    http_names.add(alias.asname or alias.name)
            continue
        if t is ast.ImportFrom:
            if node.module and (node.module in _PY_HTTP_MODULES or node.module.startswith("urllib")):
                for alias in node.names:
                    http_names.add(alias.asname or alias.name)
            continue
        if t is ast.Call:
            if node.args:
                calls.append(node)
            stack.extend(reversed(node.keywords))
            stack.extend(reversed(node.args))
            stack.append(node.func)
            continue
        if t is ast.FunctionDef or t is ast.AsyncFunctionDef:
            # Skip decorator_list so decorator calls are excluded without a second walk.
            stack.extend(reversed(node.body))
            if node.returns is not None:
                stack.append(node.returns)
            stack.append(node.args)
            continue
        if t is ast.ClassDef:
            stack.extend(reversed(node.body))
            stack.extend(reversed(node.keywords))
            stack.extend(reversed(node.bases))
            continue
        stack.extend(reversed(list(ast.iter_child_nodes(node))))
    return http_names, calls


def _http_call_sites(tree: ast.Module, source: str) -> list[list[Any]]:
    """Collect call arguments without binding to the project-wide wrapper signatures."""
    http_names, calls = _collect_http_names_and_calls(tree, source)
    sites: list[list[Any]] = []
    for node in calls:
        name = _call_attr(node)
        if not name:
            continue
        paths = [_path_from_ast(arg) for arg in node.args]
        if not any(paths):
            continue
        verbs = []
        for arg in node.args:
            value = _const_str(arg)
            verb = value.upper() if value else ""
            verbs.append(verb if verb in HTTP_VERBS else None)

        thread_target = ""
        if name in _PY_THREAD_FUNCS:
            target = node.args[1] if name == "run_in_executor" and len(node.args) > 1 else node.args[0]
            if isinstance(target, ast.Name):
                thread_target = target.id
            elif isinstance(target, ast.Attribute):
                thread_target = target.attr
        sites.append([node.lineno, name, thread_target, _is_http_library_call(node, http_names), paths, verbs])
    return sites


def _valid_http_call_site(row: Any) -> bool:
    if not isinstance(row, list) or len(row) != 6:
        return False
    line, name, target, direct, paths, verbs = row
    return (
        type(line) is int and line > 0
        and isinstance(name, str) and name.isidentifier()
        and isinstance(target, str) and (not target or (name in _PY_THREAD_FUNCS and target.isidentifier()))
        and type(direct) is bool
        and isinstance(paths, list) and isinstance(verbs, list) and len(paths) == len(verbs)
        and all(path is None or (isinstance(path, str) and path) for path in paths)
        and any(paths)
        and all(verb is None or (isinstance(verb, str) and verb in HTTP_VERBS) for verb in verbs)
    )


def extract_python_api_calls(
    files: list[str],
    root: Path,
    cache: FileCache,
    *,
    all_py_files: list[str] | None = None,
) -> list[ApiCall]:
    """Extract Python HTTP client calls, including one-hop request wrappers."""
    wrappers = _find_py_http_wrappers(all_py_files if all_py_files is not None else files, cache)
    calls: list[ApiCall] = []
    seen: set[tuple[str, int, str, str | None]] = set()
    for fp in files:
        src = cache.read_text(fp)
        if not any(token in src for token in _PY_HTTP_SRC_TOKENS) and not any(w in src for w in wrappers):
            continue
        sites = _cached_python_rows(
            fp, cache, "call-sites",
            lambda tree, src=src: _http_call_sites(tree, src),
            _valid_http_call_site,
        )
        rel = rel_path(fp, root)
        for line, name, thread_target, direct, paths, verbs in sites:
            method: str | None = None
            path: str | None = None
            wrapper = ""
            offset = 0
            if name in wrappers:
                wrapper = name
            elif thread_target in wrappers:
                wrapper = thread_target
                offset = 2 if name == "run_in_executor" else 1
            if wrapper:
                method_idx, path_idx = wrappers[wrapper]
                if offset + path_idx < len(paths):
                    path = paths[offset + path_idx]
                if method_idx is not None and offset + method_idx < len(verbs):
                    method = verbs[offset + method_idx]
            elif direct:
                path = paths[0]
                if name.lower() in _PY_HTTP_VERBS:
                    method = name.upper()
                elif name == "request":
                    method = verbs[0]
                    path = paths[1] if len(paths) > 1 else path
            if not path:
                continue
            norm = normalize_api_path(path)
            key = (rel, line, norm, method)
            if key in seen:
                continue
            seen.add(key)
            calls.append(ApiCall(
                raw=path,
                norm=norm,
                method=method,
                file=rel,
                line=line,
                via="call",
                wrapper=wrapper,
            ))
    return calls


def extract_python_facts(
    files: list[str],
    root: Path,
    cache: FileCache,
    config: ProjectConfig,
    *,
    mode: str = "check",
    all_py_files: list[str] | None = None,
) -> LayerFacts:
    """Extract env reads, top-level defs, and (if configured) static settings reads/uses."""
    facts = LayerFacts()
    need_full = mode == "check"
    known_keys, source_files = extract_static_setting_keys(root, cache, config)
    facts.config_defs.update(known_keys)

    strict_pat = None
    if config.settings.strict_getters:
        escaped = "|".join(re.escape(g) for g in config.settings.strict_getters)
        strict_pat = re.compile(rf"""(?:{escaped})\(\s*(?:[^,)]+,\s*)?["']([a-zA-Z0-9_]+)["']""")

    collect_top_defs = need_full and bool(config.duplicate_helpers.python)
    wrappers = _find_py_env_wrappers(all_py_files if all_py_files is not None else files, cache)
    wrapper_pat = (
        re.compile(
            rf"""(?<![\w.])(?:{'|'.join(re.escape(w) for w in sorted(wrappers))})\(\s*["']([A-Z][A-Z0-9_]*)["']"""
        )
        if wrappers
        else None
    )
    prefix_texts: list[str] = []
    non_source_texts: list[str] = []

    for fp in files:
        rel = rel_path(fp, root)
        src = cache.read_text(fp)
        if need_full and known_keys:
            prefix_texts.append(src)

        has_env_hint = "environ" in src or "getenv" in src or "ENV_VARS" in src or "_env_" in src
        has_wrapper_hint = bool(wrapper_pat is not None and any(w in src for w in wrappers))
        need_lines = has_env_hint or has_wrapper_hint or collect_top_defs or bool(known_keys or strict_pat)
        lines = cache.read_lines(fp) if need_lines else ()

        if has_env_hint or has_wrapper_hint:
            for lineno, line in enumerate(lines, 1):
                found_keys: set[str] = set()
                code_line = ""
                if "environ" in line or "getenv" in line or "ENV_VARS" in line or "_env_" in line:
                    code_line = _strip_py_comment(line)
                    found_keys.update(_ENV_READ_PAT.findall(code_line))
                if has_wrapper_hint and wrapper_pat is not None and any(w in line for w in wrappers):
                    if not code_line:
                        code_line = _strip_py_comment(line)
                    found_keys.update(wrapper_pat.findall(code_line))
                for k in found_keys:
                    facts.env_reads.setdefault(k, []).append(Location(rel, lineno))

        if collect_top_defs:
            for lineno, line in enumerate(lines, 1):
                m = _TOP_DEF_PAT.match(line)
                if m:
                    facts.py_top_defs.setdefault(m.group(1), []).append(Location(rel, lineno))

        if known_keys or strict_pat:
            spans: list[tuple[int, int, str]] | None = None
            for lineno, line in enumerate(lines, 1):
                strict_here = set(strict_pat.findall(line)) if strict_pat else set()
                for key in strict_here:
                    if spans is None:
                        spans = _fn_spans(fp, cache)
                    facts.config_strict_reads.add(key)
                    facts.config_reads.setdefault(key, []).append(
                        {"file": rel, "line": lineno, "fn": enclosing_fn(spans, lineno)}
                    )
                for key in set(_DICT_GET_PAT.findall(line)) - strict_here:
                    if key in known_keys:
                        if spans is None:
                            spans = _fn_spans(fp, cache)
                        facts.config_reads.setdefault(key, []).append(
                            {"file": rel, "line": lineno, "fn": enclosing_fn(spans, lineno), "via": "dict"}
                        )
                    elif need_full and len(key) >= 8 and "_" in key:
                        facts.config_typo_candidates.setdefault(key, []).append(Location(rel, lineno))

            if need_full:
                if rel not in source_files:
                    non_source_texts.append(src)
                else:
                    tree = cache.parse_ast(fp)
                    if isinstance(tree, ast.Module):
                        non_source_texts.extend(_collect_func_strings(tree))

    if need_full and known_keys:
        blob = "\n".join(non_source_texts)
        prefixes = set(re.findall(r"""f["']([a-z][a-z0-9_]*_)\{""", "\n".join(prefix_texts)))
        quoted = set(re.findall(r"""["'`]([a-z][a-z0-9_]*)["'`]""", blob))
        for k in known_keys:
            if k in quoted or any(k.startswith(p) for p in prefixes):
                facts.config_used_keys.add(k)

    if mode in ("check", "find"):
        facts.api_calls.extend(
            extract_python_api_calls(
                files,
                root,
                cache,
                all_py_files=all_py_files if all_py_files is not None else files,
            )
        )

    return facts
