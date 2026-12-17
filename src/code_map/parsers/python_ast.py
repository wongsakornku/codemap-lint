"""Python AST parser: --outline, --find symbols, env reads, and static config extraction."""
from __future__ import annotations

import ast
from collections import defaultdict
from pathlib import Path
import re
from typing import Any, Callable

from code_map.core.cache import FileCache
from code_map.core.models import LayerFacts, Location, OutlineItem, ProjectConfig
from code_map.discovery import rel_path

_ATTR_FUNCS = frozenset({"getattr", "hasattr", "setattr", "delattr"})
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


def enclosing_fn(spans: list[tuple[int, int, str]], lineno: int) -> str:
    name = ""
    for a, b, n in spans:
        if a <= lineno <= b:
            name = n
    return name


def exact_text_pattern(query: str, case_sensitive: bool = False) -> re.Pattern[str]:
    """Build a whole-word/token regex for --exact text/string matches."""
    left = r"(?<!\w)" if query and (query[0].isalnum() or query[0] == "_") else ""
    right = r"(?!\w)" if query and (query[-1].isalnum() or query[-1] == "_") else ""
    return re.compile(left + re.escape(query) + right, 0 if case_sensitive else re.I)


def _cap(
    items: list[dict[str, Any]],
    limit: int,
    label: str,
    trunc: dict[str, int],
    q: str = "",
    raw_query: str = "",
) -> list[dict[str, Any]]:
    ordered = sorted(
        items,
        key=lambda x: (
            0
            if raw_query and str(x.get("name", "")) == raw_query
            else (1 if q and str(x.get("name", "")).lower() == q else 2),
            x["file"],
            x.get("line", 0),
        ),
    )
    if limit <= 0 or len(ordered) <= limit:
        return ordered
    trunc[label] = len(ordered) - limit
    return ordered[:limit]


def outline_python(
    abs_path: Path,
    cache: FileCache,
    route_label_fn: Callable[[ast.AST], str] | None = None,
) -> list[OutlineItem]:
    """Extract top-level functions, classes, methods, and UPPER_CASE constants with line ranges."""
    tree = cache.parse_ast(str(abs_path))
    if tree is None or not isinstance(tree, ast.Module):
        return []
    items: list[OutlineItem] = []
    for node in tree.body:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            end = getattr(node, "end_lineno", node.lineno) or node.lineno
            route = route_label_fn(node) if route_label_fn else ""
            items.append(OutlineItem("fn", node.name, node.lineno, end, extra=route))
        elif isinstance(node, ast.ClassDef):
            end = getattr(node, "end_lineno", node.lineno) or node.lineno
            items.append(OutlineItem("class", node.name, node.lineno, end))
            for sub in node.body:
                if isinstance(sub, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    sub_end = getattr(sub, "end_lineno", sub.lineno) or sub.lineno
                    sub_route = route_label_fn(sub) if route_label_fn else ""
                    items.append(OutlineItem("method", f"{node.name}.{sub.name}", sub.lineno, sub_end, extra=sub_route))
        elif isinstance(node, (ast.Assign, ast.AnnAssign)):
            targets = node.targets if isinstance(node, ast.Assign) else [node.target]
            end = getattr(node, "end_lineno", node.lineno) or node.lineno
            for t in targets:
                if isinstance(t, ast.Name) and is_const_name(t.id):
                    items.append(OutlineItem("const", t.id, node.lineno, end))
    return items


def find_python_symbols(
    query: str,
    files: list[str],
    root: Path,
    cache: FileCache,
    limit: int = 40,
    exclude_dict_keys: set[str] | None = None,
    exact: bool = False,
    case_sensitive: bool = False,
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

    seen_consts: set[tuple[str, int, str]] = set()
    seen_attrs: set[tuple[str, int, str]] = set()
    seen_dkeys: set[tuple[str, int, str]] = set()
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

    for fp in files:
        tree = cache.parse_ast(fp)
        if tree is None or not isinstance(tree, ast.Module):
            continue
        rel = rel_path(fp, root)
        src_lines = cache.read_lines(fp)

        const_def_lines: set[tuple[int, str]] = set()
        for top in tree.body:
            targets: list[tuple[str, int]] = []
            if isinstance(top, ast.Assign):
                targets = [(t.id, top.lineno) for t in top.targets if isinstance(t, ast.Name)]
            elif isinstance(top, ast.AnnAssign) and isinstance(top.target, ast.Name):
                targets = [(top.target.id, top.lineno)]
            for cname, clino in targets:
                if is_const_name(cname) and _match_name(cname):
                    defs.append({"name": cname, "kind": "Const", "file": rel, "line": clino})
                    const_def_lines.add((clino, cname))

        call_attr_locs: set[tuple[str, int, str]] = set()
        raw_attrs: list[tuple[str, int]] = []
        consumed: set[int] = set()

        for holder in [tree] + [n for n in ast.walk(tree) if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))]:
            body = getattr(holder, "body", [])
            if body and isinstance(body[0], ast.Expr) and isinstance(body[0].value, ast.Constant):
                consumed.add(id(body[0].value))

        def _dkey(cnode: Any, lineno: int) -> None:
            consumed.add(id(cnode))
            kv = cnode.value
            if _match_name(kv) and kv not in excl:
                sig = (rel, lineno, kv)
                if sig not in seen_dkeys:
                    seen_dkeys.add(sig)
                    dict_keys.append({"name": kv, "file": rel, "line": lineno})

        for node in ast.walk(tree):
            if isinstance(node, ast.arg) and _match_name(node.arg):
                args.append({"name": node.arg, "file": rel, "line": node.lineno, "kind": "param"})
            elif isinstance(node, ast.keyword) and node.arg and _match_name(node.arg):
                args.append({"name": node.arg, "file": rel, "line": getattr(node, "lineno", 0) or 0, "kind": "kw"})
            elif isinstance(node, ast.Compare) and _is_str(node.left) and any(isinstance(o, (ast.In, ast.NotIn)) for o in node.ops):
                _dkey(node.left, node.lineno)
            elif (
                isinstance(node, ast.Call)
                and isinstance(node.func, ast.Attribute)
                and node.func.attr in ("get", "pop", "setdefault")
                and node.args
                and _is_str(node.args[0])
            ):
                _dkey(node.args[0], node.lineno)

        for node in ast.walk(tree):
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                if _match_name(node.name):
                    defs.append({"name": node.name, "kind": type(node).__name__, "file": rel, "line": node.lineno})
            elif isinstance(node, ast.Name) and isinstance(node.ctx, ast.Load):
                if len(node.id) >= 3 and is_const_name(node.id) and _match_name(node.id) and (node.lineno, node.id) not in const_def_lines:
                    sig = (rel, node.lineno, node.id)
                    if sig not in seen_consts:
                        seen_consts.add(sig)
                        const_refs.append({"name": node.id, "file": rel, "line": node.lineno})
            elif isinstance(node, ast.Call):
                cname = None
                if isinstance(node.func, ast.Name):
                    cname = node.func.id
                elif isinstance(node.func, ast.Attribute):
                    cname = node.func.attr
                    call_attr_locs.add((rel, node.lineno, cname))
                if cname and _match_name(cname):
                    calls.append({"name": cname, "file": rel, "line": node.lineno})
                if (
                    isinstance(node.func, ast.Name)
                    and node.func.id in _ATTR_FUNCS
                    and len(node.args) >= 2
                    and _is_str(node.args[1])
                    and _match_name(node.args[1].value)
                ):
                    consumed.add(id(node.args[1]))
                    raw_attrs.append((node.args[1].value, node.lineno))
            elif isinstance(node, ast.Attribute):
                if _match_name(node.attr):
                    if len(node.attr) >= 3 and is_const_name(node.attr) and isinstance(node.ctx, ast.Load):
                        sig = (rel, node.lineno, node.attr)
                        if sig not in seen_consts:
                            seen_consts.add(sig)
                            const_refs.append({"name": node.attr, "file": rel, "line": node.lineno})
                    else:
                        raw_attrs.append((node.attr, node.lineno))
            elif isinstance(node, ast.Dict):
                for k in node.keys:
                    if _is_str(k):
                        _dkey(k, k.lineno)
            elif isinstance(node, ast.Subscript):
                if _is_str(node.slice):
                    _dkey(node.slice, node.lineno)
            elif word_pat and isinstance(node, (ast.Constant, ast.JoinedStr)) and _is_sql_text(node):
                consumed.add(id(node))
                consumed.update(id(v) for v in getattr(node, "values", []))
                last = getattr(node, "end_lineno", node.lineno) or node.lineno
                for lineno in range(node.lineno, last + 1):
                    text = src_lines[lineno - 1] if lineno <= len(src_lines) else ""
                    if lineno == last and getattr(node, "end_col_offset", None) is not None:
                        text = text[: node.end_col_offset]
                    if lineno == node.lineno:
                        text = text[node.col_offset :]
                    for m in word_pat.finditer(text):
                        sig = (rel, lineno, m.group(0))
                        if sig not in seen_sql:
                            seen_sql.add(sig)
                            sql_refs.append({"name": m.group(0), "file": rel, "line": lineno})
            elif isinstance(node, ast.Import):
                for alias in node.names:
                    short_alias = alias.name.rsplit(".", 1)[-1]
                    short_match = (short_alias == query) if case_sensitive else (short_alias.lower() == q)
                    matched = (
                        _match_name(alias.name)
                        or (exact and short_match)
                        or (alias.asname and _match_name(alias.asname))
                    )
                    if matched:
                        imports.append({"name": alias.name, "file": rel, "line": node.lineno})
            elif isinstance(node, ast.ImportFrom):
                mod = node.module or ""
                matched_names = [
                    a.name for a in node.names if _match_name(a.name) or (a.asname and _match_name(a.asname))
                ]
                short_mod = mod.rsplit(".", 1)[-1]
                mod_short_match = (short_mod == query) if case_sensitive else (short_mod.lower() == q)
                mod_hit = bool(mod) and (_match_name(mod) or (exact and mod_short_match))
                if mod_hit or matched_names:
                    label = mod if mod_hit else f"{mod}.{','.join(matched_names)}"
                    imports.append({"name": label, "file": rel, "line": node.lineno})

        for node in ast.walk(tree):
            if isinstance(node, ast.JoinedStr):
                parts = [v for v in node.values if _is_str(v)]
                consumed.update(id(v) for v in parts)
                hit = (
                    any(text_pat.search(v.value) for v in parts)
                    if text_pat is not None
                    else any((query in v.value) if case_sensitive else (q in v.value.lower()) for v in parts)
                )
                if id(node) not in consumed and hit:
                    text = "".join(v.value if _is_str(v) else "{}" for v in node.values)
                    if (rel, node.lineno) not in seen_strs:
                        seen_strs.add((rel, node.lineno))
                        strs.append({"name": text[:60], "file": rel, "line": node.lineno})
            elif _is_str(node) and id(node) not in consumed and (
                bool(text_pat.search(node.value))
                if text_pat is not None
                else ((query in node.value) if case_sensitive else (q in node.value.lower()))
            ):
                if (rel, node.lineno) not in seen_strs:
                    seen_strs.add((rel, node.lineno))
                    strs.append({"name": node.value[:60], "file": rel, "line": node.lineno})

        for aname, alino in raw_attrs:
            sig = (rel, alino, aname)
            if sig not in call_attr_locs and sig not in seen_attrs:
                seen_attrs.add(sig)
                attrs.append({"name": aname, "file": rel, "line": alino})

    calls_lim = 0 if limit <= 0 else (60 if limit == 40 else limit)
    const_lim = 0 if limit <= 0 else (60 if limit == 40 else limit)
    str_lim = 0 if limit <= 0 else (30 if limit == 40 else limit)
    trunc: dict[str, int] = {}
    return {
        "definitions": _cap(defs, limit, "py_defs", trunc, q=q, raw_query=query),
        "calls": _cap(calls, calls_lim, "py_calls", trunc, q=q, raw_query=query),
        "attrs": _cap(attrs, limit, "py_attrs", trunc, q=q, raw_query=query),
        "const_refs": _cap(const_refs, const_lim, "py_const_refs", trunc, q=q, raw_query=query),
        "dict_keys": _cap(dict_keys, limit, "py_dict_keys", trunc, q=q, raw_query=query),
        "args": _cap(args, limit, "py_args", trunc, q=q, raw_query=query),
        "strings": _cap(strs, str_lim, "py_strings", trunc),
        "imports": _cap(imports, limit, "py_imports", trunc, q=q, raw_query=query),
        "sql_refs": _cap(sql_refs, limit, "py_sql_refs", trunc, q=q, raw_query=query),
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


def extract_python_facts(
    files: list[str],
    root: Path,
    cache: FileCache,
    config: ProjectConfig,
) -> LayerFacts:
    """Extract env reads, top-level defs, and (if configured) static settings reads/uses."""
    facts = LayerFacts()
    known_keys, source_files = extract_static_setting_keys(root, cache, config)
    facts.config_defs.update(known_keys)

    strict_pat = None
    if config.settings.strict_getters:
        escaped = "|".join(re.escape(g) for g in config.settings.strict_getters)
        strict_pat = re.compile(rf"""(?:{escaped})\(\s*(?:[^,)]+,\s*)?["']([a-zA-Z0-9_]+)["']""")

    collect_top_defs = bool(config.duplicate_helpers.python)
    prefix_texts: list[str] = []
    non_source_texts: list[str] = []

    for fp in files:
        rel = rel_path(fp, root)
        src = cache.read_text(fp)
        prefix_texts.append(src)

        has_env_hint = "environ" in src or "getenv" in src or "ENV_VARS" in src or "_env_" in src
        need_lines = has_env_hint or collect_top_defs or bool(known_keys or strict_pat)
        lines = cache.read_lines(fp) if need_lines else ()

        if has_env_hint:
            for lineno, line in enumerate(lines, 1):
                if "environ" in line or "getenv" in line or "ENV_VARS" in line or "_env_" in line:
                    for k in set(_ENV_READ_PAT.findall(line)):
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
                    elif len(key) >= 8 and "_" in key:
                        facts.config_typo_candidates.setdefault(key, []).append(Location(rel, lineno))

            if rel not in source_files:
                non_source_texts.append(src)
            else:
                tree = cache.parse_ast(fp)
                if isinstance(tree, ast.Module):
                    non_source_texts.extend(_collect_func_strings(tree))

    if known_keys:
        blob = "\n".join(non_source_texts)
        prefixes = set(re.findall(r"""f["']([a-z][a-z0-9_]*_)\{""", "\n".join(prefix_texts)))
        quoted = set(re.findall(r"""["'`]([a-z][a-z0-9_]*)["'`]""", blob))
        for k in known_keys:
            if k in quoted or any(k.startswith(p) for p in prefixes):
                facts.config_used_keys.add(k)

    return facts
