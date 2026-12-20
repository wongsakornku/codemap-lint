"""Parse TypeScript and JSX for outlines, API calls, and environment reads."""
from __future__ import annotations

import re
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.constants import HTTP_VERBS
from code_map.core.models import LayerFacts, Location, OutlineItem, ProjectConfig
from code_map.discovery import rel_path
from code_map.parsers.javascript import (
    _JS_LINE_STR_PAT,
    _JS_SKIP_PREFIXES,
    DOM_REF_PATS,
    JS_CONTROL_KEYWORDS,
    AxiosClients,
    ImportedHttpWrappers,
    _is_class_or_obj_header,
    extract_api_calls_from_lines,
    extract_js_env_reads,
    has_js_api_signal,
    iter_dom_defs,
    js_block_end,
    js_def,
    strip_js_comments,
)
from code_map.parsers.js_source import LiteralPositions

_HTTP_VERBS = HTTP_VERBS

_TS_FN_PAT = re.compile(
    r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)\s*(?:<[^>]*>)?\s*\("
)
_TS_CONST_FN_PAT = re.compile(
    r"^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)"
    r"(?:\s*:\s*[^=]+)?\s*=\s*(?:[\w$]+\s*\(\s*)?(?:async\s+)?(?:function\b|(?:<[^>]*>\s*)?\([^)]*\)\s*(?::\s*[^=]+)?=>|[A-Za-z_$][\w$]*\s*=>)"
)
_TS_CONST_HEAD_PAT = re.compile(
    r"^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)"
    r"(?:\s*:\s*[^=]+)?\s*=\s*(?:async\s+)?(?:<[^>]*>\s*)?\("
)
_TS_CLASS_PAT = re.compile(r"^\s*(?:export\s+)?(?:default\s+)?(?:abstract\s+)?class\s+([A-Za-z_$][\w$]*)\b")
_TS_IFACE_PAT = re.compile(r"^\s*(?:export\s+)?interface\s+([A-Za-z_$][\w$]*)\b")
_TS_TYPE_PAT = re.compile(r"^\s*(?:export\s+)?type\s+([A-Za-z_$][\w$]*)\s*(?:<[^>]*>)?\s*=")
_TS_CONST_PAT = re.compile(r"^\s*(?:export\s+)?const\s+([A-Z][A-Z0-9_]{1,})\b(?:\s*:\s*[^=]+)?\s*=")
_TS_METHOD_PAT = re.compile(
    r"^\s*(?:(?:public|private|protected|static|readonly|override|abstract|async)\s+)*"
    r"(?:(?:get|set)\s+)?([A-Za-z_$][\w$]*)\s*(?:<[^>{};]*>)?\s*\([^;{}]*\)\s*(?::\s*[^{;=]+)?\s*\{"
)


def ts_method_def(line: str) -> str:
    """Return a TypeScript class method name on ``line``, or ''."""
    s = line.lstrip()
    if not s or not (s[0].isalpha() or s[0] in "_$"):
        return ""
    if s.startswith(_JS_SKIP_PREFIXES) or "{" not in s:
        return ""
    m = _TS_METHOD_PAT.match(line)
    if m and m.group(1) not in JS_CONTROL_KEYWORDS:
        return m.group(1)
    return ""


def ts_def(line: str) -> str:
    """Return the defined TypeScript/React symbol name on a single line, or ''."""
    s = line.lstrip()
    if not s or not (s[0].isalpha() or s[0] in "_$"):
        return ""
    for pat in (_TS_FN_PAT, _TS_CONST_FN_PAT, _TS_CLASS_PAT, _TS_IFACE_PAT, _TS_TYPE_PAT):
        m = pat.match(line)
        if m:
            return m.group(1)
    return ts_method_def(line)


def _paren_expr_end(lines: list[str], start_idx: int, col_after_arrow: int) -> int:
    depth = 0
    seen_open = False
    for idx in range(start_idx, len(lines)):
        segment = lines[idx][col_after_arrow:] if idx == start_idx else lines[idx]
        for ch in segment:
            if ch == "(":
                depth += 1
                seen_open = True
            elif ch == ")":
                depth -= 1
                if seen_open and depth <= 0:
                    return idx + 1
    return start_idx + 1


def match_multiline_ts_arrow(lines: list[str], start_idx: int) -> tuple[str, int] | None:
    """Match a multi-line arrow function/component declaration starting at start_idx."""
    m = _TS_CONST_HEAD_PAT.match(lines[start_idx])
    if not m:
        return None
    depth = 0
    end_param_idx = -1
    close_col = -1
    max_j = min(len(lines), start_idx + 15)
    for j in range(start_idx, max_j):
        seg = lines[j][m.end() - 1 :] if j == start_idx else lines[j]
        offset = m.end() - 1 if j == start_idx else 0
        for col, ch in enumerate(seg):
            if ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
                if depth == 0:
                    end_param_idx = j
                    close_col = offset + col
                    break
        if end_param_idx >= 0:
            break
    if end_param_idx < 0:
        return None
    after = lines[end_param_idx][close_col + 1 :]
    if "=>" in after:
        arrow_idx = end_param_idx
        arrow_pos = close_col + 1 + after.find("=>")
    elif end_param_idx + 1 < len(lines) and "=>" in lines[end_param_idx + 1]:
        # Guard against next-line code unrelated to return type
        if lines[end_param_idx + 1].lstrip().startswith(("=>", ":")):
            arrow_idx = end_param_idx + 1
            arrow_pos = lines[arrow_idx].find("=>")
        else:
            return None
    else:
        return None
    post_arrow = lines[arrow_idx][arrow_pos + 2 :].lstrip()
    if post_arrow.startswith("("):
        end_line = _paren_expr_end(lines, arrow_idx, arrow_pos + 2)
    else:
        end_line = js_block_end(lines, arrow_idx)
    return m.group(1), end_line


def _classify_ts_callable(name: str) -> str:
    if name.startswith("use") and len(name) > 3 and name[3].isupper():
        return "hook"
    if name[0].isupper() and any(c.islower() for c in name):
        return "component"
    return "fn"


def _ts_callable_end(lines: list[str], start_idx: int) -> int:
    """Return 1-based end line for TS functions, arrow blocks `=> {`, or JSX arrow `=> (`."""
    line = lines[start_idx]
    arrow_idx = line.find("=>")
    if arrow_idx >= 0 and line[arrow_idx + 2 :].lstrip().startswith("("):
        depth = 0
        seen_open = False
        for idx in range(start_idx, len(lines)):
            segment = lines[idx][arrow_idx + 2 :] if idx == start_idx else lines[idx]
            for ch in segment:
                if ch == "(":
                    depth += 1
                    seen_open = True
                elif ch == ")":
                    depth -= 1
                    if seen_open and depth <= 0:
                        return idx + 1
        return start_idx + 1
    return js_block_end(lines, start_idx)
def _ts_type_or_block_end(lines: list[str], start_idx: int) -> int:
    """Return 1-based end line for TS declarations that may end with `;` or `{...}`."""
    if "{" in lines[start_idx]:
        return js_block_end(lines, start_idx)
    if ";" in lines[start_idx]:
        return start_idx + 1
    for idx in range(start_idx + 1, min(len(lines), start_idx + 40)):
        if "{" in lines[idx]:
            return js_block_end(lines, start_idx)
        if ";" in lines[idx]:
            return idx + 1
    return start_idx + 1


def outline_ts_react(lines: list[str], route_path: str = "") -> list[OutlineItem]:
    """Extract top-level React components, hooks, functions, classes, class methods, interfaces, types, and constants."""
    items: list[OutlineItem] = []
    brace_depth = 0
    containers: list[tuple[int, str]] = []  # (body_depth, kind)
    in_block = False

    for idx, raw_line in enumerate(lines):
        code_line, in_block = strip_js_comments(raw_line, in_block)
        cleaned = _JS_LINE_STR_PAT.sub("", code_line)
        while containers and containers[-1][0] > brace_depth:
            containers.pop()

        in_class = brace_depth == 1 and bool(containers) and containers[-1][1] == "class_or_obj"
        in_component = brace_depth == 1 and bool(containers) and containers[-1][1] == "component"
        allow_decl = brace_depth == 0 or in_class or in_component
        matched_kind = ""

        if route_path and (wrapped := re.match(r"^\s*export\s+default\s+([\w$]+)\s*\(", code_line)):
            items.append(OutlineItem("handler", wrapped.group(1), idx + 1, js_block_end(lines, idx), extra=route_path))
            matched_kind = "fn"
        elif allow_decl:
            m = _TS_CLASS_PAT.match(code_line)
            if m:
                items.append(OutlineItem("class", m.group(1), idx + 1, js_block_end(lines, idx)))
                matched_kind = "class_or_obj"
            else:
                m = _TS_IFACE_PAT.match(code_line) if brace_depth == 0 else None
                if m:
                    items.append(OutlineItem("interface", m.group(1), idx + 1, _ts_type_or_block_end(lines, idx)))
                    matched_kind = "fn"
                else:
                    m = _TS_TYPE_PAT.match(code_line) if brace_depth == 0 else None
                    if m:
                        items.append(OutlineItem("type", m.group(1), idx + 1, _ts_type_or_block_end(lines, idx)))
                        matched_kind = "fn"
                    else:
                        m = _TS_FN_PAT.match(code_line) or _TS_CONST_FN_PAT.match(code_line)
                        if m:
                            name = m.group(1)
                            kind = _classify_ts_callable(name)
                            extra = f"{name} {route_path}" if route_path and name in _HTTP_VERBS else ""
                            items.append(OutlineItem(kind, name, idx + 1, _ts_callable_end(lines, idx), extra=extra))
                            matched_kind = kind
                        else:
                            ml = match_multiline_ts_arrow(lines, idx)
                            if ml:
                                name, end_line = ml
                                kind = _classify_ts_callable(name)
                                extra = f"{name} {route_path}" if route_path and name in _HTTP_VERBS else ""
                                items.append(OutlineItem(kind, name, idx + 1, end_line, extra=extra))
                                matched_kind = kind
                            elif in_class:
                                mname = ts_method_def(code_line) or js_def(code_line)
                                if mname:
                                    items.append(OutlineItem("method", mname, idx + 1, js_block_end(lines, idx)))
                                    matched_kind = "fn"
                            else:
                                m = _TS_CONST_PAT.match(code_line) if brace_depth == 0 else None
                                if m:
                                    items.append(OutlineItem("const", m.group(1), idx + 1, idx + 1))

        delta = cleaned.count("{") - cleaned.count("}")
        if delta > 0:
            new_depth = brace_depth + delta
            if matched_kind:
                containers.append((new_depth, matched_kind))
            elif brace_depth == 0:
                containers.append((new_depth, "class_or_obj" if _is_class_or_obj_header(cleaned) else "fn"))
        brace_depth = max(0, brace_depth + delta)
    return items


def extract_ts_facts(
    ts_files: list[str],
    root: Path,
    cache: FileCache,
    config: ProjectConfig,
    *,
    include_enclosing_fn: bool = False,
    route_literals: dict[str, LiteralPositions] | None = None,
    hono_files: set[str] | None = None,
    axios_imports: dict[str, AxiosClients] | None = None,
    http_imports: ImportedHttpWrappers | None = None,
) -> LayerFacts:
    """Extract fetch() API calls, JS/TS definitions, and environment reads."""
    facts = LayerFacts()
    collect_defs = bool(config.duplicate_helpers.js)
    for fp in ts_files:
        rel = rel_path(fp, root)
        src = cache.read_text(fp)
        imported = axios_imports.get(rel) if axios_imports else None
        wrappers = http_imports.get(rel) if http_imports else None
        has_api = imported or wrappers or has_js_api_signal(src, config.api_prefixes)
        has_dom_def = "id" in src and ('"' in src or "'" in src) and ("=" in src or ":" in src)
        has_dom_ref = any(k in src for k in ("getElementById", "querySelector", "$(", "jQuery("))
        for key, locs in extract_js_env_reads(
            src, rel, include_hono_c_env=hono_files is not None and rel in hono_files,
        ).items():
            facts.env_reads.setdefault(key, []).extend(locs)
        if not has_api and not collect_defs and not has_dom_def and not has_dom_ref:
            continue
        lines = cache.read_lines(fp)
        if has_api:
            facts.api_calls.extend(
                extract_api_calls_from_lines(
                    lines,
                    rel,
                    fp,
                    cache,
                    config.api_prefixes,
                    is_js_file=True,
                    imported=imported,
                    http_wrappers=wrappers,
                    include_enclosing_fn=include_enclosing_fn,
                    route_literals=route_literals.get(rel) if route_literals else None,
                )
            )
        if has_dom_def or has_dom_ref:
            for lineno, line in enumerate(lines, 1):
                if "id" in line:
                    for el_id in iter_dom_defs(line):
                        facts.dom_defs.setdefault(el_id, []).append(Location(rel, lineno))
                if "getElementById" in line or "querySelector" in line or "$(" in line or "jQuery(" in line:
                    line_dom_ids: list[str] = []
                    for pat in DOM_REF_PATS:
                        for el_id in pat.findall(line):
                            facts.dom_refs.setdefault(el_id, []).append(Location(rel, lineno))
                            line_dom_ids.append(el_id)
                    if len(set(line_dom_ids)) >= 2 and ("||" in line or "??" in line):
                        facts.dom_fallback_groups[(rel, lineno)] = tuple(dict.fromkeys(line_dom_ids))
        if not collect_defs:
            continue
        for lineno, line in enumerate(lines, 1):
            name = ts_def(line) or js_def(line)
            if name:
                facts.js_defs.setdefault(name, []).append(Location(rel, lineno))
    return facts
