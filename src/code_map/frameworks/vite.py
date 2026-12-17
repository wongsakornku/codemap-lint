"""Recognize HTTP handlers attached to Vite's dev and preview Connect servers."""
from __future__ import annotations

from collections.abc import Iterator
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path, route_service_for
from code_map.frameworks.node_web import NodeModule
from code_map.parsers.js_source import JSSource, Token, is_identifier

_CONFIG_NAMES = {f"vite.config.{ext}" for ext in ("js", "ts", "mjs", "mts", "cjs", "cts")}
_HOOKS = {"configureServer", "configurePreviewServer"}
_METHODS = {"GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"}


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


class ViteAdapter:
    name = "vite"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        return any(Path(fp).name in _CONFIG_NAMES for fp in files.js_non_vendor_files + files.ts_files)

    def extract_facts(
        self, files: DiscoveredFiles, root: Path, cache: FileCache, config: ProjectConfig,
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
            if "configureServer" not in src and "configurePreviewServer" not in src:
                continue
            js = JSSource(src)
            if any(binding.module == "vite" for binding in js.bindings()):
                targets.update(_mounted_helpers(NodeModule(rel, js, sources)))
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
