"""Per-command source cache with optional reuse of JS tokens across commands."""
from __future__ import annotations

import ast
import hashlib
import inspect
import json
import sys
from functools import lru_cache
from pathlib import Path
from tempfile import NamedTemporaryFile
from typing import TYPE_CHECKING, Optional

from code_map import __version__

if TYPE_CHECKING:
    from code_map.parsers.go_lang import GoSource
    from code_map.parsers.js_source import JSSource


@lru_cache(maxsize=1)
def _js_parser_digest() -> str | None:
    from code_map.parsers import js_source

    try:
        source = inspect.getsource(js_source)
    except (OSError, TypeError):
        return None
    return hashlib.sha256(source.encode()).hexdigest()


class FileCache:
    """Caches source text and parser results for one invocation."""

    def __init__(self, parse_cache: Path | None = None) -> None:
        self._parse_cache = parse_cache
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
            source = self.read_text(fp)
            self._js[fp] = JSSource(source) if self._parse_cache is None else self._cached_js(fp, source)
        return self._js[fp]

    def _cached_js(self, fp: str, source: str) -> JSSource:
        from code_map.parsers.js_source import JSSource, Token

        assert self._parse_cache is not None
        parser_digest = _js_parser_digest()
        if parser_digest is None:
            return JSSource(source)
        path_key = hashlib.sha256(str(Path(fp).absolute()).encode(errors="surrogatepass")).hexdigest()
        entry = self._parse_cache / f"js-{path_key}.json"
        key = ["js-1", __version__, list(sys.version_info[:3]), parser_digest, hashlib.sha256(source.encode()).hexdigest()]
        try:
            stored_key, records, pairs = json.loads(entry.read_bytes())
            if stored_key == key and isinstance(records, list) and isinstance(pairs, list):
                tokens = [Token(*record) for record in records]
                closes = dict(pairs)
                if all(
                    isinstance(t.text, str) and t.text and type(t.line) is int and type(t.column) is int
                    and t.line >= 1 and t.column >= 0
                    for t in tokens
                ) and all(
                    type(a) is int and type(b) is int and 0 <= a < b < len(tokens)
                    for a, b in closes.items()
                ):
                    js = JSSource("")
                    js.tokens, js.closes = tokens, closes
                    return js
        except (OSError, ValueError, TypeError, RecursionError):
            pass

        js = JSSource(source)
        temporary = None
        try:
            entry.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
            with NamedTemporaryFile(dir=entry.parent, mode="w", encoding="utf-8", delete=False) as handle:
                temporary = Path(handle.name)
                handle.write(json.dumps([key, js.tokens, list(js.closes.items())], separators=(",", ":")))
            temporary.replace(entry)
        except OSError:
            if temporary is not None:
                try:
                    temporary.unlink(missing_ok=True)
                except OSError:
                    pass
        return js
