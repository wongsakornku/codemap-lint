"""Recognize HTTP handlers attached to Vite's dev and preview Connect servers."""
from __future__ import annotations

import re
from collections.abc import Iterator
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path, route_service_for
from code_map.frameworks.node_web import NodeModule
from code_map.parsers.js_source import JSSource, LiteralPositions, Token, is_identifier

_CONFIG_NAMES = {f"vite.config.{ext}" for ext in ("js", "ts", "mjs", "mts", "cjs", "cts")}
_HOOKS = {"configureServer", "configurePreviewServer"}
_METHODS = {"GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"}
_PROXY_REGEX_META = re.compile(r"[\\[\]()|+?*]")


def _mounted_helpers(module: NodeModule) -> Iterator[tuple[str, str]]:
    js = module.js
    for i, token in enumerate(js.tokens):
        if token.text not in _HOOKS or js.text(i + 1) != "(":
            continue
        close = js.closes.get(i + 1, i + 1)
        server = js.text(i + 2)
        body = close + 1
        if not is_identifier(server) or js.text(body) != "{":
            continue
        for j in range(body + 1, js.closes.get(body, body)):
            if js.words(j + 1, j + 6) == ("(", server, ".", "middlewares", ")"):
                if js.text(j - 1) != "." and (target := module.imports.get(js.text(j))):
                    yield target


def _method_guards(js: JSSource, req: str, start: int, end: int) -> Iterator[str]:
    for i in range(start, end):
        if js.words(i, i + 7) != ("if", "(", req, ".", "method", "=", "="):
            continue
        value = i + (8 if js.text(i + 7) == "=" else 7)
        if (literal := js.literal((value, value + 1))) and literal.literal() in _METHODS:
            yield literal.literal() or ""


def _path_guard(js: JSSource, req: str, next_name: str, start: int, end: int) -> Token | None:
    aliases = set()
    paths = []
    for i in range(start, end):
        if (
            js.text(i) == "const"
            and is_identifier(js.text(i + 1))
            and js.words(i + 2, i + 6) == ("=", req, ".", "url")
        ):
            aliases.add(js.text(i + 1))
        if js.words(i, i + 2) != ("if", "("):
            continue
        value = i + 2
        if js.words(value, value + 3) == (req, ".", "url"):
            value += 3
        elif js.text(value) in aliases:
            value += 1
        else:
            continue
        if js.words(value, value + 2) != ("!", "="):
            continue
        value += 3 if js.text(value + 2) == "=" else 2
        if js.words(value + 1, value + 6) != (")", "return", next_name, "(", ")"):
            continue
        path = js.literal((value, value + 1))
        if path and (path.literal() or "").startswith("/"):
            paths.append(path)
    return paths[0] if len(paths) == 1 else None


def _helper_routes(module: NodeModule, exported: str) -> Iterator[tuple[Token, str]]:
    js = module.js
    helper = module.functions.get(module.exports.get(exported, ""))
    if not helper:
        return
    middlewares, start, end = helper
    for i in range(start + 1, end):
        if js.words(i, i + 5) != (middlewares, ".", "use", "(", "("):
            continue
        args = js.parts(i + 4)
        body = js.closes.get(i + 4, i + 4) + 2
        body_end = js.closes.get(body, body)
        if len(args) != 3 or js.words(body - 1, body + 1) != ("=>", "{") or body_end <= body:
            continue
        req, _, next_name = (js.text(first) for first, _ in args)
        path = _path_guard(js, req, next_name, body + 1, body_end)
        if not path:
            continue
        methods = set(_method_guards(js, req, body + 1, body_end))
        for j in range(body + 1, body_end):
            if js.text(j - 1) == "." or js.words(j + 1, j + 3) != ("(", req):
                continue
            responder = module.functions.get(js.text(j))
            if responder and responder != helper:
                param, first, last = responder
                methods.update(_method_guards(js, param, first + 1, last))
        for method in sorted(methods):
            yield path, method


def _normalize_proxy_prefix(raw_key: str) -> str:
    key = raw_key.strip()
    if key.startswith("^/"):
        key = key[1:]
        for suffix in ("(?:/.*)?", "/.*", ".*"):
            if key.endswith(suffix):
                key = key[: -len(suffix)]
                break
    if not key.startswith("/") or _PROXY_REGEX_META.search(key):
        return ""
    return key.rstrip("/")


def _proxy_block_open(js: JSSource, span: tuple[int, int]) -> int:
    first, last = span
    if js.text(first) == "{":
        return first
    if last == first + 1 and is_identifier(name := js.text(first)):
        for i, tok in enumerate(js.tokens):
            if tok.text not in ("const", "let", "var") or js.text(i + 1) != name:
                continue
            pos = i + 2
            if js.text(pos) == ":":
                line = tok.line
                while pos < len(js.tokens) and js.tokens[pos].line == line and js.text(pos) not in ("=", ";"):
                    pos += 1
            if js.words(pos, pos + 2) == ("=", "{"):
                return pos + 1
    return -1


def _proxy_prefixes(js: JSSource) -> tuple[set[str], list[Token]]:
    prefixes: set[str] = set()
    lit_tokens: list[Token] = []
    for i, token in enumerate(js.tokens):
        if token.text not in ("server", "preview") or js.words(i + 1, i + 3) != (":", "{"):
            continue
        props = js.properties(i + 2)
        proxy_span = props.get("proxy")
        if proxy_span is None:
            for start, end in js.parts(i + 2):
                if end == start + 1 and js.text(start) == "proxy":
                    proxy_span = (start, end)
                    break
        if proxy_span is None:
            continue
        proxy_open = _proxy_block_open(js, proxy_span)
        if proxy_open < 0 or proxy_open not in js.closes:
            continue
        proxy_end = js.closes[proxy_open]
        for j in range(proxy_open + 1, proxy_end):
            tok = js.tokens[j]
            if tok.literal(template=True) is not None:
                lit_tokens.append(tok)
        for start, end in js.parts(proxy_open):
            if start + 2 < end and js.text(start + 1) == ":":
                raw_key = js.tokens[start].literal() or js.text(start)
                if pref := _normalize_proxy_prefix(raw_key):
                    prefixes.add(pref)
    return prefixes, lit_tokens


class ViteAdapter:
    name = "vite"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        return any(Path(fp).name in _CONFIG_NAMES for fp in files.js_non_vendor_files + files.ts_files)

    def extract_facts(
        self,
        files: DiscoveredFiles,
        root: Path,
        cache: FileCache,
        config: ProjectConfig,
        *,
        route_literals: dict[str, LiteralPositions] | None = None,
    ) -> LayerFacts:
        facts = LayerFacts()
        if not self.detect(files, cache):
            return facts
        sources = {rel_path(fp, root): fp for fp in files.js_non_vendor_files + files.ts_files}
        modules: dict[str, NodeModule] = {}
        targets = set()
        for rel, fp in sources.items():
            if Path(fp).name not in _CONFIG_NAMES:
                continue
            src = cache.read_text(fp)
            has_hooks = "configureServer" in src or "configurePreviewServer" in src
            has_proxy = "proxy" in src
            if not has_hooks and not has_proxy:
                continue
            js = JSSource(src)
            if has_hooks and any(binding.module == "vite" for binding in js.bindings()):
                targets.update(_mounted_helpers(NodeModule(rel, js, sources)))
            if has_proxy:
                prefixes, lit_tokens = _proxy_prefixes(js)
                facts.proxy_prefixes.update(prefixes)
                if route_literals is not None and lit_tokens:
                    file_lits = route_literals.setdefault(rel, {})
                    for tok in lit_tokens:
                        file_lits.setdefault(tok.line, set()).add(tok.column)
        for rel, exported in sorted(targets):
            if rel not in modules:
                modules[rel] = NodeModule(rel, JSSource(cache.read_text(sources[rel])), sources)
            for token, method in _helper_routes(modules[rel], exported):
                path = token.literal() or ""
                facts.routes.append(RouteDef(
                    method, path, normalize_api_path(path), rel, token.line,
                    service=route_service_for(rel, config),
                ))
        return facts
