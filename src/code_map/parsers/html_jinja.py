"""HTML and Jinja2 template parser: --outline, DOM ids, inline events, includes, and inline JS."""
from __future__ import annotations

from pathlib import Path
import re

from code_map.core.cache import FileCache
from code_map.core.models import ApiCall, LayerFacts, Location, OutlineItem, ProjectConfig
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path
from code_map.parsers.js_vanilla import (
    DOM_DEF_PATS,
    DOM_REF_PATS,
    extract_api_calls_from_lines,
    js_block_end,
    js_def,
)

_HTML_LANDMARK_TAGS = frozenset({"section", "main", "header", "footer", "nav", "aside", "dialog", "template", "form"})
_HTML_LANDMARK_ID_RE = re.compile(
    r"(?:modal|dialog|tab|panel|grid|card|list|table|chart|log|header|footer|nav|sidebar|drawer|toolbar|stats|calendar|settings|history)",
    re.I,
)
_HTML_TAG_ID_RE = re.compile(r"""<([a-zA-Z][a-zA-Z0-9-]*)\b[^>]*\bid=["']([^"']+)["']""")
_JINJA_INC_RE = re.compile(r"""\{%-?\s*(include|extends|import|from)\s+["']([^"']+)["']""")
HTML_EVENT_PAT = re.compile(r"""\bon(?:click|change|input|submit)=["']([a-zA-Z_][a-zA-Z0-9_]*)\(""")
_EVENT_KEYWORDS = frozenset({"if", "for", "while", "switch", "return", "typeof"})


def outline_html(lines: list[str]) -> list[OutlineItem]:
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
    return items


_INLINE_CALL_RE = re.compile(r"\b(?:fetch|api|EventSource)\s*\(")
_THYMELEAF_URL_RE = re.compile(r"""\bth:(action|href)\s*=\s*["']@\{([^"'\n]+)\}["']""", re.I)
_JSP_ACTION_RE = re.compile(r"""\baction\s*=\s*["'](?:\$\{pageContext\.request\.contextPath\})?([^"']+)["']""", re.I)
_FORM_METHOD_RE = re.compile(r"""\bmethod\s*=\s*["'](GET|POST|PUT|DELETE|PATCH)["']""", re.I)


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


def _html_script_lines(lines: list[str]) -> list[str]:
    """Return a line-aligned list keeping <script> blocks and inline API call attributes."""
    out: list[str] = []
    in_script = False
    for line in lines:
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
            facts.api_calls.extend(
                extract_api_calls_from_lines(
                    _html_script_lines(lines),
                    rel,
                    fp,
                    cache,
                    config.api_prefixes,
                    is_js_file=False,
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
