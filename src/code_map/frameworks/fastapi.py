"""FastAPI framework adapter: @app/@router decorators, APIRouter, include_router, add_api_route."""
from __future__ import annotations

import ast
from pathlib import Path
import re

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import iter_func_defs, normalize_api_path

_FASTAPI_VERBS = frozenset({"get", "post", "put", "delete", "patch", "websocket", "options", "head"})
_FASTAPI_DEC_RE = re.compile(r"@\s*[\w.]+\.(?:get|post|put|delete|patch|websocket|options|head|api_route)\s*\(", re.I)
_ADD_ROUTE_LIT = re.compile(r"""add_api_route\(\s*["']([^"']+)["'](.*)""")
_ADD_ROUTE_LOOP = re.compile(r"""^\s*for\s+(\w+)\s+in\s+[\(\[](.*)[\)\]]\s*:""")


def _join_prefix(p1: str, p2: str) -> str:
    a = p1.rstrip("/")
    b = p2.rstrip("/")
    if a and b:
        if not b.startswith("/"):
            b = "/" + b
        return a + b
    return a or b


def _join_path(prefix: str, path: str) -> str:
    if not prefix:
        return path
    p = path if path.startswith("/") else "/" + path
    return prefix.rstrip("/") + p


def _service_for(rel: str, config: ProjectConfig) -> str:
    for svc in config.services:
        if rel in svc.route_files:
            return svc.name
    return ""


def _const_str(node: ast.AST | None) -> str | None:
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    return None


def _kw_str(call: ast.Call, name: str) -> str | None:
    for kw in call.keywords:
        if kw.arg == name:
            return _const_str(kw.value)
    return None


def _extract_methods_kw(call: ast.Call, default: str = "GET") -> str:
    for kw in call.keywords:
        if kw.arg == "methods" and isinstance(kw.value, (ast.List, ast.Tuple, ast.Set)):
            ms = [elt.value.upper() for elt in kw.value.elts if isinstance(elt, ast.Constant) and isinstance(elt.value, str)]
            if ms:
                return ",".join(ms)
    return default


def fastapi_route_label(node: ast.AST) -> str:
    """Return 'GET /path' label if an AST function node has a FastAPI route decorator."""
    for dec in getattr(node, "decorator_list", ()):
        if isinstance(dec, ast.Call) and isinstance(dec.func, ast.Attribute):
            attr = dec.func.attr.lower()
            if attr in _FASTAPI_VERBS and dec.args:
                p = _const_str(dec.args[0])
                if p is not None:
                    return f"{attr.upper()} {p}"
            if attr == "api_route" and dec.args:
                p = _const_str(dec.args[0])
                if p is not None:
                    return f"{_extract_methods_kw(dec)} {p}"
    return ""


def _scan_add_api_routes(fp: str, rel: str, service: str, cache: FileCache) -> list[RouteDef]:
    out: list[RouteDef] = []
    lines = cache.read_lines(fp)

    def _methods(rest: str) -> str:
        m = re.search(r"""methods\s*=\s*\[([^\]]*)\]""", rest)
        return ",".join(re.findall(r"""["'](\w+)["']""", m.group(1))).upper() if m else "GET"

    for i, line in enumerate(lines):
        m = _ADD_ROUTE_LIT.search(line)
        if m:
            path = m.group(1)
            out.append(
                RouteDef(
                    method=_methods(m.group(2)),
                    path=path,
                    norm=normalize_api_path(path),
                    file=rel,
                    line=i + 1,
                    service=service,
                )
            )
            continue
        lm = _ADD_ROUTE_LOOP.match(line)
        if not lm:
            continue
        var = lm.group(1)
        paths = re.findall(r"""["'](/[^"']*)["']""", lm.group(2))
        for j in range(i + 1, min(i + 4, len(lines))):
            cm = re.search(r"add_api_route\(\s*" + re.escape(var) + r"\b(.*)", lines[j])
            if cm:
                ms = _methods(cm.group(1))
                for pth in paths:
                    out.append(
                        RouteDef(
                            method=ms,
                            path=pth,
                            norm=normalize_api_path(pth),
                            file=rel,
                            line=j + 1,
                            service=service,
                        )
                    )
                break
    return out


class FastAPIAdapter:
    """Detects and extracts FastAPI routes including APIRouter and include_router prefixes."""

    name = "fastapi"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        for fp in files.py_files:
            txt = cache.read_text(fp)
            if "FastAPI" in txt or "APIRouter" in txt or "add_api_route" in txt:
                return True
        return False

    def extract_facts(
        self,
        files: DiscoveredFiles,
        root: Path,
        cache: FileCache,
        config: ProjectConfig,
    ) -> LayerFacts:
        facts = LayerFacts()
        if not self.detect(files, cache):
            return facts

        # Map (rel_file, router_var_name) -> router_prefix
        file_routers: dict[str, dict[str, str]] = {}
        # Map module stem/dotted name -> rel_file for resolving imports in include_router
        module_to_rel: dict[str, str] = {}
        for fp in files.py_files:
            rel = rel_path(fp, root)
            mod = rel[:-3].replace("/", ".")
            if mod.endswith(".__init__"):
                mod = mod[: -len(".__init__")]
            module_to_rel[mod] = rel
            module_to_rel[rel.rsplit("/", 1)[-1][:-3]] = rel

        # Pass 1: find APIRouter(...) definitions per file
        for fp in files.py_files:
            if "APIRouter" not in cache.read_text(fp):
                continue
            rel = rel_path(fp, root)
            tree = cache.parse_ast(fp)
            if not isinstance(tree, ast.Module):
                continue
            routers: dict[str, str] = {}
            for node in tree.body:
                if isinstance(node, ast.Assign) and isinstance(node.value, ast.Call):
                    func = node.value.func
                    if (isinstance(func, ast.Name) and func.id == "APIRouter") or (
                        isinstance(func, ast.Attribute) and func.attr == "APIRouter"
                    ):
                        pref = _kw_str(node.value, "prefix") or ""
                        for t in node.targets:
                            if isinstance(t, ast.Name):
                                routers[t.id] = pref.rstrip("/")
            if routers:
                file_routers[rel] = routers

        # Pass 2: collect include_router(target, prefix=...) mounts across files
        # mounted_prefixes[(target_rel, target_router_var)] -> list[include_prefix]
        mounted_prefixes: dict[tuple[str, str], list[str]] = {}
        for fp in files.py_files:
            if "include_router" not in cache.read_text(fp):
                continue
            rel = rel_path(fp, root)
            tree = cache.parse_ast(fp)
            if not isinstance(tree, ast.Module):
                continue
            # Track imported symbols in this file: local_name -> (target_rel, remote_sym)
            imports: dict[str, tuple[str, str]] = {}
            mod_aliases: dict[str, str] = {}
            for node in tree.body:
                if isinstance(node, ast.ImportFrom) and node.module:
                    target_rel = module_to_rel.get(node.module)
                    if not target_rel:
                        # Try suffix match (e.g. `from . import items` or `from routers import items`)
                        for alias in node.names:
                            cand_mod = f"{node.module}.{alias.name}" if node.module else alias.name
                            trel = module_to_rel.get(cand_mod) or module_to_rel.get(alias.name)
                            if trel:
                                mod_aliases[alias.asname or alias.name] = trel
                    else:
                        for alias in node.names:
                            imports[alias.asname or alias.name] = (target_rel, alias.name)
                elif isinstance(node, ast.Import):
                    for alias in node.names:
                        trel = module_to_rel.get(alias.name)
                        if trel:
                            mod_aliases[alias.asname or alias.name.split(".")[-1]] = trel

            for node in ast.walk(tree):
                if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and node.func.attr == "include_router":
                    if not node.args:
                        continue
                    inc_pref = (_kw_str(node, "prefix") or "").rstrip("/")
                    arg = node.args[0]
                    if isinstance(arg, ast.Name):
                        if arg.id in imports:
                            trel, rsym = imports[arg.id]
                            mounted_prefixes.setdefault((trel, rsym), []).append(inc_pref)
                        elif arg.id in file_routers.get(rel, {}):
                            mounted_prefixes.setdefault((rel, arg.id), []).append(inc_pref)
                    elif isinstance(arg, ast.Attribute) and isinstance(arg.value, ast.Name):
                        trel = mod_aliases.get(arg.value.id)
                        if trel:
                            mounted_prefixes.setdefault((trel, arg.attr), []).append(inc_pref)

        # Pass 3: extract routes from decorators and add_api_route
        for fp in files.py_files:
            txt = cache.read_text(fp)
            has_decorator = bool(_FASTAPI_DEC_RE.search(txt))
            has_add_api = "add_api_route" in txt
            if not has_decorator and not has_add_api:
                continue
            rel = rel_path(fp, root)
            svc = _service_for(rel, config)
            if has_decorator:
                tree = cache.parse_ast(fp)
                if isinstance(tree, ast.Module):
                    routers = file_routers.get(rel, {})
                    for node in iter_func_defs(tree.body):
                        for dec in node.decorator_list:
                            if not (isinstance(dec, ast.Call) and isinstance(dec.func, ast.Attribute)):
                                continue
                            verb_attr = dec.func.attr.lower()
                            if verb_attr not in _FASTAPI_VERBS and verb_attr != "api_route":
                                continue
                            raw_path = _const_str(dec.args[0]) if dec.args else _kw_str(dec, "path")
                            if raw_path is None:
                                continue
                            method = _extract_methods_kw(dec) if verb_attr == "api_route" else verb_attr.upper()
                            owner = dec.func.value.id if isinstance(dec.func.value, ast.Name) else ""

                            if owner in routers:
                                r_pref = routers[owner]
                                mounts = mounted_prefixes.get((rel, owner))
                                prefixes = [_join_prefix(mp, r_pref) for mp in mounts] if mounts else [r_pref]
                            else:
                                prefixes = [""]

                            for pref in prefixes:
                                full_path = _join_path(pref, raw_path) if pref and not raw_path.startswith(pref) else raw_path
                                facts.routes.append(
                                    RouteDef(
                                        method=method,
                                        path=full_path,
                                        norm=normalize_api_path(full_path),
                                        file=rel,
                                        line=dec.lineno,
                                        service=svc,
                                    )
                                )

            if has_add_api:
                facts.routes.extend(_scan_add_api_routes(fp, rel, svc, cache))

        return facts
