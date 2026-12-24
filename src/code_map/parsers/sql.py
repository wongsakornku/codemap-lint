"""Offline inventory of SQL statements and SQL-shaped source literals."""

from __future__ import annotations

import ast
import re
from bisect import bisect_right
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path
from typing import TYPE_CHECKING, Any

from code_map.core.models import OutlineItem
from code_map.discovery import rel_path

if TYPE_CHECKING:
    from code_map.core.cache import FileCache
    from code_map.core.models import DiscoveredFiles
    from code_map.parsers.go_lang import GoSource
    from code_map.parsers.js_source import JSSource

_COMMENT = r"--[^\n]*|\#(?!>)[^\n]*|/\*[\s\S]*?(?:\*/|\Z)"
_LEADING = re.compile(rf"(?:\s+|{_COMMENT})*")
_SQL_QUOTES = r"""'(?:''|\\[\s\S]|[^'\\])*'|"(?:""|\\[\s\S]|[^"\\])*"|`(?:``|[^`])*`"""
_DELIMITER_DIRECTIVE = r"(?m:^[ \t]*DELIMITER[ \t]+(?P<delimiter>\S+)[ \t]*(?=\r?$))"
_COMPOUND_DDL = re.compile(
    r"CREATE\s+(?:(?:OR\s+REPLACE|TEMP(?:ORARY)?)\s+)?(?:TRIGGER|PROCEDURE|FUNCTION|EVENT)\b",
    re.I,
)
_DDL = re.compile(
    r"(?:(?:CREATE|ALTER|DROP)\s+(?:(?:TEMP(?:ORARY)?|UNIQUE|OR\s+REPLACE)\s+)?"
    r"(?:TABLE|INDEX|VIEW|TRIGGER|SCHEMA|DATABASE|PROCEDURE|FUNCTION|EVENT)\b|TRUNCATE\s+TABLE\b)",
    re.I,
)
_SQL_IDENTIFIER = r'`(?:``|[^`])*`|"(?:""|[^"])*"|\[(?:[^\]])+\]|[\w$]+'
_DDL_HEADER = re.compile(
    r"(?:CREATE\s+(?:OR\s+REPLACE\s+)?(?:(?:TEMP(?:ORARY)?\s+)?"
    r"(?P<object>TABLE|VIEW|TRIGGER)|(?:UNIQUE\s+)?(?P<index>INDEX))"
    r"|(?P<alter>ALTER)\s+TABLE)\s+(?:IF\s+NOT\s+EXISTS\s+)?"
    rf"(?P<name>(?:{_SQL_IDENTIFIER})(?:\s*\.\s*(?:{_SQL_IDENTIFIER}))*)",
    re.I,
)
_IDENTIFIER_PART = re.compile(_SQL_IDENTIFIER)
_TRANSACTION_MODE = r"(?:READ\s+(?:ONLY|WRITE)|WITH\s+CONSISTENT\s+SNAPSHOT)"
_SQL_KINDS = {
    "explain": r"EXPLAIN\s+(?:\(|(?:ANALYZE|FORMAT|SELECT|WITH|INSERT|UPDATE|DELETE|TABLE|QUERY)\b)",
    "insert": r"(?:INSERT\s+(?:(?:OR\s+\w+|IGNORE)\s+)?|REPLACE\s+)INTO\b",
    "update": r"""UPDATE\s+(?:(?:OR\s+\w+|IGNORE)\s+)?[\w`"][\w.`"]*\s+SET\b""",
    "delete": r"DELETE\s+FROM\b",
    "analyze": r"ANALYZE\s+(?:(?:LOCAL|NO_WRITE_TO_BINLOG)\s+)?(?:TABLE\s+\S|FORMAT\s*=\s*JSON\b)",
    "kill": r"KILL\s+(?:QUERY|CONNECTION)\s+(?:\d|[%?:$]|\{)",
    "transaction": rf"START\s+TRANSACTION(?:\s+{_TRANSACTION_MODE}(?:\s*,\s*{_TRANSACTION_MODE})*)?\s*(?:;|$)",
}
_KIND_PATTERNS = {kind: re.compile(pattern, re.I) for kind, pattern in _SQL_KINDS.items()}
_SELECT = re.compile(r"SELECT\b", re.I)
_SELECT_PROSE = re.compile(r"SELECT\s+(?:a|an|the|your|this|that|any|one)\s+(?!\s*FROM\b)", re.I)
_SELECT_SIGNAL = re.compile(r"\bFROM\b|^SELECT\s+(?:@@|VERSION\(|DATABASE\(|CURRENT_|COUNT\()", re.I)
_SCALAR_SELECT = re.compile(r"""SELECT\s+(?:[+-]?\d|NULL\b|TRUE\b|FALSE\b|['"?])""", re.I)
_CTE = re.compile(r"""WITH\s+(?:RECURSIVE\s+)?[\w`"][^;]*?\bAS\s*\(""", re.I)
_HTML = re.compile(r"<(?:div|span|html|p>)", re.I)
_GO_FORMAT = re.compile(r"%%|%[+# 0-]*(?:\[\d+\])?\d*(?:\.\d+)?[sdvq]")
_JVM_TOKENS = re.compile(
    r"""//[^\n]*|/\*[\s\S]*?(?:\*/|\Z)|'(?:\\[^\n]|[^'\\\n])*'"""
    r'''|(?P<string>"""(?:\\[\s\S]|(?!""")[\s\S])*"""|"(?:\\[^\n]|[^"\\\n])*")'''
    r"|(?P<code>\S)"
)
_JVM_ESCAPE = re.compile(r"""\\([nrtbf"\\])""")
_ESCAPES = dict(zip('nrtbf"\\', '\n\r\t\b\f"\\', strict=True))
_KOTLIN_INTERPOLATION = re.compile(r"(?<!\\)\$(?:\{|[A-Za-z_])")
_FOLLOWING_PLUS = re.compile(r"\s*\+")
_BLOCK_END_QUALIFIER = re.compile(r"\s+(?:IF|LOOP|REPEAT|WHILE)\b", re.I)
_SQL_SIGNAL_RE = re.compile(
    r"select|insert|replace|update|delete|create|alter|drop|truncate|explain|analyze|kill|start|\\[xuU]",
    re.I,
)


@dataclass(frozen=True, slots=True)
class SqlSnippet:
    file: str
    line: int
    end_line: int
    kind: str
    lang: str
    source: str
    dynamic: bool
    sql: str


def _classify(sql: str, *, sql_file: bool = False) -> str | None:
    sql = sql[_LEADING.match(sql).end() :]
    if not sql or _HTML.search(sql):
        return None
    if _DDL.match(sql):
        return "ddl"
    for kind, pattern in _KIND_PATTERNS.items():
        if pattern.match(sql):
            return kind
    if _CTE.match(sql) and _SELECT.search(sql):
        return "select"
    if _SELECT.match(sql) and (
        (_SELECT_SIGNAL.search(sql) and not _SELECT_PROSE.match(sql)) or (sql_file and _SCALAR_SELECT.match(sql))
    ):
        return "select"
    return None


def _sql_lexer(delimiter: str) -> re.Pattern[str]:
    return re.compile(
        rf"{_DELIMITER_DIRECTIVE}|(?P<end>{re.escape(delimiter)})"
        rf"|(?P<comment>{_COMMENT})|(?P<quoted>{_SQL_QUOTES})|(?P<word>[A-Za-z_]\w*)|\S",
        re.I,
    )


def _statement_spans(text: str) -> Iterator[tuple[int, int]]:
    delimiter = ";"
    lexer = _sql_lexer(delimiter)
    start = None
    compound = False
    depth = 0
    previous = ""
    pos = 0

    while token := lexer.search(text, pos):
        pos = token.end()
        if token["delimiter"] and start is None:
            delimiter = token["delimiter"]
            lexer = _sql_lexer(delimiter)
            continue
        if token["comment"]:
            continue
        if token["end"] and depth == 0:
            if start is not None:
                yield start, pos if delimiter == ";" else token.start()
            start = None
            continue
        if start is None:
            start = token.start()
            compound = delimiter == ";" and _COMPOUND_DDL.match(text, start) is not None
            previous = ""
        if compound and token["word"]:
            word = token["word"].upper()
            if word == "BEGIN" or (word == "CASE" and depth and previous != "END"):
                depth += 1
            elif word == "END" and depth and not _BLOCK_END_QUALIFIER.match(text, pos):
                depth -= 1
            previous = word

    if start is not None:
        yield start, len(text)


def _located_statements(text: str) -> Iterator[tuple[str, int, int]]:
    newline_offsets = [match.start() for match in re.finditer("\n", text)]
    for start, end in _statement_spans(text):
        sql = text[start:end].rstrip()
        first = bisect_right(newline_offsets, start) + 1
        last = bisect_right(newline_offsets, start + len(sql) - 1) + 1
        yield sql, first, last


def outline_sql(text: str) -> list[OutlineItem]:
    items = []
    for sql, first, last in _located_statements(text):
        if match := _DDL_HEADER.match(sql):
            kind = (match["object"] or match["index"] or match["alter"]).lower()
            parts = []
            for part in _IDENTIFIER_PART.findall(match["name"]):
                if part.startswith("["):
                    part = part[1:-1]
                elif part[0] in '`"':
                    quote = part[0]
                    part = part[1:-1].replace(quote * 2, quote)
                parts.append(part)
            items.append(OutlineItem(kind, ".".join(parts), first, last))
    return items


def _file_sql(rel: str, text: str) -> Iterator[SqlSnippet]:
    for sql, first, last in _located_statements(text):
        if kind := _classify(sql, sql_file=True):
            yield SqlSnippet(rel, first, last, kind, "sql", "file", False, sql)


def _inline_tokens(rel: str, lang: str, source: GoSource | JSSource | Any) -> Iterator[SqlSnippet]:
    for index, token in enumerate(source.tokens):
        if not token.text:
            continue
        first_ch = token.text[0]
        if first_ch not in ("'", '"', "`") and not (
            lang == "rust" and first_ch in ("r", "b", "c") and ('"' in token.text[:4])
        ):
            continue
        literal = token.string() if lang in ("go", "rust") else token.literal(template=True)
        if literal and (kind := _classify(literal)):
            if lang == "go":
                dynamic = any(match[0] != "%%" for match in _GO_FORMAT.finditer(literal))
            elif lang == "rust":
                dynamic = "{" in literal and "}" in literal
            else:
                dynamic = token.text.startswith("`") and "${" in token.text
            dynamic |= "+" in (source.text(index - 1), source.text(index + 1))
            yield SqlSnippet(
                rel, token.line, token.line + token.text.count("\n"), kind, lang, "inline", dynamic, literal.strip()
            )


def _python_sql(rel: str, tree: ast.AST) -> Iterator[SqlSnippet]:
    parents: dict[ast.AST, ast.AST] = {}
    docstrings: set[ast.AST] = set()
    for node in ast.walk(tree):
        parents.update((child, node) for child in ast.iter_child_nodes(node))
        if isinstance(node, (ast.Module, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)) and node.body:
            first = node.body[0]
            if isinstance(first, ast.Expr) and isinstance(first.value, ast.Constant):
                docstrings.add(first.value)

    for node, parent in parents.items():
        if node in docstrings or isinstance(parent, ast.JoinedStr):
            continue
        if isinstance(node, ast.JoinedStr):
            literal = "".join(
                part.value if isinstance(part, ast.Constant) else "{" + ast.unparse(part.value) + "}"
                for part in node.values
            )
            dynamic = True
        elif isinstance(node, ast.Constant) and isinstance(node.value, str):
            literal = node.value
            dynamic = (
                "{}" in literal
                or (isinstance(parent, ast.BinOp) and isinstance(parent.op, (ast.Add, ast.Mod)))
                or (
                    isinstance(parent, ast.Attribute)
                    and parent.attr in ("format", "format_map")
                    and isinstance(parents.get(parent), ast.Call)
                )
            )
        else:
            continue
        if kind := _classify(literal):
            yield SqlSnippet(
                rel, node.lineno, node.end_lineno or node.lineno, kind, "python", "inline", dynamic, literal.strip()
            )


def _jvm_sql(rel: str, text: str) -> Iterator[SqlSnippet]:
    lang = "kotlin" if rel.endswith((".kt", ".kts")) else "java"
    line, offset, previous = 1, 0, ""
    for match in _JVM_TOKENS.finditer(text):
        line += text.count("\n", offset, match.start())
        offset = match.start()
        if (literal := match["string"]) is not None:
            if literal.startswith('"""'):
                value = literal[3:-3]
            else:
                value = _JVM_ESCAPE.sub(lambda escape: _ESCAPES[escape[1]], literal[1:-1])
            if kind := _classify(value):
                dynamic = (
                    previous == "+"
                    or bool(_FOLLOWING_PLUS.match(text, match.end()))
                    or "%s" in value
                    or (lang == "kotlin" and bool(_KOTLIN_INTERPOLATION.search(value)))
                )
                yield SqlSnippet(rel, line, line + literal.count("\n"), kind, lang, "inline", dynamic, value.strip())
            previous = '"'
        elif match["code"]:
            previous = match["code"]


def iter_sql(discovered: DiscoveredFiles, root: Path, cache: FileCache) -> Iterator[SqlSnippet]:
    for path in discovered.other_files:
        if path.endswith(".sql"):
            yield from _file_sql(rel_path(path, root), cache.read_text(path))
    for path in discovered.go_files:
        if _SQL_SIGNAL_RE.search(cache.read_text(path)):
            yield from _inline_tokens(rel_path(path, root), "go", cache.read_go(path))
    for path in discovered.rust_files:
        if _SQL_SIGNAL_RE.search(cache.read_text(path)):
            yield from _inline_tokens(rel_path(path, root), "rust", cache.read_rust(path))
    for lang, paths in (("js", discovered.js_non_vendor_files), ("ts", discovered.ts_files)):
        for path in paths:
            if _SQL_SIGNAL_RE.search(cache.read_text(path)):
                yield from _inline_tokens(rel_path(path, root), lang, cache.read_js(path))
    for path in discovered.py_files:
        if _SQL_SIGNAL_RE.search(cache.read_text(path)) and (tree := cache.parse_ast(path)) is not None:
            yield from _python_sql(rel_path(path, root), tree)
    for path in discovered.java_files:
        text = cache.read_text(path)
        if _SQL_SIGNAL_RE.search(text):
            yield from _jvm_sql(rel_path(path, root), text)
