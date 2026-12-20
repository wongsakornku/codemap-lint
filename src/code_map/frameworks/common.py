"""Shared URL path normalization and HTTP method matching helpers."""
from __future__ import annotations

import ast
import fnmatch
import re
from collections.abc import Iterator
from functools import lru_cache
from typing import Any

from code_map.core.models import ProjectConfig

_COLON_PARAM_PAT = re.compile(r"(?<=/):[A-Za-z_][\w-]*(?:\?(?=/|\?|$))?(?=/|\?|$)")
_STAR_PARAM_PAT = re.compile(r"(?<=/)\*(?:[A-Za-z_][\w-]*)?(?=/|$)")
_GO_TEMPLATE_PARAM_PAT = re.compile(r"\{\{.*?\}\}")
_QS_INTERP_PAT = re.compile(r"\$\{[a-zA-Z0-9_]*qs[^}]*\}$")
_JS_TEMPLATE_PARAM_PAT = re.compile(r"\$\{[^}]+\}")
_BRACE_PARAM_PAT = re.compile(r"\{[^}]+\}")
_BRACKET_PARAM_PAT = re.compile(r"\[(?:\[?\.\.\.)?[^\]]+\]\]?")
_ANGLE_PARAM_PAT = re.compile(r"<[^>]+>")
_CATCH_ALL = re.compile(r"/(\[\[\.\.\.[^/]+\]\]|\[\.\.\.[^/]+\]|\*[\w-]*|\{[^/]+:path\}|\{[^/]+\.\.\.\}|<path:[^/]+>)/*$")


_MISSING = object()


@lru_cache(maxsize=8192)
def normalize_api_path(path: str) -> str:
    """Normalize an API route or fetch URL into a canonical template path."""
    p = path.strip()
    if ":" in p:
        # Consume optional parameter markers before stripping the query string.
        p = _COLON_PARAM_PAT.sub("{}", p)
    if "{{" in p:
        p = _GO_TEMPLATE_PARAM_PAT.sub("{}", p)
    if "?" in p:
        p = p.partition("?")[0]
    if "#" in p:
        p = p.partition("#")[0]
    p = p.rstrip()
    if "*" in p:
        p = _STAR_PARAM_PAT.sub("{}", p)
    if "${" in p:
        # Strip trailing template query-string interpolations like /api/items${qs}
        p = _QS_INTERP_PAT.sub("", p)
        # JS template expressions ${id} -> {}
        p = _JS_TEMPLATE_PARAM_PAT.sub("{}", p)
    if "{" in p:
        # FastAPI/OpenAPI/Spring params {item_id} -> {}
        p = _BRACE_PARAM_PAT.sub("{}", p)
    if "[" in p:
        # Next.js App Router params [id], [...slug], [[...slug]] -> {}
        p = _BRACKET_PARAM_PAT.sub("{}", p)
    if "<" in p:
        # Flask/Werkzeug params <int:item_id> or <item_id> -> {}
        p = _ANGLE_PARAM_PAT.sub("{}", p)
    return p.rstrip("/") or "/"


def route_match_key(path: str, norm: str) -> str:
    """Retain trailing catch-all semantics in the matcher while keeping normalized output stable."""
    match = _CATCH_ALL.search(path)
    if not match:
        return norm
    optional = match[1].startswith("[[") or match[1] == "*"
    return norm.rpartition("/")[0] + ("/{**}" if optional else "/{*}")


class RouteMatcher:
    """Pre-indexed route matcher preserving single-segment parameter and catch-all semantics."""

    def __init__(self, route_methods: dict[str, set[str]]) -> None:
        self._exact = route_methods
        self._param_tries: dict[int, dict[Any, Any]] = {}
        self._static_tries: dict[int, dict[Any, Any]] = {}
        self._catch_alls: list[tuple[list[str], int, set[str]]] = []
        self._cache: dict[str, set[str] | None] = {}
        for rn, ms in route_methods.items():
            rs = rn.split("/")
            if rs[-1] in ("{*}", "{**}"):
                minimum = len(rs) - (rs[-1] == "{**}")
                rs.pop()
                self._catch_alls.append((rs, minimum, ms))
            elif "{}" in rn:
                self._insert_trie(self._param_tries, rs, ms)
            else:
                self._insert_trie(self._static_tries, rs, ms)

    @staticmethod
    def _insert_trie(tries: dict[int, dict[Any, Any]], segs: list[str], ms: set[str]) -> None:
        node = tries.setdefault(len(segs), {})
        for seg in segs:
            node = node.setdefault(seg, {})
        node[None] = (node[None] | ms) if None in node else ms

    @classmethod
    def _walk_route_covers_call(
        cls, node: dict[Any, Any], segs: list[str], idx: int, found: set[str] | None,
    ) -> set[str] | None:
        if idx == len(segs):
            leaf = node.get(None)
            if leaf is None:
                return found
            if found is None:
                return leaf
            if leaf is found or leaf <= found:
                return found
            return found | leaf
        seg = segs[idx]
        if seg in node:
            found = cls._walk_route_covers_call(node[seg], segs, idx + 1, found)
        if seg != "{}" and "{}" in node:
            found = cls._walk_route_covers_call(node["{}"], segs, idx + 1, found)
        return found

    @classmethod
    def _walk_call_covers_route(
        cls, node: dict[Any, Any], segs: list[str], idx: int, found: set[str] | None,
    ) -> set[str] | None:
        if idx == len(segs):
            leaf = node.get(None)
            if leaf is None:
                return found
            if found is None:
                return leaf
            if leaf is found or leaf <= found:
                return found
            return found | leaf
        seg = segs[idx]
        if seg == "{}":
            for key, child in node.items():
                if key is not None:
                    found = cls._walk_call_covers_route(child, segs, idx + 1, found)
        elif seg in node:
            found = cls._walk_call_covers_route(node[seg], segs, idx + 1, found)
        return found

    def match(self, norm: str) -> set[str] | None:
        """Look up normalized routes with single-segment parameters and trailing catch-alls."""
        cached = self._cache.get(norm, _MISSING)
        if cached is not _MISSING:
            return cached  # type: ignore[return-value]
        found = self._exact.get(norm)
        exact_found = found is not None
        norm_has_param = "{}" in norm
        if not self._param_tries and not self._catch_alls and (exact_found or not norm_has_param):
            self._cache[norm] = found
            return found
        segs = norm.split("/")
        n_segs = len(segs)
        if (param_trie := self._param_tries.get(n_segs)) is not None:
            found = self._walk_route_covers_call(param_trie, segs, 0, found)
            if norm_has_param:
                found = self._walk_call_covers_route(param_trie, segs, 0, found)
        if norm_has_param and not exact_found and (static_trie := self._static_tries.get(n_segs)) is not None:
            found = self._walk_call_covers_route(static_trie, segs, 0, found)
        for rs, minimum, ms in self._catch_alls:
            if n_segs < minimum:
                continue
            if all(a == b or b == "{}" for a, b in zip(segs, rs, strict=False)) or (
                norm_has_param and all(a == b or a == "{}" for a, b in zip(segs, rs, strict=False))
            ):
                found = (found or set()) | ms
        self._cache[norm] = found
        return found


def match_route_methods(norm: str, route_methods: dict[str, set[str]]) -> set[str] | None:
    """Look up normalized routes with single-segment parameters and trailing catch-alls."""
    return RouteMatcher(route_methods).match(norm)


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
            if isinstance(stmt, ast.Match):
                stack.extend(case.body for case in reversed(stmt.cases))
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


def constructor_receivers(tree: ast.Module, names: tuple[str, ...]) -> set[str]:
    """Find local names assigned an instance of one of the given constructors."""
    receivers = set()
    for node in tree.body:
        if not isinstance(node, (ast.Assign, ast.AnnAssign)) or not isinstance(node.value, ast.Call):
            continue
        func = node.value.func
        name = func.id if isinstance(func, ast.Name) else func.attr if isinstance(func, ast.Attribute) else ""
        if name in names:
            targets = node.targets if isinstance(node, ast.Assign) else [node.target]
            receivers.update(target.id for target in targets if isinstance(target, ast.Name))
    return receivers


def join_url_prefix(p1: str, p2: str) -> str:
    """Join two router/mount URL prefixes cleanly."""
    a = p1.rstrip("/")
    b = p2.rstrip("/")
    if a and b:
        if not b.startswith("/"):
            b = "/" + b
        return a + b
    return a or b


def join_route_path(prefix: str, path: str) -> str:
    """Append an endpoint path to its resolved router prefix."""
    if not prefix:
        return path
    p = path if path.startswith("/") else "/" + path
    return prefix.rstrip("/") + p


def build_module_map(py_files: list[str], root: Any, rel_fn: Any) -> dict[str, str]:
    """Build dotted-module and stem lookup map -> relative POSIX path."""
    module_to_rel: dict[str, str] = {}
    for fp in py_files:
        rel = rel_fn(fp, root)
        mod = rel[:-3].replace("/", ".")
        if mod.endswith(".__init__"):
            mod = mod[: -len(".__init__")]
        module_to_rel[mod] = rel
        module_to_rel.setdefault(rel.rsplit("/", 1)[-1][:-3], rel)
    return module_to_rel


def collect_py_imports(
    tree: ast.Module,
    cur_rel: str,
    module_to_rel: dict[str, str],
) -> tuple[dict[str, tuple[str, str]], dict[str, str]]:
    """Resolve `from ... import ...` (including relative imports) and `import ...` for one file."""
    imports: dict[str, tuple[str, str]] = {}
    mod_aliases: dict[str, str] = {}
    pkg_parts = cur_rel[:-3].split("/")[:-1]
    for node in tree.body:
        if isinstance(node, ast.ImportFrom):
            mod_name = node.module or ""
            if node.level > 0:
                up = node.level - 1
                if up > len(pkg_parts):
                    continue
                base = pkg_parts[:-up] if up > 0 else pkg_parts
                mod_name = ".".join([*base, *([mod_name] if mod_name else [])])
            target_rel = module_to_rel.get(mod_name) if mod_name else None
            for alias in node.names:
                local = alias.asname or alias.name
                cand = f"{mod_name}.{alias.name}" if mod_name else alias.name
                sub_rel = module_to_rel.get(cand)
                if sub_rel and sub_rel != target_rel:
                    mod_aliases[local] = sub_rel
                elif target_rel:
                    imports[local] = (target_rel, alias.name)
                else:
                    fallback_rel = module_to_rel.get(alias.name)
                    if fallback_rel:
                        mod_aliases[local] = fallback_rel
        elif isinstance(node, ast.Import):
            for alias in node.names:
                trel = module_to_rel.get(alias.name)
                if trel:
                    mod_aliases[alias.asname or alias.name.split(".")[-1]] = trel
    return imports, mod_aliases


def route_service_for(rel: str, config: ProjectConfig) -> str:
    for service in config.services:
        if any(fnmatch.fnmatch(rel, pattern) for pattern in service.route_files):
            return service.name
    return ""


def ast_const_str(node: ast.AST | None) -> str | None:
    """Return string value if `node` is an `ast.Constant` holding a `str`."""
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    return None


def ast_kw_str(call: ast.Call, name: str) -> str | None:
    """Return the constant string value of keyword argument `name` on an AST call."""
    for kw in call.keywords:
        if kw.arg == name:
            return ast_const_str(kw.value)
    return None


def ast_methods_kw(call: ast.Call, default: str = "GET") -> str:
    """Extract comma-separated uppercase HTTP methods from a `methods=[...]` keyword."""
    for kw in call.keywords:
        if kw.arg == "methods" and isinstance(kw.value, (ast.List, ast.Tuple, ast.Set)):
            ms = [elt.value.upper() for elt in kw.value.elts if isinstance(elt, ast.Constant) and isinstance(elt.value, str)]
            if ms:
                return ",".join(ms)
    return default
