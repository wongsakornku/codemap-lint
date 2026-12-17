"""Spring Boot & WebFlux framework adapter (annotations + RouterFunctions / coRouter)."""
from __future__ import annotations

from pathlib import Path
import re

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path
from code_map.parsers.java_spring import (
    extract_spring_mapping_specs,
    iter_java_members,
    join_spring_paths,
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

_DSL_NEST_RE = re.compile(r'(?:"([^"]+)"|\bpath\(\s*"([^"]+)"\s*\))\s*\.nest\s*\{')
_JAVA_NEST_RE = re.compile(r'\bnest\s*\(\s*(?:RequestPredicates\.)?path\(\s*"([^"]+)"\s*\)')
_BUILDER_PATH_RE = re.compile(r'\.path\(\s*"([^"]+)"\s*,')
_WEBFLUX_VERB_RE = re.compile(
    r'(?<![A-Za-z0-9_])(GET|POST|PUT|DELETE|PATCH|HEAD|OPTIONS)\s*\(\s*"([^"]*)"(?:\s*[,)])'
)


def _mask_comments_and_strings(line: str, in_block_comment: bool) -> tuple[str, str, bool]:
    """Return length-preserving (code_line_no_comments, bracket_line_no_str_or_comments, in_block)."""
    n = len(line)
    code_chars: list[str] = []
    bracket_chars: list[str] = []
    in_sq = False
    in_dq = False
    i = 0
    while i < n:
        ch = line[i]
        if in_block_comment:
            if ch == "*" and i + 1 < n and line[i + 1] == "/":
                code_chars.extend((" ", " "))
                bracket_chars.extend((" ", " "))
                in_block_comment = False
                i += 2
                continue
            code_chars.append(" ")
            bracket_chars.append(" ")
            i += 1
            continue
        if in_dq or in_sq:
            if ch == "\\" and i + 1 < n:
                code_chars.extend((ch, line[i + 1]))
                bracket_chars.extend((" ", " "))
                i += 2
                continue
            code_chars.append(ch)
            bracket_chars.append(" ")
            if (in_dq and ch == '"') or (in_sq and ch == "'"):
                in_dq = False
                in_sq = False
            i += 1
            continue
        if ch == "/" and i + 1 < n:
            nxt = line[i + 1]
            if nxt == "*":
                code_chars.extend((" ", " "))
                bracket_chars.extend((" ", " "))
                in_block_comment = True
                i += 2
                continue
            if nxt == "/":
                rest = n - i
                code_chars.extend(" " * rest)
                bracket_chars.extend(" " * rest)
                break
        if ch == '"':
            in_dq = True
            code_chars.append(ch)
            bracket_chars.append(" ")
        elif ch == "'":
            in_sq = True
            code_chars.append(ch)
            bracket_chars.append(" ")
        else:
            code_chars.append(ch)
            bracket_chars.append(ch)
        i += 1
    return "".join(code_chars), "".join(bracket_chars), in_block_comment


def extract_webflux_functional_routes(lines: list[str]) -> list[tuple[int, str, str]]:
    """Extract (lineno, VERB, full_path) from Java RouterFunctions and Kotlin coRouter/router DSL."""
    routes: list[tuple[int, str, str]] = []
    prefix_stack: list[tuple[str, int, str]] = []
    brace_depth = 0
    paren_depth = 0
    in_block_comment = False

    for lineno, raw in enumerate(lines, 1):
        code_line, bracket_line, in_block_comment = _mask_comments_and_strings(raw, in_block_comment)
        if not code_line.strip():
            continue

        events: list[tuple[int, str, tuple[object, ...]]] = []
        for m in _DSL_NEST_RE.finditer(code_line):
            events.append((m.start(), "open_brace", (m.end() - 1, m.group(1) or m.group(2))))
        for m in _JAVA_NEST_RE.finditer(code_line):
            events.append((m.start(), "open_paren", (code_line.find("(", m.start()), m.group(1))))
        for m in _BUILDER_PATH_RE.finditer(code_line):
            events.append((m.start(), "open_paren", (code_line.find("(", m.start()), m.group(1))))
        for m in _WEBFLUX_VERB_RE.finditer(code_line):
            events.append((m.start(), "verb", (m.group(1), m.group(2))))

        events.sort(key=lambda item: item[0])
        cur_pos = 0

        def _advance_to(target: int) -> None:
            nonlocal cur_pos, brace_depth, paren_depth
            while cur_pos < target:
                ch = bracket_line[cur_pos]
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
                    cur = brace_depth if skind == "brace" else paren_depth
                    if cur <= close_depth:
                        prefix_stack.pop()
                    else:
                        break

        for sort_pos, ev_kind, payload in events:
            if ev_kind == "open_brace":
                open_pos, prefix = int(payload[0]), str(payload[1])
                _advance_to(open_pos)
                prefix_stack.append(("brace", brace_depth, prefix))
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
                for _, _, seg in prefix_stack:
                    prefix = join_spring_paths(prefix, seg) if prefix else seg
                full_path = join_spring_paths(prefix, subpath) if prefix else join_spring_paths("", subpath)
                routes.append((lineno, verb, full_path))

        _advance_to(len(bracket_line))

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
        for fp in files.java_files:
            txt = cache.read_text(fp)
            has_mapping = bool(_MAPPING_RE.search(txt))
            has_functional = any(tok in txt for tok in _WEBFLUX_ROUTER_HINT_TOKENS)
            if not has_mapping and not has_functional:
                continue
            rel = rel_path(fp, root)
            lines = cache.read_lines(fp)
            if has_mapping:
                for _lineno, kind, _name, cls_prefix, _end, ann_entries in iter_java_members(lines):
                    if kind != "method" or not ann_entries:
                        continue
                    for ann_lineno, ann_text in ann_entries:
                        for verb, subpath in extract_spring_mapping_specs(ann_text):
                            full_path = join_spring_paths(cls_prefix, subpath)
                            facts.routes.append(
                                RouteDef(
                                    method=verb,
                                    path=full_path,
                                    norm=normalize_api_path(full_path),
                                    file=rel,
                                    line=ann_lineno,
                                )
                            )
            if has_functional:
                for rlineno, verb, full_path in extract_webflux_functional_routes(lines):
                    facts.routes.append(
                        RouteDef(
                            method=verb,
                            path=full_path,
                            norm=normalize_api_path(full_path),
                            file=rel,
                            line=rlineno,
                        )
                    )
        return facts
