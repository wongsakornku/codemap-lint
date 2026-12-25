"""Lexical analysis, outlines, symbol search, and environment reads for Rust."""
from __future__ import annotations

import re
from collections.abc import Iterator
from pathlib import Path
from typing import NamedTuple

from code_map.core.cache import FileCache
from code_map.core.models import LayerFacts, Location, OutlineItem
from code_map.discovery import rel_path

_DELIMITERS = {"(": ")", "[": "]", "{": "}"}
_IDENT_RE = re.compile(r"^(?:r#)?[A-Za-z_][A-Za-z0-9_]*$")
_RUST_ESCAPE_RE = re.compile(r"""\\([nrt\\"'0]|x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]{1,6}\})""")
_SIMPLE_ESCAPES = {
    "n": "\n",
    "r": "\r",
    "t": "\t",
    "\\": "\\",
    '"': '"',
    "'": "'",
    "0": "\0",
}
_RUST_NON_CALLS: frozenset[str] = frozenset(
    {
        "if",
        "while",
        "for",
        "match",
        "loop",
        "return",
        "fn",
        "let",
        "mut",
        "pub",
        "struct",
        "enum",
        "trait",
        "impl",
        "mod",
        "use",
        "where",
        "async",
        "await",
        "move",
        "unsafe",
        "extern",
        "type",
        "const",
        "static",
        "ref",
        "in",
        "as",
        "else",
        "break",
        "continue",
        "crate",
        "super",
        "self",
        "Self",
        "macro_rules",
    }
)
_ITEM_QUALIFIERS: frozenset[str] = frozenset({"async", "unsafe", "default"})
_ENV_FN_NAMES: frozenset[str] = frozenset({"var", "var_os"})
_ENV_MACROS: frozenset[str] = frozenset({"env", "option_env"})


def is_rust_identifier(word: str) -> bool:
    return bool(word) and _IDENT_RE.match(word) is not None


def _is_ident_start(ch: str) -> bool:
    return ch == "_" or ("a" <= ch <= "z") or ("A" <= ch <= "Z")


def _is_ident_part(ch: str) -> bool:
    return _is_ident_start(ch) or ("0" <= ch <= "9")


def _decode_escape(match: re.Match[str]) -> str:
    val = match.group(1)
    if val in _SIMPLE_ESCAPES:
        return _SIMPLE_ESCAPES[val]
    if val.startswith("x"):
        return chr(int(val[1:], 16))
    if val.startswith("u{"):
        hex_part = val[2:-1].replace("_", "")
        if not hex_part:
            return match.group(0)
        num = int(hex_part, 16)
        if num <= 0x10FFFF and not 0xD800 <= num <= 0xDFFF:
            return chr(num)
    return match.group(0)


def _strip_raw_string(text: str) -> str | None:
    i = 0
    n = len(text)
    if text.startswith(("br", "cr")):
        i = 2
    elif text.startswith("r"):
        i = 1
    else:
        return None
    hashes = 0
    while i < n and text[i] == "#":
        hashes += 1
        i += 1
    if i >= n or text[i] != '"':
        return None
    start = i + 1
    suffix = '"' + ("#" * hashes)
    if len(text) < start + len(suffix) or not text.endswith(suffix):
        return None
    return text[start : len(text) - len(suffix)]


class RustToken(NamedTuple):
    text: str
    line: int

    def string(self) -> str | None:
        text = self.text
        if len(text) < 2:
            return None
        raw = _strip_raw_string(text)
        if raw is not None:
            return raw
        if text.startswith('"') and text.endswith('"'):
            return _RUST_ESCAPE_RE.sub(_decode_escape, text[1:-1])
        if text.startswith(('b"', 'c"')) and text.endswith('"') and len(text) >= 3:
            return _RUST_ESCAPE_RE.sub(_decode_escape, text[2:-1])
        return None


class RustDeclaration(NamedTuple):
    kind: str
    name: str
    start: int
    end: int
    name_index: int


class RustUse(NamedTuple):
    path: str
    alias: str
    line: int


_RUST_TOKEN_RE = re.compile(
    r"(?P<comment>//[^\n]*)"
    r"|(?P<block>/\*)"
    r'|(?P<raw>(?:[bc])?r#*")'
    r'|(?P<str>(?:[bc])?"(?:\\[\s\S]|[^"\\])*(?:"|\Z))'
    r"|b?'(?:\\[\s\S](?:\\[\s\S]|[^'\\\n])*'|[^'\\\n]')"
    r"|'[A-Za-z_][A-Za-z0-9_]*"
    r"|r#[A-Za-z_][A-Za-z0-9_]*"
    r"|[A-Za-z_][A-Za-z0-9_]*"
    r"|[0-9](?:[A-Za-z0-9_]|\.(?!\.))*"
    r"|::|->|=>"
    r"|[^ \t\r\n]"
)


def _tokenize_rust(source: str) -> tuple[list[RustToken], dict[int, int]]:
    tokens: list[RustToken] = []
    closes: dict[int, int] = {}
    stack: list[tuple[str, int]] = []
    tokens_append = tokens.append
    delims_get = _DELIMITERS.get
    stack_append = stack.append
    stack_pop = stack.pop
    token_cls = RustToken
    finditer = _RUST_TOKEN_RE.finditer
    find = source.find
    next_nl = find("\n")
    n = len(source)
    line = 1
    pos = 0

    while pos < n:
        restarted = False
        for match in finditer(source, pos):
            kind = match.lastgroup
            if kind == "comment":
                continue
            start = match.start()
            while 0 <= next_nl < start:
                line += 1
                next_nl = find("\n", next_nl + 1)
            if kind == "block":
                depth = 1
                j = match.end()
                while j < n and depth > 0:
                    next_open = find("/*", j)
                    next_close = find("*/", j)
                    if next_close == -1:
                        j = n
                        break
                    if next_open != -1 and next_open < next_close:
                        depth += 1
                        j = next_open + 2
                    else:
                        depth -= 1
                        j = next_close + 2
                pos = j
                restarted = True
                break
            if kind == "raw":
                raw_prefix = match[0]
                hashes = raw_prefix.count("#")
                closing = '"' + ("#" * hashes)
                end = find(closing, match.end())
                end = n if end == -1 else end + len(closing)
                tokens_append(token_cls(source[start:end], line))
                pos = end
                restarted = True
                break
            value = match[0]
            index = len(tokens)
            tokens_append(token_cls(value, line))
            if kind is None:
                closer = delims_get(value)
                if closer is not None:
                    stack_append((closer, index))
                elif stack and value == stack[-1][0]:
                    closes[stack_pop()[1]] = index
        if not restarted:
            break

    return tokens, closes


class RustSource:
    def __init__(self, source: str) -> None:
        self.tokens, self.closes = _tokenize_rust(source)

    @classmethod
    def from_tokens(cls, tokens: list[RustToken], closes: dict[int, int]) -> RustSource:
        rs = cls.__new__(cls)
        rs.tokens, rs.closes = tokens, closes
        return rs

    def text(self, index: int) -> str:
        if 0 <= index < len(self.tokens):
            return self.tokens[index].text
        return ""

    def line(self, index: int) -> int:
        if 0 <= index < len(self.tokens):
            return self.tokens[index].line
        return 0

    def string(self, start: int, end: int | None = None) -> str | None:
        stop = start + 1 if end is None else end
        if stop == start + 1 and 0 <= start < len(self.tokens):
            return self.tokens[start].string()
        return None

    def parts(self, open_index: int) -> list[tuple[int, int]]:
        """Split a balanced (...), [...], or {...} group on top-level commas."""
        if open_index not in self.closes:
            return []
        end = self.closes[open_index]
        out: list[tuple[int, int]] = []
        start = open_index + 1
        i = start
        angle_depth = 0
        while i < end:
            tok = self.tokens[i].text
            if tok in _DELIMITERS and i in self.closes:
                i = self.closes[i] + 1
                continue
            if tok == "<":
                angle_depth += 1
            elif tok == ">" and angle_depth > 0:
                angle_depth -= 1
            elif tok == "," and angle_depth == 0:
                if i > start:
                    out.append((start, i))
                start = i + 1
            i += 1
        if end > start:
            out.append((start, end))
        return out

    def _skip_generics(self, idx: int, stop: int) -> int:
        """Skip balanced <...> generic parameters starting at idx."""
        if idx >= stop or self.text(idx) != "<":
            return idx
        depth = 0
        i = idx
        while i < stop:
            t = self.text(i)
            if t == "<":
                depth += 1
            elif t == ">":
                depth -= 1
                if depth == 0:
                    return i + 1
            elif t in ("{", ";"):
                return idx
            elif t in _DELIMITERS and i in self.closes:
                i = self.closes[i] + 1
                continue
            i += 1
        return idx

    def _find_block_or_semi(self, idx: int, stop: int) -> tuple[int | None, int]:
        """Scan forward from idx to the first top-level '{' or ';'. Returns (brace_idx_or_None, end_idx)."""
        tokens = self.tokens
        closes = self.closes
        limit = min(stop, len(tokens))
        i = idx
        while i < limit:
            t = tokens[i].text
            if t == "{":
                return i, closes.get(i, i)
            if t == ";":
                return None, i
            if t in ("(", "[") and i in closes:
                i = closes[i] + 1
                continue
            i += 1
        return None, min(stop - 1, len(tokens) - 1) if stop > 0 else 0

    def _parse_type_name(self, idx: int, stop: int) -> tuple[str, int, int]:
        """Parse a possibly qualified type name (e.g., foo::Bar<T>) returning (base_name, name_idx, next_idx)."""
        tokens = self.tokens
        limit = min(stop, len(tokens))
        i = idx
        last_name = ""
        last_name_idx = idx
        while i < limit:
            t = tokens[i].text
            if t == "&":
                i += 1
                if i < limit and tokens[i].text.startswith("'"):
                    i += 1
                if i < limit and tokens[i].text == "mut":
                    i += 1
                continue
            if t in ("crate", "super", "self") or is_rust_identifier(t):
                last_name = t
                last_name_idx = i
                i += 1
                if i < limit and tokens[i].text == "::":
                    i += 1
                    continue
                if i < limit and tokens[i].text == "<":
                    i = self._skip_generics(i, stop)
                break
            break
        return last_name, last_name_idx, i

    def _skip_prefixes(self, idx: int, stop: int) -> int:
        tokens = self.tokens
        closes = self.closes
        limit = min(stop, len(tokens))
        i = idx
        while i < limit:
            t = tokens[i].text
            if t == "#" and i + 1 < limit:
                nxt = tokens[i + 1].text
                if nxt == "[" and (i + 1) in closes:
                    i = closes[i + 1] + 1
                    continue
                if nxt == "!" and i + 2 < limit and tokens[i + 2].text == "[" and (i + 2) in closes:
                    i = closes[i + 2] + 1
                    continue
            if t == "pub":
                i += 1
                if i < limit and tokens[i].text == "(" and i in closes:
                    i = closes[i] + 1
                continue
            if t == "const":
                if i + 1 < limit and tokens[i + 1].text in ("fn", "unsafe"):
                    i += 1
                    continue
                break
            if t in _ITEM_QUALIFIERS:
                i += 1
                continue
            if t == "extern":
                i += 1
                if i < limit and tokens[i].string() is not None:
                    i += 1
                continue
            break
        return i

    def declarations(self) -> Iterator[RustDeclaration]:
        yield from self._scan_decls(0, len(self.tokens), owner=None)

    def _scan_decls(self, start: int, stop: int, owner: str | None) -> Iterator[RustDeclaration]:
        tokens = self.tokens
        closes = self.closes
        limit = min(stop, len(tokens))
        i = start
        while i < limit:
            decl_start = i
            j = self._skip_prefixes(i, limit)
            if j >= limit:
                break
            tok = tokens[j].text
            # Track the first non-attribute token line as decl start
            item_start = self._skip_attributes(i, limit)
            if item_start >= limit:
                break

            if tok == "fn" and j + 1 < limit and is_rust_identifier(tokens[j + 1].text):
                name_idx = j + 1
                fn_name = tokens[name_idx].text
                _, end_idx = self._find_block_or_semi(name_idx + 1, limit)
                kind = "method" if owner else "fn"
                full_name = f"{owner}::{fn_name}" if owner else fn_name
                yield RustDeclaration(kind, full_name, item_start, end_idx, name_idx)
                i = end_idx + 1
                continue

            if tok == "struct" and j + 1 < limit and is_rust_identifier(tokens[j + 1].text):
                name_idx = j + 1
                _, end_idx = self._find_block_or_semi(name_idx + 1, limit)
                yield RustDeclaration("struct", tokens[name_idx].text, item_start, end_idx, name_idx)
                i = end_idx + 1
                continue

            if tok == "enum" and j + 1 < limit and is_rust_identifier(tokens[j + 1].text):
                name_idx = j + 1
                _, end_idx = self._find_block_or_semi(name_idx + 1, limit)
                yield RustDeclaration("enum", tokens[name_idx].text, item_start, end_idx, name_idx)
                i = end_idx + 1
                continue

            if tok == "trait" and j + 1 < limit and is_rust_identifier(tokens[j + 1].text):
                name_idx = j + 1
                trait_name = tokens[name_idx].text
                brace_idx, end_idx = self._find_block_or_semi(name_idx + 1, limit)
                yield RustDeclaration("trait", trait_name, item_start, end_idx, name_idx)
                if brace_idx is not None and end_idx > brace_idx:
                    yield from self._scan_decls(brace_idx + 1, end_idx, owner=trait_name)
                i = end_idx + 1
                continue

            if tok == "impl":
                k = self._skip_generics(j + 1, limit)
                first_name, first_idx, after_first = self._parse_type_name(k, limit)
                if after_first < limit and tokens[after_first].text == "for":
                    target_start = after_first + 1
                    second_name, second_idx, after_second = self._parse_type_name(target_start, limit)
                    impl_name = f"{first_name} for {second_name}" if (first_name and second_name) else (second_name or first_name)
                    owner_name = second_name or first_name
                    name_idx = second_idx if second_name else first_idx
                    scan_from = after_second
                else:
                    impl_name = first_name
                    owner_name = first_name
                    name_idx = first_idx
                    scan_from = after_first
                brace_idx, end_idx = self._find_block_or_semi(scan_from, limit)
                if owner_name and brace_idx is not None:
                    yield RustDeclaration("impl", impl_name, item_start, end_idx, name_idx)
                    if end_idx > brace_idx:
                        yield from self._scan_decls(brace_idx + 1, end_idx, owner=owner_name)
                i = max(end_idx, decl_start) + 1
                continue

            if tok == "mod" and j + 1 < limit and is_rust_identifier(tokens[j + 1].text):
                name_idx = j + 1
                mod_name = tokens[name_idx].text
                brace_idx, end_idx = self._find_block_or_semi(name_idx + 1, limit)
                yield RustDeclaration("mod", mod_name, item_start, end_idx, name_idx)
                if brace_idx is not None and end_idx > brace_idx:
                    yield from self._scan_decls(brace_idx + 1, end_idx, owner=None)
                i = end_idx + 1
                continue

            if tok == "type" and j + 1 < limit and is_rust_identifier(tokens[j + 1].text):
                name_idx = j + 1
                _, end_idx = self._find_block_or_semi(name_idx + 1, limit)
                yield RustDeclaration("type", tokens[name_idx].text, item_start, end_idx, name_idx)
                i = end_idx + 1
                continue

            if tok in ("const", "static") and owner is None:
                k = j + 1
                if tok == "static" and k < limit and tokens[k].text == "mut":
                    k += 1
                if k < limit and is_rust_identifier(tokens[k].text):
                    _, end_idx = self._find_block_or_semi(k + 1, limit)
                    yield RustDeclaration(tok, tokens[k].text, item_start, end_idx, k)
                    i = end_idx + 1
                    continue

            if tok == "macro_rules" and j + 2 < limit and tokens[j + 1].text == "!" and is_rust_identifier(tokens[j + 2].text):
                name_idx = j + 2
                end_idx = name_idx + 1
                if end_idx < limit and tokens[end_idx].text in _DELIMITERS and end_idx in closes:
                    end_idx = closes[end_idx]
                yield RustDeclaration("macro", tokens[name_idx].text, item_start, end_idx, name_idx)
                i = end_idx + 1
                continue

            # Skip balanced groups or advance
            if j in closes:
                i = closes[j] + 1
            else:
                i = max(j, decl_start) + 1

    def _skip_attributes(self, idx: int, stop: int) -> int:
        i = idx
        while i < stop and self.text(i) == "#":
            if i + 1 < stop and self.text(i + 1) == "[" and (i + 1) in self.closes:
                i = self.closes[i + 1] + 1
                continue
            if i + 2 < stop and self.text(i + 1) == "!" and self.text(i + 2) == "[" and (i + 2) in self.closes:
                i = self.closes[i + 2] + 1
                continue
            break
        return i

    def uses(self) -> list[RustUse]:
        out: list[RustUse] = []
        n = len(self.tokens)
        i = 0
        while i < n:
            if self.text(i) == "use" and self.text(i + 1) != "<":
                use_line = self.line(i)
                semi = i + 1
                aborted = False
                while semi < n and self.text(semi) != ";":
                    if self.text(semi) == "{" and self.text(semi - 1) != "::":
                        aborted = True
                        break
                    if semi in self.closes and self.text(semi) != "{":
                        semi = self.closes[semi] + 1
                        continue
                    semi += 1
                if not aborted and semi < n:
                    self._expand_use(i + 1, semi, "", use_line, out)
                    i = semi + 1
                    continue
            i += 1
        return out

    def _expand_use(self, start: int, stop: int, prefix: str, line: int, out: list[RustUse]) -> None:
        i = start
        parts: list[str] = []
        while i < stop:
            tok = self.text(i)
            if tok == "::":
                i += 1
                continue
            if tok == "{" and i in self.closes:
                sub_prefix = "::".join([p for p in (prefix, *parts) if p])
                for seg_start, seg_end in self.parts(i):
                    self._expand_use(seg_start, seg_end, sub_prefix, line, out)
                return
            if tok == "as" and i + 1 < stop:
                full = "::".join([p for p in (prefix, *parts) if p])
                alias = self.text(i + 1)
                if full:
                    out.append(RustUse(full, alias, line))
                return
            if tok == "*":
                full = "::".join([p for p in (prefix, *parts, "*") if p])
                if full:
                    out.append(RustUse(full, "*", line))
                return
            if is_rust_identifier(tok):
                parts.append(tok)
            i += 1
        if parts:
            if len(parts) == 1 and parts[0] == "self":
                if prefix:
                    out.append(RustUse(prefix, prefix.rsplit("::", 1)[-1], line))
            else:
                full = "::".join([p for p in (prefix, *parts) if p])
                out.append(RustUse(full, full.rsplit("::", 1)[-1], line))


def outline_rust(lines: list[str], *, rs: RustSource | None = None) -> list[OutlineItem]:
    if rs is None:
        rs = RustSource("\n".join(lines))
    return [
        OutlineItem(decl.kind, decl.name, rs.tokens[decl.start].line, rs.tokens[decl.end].line)
        for decl in rs.declarations()
    ]


def _turbofish_call_after(rs: RustSource, ident_idx: int) -> bool:
    """Return True if ident_idx is followed by `(` or `::<...>(`, or macro `!(`, `![`, `!{`."""
    tokens = rs.tokens
    n = len(tokens)
    after = ident_idx + 1
    if after >= n:
        return False
    nxt = tokens[after].text
    if nxt == "(":
        return True
    if nxt == "!" and after + 1 < n and tokens[after + 1].text in ("(", "[", "{"):
        return True
    if nxt == "::" and after + 1 < n and tokens[after + 1].text == "<":
        end = rs._skip_generics(after + 1, n)
        if end > after + 1 and end < n and tokens[end].text == "(":
            return True
    return False


def find_rust_symbols(
    query: str,
    files: list[str],
    root: Path,
    cache: FileCache,
    limit: int,
    *,
    exact: bool = False,
    case_sensitive: bool = False,
    covered_locs: set[tuple[str, int]],
) -> dict[str, list[dict[str, str | int]] | dict[str, int]]:
    needle = query if case_sensitive else query.lower()
    sections: dict[str, list[dict[str, str | int]]] = {"definitions": [], "calls": [], "imports": []}
    seen: set[tuple[str, str, int, str]] = set()

    def matches(*names: str) -> bool:
        values = names if case_sensitive else tuple(name.lower() for name in names)
        return needle in values if exact else any(needle in name for name in values)

    def add(section: str, name: str, rel: str, line: int, **extra: str) -> None:
        key = (section, rel, line, name)
        if key not in seen:
            seen.add(key)
            covered_locs.add((rel, line))
            sections[section].append({"name": name, "file": rel, "line": line, **extra})

    for fp in files:
        rel = rel_path(fp, root)
        rs = cache.read_rust(fp)
        declaration_names: set[int] = set()
        for decl in rs.declarations():
            declaration_names.add(decl.name_index)
            short = decl.name.rsplit("::", 1)[-1]
            if matches(decl.name, short, rs.text(decl.name_index)):
                line = rs.tokens[decl.start].line
                covered_locs.add((rel, rs.tokens[decl.name_index].line))
                add("definitions", decl.name, rel, line, kind=decl.kind)
        for item in rs.uses():
            tail = item.path.rsplit("::", 1)[-1]
            if matches(item.path, item.alias, tail):
                extra = {"alias": item.alias} if item.alias and item.alias != tail else {}
                add("imports", item.path, rel, item.line, **extra)
        tokens = rs.tokens
        n = len(tokens)
        for i, token in enumerate(tokens):
            if i + 1 >= n:
                continue
            tok_text = token.text
            if i in declaration_names or tok_text in _RUST_NON_CALLS or not is_rust_identifier(tok_text):
                continue
            if not _turbofish_call_after(rs, i):
                continue
            # Build qualified name for path::to::fn or obj.method
            start = i
            while start >= 2 and tokens[start - 1].text in ("::", ".") and is_rust_identifier(tokens[start - 2].text):
                start -= 2
            name = "".join(tokens[k].text for k in range(start, i + 1))
            if tokens[i + 1].text == "!":
                name_bang = f"{tok_text}!"
                if matches(name, name_bang, tok_text):
                    add("calls", name_bang, rel, token.line)
            elif matches(name, tok_text):
                add("calls", name, rel, token.line)

    truncated: dict[str, int] = {}
    for section, hits in sections.items():
        if limit > 0 and len(hits) > limit:
            truncated[f"rust_{section}"] = len(hits) - limit
            sections[section] = hits[:limit]
    return {**sections, "truncated": truncated}


def extract_rust_facts(rust_files: list[str], root: Path, cache: FileCache) -> LayerFacts:
    facts = LayerFacts()

    def record(key: str, file: str, line: int) -> None:
        loc = Location(file, line)
        locs = facts.env_reads.setdefault(key, [])
        if loc not in locs:
            locs.append(loc)

    for fp in rust_files:
        src = cache.read_text(fp)
        if "var" not in src and "env!" not in src:
            continue
        rs = cache.read_rust(fp)
        rel = rel_path(fp, root)
        n = len(rs.tokens)
        for i, tok in enumerate(rs.tokens):
            # env!("KEY") or option_env!("KEY")
            if tok.text in _ENV_MACROS and i + 2 < n and rs.text(i + 1) == "!" and rs.text(i + 2) == "(":
                args = rs.parts(i + 2)
                if args:
                    key = rs.string(*args[0])
                    if key:
                        record(key, rel, tok.line)
                continue
            # env::var("KEY"), std::env::var("KEY"), env::var_os("KEY"), dotenvy::var("KEY"), dotenv::var("KEY")
            if tok.text in _ENV_FN_NAMES and i >= 2 and rs.text(i - 1) == "::" and rs.text(i - 2) in ("env", "dotenv", "dotenvy"):
                if i + 1 < n and rs.text(i + 1) == "(":
                    args = rs.parts(i + 1)
                    if args:
                        key = rs.string(*args[0])
                        if key:
                            record(key, rel, tok.line)
    return facts
