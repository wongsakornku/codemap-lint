"""Static source model for Robot Framework suites and resources."""
from __future__ import annotations

import re
from collections import defaultdict
from collections.abc import Iterator
from dataclasses import dataclass, field, replace
from itertools import groupby
from pathlib import Path
from typing import TYPE_CHECKING, Any

from code_map.core.models import DiscoveredFiles, OutlineItem

if TYPE_CHECKING:
    from code_map.core.cache import FileCache

_SEPARATOR = re.compile(r"[ \t]*\t[ \t]*| {2,}")
_PIPE = re.compile(r"^\|(?=\s)|(?<=\s)\|(?=\s|$)")
_HEADER = re.compile(r"\*{3}\s*(.*?)\s*\*{3}")
_ASSIGN = re.compile(r"[$@&]\{([^{}]+)\}\s*=?$")
_PARAMETER = re.compile(r"^[$@&]\{([^{}]+)\}(?:=.*)?$")
_BDD = re.compile(r"^(?:Given|When|Then|And|But)\s+", re.IGNORECASE)
_DEFINITIONS = {"test cases": "robot_test", "tasks": "robot_task", "keywords": "robot_keyword"}
_SECTION_ALIASES = {"setting": "settings", "variable": "variables", "test case": "test cases",
                    "task": "tasks", "keyword": "keywords"}
_CONTROL = {"FOR", "WHILE", "IF", "ELSE IF", "ELSE", "END", "TRY", "EXCEPT", "FINALLY", "RETURN", "BREAK", "CONTINUE"}


def robot_name(name: str, *, case_sensitive: bool = False) -> str:
    name = "".join(name.replace("_", "").split())
    return name if case_sensitive else name.casefold()


def keyword_spellings(name: str) -> tuple[str, ...]:
    stripped = _BDD.sub("", name, count=1)
    return (name, stripped) if stripped != name else (name,)


@dataclass(frozen=True, slots=True)
class RobotCall:
    line: int
    owner: int
    name: str
    args: tuple[str, ...]
    phase: int = 0
    conditional: bool = False
    wrappers: tuple[str, ...] = ()


@dataclass(frozen=True, slots=True)
class RobotImport:
    line: int
    kind: str
    name: str
    alias: str = ""


@dataclass(slots=True)
class RobotSource:
    definitions: list[OutlineItem] = field(default_factory=list)
    imports: list[RobotImport] = field(default_factory=list)
    calls: list[RobotCall] = field(default_factory=list)
    variables: dict[str, str] = field(default_factory=dict)
    bindings: dict[int, set[str]] = field(default_factory=dict)


def _rows(lines: list[str]) -> list[tuple[int, int, list[str]]]:
    rows: list[tuple[int, int, list[str]]] = []
    for line, raw in enumerate(lines, 1):
        raw = raw.rstrip()
        if raw.startswith("|") and (len(raw) == 1 or raw[1].isspace()):
            cells = [cell.strip() for cell in _PIPE.split(raw)[1:]]
            if cells and not cells[-1]:
                cells.pop()
        else:
            cells = _SEPARATOR.split(raw)
        for i, cell in enumerate(cells):
            if cell.startswith("#"):
                del cells[i:]
                break
        if not any(cells):
            continue
        first = int(cells[0] == "")
        if first < len(cells) and cells[first] == "..." and rows:
            start, _, previous = rows[-1]
            previous.extend(cells[first + 1:])
            rows[-1] = (start, line, previous)
        else:
            rows.append((line, line, cells))
    return rows


def _nested_calls(builtin: str, args: list[str]) -> Iterator[tuple[list[str], bool]]:
    if builtin == "runkeywords":
        separators = [i for i, arg in enumerate(args) if arg == "AND"]
        if separators:
            for start, stop in zip([-1, *separators], [*separators, len(args)], strict=True):
                cells = args[start + 1:stop]
                yield cells, False
        else:
            yield from (([arg], False) for arg in args)
    elif builtin in ("runkeyword", "runkeywordandcontinueonfailure", "runkeywordandignoreerror",
                     "runkeywordandreturn", "runkeywordandreturnstatus", "runkeywordandwarnonfailure"):
        yield args, False
    elif builtin in ("runkeywordif", "runkeywordunless", "waituntilkeywordsucceeds"):
        start = 2 if builtin == "waituntilkeywordsucceeds" else 1
        if builtin == "runkeywordif":
            for i, arg in enumerate(args):
                if arg in ("ELSE", "ELSE IF"):
                    yield args[start:i], True
                    start = i + (2 if arg == "ELSE IF" else 1)
        yield args[start:], True


def _calls(line: int, owner: int, cells: list[str], *, phase: int = 0, conditional: bool = False) -> list[RobotCall]:
    calls = []
    pending = [(cells, conditional, ())]
    while pending:
        cells, conditional, wrappers = pending.pop()
        if not cells or not cells[0]:
            continue
        name, *args = cells
        if not wrappers and (name in _CONTROL or name.casefold() == "none"):
            continue
        calls.append(RobotCall(line, owner, name, tuple(args), phase, conditional, wrappers))
        builtin = robot_name(keyword_spellings(name)[-1]).removeprefix("builtin.")
        children = list(_nested_calls(builtin, args))
        if children:
            ancestry = (*wrappers, name)
            pending.extend((child, conditional or guarded, ancestry) for child, guarded in reversed(children))
    return calls


def parse_robot(lines: list[str]) -> RobotSource:
    source = RobotSource()
    section = ""
    defaults: dict[str, tuple[int, list[str]]] = {}
    active_block = False
    blocks: list[tuple[str, str, int, int, list[tuple[int, list[str]]]]] = []
    for line, end, cells in _rows(lines):
        head = cells[0]
        if header := _HEADER.fullmatch(head):
            section = header[1].casefold()
            section = _SECTION_ALIASES.get(section, section)
            active_block = False
            continue
        if section == "settings" and len(cells) > 1:
            kind = head.casefold()
            if kind in ("library", "resource", "variables"):
                alias = cells[-1] if kind == "library" and len(cells) >= 4 and cells[-2] in ("AS", "WITH NAME") else ""
                source.imports.append(RobotImport(line, kind, cells[1], alias))
            elif kind in ("test setup", "test teardown", "test template", "task setup", "task teardown", "task template"):
                defaults[kind.split()[-1]] = (line, cells[1:])
            elif kind in ("suite setup", "suite teardown"):
                source.calls.extend(_calls(line, 0, cells[1:], phase=-2 if kind == "suite setup" else 2))
        elif section == "variables" and len(cells) == 2 and head.startswith("${") and head.endswith("}"):
            source.variables.setdefault(robot_name(head[2:-1]), cells[1])
        elif section in _DEFINITIONS:
            kind = _DEFINITIONS[section]
            if head:
                blocks.append((kind, head, line, end, []))
                active_block = True
            elif active_block:
                block_kind, name, start, _, rows = blocks[-1]
                rows.append((line, cells[1:]))
                blocks[-1] = (block_kind, name, start, end, rows)

    for kind, name, start, end, rows in blocks:
        settings = {cells[0][1:-1].casefold(): (line, cells[1:]) for line, cells in rows
                    if cells and cells[0].startswith("[") and cells[0].endswith("]")}
        args = settings.get("arguments", (0, []))[1]
        doc = settings.get("documentation", (0, []))[1]
        bindings = {robot_name(match[1]) for arg in args if (match := _PARAMETER.fullmatch(arg))}
        if kind == "robot_keyword":
            bindings.update(robot_name(value.split(":", 1)[0]) for value in re.findall(r"\$\{([^{}]+)\}", name))
        source.bindings[start] = bindings
        signature = f"{name}    {'    '.join(args)}" if args else name
        source.definitions.append(OutlineItem(kind, name, start, end, signature=signature, doc=" ".join(doc)))
        hooks = (defaults | settings) if kind != "robot_keyword" else settings
        for hook in ("setup", "teardown"):
            if hook in hooks:
                line, cells = hooks[hook]
                source.calls.extend(_calls(line, start, cells, phase=-1 if hook == "setup" else 1))
        template = hooks.get("template", (0, []))[1] if kind != "robot_keyword" else []
        block_depth = 0
        for line, cells in rows:
            if not cells or not cells[0] or cells[0].startswith("["):
                continue
            if cells[0] == "END":
                block_depth = max(0, block_depth - 1)
                continue
            if cells[0] in ("FOR", "WHILE", "TRY") or (cells[0] == "IF" and len(cells) == 2):
                block_depth += 1
                continue
            if template and template[0].casefold() != "none" and cells[0] not in _CONTROL:
                source.calls.extend(_calls(line, start, template + cells, conditional=bool(block_depth)))
                continue
            while cells and (assignment := _ASSIGN.fullmatch(cells[0])):
                bindings.add(robot_name(assignment[1]))
                cells = cells[1:]
            inline = bool(cells and cells[0] == "IF" and len(cells) >= 3)
            if inline:
                # Inline IF markers delimit keyword calls. Block IF has no keyword on its header.
                begin = 2
                for i in range(2, len(cells)):
                    if cells[i] in ("ELSE", "ELSE IF"):
                        source.calls.extend(_calls(line, start, cells[begin:i], conditional=True))
                        begin = i + (2 if cells[i] == "ELSE IF" else 1)
                cells = cells[begin:]
            source.calls.extend(_calls(line, start, cells, conditional=bool(block_depth) or inline))

    source.calls.sort(key=lambda call: call.line)
    return source


def outline_robot(path: str, cache: FileCache, detail: str) -> list[OutlineItem]:
    source = cache.read_robot(path)
    items = [OutlineItem(imp.kind, imp.name, imp.line, imp.line) for imp in source.imports]
    items.extend(replace(item, signature=item.signature if detail != "structure" else "",
                         doc=item.doc if detail == "docs" else "") for item in source.definitions)
    return sorted(items, key=lambda item: item.start_line)


def find_robot_symbols(
    query: str, discovered: DiscoveredFiles, root: Path, cache: FileCache, limit: int, *,
    exact: bool = False, case_sensitive: bool = False,
) -> dict[str, Any]:
    needle = robot_name(query, case_sensitive=case_sensitive)

    def matches(name: str) -> bool:
        if case_sensitive:
            return name == query if exact else query in name
        key = robot_name(name)
        return bool(needle) and (needle == key if exact else needle in key)

    hits: dict[str, list[dict[str, Any]]] = defaultdict(list)
    omitted: dict[str, int] = defaultdict(int)
    call_locations = 0

    def add(section: str, tag: str, item: dict[str, Any]) -> None:
        if limit <= 0 or len(hits[section]) < limit:
            hits[section].append(item)
        else:
            omitted[tag] += 1

    project = cache.robot_project(discovered, root)
    for fp, source in project.sources.items():
        path = fp.as_posix()
        owners = {item.start_line: item.name for item in source.definitions}
        for item in source.definitions:
            if matches(item.name):
                add("definitions", "robot_defs", {"name": item.name, "kind": item.kind,
                                                   "file": path, "line": item.start_line})
        for item in source.imports:
            if matches(item.name) or (item.alias and matches(item.alias)):
                add("imports", "robot_imports", {"name": item.name, "file": path, "line": item.line})
        for line, calls in groupby(project.calls(fp), key=lambda call: call.line):
            by_name: dict[str, dict[int, None]] = defaultdict(dict)
            for call in calls:
                if any(matches(name) for name in keyword_spellings(call.name)):
                    by_name[call.name][call.owner] = None
            if not by_name:
                continue
            if 0 < limit <= call_locations:
                omitted["robot_calls"] += 1
                continue
            call_locations += 1
            for name, owner_lines in by_name.items():
                item = {"name": name, "file": path, "line": line, "owner": owners.get(next(iter(owner_lines)), "")}
                if len(owner_lines) > 1:
                    item["owner_count"] = len(owner_lines)
                hits["calls"].append(item)
    return {**hits, "truncated": dict(omitted)}
