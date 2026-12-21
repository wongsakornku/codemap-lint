"""Parse HTML and web templates for outlines, DOM wiring, and API references."""
from __future__ import annotations

import json
import re
from collections import defaultdict
from collections.abc import Iterator
from html import unescape
from html.parser import HTMLParser
from pathlib import Path
from typing import Any

from code_map.core.cache import FileCache, atomic_write_text
from code_map.core.constants import DEFAULT_API_PREFIXES
from code_map.core.models import ApiCall, LayerFacts, Location, OutlineItem, ProjectConfig
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path
from code_map.parsers.go_lang import GoSource, is_go_identifier
from code_map.parsers.javascript import (
    DOM_REF_PATS,
    extract_api_calls_from_lines,
    extract_js_env_reads,
    iter_dom_defs,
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


_HTML_LOC_DICT_ATTRS = ("dom_defs", "dom_refs", "event_refs", "handler_defs", "js_defs", "env_reads")
_HTML_DEF_PATS = (
    re.compile(r"""window\.([a-zA-Z_][a-zA-Z0-9_]*)\s*="""),
    re.compile(r"""(?:async\s+)?function\s+([a-zA-Z_][a-zA-Z0-9_]*)\s*\("""),
)


def _has_io_error(cache: FileCache, fp: str) -> bool:
    return bool(cache.diagnostics) and any(d.code == "IO001" and d.file == fp for d in cache.diagnostics)


def _serialize_html_file_facts(facts: LayerFacts) -> list[Any]:
    return [
        [
            [
                c.raw, c.norm, c.method, c.line, c.via,
                c.is_relative, c.dynamic, c.host, c.origin_dynamic,
                c.wrapper, list(c.unresolved_arguments), c.confidence,
            ]
            for c in facts.api_calls
        ],
        [[ln, list(ids)] for (_, ln), ids in facts.dom_fallback_groups.items()],
        [[item["name"], item["line"]] for item in facts.template_includes],
        *({k: [loc.line for loc in v] for k, v in getattr(facts, attr).items()} for attr in _HTML_LOC_DICT_ATTRS),
    ]


def _deserialize_html_file_facts(rel: str, payload: Any) -> LayerFacts | None:
    if not isinstance(payload, list) or len(payload) != 3 + len(_HTML_LOC_DICT_ATTRS):
        return None
    raw_calls, raw_groups, raw_includes = payload[:3]
    if not (isinstance(raw_calls, list) and isinstance(raw_groups, list) and isinstance(raw_includes, list)):
        return None
    facts = LayerFacts()
    for row in raw_calls:
        if not (isinstance(row, list) and len(row) == 12):
            return None
        (
            raw_url, norm, method, ln, via, is_relative, dynamic,
            host, origin_dynamic, wrapper, unresolved_args, confidence,
        ) = row
        if not (
            isinstance(raw_url, str)
            and isinstance(norm, str)
            and (method is None or isinstance(method, str))
            and type(ln) is int and ln >= 1
            and isinstance(via, str)
            and type(is_relative) is bool
            and type(dynamic) is bool
            and isinstance(host, str)
            and type(origin_dynamic) is bool
            and isinstance(wrapper, str)
            and isinstance(unresolved_args, list)
            and all(isinstance(a, str) for a in unresolved_args)
            and isinstance(confidence, str)
        ):
            return None
        facts.api_calls.append(
            ApiCall(
                raw_url, norm, method, rel, ln, via, "",
                is_relative, dynamic, host, origin_dynamic, wrapper,
                tuple(unresolved_args), confidence,
            )
        )
    for row in raw_groups:
        if not (isinstance(row, list) and len(row) == 2):
            return None
        ln, ids = row
        if not (type(ln) is int and ln >= 1 and isinstance(ids, list) and all(isinstance(i, str) for i in ids)):
            return None
        facts.dom_fallback_groups[(rel, ln)] = tuple(ids)
    for row in raw_includes:
        if not (isinstance(row, list) and len(row) == 2):
            return None
        name, ln = row
        if not (isinstance(name, str) and type(ln) is int and ln >= 1):
            return None
        facts.template_includes.append({"name": name, "file": rel, "line": ln})
    for attr, raw_map in zip(_HTML_LOC_DICT_ATTRS, payload[3:], strict=True):
        if not isinstance(raw_map, dict):
            return None
        bucket: dict[str, list[Location]] = {}
        for k, raw_lines in raw_map.items():
            if not (
                isinstance(k, str)
                and isinstance(raw_lines, list)
                and all(type(ln) is int and ln >= 1 for ln in raw_lines)
            ):
                return None
            bucket[k] = [Location(rel, ln) for ln in raw_lines]
        setattr(facts, attr, bucket)
    return facts


def _extract_html_file_facts(
    fp: str,
    rel: str,
    cache: FileCache,
    config: ProjectConfig,
    *,
    need_full: bool,
    need_find_or_check: bool,
    collect_js_defs: bool,
) -> LayerFacts:
    facts = LayerFacts()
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
            for el_id in iter_dom_defs(line):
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
            for pat in _HTML_DEF_PATS:
                for fn in pat.findall(line):
                    facts.handler_defs.setdefault(fn, []).append(Location(rel, lineno))
        if collect_js_defs:
            name = js_def(line)
            if name:
                facts.js_defs.setdefault(name, []).append(Location(rel, lineno))
    return facts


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

    for fp in html_files:
        rel = rel_path(fp, root)
        entry = (
            cache.html_facts_entry(fp, rel, config.api_prefixes, collect_js_defs)
            if need_full and not _has_io_error(cache, fp)
            else None
        )
        file_facts: LayerFacts | None = None
        if entry is not None:
            entry_path, meta = entry
            try:
                stored_meta, payload = json.loads(entry_path.read_bytes())
                if stored_meta == meta:
                    file_facts = _deserialize_html_file_facts(rel, payload)
            except (OSError, ValueError, TypeError, RecursionError):
                pass
        if file_facts is None:
            file_facts = _extract_html_file_facts(
                fp,
                rel,
                cache,
                config,
                need_full=need_full,
                need_find_or_check=need_find_or_check,
                collect_js_defs=collect_js_defs,
            )
            if entry is not None and not _has_io_error(cache, fp):
                entry_path, meta = entry
                try:
                    atomic_write_text(
                        entry_path,
                        json.dumps([meta, _serialize_html_file_facts(file_facts)], separators=(",", ":")),
                        fsync=False,
                    )
                except OSError:
                    pass
        facts.merge(file_facts)
    return facts
