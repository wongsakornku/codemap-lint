"""Spring Boot & WebFlux framework adapter (annotations + RouterFunctions / coRouter)."""
from __future__ import annotations

import re
from bisect import bisect_right
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path, route_service_for
from code_map.parsers.java_spring import (
    UnresolvedSpringPath,
    extract_spring_mapping_specs,
    index_kotlin_string_constants,
    iter_java_members,
    join_spring_paths,
    jvm_source_lines,
    kotlin_mapping_imports,
)

_WEBFLUX_ROUTER_HINT_TOKENS = (
    "RouterFunctions",
    "RouterFunction",
    "coRouter",
    "router {",
    "router{",
)
_SPRING_HINT_TOKENS = (
    "@RestController",
    "@Controller",
    "@RequestMapping",
    "@GetMapping",
    "@PostMapping",
    "@PutMapping",
    "@DeleteMapping",
    "@PatchMapping",
    *_WEBFLUX_ROUTER_HINT_TOKENS,
)
_MAPPING_RE = re.compile(r"@(?:Get|Post|Put|Delete|Patch|Request)Mapping\b")

_DSL_NEST_RE = re.compile(r'(?:"([^"\n]+)"|\bpath\(\s*"([^"]+)"\s*\))\s*\.nest\s*\{')
_JAVA_NEST_RE = re.compile(r'\bnest\s*\(\s*(?:RequestPredicates\.)?path\(\s*"([^"]+)"\s*\)')
_BUILDER_PATH_RE = re.compile(r'\.path\(\s*"([^"]+)"\s*,')
_WEBFLUX_VERB_RE = re.compile(
    r'(?<![A-Za-z0-9_])(GET|POST|PUT|DELETE|PATCH|HEAD|OPTIONS)\s*\(\s*"([^"]*)"(?:\s*[,)])'
)


_COMPOSED_RE = re.compile(
    r'\b(?:route|andRoute)\s*\(\s*(?:RequestPredicates\.)?method\s*\(\s*(?:HttpMethod\.)?'
    r'(GET|POST|PUT|DELETE|PATCH|HEAD|OPTIONS)\s*\)\s*\.and\s*\(\s*'
    r'(?:RequestPredicates\.)?path\s*\(\s*"([^"]*)"\s*\)\s*\)'
)
_HANDLER_RE = re.compile(r'\s*([\w.]*::\w+)\s*\)')
_ACCEPT = r'(?:RequestPredicates\.)?accept\s*\(\s*([\w.]+)\s*\)'
_ACCEPT_NEST_RE = re.compile(r'\b' + _ACCEPT + r'\s*\.nest\s*\{')
_ACCEPT_ARG_RE = re.compile(r'\s*' + _ACCEPT + r'\s*,')
_PREDICATE_TAIL = re.compile(r'\s*(?:\.and\(\s*' + _ACCEPT + r'\s*\)\s*)?,')


def extract_webflux_functional_routes(lines: list[str]) -> list[tuple[int, str, str, str, str]]:
    """Extract (lineno, VERB, full_path, handler, accept) from Java RouterFunctions and Kotlin coRouter/router DSL."""
    routes: list[tuple[int, str, str, str, str]] = []
    prefix_stack: list[tuple[str, int, str]] = []
    brace_depth = 0
    paren_depth = 0
    code_lines, bracket_lines = jvm_source_lines(lines)
    code = "\n".join(code_lines)
    brackets = "\n".join(bracket_lines)
    newlines = [m.start() for m in re.finditer("\n", code)]

    events: list[tuple[int, str, tuple[object, ...]]] = []
    for m in _ACCEPT_NEST_RE.finditer(code):
        events.append((m.start(), "accept", (m.end() - 1, m[1])))
    for m in _DSL_NEST_RE.finditer(code):
        events.append((m.start(), "open_brace", (m.end() - 1, m.group(1) or m.group(2))))
    for m in _JAVA_NEST_RE.finditer(code):
        events.append((m.start(), "open_paren", (code.find("(", m.start()), m.group(1))))
    for m in _BUILDER_PATH_RE.finditer(code):
        events.append((m.start(), "open_paren", (code.find("(", m.start()), m.group(1))))
    for pattern in (_WEBFLUX_VERB_RE, _COMPOSED_RE):
        for m in pattern.finditer(code):
            if brackets[m.start()].isspace():
                continue
            handler = accept = ""
            pos = m.end()
            if code[pos - 1] == ",":
                if predicate := _ACCEPT_ARG_RE.match(code, pos):
                    accept = predicate[1]
                    pos = predicate.end()
            elif tail := _PREDICATE_TAIL.match(code, pos):
                accept = tail[1] or ""
                pos = tail.end()
            elif pattern is _COMPOSED_RE:
                continue
            if ref := _HANDLER_RE.match(code, pos):
                handler = ref[1]
            events.append((m.start(), "verb", (m[1], m[2], handler, accept)))

    events.sort(key=lambda item: item[0])
    cur_pos = 0

    def _advance_to(target: int) -> None:
        nonlocal cur_pos, brace_depth, paren_depth
        while cur_pos < target:
            ch = brackets[cur_pos]
            if ch == "{":
                brace_depth += 1
            elif ch == "}":
                brace_depth = max(0, brace_depth - 1)
            elif ch == "(":
                paren_depth += 1
            elif ch == ")":
                paren_depth = max(0, paren_depth - 1)
            cur_pos += 1
            while prefix_stack:
                skind, close_depth, _ = prefix_stack[-1]
                cur = brace_depth if skind != "paren" else paren_depth
                if cur <= close_depth:
                    prefix_stack.pop()
                else:
                    break

    for sort_pos, ev_kind, payload in events:
        if ev_kind in ("open_brace", "accept"):
            open_pos, prefix = int(payload[0]), str(payload[1])
            _advance_to(open_pos)
            prefix_stack.append((ev_kind, brace_depth, prefix))
            _advance_to(open_pos + 1)
        elif ev_kind == "open_paren":
            open_pos, prefix = int(payload[0]), str(payload[1])
            _advance_to(open_pos)
            prefix_stack.append(("paren", paren_depth, prefix))
            _advance_to(open_pos + 1)
        else:
            _advance_to(sort_pos)
            verb, subpath = str(payload[0]), str(payload[1])
            prefix = ""
            accept = str(payload[3])
            for scope, _, seg in prefix_stack:
                if scope == "accept":
                    accept = accept or seg
                    continue
                prefix = join_spring_paths(prefix, seg) if prefix else seg
            full_path = join_spring_paths(prefix, subpath)
            lineno = bisect_right(newlines, sort_pos) + 1
            routes.append((lineno, verb, full_path, str(payload[2]), accept))

    return routes


class SpringBootAdapter:
    """Extracts Spring MVC / WebFlux HTTP routes from annotated controllers and functional routers."""

    name = "spring"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        for fp in files.java_files:
            txt = cache.read_text(fp)
            if any(tok in txt for tok in _SPRING_HINT_TOKENS):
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
        constants = index_kotlin_string_constants(files.java_files, cache)
        for fp in files.java_files:
            txt = cache.read_text(fp)
            has_mapping = bool(_MAPPING_RE.search(txt))
            has_functional = any(tok in txt for tok in _WEBFLUX_ROUTER_HINT_TOKENS)
            if not has_mapping and not has_functional:
                continue
            rel = rel_path(fp, root)
            svc = route_service_for(rel, config)
            lines = cache.read_lines(fp)
            if has_mapping:
                imports = kotlin_mapping_imports(lines, constants) if constants and fp.endswith(".kt") else None
                for _lineno, kind, name, cls_prefixes, _end, ann_entries in iter_java_members(
                    lines, include_end=False, mapping_imports=imports,
                ):
                    if kind != "method" or not ann_entries:
                        continue
                    for ann_lineno, ann_text in ann_entries:
                        specs = extract_spring_mapping_specs(ann_text)
                        if not specs:
                            continue
                        unresolved = list(dict.fromkeys(
                            path.expression for path in (*cls_prefixes, *(path for _, path in specs))
                            if isinstance(path, UnresolvedSpringPath)
                        ))
                        if unresolved:
                            facts.unresolved_routes.append({
                                "file": rel, "line": ann_lineno, "fn": name, "expressions": unresolved,
                            })
                        for verb, subpath in specs:
                            for prefix in cls_prefixes:
                                if not isinstance(prefix, str) or not isinstance(subpath, str):
                                    continue
                                full_path = join_spring_paths(prefix, subpath)
                                facts.routes.append(
                                    RouteDef(
                                        method=verb,
                                        path=full_path,
                                        norm=normalize_api_path(full_path),
                                        file=rel,
                                        line=ann_lineno,
                                        handler=name,
                                        service=svc,
                                    )
                                )
            if has_functional:
                routes = extract_webflux_functional_routes(lines)
                for order, (rlineno, verb, full_path, handler, accept) in enumerate(routes, 1):
                    facts.routes.append(
                        RouteDef(
                            method=verb,
                            path=full_path,
                            norm=normalize_api_path(full_path),
                            file=rel,
                            line=rlineno,
                            handler=handler,
                            accept=accept,
                            order=order,
                            service=svc,
                        )
                    )
        return facts
