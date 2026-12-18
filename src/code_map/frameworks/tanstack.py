"""TanStack Start / Router file-route adapter."""
from __future__ import annotations

import re
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.constants import DEFAULT_API_PREFIXES, HTTP_VERBS
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path
from code_map.parsers.js_source import JSSource, LiteralPositions

_HTTP_VERBS = HTTP_VERBS
_FILE_ROUTE = re.compile(r"\bcreateFileRoute\s*\(")


def _matches_api_prefix(path: str, api_prefixes: tuple[str, ...]) -> bool:
    for pref in api_prefixes or DEFAULT_API_PREFIXES:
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
    if not handlers:
        return []
    if js.text(handlers[0]) != "{":
        return [("ANY", js.tokens[handlers[0]].line)]
    found: list[tuple[str, int]] = []
    for start, _end in js.parts(handlers[0]):
        if js.text(start) == "async":
            start += 1
        name = js.tokens[start].literal() or js.text(start)
        if name in _HTTP_VERBS and js.text(start + 1) in (":", "("):
            found.append((name, js.tokens[start].line))
    return found


def tanstack_file_routes(
    js: JSSource, rel: str, api_prefixes: tuple[str, ...], literals: LiteralPositions | None = None,
) -> list[RouteDef]:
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
        if literals is not None:
            literals.setdefault(literal.line, set()).add(literal.column)
        close = js.closes.get(opening, opening)
        options = js.call_opening(close + 1)
        option_args = js.parts(options) if options >= 0 else []
        if not option_args:
            continue
        norm = normalize_api_path(re.sub(r"(?<=/)\$[\w]+(?=/|$)", "{}", path))
        for verb, line in _handler_methods(js, option_args[0][0]):
            routes.append(RouteDef(method=verb, path=path, norm=norm, file=rel, line=line))
    return routes


class TanStackStartAdapter:
    """Extracts TanStack Start server handlers from createFileRoute."""

    name = "tanstack"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        for fp in files.ts_files + files.js_non_vendor_files:
            if _FILE_ROUTE.search(cache.read_text(fp)):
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
    ) -> LayerFacts:
        facts = LayerFacts()
        if not self.detect(files, cache):
            return facts
        for fp in files.ts_files + files.js_non_vendor_files:
            src = cache.read_text(fp)
            if not _FILE_ROUTE.search(src):
                continue
            rel = rel_path(fp, root)
            literals: LiteralPositions = {}
            facts.routes.extend(tanstack_file_routes(cache.read_js(fp), rel, config.api_prefixes, literals))
            if route_literals is not None and literals:
                by_line = route_literals.setdefault(rel, {})
                for line, columns in literals.items():
                    by_line.setdefault(line, set()).update(columns)
        return facts
