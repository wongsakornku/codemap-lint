"""Per-command in-memory cache (cleared between runs; never persisted to disk)."""
from __future__ import annotations

import ast
from typing import TYPE_CHECKING, Optional

if TYPE_CHECKING:
    from code_map.parsers.go_lang import GoSource
    from code_map.parsers.js_source import JSSource


class FileCache:
    """Caches source text and parser results for one invocation."""

    def __init__(self) -> None:
        self._text: dict[str, str] = {}
        self._lines: dict[str, list[str]] = {}
        self._ast: dict[str, Optional[ast.AST]] = {}
        self._go: dict[str, GoSource] = {}
        self._js: dict[str, JSSource] = {}
        self._js_spans: dict[str, list[tuple[int, int, str]]] = {}

    def clear(self) -> None:
        self._text.clear()
        self._lines.clear()
        self._ast.clear()
        self._js_spans.clear()
        self._go.clear()
        self._js.clear()

    def read_text(self, fp: str) -> str:
        if fp not in self._text:
            try:
                with open(fp, "r", encoding="utf-8", errors="replace") as f:
                    self._text[fp] = f.read()
            except OSError:
                self._text[fp] = ""
        return self._text[fp]

    def read_lines(self, fp: str) -> list[str]:
        if fp not in self._lines:
            self._lines[fp] = self.read_text(fp).splitlines()
        return self._lines[fp]

    def parse_ast(self, fp: str) -> Optional[ast.AST]:
        if fp not in self._ast:
            try:
                self._ast[fp] = ast.parse(self.read_text(fp), filename=fp)
            except SyntaxError:
                self._ast[fp] = None
        return self._ast[fp]

    def get_js_spans(self, fp: str) -> Optional[list[tuple[int, int, str]]]:
        return self._js_spans.get(fp)

    def set_js_spans(self, fp: str, spans: list[tuple[int, int, str]]) -> None:
        self._js_spans[fp] = spans


    def read_go(self, fp: str) -> GoSource:
        from code_map.parsers.go_lang import GoSource

        if fp not in self._go:
            self._go[fp] = GoSource(self.read_text(fp))
        return self._go[fp]

    def read_js(self, fp: str) -> JSSource:
        from code_map.parsers.js_source import JSSource

        if fp not in self._js:
            self._js[fp] = JSSource(self.read_text(fp))
        return self._js[fp]
