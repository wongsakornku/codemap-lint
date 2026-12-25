"""Extract line-aligned JavaScript or TypeScript from Vue single-file components."""
from __future__ import annotations

import re

_SCRIPT_BLOCK = re.compile(r"<script\b(?P<attrs>[^>]*)>(?P<body>[\s\S]*?)</script\s*>", re.I)
_HTML_COMMENT = re.compile(r"<!--[\s\S]*?-->")
_EXTERNAL_SCRIPT = re.compile(r"\bsrc\s*=", re.I)


def vue_script_lines(src: str) -> list[str]:
    """Mask markup while preserving script line and column positions."""
    src = _HTML_COMMENT.sub(lambda match: re.sub(r"[^\n]", " ", match[0]), src)
    lines = [" " * len(line) for line in src.removesuffix("\n").split("\n")] if src else []
    offset = line_index = 0
    for script in _SCRIPT_BLOCK.finditer(src):
        if _EXTERNAL_SCRIPT.search(script["attrs"]):
            continue
        start = script.start("body")
        line_index += src.count("\n", offset, start)
        offset = start
        column = start - src.rfind("\n", 0, start) - 1
        for index, part in enumerate(script["body"].split("\n"), line_index):
            if part and index < len(lines):
                line = lines[index]
                lines[index] = line[:column] + part + line[column + len(part):]
            column = 0
    return lines
