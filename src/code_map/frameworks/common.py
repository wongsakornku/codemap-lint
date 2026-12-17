"""Shared URL path normalization and HTTP method matching helpers."""
from __future__ import annotations

import ast
from collections.abc import Iterator
import re


def normalize_api_path(path: str) -> str:
    """Normalize an API route or fetch URL into a canonical template path."""
    p = path.split("?")[0].strip()
    # Strip trailing template query-string interpolations like /api/items${qs}
    p = re.sub(r"\$\{[a-zA-Z0-9_]*qs[^}]*\}$", "", p)
    # JS template expressions ${id} -> {}
    p = re.sub(r"\$\{[^}]+\}", "{}", p)
    # FastAPI/OpenAPI/Spring params {item_id} -> {}
    p = re.sub(r"\{[^}]+\}", "{}", p)
    # Next.js App Router params [id], [...slug], [[...slug]] -> {}
    p = re.sub(r"\[(?:\[?\.\.\.)?[^\]]+\]\]?", "{}", p)
    # Flask/Werkzeug params <int:item_id> or <item_id> -> {}
    p = re.sub(r"<[^>]+>", "{}", p)
    return p.rstrip("/") or "/"


def match_route_methods(norm: str, route_methods: dict[str, set[str]]) -> set[str] | None:
    """Return allowed HTTP verbs for a normalized fetch path, supporting `{}` segment wildcards."""
    if norm in route_methods:
        return route_methods[norm]
    if "{}" not in norm and not any("{}" in k for k in route_methods):
        return None
    segs = norm.split("/")
    found: set[str] | None = None
    for rn, ms in route_methods.items():
        if "{}" not in norm and "{}" not in rn:
            continue
        rs = rn.split("/")
        if len(rs) == len(segs) and all(a == b or a == "{}" or b == "{}" for a, b in zip(segs, rs, strict=True)):
            found = (found or set()) | ms
    return found


_TRY_STAR = getattr(ast, "TryStar", None)
_COMPOUND_STMT_TYPES: tuple[type[ast.AST], ...] = tuple(
    t
    for t in (
        ast.FunctionDef,
        ast.AsyncFunctionDef,
        ast.ClassDef,
        ast.If,
        ast.For,
        ast.AsyncFor,
        ast.While,
        ast.With,
        ast.AsyncWith,
        ast.Try,
        _TRY_STAR,
    )
    if t is not None
)


def iter_func_defs(stmts: list[ast.stmt]) -> Iterator[ast.FunctionDef | ast.AsyncFunctionDef]:
    """Yield FunctionDef/AsyncFunctionDef nodes traversing only compound statement bodies."""
    stack: list[list[ast.stmt]] = [stmts]
    while stack:
        for stmt in stack.pop():
            if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)):
                yield stmt
            if not isinstance(stmt, _COMPOUND_STMT_TYPES):
                continue
            body = getattr(stmt, "body", None)
            if body:
                stack.append(body)
            orelse = getattr(stmt, "orelse", None)
            if orelse:
                stack.append(orelse)
            finalbody = getattr(stmt, "finalbody", None)
            if finalbody:
                stack.append(finalbody)
            handlers = getattr(stmt, "handlers", None)
            if handlers:
                for h in handlers:
                    if h.body:
                        stack.append(h.body)
