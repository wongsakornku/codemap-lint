"""TanStack Start / Router file-route adapter."""
from __future__ import annotations

from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path
from code_map.parsers.js_source import JSSource

_HTTP_VERBS = frozenset({"GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"})


def _matches_api_prefix(path: str, api_prefixes: tuple[str, ...]) -> bool:
    for pref in api_prefixes or ("/api/",):
        trimmed = pref.rstrip("/")
        if path == trimmed or path.startswith(trimmed + "/"):
            return True
    return False


def _handler_methods(js: JSSource, options_open: int) -> list[tuple[str, int]]:
    if js.text(options_open) != "{":
        return []
    server = js.properties(options_open).get("server")
    if not server or js.text(server[0]) != "{":
        return []
    handlers = js.properties(server[0]).get("handlers")
    if not handlers or js.text(handlers[0]) != "{":
        return []
    found: list[tuple[str, int]] = []
    for start, _end in js.parts(handlers[0]):
        name = js.tokens[start].literal() or js.text(start)
        if name in _HTTP_VERBS and js.text(start + 1) == ":":
            found.append((name, js.tokens[start].line))
    return found


def tanstack_file_routes(js: JSSource, rel: str, api_prefixes: tuple[str, ...]) -> list[RouteDef]:
    """Return API routes declared with createFileRoute('/api/...')."""
    routes: list[RouteDef] = []
    for index, token in enumerate(js.tokens):
        if token.text != "createFileRoute":
            continue
        opening = js.call_opening(index + 1)
        if opening < 0:
            continue
        args = js.parts(opening)
        literal = js.literal(args[0]) if args else None
        if literal is None:
            continue
        path = literal.literal() or ""
        if not path.startswith("/"):
            path = "/" + path
        if not _matches_api_prefix(path, api_prefixes):
            continue
        methods = [("ANY", token.line)]
        close = js.closes.get(opening, opening)
        options = js.call_opening(close + 1)
        if options >= 0:
            option_args = js.parts(options)
            if option_args:
                found = _handler_methods(js, option_args[0][0])
                if found:
                    methods = found
        norm = normalize_api_path(path)
        for verb, line in methods:
            routes.append(RouteDef(method=verb, path=path, norm=norm, file=rel, line=line))
    return routes


class TanStackStartAdapter:
    """Extracts TanStack Start server handlers from createFileRoute."""

    name = "tanstack"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        for fp in files.ts_files + files.js_non_vendor_files:
            if "createFileRoute(" in cache.read_text(fp):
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
        for fp in files.ts_files + files.js_non_vendor_files:
            src = cache.read_text(fp)
            if "createFileRoute(" not in src:
                continue
            rel = rel_path(fp, root)
            facts.routes.extend(tanstack_file_routes(cache.read_js(fp), rel, config.api_prefixes))
        return facts
