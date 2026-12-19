"""Next.js App and Pages Router framework adapter."""
from __future__ import annotations

import re
from collections.abc import Iterator
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.constants import DEFAULT_API_PREFIXES, HTTP_VERBS
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path
from code_map.parsers.js_source import JSSource, is_identifier

PAGES_API_RE = re.compile(r"(?:^|/)pages/(api/.+)(?<!\.d)\.(?:tsx?|jsx?|mjs)$")
NEXT_ROUTE_FILE_RE = re.compile(r"(?:^|/)app/(?:(.+)/)?route\.(?:ts|tsx|js|mjs)$")
_HTTP_VERBS = HTTP_VERBS
_ROUTE_GROUP_RE = re.compile(r"^\([^)]+\)$")


def nextjs_route_path(rel: str, api_prefixes: tuple[str, ...] = DEFAULT_API_PREFIXES) -> str | None:
    """Convert a Next.js file path into an API URL path, or None if not an API route."""
    norm_rel = rel.replace("\\", "/")
    m = NEXT_ROUTE_FILE_RE.search(norm_rel)
    if pages := PAGES_API_RE.search(norm_rel):
        raw_sub = pages.group(1).removesuffix("/index")
    elif m:
        raw_sub = m.group(1) or ""
    else:
        return None
    segs = [s for s in raw_sub.split("/") if s and not _ROUTE_GROUP_RE.match(s)]
    url_path = "/" + "/".join(segs) if segs else "/"
    for pref in api_prefixes or DEFAULT_API_PREFIXES:
        trimmed = pref.rstrip("/")
        if url_path == trimmed or url_path.startswith(trimmed + "/"):
            return url_path
    return None


def _value_exports(js: JSSource) -> Iterator[tuple[str, int]]:
    for i, token in enumerate(js.tokens):
        if token.text != "export":
            continue
        start = i + 1
        kind = js.text(start)
        if kind == "default":
            yield kind, token.line
        elif kind == "{":
            for first, end in js.parts(start):
                names = js.words(first, end)
                if len(names) == 1 or (len(names) == 3 and names[1] == "as"):
                    if is_identifier(names[-1]):
                        yield names[-1], js.tokens[first].line
        else:
            start += kind == "async"
            if js.text(start) in ("function", "const", "let", "var"):
                name = js.text(start + 1)
                if is_identifier(name):
                    yield name, token.line


def _pages_methods(js: JSSource) -> dict[str, int]:
    export_line = next((line for name, line in _value_exports(js) if name == "default"), 0)
    if not export_line:
        return {}
    condition_end = -1
    methods: dict[str, int] = {}
    for i, token in enumerate(js.tokens):
        if token.text == "if" and js.text(i + 1) == "(":
            condition_end = js.closes.get(i + 1, -1)
        if token.text not in ("req", "request") or js.words(i + 1, i + 3) != (".", "method"):
            continue
        op = js.words(i + 3, i + 5)
        if op in (("=", "="), ("!", "=")):
            value = i + 5 + (js.text(i + 5) == "=")
            if value >= condition_end:
                continue
            body = condition_end + 1
            braced = js.text(body) == "{"
            body += braced
            returns = js.text(body) == "return"
            response = body + returns
            sets_status = js.text(response) in ("res", "response") and js.words(response + 1, response + 4) == (".", "status", "(")
            rejects = sets_status and js.words(response + 4, response + 8) == ("4", "0", "5", ")")
            if op[0] == "!":
                # shortcut: infer direct 405 returns; extend when another rejection form can be resolved.
                if not (js.words(i - 2, i) == ("if", "(") and value + 1 == condition_end and returns and rejects):
                    continue
            elif rejects or not (braced or returns or sets_status):
                continue
            verb = js.literal((value, value + 1))
            if verb and (name := verb.literal()) in _HTTP_VERBS:
                methods.setdefault(name, token.line)
        elif js.words(i - 2, i) == ("switch", "(") and js.text(i + 4) == "{":
            j = i + 5
            while j < js.closes.get(i + 4, i):
                if js.text(j) == "case" and (verb := js.literal((j + 1, j + 2))):
                    if (name := verb.literal()) in _HTTP_VERBS:
                        methods.setdefault(name, js.tokens[j].line)
                j = js.closes.get(j, j) + 1
    return methods or {"ANY": export_line}


class NextJSAdapter:
    """Extracts App and Pages Router API handlers."""

    name = "nextjs"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        for fp in files.ts_files + files.js_non_vendor_files:
            path = fp.replace("\\", "/")
            if NEXT_ROUTE_FILE_RE.search(path) or PAGES_API_RE.search(path):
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
            rel = rel_path(fp, root)
            url_path = nextjs_route_path(rel, config.api_prefixes)
            if not url_path:
                continue
            norm = normalize_api_path(url_path)
            js = cache.read_js(fp)
            is_pages = bool(PAGES_API_RE.search(rel))
            if is_pages:
                methods = _pages_methods(js).items()
            else:
                methods = ((name, line) for name, line in _value_exports(js) if name in _HTTP_VERBS)
            for method, line in methods:
                if is_pages:
                    facts.routes.append(RouteDef(method=method, path=url_path, norm=norm, file=rel, line=line))
                else:
                    facts.routes.append(
                        RouteDef(
                            method=method,
                            path=url_path,
                            norm=norm,
                            file=rel,
                            line=line,
                            handler=method,
                            handler_line=line,
                        )
                    )
        return facts
