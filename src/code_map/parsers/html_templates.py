"""Parse HTML and web templates for outlines, DOM wiring, and API references."""
from __future__ import annotations

import re
from collections import defaultdict
from collections.abc import Iterator
from html import unescape
from html.parser import HTMLParser
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.constants import DEFAULT_API_PREFIXES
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
_JSP_CONTEXT = "${pageContext.request.contextPath}"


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


class _HTMLRequestParser(HTMLParser):
    def __init__(self, rel: str, facts: LayerFacts, api_prefixes: tuple[str, ...]) -> None:
        super().__init__()
        self.rel = rel
        self.templ = rel.endswith(".templ")
        self.facts = facts
        self.api_prefixes = api_prefixes or DEFAULT_API_PREFIXES
        self.inline_scripts: dict[int, list[str]] = defaultdict(list)
        self.in_script = False

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag == "script":
            attributes = dict(attrs)
            kind = (attributes.get("type") or "").split(";", 1)[0].strip().lower()
            self.in_script = "src" not in attributes and kind in (
                "", "module", "text/javascript", "application/javascript", "text/ecmascript", "application/ecmascript",
            )
        if any(name in ("action", "th:action", "th:href") for name, _ in attrs):
            self._form_and_link_requests(tag, dict(attrs))
        if not any(
            name.removeprefix("data-").startswith("hx-")
            or (name.startswith("on") and value and _INLINE_CALL_RE.search(value))
            for name, value in attrs
        ):
            return
        raw_tag = self.get_starttag_text()
        if not raw_tag:
            return
        tag_line, _ = self.getpos()
        lineno, offset = tag_line, 0
        matches = (_TEMPL_ATTR_RE if self.templ else _HTML_ATTR_RE).finditer(raw_tag, 1)
        next(matches, None)  # The opening tag name occupies the first token.
        for match in matches:
            lineno += raw_tag.count("\n", offset, match.start())
            offset = match.start()
            attr = match[1].lower().removeprefix("data-")
            value = next((part for part in match.groups()[1:] if part is not None), "")
            clean = unescape(value).strip()
            if match[1].lower().startswith("on") and _INLINE_CALL_RE.search(clean):
                value_start = next(match.start(i) for i in range(2, len(match.groups()) + 1) if match[i] is not None)
                first_line = lineno + raw_tag.count("\n", match.start(), value_start)
                self._add_script(unescape(value), first_line)
            elif attr == "hx-target" and _HTMX_ID.fullmatch(clean):
                self.facts.dom_refs.setdefault(clean[1:], []).append(Location(self.rel, lineno))
            elif attr in _HTMX_VERBS:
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

    def handle_data(self, data: str) -> None:
        if self.in_script:
            self._add_script(data, self.getpos()[0])

    def handle_endtag(self, tag: str) -> None:
        if tag == "script":
            self.in_script = False

    def _add_script(self, content: str, first_line: int) -> None:
        for line, part in enumerate(content.split("\n"), first_line):
            if part:
                self.inline_scripts[line].append(part)

    def _form_and_link_requests(self, tag: str, attrs: dict[str, str | None]) -> None:
        method = (attrs.get("th:method") or attrs.get("method") or "").strip().upper()
        for name in ("th:href", "th:action", "action"):
            value = (attrs.get(name) or "").strip()
            if name == "action":
                if "th:action" in attrs or tag.rsplit(":", 1)[-1] != "form":
                    continue
                path = value.removeprefix(_JSP_CONTEXT)
            elif value.startswith("@{") and value.endswith("}"):
                path = re.sub(r"\([^)]*\)$", "", value[2:-1]).strip()
            else:
                continue
            if not any(path.startswith(prefix) for prefix in self.api_prefixes):
                continue
            if name != "th:href" and method == "DIALOG":
                continue
            verb = "GET"
            if name != "th:href" and method in ("GET", "POST", "PUT", "DELETE", "PATCH"):
                verb = method
            self.facts.api_calls.append(ApiCall(
                raw=path, norm=normalize_api_path(path), method=verb,
                file=self.rel, line=self.getpos()[0], via=name,
            ))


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
            lower = src.lower()
            requests = _HTMLRequestParser(rel, facts, config.api_prefixes)
            if any(hint in lower for hint in ("hx-", "action", "th:href", "<script")) or _INLINE_CALL_RE.search(src):
                requests.feed(src)
                requests.close()
            facts.template_includes.extend(
                {"name": target, "file": rel, "line": lineno}
                for _, target, lineno in _go_template_includes(src)
            )
            is_vue = rel.endswith(".vue")
            script_lines = (
                vue_script_lines(src) if is_vue else [
                    "; ".join(requests.inline_scripts.get(lineno, ())) for lineno in range(1, len(lines) + 1)
                ]
            )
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
                if "getElementById" in line or "querySelector" in line or "$(" in line or "jQuery(" in line:
                    line_dom_ids: list[str] = []
                    for pat in DOM_REF_PATS:
                        for el_id in pat.findall(line):
                            facts.dom_refs.setdefault(el_id, []).append(Location(rel, lineno))
                            line_dom_ids.append(el_id)
                    if len(set(line_dom_ids)) >= 2 and ("||" in line or "??" in line):
                        facts.dom_fallback_groups[(rel, lineno)] = tuple(dict.fromkeys(line_dom_ids))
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
