"""JavaScript parser for outlines, symbol searches, API calls, DOM wiring, and environment reads."""
from __future__ import annotations

import hashlib
import json
import re
from collections import Counter, defaultdict
from collections.abc import Iterator
from functools import lru_cache
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

from code_map.core.cache import FileCache, atomic_write_text
from code_map.core.constants import (
    DEFAULT_API_PREFIXES,
    DEFAULT_OUTPUT_LIMIT,
    JS_EXTS,
    JS_TS_EXTS,
    TS_EXTS,
)
from code_map.core.models import ApiCall, HttpWrapper, LayerFacts, Location, OutlineItem, ProjectConfig
from code_map.discovery import rel_path
from code_map.frameworks.common import join_url_prefix, normalize_api_path
from code_map.parsers.common import cap_results, enclosing_fn, sub_limit
from code_map.parsers.js_source import (
    JSSource,
    LiteralPositions,
    Token,
    is_identifier,
    regex_literal_end,
    resolve_module,
)
from code_map.parsers.vue_sfc import vue_script_lines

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
_JS_OBJECT_ARROW_PAT = re.compile(
    r"^\s*([A-Za-z_$][\w$]*)\s*:\s*(?:async\s*)?(?:\([^)]*\)|[\w$]+)\s*(?::[^=]+)?=>"
)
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


def iter_dom_defs(line: str) -> Iterator[str]:
    if "id" not in line or ('"' not in line and "'" not in line):
        return
    if "=" in line:
        yield from DOM_DEF_PATS[0].findall(line)
        if ".id" in line:
            yield from DOM_DEF_PATS[1].findall(line)
    if ":" in line and ("{" in line or "," in line):
        yield from DOM_DEF_PATS[2].findall(line)
DOM_REF_PATS = (
    re.compile(r"""getElementById\(\s*["']([a-zA-Z][a-zA-Z0-9_-]*)["']\s*\)"""),
    re.compile(
        r"""querySelector(?:All)?(?:\s*<(?:[^<>()\n]|<[^<>()\n]*>)+>)?\s*\(\s*["']#([a-zA-Z][a-zA-Z0-9_-]*)(?:["']\s*\)|[\s>+~.:,\[])"""
    ),
    re.compile(r"""(?<![\w$])(?:\$|jQuery)\(\s*["']#([a-zA-Z][a-zA-Z0-9_-]*)(?:["']\s*\)|[\s>+~.:,\[])"""),
)

_PATH_COMPARISON_PAT = re.compile(r"(?:===?|!==?)\s*$")
_PATH_PREDICATES = frozenset({
    "startsWith", "endsWith", "includes", "indexOf", "lastIndexOf", "match", "search", "replace", "replaceAll", "split",
})
_VERB_PREFIX_PAT = re.compile(r"""\(\s*["'](GET|POST|PUT|DELETE|PATCH)["']\s*,\s*$""")
_FETCH_METHOD_VAL_PAT = re.compile(r"""\bmethod\s*:\s*["']([A-Za-z]+)["']""")
_FETCH_METHOD_KEY_PAT = re.compile(r"""\bmethod\s*:""")
_CALLEE_SPLIT_PAT = re.compile(r"[.\s]")
_PLUS_PREFIX_PAT = re.compile(r"\s*\+")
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


_VALID_API_PREFIX_BEFORE_PAT = re.compile(
    r"(?:(?:[A-Za-z][A-Za-z0-9+.-]*:|\$\{[^}]+\}:)?//[^/?#\s]+|\$\{[^}]+\})"
)


def _find_prefix_idx(raw: str, prefixes: tuple[str, ...]) -> int:
    best = -1
    for pref in prefixes:
        start = 0
        while True:
            idx = raw.find(pref, start)
            if idx < 0:
                break
            before = raw[:idx]
            candidate = before[:-1] if (not pref.startswith("/") and before.endswith("/")) else before
            if not before or _VALID_API_PREFIX_BEFORE_PAT.fullmatch(candidate):
                if best < 0 or idx < best:
                    best = idx
                break
            start = idx + 1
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
    if m := _JS_OBJECT_ARROW_PAT.match(line):
        return m.group(1)
    for pat in _JS_DEF_PATS:
        m = pat.match(line)
        if m:
            return m.group(1)
    if "{" in s:
        m = _JS_METHOD_PAT.match(line)
        if m and m.group(1) not in JS_CONTROL_KEYWORDS:
            return m.group(1)
    return ""


def js_block_end(
    lines: list[str],
    start_idx: int,
    max_idx: int | None = None,
    cleaned: list[str] | None = None,
) -> int:
    """Return 1-based end line for a JS block starting at 0-based start_idx."""
    limit = len(lines) if max_idx is None else min(len(lines), max_idx)

    def _clean(idx: int) -> str:
        return cleaned[idx] if cleaned is not None else _JS_LINE_STR_PAT.sub("", lines[idx])

    first_clean = _clean(start_idx)
    if "{" not in first_clean:
        if ";" in first_clean or "=>" in first_clean:
            return start_idx + 1
        for idx in range(start_idx + 1, limit):
            if js_def(lines[idx]):
                return start_idx + 1
            cur_clean = _clean(idx)
            if "{" in cur_clean:
                break
            if ";" in cur_clean:
                return idx + 1
        else:
            return start_idx + 1
    depth = 0
    seen_open = False
    for idx in range(start_idx, limit):
        cur_clean = _clean(idx)
        opens = cur_clean.count("{")
        closes = cur_clean.count("}")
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
        cleaned = [_JS_LINE_STR_PAT.sub("", line) for line in lines]
        spans = []
        for idx, line in enumerate(lines):
            name = js_def(line)
            if name:
                spans.append((idx + 1, js_block_end(lines, idx, cleaned=cleaned), name))
        cache.set_js_spans(fp, spans)
    return enclosing_fn(spans, lineno)


_JS_IIFE_PAT = re.compile(
    r"^\s*[;!]?\s*\(\s*(?:async\s+)?(?:function\b[^)]*\)|\([^)]*\)\s*=>|[A-Za-z_$][\w$]*\s*=>)"
)


def _is_class_or_obj_header(cleaned: str) -> bool:
    if re.search(r"\bclass\s+[A-Za-z_$]", cleaned):
        return True
    return bool(re.search(r"=\s*\{", cleaned)) and "=>" not in cleaned and "function" not in cleaned


def outline_js(lines: list[str]) -> list[OutlineItem]:
    """Extract top-level JS functions, classes, objects, and class/object methods (including IIFE wrappers)."""
    items: list[OutlineItem] = []
    brace_depth = 0
    containers: list[tuple[int, str]] = []  # (body_depth, "class_or_obj" | "fn" | "iife")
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

        base_depth = containers[0][0] if (containers and containers[0][1] == "iife") else 0
        allow_decl = (brace_depth == base_depth) or (
            brace_depth == base_depth + 1 and bool(containers) and containers[-1][1] == "class_or_obj"
        )
        name = js_def(code_line) if allow_decl else ""
        if name:
            end = js_block_end(lines, idx)
            items.append(OutlineItem("fn", name, idx + 1, end))

        delta = cleaned.count("{") - cleaned.count("}")
        if delta > 0:
            new_depth = brace_depth + delta
            if name:
                kind = "class_or_obj" if (brace_depth == base_depth and _is_class_or_obj_header(cleaned)) else "fn"
                containers.append((new_depth, kind))
                pending = None
            elif pending is not None and brace_depth == pending[0]:
                containers.append((new_depth, pending[1]))
                pending = None
            elif brace_depth == 0:
                kind = "iife" if _JS_IIFE_PAT.match(cleaned) else "fn"
                containers.append((new_depth, kind))
        elif "{" not in cleaned and ";" not in cleaned:
            if name and brace_depth == base_depth and "=>" not in cleaned:
                pending = (brace_depth, "class_or_obj" if _is_class_or_obj_header(cleaned) else "fn")
            elif brace_depth == 0 and _JS_IIFE_PAT.match(cleaned):
                pending = (brace_depth, "iife")

        brace_depth = max(0, brace_depth + delta)
    return items


def api_refs_in_line(line: str, api_prefixes: tuple[str, ...] = DEFAULT_API_PREFIXES) -> list[tuple[str, int, str]]:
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
        if idx < 0:
            continue
        res.append((raw[idx:], start, via))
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
    if not _PLUS_PREFIX_PAT.match(line, pos):
        return None
    while "?" not in url:
        pm = _CONCAT_PART_PAT.match(line, pos)
        if not pm:
            break
        if pm.group("lit") is not None:
            url += pm.group("lit")
        elif url.endswith(("/", "=")):
            url += "{}"
        else:
            # "/api/history" + qs is a query suffix, not a path parameter.
            break
        pos = pm.end()
    return url


def _scan_call_end(text: str, paren: int) -> tuple[int, bool]:
    depth = 0
    in_str: str | None = None
    i = paren
    n = len(text)
    has_escape = "\\" in text
    while i < n:
        ch = text[i]
        if in_str:
            if has_escape:
                if ch == "\\" and i + 1 < n:
                    i += 2
                    continue
                if ch == in_str:
                    in_str = None
            else:
                nxt = text.find(in_str, i)
                if nxt < 0:
                    return n, False
                i = nxt + 1
                in_str = None
                continue
        else:
            if ch in ("'", '"', "`"):
                in_str = ch
            elif ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
                if depth == 0:
                    return i + 1, True
        i += 1
    return n, False


def _infer_fetch_method(lines: list[str], idx: int, col: int = 0) -> str | None:
    first = lines[idx][col:]
    paren = first.find("(")
    chunk = first
    if paren >= 0:
        end, closed = _scan_call_end(first, paren)
    else:
        end, closed = 0, False
    if not closed:
        chunk = first + (
            "\n" + "\n".join(lines[idx + 1 : min(len(lines), idx + 8)]) if idx + 1 < len(lines) else ""
        )
        paren = chunk.find("(")
        if paren < 0:
            return None
        end, _ = _scan_call_end(chunk, paren)
    call_src = chunk[:end]
    if "method" in call_src:
        m = _FETCH_METHOD_VAL_PAT.search(call_src)
        if m:
            return m.group(1).upper()
        if _FETCH_METHOD_KEY_PAT.search(call_src):
            return None
    callee = chunk[:paren].rstrip()
    if callee == "fetch":
        return "GET"
    name = _CALLEE_SPLIT_PAT.split(callee)[-1] if callee else ""
    verb = name.lower()
    if name == "fetch" or verb in {"get", "head", "options"}:
        return "GET"
    if verb in {"post", "put", "patch", "delete"}:
        return verb.upper()
    return None


_JS_PRECEDING_TOKEN = re.compile(r"(?:[\w$]+|=>|\S)\s*$")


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
            preceding = _JS_PRECEDING_TOKEN.search("".join(out))
            end = regex_literal_end(line, i, preceding[0].rstrip() if preceding else "")
            if end > i:
                out.append(" " * (end - i - 1) + "/")
                i = end
                continue
        if ch in ("'", '"', "`"):
            in_str = ch
        out.append(ch)
        i += 1
    return "".join(out), in_block_comment


_ENV_KEY = r"_*[A-Z][A-Z0-9_]*"
_JS_COMMENT_TOKEN = r"//[^\n]*|/\*[\s\S]*?(?:\*/|\Z)"
_JS_QUOTED_TOKEN = r""""(?:\\[\s\S]|[^"\\\n])*"|'(?:\\[\s\S]|[^'\\\n])*'"""
_JS_ENV_TOKEN_PAT = re.compile(
    rf"{_JS_COMMENT_TOKEN}|{_JS_QUOTED_TOKEN}"
    r"|(?<![\w$])(?:const|let|var)(?=\s*\{(?P<bindings>[^{}]+)\}\s*=\s*process\.env\b(?![\w$.]|\s*\[))"
    rf"|(?<![\w$])(?:process\.env|import\.meta\.env)(?:\.(?P<dot>{_ENV_KEY})(?![\w$])"
    rf"""|\[\s*(?P<quote>['"])(?P<bracket>{_ENV_KEY})(?P=quote)\s*\])"""
    rf"|(?<![\w$.])c\.env\.(?P<hono>{_ENV_KEY})(?![\w$])"
    r"|(?P<delimiter>[\x60{}])"
)
_JS_ENV_BINDING_PAT = re.compile(rf"(?:^|,)\s*({_ENV_KEY})(?=\s*(?:[,=:]|$))")
_JS_BINDING_NONCODE_PAT = re.compile(rf"{_JS_COMMENT_TOKEN}|{_JS_QUOTED_TOKEN}")
_JS_TEMPLATE_TEXT_PAT = re.compile(r"(?:\\[\s\S]|[^\x60\\$]|\$(?!\{))*(\x60|\$\{|\Z)")


def extract_js_env_reads(src: str, rel: str, *, include_hono_c_env: bool = False) -> dict[str, list[Location]]:
    """Find static JS/TS environment reads and their source lines."""
    if "process.env" not in src and "import.meta.env" not in src and not (include_hono_c_env and "c.env." in src):
        return {}

    hits: list[tuple[int, str]] = []
    interpolation_depths: list[int] = []
    offset = 0
    while match := _JS_ENV_TOKEN_PAT.search(src, offset):
        offset = match.end()
        delimiter = match["delimiter"]
        if delimiter == "`" or (delimiter == "}" and interpolation_depths and interpolation_depths[-1] == 0):
            if delimiter == "}":
                interpolation_depths.pop()
            # Skip template text, then resume scanning at the next expression.
            template = _JS_TEMPLATE_TEXT_PAT.match(src, offset)
            assert template is not None
            offset = template.end()
            if template[1] == "${":
                interpolation_depths.append(0)
        elif delimiter and interpolation_depths:
            interpolation_depths[-1] += 1 if delimiter == "{" else -1

        key = match["dot"] or match["bracket"] or (match["hono"] if include_hono_c_env else None)
        if key:
            hits.append((match.start(), key))
        elif bindings := match["bindings"]:
            bindings = _JS_BINDING_NONCODE_PAT.sub(lambda token: " " * len(token[0]), bindings)
            hits.extend(
                (match.start("bindings") + binding.start(1), binding[1])
                for binding in _JS_ENV_BINDING_PAT.finditer(bindings)
            )

    reads: dict[str, list[Location]] = defaultdict(list)
    lineno, line_offset = 1, 0
    for key_offset, key in sorted(hits):
        lineno += src.count("\n", line_offset, key_offset)
        line_offset = key_offset
        loc = Location(rel, lineno)
        if not reads[key] or reads[key][-1] != loc:
            reads[key].append(loc)
    return dict(reads)


_AXIOS_METHODS = {"get", "post", "put", "patch", "delete", "head", "options"}
_ABSOLUTE_URL = re.compile(r"^(?:[A-Za-z][A-Za-z0-9+.-]*:)?//")


def _axios_base(js: JSSource, fields: dict[str, tuple[int, int]], literals: LiteralPositions) -> str | None:
    span = fields["baseURL"]
    if base := js.literal(span, template=True):
        literals.setdefault(base.line, set()).add(base.column)
        return base.literal(template=True)
    return None


AxiosClients = dict[str, str | None]
ImportedHttpWrappers = dict[str, dict[str, HttpWrapper]]


def _axios_clients(js: JSSource) -> tuple[AxiosClients, AxiosClients, LiteralPositions]:
    bindings = list(js.bindings())
    libraries = {
        binding.local for binding in bindings if binding.module == "axios" and binding.member in ("default", "*")
    }
    declared = {binding.local for binding in bindings}
    declared.update(
        js.text(i + 1) for i, token in enumerate(js.tokens) if token.text in ("const", "let", "var", "function")
    )
    if "axios" not in declared:
        libraries.add("axios")

    clients: dict[str, str | None] = dict.fromkeys(libraries, "")
    literals: LiteralPositions = {}
    configs: dict[str, int] = {}
    exports: dict[str, str] = {}
    for i, token in enumerate(js.tokens):
        if token.text == "export" and js.text(i + 1) == "{":
            for start, end in js.parts(i + 1):
                exports[js.text(end - 1)] = js.text(start)
        direct = token.text == "export" and js.text(i + 1) == "default"
        if direct:
            name = js.text(i + 2)
            exports["default"] = name
            rhs = i + 2
        elif token.text in ("const", "let", "var") and is_identifier(js.text(i + 1)):
            name = js.text(i + 1)
            assign = i + 2
            if js.text(assign) == ":":
                while js.text(assign) not in ("=", ";", "{", ""):
                    assign += 1
            if js.text(assign) != "=":
                continue
            rhs = assign + 1
            if js.text(rhs) == "{":
                configs[name] = rhs
            if js.text(i - 1) == "export":
                exports[name] = name
        else:
            continue
        if js.text(rhs) not in libraries or js.words(rhs + 1, rhs + 4) != (".", "create", "("):
            continue
        options = js.parts(rhs + 3)
        base: str | None = ""
        if options:
            start, end = options[0]
            obj = configs.get(js.text(start), start) if end == start + 1 else start
            fields = js.properties(obj)
            if "baseURL" in fields:
                base = _axios_base(js, fields, literals)
            elif js.text(obj) != "{":
                base = None
        if direct:
            name = exports["default"] = "default"
        clients[name] = base
    return clients, {key: clients[name] for key, name in exports.items() if name in clients}, literals


def imported_axios_clients(files: list[str], root: Path, cache: FileCache) -> dict[str, AxiosClients]:
    sources = {rel_path(fp, root): fp for fp in files}
    exports = {}
    for rel, fp in sources.items():
        src = cache.read_text(fp)
        if "axios" in src and "create" in src and "export" in src:
            _, exported, _ = _axios_clients(cache.read_js(fp))
            if exported:
                exports[rel] = exported
    imports: dict[str, AxiosClients] = {}
    if exports:
        for rel, fp in sources.items():
            src = cache.read_text(fp)
            if "./" not in src or ("import" not in src and "require" not in src):
                continue
            for binding in cache.read_js(fp).bindings():
                target = resolve_module(rel, binding.module, sources)
                if binding.member in exports.get(target, {}):
                    imports.setdefault(rel, {})[binding.local] = exports[target][binding.member]
    return imports


def _shadowed_wrapper_names(js: JSSource, names: set[str]) -> set[str]:
    # shortcut: skip aliases with detectable rebinding until JS scope tracking is available.
    rebound = set()
    for i, token in enumerate(js.tokens):
        if token.text in ("const", "let", "var", "function", "class"):
            start = i + 1
            end = js.closes.get(start, start)
            rebound.update(names.intersection(js.words(start, end + 1)))
        if token.text in names and js.text(i + 1) == "=>":
            rebound.add(token.text)
        if token.text != "(" or i not in js.closes or js.text(js.closes[i] + 1) not in ("=>", "{", ":"):
            continue
        if js.text(i - 1) in ("if", "while", "for", "switch", "with"):
            continue
        for start, _ in js.parts(i):
            if js.words(start, start + 3) == (".", ".", "."):
                start += 3
            end = js.closes.get(start, start) if js.text(start) in ("{", "[") else start
            if js.text(start + 1) not in ("(", "."):
                rebound.update(names.intersection(js.words(start, end + 1)))
    return rebound


def imported_http_wrappers(
    files: list[str], root: Path, cache: FileCache, rules: tuple[HttpWrapper, ...],
) -> ImportedHttpWrappers:
    """Resolve direct ES module imports against configured JS/TS exports."""
    if not rules:
        return {}
    sources = {rel_path(fp, root): fp for fp in files}
    configured = {(rule.module, rule.symbol): rule for rule in rules}
    imports = {}
    for rel, fp in sources.items():
        source = cache.read_text(fp)
        if "import" not in source or "./" not in source:
            continue
        js = cache.read_js(fp)
        bindings = {
            binding.local: rule
            for binding in js.bindings(esm_only=True)
            if (rule := configured.get((resolve_module(rel, binding.module, sources), binding.member)))
        }
        if bindings:
            for name in _shadowed_wrapper_names(js, set(bindings)):
                del bindings[name]
            if bindings:
                imports[rel] = bindings
    return imports


def _axios_calls(
    js: JSSource, route_literals: LiteralPositions | None, imported: AxiosClients | None,
) -> tuple[list[tuple[Token, str, str | None]], LiteralPositions]:
    clients, _, literals = _axios_clients(js)
    if imported:
        clients.update(imported)
    calls: list[tuple[Token, str, str | None]] = []
    for i, token in enumerate(js.tokens):
        if token.text not in clients or js.text(i - 1) == ".":
            continue
        member = js.text(i + 2) if js.text(i + 1) == "." else ""
        if member and member not in _AXIOS_METHODS and member != "request":
            continue
        opening = js.call_opening(i + (3 if member else 1))
        if opening < 0 or not (args := js.parts(opening)):
            continue
        fields = js.properties(args[0][0])
        method = member.upper() if member in _AXIOS_METHODS else "GET"
        base = clients[token.text]
        if member in _AXIOS_METHODS or (not member and js.text(args[0][0]) != "{"):
            url = js.literal(args[0], template=True)
            options_index = 2 if member in ("post", "put", "patch") else 1
            fields = js.properties(args[options_index][0]) if len(args) > options_index else {}
        else:
            url = js.literal(fields.get("url", (0, 0)), template=True)
        if "baseURL" in fields:
            base = _axios_base(js, fields, literals)
        if member not in _AXIOS_METHODS and "method" in fields:
            value = js.literal(fields["method"])
            method = (value.literal() or "").upper() if value else None
        if not url or (route_literals and url.column in route_literals.get(url.line, ())):
            continue
        path = url.literal(template=True) or ""
        literals.setdefault(url.line, set()).add(url.column)
        if path and not _ABSOLUTE_URL.match(path) and not path.startswith("${"):
            if base is None:
                path = "${baseURL}/" + path.lstrip("/")
            elif base:
                path = join_url_prefix(base, "/" + path.lstrip("/"))
        if path:
            calls.append((token, path, method))
    return calls, literals


def _class_request_calls(js: JSSource) -> list[tuple[Token, Token, str, str | None]]:
    """Follow same-class endpoint wrappers with a literal base and forwarded options."""
    calls = []
    for i, token in enumerate(js.tokens):
        if token.text != "class" or not is_identifier(js.text(i + 1)) or js.text(i + 2) != "{":
            continue
        start = i + 2
        end = js.closes.get(start, start)
        base_fields: dict[str, str] = {}
        methods: dict[str, str] = {}
        query_vars: dict[int, set[str]] = {}
        j = start + 1
        while j < end:
            name = js.text(j)
            if is_identifier(name) and js.text(j + 1) == "=" and (value := js.literal((j + 2, j + 3))):
                base_fields[name] = value.literal() or ""
            opening = js.call_opening(j + 1) if is_identifier(name) else -1
            if opening >= 0:
                args = js.parts(opening)
                body = js.closes[opening] + 1
                # A typed return such as Promise<Result> can precede the body.
                while js.text(body) not in ("{", ";", "=", "", "}"):
                    body += 1
                body_end = js.closes.get(body, body)
                if args and body_end > body:
                    endpoint = js.text(args[0][0])
                    options = js.text(args[1][0]) if len(args) > 1 else ""
                    for k in range(body + 1, body_end):
                        if js.words(k, k + 2) != ("fetch", "("):
                            continue
                        fetch_args = js.parts(k + 1)
                        url = js.literal(fetch_args[0], template=True) if fetch_args else None
                        if not url:
                            continue
                        match = re.fullmatch(r"\$\{this\.([\w$]+)\}\$\{" + re.escape(endpoint) + r"\}", url.literal(template=True) or "")
                        if match and len(fetch_args) > 1 and (
                            js.words(*fetch_args[1]) == (options,)
                            or js.words(fetch_args[1][0], fetch_args[1][0] + 5) == ("{", ".", ".", ".", options)
                        ):
                            methods[name] = match[1]
                    names = set()
                    for k in range(body + 1, body_end):
                        if js.text(k) != "const" or js.text(k + 2) != "=" or js.text(k + 4) != "?":
                            continue
                        query = js.literal((k + 5, k + 6), template=True)
                        empty = js.literal((k + 7, k + 8))
                        if (
                            query and (query.literal(template=True) or "").startswith("?")
                            and js.text(k + 6) == ":" and empty and empty.literal() == ""
                        ):
                            names.add(js.text(k + 1))
                    if names:
                        for k in range(body + 1, body_end):
                            if js.words(k, k + 2) == ("this", "."):
                                query_vars[k] = names
                    j = body_end
            j = js.closes.get(j, j) + 1
        if not methods:
            continue
        for j in range(start + 1, end):
            if js.words(j, j + 2) != ("this", ".") or (name := js.text(j + 2)) not in methods:
                continue
            base = base_fields.get(methods[name], "")
            opening = js.call_opening(j + 3)
            if opening < 0:
                continue
            args = js.parts(opening)
            url = js.literal(args[0], template=True) if args else None
            if not base.startswith("/") or not url or not (path := url.literal(template=True)) or not path.startswith("/"):
                continue
            method = "GET"
            if len(args) > 1:
                fields = js.properties(args[1][0])
                verb = js.literal(fields.get("method", (0, 0)))
                if verb:
                    method = (verb.literal() or "").upper()
                elif "method" in fields or js.text(args[1][0]) != "{":
                    method = None
            if names := query_vars.get(j):
                match = re.search(r"\$\{([\w$]+)\}$", path)
                if match and match[1] in names:
                    path = path[:match.start()]
            calls.append((js.tokens[j], url, join_url_prefix(base, path), method))
    return calls


def _api_host(url: str) -> str:
    if not _ABSOLUTE_URL.match(url):
        return ""
    try:
        return urlsplit(url).hostname or ""
    except ValueError:
        return ""


def _configured_http_calls(
    js: JSSource, wrappers: dict[str, HttpWrapper], rel: str, fp: str, cache: FileCache,
    literals: LiteralPositions, *, include_enclosing_fn: bool,
) -> list[ApiCall]:
    calls = []
    for i, token in enumerate(js.tokens):
        rule = wrappers.get(token.text)
        if rule is None or js.text(i - 1) in (".", "new", "function"):
            continue
        # Optional invocation of the imported function uses the same arguments.
        start = i + 3 if js.words(i + 1, i + 3) == ("?", ".") else i + 1
        opening = js.call_opening(start)
        if opening < 0 or js.text(js.closes[opening] + 1) == "{":
            continue
        args = js.parts(opening)
        spread = next(
            (index for index, (start, _) in enumerate(args) if js.words(start, start + 3) == (".", ".", ".")),
            len(args),
        )
        values = {}
        for kind, index in (("method", rule.method_arg), ("path", rule.path_arg)):
            spans = args[index:index + 1] if index < spread else args[spread:]
            for start, end in spans:
                for arg in js.tokens[start:end]:
                    if arg.literal(template=True) is not None:
                        literals.setdefault(arg.line, set()).add(arg.column)
            if index < spread and (value := js.literal(args[index])):
                values[kind] = value.literal()
        verb = values.get("method") or ""
        method = verb.upper() if re.fullmatch(r"[A-Za-z]+", verb) else None
        raw = values.get("path") or ""
        norm = host = ""
        if "\\" not in raw and not any(char.isspace() for char in raw):
            if raw.startswith("/") and not raw.startswith("//"):
                norm = normalize_api_path(raw)
            elif raw.startswith(("http://", "https://", "//")) and (host := _api_host(raw)):
                norm = normalize_api_path(urlsplit(raw).path)
        unresolved = tuple(kind for kind, value in (("method", method), ("path", norm)) if not value)
        calls.append(ApiCall(
            raw=raw if norm else "",
            norm=norm,
            method=method,
            file=rel,
            line=token.line,
            via="call",
            enclosing_fn=js_fn_at(fp, token.line, cache) if include_enclosing_fn else "",
            is_relative=not host,
            host=host,
            wrapper=token.text,
            unresolved_arguments=unresolved,
        ))
    return calls


def _module_literals(js: JSSource) -> LiteralPositions:
    out: LiteralPositions = {}
    for i, token in enumerate(js.tokens):
        if not token.text.startswith(("'./", '"./', "'../", '"../')):
            continue
        if (
            js.text(i - 1) in ("from", "import")
            or js.words(i - 2, i) in (("require", "("), ("import", "("))
        ):
            out.setdefault(token.line, set()).add(token.column)
    return out


def has_js_api_signal(src: str, api_prefixes: tuple[str, ...]) -> bool:
    """Cheap file-level check for any API prefix, Axios usage, or class fetch wrapper."""
    return (
        any(p in src for p in api_prefixes)
        or "axios" in src
        or ("class " in src and "fetch" in src and "${this." in src)
    )


def extract_api_calls_from_lines(
    lines: list[str],
    rel: str,
    fp: str,
    cache: FileCache,
    api_prefixes: tuple[str, ...],
    is_js_file: bool,
    *,
    include_enclosing_fn: bool = True,
    route_literals: LiteralPositions | None = None,
    imported: AxiosClients | None = None,
    http_wrappers: dict[str, HttpWrapper] | None = None,
) -> list[ApiCall]:
    """Extract fetch, Axios, and other API URL references from JavaScript or HTML."""
    call_pat, str_pat = _compile_api_pats(api_prefixes)
    out: list[ApiCall] = []
    client_literals: LiteralPositions = {}
    module_literals: LiteralPositions = {}
    if is_js_file:
        is_vue = rel.endswith(".vue")
        src = "\n".join(lines) if is_vue else cache.read_text(fp)
        has_prefix = any(p in src for p in api_prefixes)
        has_axios = bool(imported) or "axios" in src
        has_wrappers = "class " in src and "fetch" in src and "${this." in src
        has_modules = has_prefix and "./" in src and any(word in src for word in ("import", "export", "require"))
        if not (has_prefix or has_axios or has_wrappers or http_wrappers):
            return out
        if has_axios or has_modules or has_wrappers or http_wrappers:
            js = JSSource(src) if is_vue else cache.read_js(fp)
            if has_modules:
                module_literals = _module_literals(js)
            calls = []
            if has_axios:
                calls, client_literals = _axios_calls(js, route_literals, imported)
            if has_wrappers:
                for token, url, path, method in _class_request_calls(js):
                    client_literals.setdefault(url.line, set()).add(url.column)
                    calls.append((token, path, method))
            for token, raw, method in calls:
                idx = _find_prefix_idx(raw, api_prefixes)
                if idx < 0:
                    continue
                path = raw[idx:]
                out.append(ApiCall(
                    raw=raw if _ABSOLUTE_URL.match(raw) else path,
                    norm=normalize_api_path(path),
                    method=method,
                    file=rel,
                    line=token.line,
                    via="call",
                    enclosing_fn=js_fn_at(fp, token.line, cache) if include_enclosing_fn else "",
                    is_relative=not _ABSOLUTE_URL.match(raw) and not raw.startswith("${"),
                    dynamic="${" in raw,
                    host=_api_host(raw),
                    origin_dynamic=raw.startswith("${"),
                ))
            if http_wrappers:
                out.extend(_configured_http_calls(
                    js, http_wrappers, rel, fp, cache, client_literals, include_enclosing_fn=include_enclosing_fn,
                ))
        if not has_prefix:
            return sorted(out, key=lambda call: call.line) if http_wrappers else out
    in_block = False
    single_prefix = api_prefixes[0] if len(api_prefixes) == 1 else None
    for lineno, raw_line in enumerate(lines, 1):
        if not in_block and "//" not in raw_line and "/*" not in raw_line:
            line = raw_line
        else:
            line, in_block = strip_js_comments(raw_line, in_block)
        if single_prefix is not None:
            if single_prefix not in line:
                continue
        elif not any(p in line for p in api_prefixes):
            continue
        call_matches: dict[int, re.Match[str]] = {}
        raw_refs: list[tuple[str, int, str]] = []
        spans: list[tuple[int, int]] = []
        for m in call_pat.finditer(line):
            start = m.start()
            call_matches[start] = m
            raw_refs.append((m.group(1), start, "call"))
            spans.append(m.span(1))
        for m in str_pat.finditer(line):
            if spans and any(a <= m.start(1) < b for a, b in spans):
                continue
            raw_refs.append((m.group(1), m.start(), "ref"))
        for raw_cand, start, via in raw_refs:
            idx = _find_prefix_idx(raw_cand, api_prefixes)
            if idx < 0:
                continue
            path = raw_cand[idx:]
            if via == "call" and start in call_matches:
                lit_start = call_matches[start].start(1) - 1
            elif via == "ref":
                lit_start = start
            else:
                lit_start = -1
            if (
                lit_start in client_literals.get(lineno, ())
                or lit_start in module_literals.get(lineno, ())
                or (route_literals and lit_start in route_literals.get(lineno, ()))
            ):
                continue
            dyn = _concat_url(line, lit_start) if lit_start >= 0 else None
            method = _infer_fetch_method(lines, lineno - 1, start) if via == "call" else None
            vm = _VERB_PREFIX_PAT.search(line[:lit_start]) if lit_start >= 0 else None
            if vm:
                method = vm.group(1)
            if dyn is not None:
                idx = _find_prefix_idx(dyn, api_prefixes)
                if idx < 0:
                    continue
                path = dyn[idx:]
            shown = path
            is_rel = True
            host = ""
            origin_dynamic = False
            if via == "ref":
                if _PATH_COMPARISON_PAT.search(line, 0, lit_start):
                    via = "path_ref"
                if ("//" in line or "${" in line) and (literal := str_pat.match(line, lit_start)):
                    raw_ref = literal.group(1)
                    host = _api_host(raw_ref)
                    origin_dynamic = raw_ref.startswith("${")
                    is_rel = not host and not origin_dynamic
                    if _ABSOLUTE_URL.match(raw_ref):
                        shown = raw_ref
            if via == "call" and start in call_matches:
                m = call_matches[start]
                raw_full = m.group(1)
                host = _api_host(raw_full)
                callee = line[start:m.start(1)].partition("(")[0].rsplit(".", 1)[-1]
                if callee in _PATH_PREDICATES:
                    via, method = "path_ref", None
                full_call = m.group(0)
                prefix_part = full_call[: full_call.find(raw_full)] if raw_full in full_call else ""
                origin_dynamic = raw_full.startswith("${") or "+" in prefix_part
                is_rel = not host and not origin_dynamic
                if _ABSOLUTE_URL.match(raw_full):
                    shown = raw_full
            if dyn is not None and _ABSOLUTE_URL.match(dyn):
                shown = dyn
            out.append(
                ApiCall(
                    raw=shown,
                    norm=normalize_api_path(path),
                    method=method,
                    file=rel,
                    line=lineno,
                    via=via,
                    enclosing_fn=js_fn_at(fp, lineno, cache) if (is_js_file and include_enclosing_fn) else "",
                    is_relative=is_rel,
                    dynamic=dyn is not None,
                    host=host,
                    origin_dynamic=origin_dynamic,
                )
            )
    return sorted(out, key=lambda call: call.line) if client_literals or http_wrappers else out


def outline_js_hooks(
    lines: list[str],
    rel: str,
    fp: str,
    cache: FileCache,
    api_prefixes: tuple[str, ...],
    route_literals: LiteralPositions,
) -> list[str]:
    """Summarize requests and direct DOM listener registrations in this file."""
    if not rel.endswith(".vue"):
        # Lexer positions are relative to LF lines, including inside Unicode string literals.
        lines = cache.read_text(fp).split("\n")
    prefixes = (*api_prefixes, "/")
    requests = [
        call for call in extract_api_calls_from_lines(
            lines, rel, fp, cache, prefixes, is_js_file=True, include_enclosing_fn=False,
            route_literals=route_literals,
        )
        if call.via == "call" and call.method
    ]
    hooks: list[str] = []
    linked: set[tuple[int, str | None, str]] = set()
    if any("addEventListener" in line for line in lines):
        js = JSSource("\n".join(lines)) if rel.endswith(".vue") else cache.read_js(fp)
        for index, token in enumerate(js.tokens):
            if token.text not in ("getElementById", "querySelector"):
                continue
            opening = js.call_opening(index + 1)
            if opening < 0 or js.closes[opening] != opening + 2:
                continue
            selector = js.tokens[opening + 1].literal()
            if not selector:
                continue
            if token.text == "getElementById":
                selector = f"#{selector}"
            if not re.fullmatch(r"#[A-Za-z][\w-]*", selector):
                continue
            after = js.closes[opening] + 1
            if js.text(after) == "?":
                after += 1
            if js.words(after, after + 3) != (".", "addEventListener", "("):
                continue
            args = js.parts(after + 2)
            if len(args) < 2 or not (event := js.literal(args[0])):
                continue
            start, end = args[1]
            if end == start + 1 and is_identifier(js.text(start)):
                hooks.append(f"{selector} -> {js.text(start)}()")
                continue
            if js.text(start) not in {"(", "async", "function"} and js.text(start + 1) != "=>":
                continue
            first, last = js.tokens[start], js.tokens[end - 1]
            callback = lines[first.line - 1 : last.line]
            callback[-1] = callback[-1][: last.column + len(last.text)]
            callback[0] = callback[0][first.column :]
            targets = [
                call for call in extract_api_calls_from_lines(
                    callback, rel, fp, cache, prefixes, is_js_file=False, include_enclosing_fn=False,
                )
                if call.via == "call" and call.method
            ]
            if not targets:
                hooks.append(f"{selector} -> {event.literal()}")
            for call in targets:
                linked.add((first.line + call.line - 1, call.method, call.raw))
                hooks.append(f"{selector} -> {call.method} {call.raw}")
    hooks.extend(
        f"-> {call.method} {call.raw}" for call in requests
        if (call.line, call.method, call.raw) not in linked
    )
    return list(dict.fromkeys(hooks))


def find_js_symbols(
    query: str,
    files: list[str],
    root: Path,
    cache: FileCache,
    limit: int = DEFAULT_OUTPUT_LIMIT,
    exclude_keys: set[str] | None = None,
    exact: bool = False,
    case_sensitive: bool = False,
    covered_locs: set[tuple[str, int]] | None = None,
    api_prefixes: tuple[str, ...] = DEFAULT_API_PREFIXES,
) -> dict[str, Any]:
    """Search JS/TS/HTML files for function defs, calls, property reads, object keys, and string literals."""
    from code_map.parsers.typescript import match_multiline_ts_arrow, ts_def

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
        is_vue = fp.endswith(".vue")
        is_ts = is_vue or fp.endswith(TS_EXTS)
        is_js_like = is_ts or fp.endswith(JS_EXTS)
        lines = vue_script_lines(cache.read_text(fp)) if is_vue else cache.read_lines(fp)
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
        call_pat = re.compile(r"""(?<![\w$])(""" + "|".join(re.escape(n) for n in sorted(names)) + r""")\s*\(""")
        def_names_by_loc: dict[tuple[str, int], set[str]] = defaultdict(set)
        for d in defs:
            def_names_by_loc[(d["file"], d["line"])].add(d["name"])
        for fp in files:
            rel = rel_path(fp, root)
            is_vue = fp.endswith(".vue")
            is_js_like = is_vue or fp.endswith(JS_TS_EXTS)
            in_block = False
            scan_lines = vue_script_lines(cache.read_text(fp)) if is_vue else cache.read_lines(fp)
            for lineno, raw_line in enumerate(scan_lines, 1):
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

    trunc: dict[str, int] = {}
    props_lim = sub_limit(limit, 60)
    return {
        "definitions": cap_results(defs, limit, "js_defs", trunc, q=q, raw_query=query, match_short=False),
        "calls": cap_results(calls, limit, "js_calls", trunc, q=q, raw_query=query, match_short=False),
        "str_refs": cap_results(str_refs, limit, "js_str_refs", trunc, q=q, raw_query=query, match_short=False),
        "props": cap_results(props, props_lim, "js_props", trunc, q=q, raw_query=query, match_short=False),
        "obj_keys": cap_results(obj_keys, limit, "js_obj_keys", trunc, q=q, raw_query=query, match_short=False),
        "truncated": trunc,
    }


_WINDOW_ASSIGN_PAT = re.compile(r"""\bwindow\.([A-Za-z_][A-Za-z0-9_]*)\s*=(?!=)""")
_WINDOW_INLINE_EV_PAT = re.compile(r"""\bon[a-z]+\s*=\s*["'][^"']*?\b([A-Za-z_][A-Za-z0-9_]*)\(""", re.I)
_WINDOW_WORD_PAT = re.compile(r"[A-Za-z_$][\w$]*")
_WINDOW_READ_PAT = re.compile(r"\bwindow\.([A-Za-z_$][\w$]*)")
_WINDOW_BARE_PAT = re.compile(r"(?<![\w$.])([A-Za-z_$][\w$]*)")
_WINDOW_DECL_PAT = re.compile(r"(?:\bfunction\s*\*?\s*|\b(?:const|let|var)\s+)([A-Za-z_$][\w$]*)")


@lru_cache(maxsize=1)
def _window_summary_digest() -> str:
    h = hashlib.sha256()
    for pat in (
        _WINDOW_ASSIGN_PAT,
        _WINDOW_INLINE_EV_PAT,
        _WINDOW_WORD_PAT,
        _WINDOW_READ_PAT,
        _WINDOW_BARE_PAT,
        _WINDOW_DECL_PAT,
    ):
        h.update(f"{pat.flags}:{pat.pattern}\0".encode())
    return h.hexdigest()


def _has_io_error(cache: FileCache, fp: str) -> bool:
    return bool(cache.diagnostics) and any(d.code == "IO001" and d.file == fp for d in cache.diagnostics)


def _cached_js_window_summary(fp: str, src: str, cache: FileCache) -> tuple[list[str], list[str], dict[str, int]]:
    """Return per-file (window_reads, inline_calls, bare_minus_decl) for window_used resolution."""
    entry = cache.window_summary_entry(fp, "js", _window_summary_digest())
    if entry is not None and not _has_io_error(cache, fp):
        entry_path, meta = entry
        try:
            stored_meta, payload = json.loads(entry_path.read_bytes())
            if (
                stored_meta == meta
                and isinstance(payload, list)
                and len(payload) == 3
                and isinstance(payload[0], list)
                and all(isinstance(x, str) for x in payload[0])
                and isinstance(payload[1], list)
                and all(isinstance(x, str) for x in payload[1])
                and isinstance(payload[2], dict)
                and all(isinstance(k, str) and type(v) is int for k, v in payload[2].items())
            ):
                return payload[0], payload[1], payload[2]
        except (OSError, ValueError, TypeError, RecursionError):
            pass

    js_no_assign = _WINDOW_ASSIGN_PAT.sub("", src)
    inline_calls = sorted(set(_WINDOW_INLINE_EV_PAT.findall(src)))
    window_reads = sorted(set(_WINDOW_READ_PAT.findall(js_no_assign)))
    bare_minus_decl: Counter[str] = Counter(_WINDOW_BARE_PAT.findall(js_no_assign))
    bare_minus_decl.subtract(_WINDOW_DECL_PAT.findall(js_no_assign))
    diff = {k: v for k, v in bare_minus_decl.items() if v}

    if entry is not None and not _has_io_error(cache, fp):
        entry_path, meta = entry
        try:
            atomic_write_text(
                entry_path,
                json.dumps([meta, [window_reads, inline_calls, diff]], separators=(",", ":")),
                fsync=False,
            )
        except OSError:
            pass
    return window_reads, inline_calls, diff


def _cached_html_window_words(fp: str, src: str, cache: FileCache) -> list[str]:
    """Return sorted unique identifier words in an HTML file for window_used resolution."""
    entry = cache.window_summary_entry(fp, "html", _window_summary_digest())
    if entry is not None and not _has_io_error(cache, fp):
        entry_path, meta = entry
        try:
            stored_meta, payload = json.loads(entry_path.read_bytes())
            if (
                stored_meta == meta
                and isinstance(payload, list)
                and all(isinstance(x, str) for x in payload)
            ):
                return payload
        except (OSError, ValueError, TypeError, RecursionError):
            pass

    words = sorted(set(_WINDOW_WORD_PAT.findall(src)))
    if entry is not None and not _has_io_error(cache, fp):
        entry_path, meta = entry
        try:
            atomic_write_text(
                entry_path,
                json.dumps([meta, words], separators=(",", ":")),
                fsync=False,
            )
        except OSError:
            pass
    return words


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
    route_literals: dict[str, LiteralPositions] | None = None,
    hono_files: set[str] | None = None,
    axios_imports: dict[str, AxiosClients] | None = None,
    http_imports: ImportedHttpWrappers | None = None,
) -> LayerFacts:
    """Extract JS API calls, DOM wiring, window global usage, and env reads."""
    facts = LayerFacts()
    need_full = mode == "check"
    need_find_or_check = mode in ("check", "find")
    env_files = set(non_vendor_js) if need_find_or_check else set()
    collect_js_defs = bool(config.duplicate_helpers.js) and need_full
    def_pats = (
        [
            re.compile(r"""window\.([a-zA-Z_][a-zA-Z0-9_]*)\s*="""),
            re.compile(r"""(?:async\s+)?function\s+([a-zA-Z_][a-zA-Z0-9_]*)\s*\("""),
        ]
        if need_full
        else ()
    )

    for fp in js_files:
        rel = rel_path(fp, root)
        src = cache.read_text(fp)
        lines = cache.read_lines(fp)
        if fp in env_files:
            for key, locs in extract_js_env_reads(
                src, rel, include_hono_c_env=hono_files is not None and rel in hono_files,
            ).items():
                facts.env_reads.setdefault(key, []).extend(locs)
        imported = axios_imports.get(rel) if axios_imports else None
        wrappers = http_imports.get(rel) if http_imports else None
        if need_find_or_check and (imported or wrappers or has_js_api_signal(src, config.api_prefixes)):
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
        for lineno, line in enumerate(lines, 1):
            if "id" in line:
                for el_id in iter_dom_defs(line):
                    facts.dom_defs.setdefault(el_id, []).append(Location(rel, lineno))
            if need_find_or_check and (
                "getElementById" in line or "querySelector" in line or "$(" in line or "jQuery(" in line
            ):
                line_dom_ids: list[str] = []
                for pat in DOM_REF_PATS:
                    for el_id in pat.findall(line):
                        facts.dom_refs.setdefault(el_id, []).append(Location(rel, lineno))
                        line_dom_ids.append(el_id)
                if len(set(line_dom_ids)) >= 2 and ("||" in line or "??" in line):
                    facts.dom_fallback_groups[(rel, lineno)] = tuple(dict.fromkeys(line_dom_ids))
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

    # Window global usage (per-file summaries aggregated cross-file on every run)
    for fp in non_vendor_js + html_files:
        rel = rel_path(fp, root)
        src = cache.read_text(fp)
        if "window." not in src:
            continue
        for lineno, line in enumerate(cache.read_lines(fp), 1):
            if "window." in line:
                for fn in _WINDOW_ASSIGN_PAT.findall(line):
                    facts.window_defs.setdefault(fn, []).append(Location(rel, lineno))

    if facts.window_defs:
        html_words: set[str] = set()
        window_reads: set[str] = set()
        js_inline_calls: set[str] = set()
        bare_minus_decl: Counter[str] = Counter()
        for fp in html_files:
            html_words.update(_cached_html_window_words(fp, cache.read_text(fp), cache))
        for fp in non_vendor_js:
            reads, inline_calls, diff = _cached_js_window_summary(fp, cache.read_text(fp), cache)
            window_reads.update(reads)
            js_inline_calls.update(inline_calls)
            bare_minus_decl.update(diff)
        for fn in facts.window_defs:
            if (
                fn in html_words
                or fn in window_reads
                or bare_minus_decl[fn] > 0
                or fn in js_inline_calls
            ):
                facts.window_used.add(fn)

    return facts
