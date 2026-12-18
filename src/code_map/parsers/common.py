"""Shared lightweight helpers used across language parsers."""
from __future__ import annotations

import re
from typing import Any

from code_map.core.constants import DEFAULT_OUTPUT_LIMIT


def enclosing_fn(spans: list[tuple[int, int, str]], lineno: int) -> str:
    """Return the innermost function name spanning `lineno`, or empty string."""
    name = ""
    for a, b, n in spans:
        if a <= lineno <= b:
            name = n
    return name


def exact_text_pattern(query: str, case_sensitive: bool = False) -> re.Pattern[str]:
    """Build a whole-word/token regex for --exact text/string matches."""
    left = r"(?<!\w)" if query and (query[0].isalnum() or query[0] == "_") else ""
    right = r"(?!\w)" if query and (query[-1].isalnum() or query[-1] == "_") else ""
    return re.compile(left + re.escape(query) + right, 0 if case_sensitive else re.I)


def sub_limit(limit: int, default_sub: int) -> int:
    """Scale a per-bucket find limit relative to DEFAULT_OUTPUT_LIMIT."""
    if limit <= 0:
        return 0
    return default_sub if limit == DEFAULT_OUTPUT_LIMIT else limit


def cap_results(
    items: list[dict[str, Any]],
    limit: int,
    label: str,
    trunc: dict[str, int],
    *,
    q: str = "",
    raw_query: str = "",
    match_short: bool = True,
) -> list[dict[str, Any]]:
    """Rank search matches by exactness, sort deterministically, and truncate if needed."""

    def _rank(item: dict[str, Any]) -> int:
        full = str(item.get("name", ""))
        short = full.rsplit(".", 1)[-1] if match_short else ""
        if raw_query and (full == raw_query or (match_short and short == raw_query)):
            return 0
        if q and (full.lower() == q or (match_short and short.lower() == q)):
            return 1
        return 2

    ordered = sorted(
        items,
        key=lambda x: (
            _rank(x),
            x["file"],
            x.get("line", 0),
        ),
    )
    if limit <= 0 or len(ordered) <= limit:
        return ordered
    trunc[label] = len(ordered) - limit
    return ordered[:limit]
