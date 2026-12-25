"""Small lexical helpers for statically inspecting JS/TS calls and module bindings."""
from __future__ import annotations

import posixpath
import re
from collections.abc import Collection, Iterator
from typing import NamedTuple

from code_map.core.constants import JS_TS_EXTS

IDENT = r"[A-Za-z_$][\w$]*"
_TOKEN = re.compile(
    r"""(?P<comment>//[^\n]*|/\*[\s\S]*?(?:\*/|\Z))"""
    r"""|"(?:\\[\s\S]|[^"\\\n])*"|'(?:\\[\s\S]|[^'\\\n])*'"""
    r"""|`(?:\\[\s\S]|[^`\\])*`"""
    rf"|{IDENT}|=>|\S"
)
_IDENTIFIER = re.compile(IDENT)
_CLOSERS = {"(": ")", "[": "]", "{": "}"}
_REGEX_LITERAL = re.compile(r"/(?![/*])(?:\\[^\n]|\[(?:\\[^\n]|[^\]\\\n])*\]|[^/\\[\n])+/[A-Za-z]*")
_REGEX_KEYWORDS = frozenset(("return", "throw", "case", "yield", "await", "typeof", "void", "delete"))
_REGEX_PREFIX_CHARS = frozenset("([{:;,=!?&|+-*%^~")


def regex_literal_end(src: str, start: int, previous: str) -> int:
    if previous and previous not in _REGEX_KEYWORDS and previous not in _REGEX_PREFIX_CHARS and previous != "=>":
        return start
    match = _REGEX_LITERAL.match(src, start)
    return match.end() if match else start


class Token(NamedTuple):
    text: str
    line: int
    column: int

    def literal(self, *, template: bool = False) -> str | None:
        if self.text[0] in "'\"" or (self.text[0] == "`" and (template or "${" not in self.text)):
            return self.text[1:-1]
        return None


LiteralPositions = dict[int, set[int]]


class ModuleBinding(NamedTuple):
    local: str
    module: str
    member: str


def is_identifier(text: str) -> bool:
    return _IDENTIFIER.fullmatch(text) is not None


class JSSource:
    def __init__(self, src: str) -> None:
        tokens: list[Token] = []
        closes: dict[int, int] = {}
        self.tokens = tokens
        self.closes = closes
        tokens_append = tokens.append
        finditer = _TOKEN.finditer
        closers_get = _CLOSERS.get
        token_cls = Token
        find_nl = src.find
        next_nl = find_nl("\n")
        stack: list[tuple[str, int]] = []
        stack_append = stack.append
        stack_pop = stack.pop
        line, line_start, pos = 1, 0, 0
        n_src = len(src)
        while pos <= n_src:
            restarted = False
            for match in finditer(src, pos):
                start = match.start()
                while 0 <= next_nl < start:
                    line += 1
                    line_start = next_nl + 1
                    next_nl = find_nl("\n", line_start)
                if match.lastindex:
                    continue
                value = match[0]
                if value == "/":
                    end = regex_literal_end(src, start, tokens[-1].text if tokens else "")
                    if end > start:
                        tokens_append(token_cls(src[start:end], line, start - line_start))
                        pos = end
                        restarted = True
                        break
                index = len(tokens)
                tokens_append(token_cls(value, line, start - line_start))
                closer = closers_get(value)
                if closer is not None:
                    stack_append((closer, index))
                elif stack and value == stack[-1][0]:
                    closes[stack_pop()[1]] = index
            if not restarted:
                break

    def text(self, index: int) -> str:
        return self.tokens[index].text if 0 <= index < len(self.tokens) else ""

    def words(self, start: int, end: int) -> tuple[str, ...]:
        return tuple(token.text for token in self.tokens[start:end])

    def parts(self, opening: int) -> list[tuple[int, int]]:
        """Return half-open ranges for comma-separated arguments or object members."""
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

    def properties(self, opening: int) -> dict[str, tuple[int, int]]:
        if self.text(opening) != "{":
            return {}
        return {
            self.tokens[start].literal() or self.text(start): (start + 2, end)
            for start, end in self.parts(opening)
            if start + 2 < end and self.text(start + 1) == ":"
        }

    def literal(self, span: tuple[int, int], *, template: bool = False) -> Token | None:
        start, end = span
        if end == start + 1 and start < len(self.tokens) and self.tokens[start].literal(template=template) is not None:
            return self.tokens[start]
        return None

    def call_opening(self, start: int) -> int:
        """Locate a call's parentheses after optional TypeScript type arguments."""
        if self.text(start) == "<":
            depth = 1
            start += 1
            while start < len(self.tokens):
                word = self.text(start)
                if word in (";", "="):
                    return -1
                depth += (word == "<") - (word == ">")
                start += 1
                if depth == 0:
                    break
        return start if self.text(start) == "(" and start in self.closes else -1

    def literal_require(self, start: int, end: int) -> str | None:
        if self.words(start, start + 2) == ("require", "(") and self.closes.get(start + 1) == end - 1:
            args = self.parts(start + 1)
            if len(args) == 1 and (module := self.literal(args[0])):
                return module.literal()
        return None

    def bindings(self, *, esm_only: bool = False) -> Iterator[ModuleBinding]:
        for index, token in enumerate(self.tokens):
            if token.text == "import" and self.text(index + 1) not in (".", "(", "type"):
                start = index + 1
                end = start
                if is_identifier(self.text(end)):
                    end += 1
                    if self.text(end) == ",":
                        end += 1
                if self.text(end) == "{":
                    end = self.closes.get(end, end) + 1
                elif self.words(end, end + 2) == ("*", "as"):
                    end += 3
                if self.text(end) == "from" and (module := self.literal((end + 1, end + 2))):
                    yield from self._bindings(start, end, module.literal() or "", "as")
            elif not esm_only and token.text in ("const", "let", "var"):
                start = index + 1
                end = self.closes.get(start, start) + 1
                assign = end
                if self.text(assign) == ":":
                    line = token.line
                    while (
                        assign < len(self.tokens)
                        and self.tokens[assign].line == line
                        and self.text(assign) not in ("=", ";")
                    ):
                        assign += 1
                if self.words(assign, assign + 3) == ("=", "require", "("):
                    args = self.parts(assign + 2)
                    if len(args) == 1 and (module := self.literal(args[0])):
                        close = self.closes[assign + 2]
                        member = self.text(close + 2) if self.text(close + 1) == "." else "default"
                        yield from self._bindings(start, end, module.literal() or "", ":", member)

    def _bindings(
        self, start: int, end: int, module: str, alias: str, default: str = "default",
    ) -> Iterator[ModuleBinding]:
        if is_identifier(self.text(start)):
            yield ModuleBinding(self.text(start), module, default)
            start += 1
            if self.text(start) == ",":
                start += 1
        if self.text(start) == "{" and start < end:
            for first, last in self.parts(start):
                member = self.text(first)
                local = self.text(first + 2) if self.text(first + 1) == alias else member
                if is_identifier(member) and is_identifier(local) and first < last:
                    yield ModuleBinding(local, module, member)
        elif self.words(start, start + 2) == ("*", "as") and start + 2 < end:
            yield ModuleBinding(self.text(start + 2), module, "*")


def resolve_module(rel: str, specifier: str, sources: Collection[str]) -> str:
    if not specifier.startswith(("./", "../")):
        return ""
    base = posixpath.normpath(posixpath.join(posixpath.dirname(rel), specifier))
    if base in sources:
        return base
    stem, suffix = posixpath.splitext(base)
    rewritten = {".js": (".ts", ".tsx"), ".mjs": (".mts",), ".cjs": (".cts",)}
    for candidate in (
        *(stem + ext for ext in rewritten.get(suffix, ())),
        *(base + ext for ext in JS_TS_EXTS),
        *(base + "/index" + ext for ext in JS_TS_EXTS),
    ):
        if candidate in sources:
            return candidate
    return ""
