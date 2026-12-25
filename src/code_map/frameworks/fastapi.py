"""FastAPI framework adapter: @app/@router decorators, APIRouter, include_router, add_api_route."""
from __future__ import annotations

import ast
import re
from collections import defaultdict, deque
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import (
    ast_const_str,
    ast_kw_str,
    ast_methods_kw,
    build_module_map,
    collect_py_imports,
    constructor_receivers,
    iter_func_defs,
    join_route_path,
    join_url_prefix,
    normalize_api_path,
    route_service_for,
)

_FASTAPI_VERBS = frozenset({"get", "post", "put", "delete", "patch", "websocket", "options", "head"})
_FASTAPI_DEC_RE = re.compile(r"@\s*[\w.]+\.(?:get|post|put|delete|patch|websocket|options|head|api_route)\s*\(", re.I)
_ADD_ROUTE_LIT = re.compile(r"""add_api_route\(\s*["']([^"']+)["'](.*)""")
_ADD_ROUTE_LOOP = re.compile(r"""^\s*for\s+(\w+)\s+in\s+[\(\[](.*)[\)\]]\s*:""")

Function = ast.FunctionDef | ast.AsyncFunctionDef


def _bindings(body: list[ast.stmt]) -> dict[str, ast.AST]:
    values: dict[str, ast.AST] = {}
    for stmt in body:
        if isinstance(stmt, ast.Assign):
            targets = stmt.targets
        elif isinstance(stmt, ast.AnnAssign) and stmt.value is not None:
            targets = [stmt.target]
        elif isinstance(stmt, (ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
            values[stmt.name] = stmt
            continue
        else:
            continue
        values.update((target.id, stmt.value) for target in targets if isinstance(target, ast.Name))
    return values


def _keyword(call: ast.Call, name: str) -> ast.expr | None:
    return next((kw.value for kw in call.keywords if kw.arg == name), None)


class _PrefixDefaults:
    """Resolve literal source defaults without importing application code."""

    def __init__(self, paths: dict[str, str], modules: dict[str, str], cache: FileCache) -> None:
        self.paths = paths
        self.modules = modules
        self.cache = cache
        self.symbols: dict[str, dict[str, ast.AST]] = {}
        self.imports: dict[str, dict[str, tuple[str, str]]] = {}
        self.aliases: dict[str, dict[str, str]] = {}

    def load(self, rel: str) -> dict[str, ast.AST]:
        if rel not in self.symbols:
            tree = self.cache.parse_ast(self.paths[rel])
            self.symbols[rel] = _bindings(tree.body) if isinstance(tree, ast.Module) else {}
            self.imports[rel], self.aliases[rel] = (
                collect_py_imports(tree, rel, self.modules) if isinstance(tree, ast.Module) else ({}, {})
            )
        return self.symbols[rel]

    def value(
        self, node: ast.AST | None, rel: str, local: dict[str, ast.AST] | None = None,
        seen: frozenset[int] = frozenset(),
    ) -> tuple[str, ast.AST] | None:
        if node is None or id(node) in seen or len(seen) >= 40:
            return None
        seen = seen | {id(node)}
        if isinstance(node, (ast.Constant, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
            return rel, node
        symbols = self.load(rel)
        if isinstance(node, ast.Name):
            if local is not None and node.id in local:
                return self.value(local[node.id], rel, local, seen)
            if node.id in symbols:
                return self.value(symbols[node.id], rel, seen=seen)
            if binding := self.imports[rel].get(node.id):
                target, name = binding
                return self.value(self.load(target).get(name), target, seen=seen)
        if isinstance(node, ast.Attribute):
            if (isinstance(node.value, ast.Name) and (local is None or node.value.id not in local)
                    and (target := self.aliases[rel].get(node.value.id))):
                return self.value(self.load(target).get(node.attr), target, seen=seen)
            if resolved := self.value(node.value, rel, local, seen):
                target, cls = resolved
                if isinstance(cls, ast.ClassDef):
                    return self.field(target, cls, node.attr, seen)
        if isinstance(node, ast.Call) and (resolved := self.value(node.func, rel, local, seen)):
            target, func = resolved
            if isinstance(func, ast.ClassDef) and not node.args and not node.keywords:
                return resolved
            if isinstance(func, (ast.FunctionDef, ast.AsyncFunctionDef)) and not node.args and not node.keywords:
                # A settings provider may select a subclass at runtime. Use its declared class defaults.
                return self.value(func.returns, target, seen=seen)
        return None

    def field(self, rel: str, cls: ast.ClassDef, name: str, seen: frozenset[int]) -> tuple[str, ast.AST] | None:
        if id(cls) in seen or len(seen) >= 40:
            return None
        seen = seen | {id(cls)}
        fields = _bindings(cls.body)
        if name in fields:
            return self.value(fields[name], rel, fields, seen)
        for base in cls.bases:
            if (resolved := self.value(base, rel, seen=seen)) and isinstance(resolved[1], ast.ClassDef):
                result = self.field(resolved[0], resolved[1], name, seen)
                if result is not None:
                    return result
        return None

    def prefix(self, node: ast.AST | None, rel: str, local: dict[str, ast.AST] | None = None) -> str:
        value = ast_const_str(node)
        if value is None and (resolved := self.value(node, rel, local)):
            value = ast_const_str(resolved[1])
        return (value or "").rstrip("/")


def _parameter_defaults(func: Function) -> dict[str, ast.AST]:
    args = func.args
    positional = args.posonlyargs + args.args
    defaults: dict[str, ast.AST] = {param.arg: param for param in positional + args.kwonlyargs}
    defaults.update((param.arg, value) for param, value in zip(reversed(positional), reversed(args.defaults), strict=False))
    defaults.update((param.arg, value) for param, value in zip(args.kwonlyargs, args.kw_defaults, strict=True)
                    if value is not None)
    return defaults


def _router_assignments(body: list[ast.stmt]) -> dict[str, ast.Call]:
    return {
        name: value for name, value in _bindings(body).items()
        if isinstance(value, ast.Call)
        and (isinstance(value.func, ast.Name) and value.func.id == "APIRouter"
             or isinstance(value.func, ast.Attribute) and value.func.attr == "APIRouter")
    }


def fastapi_route_label(node: ast.AST) -> str:
    """Return 'GET /path' label if an AST function node has a FastAPI route decorator."""
    for dec in getattr(node, "decorator_list", ()):
        if isinstance(dec, ast.Call) and isinstance(dec.func, ast.Attribute):
            attr = dec.func.attr.lower()
            if attr in _FASTAPI_VERBS and dec.args:
                p = ast_const_str(dec.args[0])
                if p is not None:
                    return f"{attr.upper()} {p}"
            if attr == "api_route" and dec.args:
                p = ast_const_str(dec.args[0])
                if p is not None:
                    return f"{ast_methods_kw(dec)} {p}"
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
        flat_routers: dict[tuple[str, str], str] = {}
        # Map module stem/dotted name -> rel_file for resolving imports in include_router
        module_to_rel = build_module_map(files.py_files, root, rel_path)
        paths = {rel_path(fp, root): fp for fp in files.py_files}
        # A scan root can contain the Python import root (e.g. backend/app/).
        suffixes: dict[str, set[str]] = defaultdict(set)
        for module, rel in module_to_rel.items():
            if "." not in module:
                continue
            parts = module.split(".")
            for index in range(1, len(parts) - 1):
                suffixes[".".join(parts[index:])].add(rel)
        for suffix, matches in suffixes.items():
            if len(matches) == 1:
                module_to_rel.setdefault(suffix, next(iter(matches)))
        defaults = _PrefixDefaults(paths, module_to_rel, cache)
        factories: dict[str, dict[str, tuple[Function, str, ast.Call]]] = defaultdict(dict)

        # Pass 1: find APIRouter(...) definitions per file
        for fp in files.py_files:
            if "APIRouter" not in cache.read_text(fp):
                continue
            rel = rel_path(fp, root)
            tree = cache.parse_ast(fp)
            if not isinstance(tree, ast.Module):
                continue
            routers = {
                name: defaults.prefix(_keyword(call, "prefix"), rel)
                for name, call in _router_assignments(tree.body).items()
            }
            if routers:
                file_routers[rel] = routers
                flat_routers.update(((rel, name), prefix) for name, prefix in routers.items())
            for func in tree.body:
                if not isinstance(func, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    continue
                returned = {stmt.value.id for stmt in func.body
                            if isinstance(stmt, ast.Return) and isinstance(stmt.value, ast.Name)}
                if len(returned) == 1:
                    owner = next(iter(returned))
                    if call := _router_assignments(func.body).get(owner):
                        factories[rel][func.name] = (func, owner, call)

        # Pass 2: collect include_router(target, prefix=...) mounts across files
        # mounted_prefixes[(target_rel, target_router_var)] -> list[include_prefix]
        mounted_prefixes: dict[tuple[str, str], list[str]] = {}
        nested_edges: dict[tuple[str, str], list[tuple[tuple[str, str], str]]] = {}
        child_nodes: set[tuple[str, str]] = set()
        for fp in files.py_files:
            if "include_router" not in cache.read_text(fp):
                continue
            rel = rel_path(fp, root)
            tree = cache.parse_ast(fp)
            if not isinstance(tree, ast.Module):
                continue
            imports, mod_aliases = collect_py_imports(tree, rel, module_to_rel)

            stack: list[tuple[ast.AST, dict[str, ast.AST] | None]] = [(tree, None)]
            while stack:
                node, local = stack.pop()
                if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    local = _parameter_defaults(node) | _bindings(node.body)
                stack.extend((child, local) for child in reversed(list(ast.iter_child_nodes(node))))
                if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and node.func.attr == "include_router":
                    if not node.args:
                        continue
                    inc_pref = defaults.prefix(_keyword(node, "prefix"), rel, local)
                    arg = node.args[0]
                    ref = arg.func if isinstance(arg, ast.Call) else arg
                    target: tuple[str, str] | None = None
                    if isinstance(ref, ast.Name):
                        target = imports.get(ref.id, (rel, ref.id))
                    elif isinstance(ref, ast.Attribute) and isinstance(ref.value, ast.Name):
                        trel = mod_aliases.get(ref.value.id)
                        if trel:
                            target = (trel, ref.attr)
                    if target is None:
                        continue
                    if isinstance(arg, ast.Call):
                        factory = factories.get(target[0], {}).get(target[1])
                        if factory is None:
                            continue
                        func, _, call = factory
                        params = func.args.posonlyargs + func.args.args
                        overrides = {param.arg: value for param, value in zip(params, arg.args, strict=False)}
                        overrides.update((kw.arg, kw.value) for kw in arg.keywords if kw.arg is not None)
                        expr = _keyword(call, "prefix")
                        if isinstance(expr, ast.Name) and expr.id in overrides:
                            router_pref = defaults.prefix(overrides[expr.id], rel, local)
                        else:
                            router_pref = defaults.prefix(expr, target[0], _parameter_defaults(func) | _bindings(func.body))
                        inc_pref = join_url_prefix(inc_pref, router_pref)
                        target = (target[0], f"<factory:{func.name}>")
                    elif target not in flat_routers and target[0] == rel:
                        continue
                    owner_name = node.func.value.id if isinstance(node.func.value, ast.Name) else ""
                    if owner_name and (rel, owner_name) in flat_routers and (local is None or owner_name not in local):
                        nested_edges.setdefault((rel, owner_name), []).append((target, inc_pref))
                        child_nodes.add(target)
                    else:
                        mounted_prefixes.setdefault(target, []).append(inc_pref)

        # Propagate prefixes through nested include_router chains
        if nested_edges:
            queue: deque[tuple[tuple[str, str], str, frozenset[tuple[str, str]]]] = deque()
            seen_states: set[tuple[tuple[str, str], str]] = set()
            for rkey, mps in mounted_prefixes.items():
                if rkey in nested_edges:
                    r_pref = flat_routers.get(rkey, "")
                    for mp in mps:
                        eff = join_url_prefix(mp, r_pref)
                        if (rkey, eff) not in seen_states:
                            seen_states.add((rkey, eff))
                            queue.append((rkey, eff, frozenset({rkey})))
            for rkey in nested_edges:
                if rkey not in child_nodes and rkey not in mounted_prefixes:
                    eff = flat_routers.get(rkey, "")
                    if (rkey, eff) not in seen_states:
                        seen_states.add((rkey, eff))
                        queue.append((rkey, eff, frozenset({rkey})))
            while queue:
                parent, parent_eff, ancestors = queue.popleft()
                for child, edge_pref in nested_edges.get(parent, ()):
                    if child in ancestors:
                        continue
                    child_mount = join_url_prefix(parent_eff, edge_pref)
                    mounted_prefixes.setdefault(child, []).append(child_mount)
                    next_eff = join_url_prefix(child_mount, flat_routers.get(child, ""))
                    if (child, next_eff) not in seen_states:
                        seen_states.add((child, next_eff))
                        queue.append((child, next_eff, ancestors | {child}))

        # Pass 3: extract routes from decorators and add_api_route
        for fp in files.py_files:
            txt = cache.read_text(fp)
            has_decorator = bool(_FASTAPI_DEC_RE.search(txt))
            has_add_api = "add_api_route" in txt
            if not has_decorator and not has_add_api:
                continue
            rel = rel_path(fp, root)
            svc = route_service_for(rel, config)
            if has_decorator:
                tree = cache.parse_ast(fp)
                if isinstance(tree, ast.Module):
                    routers = file_routers.get(rel, {})
                    flask_owners = (
                        constructor_receivers(tree, ("Flask", "Blueprint"))
                        if ("Flask" in txt or "Blueprint" in txt)
                        else set()
                    )
                    factory_handlers: dict[Function, tuple[str, list[str]]] = {}
                    for name, (func, receiver, call) in factories.get(rel, {}).items():
                        prefixes = mounted_prefixes.get((rel, f"<factory:{name}>"))
                        if not prefixes:
                            local = _parameter_defaults(func) | _bindings(func.body)
                            prefixes = [defaults.prefix(_keyword(call, "prefix"), rel, local)]
                        factory_handlers.update((handler, (receiver, prefixes)) for handler in iter_func_defs(func.body))
                    for node in iter_func_defs(tree.body):
                        for dec in node.decorator_list:
                            if not (isinstance(dec, ast.Call) and isinstance(dec.func, ast.Attribute)):
                                continue
                            verb_attr = dec.func.attr.lower()
                            if verb_attr not in _FASTAPI_VERBS and verb_attr != "api_route":
                                continue
                            raw_path = ast_const_str(dec.args[0]) if dec.args else ast_kw_str(dec, "path")
                            if raw_path is None:
                                continue
                            method = ast_methods_kw(dec) if verb_attr == "api_route" else verb_attr.upper()
                            owner = dec.func.value.id if isinstance(dec.func.value, ast.Name) else ""
                            if owner in flask_owners:
                                continue

                            if (factory := factory_handlers.get(node)) and owner == factory[0]:
                                prefixes = factory[1]
                            elif owner in routers:
                                r_pref = routers[owner]
                                mounts = mounted_prefixes.get((rel, owner))
                                prefixes = [join_url_prefix(mp, r_pref) for mp in mounts] if mounts else [r_pref]
                            else:
                                prefixes = [""]

                            for pref in dict.fromkeys(prefixes):
                                full_path = join_route_path(pref, raw_path)
                                facts.routes.append(
                                    RouteDef(
                                        method=method,
                                        path=full_path,
                                        norm=normalize_api_path(full_path),
                                        file=rel,
                                        line=dec.lineno,
                                        service=svc,
                                        handler=node.name,
                                        handler_line=node.lineno,
                                    )
                                )

            if has_add_api:
                facts.routes.extend(_scan_add_api_routes(fp, rel, svc, cache))

        return facts
