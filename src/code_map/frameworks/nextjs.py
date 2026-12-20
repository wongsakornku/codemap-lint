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
from code_map.parsers.js_source import JSSource, LiteralPositions, Token, is_identifier

PAGES_API_RE = re.compile(r"(?:^|/)pages/(api/.+)(?<!\.d)\.(?:tsx?|jsx?|mjs)$")
NEXT_ROUTE_FILE_RE = re.compile(r"(?:^|/)app/(?:(.+)/)?route\.(?:ts|tsx|js|mjs)$")
_HTTP_VERBS = HTTP_VERBS
_ROUTE_GROUP_RE = re.compile(r"^\([^)]+\)$")
_CONFIG_NAMES = {f"next.config.{ext}" for ext in ("js", "mjs", "ts", "cjs", "mts", "cts")}


def _rewrite_body(js: JSSource, start: int) -> int | None:
    property_value = js.text(start) == ":"
    if property_value:
        start += 1
        start += js.text(start) == "async"
    function_style = not property_value or js.text(start) == "function"
    start += js.text(start) == "function"
    if js.text(start) != "(":
        return None
    if (close := js.closes.get(start)) is None:
        return None
    index = close + 1
    typed = js.text(index) == ":"
    angle_depth = 0
    while index < len(js.tokens):
        word = js.text(index)
        if angle_depth == 0:
            if not function_style and word == "=>":
                opening = index + 1
                return opening if js.text(opening) in ("{", "[", "(") else None
            if function_style and word == "{":
                if not typed or js.text(js.closes.get(index, index) + 1) not in ("[", "|", "&", "{"):
                    return index
            if word in (";", ",", "}"):
                break
        angle_depth += (word == "<") - (word == ">" and angle_depth > 0)
        index = js.closes.get(index, index) + 1
    return None


def _rewrites(js: JSSource) -> Iterator[tuple[Token, Token]]:
    for i, token in enumerate(js.tokens):
        if token.text != "rewrites" or js.text(i - 1) == ".":
            continue
        if (body := _rewrite_body(js, i + 1)) is None:
            continue
        for index in range(body, js.closes.get(body, body)):
            props = js.properties(index)
            if "source" not in props or "destination" not in props:
                continue
            source = js.literal(props["source"])
            destination = js.literal(props["destination"], template=True)
            if source and destination:
                yield source, destination


def _rewrite_prefix(path: str) -> str:
    segments = []
    path = path.strip()
    if path.startswith("/"):
        for segment in path.split("/"):
            if any(char in segment for char in ":*(["):
                break
            if segment:
                segments.append(segment)
    return "/" + "/".join(segments) if segments else ""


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
            if Path(path).name in _CONFIG_NAMES or NEXT_ROUTE_FILE_RE.search(path) or PAGES_API_RE.search(path):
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
            rel = rel_path(fp, root)
            if Path(rel).name in _CONFIG_NAMES and "rewrites" in cache.read_text(fp):
                for source, destination in _rewrites(cache.read_js(fp)):
                    if prefix := _rewrite_prefix(source.literal() or ""):
                        facts.proxy_prefixes.add(prefix)
                    if route_literals is not None:
                        literals = route_literals.setdefault(rel, {})
                        for token in (source, destination):
                            literals.setdefault(token.line, set()).add(token.column)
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
