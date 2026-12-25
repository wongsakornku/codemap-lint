"""Static route extraction for Express, Fastify, and Hono."""
from __future__ import annotations

import json
import posixpath
import shlex
from collections import defaultdict
from collections.abc import Mapping
from pathlib import Path
from typing import Iterator, NamedTuple

from code_map.core.cache import FileCache
from code_map.core.constants import HTTP_VERBS
from code_map.core.models import DiscoveredFiles, LayerFacts, OutlineItem, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import join_url_prefix, normalize_api_path, route_service_for
from code_map.parsers.js_source import JSSource, LiteralPositions, Token, is_identifier, resolve_module

_PACKAGES = ("express", "fastify", "hono")
_QUOTED_PACKAGES = tuple(f"{q}{p}{q}" for p in _PACKAGES for q in ("'", '"', "`"))
_RAW_HTTP_MODULES = frozenset({"http", "node:http", "https", "node:https"})
_STATIC_ASSET_EXTS = (
    ".html", ".htm", ".css", ".js", ".mjs", ".ico", ".png", ".jpg", ".svg", ".woff", ".woff2", ".map",
)
_METHODS = frozenset(v.lower() for v in HTTP_VERBS) | {"all"}


def _maybe_imports_framework(src: str) -> bool:
    return ("import" in src or "require" in src) and any(q in src for q in _QUOTED_PACKAGES)


def _has_framework_import(js: JSSource) -> bool:
    if any(binding.module in _PACKAGES for binding in js.bindings()):
        return True
    for i, token in enumerate(js.tokens):
        if token.text == "import" and (module := js.literal((i + 1, i + 2))) and module.literal() in _PACKAGES:
            return True
        if token.text == "require" and js.text(i + 1) == "(":
            args = js.parts(i + 1)
            if args and (package := js.literal(args[0])) and package.literal() in _PACKAGES:
                return True
    return False

Owner = tuple[str, str]


class Mount(NamedTuple):
    parent: Owner
    module: str
    name: str
    prefix: str
    factory: str = ""


class Route(NamedTuple):
    method: str
    path: str
    line: int
    handler: str = ""
    handler_line: int = 0
    handler_end_line: int = 0
    end_line: int = 0


def _maybe_raw_http_server(src: str) -> bool:
    return "createServer" in src and "http" in src


def _has_raw_http_server(js: JSSource) -> bool:
    if not any(tok.text == "createServer" for tok in js.tokens):
        return False
    if any(binding.module in _RAW_HTTP_MODULES for binding in js.bindings()):
        return True
    for i, token in enumerate(js.tokens):
        if token.text == "require" and js.text(i + 1) == "(":
            args = js.parts(i + 1)
            if args and (package := js.literal(args[0])) and package.literal() in _RAW_HTTP_MODULES:
                return True
    return False


def _route_handler_info(js: JSSource, args: list[tuple[int, int]]) -> tuple[str, int, int]:
    """Return (handler_name, body_start_line, body_end_line) for the final route callback."""
    if len(args) < 2:
        return "", 0, 0
    start, end = args[-1]
    if end == start + 1 and is_identifier(name := js.text(start)):
        return name, 0, 0
    idx = start
    if js.text(idx) == "async":
        idx += 1
    if js.text(idx) == "function":
        idx += 1
        if is_identifier(js.text(idx)):
            idx += 1
    if js.text(idx) == "(" and idx in js.closes:
        idx = js.closes[idx] + 1
    elif is_identifier(js.text(idx)):
        idx += 1
    else:
        return "", 0, 0
    if js.text(idx) == ":":
        while idx < end and js.text(idx) not in ("=>", "{", ";"):
            idx = js.closes.get(idx, idx) + 1
    if js.text(idx) == "=>":
        idx += 1
    if idx < end and js.text(idx) == "{" and idx in js.closes:
        return "", js.tokens[idx].line, js.tokens[js.closes[idx]].line
    if idx < end:
        return "", js.tokens[idx].line, js.tokens[end - 1].line
    return "", 0, 0


def _extract_raw_http_routes(js: JSSource, literals: LiteralPositions) -> list[Route]:
    """Extract pathname === '/...' and pathname.startsWith('/...') routes in raw Node HTTP servers."""
    if_blocks: list[tuple[int, int, int, int]] = []
    for k, tok in enumerate(js.tokens):
        if tok.text == "if" and js.text(k + 1) == "(" and (k + 1) in js.closes:
            cond_open = k + 1
            cond_close = js.closes[cond_open]
            body_open = cond_close + 1
            if js.text(body_open) == "{" and body_open in js.closes:
                if_blocks.append((cond_open, cond_close, body_open, js.closes[body_open]))
            else:
                if_blocks.append((cond_open, cond_close, -1, -1))

    def _enclosing_if(pos: int) -> tuple[int, int, int, int] | None:
        found = None
        for blk in if_blocks:
            if blk[0] < pos < blk[1]:
                found = blk
        return found

    def _if_methods(cond_open: int, cond_close: int) -> list[str]:
        verbs: list[str] = []
        for m in range(cond_open + 1, cond_close):
            if js.text(m) == "method" and js.text(m - 1) != ".":
                eq = m + 1
            elif is_identifier(js.text(m)) and js.words(m + 1, m + 3) == (".", "method"):
                eq = m + 3
            else:
                continue
            if js.words(eq, eq + 3) == ("=", "=", "="):
                lit_idx = eq + 3
            elif js.words(eq, eq + 2) == ("=", "="):
                lit_idx = eq + 2
            else:
                continue
            if (lit := js.literal((lit_idx, lit_idx + 1))) and (verb := (lit.literal() or "").upper()) in HTTP_VERBS:
                verbs.append(verb)
        return list(dict.fromkeys(verbs))

    routes: list[Route] = []
    for i, tok in enumerate(js.tokens):
        if tok.text == "pathname" and js.text(i - 1) != ".":
            lhs_end = i
        elif is_identifier(tok.text) and js.words(i + 1, i + 3) in ((".", "pathname"), (".", "url")):
            lhs_end = i + 2
        else:
            continue

        matched_path = ""
        path_tok: Token | None = None
        eq = lhs_end + 1
        lit_idx = -1
        if js.words(eq, eq + 3) == ("=", "=", "="):
            lit_idx = eq + 3
        elif js.words(eq, eq + 2) == ("=", "="):
            lit_idx = eq + 2
        if lit_idx >= 0 and (cand := js.literal((lit_idx, lit_idx + 1))):
            raw = cand.literal() or ""
            if raw.startswith("/") and raw != "/" and not raw.endswith(_STATIC_ASSET_EXTS):
                matched_path, path_tok = raw, cand
        elif js.words(lhs_end + 1, lhs_end + 4) == (".", "startsWith", "(") and (lhs_end + 3) in js.closes:
            args = js.parts(lhs_end + 3)
            if args and (cand := js.literal(args[0])):
                raw = cand.literal() or ""
                if raw.startswith("/") and raw != "/" and not raw.endswith(_STATIC_ASSET_EXTS):
                    matched_path, path_tok = raw.rstrip("/") + "/*", cand

        if not matched_path or path_tok is None:
            continue
        literals.setdefault(path_tok.line, set()).add(path_tok.column)
        enc = _enclosing_if(i)
        if enc:
            cond_open, cond_close, body_open, body_close = enc
            verbs = _if_methods(cond_open, cond_close) or ["ANY"]
            h_start = js.tokens[body_open].line if body_open >= 0 else 0
            h_end = js.tokens[body_close].line if body_close >= 0 else 0
            end_line = h_end or path_tok.line
        else:
            verbs = ["ANY"]
            h_start = h_end = 0
            end_line = path_tok.line
        for verb in verbs:
            routes.append(Route(verb, matched_path, path_tok.line, "", h_start, h_end, end_line))
    return routes


def _manifest_detected(src: str) -> bool:
    if not any(package in src for package in _PACKAGES):
        return False
    try:
        manifest = json.loads(src)
    except ValueError:
        return False
    if not isinstance(manifest, dict):
        return False
    for key in ("dependencies", "devDependencies", "peerDependencies", "optionalDependencies"):
        group = manifest.get(key)
        if isinstance(group, dict) and any(package in group for package in _PACKAGES):
            return True
    return False


def _fastify_entries(rel: str, src: str, sources: Mapping[str, str]) -> set[str]:
    if "fastify" not in src:
        return set()
    try:
        manifest = json.loads(src)
    except ValueError:
        return set()
    scripts = manifest.get("scripts") if isinstance(manifest, dict) else None
    if not isinstance(scripts, dict):
        return set()
    entries = set()
    for script in scripts.values():
        if not isinstance(script, str) or "fastify" not in script:
            continue
        try:
            words = shlex.split(script)
        except ValueError:
            continue
        for i in range(len(words) - 2):
            if words[i:i + 2] == ["fastify", "start"] and not words[i + 2].startswith("-"):
                specifier = words[i + 2]
                if not specifier.startswith(("./", "../", "/")):
                    specifier = "./" + specifier
                if target := resolve_module(rel, specifier, sources):
                    entries.add(target)
    return entries


def _function_body(js: JSSource, start: int) -> tuple[str, int, int] | None:
    """Find a Fastify plugin's first parameter and braced body."""
    if js.text(start) == "async":
        start += 1
    if js.text(start) == "function":
        start += 1
        if is_identifier(js.text(start)):
            start += 1
    receiver = js.text(start + 1) if js.text(start) == "(" else js.text(start)
    end = js.closes.get(start, start) + 1
    if js.text(end) == "=>":
        end += 1
    if is_identifier(receiver) and js.text(end) == "{" and end in js.closes:
        return receiver, end, js.closes[end]
    return None


class NodeModule:
    def __init__(self, rel: str, js: JSSource, sources: Mapping[str, str]) -> None:
        self.rel = rel
        self.js = js
        self.sources = sources
        self.chains: dict[int, str] = {}
        self.tables: dict[str, int] = {}
        self.loops: list[tuple[int, int, str, str]] = []
        self.imports: dict[str, Owner] = {}
        self.exports: dict[str, str] = {}
        self.receivers: dict[str, str] = {}
        self.express_routers: set[str] = set()
        self.base_paths: dict[str, Token] = {}
        self.functions: dict[str, tuple[str, int, int]] = {}
        self.packages: dict[str, tuple[str, str]] = {}
        for binding in js.bindings():
            if binding.module in (*_PACKAGES, "@fastify/autoload", "fastify-plugin", "node:path", "path"):
                self.packages[binding.local] = (binding.module, binding.member)
            elif target := resolve_module(rel, binding.module, sources):
                self.imports[binding.local] = (target, binding.member)
        self._collect_declarations()
        for i, token in enumerate(js.tokens):
            if token.text in self.tables and js.words(i + 1, i + 4) == (".", "forEach", "("):
                args = js.parts(i + 3)
                if args and (body := _function_body(js, args[0][0])):
                    self.loops.append((*body[1:], body[0], token.text))

    def _collect_declarations(self) -> None:
        js = self.js
        for i, token in enumerate(js.tokens):
            word = token.text
            if word in ("const", "let", "var") and is_identifier(name := js.text(i + 1)):
                if js.text(i - 1) == "export":
                    self.exports[name] = name
                equals = i + 2
                if js.text(equals) == ":":
                    line = token.line
                    while equals < len(js.tokens) and js.tokens[equals].line == line and js.text(equals) not in ("=", ";"):
                        equals += 1
                if js.text(equals) == "=":
                    self._receiver(name, equals + 1)
                    if word == "const" and js.text(equals + 1) == "[":
                        self.tables[name] = equals + 1
                    if body := _function_body(js, equals + 1):
                        self.functions[name] = body
            elif word == "function" and is_identifier(name := js.text(i + 1)):
                if body := _function_body(js, i):
                    self.functions[name] = body
                    preceding = i - (2 if js.text(i - 1) == "async" else 1)
                    if js.text(preceding) == "default" and js.text(preceding - 1) == "export":
                        self.exports["default"] = name
                    elif js.text(preceding) == "export":
                        self.exports[name] = name
            elif word == "export":
                if js.text(i + 1) == "{":
                    self._export_members(i + 1)
                elif js.text(i + 1) == "default":
                    start = i + 2
                    if body := _function_body(js, start):
                        self.functions["<default>"] = body
                        self.exports["default"] = "<default>"
                    elif self._receiver("<default>", start):
                        self.exports["default"] = "<default>"
                    elif js.text(start) not in ("new", "function") and is_identifier(js.text(start)):
                        self.exports["default"] = js.text(start)
            elif word == "module" and js.words(i + 1, i + 4) == (".", "exports", "="):
                start = i + 4
                if js.text(start) == "{":
                    self._export_members(start)
                elif body := _function_body(js, start):
                    self.functions["<default>"] = body
                    self.exports["default"] = "<default>"
                elif self._receiver("<default>", start):
                    self.exports["default"] = "<default>"
                elif is_identifier(js.text(start)):
                    self.exports["default"] = js.text(start)
            elif word == "exports" and js.text(i + 1) == "." and js.text(i + 3) == "=":
                name = js.text(i + 2)
                if body := _function_body(js, i + 4):
                    self.functions[name] = body
                    self.exports[name] = name
                elif is_identifier(js.text(i + 4)):
                    self.exports[name] = js.text(i + 4)

    def _export_members(self, opening: int) -> None:
        for start, end in self.js.parts(opening):
            member = self.js.text(start)
            if end == start + 1 and is_identifier(member):
                self.exports[member] = member
            elif end == start + 3 and self.js.text(start + 1) == "as":
                self.exports[self.js.text(start + 2)] = member
            elif end == start + 3 and self.js.text(start + 1) == ":":
                self.exports[member] = self.js.text(start + 2)

    def _receiver(self, name: str, start: int) -> bool:
        js = self.js
        constructor = js.text(start) == "new"
        start += constructor
        receiver = js.text(start)
        package, member = self.packages.get(receiver, ("", ""))
        after = start + 1
        if js.words(start, start + 2) == ("require", "("):
            args = js.parts(start + 1)
            if len(args) == 1 and (literal := js.literal(args[0])):
                package, member = literal.literal() or "", "default"
                after = js.closes[start + 1] + 1
        if js.text(after) == ".":
            member = js.text(after + 1)
            after += 2
        if js.text(after) == "<":
            # Common TypeScript constructor type arguments, e.g. new Hono<Env>().
            depth = 1
            while depth and js.text(after + 1) not in ("", ";"):
                after += 1
                depth += (js.text(after) == "<") - (js.text(after) == ">")
            after += 1
        if js.text(after) != "(" or after not in js.closes:
            return False
        if (package, member) in (("express", "default"), ("express", "Router"),
                                 ("fastify", "default"), ("fastify", "fastify"), ("hono", "Hono"),
                                 ("hono", "default")):
            self.receivers[name] = package
            if (package, member) == ("express", "Router"):
                self.express_routers.add(name)
            tail = js.closes[after] + 1
            if js.text(tail) == ".":
                self.chains[tail] = name
            if package == "hono" and js.words(tail, tail + 3) == (".", "basePath", "("):
                args = js.parts(tail + 2)
                if args and (path := js.literal(args[0])):
                    self.base_paths[name] = path
            return True
        return False

    def target(self, span: tuple[int, int]) -> Owner | None:
        start, end = span
        name = self.js.text(start)
        if is_identifier(name) and end == start + 1:
            return self.imports.get(name, ("", name))
        if end == start + 3 and self.js.text(start + 1) == "." and name in self.imports:
            module, member = self.imports[name]
            if member in ("*", "default"):
                return module, self.js.text(start + 2)
        if js_arg := self.js.literal_require(start, end):
            if module := resolve_module(self.rel, js_arg, self.sources):
                return module, "default"
        return None

    def _autoload_mounts(self, owner: Owner, span: tuple[int, int]) -> Iterator[Mount]:
        js = self.js
        fields = js.properties(span[0])
        start, end = fields.get("dir", (0, 0))
        after = start + 1
        package, member = self.packages.get(js.text(start), ("", ""))
        if js.words(after, after + 2) == (".", "join"):
            member = "join"
            after += 2
        if package not in ("path", "node:path") or member != "join" or js.closes.get(after) != end - 1:
            return
        parts = js.parts(after)
        if len(parts) < 2 or js.words(*parts[0]) not in (("__dirname",), ("import", ".", "meta", ".", "dirname")):
            return
        dirs = [part.literal() if (part := js.literal(arg)) else None for arg in parts[1:]]
        if any(part is None or part.startswith("/") for part in dirs):
            return
        directory = posixpath.normpath(posixpath.join(posixpath.dirname(self.rel), *(part or "" for part in dirs)))
        if directory in ("..", ".") or directory.startswith("../"):
            return
        nested_prefix = js.properties(fields.get("options", (0, 0))[0]).get("prefix", (0, 0))
        prefix = js.literal(nested_prefix)
        folder_prefix = js.words(*fields.get("dirNameRoutePrefix", (0, 0))) != ("false",)
        candidates: dict[str, list[str]] = defaultdict(list)
        for rel in self.sources:
            if rel.startswith(directory + "/"):
                candidates[posixpath.dirname(rel)].append(rel)
        for folder, raw_paths in sorted(candidates.items()):
            paths = sorted(
                rel for rel in raw_paths
                if posixpath.basename(rel).split(".", 1)[0] != "autohooks" and not rel.endswith(".d.ts")
            )
            if not paths:
                continue
            indexes = [rel for rel in paths if posixpath.basename(rel).startswith("index.")]
            relative = posixpath.relpath(folder, directory)
            suffix = "/" + relative if folder_prefix and relative != "." else ""
            for rel in indexes[:1] or paths:
                yield Mount(owner, rel, "default", join_url_prefix(prefix.literal() or "" if prefix else "", suffix), "fastify")

    def _express_factory_mounts(self) -> Iterator[Mount]:
        if not any(package == "express" and name not in self.express_routers
                   for name, package in self.receivers.items()):
            return
        js = self.js
        for i, token in enumerate(js.tokens):
            if token.text == "require" and js.text(i + 1) == "(" and i + 1 in js.closes:
                opening = js.closes[i + 1] + 1
            elif token.text in self.imports and js.text(i - 1) not in (".", "function", "new"):
                opening = i + 1
            else:
                continue
            if js.text(opening) != "(" or opening not in js.closes:
                continue
            args = js.parts(opening)
            if not args or args[0][1] != args[0][0] + 1:
                continue
            app = js.text(args[0][0])
            if self.receivers.get(app) == "express" and app not in self.express_routers:
                if target := self.target((i, opening)):
                    yield Mount((self.rel, app), *target, "", "express")

    def _calls(self) -> Iterator[tuple[int, str, int]]:
        js = self.js
        chained = dict(self.chains)
        for i, token in enumerate(js.tokens):
            if receiver := chained.pop(i, ""):
                dot = i
            elif js.text(i - 1) != "." and js.text(i + 1) == ".":
                receiver, dot = token.text, i + 1
            else:
                continue
            opening = dot + 2
            if js.text(dot) != "." or js.text(opening) != "(" or opening not in js.closes:
                continue
            # Express route() switches to the route builder until the chain ends.
            tail = js.closes[opening] + 1
            if js.text(tail) == "." and (js.text(dot + 1) != "route" or self.receivers.get(receiver) != "express"):
                chained[tail] = receiver
            yield i, receiver, opening

    def _table_mounts(
        self, owner: Owner, index: int, args: list[tuple[int, int]],
    ) -> Iterator[tuple[Mount, Token]]:
        js = self.js
        if len(args) != 2:
            return
        (first, first_end), (second, second_end) = args
        if first_end != first + 3 or second_end != second + 3:
            return
        param = js.text(first)
        if js.text(second) != param or js.text(first + 1) != "." or js.text(second + 1) != ".":
            return
        for start, end, receiver, table in self.loops:
            if receiver != param or not start < index < end:
                continue
            for row, row_end in js.parts(self.tables[table]):
                if js.text(row) != "{" or js.closes.get(row) != row_end - 1:
                    continue
                fields = js.properties(row)
                path = js.literal(fields.get(js.text(first + 2), (0, 0)))
                target = self.target(fields.get(js.text(second + 2), (0, 0)))
                if path and target and (prefix := path.literal()) and prefix.startswith("/"):
                    yield Mount(owner, *target, prefix), path

    def collect_routes(
        self,
        routes: dict[Owner, list[Route]],
        mounts: list[Mount],
        literals: LiteralPositions,
        active_plugins: Mapping[str, str],
    ) -> None:
        js = self.js
        for path in self.base_paths.values():
            literals.setdefault(path.line, set()).add(path.column)
        scopes: dict[str, list[tuple[str, int, int]]] = defaultdict(list)
        for name, (receiver, start, end) in self.functions.items():
            if name in active_plugins:
                scopes[receiver].append((name, start, end))
        for scopes_for_receiver in scopes.values():
            scopes_for_receiver.sort(key=lambda scope: scope[1], reverse=True)
        for i, receiver, opening in self._calls():
            name = receiver
            package = self.receivers.get(receiver)
            for local, start, end in scopes.get(receiver, ()):
                if start < i < end:
                    name, package = local, active_plugins[local]
                    break
            if not package:
                continue
            owner = (self.rel, name)
            verb = js.text(opening - 1)
            args = js.parts(opening)
            if not args:
                continue
            path = js.literal(args[0])
            methods: list[str] = []
            handler_name = ""
            handler_line = 0
            handler_end_line = 0
            call_end_line = js.tokens[js.closes[opening]].line
            chain_routes: list[tuple[str, int, int, str, int, int]] = []
            if verb in _METHODS:
                methods = [verb]
                handler_name, handler_line, handler_end_line = _route_handler_info(js, args)
            elif package == "express" and verb == "route":
                tail = js.closes[opening] + 1
                while js.text(tail) == "." and js.text(tail + 2) == "(" and tail + 2 in js.closes:
                    chain_verb = js.text(tail + 1)
                    if chain_verb in _METHODS:
                        chain_open = tail + 2
                        chain_args = js.parts(chain_open)
                        c_name, c_start, c_end = _route_handler_info(js, chain_args)
                        c_line = js.tokens[tail + 1].line
                        c_end_line = js.tokens[js.closes[chain_open]].line
                        chain_routes.append((chain_verb, c_line, c_end_line, c_name, c_start, c_end))
                        methods.append(chain_verb)
                    tail = js.closes[tail + 2] + 1
            elif package == "fastify" and verb == "route":
                fields = js.properties(args[0][0])
                path = js.literal(fields.get("url", fields.get("path", (0, 0))))
                methods = self._methods(fields.get("method", (0, 0)))
                if "handler" in fields:
                    handler_name, handler_line, handler_end_line = _route_handler_info(js, [args[0], fields["handler"]])
            elif package == "hono" and verb == "on" and len(args) >= 2:
                path = js.literal(args[1])
                methods = self._methods(args[0])
            elif (package, verb) in (("express", "use"), ("hono", "route")):
                if package == "express" and not path:
                    for mount, table_path in self._table_mounts(owner, i, args):
                        mounts.append(mount)
                        literals.setdefault(table_path.line, set()).add(table_path.column)
                for arg in args[bool(path):]:
                    if target := self.target(arg):
                        mounts.append(Mount(owner, *target, (path.literal() or "") if path else ""))
            elif package == "fastify" and verb == "register":
                prefix = js.properties(args[1][0]).get("prefix", (0, 0)) if len(args) > 1 else (0, 0)
                path = js.literal(prefix)
                target = self.target(args[0])
                first, end = args[0]
                imported, _ = self.packages.get(js.text(first), ("", ""))
                if imported == "@fastify/autoload" and end == first + 1 and len(args) > 1:
                    mounts.extend(self._autoload_mounts(owner, args[1]))
                    continue
                if imported == "fastify-plugin" and js.closes.get(first + 1) == end - 1:
                    wrapped = js.parts(first + 1)
                    target = self.target(wrapped[0]) if wrapped else None
                if not target and (body := _function_body(js, args[0][0])) and body[2] == args[0][1] - 1:
                    inline = f"<plugin:{opening}>"
                    self.functions[inline] = body
                    target = ("", inline)
                if target:
                    mounts.append(Mount(owner, *target, (path.literal() or "") if path else "", "fastify"))
            if path and (methods or verb in ("use", "route", "register")):
                literals.setdefault(path.line, set()).add(path.column)
            raw_path = path.literal() if path else None
            if package == "express" and raw_path in ("*", "/*"):
                # A Next.js dispatcher delegates matching to the file-based router.
                handlers = {js.text(j - 4) for j, t in enumerate(js.tokens)
                            if t.text == "getRequestHandler" and js.text(j - 3) == "=" and js.text(j - 1) == "."}
                if handlers.intersection(js.words(args[0][1], js.closes[opening])):
                    continue
            if methods and raw_path and raw_path.startswith(("/", "*")):
                if chain_routes:
                    routes[owner].extend(
                        Route(
                            "ANY" if method in ("all", "ALL", "*") else method.upper(),
                            raw_path,
                            c_line,
                            c_name,
                            c_start,
                            c_end,
                            c_end_line,
                        )
                        for method, c_line, c_end_line, c_name, c_start, c_end in chain_routes
                        if method
                    )
                else:
                    line = js.tokens[opening - 1 if js.text(i) == "." else i].line
                    routes[owner].extend(
                        Route(
                            "ANY" if method in ("all", "ALL", "*") else method.upper(),
                            raw_path,
                            line,
                            handler_name,
                            handler_line,
                            handler_end_line,
                            call_end_line,
                        )
                        for method in methods if method
                    )

    def _methods(self, span: tuple[int, int]) -> list[str]:
        spans = self.js.parts(span[0]) if span[0] < span[1] and self.js.text(span[0]) == "[" else [span]
        return [token.literal() or "" for part in spans if (token := self.js.literal(part))]


def outline_node_routes(
    rel: str, src: str, js: JSSource, literals: LiteralPositions | None = None,
    *, resolved: tuple[RouteDef, ...] = (),
) -> list[OutlineItem]:
    """Extract Express/Fastify/Hono and raw Node HTTP route entries for --outline."""
    items: list[OutlineItem] = []
    if literals is None:
        literals = {}
    if resolved or (_maybe_imports_framework(src) and _has_framework_import(js)):
        module = NodeModule(rel, js, {rel: rel})
        routes: dict[Owner, list[Route]] = defaultdict(list)
        mounts: list[Mount] = []
        # Recover local call spans and mark declaration literals for mounted Fastify plugins.
        active = {}
        if resolved and (entry := module.exports.get("default")) in module.functions:
            active[entry] = "fastify"
        module.collect_routes(routes, mounts, literals, active)
        for (_, name), owner_routes in routes.items():
            base = module.base_paths.get(name)
            prefix = base.literal() or "" if base else ""
            for route in owner_routes:
                local_path = route.path if route.path.startswith("/") else "/" + route.path
                path = join_url_prefix(prefix, local_path) if prefix else local_path
                items.append(OutlineItem("route", f"{route.method} {path}", route.line, route.end_line or route.line))
    if _maybe_raw_http_server(src) and _has_raw_http_server(js):
        for route in _extract_raw_http_routes(js, literals):
            items.append(OutlineItem("route", f"{route.method} {route.path}", route.line, route.end_line or route.line))
    if resolved:
        end_lines = {item.start_line: item.end_line for item in items}
        items = [
            OutlineItem("route", f"{route.method} {route.path}", route.line,
                        end_lines.get(route.line, route.handler_end_line or route.line))
            for route in resolved
        ]
    return items


class NodeWebAdapter:
    name = "node_web"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        for fp in files.all_files:
            if Path(fp).name == "package.json" and _manifest_detected(cache.read_text(fp)):
                return True
        for fp in files.js_non_vendor_files + files.ts_files:
            src = cache.read_text(fp)
            if _maybe_imports_framework(src) and _has_framework_import(cache.read_js(fp)):
                return True
            if _maybe_raw_http_server(src) and _has_raw_http_server(cache.read_js(fp)):
                return True
        return False

    def extract_facts(
        self,
        files: DiscoveredFiles,
        root: Path,
        cache: FileCache,
        config: ProjectConfig,
        *,
        route_literals: dict[str, LiteralPositions] | None = None,
        hono_files: set[str] | None = None,
    ) -> LayerFacts:
        facts = LayerFacts()
        file_paths = {rel_path(fp, root): fp for fp in files.js_non_vendor_files + files.ts_files}
        if not file_paths:
            return facts
        entries = set()
        package_dirs = set()
        for fp in files.all_files:
            if Path(fp).name == "package.json":
                manifest = rel_path(fp, root)
                package_dirs.add(posixpath.dirname(manifest))
                entries.update(_fastify_entries(manifest, cache.read_text(fp), file_paths))
        positions = route_literals if route_literals is not None else {}
        has_framework = bool(entries)
        for rel, fp in file_paths.items():
            src = cache.read_text(fp)
            if _maybe_raw_http_server(src) and _has_raw_http_server(js := cache.read_js(fp)):
                service = route_service_for(rel, config)
                lits = positions.setdefault(rel, {}) if route_literals is not None else {}
                for route in _extract_raw_http_routes(js, lits):
                    facts.routes.append(RouteDef(
                        route.method,
                        route.path,
                        normalize_api_path(route.path),
                        rel,
                        route.line,
                        service,
                        handler=route.handler,
                        handler_line=route.handler_line,
                        handler_end_line=route.handler_end_line,
                    ))
            if not has_framework and _maybe_imports_framework(src) and _has_framework_import(cache.read_js(fp)):
                has_framework = True
        # Relative imports may lead to plugin modules which have no framework import of their own.
        if not has_framework:
            return facts
        modules = {
            rel: NodeModule(rel, cache.read_js(fp), file_paths)
            for rel, fp in file_paths.items()
            if any(hint in cache.read_text(fp) for hint in ("import", "require", "export", "register"))
        }
        if not entries and not any(module.receivers for module in modules.values()):
            return facts
        routes: dict[Owner, list[Route]] = defaultdict(list)

        def resolve(parent: str, mount: Mount) -> Owner:
            if not mount.module:
                return parent, mount.name
            module = modules.get(mount.module)
            return mount.module, module.exports.get(mount.name, "") if module else ""

        if hono_files is not None:
            hono_files.update(rel for rel, module in modules.items() if "hono" in module.receivers.values())

        # Start at actual Fastify instances and activate only plugins passed to register().
        active_plugins: dict[str, dict[str, str]] = defaultdict(dict)
        for rel in sorted(entries):
            if (module := modules.get(rel)) and (entry := module.exports.get("default")) in module.functions:
                active_plugins[rel][entry] = "fastify"
        pending = list(modules)
        scanned: dict[str, frozenset[tuple[str, str]]] = {}
        collected_mounts: dict[str, list[Mount]] = {}
        while pending:
            rel = pending.pop()
            active = frozenset(active_plugins[rel].items())
            if scanned.get(rel) == active:
                continue
            scanned[rel] = active
            module = modules[rel]
            for owner in [(rel, name) for name in (*module.receivers, *active_plugins[rel])]:
                routes.pop(owner, None)
            mounts: list[Mount] = []
            literals: LiteralPositions = {}
            module.collect_routes(routes, mounts, literals, active_plugins[rel])
            mounts.extend(module._express_factory_mounts())
            if route_literals is not None and literals:
                positions[rel] = literals
            collected_mounts[rel] = mounts
            for mount in mounts:
                if mount.factory:
                    target = resolve(rel, mount)
                    child, name = target
                    if child in modules and name in modules[child].functions and name not in active_plugins[child]:
                        active_plugins[child][name] = mount.factory
                        pending.append(child)

        children: dict[Owner, list[tuple[Owner, str]]] = defaultdict(list)
        incoming: set[Owner] = set()
        owners = {(rel, name) for rel, module in modules.items() for name in (*module.receivers, *active_plugins[rel])}
        for rel, mounts in collected_mounts.items():
            for mount in mounts:
                target = resolve(rel, mount)
                if target in owners and (not mount.factory or active_plugins[target[0]].get(target[1]) == mount.factory):
                    children[mount.parent].append((target, mount.prefix))
                    incoming.add(target)

        seen: set[tuple[Owner, str]] = set()
        visited: set[Owner] = set()

        def walk(start: Owner, *, mount_unresolved: bool = False) -> None:
            stack = [(start, "", frozenset())]
            while stack:
                owner, prefix, ancestors = stack.pop()
                if owner in ancestors or (owner, prefix) in seen:
                    continue
                seen.add((owner, prefix))
                visited.add(owner)
                rel, name = owner
                if base := modules[rel].base_paths.get(name):
                    prefix = join_url_prefix(prefix, base.literal() or "")
                service = route_service_for(rel, config)
                for route in routes.get(owner, ()):
                    # Node mounts concatenate even when both parts happen to have the same prefix.
                    local_path = route.path if route.path.startswith("/") else "/" + route.path
                    path = (prefix.rstrip("/") + local_path) if prefix else local_path
                    facts.routes.append(RouteDef(
                        route.method,
                        path,
                        normalize_api_path(path),
                        rel,
                        route.line,
                        service,
                        mount_unresolved,
                        handler=route.handler,
                        handler_line=route.handler_line,
                        handler_end_line=route.handler_end_line,
                    ))
                stack.extend(
                    (child, join_url_prefix(prefix, part), ancestors | {owner})
                    for child, part in reversed(children.get(owner, ()))
                )

        express_routers = {(rel, name) for rel, module in modules.items() for name in module.express_routers}
        express_apps = {
            (rel, name) for rel, module in modules.items()
            for name, package in module.receivers.items() if package == "express"
        } - express_routers

        def package_dir(rel: str) -> str:
            directory = posixpath.dirname(rel)
            while directory and directory not in package_dirs:
                directory = posixpath.dirname(directory)
            return directory

        app_packages = {package_dir(rel) for rel, _ in express_apps}
        detached_candidates = {owner for owner in express_routers if package_dir(owner[0]) in app_packages}
        for owner in sorted(owners - incoming - detached_candidates):
            walk(owner)
        for owner in sorted(owners - incoming - visited):
            walk(owner, mount_unresolved=owner in detached_candidates)
        for owner in sorted(owners - visited):
            if owner not in visited:
                walk(owner, mount_unresolved=owner in detached_candidates)
        return facts

