"""Flask framework adapter: @app.route, Blueprint(url_prefix=...), register_blueprint, verb shortcuts."""
from __future__ import annotations

import ast
import re
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import (
    build_module_map,
    collect_py_imports,
    constructor_receivers,
    iter_func_defs,
    join_route_path,
    normalize_api_path,
)

_FLASK_VERBS = frozenset({"get", "post", "put", "delete", "patch"})
_FLASK_DEC_RE = re.compile(r"@\s*[\w.]+\.(?:route|get|post|put|delete|patch)\s*\(", re.I)


def _const_str(node: ast.AST | None) -> str | None:
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    return None


def _kw_str(call: ast.Call, name: str) -> str | None:
    for kw in call.keywords:
        if kw.arg == name:
            return _const_str(kw.value)
    return None


def _extract_methods(call: ast.Call, default: str = "GET") -> str:
    for kw in call.keywords:
        if kw.arg == "methods" and isinstance(kw.value, (ast.List, ast.Tuple, ast.Set)):
            ms = [elt.value.upper() for elt in kw.value.elts if isinstance(elt, ast.Constant) and isinstance(elt.value, str)]
            if ms:
                return ",".join(ms)
    return default


def _service_for(rel: str, config: ProjectConfig) -> str:
    for svc in config.services:
        if rel in svc.route_files:
            return svc.name
    return ""


def flask_route_label(node: ast.AST) -> str:
    """Return 'GET /path' label if an AST function node has a Flask route decorator."""
    for dec in getattr(node, "decorator_list", ()):
        if isinstance(dec, ast.Call) and isinstance(dec.func, ast.Attribute):
            attr = dec.func.attr.lower()
            if attr == "route":
                p = _const_str(dec.args[0]) if dec.args else _kw_str(dec, "rule")
                if p is not None:
                    return f"{_extract_methods(dec)} {p}"
            if attr in _FLASK_VERBS:
                p = _const_str(dec.args[0]) if dec.args else _kw_str(dec, "rule")
                if p is not None:
                    return f"{attr.upper()} {p}"
    return ""


class FlaskAdapter:
    """Detects and extracts Flask routes including Blueprints and register_blueprint."""

    name = "flask"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        for fp in files.py_files:
            txt = cache.read_text(fp)
            if "Flask(" in txt or "Blueprint(" in txt or "from flask" in txt or "import flask" in txt:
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

        file_bps: dict[str, dict[str, str]] = {}
        module_to_rel = build_module_map(files.py_files, root, rel_path)

        # Pass 1: Blueprint definitions
        for fp in files.py_files:
            if "Blueprint" not in cache.read_text(fp):
                continue
            rel = rel_path(fp, root)
            tree = cache.parse_ast(fp)
            if not isinstance(tree, ast.Module):
                continue
            bps: dict[str, str] = {}
            for node in tree.body:
                if isinstance(node, ast.Assign) and isinstance(node.value, ast.Call):
                    func = node.value.func
                    if (isinstance(func, ast.Name) and func.id == "Blueprint") or (
                        isinstance(func, ast.Attribute) and func.attr == "Blueprint"
                    ):
                        pref = (_kw_str(node.value, "url_prefix") or "").rstrip("/")
                        for t in node.targets:
                            if isinstance(t, ast.Name):
                                bps[t.id] = pref
            if bps:
                file_bps[rel] = bps

        # Pass 2: register_blueprint(bp, url_prefix=...)
        reg_prefixes: dict[tuple[str, str], list[str]] = {}
        for fp in files.py_files:
            if "register_blueprint" not in cache.read_text(fp):
                continue
            rel = rel_path(fp, root)
            tree = cache.parse_ast(fp)
            if not isinstance(tree, ast.Module):
                continue
            imports, mod_aliases = collect_py_imports(tree, rel, module_to_rel)

            for node in ast.walk(tree):
                if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and node.func.attr == "register_blueprint":
                    if not node.args:
                        continue
                    reg_pref = _kw_str(node, "url_prefix")
                    if reg_pref is None:
                        continue
                    reg_pref = reg_pref.rstrip("/")
                    arg = node.args[0]
                    if isinstance(arg, ast.Name):
                        if arg.id in imports:
                            trel, rsym = imports[arg.id]
                            reg_prefixes.setdefault((trel, rsym), []).append(reg_pref)
                        elif arg.id in file_bps.get(rel, {}):
                            reg_prefixes.setdefault((rel, arg.id), []).append(reg_pref)
                    elif isinstance(arg, ast.Attribute) and isinstance(arg.value, ast.Name):
                        trel = mod_aliases.get(arg.value.id)
                        if trel:
                            reg_prefixes.setdefault((trel, arg.attr), []).append(reg_pref)

        # Pass 3: @app.route / @bp.route / @bp.get...
        for fp in files.py_files:
            txt = cache.read_text(fp)
            if ("APIRouter" in txt or "FastAPI" in txt) and ("Blueprint" not in txt and "Flask" not in txt):
                continue
            if not _FLASK_DEC_RE.search(txt):
                continue
            rel = rel_path(fp, root)
            svc = _service_for(rel, config)
            tree = cache.parse_ast(fp)
            if not isinstance(tree, ast.Module):
                continue
            bps = file_bps.get(rel, {})
            fastapi_owners = constructor_receivers(tree, ("FastAPI", "APIRouter"))
            for node in iter_func_defs(tree.body):
                for dec in node.decorator_list:
                    if not (isinstance(dec, ast.Call) and isinstance(dec.func, ast.Attribute)):
                        continue
                    attr = dec.func.attr.lower()
                    if attr != "route" and attr not in _FLASK_VERBS:
                        continue
                    raw_path = _const_str(dec.args[0]) if dec.args else _kw_str(dec, "rule")
                    if raw_path is None:
                        continue
                    method = _extract_methods(dec) if attr == "route" else attr.upper()
                    owner = dec.func.value.id if isinstance(dec.func.value, ast.Name) else ""
                    if owner in fastapi_owners:
                        continue

                    if owner in bps:
                        overrides = reg_prefixes.get((rel, owner))
                        prefixes = overrides if overrides else [bps[owner]]
                    else:
                        prefixes = [""]

                    for pref in prefixes:
                        full_path = join_route_path(pref, raw_path)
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
        return facts
