"""Parse HTML and web templates for outlines, DOM wiring, and API references."""
from __future__ import annotations

import re
from collections import defaultdict
from collections.abc import Iterator
from html import unescape
from html.parser import HTMLParser
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.models import ApiCall, LayerFacts, Location, OutlineItem, ProjectConfig
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path
from code_map.parsers.go_lang import GoSource, is_go_identifier
from code_map.parsers.javascript import (
    DOM_DEF_PATS,
    DOM_REF_PATS,
    extract_api_calls_from_lines,
    extract_js_env_reads,
    js_block_end,
    js_def,
)
from code_map.parsers.vue_sfc import vue_script_lines

_HTML_LANDMARK_TAGS = frozenset({"section", "main", "header", "footer", "nav", "aside", "dialog", "template", "form"})
_HTML_LANDMARK_ID_RE = re.compile(
    r"(?:modal|dialog|tab|panel|grid|card|list|table|chart|log|header|footer|nav|sidebar|drawer|toolbar|stats|calendar|settings|history)",
    re.I,
)
_HTML_TAG_ID_RE = re.compile(r"""<([a-zA-Z][a-zA-Z0-9-]*)\b[^>]*\bid=["']([^"']+)["']""")
_JINJA_INC_RE = re.compile(r"""\{%-?\s*(include|extends|import|from)\s+["']([^"']+)["']""")
_GO_INCLUDE_RE = re.compile(r'\{\{-?\s*(template|block)\s+("(?:\\.|[^"\\])*"|\x60[^\x60]*\x60)')
_GO_COMMENT_RE = re.compile(r"\{\{-?\s*/\*[\s\S]*?\*/\s*-?\}\}")
HTML_EVENT_PAT = re.compile(r"""\bon(?:click|change|input|submit)=["']([a-zA-Z_][a-zA-Z0-9_]*)\(""")
_EVENT_KEYWORDS = frozenset({"if", "for", "while", "switch", "return", "typeof"})


def _go_template_includes(src: str) -> Iterator[tuple[str, str, int]]:
    if "{{" not in src or ("template" not in src and "block" not in src):
        return
    src = _GO_COMMENT_RE.sub(lambda match: re.sub(r"[^\n]", " ", match[0]), src)
    lineno, offset = 1, 0
    for match in _GO_INCLUDE_RE.finditer(src):
        lineno += src.count("\n", offset, match.start())
        offset = match.start()
        yield match[1], match[2][1:-1], lineno


def outline_html(lines: list[str], *, templ: bool = False) -> list[OutlineItem]:
    """Extract <style>/<script> blocks, Jinja2 includes/extends, landmark DOM ids, and inline JS defs."""
    items: list[OutlineItem] = []
    n = len(lines)
    i = 0
    while i < n:
        low = lines[i].lower()
        if "<style" in low:
            start = i + 1
            j = i
            while j < n and "</style>" not in lines[j].lower():
                j += 1
            end = min(j + 1, n)
            items.append(OutlineItem("style", "<style>", start, end))
            i = j + 1
            continue
        if "<script" in low and "</script>" not in low:
            start = i + 1
            j = i + 1
            while j < n and "</script>" not in lines[j].lower():
                j += 1
            end = min(j + 1, n)
            items.append(OutlineItem("script", "<script>", start, end))
            for k in range(i + 1, j):
                name = js_def(lines[k])
                if name:
                    bend = js_block_end(lines, k, max_idx=j)
                    items.append(OutlineItem("fn", name, k + 1, bend))
            i = j + 1
            continue
        for kind, target in _JINJA_INC_RE.findall(lines[i]):
            items.append(OutlineItem(kind, target, i + 1, i + 1))
        for tag, dom_id in _HTML_TAG_ID_RE.findall(lines[i]):
            if tag.lower() in _HTML_LANDMARK_TAGS or _HTML_LANDMARK_ID_RE.search(dom_id):
                items.append(OutlineItem("dom", f"#{dom_id}", i + 1, i + 1))
        i += 1
    src = "\n".join(lines)
    items.extend(OutlineItem(kind, target, line, line) for kind, target, line in _go_template_includes(src))
    if templ:
        go = GoSource(src)
        for i, token in enumerate(go.tokens):
            name = go.text(i + 1)
            if token.text != "templ" or go.text(i + 2) != "(" or not is_go_identifier(name):
                continue
            body = go.closes.get(i + 2, i + 2) + 1
            if go.text(body) == "{" and body in go.closes:
                items.append(OutlineItem("templ", name, token.line, go.tokens[go.closes[body]].line))
    items.sort(key=lambda item: item.start_line)
    return items


_INLINE_CALL_RE = re.compile(r"\b(?:fetch|api|EventSource)\s*\(")
_THYMELEAF_URL_RE = re.compile(r"""\bth:(action|href)\s*=\s*["']@\{([^"'\n]+)\}["']""", re.I)
_JSP_ACTION_RE = re.compile(r"""\baction\s*=\s*["'](?:\$\{pageContext\.request\.contextPath\})?([^"']+)["']""", re.I)
_FORM_METHOD_RE = re.compile(r"""\bmethod\s*=\s*["'](GET|POST|PUT|DELETE|PATCH)["']""", re.I)


_HTML_ATTR_RE = re.compile(r"""([^\s=/"'<>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?""")
_TEMPL_ATTR_RE = re.compile(
    r"""([^\s=/"'<>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|(\{(?:"(?:\\.|[^"\\])*"|[^{}"<>])*\})|([^\s>]+)))?"""
)
_GO_FORMAT = re.compile(r"%([%sdv])")


def _templ_request_path(value: str) -> str:
    go = GoSource(value)
    if go.words(0, 5) != ("{", "fmt", ".", "Sprintf", "(") or go.closes.get(4) != len(go.tokens) - 2:
        return ""
    args = go.parts(4)
    pattern = go.string(*args[0]) if args else None
    if not pattern:
        return ""
    verbs = _GO_FORMAT.findall(pattern)
    if "%" in _GO_FORMAT.sub("", pattern) or sum(verb != "%" for verb in verbs) != len(args) - 1:
        return ""
    return _GO_FORMAT.sub(lambda match: "%" if match[1] == "%" else "{}", pattern)


_HTMX_VERBS = {"hx-get": "GET", "hx-post": "POST", "hx-put": "PUT", "hx-patch": "PATCH", "hx-delete": "DELETE"}
_HTMX_ID = re.compile(r"#[A-Za-z][\w-]*")


class _HTMXParser(HTMLParser):
    def __init__(self, rel: str, facts: LayerFacts) -> None:
        super().__init__()
        self.rel = rel
        self.templ = rel.endswith(".templ")
        self.facts = facts
        self.request_spans: dict[int, list[tuple[int, int]]] = defaultdict(list)

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if not any(name.removeprefix("data-").startswith("hx-") for name, _ in attrs):
            return
        raw_tag = self.get_starttag_text()
        if not raw_tag:
            return
        tag_line, tag_column = self.getpos()
        lineno, offset = tag_line, 0
        matches = (_TEMPL_ATTR_RE if self.templ else _HTML_ATTR_RE).finditer(raw_tag, 1)
        next(matches, None)  # The opening tag name occupies the first token.
        for match in matches:
            lineno += raw_tag.count("\n", offset, match.start())
            offset = match.start()
            attr = match[1].lower().removeprefix("data-")
            value = next((part for part in match.groups()[1:] if part is not None), "")
            clean = unescape(value).strip()
            if attr == "hx-target" and _HTMX_ID.fullmatch(clean):
                self.facts.dom_refs.setdefault(clean[1:], []).append(Location(self.rel, lineno))
            elif attr in _HTMX_VERBS:
                column = match.start() - raw_tag.rfind("\n", 0, match.start()) - 1
                if lineno == tag_line:
                    column += tag_column
                for line_offset, part in enumerate(match[0].split("\n")):
                    self.request_spans[lineno + line_offset].append((column, column + len(part)))
                    column = 0
                if self.templ and clean.startswith("{") and not clean.startswith("{{"):
                    clean = _templ_request_path(clean)
                if not clean.startswith("/") or clean.startswith("//"):
                    continue
                self.facts.api_calls.append(ApiCall(
                    raw=clean,
                    norm=normalize_api_path(clean),
                    method=_HTMX_VERBS[attr],
                    file=self.rel,
                    line=lineno,
                    via=attr,
                ))


def _html_template_api_calls(
    lines: list[str],
    rel: str,
    api_prefixes: tuple[str, ...],
) -> list[ApiCall]:
    """Extract Thymeleaf th:action/th:href @{...} and JSP/HTML form action API calls."""
    out: list[ApiCall] = []
    prefixes = api_prefixes or ("/api/",)
    for lineno, line in enumerate(lines, 1):
        if "th:" not in line and "action=" not in line.lower():
            continue
        for attr_kind, raw_url in _THYMELEAF_URL_RE.findall(line):
            clean = re.sub(r"\([^)]*\)$", "", raw_url).strip()
            if not any(clean.startswith(p) for p in prefixes):
                continue
            mm = _FORM_METHOD_RE.search(line)
            if mm:
                method = mm.group(1).upper()
            elif attr_kind.lower() == "href":
                method = "GET"
            else:
                method = "POST"
            out.append(
                ApiCall(
                    raw=clean,
                    norm=normalize_api_path(clean),
                    method=method,
                    file=rel,
                    line=lineno,
                    via=f"th:{attr_kind.lower()}",
                )
            )
        if "th:action" not in line.lower():
            for raw_url in _JSP_ACTION_RE.findall(line):
                clean = raw_url.strip()
                if not any(clean.startswith(p) for p in prefixes):
                    continue
                mm = _FORM_METHOD_RE.search(line)
                method = mm.group(1).upper() if mm else "POST"
                out.append(
                    ApiCall(
                        raw=clean,
                        norm=normalize_api_path(clean),
                        method=method,
                        file=rel,
                        line=lineno,
                        via="action",
                    )
                )
    return out


def _html_script_lines(
    lines: list[str], request_spans: dict[int, list[tuple[int, int]]],
) -> list[str]:
    """Return a line-aligned list keeping <script> blocks and inline API call attributes."""
    out: list[str] = []
    in_script = False
    for lineno, line in enumerate(lines, 1):
        for start, end in request_spans.get(lineno, ()):
            line = line[:start] + " " * (end - start) + line[end:]
        low = line.lower()
        has_open = "<script" in low
        has_close = "</script>" in low
        if in_script or has_open:
            out.append(line)
            if has_open and not has_close:
                in_script = True
            elif has_close:
                in_script = False
        elif _INLINE_CALL_RE.search(line):
            out.append(line)
        else:
            out.append("")
    return out


def extract_html_facts(
    html_files: list[str],
    root: Path,
    cache: FileCache,
    config: ProjectConfig,
    *,
    mode: str = "check",
) -> LayerFacts:
    """Extract inline events, DOM ids/refs, API calls, Jinja2 includes, and inline JS defs."""
    facts = LayerFacts()
    need_full = mode == "check"
    need_find_or_check = mode in ("check", "find")
    collect_js_defs = bool(config.duplicate_helpers.js) and need_full
    def_pats = (
        [
            re.compile(r"""window\.([a-zA-Z_][a-zA-Z0-9_]*)\s*="""),
            re.compile(r"""(?:async\s+)?function\s+([a-zA-Z_][a-zA-Z0-9_]*)\s*\("""),
        ]
        if need_full
        else ()
    )

    for fp in html_files:
        rel = rel_path(fp, root)
        lines = cache.read_lines(fp)
        if need_find_or_check:
            src = cache.read_text(fp)
            request_spans: dict[int, list[tuple[int, int]]] = {}
            if "hx-" in src.lower():
                htmx = _HTMXParser(rel, facts)
                htmx.feed(src)
                htmx.close()
                request_spans = htmx.request_spans
            facts.template_includes.extend(
                {"name": target, "file": rel, "line": lineno}
                for _, target, lineno in _go_template_includes(src)
            )
            is_vue = rel.endswith(".vue")
            script_lines = vue_script_lines(src) if is_vue else _html_script_lines(lines, request_spans)
            if is_vue:
                for key, locs in extract_js_env_reads("\n".join(script_lines), rel).items():
                    facts.env_reads.setdefault(key, []).extend(locs)
            facts.api_calls.extend(
                extract_api_calls_from_lines(
                    script_lines,
                    rel,
                    fp,
                    cache,
                    config.api_prefixes,
                    is_js_file=is_vue,
                    include_enclosing_fn=False,
                )
            )
            facts.api_calls.extend(_html_template_api_calls(lines, rel, config.api_prefixes))
        for lineno, line in enumerate(lines, 1):
            if "id" in line:
                for pat in DOM_DEF_PATS:
                    for el_id in pat.findall(line):
                        facts.dom_defs.setdefault(el_id, []).append(Location(rel, lineno))
            if need_find_or_check:
                if "on" in line:
                    for fn in HTML_EVENT_PAT.findall(line):
                        if fn not in _EVENT_KEYWORDS:
                            facts.event_refs.setdefault(fn, []).append(Location(rel, lineno))
                if "getElementById" in line or "querySelector" in line:
                    for pat in DOM_REF_PATS:
                        for el_id in pat.findall(line):
                            facts.dom_refs.setdefault(el_id, []).append(Location(rel, lineno))
                if "{%" in line:
                    for _kind, target in _JINJA_INC_RE.findall(line):
                        facts.template_includes.append({"name": target, "file": rel, "line": lineno})
            if need_full and ("window." in line or "function" in line):
                for pat in def_pats:
                    for fn in pat.findall(line):
                        facts.handler_defs.setdefault(fn, []).append(Location(rel, lineno))
            if collect_js_defs:
                name = js_def(line)
                if name:
                    facts.js_defs.setdefault(name, []).append(Location(rel, lineno))
    return facts
