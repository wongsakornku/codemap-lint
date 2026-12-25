"""Lexical analysis, outlines, symbol search, and environment reads for Go."""
from __future__ import annotations

import re
from collections import defaultdict
from collections.abc import Iterator
from pathlib import Path
from typing import NamedTuple

from code_map.core.cache import FileCache
from code_map.core.models import LayerFacts, Location, OutlineItem
from code_map.discovery import rel_path

_GO_COMMENT = r"//[^\n]*|/\*[\s\S]*?(?:\*/|\Z)"
_GO_STRING = r'(?:"(?:\\[^\n]|[^"\\\n])*"|\x60[^\x60]*\x60)'
_GO_RUNE = r"'(?:\\[^\n]|[^'\\\n])*'"
_NONCODE = re.compile(rf"{_GO_COMMENT}|{_GO_STRING}|{_GO_RUNE}")
_STRUCTURE = re.compile(rf"{_NONCODE.pattern}|[{{}}()\[\]]")
_TOKEN = re.compile(rf"(?P<comment>{_GO_COMMENT})|{_GO_STRING}|{_GO_RUNE}|[^\W\d]\w*|:=|\S")
_IDENT = re.compile(r"[^\W\d]\w*")
_DELIMITERS = {"(": ")", "[": "]", "{": "}"}
_NON_CALLS = {"if", "for", "switch", "select", "func", "return", "range", "go", "defer", "type"}


def is_go_identifier(word: str) -> bool:
    return _IDENT.fullmatch(word) is not None


def mask_go_comments_and_strings(lines: list[str]) -> list[str]:
    """Replace comments and literals with spaces, preserving lines and columns."""
    return _NONCODE.sub(lambda match: re.sub(r"[^\n]", " ", match[0]), "\n".join(lines)).split("\n") if lines else []


def go_declaration_source(source: str) -> str:
    """Elide balanced top-level brace interiors for return-type analysis only."""
    stack: list[str] = []
    chunks: list[str] = []
    offset = 0
    for match in _STRUCTURE.finditer(source):
        char = match[0]
        if len(char) != 1:  # Comment, rune or string (including multiline raw strings).
            continue
        if char in _DELIMITERS:
            if not stack and char == "{":
                chunks.append(source[offset:match.end()])
            stack.append(_DELIMITERS[char])
        elif not stack or stack.pop() != char:
            return source
        elif not stack and char == "}":
            offset = match.start()
    if stack or not chunks:
        return source
    chunks.append(source[offset:])
    return "".join(chunks)


class GoToken(NamedTuple):
    text: str
    line: int

    def string(self) -> str | None:
        text = self.text
        if len(text) < 2:
            return None
        if text.startswith("`"):
            return text[1:-1].replace("\r", "")
        if text.startswith('"'):
            # Go strings accept octal, hex, and Unicode escapes as well as simple escapes.
            return _GO_ESCAPE.sub(_decode_escape, text[1:-1])
        return None


_GO_ESCAPE = re.compile(r"""\\([abfnrtv\\"']|[0-7]{3}|x[0-9a-fA-F]{2}|u[0-9a-fA-F]{4}|U[0-9a-fA-F]{8})""")
_SIMPLE_ESCAPES = dict(zip("abfnrtv\\\"'", "\a\b\f\n\r\t\v\\\"'", strict=True))


def _decode_escape(match: re.Match[str]) -> str:
    value = match[1]
    if value in _SIMPLE_ESCAPES:
        return _SIMPLE_ESCAPES[value]
    number = int(value, 8) if value[0].isdigit() else int(value[1:], 16)
    return chr(number) if number <= 0x10FFFF and not 0xD800 <= number <= 0xDFFF else match[0]


class GoImport(NamedTuple):
    alias: str
    path: str
    line: int
    explicit_alias: bool = False


class GoDeclaration(NamedTuple):
    kind: str
    name: str
    start: int
    end: int
    name_index: int


class GoSource:
    def __init__(self, source: str) -> None:
        tokens: list[GoToken] = []
        closes: dict[int, int] = {}
        self.tokens = tokens
        self.closes = closes
        tokens_append = tokens.append
        delims_get = _DELIMITERS.get
        token_cls = GoToken
        find_nl = source.find
        next_nl = find_nl("\n")
        stack: list[tuple[str, int]] = []
        stack_append = stack.append
        stack_pop = stack.pop
        line = 1
        for match in _TOKEN.finditer(source):
            start = match.start()
            while 0 <= next_nl < start:
                line += 1
                next_nl = find_nl("\n", next_nl + 1)
            if match.lastindex:
                continue
            value = match[0]
            index = len(tokens)
            tokens_append(token_cls(value, line))
            closer = delims_get(value)
            if closer is not None:
                stack_append((closer, index))
            elif stack and value == stack[-1][0]:
                closes[stack_pop()[1]] = index
        self.imports = list(self._imports())

    @classmethod
    def from_tokens(cls, tokens: list[GoToken], closes: dict[int, int]) -> GoSource:
        go = cls.__new__(cls)
        go.tokens, go.closes = tokens, closes
        go.imports = list(go._imports())
        return go

    def text(self, index: int) -> str:
        return self.tokens[index].text if 0 <= index < len(self.tokens) else ""

    def words(self, start: int, end: int) -> tuple[str, ...]:
        return tuple(token.text for token in self.tokens[start:end])

    def string(self, start: int, end: int) -> str | None:
        return self.tokens[start].string() if start + 1 == end and 0 <= start < len(self.tokens) else None

    def parts(self, opening: int) -> list[tuple[int, int]]:
        """Return half-open ranges for the comma-separated expressions in a group."""
        end = self.closes.get(opening, opening)
        parts = []
        start = index = opening + 1
        while index < end:
            if self.text(index) == ",":
                if start < index:
                    parts.append((start, index))
                start = index + 1
            index = self.closes.get(index, index) + 1
        if start < end:
            parts.append((start, end))
        return parts

    def _imports(self) -> Iterator[GoImport]:
        for i, token in enumerate(self.tokens):
            text = token.text
            if text in ("func", "type", "var", "const"):
                break
            if text != "import":
                continue
            grouped = self.text(i + 1) == "("
            start = i + (2 if grouped else 1)
            end = self.closes.get(i + 1, start) if grouped else min(start + 2, len(self.tokens))
            alias = ""
            for item in self.tokens[start:end]:
                if path := item.string():
                    default = path.rsplit("/", 1)[-1]
                    if re.fullmatch(r"v[0-9]+", default) and "/" in path:
                        default = path.rsplit("/", 2)[-2]
                    yield GoImport(alias or default, path, item.line, bool(alias))
                    alias = ""
                    if not grouped:
                        break
                else:
                    alias = item.text if item.text != ";" else ""

    def function_body(self, parameters: int) -> int | None:
        close = self.closes.get(parameters)
        if close is None:
            return None
        index = close + 1
        if index >= len(self.tokens) or self.tokens[index].line != self.tokens[close].line:
            return None
        if self.text(index) != "{":
            index = self._type_end(index)
        if self.text(index) == "{" and index in self.closes and self.tokens[index].line == self.tokens[index - 1].line:
            return index
        return None

    def _type_end(self, start: int) -> int:
        """Find the end of the result type following a function's parameters."""
        index = start
        while True:
            word = self.text(index)
            if word == "(":
                return self.closes.get(index, index) + 1
            if word in ("struct", "interface") and self.text(index + 1) == "{":
                return self.closes.get(index + 1, index + 1) + 1
            if word == "[" or (word == "map" and self.text(index + 1) == "["):
                opening = index + (word == "map")
                index = self.closes.get(opening, opening) + 1
            elif word in ("*", "chan") or self.words(index, index + 2) == ("<", "-"):
                index += 2 if word == "<" else 1
            elif word == "func" and self.text(index + 1) == "(" and index + 1 in self.closes:
                index = self.closes[index + 1] + 1
                if self.text(index) in ("{", ")", ";", ",", ""):
                    return index
            elif is_go_identifier(word) and word not in ("func", "type", "var", "const", "import"):
                index += 1
                if self.text(index) == "." and is_go_identifier(self.text(index + 1)):
                    index += 2
                if self.text(index) == "[":
                    index = self.closes.get(index, index) + 1
                return index
            else:
                return index

    def declarations(self) -> Iterator[GoDeclaration]:
        i = 0
        while i < len(self.tokens):
            word = self.text(i)
            if word == "func":
                index = i + 1
                receiver = ""
                if self.text(index) == "(" and index in self.closes:
                    close = self.closes[index]
                    receiver = _receiver_type(self, index + 1, close)
                    index = close + 1
                name = self.text(index)
                if not is_go_identifier(name):
                    i += 1
                    continue
                parameters = index + 1
                if self.text(parameters) == "[":
                    parameters = self.closes.get(parameters, parameters) + 1
                if self.text(parameters) == "(" and parameters in self.closes:
                    body = self.function_body(parameters)
                    end = self.closes[body] if body is not None else self.closes[parameters]
                    yield GoDeclaration(
                        "method" if receiver else "fn", f"{receiver}.{name}" if receiver else name, i, end, index,
                    )
                    i = end + 1
                    continue
            elif word == "type":
                index = i + 1
                if self.text(index) == "(":
                    end = self.closes.get(index, index)
                    index += 1
                    while index < end:
                        if self.text(index) == ";":
                            index += 1
                            continue
                        item = self._type_decl(index, index, end)
                        if item:
                            yield item
                            index = item.end + 1
                        else:
                            index += 1
                    i = end + 1
                    continue
                if item := self._type_decl(i, index, len(self.tokens)):
                    yield item
                    i = item.end + 1
                    continue
            i = self.closes.get(i, i) + 1

    def _type_decl(self, start: int, name_index: int, stop: int) -> GoDeclaration | None:
        name = self.text(name_index)
        if not is_go_identifier(name):
            return None
        index = name_index + 1
        if self.text(index) == "[":
            index = self.closes.get(index, index) + 1
        kind = self.text(index)
        if kind in ("struct", "interface") and self.text(index + 1) == "{":
            return GoDeclaration(kind, name, start, self.closes.get(index + 1, index + 1), name_index)
        end = name_index
        while end + 1 < stop and self.tokens[end + 1].line == self.tokens[name_index].line and self.text(end + 1) != ";":
            end = self.closes.get(end + 1, end + 1)
        return GoDeclaration("type", name, start, end, name_index)


def _receiver_type(go: GoSource, start: int, end: int) -> str:
    name = ""
    index = start
    while index < end:
        word = go.text(index)
        if is_go_identifier(word):
            name = word
        index = go.closes.get(index, index) + 1
    return name


def outline_go(lines: list[str], *, go: GoSource | None = None) -> list[OutlineItem]:
    if go is None:
        go = GoSource("\n".join(lines))
    return [
        OutlineItem(decl.kind, decl.name, go.tokens[decl.start].line, go.tokens[decl.end].line)
        for decl in go.declarations()
    ]


def find_go_symbols(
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
        go = cache.read_go(fp)
        declaration_names: set[int] = set()
        for decl in go.declarations():
            declaration_names.add(decl.name_index)
            if matches(decl.name, go.text(decl.name_index)):
                line = go.tokens[decl.start].line
                covered_locs.add((rel, go.tokens[decl.name_index].line))
                add("definitions", decl.name, rel, line, kind=decl.kind)
        for item in go.imports:
            if item.alias not in ("_", ".") and matches(item.path, item.alias, item.path.rsplit("/", 1)[-1]):
                add("imports", item.path, rel, item.line, alias=item.alias)
            elif matches(item.path):
                add("imports", item.path, rel, item.line, alias=item.alias)
        for i, token in enumerate(go.tokens):
            after = i + 1
            if after >= len(go.tokens) or go.tokens[after].text not in ("(", "["):
                continue
            if i in declaration_names or token.text in _NON_CALLS or not is_go_identifier(token.text):
                continue
            if go.tokens[after].text == "[" and go.text(go.closes.get(after, after) + 1) != "(":
                continue
            start = i
            while go.text(start - 1) == "." and is_go_identifier(go.text(start - 2)):
                start -= 2
            name = "".join(go.words(start, i + 1))
            if matches(name, token.text):
                add("calls", name, rel, token.line)

    truncated = {}
    for section, hits in sections.items():
        if limit > 0 and len(hits) > limit:
            truncated[f"go_{section}"] = len(hits) - limit
            sections[section] = hits[:limit]
    return {**sections, "truncated": truncated}


def extract_go_facts(go_files: list[str], root: Path, cache: FileCache) -> LayerFacts:
    facts = LayerFacts()
    wrappers: dict[Path, dict[str, dict[str, set[int]]]] = defaultdict(dict)

    def record(key: str, file: str, line: int) -> None:
        location = Location(file, line)
        locations = facts.env_reads.setdefault(key, [])
        if location not in locations:
            locations.append(location)

    for fp in go_files:
        src = cache.read_text(fp)
        if "Getenv" not in src and "LookupEnv" not in src:
            continue
        go = cache.read_go(fp)
        aliases = {item.alias for item in go.imports if item.path == "os" and item.alias != "_"}
        rel = rel_path(fp, root)
        forwarded = []
        for i, token in enumerate(go.tokens):
            if token.text not in ("Getenv", "LookupEnv") or go.text(i + 1) != "(":
                continue
            receiver = go.text(i - 2) if go.text(i - 1) == "." else "."
            if receiver in aliases:
                args = go.parts(i + 1)
                if len(args) != 1:
                    continue
                if key := go.string(*args[0]):
                    record(key, rel, token.line)
                elif args[0][1] == args[0][0] + 1 and is_go_identifier(go.text(args[0][0])):
                    forwarded.append((i, go.text(args[0][0])))
        if not forwarded:
            continue
        for decl in go.declarations():
            if decl.kind != "fn":
                continue
            parameters = decl.name_index + 1
            if go.text(parameters) == "[":
                parameters = go.closes[parameters] + 1
            if (body := go.function_body(parameters)) is None:
                continue
            keys = {key for index, key in forwarded if body < index < decl.end}
            for number, (start, end) in enumerate(go.parts(parameters)):
                if end == start + 2 and go.text(start + 1) == "string" and go.text(start) in keys:
                    package = wrappers[Path(fp).parent].setdefault(go.text(1), {})
                    package.setdefault(decl.name, set()).add(number)

    # Resolve one hop through named functions in the same Go package.
    if not wrappers:
        return facts
    for fp in go_files:
        packages = wrappers.get(Path(fp).parent)
        if not packages:
            continue
        go = cache.read_go(fp)
        group = packages.get(go.text(1), {})
        rel = rel_path(fp, root)
        for i, token in enumerate(go.tokens):
            if token.text not in group or go.text(i - 1) in (".", "func") or go.text(i + 1) != "(":
                continue
            args = go.parts(i + 1)
            for number in group[token.text]:
                if number < len(args) and (key := go.string(*args[number])):
                    record(key, rel, token.line)
    return facts
