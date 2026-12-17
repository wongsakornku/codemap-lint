"""Vanilla JavaScript parser: --outline, --find symbols, fetch() calls, DOM refs, and window globals."""
from __future__ import annotations

from collections import defaultdict
from functools import lru_cache
from pathlib import Path
import re
from typing import Any

from code_map.core.cache import FileCache
from code_map.core.models import ApiCall, LayerFacts, Location, OutlineItem, ProjectConfig
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path
from code_map.parsers.python_ast import enclosing_fn

JS_CONTROL_KEYWORDS: frozenset[str] = frozenset(
    {
        "if",
        "for",
        "while",
        "switch",
        "catch",
        "else",
        "with",
        "function",
        "return",
        "throw",
        "new",
        "typeof",
        "delete",
        "await",
        "yield",
        "try",
        "finally",
        "do",
    }
)

_JS_DEF_PATS = [
    re.compile(r"""^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)\s*\("""),
    re.compile(r"""^\s*(?:export\s+)?(?:default\s+)?class\s+([A-Za-z_$][\w$]*)\b"""),
    re.compile(
        r"""^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s+)?(?:function\b|\([^)]*\)\s*=>|[A-Za-z_$][\w$]*\s*=>|\{)"""
    ),
    re.compile(
        r"""^\s*window\.([A-Za-z_$][\w$]*)\s*=\s*(?:window\.[\w$]+\s*\|\|\s*)?(?:async\s+)?(?:function\b|\([^)]*\)\s*=>|[A-Za-z_$][\w$]*\s*=>|[A-Za-z_$][\w$]*\s*;)"""
    ),
]
_JS_METHOD_PAT = re.compile(r"""^\s*(?:async\s+)?([A-Za-z_$][\w$]*)\s*\([^;{}]*\)\s*\{""")
_JS_LINE_STR_PAT = re.compile(r"""(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|//.*$)""")
_JS_STR_REF_PAT = re.compile(r"""["']([a-zA-Z_][a-zA-Z0-9_:-]{1,63})["']""")
_JS_PROP_PAT = re.compile(r"""\.([A-Za-z_$][A-Za-z0-9_$]{1,63})\b(?!\s*\()""")
_JS_OBJ_KEY_PAT = re.compile(r"""(?:^|[{,])\s*([A-Za-z_$][\w$]*)\s*:(?!:)""")
_HTML_ATTR_STR_PAT = re.compile(
    r"""\b(?:id|class|onclick|onchange|oninput|onsubmit|for|name|href|src|type|role|aria-[a-z-]+|data-[a-z-]+)\s*=\s*["'][^"']*["']"""
)

DOM_DEF_PATS = (
    re.compile(r"""\bid\s*=\s*\\?["']([a-zA-Z][a-zA-Z0-9_-]*)\\?["']"""),
    re.compile(r"""\.id\s*=\s*["']([a-zA-Z][a-zA-Z0-9_-]*)["']"""),
    re.compile(r"""[{,]\s*id\s*:\s*["']([a-zA-Z][a-zA-Z0-9_-]*)["']"""),
)
DOM_REF_PATS = (
    re.compile(r"""getElementById\(\s*["']([a-zA-Z][a-zA-Z0-9_-]*)["']\s*\)"""),
    re.compile(r"""querySelector(?:All)?\(\s*["']#([a-zA-Z][a-zA-Z0-9_-]*)(?:["']\s*\)|[\s>+~.:,\[])"""),
)

_VERB_PREFIX_PAT = re.compile(r"""\(\s*["'](GET|POST|PUT|DELETE|PATCH)["']\s*,\s*$""")
_CONCAT_PART_PAT = re.compile(
    r"""\s*\+\s*(?:(?P<q>["'])(?P<lit>(?:\\.|(?!(?P=q)).)*)(?P=q)|(?P<expr>[A-Za-z_$][\w$.]*(?:\([^()]*\))?))"""
)


@lru_cache(maxsize=32)
def _compile_api_pats(prefixes: tuple[str, ...]) -> tuple[re.Pattern[str], re.Pattern[str]]:
    escaped = "|".join(re.escape(p) for p in (prefixes or ("/api/",)))
    call_pat = re.compile(
        rf"""\b[A-Za-z_$][\w$.]*\(\s*(?:[A-Za-z0-9_.$]+\s*\+\s*)?[`"']([^`"'\n]*(?:{escaped})[^`"'\n]*)[`"']"""
    )
    str_pat = re.compile(rf"""[`"']([^`"'\n]*(?:{escaped})[^`"'\n]*)[`"']""")
    return call_pat, str_pat


def _find_prefix_idx(raw: str, prefixes: tuple[str, ...]) -> int:
    best = -1
    for pref in prefixes:
        idx = raw.find(pref)
        if idx >= 0 and (best < 0 or idx < best):
            best = idx
    return best


_JS_SKIP_PREFIXES = (
    "return ",
    "return;",
    "import ",
    "if ",
    "if(",
    "for ",
    "for(",
    "while ",
    "while(",
    "throw ",
    "await ",
    "else ",
    "else{",
    "case ",
)


def js_def(line: str) -> str:
    """Return the defined function/class/variable name on a JS line, or ''."""
    s = line.lstrip()
    if not s or not (s[0].isalpha() or s[0] in "_$"):
        return ""
    if s.startswith(_JS_SKIP_PREFIXES):
        return ""
    if "(" not in s and "=" not in s and "class" not in s:
        return ""
    for pat in _JS_DEF_PATS:
        m = pat.match(line)
        if m:
            return m.group(1)
    if "{" in s:
        m = _JS_METHOD_PAT.match(line)
        if m and m.group(1) not in JS_CONTROL_KEYWORDS:
            return m.group(1)
    return ""


def js_block_end(lines: list[str], start_idx: int, max_idx: int | None = None) -> int:
    """Return 1-based end line for a JS block starting at 0-based start_idx."""
    limit = len(lines) if max_idx is None else min(len(lines), max_idx)
    first_clean = _JS_LINE_STR_PAT.sub("", lines[start_idx])
    if "{" not in first_clean:
        if ";" in first_clean or "=>" in first_clean:
            return start_idx + 1
        for idx in range(start_idx + 1, limit):
            if js_def(lines[idx]):
                return start_idx + 1
            cleaned = _JS_LINE_STR_PAT.sub("", lines[idx])
            if "{" in cleaned:
                break
            if ";" in cleaned:
                return idx + 1
        else:
            return start_idx + 1
    depth = 0
    seen_open = False
    for idx in range(start_idx, limit):
        cleaned = _JS_LINE_STR_PAT.sub("", lines[idx])
        opens = cleaned.count("{")
        closes = cleaned.count("}")
        if opens:
            seen_open = True
        depth += opens - closes
        if seen_open and depth <= 0:
            return idx + 1
    return start_idx + 1


def js_fn_at(fp: str, lineno: int, cache: FileCache) -> str:
    """Return the innermost JS function enclosing 1-based lineno."""
    spans = cache.get_js_spans(fp)
    if spans is None:
        lines = cache.read_lines(fp)
        spans = []
        for idx, line in enumerate(lines):
            name = js_def(line)
            if name:
                spans.append((idx + 1, js_block_end(lines, idx), name))
        cache.set_js_spans(fp, spans)
    return enclosing_fn(spans, lineno)


def _is_class_or_obj_header(cleaned: str) -> bool:
    if re.search(r"\bclass\s+[A-Za-z_$]", cleaned):
        return True
    return bool(re.search(r"=\s*\{", cleaned)) and "=>" not in cleaned and "function" not in cleaned


def outline_js(lines: list[str]) -> list[OutlineItem]:
    """Extract top-level JS functions, classes, objects, and class/object methods."""
    items: list[OutlineItem] = []
    brace_depth = 0
    containers: list[tuple[int, str]] = []  # (body_depth, "class_or_obj" | "fn")
    pending: tuple[int, str] | None = None
    in_block = False

    for idx, raw_line in enumerate(lines):
        code_line, in_block = strip_js_comments(raw_line, in_block)
        cleaned = _JS_LINE_STR_PAT.sub("", code_line)
        while containers and containers[-1][0] > brace_depth:
            containers.pop()
        if pending is not None and brace_depth > pending[0]:
            containers.append((brace_depth, pending[1]))
            pending = None

        allow_decl = (brace_depth == 0) or (
            brace_depth == 1 and bool(containers) and containers[-1][1] == "class_or_obj"
        )
        name = js_def(code_line) if allow_decl else ""
        if name:
            end = js_block_end(lines, idx)
            items.append(OutlineItem("fn", name, idx + 1, end))

        delta = cleaned.count("{") - cleaned.count("}")
        if delta > 0:
            new_depth = brace_depth + delta
            if name:
                kind = "class_or_obj" if (brace_depth == 0 and _is_class_or_obj_header(cleaned)) else "fn"
                containers.append((new_depth, kind))
                pending = None
            elif brace_depth == 0:
                containers.append((new_depth, "fn"))
        elif name and brace_depth == 0 and "{" not in cleaned and ";" not in cleaned and "=>" not in cleaned:
            pending = (brace_depth, "class_or_obj" if _is_class_or_obj_header(cleaned) else "fn")

        brace_depth = max(0, brace_depth + delta)
    return items


def api_refs_in_line(line: str, api_prefixes: tuple[str, ...] = ("/api/",)) -> list[tuple[str, int, str]]:
    """Return [(path, match_start, via)] for API URL literals on one line."""
    if not any(p in line for p in api_prefixes):
        return []
    call_pat, str_pat = _compile_api_pats(api_prefixes)
    out: list[tuple[str, int, str]] = []
    spans: list[tuple[int, int]] = []
    for m in call_pat.finditer(line):
        out.append((m.group(1), m.start(), "call"))
        spans.append(m.span(1))
    for m in str_pat.finditer(line):
        if any(a <= m.start(1) < b for a, b in spans):
            continue
        out.append((m.group(1), m.start(), "ref"))
    res: list[tuple[str, int, str]] = []
    for raw, start, via in out:
        idx = _find_prefix_idx(raw, api_prefixes)
        res.append((raw[idx:] if idx >= 0 else raw, start, via))
    return res


def _concat_url(line: str, start: int) -> str | None:
    if start < 0 or start >= len(line) or line[start] not in ("'", '"'):
        return None
    q = line[start]
    tokens = re.findall(r"""\\.|[^\\""" + re.escape(q) + r"""]""", line[start + 1 :])
    end = start + 1
    for tok in tokens:
        end += len(tok)
        if line[end : end + 1] == q:
            break
    else:
        return None
    url, pos = line[start + 1 : end], end + 1
    if not re.match(r"\s*\+", line[pos:]):
        return None
    while "?" not in url:
        pm = _CONCAT_PART_PAT.match(line, pos)
        if not pm:
            break
        url += pm.group("lit") if pm.group("lit") is not None else "{}"
        pos = pm.end()
    return url


def _infer_fetch_method(lines: list[str], idx: int, col: int = 0) -> str | None:
    chunk = lines[idx][col:] + (
        "\n" + "\n".join(lines[idx + 1 : min(len(lines), idx + 8)]) if idx + 1 < len(lines) else ""
    )
    paren = chunk.find("(")
    if paren < 0:
        return None
    depth, end = 0, len(chunk)
    in_str: str | None = None
    i = paren
    while i < len(chunk):
        ch = chunk[i]
        if in_str:
            if ch == "\\" and i + 1 < len(chunk):
                i += 2
                continue
            if ch == in_str:
                in_str = None
        else:
            if ch in ("'", '"', "`"):
                in_str = ch
            elif ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
                if depth == 0:
                    end = i + 1
                    break
        i += 1
    call_src = chunk[:end]
    m = re.search(r"""\bmethod\s*:\s*["']([A-Za-z]+)["']""", call_src)
    if m:
        return m.group(1).upper()
    if re.search(r"""\bmethod\s*:""", call_src):
        return None
    if re.match(r"""(?:[\w$]+\.)*fetch\s*\(""", chunk):
        return "GET"
    if "," not in call_src:
        return "GET"
    return None


def strip_js_comments(line: str, in_block_comment: bool = False) -> tuple[str, bool]:
    """Return (length-preserving code_line with comments replaced by spaces, in_block_comment)."""
    if not in_block_comment and "/*" not in line and "//" not in line:
        return line, False
    n = len(line)
    out: list[str] = []
    in_str: str | None = None
    i = 0
    while i < n:
        ch = line[i]
        if in_block_comment:
            if ch == "*" and i + 1 < n and line[i + 1] == "/":
                out.extend((" ", " "))
                in_block_comment = False
                i += 2
                continue
            out.append(" ")
            i += 1
            continue
        if in_str is not None:
            if ch == "\\" and i + 1 < n:
                out.extend((ch, line[i + 1]))
                i += 2
                continue
            out.append(ch)
            if ch == in_str:
                in_str = None
            i += 1
            continue
        if ch == "/" and i + 1 < n:
            nxt = line[i + 1]
            if nxt == "*":
                out.extend((" ", " "))
                in_block_comment = True
                i += 2
                continue
            if nxt == "/":
                out.append(" " * (n - i))
                break
        if ch in ("'", '"', "`"):
            in_str = ch
        out.append(ch)
        i += 1
    return "".join(out), in_block_comment


def extract_api_calls_from_lines(
    lines: list[str],
    rel: str,
    fp: str,
    cache: FileCache,
    api_prefixes: tuple[str, ...],
    is_js_file: bool,
    *,
    include_enclosing_fn: bool = True,
) -> list[ApiCall]:
    """Extract fetch/api calls and literal API URLs from a JS or HTML file."""
    call_pat, _ = _compile_api_pats(api_prefixes)
    out: list[ApiCall] = []
    in_block = False
    for lineno, raw_line in enumerate(lines, 1):
        line, in_block = strip_js_comments(raw_line, in_block)
        if not any(p in line for p in api_prefixes):
            continue
        call_matches = {m.start(): m for m in call_pat.finditer(line)}
        for path, start, via in api_refs_in_line(line, api_prefixes):
            if via == "call" and start in call_matches:
                lit_start = call_matches[start].start(1) - 1
            elif via == "ref":
                lit_start = start
            else:
                lit_start = -1
            dyn = _concat_url(line, lit_start) if lit_start >= 0 else None
            method = _infer_fetch_method(lines, lineno - 1, start) if via == "call" else None
            vm = _VERB_PREFIX_PAT.search(line[:lit_start]) if lit_start >= 0 else None
            if vm:
                method = vm.group(1)
            if dyn is not None:
                idx = _find_prefix_idx(dyn, api_prefixes)
                path = dyn[idx:] if idx >= 0 else dyn
            is_rel = True
            if via == "call" and start in call_matches:
                m = call_matches[start]
                raw_full = m.group(1)
                full_call = m.group(0)
                prefix_part = full_call[: full_call.find(raw_full)] if raw_full in full_call else ""
                is_rel = any(raw_full.startswith(p) for p in api_prefixes) and "+" not in prefix_part
            out.append(
                ApiCall(
                    raw=path,
                    norm=normalize_api_path(path),
                    method=method,
                    file=rel,
                    line=lineno,
                    via=via,
                    enclosing_fn=js_fn_at(fp, lineno, cache) if (is_js_file and include_enclosing_fn) else "",
                    is_relative=is_rel,
                    dynamic=dyn is not None,
                )
            )
    return out


def find_js_symbols(
    query: str,
    files: list[str],
    root: Path,
    cache: FileCache,
    limit: int = 40,
    exclude_keys: set[str] | None = None,
    exact: bool = False,
    case_sensitive: bool = False,
    covered_locs: set[tuple[str, int]] | None = None,
    api_prefixes: tuple[str, ...] = ("/api/",),
) -> dict[str, Any]:
    """Search JS/TS/HTML files for function defs, calls, property reads, object keys, and string literals."""
    from code_map.parsers.ts_react import match_multiline_ts_arrow, ts_def

    q = query.lower()
    needle = query if case_sensitive else q
    excl = exclude_keys or set()

    def _match_name(cand: str) -> bool:
        if case_sensitive:
            return cand == query if exact else query in cand
        cl = cand.lower()
        return cl == q if exact else q in cl

    defs: list[dict[str, Any]] = []
    str_refs: list[dict[str, Any]] = []
    props: list[dict[str, Any]] = []
    obj_keys: list[dict[str, Any]] = []
    seen_defs: set[tuple[str, str, int]] = set()
    seen_str: set[tuple[str, str, int]] = set()
    seen_prop: set[tuple[str, str, int]] = set()

    for fp in files:
        rel = rel_path(fp, root)
        is_ts = fp.endswith((".ts", ".tsx", ".jsx", ".cts", ".mts"))
        is_js_like = is_ts or fp.endswith((".js", ".mjs", ".cjs"))
        lines = cache.read_lines(fp)
        in_block = False
        for lineno, raw_line in enumerate(lines, 1):
            code_line, in_block = strip_js_comments(raw_line, in_block) if is_js_like else (raw_line, False)
            if not (needle in raw_line if case_sensitive else needle in raw_line.lower()):
                continue
            if is_js_like:
                for k in set(_JS_OBJ_KEY_PAT.findall(code_line)):
                    if _match_name(k) and k not in excl:
                        obj_keys.append({"name": k, "file": rel, "line": lineno})
            name = (ts_def(code_line) or js_def(code_line)) if is_ts else js_def(code_line)
            if not name and is_ts and "=" in code_line and "(" in code_line:
                ml = match_multiline_ts_arrow(lines, lineno - 1)
                if ml:
                    name = ml[0]
            if name and _match_name(name) and (name, rel, lineno) not in seen_defs:
                seen_defs.add((name, rel, lineno))
                defs.append({"name": name, "file": rel, "line": lineno})
            cleaned_js = _JS_LINE_STR_PAT.sub("", code_line)
            for p in set(_JS_PROP_PAT.findall(cleaned_js)):
                if _match_name(p) and p not in excl and (p, rel, lineno) not in seen_prop:
                    seen_prop.add((p, rel, lineno))
                    props.append({"name": p, "file": rel, "line": lineno})
            if not any(pref in code_line for pref in api_prefixes):
                cleaned_attr = _HTML_ATTR_STR_PAT.sub("", code_line)
                for s in _JS_STR_REF_PAT.findall(cleaned_attr):
                    if _match_name(s) and s not in excl and (s, rel, lineno) not in seen_str:
                        seen_str.add((s, rel, lineno))
                        str_refs.append({"name": s, "file": rel, "line": lineno})

    names = {d["name"] for d in defs}
    calls: list[dict[str, Any]] = []
    if names:
        call_pat = re.compile(r"""(?<![\w$.])(""" + "|".join(re.escape(n) for n in sorted(names)) + r""")\s*\(""")
        def_names_by_loc: dict[tuple[str, int], set[str]] = defaultdict(set)
        for d in defs:
            def_names_by_loc[(d["file"], d["line"])].add(d["name"])
        for fp in files:
            rel = rel_path(fp, root)
            is_js_like = fp.endswith((".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".cts", ".mts"))
            in_block = False
            for lineno, raw_line in enumerate(cache.read_lines(fp), 1):
                code_line, in_block = strip_js_comments(raw_line, in_block) if is_js_like else (raw_line, False)
                if not (needle in code_line if case_sensitive else needle in code_line.lower()):
                    continue
                cleaned = _JS_LINE_STR_PAT.sub("", code_line)
                def_here = def_names_by_loc.get((rel, lineno), set())
                for n in set(call_pat.findall(cleaned)):
                    if n in def_here:
                        continue
                    calls.append({"name": n, "file": rel, "line": lineno})

    if covered_locs is not None:
        for bucket in (defs, calls, str_refs, props, obj_keys):
            for item in bucket:
                covered_locs.add((item["file"], item["line"]))

    def _cap(items: list[dict[str, Any]], lim: int, label: str, trunc: dict[str, int]) -> list[dict[str, Any]]:
        ordered = sorted(
            items,
            key=lambda x: (
                0 if str(x.get("name", "")) == query else (1 if str(x.get("name", "")).lower() == q else 2),
                x["file"],
                x["line"],
            ),
        )
        if lim <= 0 or len(ordered) <= lim:
            return ordered
        trunc[label] = len(ordered) - lim
        return ordered[:lim]

    trunc: dict[str, int] = {}
    props_lim = 0 if limit <= 0 else (60 if limit == 40 else limit)
    return {
        "definitions": _cap(defs, limit, "js_defs", trunc),
        "calls": _cap(calls, limit, "js_calls", trunc),
        "str_refs": _cap(str_refs, limit, "js_str_refs", trunc),
        "props": _cap(props, props_lim, "js_props", trunc),
        "obj_keys": _cap(obj_keys, limit, "js_obj_keys", trunc),
        "truncated": trunc,
    }


def extract_js_facts(
    js_files: list[str],
    non_vendor_js: list[str],
    html_files: list[str],
    root: Path,
    cache: FileCache,
    config: ProjectConfig,
    *,
    mode: str = "check",
    include_enclosing_fn: bool = False,
) -> LayerFacts:
    """Extract JS API calls, DOM defs/refs, handler defs, and window global usage."""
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
    assign_pat = re.compile(r"""\bwindow\.([A-Za-z_][A-Za-z0-9_]*)\s*=(?!=)""")

    for fp in js_files:
        rel = rel_path(fp, root)
        lines = cache.read_lines(fp)
        if need_find_or_check:
            facts.api_calls.extend(
                extract_api_calls_from_lines(
                    lines,
                    rel,
                    fp,
                    cache,
                    config.api_prefixes,
                    is_js_file=True,
                    include_enclosing_fn=include_enclosing_fn,
                )
            )
        for lineno, line in enumerate(lines, 1):
            if "id" in line:
                for pat in DOM_DEF_PATS:
                    for el_id in pat.findall(line):
                        facts.dom_defs.setdefault(el_id, []).append(Location(rel, lineno))
            if need_find_or_check and ("getElementById" in line or "querySelector" in line):
                for pat in DOM_REF_PATS:
                    for el_id in pat.findall(line):
                        facts.dom_refs.setdefault(el_id, []).append(Location(rel, lineno))
            if need_full and ("window." in line or "function" in line):
                for pat in def_pats:
                    for fn in pat.findall(line):
                        facts.handler_defs.setdefault(fn, []).append(Location(rel, lineno))
            if collect_js_defs:
                name = js_def(line)
                if name:
                    facts.js_defs.setdefault(name, []).append(Location(rel, lineno))

    if not need_full:
        return facts

    # Window global usage (single-pass tokenizer to avoid O(N*M) regex scanning)
    for fp in non_vendor_js + html_files:
        rel = rel_path(fp, root)
        src = cache.read_text(fp)
        if "window." not in src:
            continue
        for lineno, line in enumerate(cache.read_lines(fp), 1):
            if "window." in line:
                for fn in assign_pat.findall(line):
                    facts.window_defs.setdefault(fn, []).append(Location(rel, lineno))

    if facts.window_defs:
        html_blob = "\n".join(cache.read_text(fp) for fp in html_files)
        js_blob = "\n".join(cache.read_text(fp) for fp in non_vendor_js)
        js_no_assign = assign_pat.sub("", js_blob)
        inline_ev_pat = re.compile(r"""\bon[a-z]+\s*=\s*["'][^"']*?\b([A-Za-z_][A-Za-z0-9_]*)\(""", re.I)
        js_inline_calls = set(inline_ev_pat.findall(js_blob))
        html_words = set(re.findall(r"[A-Za-z_$][\w$]*", html_blob))
        window_reads = set(re.findall(r"\bwindow\.([A-Za-z_$][\w$]*)", js_no_assign))
        bare_counts: dict[str, int] = defaultdict(int)
        for m in re.finditer(r"(?<![\w$.])([A-Za-z_$][\w$]*)", js_no_assign):
            bare_counts[m.group(1)] += 1
        decl_counts: dict[str, int] = defaultdict(int)
        for m in re.finditer(r"(?:\bfunction\s*\*?\s*|\b(?:const|let|var)\s+)([A-Za-z_$][\w$]*)", js_no_assign):
            decl_counts[m.group(1)] += 1
        for fn in facts.window_defs:
            if (
                fn in html_words
                or fn in window_reads
                or bare_counts.get(fn, 0) > decl_counts.get(fn, 0)
                or fn in js_inline_calls
            ):
                facts.window_used.add(fn)

    return facts
