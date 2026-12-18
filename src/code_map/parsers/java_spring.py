"""Java & Spring Boot parser: --outline, --find symbols, @Value checks, and application.{properties,yml}."""
from __future__ import annotations

import re
from bisect import bisect_right
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path
from typing import Any
from xml.etree import ElementTree

from code_map.core.cache import FileCache
from code_map.core.models import LayerFacts, Location, OutlineItem, ProjectConfig
from code_map.discovery import rel_path
from code_map.parsers.python_ast import exact_text_pattern

_SPRING_BUILTIN_PREFIXES = ("spring.", "server.", "logging.", "management.")

_JAVA_STR_COMMENT_RE = re.compile(r'"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'|//.*$')
_JAVA_CLASS_RE = re.compile(
    r"^\s*(?:(?:public|protected|private|abstract|final|static|sealed|non-sealed)\s+)*"
    r"(class|interface|enum|record)\s+([A-Za-z_][\w$]*)\b"
)
_KOTLIN_CLASS_RE = re.compile(
    r"^\s*(?:(?:public|private|protected|internal|abstract|final|open|sealed|data|inner|enum|annotation|value|fun)\s+)*"
    r"(class|interface|object)\s+([A-Za-z_][\w$]*)\b"
)
_JAVA_METHOD_RE = re.compile(
    r"^\s*(?:(?:public|protected|private|static|final|abstract|synchronized|native|strictfp|default)\s+)*"
    r"(?:<[^>]+>\s+)?(?:[A-Za-z_][\w$.<>\[\],\s?]*\s+)?([A-Za-z_][\w$]*)\s*\("
)
_KOTLIN_FUN_RE = re.compile(
    r"^\s*(?:(?:public|private|protected|internal|override|open|final|abstract|suspend|inline|tailrec|operator|infix|external)\s+)*"
    r"fun\s+(?:<[^>]+>\s+)?(?:[A-Za-z_][\w$<>?]*\.)?([A-Za-z_][\w$]*|`[^`]+`)\s*\("
)
_JAVA_CONTROL = frozenset({"if", "for", "while", "switch", "catch", "try", "synchronized", "return", "new", "throw", "else"})
_JAVA_IMPORT_RE = re.compile(r"^\s*import\s+(?:static\s+)?([A-Za-z_][\w$.*]+)(?:\s+as\s+[A-Za-z_][\w$]*)?\s*;?")

_VALUE_PAT = re.compile(
    r"""@(?:[a-z]+:)?Value\(\s*(?:""" + '"""' + r"""|["'])\\?\$\{([A-Za-z0-9_.-]+)(?::([^}"']*))?\}(?:""" + '"""' + r"""|["'])\s*\)"""
)
_SYS_ENV_PAT = re.compile(r"""\bSystem\.getenv\(\s*["']([A-Z][A-Z0-9_]*)["']\s*\)""")
_PROPERTY_SOURCE = re.compile(
    r'@(?:org\.springframework\.context\.annotation\.)?PropertySource\s*\(\s*(?:value\s*=\s*)?'
    r'(?P<locations>"[^"\\]*"|\{[^{}]*\}|\[[^\[\]]*\])\s*[,)]'
)
_PROPERTY_LOCATION = re.compile(r'"classpath:/?([\w./-]+\.properties)"')
_CONDITIONAL_PROPERTY = re.compile(
    r'@(?:org\.springframework\.boot\.autoconfigure\.condition\.)?ConditionalOnProperty\s*\('
)
_CONDITIONAL_ARG = re.compile(r'\b(prefix|name|value)\s*=')
_PROPERTY_KEY_LITERAL = r'"([A-Za-z0-9_.-]+)"'
_CONDITIONAL_VALUE = re.compile(r'\s*("([A-Za-z0-9_.-]*)"|\[[^\[\]]*\]|\{[^{}]*\})\s*(?=,|$)')

_SPRING_CLASS_BADGE_ANNS = ("@RestController", "@Controller", "@Service", "@Repository", "@Component", "@Configuration")
_SPRING_METHOD_MAP_RE = re.compile(
    r"""@(Get|Post|Put|Delete|Patch|Request)Mapping(?:\s*\(([^)]*)\))?"""
)
_QUOTED_STR_RE = re.compile(r"""["']([^"']*)["']""")
_REQ_METHOD_RE = re.compile(r"""RequestMethod\.(GET|POST|PUT|DELETE|PATCH|HEAD|OPTIONS)\b""")


def join_spring_paths(prefix: str, subpath: str) -> str:
    """Join a class-level @RequestMapping prefix and a method-level path."""
    p = (prefix or "").strip()
    s = (subpath or "").strip()
    if not p:
        return s if s.startswith("/") else ("/" + s if s else "/")
    if not s:
        return p if p.startswith("/") else "/" + p
    left = ("/" + p.lstrip("/")).rstrip("/")
    right = s.lstrip("/")
    joined = f"{left}/{right}" if right else left
    return joined or "/"


_STRING_FIELD = re.compile(r'^\s*(?:(?:public|private|protected|static)\s+)*final\s+(?:static\s+)?String\s+(\w+)\s*=\s*("[^"]*")\s*;')
_PATH_ARG = re.compile(r'(?:^|,)\s*(?:path|value)\s*=\s*')
_KOTLIN_PACKAGE = re.compile(r"^\s*package\s+([\w.]+)\s*;?\s*$")
_KOTLIN_OBJECT = re.compile(r"^\s*(?:public\s+|internal\s+)?object\s+(\w+)\s*\{")
_KOTLIN_CONST = re.compile(
    r'^\s*(?:public\s+|internal\s+)?const\s+val\s+(\w+)\s*(?::\s*String\s*)?=\s*("[^"\\$]*")\s*;?\s*$'
)
_KOTLIN_IMPORT = re.compile(r"^\s*import\s+([\w.]+)(?:\s+as\s+(\w+))?\s*;?\s*$")


@dataclass(frozen=True)
class UnresolvedSpringPath:
    expression: str


def kotlin_string_constants(lines: list[str]) -> Iterator[tuple[str, str]]:
    # shortcut: index literal top-level and object constants, leaving computed and nested values unresolved.
    package = owner = ""
    depth = 0
    code, masks = jvm_source_lines(lines)
    nonempty = [i for i, line in enumerate(code) if line.strip()]
    for index, i in enumerate(nonempty):
        line, mask = code[i], masks[i]
        if depth == 0:
            owner = ""
            if match := _KOTLIN_PACKAGE.fullmatch(line):
                package = match[1] + "."
            elif match := _KOTLIN_OBJECT.match(mask):
                owner = match[1] + "."
        if (depth == 0 or (depth == 1 and owner)) and (match := _KOTLIN_CONST.fullmatch(line)):
            if index + 1 == len(nonempty) or not code[nonempty[index + 1]].lstrip().startswith("+"):
                yield package + owner + match[1], match[2]
        depth += mask.count("{") - mask.count("}")


def index_kotlin_string_constants(files: list[str], cache: FileCache) -> dict[str, list[str]]:
    constants: dict[str, list[str]] = {}
    for fp in files:
        if fp.endswith(".kt") and re.search(r"\bconst\s+val\b", cache.read_text(fp)):
            for name, value in kotlin_string_constants(cache.read_lines(fp)):
                constants.setdefault(name, []).append(value)
    return constants


def kotlin_mapping_imports(lines: list[str], constants: dict[str, list[str]]) -> dict[str, str]:
    fields: dict[str, str] = {}
    for line in jvm_source_lines(lines)[0]:
        if match := _KOTLIN_IMPORT.fullmatch(line):
            target, alias = match.groups()
            short = alias or target.rsplit(".", 1)[-1]
            if len(values := constants.get(target, ())) == 1:
                fields[short] = values[0]
            prefix = target + "."
            for name, values in constants.items():
                if len(values) == 1 and name.startswith(prefix):
                    fields[short + name[len(target):]] = values[0]
    return fields


def _class_strings(lines: list[str], start: int) -> dict[str, str]:
    fields = {}
    depth = 0
    in_comment = False
    for idx in range(start, len(lines)):
        code, brackets, in_comment = mask_jvm_comments_and_strings(lines[idx], in_comment)
        if depth == 1 and (field := _STRING_FIELD.match(code)):
            fields[field[1]] = field[2]
        depth += brackets.count("{") - brackets.count("}")
        if depth <= 0 and "}" in brackets:
            break
    return fields


def _resolve_mapping(ann: str, fields: dict[str, str]) -> str:
    if not fields or not _SPRING_METHOD_MAP_RE.match(ann):
        return ann
    return re.sub(r'"[^"]*"|[\w.]+', lambda m: fields.get(m[0], m[0]), ann)


def extract_spring_mapping_specs(
    ann_text: str, default_method: str | None = None,
) -> list[tuple[str, str | UnresolvedSpringPath]]:
    """Parse one or more @*Mapping(...) annotations into [(METHOD, path), ...]."""
    out: list[tuple[str, str | UnresolvedSpringPath]] = []
    for m in _SPRING_METHOD_MAP_RE.finditer(ann_text):
        kind = m.group(1).upper()
        args = (m.group(2) or "").strip()
        if kind == "REQUEST":
            methods = _REQ_METHOD_RE.findall(args) or ([default_method] if default_method else ["ANY"])
        else:
            methods = [kind]
        named = _PATH_ARG.search(args)
        value = args[named.end():] if named else args
        if not value or (not named and re.match(r'\w+\s*=', value)):
            paths = [""]
        else:
            # Keep aliases together and ignore non-path attributes such as produces.
            value = re.split(r',\s*\w+\s*=', value, maxsplit=1)[0].strip()
            if value.startswith(("{", "[")):
                value = value[1:-1]
            paths = []
            for token in re.findall(r'(?:[^,"]|"[^"]*")+', value):
                literal = _QUOTED_STR_RE.fullmatch(token.strip())
                paths.append(literal[1] if literal else UnresolvedSpringPath(token.strip()))
        for path in paths:
            for verb in methods:
                out.append((verb, path))
    return out


def mask_jvm_comments_and_strings(line: str, in_block_comment: bool = False) -> tuple[str, str, bool]:
    """Return length-preserving (code_line_no_comments, bracket_line_no_str_or_comments, in_block)."""
    if not in_block_comment and "/*" not in line and "//" not in line and '"' not in line and "'" not in line:
        return line, line, False
    n = len(line)
    code_chars: list[str] = []
    bracket_chars: list[str] = []
    in_sq = False
    in_dq = False
    i = 0
    while i < n:
        ch = line[i]
        if in_block_comment:
            if ch == "*" and i + 1 < n and line[i + 1] == "/":
                code_chars.extend((" ", " "))
                bracket_chars.extend((" ", " "))
                in_block_comment = False
                i += 2
                continue
            code_chars.append(" ")
            bracket_chars.append(" ")
            i += 1
            continue
        if in_dq or in_sq:
            if ch == "\\" and i + 1 < n:
                code_chars.extend((ch, line[i + 1]))
                bracket_chars.extend((" ", " "))
                i += 2
                continue
            code_chars.append(ch)
            bracket_chars.append(" ")
            if (in_dq and ch == '"') or (in_sq and ch == "'"):
                in_dq = False
                in_sq = False
            i += 1
            continue
        if ch == "/" and i + 1 < n:
            nxt = line[i + 1]
            if nxt == "*":
                code_chars.extend((" ", " "))
                bracket_chars.extend((" ", " "))
                in_block_comment = True
                i += 2
                continue
            if nxt == "/":
                rest = n - i
                code_chars.extend(" " * rest)
                bracket_chars.extend(" " * rest)
                break
        if ch == '"':
            in_dq = True
            code_chars.append(ch)
            bracket_chars.append(" ")
        elif ch == "'":
            in_sq = True
            code_chars.append(ch)
            bracket_chars.append(" ")
        else:
            code_chars.append(ch)
            bracket_chars.append(ch)
        i += 1
    return "".join(code_chars), "".join(bracket_chars), in_block_comment


def jvm_source_lines(lines: list[str]) -> tuple[list[str], list[str]]:
    code_lines = []
    masked_lines = []
    in_comment = False
    for raw in lines:
        code, masked, in_comment = mask_jvm_comments_and_strings(raw, in_comment)
        code_lines.append(code)
        masked_lines.append(masked)
    return code_lines, masked_lines


def _paren_end(brackets: str, start: int, depth: int) -> tuple[int, int]:
    for pos in range(start, len(brackets)):
        if brackets[pos] == "(":
            depth += 1
        elif brackets[pos] == ")":
            depth -= 1
            if depth == 0:
                return pos + 1, 0
    return len(brackets), depth


def _peel_leading_annotations(code_line: str, bracket_line: str) -> tuple[list[str], str, str, int]:
    """Peel leading `@Ann(...)` / `@Marker` annotations from code_line, returning any open paren depth."""
    peeled: list[str] = []
    pos = 0
    n = len(code_line)
    while pos < n:
        while pos < n and code_line[pos].isspace():
            pos += 1
        if pos >= n or code_line[pos] != "@":
            break
        m = re.match(r"@(?:[a-z]+:)?([A-Za-z_][\w.]*)", code_line[pos:])
        if not m or m.group(1) == "interface":
            break
        j = pos + m.end()
        k = j
        while k < n and code_line[k].isspace():
            k += 1
        if k < n and code_line[k] == "(":
            end, depth = _paren_end(bracket_line, k, 0)
            peeled.append(code_line[pos:end].strip())
            if depth:
                return peeled, "", "", depth
            pos = end
        else:
            peeled.append(code_line[pos:j].strip())
            pos = j
    return peeled, code_line[pos:], bracket_line[pos:], 0


def parse_spring_properties(lines: list[str]) -> set[str]:
    """Extract property keys from Spring application*.properties."""
    keys: set[str] = set()
    for raw in lines:
        line = raw.strip()
        if not line or line.startswith(("#", "!")):
            continue
        m = re.match(r"^([A-Za-z0-9_.\[\]-]+)\s*[=:]", line)
        if m:
            keys.add(m.group(1))
    return keys


def _strip_yaml_comment(line: str) -> str:
    in_sq = False
    in_dq = False
    for i, ch in enumerate(line):
        if ch == "'" and not in_dq:
            in_sq = not in_sq
        elif ch == '"' and not in_sq:
            in_dq = not in_dq
        elif ch == "#" and not in_sq and not in_dq and (i == 0 or line[i - 1].isspace()):
            return line[:i]
    return line


def spring_yaml_key_lines(lines: list[str]) -> dict[str, list[int]]:
    """Locate dot-separated keys in Spring application*.yml/.yaml.

    A key whose only same-line text is a comment (``aig: #placeholder#``) is a
    scalar. An empty value is a map only when a later line is indented under it.
    """
    keys: dict[str, list[int]] = {}
    stack: list[tuple[int, str]] = []
    parsed: list[tuple[int, int, str, str]] = []
    block_indent: int | None = None
    for lineno, raw in enumerate(lines, 1):
        cleaned = _strip_yaml_comment(raw).rstrip()
        stripped = cleaned.strip()
        if not stripped:
            continue
        if stripped in ("---", "..."):
            parsed.append((lineno, -1, "", ""))
            block_indent = None
            continue
        indent = len(cleaned) - len(cleaned.lstrip())
        if block_indent is not None and indent > block_indent:
            continue
        block_indent = None
        if stripped.startswith("-"):
            continue
        match = re.match(r"""^\s*(?P<quote>["']?)([A-Za-z0-9_.\[\]-]+)(?P=quote)\s*:\s*(.*)$""", cleaned)
        if not match:
            continue
        val = (match.group(3) or "").strip()
        if val.startswith(("|", ">")):
            block_indent = indent
        parsed.append((lineno, indent, match.group(2), val))
    for index, (lineno, indent, key, val) in enumerate(parsed):
        while stack and stack[-1][0] >= indent:
            stack.pop()
        if not key:
            continue
        full_key = ".".join([*(part for _, part in stack), key])
        child_indent = parsed[index + 1][1] if index + 1 < len(parsed) else -1
        nested = not val and child_indent > indent
        if nested:
            stack.append((indent, key))
            continue
        keys.setdefault(full_key, []).append(lineno)
    return keys


_SIMPLE_CONFIG_TYPES = frozenset(
    {
        "String",
        "Int",
        "Integer",
        "Long",
        "Boolean",
        "Bool",
        "Double",
        "Float",
        "Short",
        "Byte",
        "Char",
        "Character",
        "Duration",
        "BigDecimal",
        "BigInteger",
        "UUID",
        "Instant",
        "LocalDate",
        "LocalDateTime",
        "OffsetDateTime",
        "Map",
        "List",
        "Set",
        "Collection",
        "Iterable",
        "Optional",
        "Object",
        "Number",
        "Void",
        "Unit",
        "Any",
    }
)
_TYPE_DECL_RE = re.compile(r"\b(?:class|record|object|interface|enum)\b")
_CLASS_NAME_RE = re.compile(r"\b(?:class|record|object)\s+([A-Za-z_][\w$]*)")
_KT_PROP_RE = re.compile(r"\b(?:val|var)\s+([A-Za-z_][\w$]*)\s*:\s*([A-Za-z_][\w$]*)")
_JAVA_FIELD_RE = re.compile(
    r"^\s*(?:(?:public|protected|private|internal|static|final|volatile|transient|lateinit|open|const|override)\s+)*"
    r"([A-Za-z_][\w$]*)\s+([A-Za-z_][\w$]*)\s*(?:=|;)"
)
_RECORD_COMPONENT_RE = re.compile(r"\b([A-Za-z_][\w$]*)\s+([A-Za-z_][\w$]*)\s*(?:,|$)")


def _relax_segment(name: str) -> str:
    """Spring relaxed binding: camelCase and snake_case become kebab-case."""
    spaced = re.sub(r"([a-z0-9])([A-Z])", r"\1-\2", name)
    return spaced.replace("_", "-").lower()


def _props_prefix(code: str, start: int) -> str:
    i = start
    while i < len(code) and code[i].isspace():
        i += 1
    if i >= len(code) or code[i] != "(":
        return ""
    depth = 0
    quote: str | None = None
    buf: list[str] = []
    for ch in code[i:]:
        buf.append(ch)
        if quote:
            if ch == quote:
                quote = None
            continue
        if ch in ("'", '"'):
            quote = ch
        elif ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                break
    inside = "".join(buf)[1:-1]
    named = re.search(r"""\b(?:prefix|value)\s*=\s*["']([^"']+)["']""", inside)
    if named:
        return named.group(1)
    positional = re.match(r"""\s*["']([^"']+)["']""", inside)
    return positional.group(1) if positional else ""


def _ctor_props(header: str, kind: str) -> list[tuple[str, str]]:
    found = [(name, typ) for name, typ in _KT_PROP_RE.findall(header)]
    if found or kind != "record":
        return found
    return [
        (name, typ)
        for typ, name in _RECORD_COMPONENT_RE.findall(header[1:-1])
        if typ not in {"class", "record", "object"}
    ]


def _line_fields(line: str) -> list[tuple[str, str]]:
    found = [(name, typ) for name, typ in _KT_PROP_RE.findall(line)]
    if found:
        return found
    match = _JAVA_FIELD_RE.match(line)
    if not match or match.group(2) in {"class", "record", "object", "interface", "enum", "fun"}:
        return []
    return [(match.group(2), match.group(1))]


def _body_fields(code: str, brackets: str) -> list[tuple[str, str]]:
    fields: list[tuple[str, str]] = []
    code_lines = code.split("\n")
    bracket_lines = brackets.split("\n")
    brace = paren = 0
    index = 0
    while index < len(code_lines):
        line = code_lines[index]
        bline = bracket_lines[index] if index < len(bracket_lines) else ""
        if brace == 0 and paren == 0 and _TYPE_DECL_RE.search(line):
            base_brace, base_paren = brace, paren
            seen_inner = False
            while index < len(code_lines):
                nested = bracket_lines[index] if index < len(bracket_lines) else ""
                for ch in nested:
                    if ch == "{":
                        brace += 1
                    elif ch == "}":
                        brace -= 1
                    elif ch == "(":
                        paren += 1
                    elif ch == ")":
                        paren -= 1
                if brace > base_brace or paren > base_paren:
                    seen_inner = True
                index += 1
                if not seen_inner or (brace <= base_brace and paren <= base_paren):
                    break
            continue
        if brace == 0 and paren == 0:
            fields.extend(_line_fields(line))
        for ch in bline:
            if ch == "{":
                brace += 1
            elif ch == "}":
                brace -= 1
            elif ch == "(":
                paren += 1
            elif ch == ")":
                paren -= 1
        index += 1
    return fields


def _brace_end(brackets: str, open_idx: int) -> int:
    depth = 0
    for pos in range(open_idx, len(brackets)):
        if brackets[pos] == "{":
            depth += 1
        elif brackets[pos] == "}":
            depth -= 1
            if depth == 0:
                return pos
    return len(brackets)


def _collect_config_types(code: str, brackets: str) -> dict[str, list[tuple[str, str]]]:
    types: dict[str, list[tuple[str, str]]] = {}
    for match in re.finditer(r"\b(class|record|object)\s+([A-Za-z_][\w$]*)", code):
        name = match.group(2)
        if name in types:
            continue
        pos = match.end()
        cursor = pos
        while cursor < len(brackets) and brackets[cursor].isspace():
            cursor += 1
        props: list[tuple[str, str]] = []
        header_end = pos
        if cursor < len(brackets) and brackets[cursor] == "(":
            header_end, _ = _paren_end(brackets, cursor, 0)
            props.extend(_ctor_props(code[cursor:header_end], match.group(1)))
        brace = brackets.find("{", header_end)
        gap = code[header_end:brace] if brace >= 0 else ""
        if brace < 0 or re.search(r"[;{}]", gap):
            types[name] = props
            continue
        body_end = _brace_end(brackets, brace)
        props.extend(_body_fields(code[brace + 1 : body_end], brackets[brace + 1 : body_end]))
        types[name] = props
    return types


def _field_paths(type_name: str, types: dict[str, list[tuple[str, str]]], seen: frozenset[str]) -> list[list[str]]:
    if type_name in seen:
        return []
    nested = seen | {type_name}
    paths: list[list[str]] = []
    for field, typ in types.get(type_name, []):
        if typ in types and typ not in _SIMPLE_CONFIG_TYPES:
            for child in _field_paths(typ, types, nested):
                paths.append([field, *child])
        else:
            paths.append([field])
    return paths


def _leaf_key_forms(prefix: str, parts: list[str]) -> set[str]:
    chains = (
        parts,
        [_relax_segment(part) for part in parts],
        [_relax_segment(part).replace("-", "_") for part in parts],
    )
    prefixes = [prefix]
    relaxed = ".".join(_relax_segment(part) for part in prefix.split(".") if part)
    underscored = relaxed.replace("-", "_")
    for extra in (relaxed, underscored):
        if extra and extra not in prefixes:
            prefixes.append(extra)
    return {f"{pre}.{'.'.join(chain)}" for pre in prefixes for chain in chains}


def configuration_property_keys(lines: list[str]) -> set[str]:
    """Keys bound by @ConfigurationProperties, in literal, kebab, and snake forms."""
    if not any("ConfigurationProperties" in line for line in lines):
        return set()
    code_lines, bracket_lines = jvm_source_lines(lines)
    code = "\n".join(code_lines)
    brackets = "\n".join(bracket_lines)
    types = _collect_config_types(code, brackets)
    keys: set[str] = set()
    for match in re.finditer(r"@ConfigurationProperties\b", code):
        prefix = _props_prefix(code, match.end())
        if not prefix or "${" in prefix:
            continue
        tail = code[match.end() : match.end() + 800]
        declared = _CLASS_NAME_RE.search(tail)
        if not declared:
            continue
        for parts in _field_paths(declared.group(1), types, frozenset()):
            keys.update(_leaf_key_forms(prefix, parts))
    return keys


def conditional_property_reads(lines: list[str]) -> Iterator[tuple[int, str]]:
    code_lines, masks = jvm_source_lines(lines)
    code = "\n".join(code_lines)
    masked = "\n".join(masks)
    newlines = [match.start() for match in re.finditer("\n", code)]
    for annotation in _CONDITIONAL_PROPERTY.finditer(masked):
        end, depth = _paren_end(masked, annotation.end() - 1, 0)
        if depth:
            continue
        start = annotation.end()
        args = code[start : end - 1]
        names: set[str] = set()
        prefix = ""
        for arg in _CONDITIONAL_ARG.finditer(masked[start : end - 1]):
            value = _CONDITIONAL_VALUE.match(args, arg.end())
            if arg[1] == "prefix":
                if value is None or value[2] is None:
                    break
                prefix = value[2].rstrip(".") + "." if value[2] else ""
            elif value:
                items = [value[1]] if value[2] is not None else value[1][1:-1].rstrip().rstrip(",").split(",")
                if all(re.fullmatch(_PROPERTY_KEY_LITERAL, item.strip()) for item in items):
                    names.update(item.strip()[1:-1] for item in items)
        else:
            if not names and (value := _CONDITIONAL_VALUE.match(args)) and value[2]:
                names.add(value[2])
            lineno = bisect_right(newlines, annotation.start()) + 1
            for name in sorted(names):
                yield lineno, prefix + name


def _java_block_end(lines: list[str], start_idx: int) -> int:
    brace_depth = 0
    paren_depth = 0
    seen_open = False
    for idx in range(start_idx, len(lines)):
        cleaned = _JAVA_STR_COMMENT_RE.sub("", lines[idx])
        for ch in cleaned:
            if ch == "(":
                paren_depth += 1
            elif ch == ")":
                paren_depth = max(0, paren_depth - 1)
            elif ch == "{":
                brace_depth += 1
                seen_open = True
            elif ch == "}":
                brace_depth -= 1
                if seen_open and brace_depth <= 0:
                    return idx + 1
            elif ch == ";" and not seen_open and paren_depth <= 0:
                return idx + 1
        if not seen_open and paren_depth <= 0 and idx == start_idx and "=" in cleaned and "{" not in cleaned:
            if not lines[idx].rstrip().endswith("="):
                return idx + 1
        if not seen_open and paren_depth <= 0 and cleaned.rstrip().endswith(")") and "{" not in cleaned:
            nxt = ""
            for j in range(idx + 1, min(len(lines), idx + 4)):
                s = lines[j].strip()
                if s and not s.startswith("//"):
                    nxt = s
                    break
            if not nxt.startswith(("{", ":", "=", ".")):
                return idx + 1
    return start_idx + 1


def _match_jvm_class(line: str) -> re.Match[str] | None:
    return _JAVA_CLASS_RE.match(line) or _KOTLIN_CLASS_RE.match(line)


def iter_java_members(
    lines: list[str], *, include_end: bool = True, mapping_imports: dict[str, str] | None = None,
):
    """Yield (lineno, kind, name, cls_prefix, end_line, ann_entries) for Java/Kotlin types & methods.

    ``ann_entries`` is a list of ``(start_lineno, full_annotation_text)``.
    """
    pending_anns: list[tuple[int, str]] = []
    in_ann_parens = 0
    brace_depth = 0
    class_stack: list[tuple[int, str, tuple[str | UnresolvedSpringPath, ...], dict[str, str]]] = []
    has_fields = any("Mapping" in line for line in lines) and any(_STRING_FIELD.match(line) for line in lines)
    pending_class: tuple[int, str, tuple[str | UnresolvedSpringPath, ...], dict[str, str]] | None = None
    in_block_comment = False

    def _advance_braces(delta: int) -> None:
        nonlocal brace_depth, pending_class
        prev = brace_depth
        brace_depth += delta
        if pending_class is not None and brace_depth > prev == pending_class[0]:
            class_stack.append((brace_depth, *pending_class[1:]))
            pending_class = None

    for idx, raw in enumerate(lines):
        lineno = idx + 1
        code_line, bracket_line, in_block_comment = mask_jvm_comments_and_strings(raw, in_block_comment)
        stripped = code_line.strip()
        if not stripped:
            continue

        while class_stack and brace_depth < class_stack[-1][0]:
            class_stack.pop()

        if in_ann_parens > 0 and pending_anns:
            prev_ln, prev_txt = pending_anns[-1]
            end, in_ann_parens = _paren_end(bracket_line, 0, in_ann_parens)
            pending_anns[-1] = (prev_ln, prev_txt + " " + code_line[:end].strip())
            code_line = code_line[end:]
            bracket_line = bracket_line[end:]
            stripped = code_line.strip()
            if not stripped:
                continue

        if stripped.startswith("@"):
            peeled, rem_code, rem_bracket, open_parens = _peel_leading_annotations(code_line, bracket_line)
            for p_ann in peeled:
                pending_anns.append((lineno, p_ann))
            if open_parens > 0:
                in_ann_parens = open_parens
                continue
            if not rem_code.strip():
                continue
            code_line = rem_code
            bracket_line = rem_bracket
            stripped = code_line.strip()

        delta = bracket_line.count("{") - bracket_line.count("}")
        has_open_brace = "{" in bracket_line
        has_semi = ";" in bracket_line

        cm = _match_jvm_class(code_line)
        if cm:
            kind, name = cm.group(1), cm.group(2)
            if kind == "class" and re.search(r"\bdata\s+class\b", cm[0]):
                kind = "data class"
            end = _java_block_end(lines, idx) if include_end else lineno
            fields = _class_strings(lines, idx) if has_fields else {}
            fields.update({f"{name}.{field}": value for field, value in fields.items()})
            fields = (mapping_imports or {}) | fields
            ann_blob = " ".join(_resolve_mapping(txt, fields) for _, txt in pending_anns)
            class_specs = extract_spring_mapping_specs(ann_blob)
            class_prefixes = tuple(dict.fromkeys(path for _, path in class_specs)) or ("",)
            yield (lineno, kind, name, class_prefixes, end, list(pending_anns))
            pending_anns.clear()
            pending_class = None
            outer = brace_depth
            _advance_braces(delta)
            if has_open_brace:
                class_stack.append((brace_depth, name, class_prefixes, fields))
            elif not has_semi:
                pending_class = (outer, name, class_prefixes, fields)
            continue

        if pending_anns and class_stack:
            fields = class_stack[-1][3]
            pending_anns = [(ln, _resolve_mapping(txt, fields)) for ln, txt in pending_anns]

        kfm = _KOTLIN_FUN_RE.match(code_line)
        if kfm and (brace_depth == 0 or (class_stack and brace_depth == class_stack[-1][0])):
            if pending_class is not None and brace_depth == pending_class[0]:
                pending_class = None
            mname = kfm.group(1).strip("`")
            end = _java_block_end(lines, idx) if include_end else lineno
            if class_stack and brace_depth == class_stack[-1][0]:
                cls_name = class_stack[-1][1]
                cls_prefix = class_stack[-1][2]
                yield (lineno, "method", f"{cls_name}.{mname}", cls_prefix, end, list(pending_anns))
            else:
                yield (lineno, "fn", mname, ("",), end, list(pending_anns))
            pending_anns.clear()
            _advance_braces(delta)
            continue

        in_class_body = bool(class_stack and brace_depth == class_stack[-1][0])
        if in_class_body and "=" not in code_line.split("(", 1)[0]:
            mm = _JAVA_METHOD_RE.match(code_line)
            if (
                mm and mm[1] not in _JAVA_CONTROL
                and (mm[1] == class_stack[-1][1] or code_line[:mm.start(1)].strip())
            ):
                mname = mm.group(1)
                cls_name = class_stack[-1][1]
                cls_prefix = class_stack[-1][2]
                end = _java_block_end(lines, idx) if include_end else lineno
                yield (lineno, "method", f"{cls_name}.{mname}", cls_prefix, end, list(pending_anns))
                pending_anns.clear()
                _advance_braces(delta)
                continue

        pending_anns.clear()
        _advance_braces(delta)


_OPERATOR = re.compile(
    r"\.\s*(block|blockFirst|blockLast|blockOptional|fromCallable|fromIterable|defer|justOrEmpty|just|subscribeOn|publishOn|"
    r"timeout|retryWhen|retry|onErrorResume|onErrorReturn|switchIfEmpty|zipWith|then|collectList|"
    r"flatMapMany|flatMapIterable|flatMap|verifyComplete|expectError|expectErrorMatches|verifyError|subscribe)\s*[({]"
)


def _operators(lines: list[str], masked: list[str], start: int, end: int) -> tuple[dict[str, Any], ...]:
    ops = []
    pending = []
    for line in range(start, end + 1):
        brackets = masked[line - 1]
        matches = {m.end() - 1: m[1] for m in _OPERATOR.finditer(brackets)}
        if not matches and not pending:
            continue
        for token in re.finditer(r"[(){}]", brackets):
            ch = token[0]
            if ch in "({":
                op = None
                if name := matches.get(token.start()):
                    op = {"name": name, "line": line, "text": lines[line - 1].strip()}
                    ops.append(op)
                pending.append(op)
            elif pending:
                op = pending.pop()
                if op and line > op["line"]:
                    op["end"] = line
    return tuple(ops)


def maven_entries(text: str, rel: str) -> list[dict[str, Any]]:
    try:
        project = ElementTree.fromstring(text)
    except (ElementTree.ParseError, LookupError):
        return []
    for node in project.iter():
        node.tag = node.tag.split("}")[-1]
    # Match artifact positions in document order, including parent and managed entries.
    clean = re.sub(r"<!--.*?-->", lambda m: "\n" * m[0].count("\n"), text, flags=re.S)
    tags = re.finditer(r"<(?:[\w.-]+:)?artifactId\b", clean)
    locations = {}
    line = 1
    offset = 0
    for node, tag in zip(project.iter("artifactId"), tags, strict=False):
        line += clean.count("\n", offset, tag.start())
        offset = tag.start()
        locations[node] = line
    result = []
    for path in ("dependencies/dependency", "build/plugins/plugin"):
        for node in project.findall(path):
            artifact = node.find("artifactId")
            if artifact is None or not artifact.text:
                continue
            entry = {
                "kind": node.tag,
                "name": artifact.text.strip(),
                "file": rel,
                "line": locations.get(artifact, 1),
                "group": node.findtext("groupId", ""),
            }
            roots = {}
            for execution in [node, *node.findall("executions/execution")]:
                sources = [
                    src.text.strip().removeprefix("${project.basedir}/")
                    for src in execution.findall("configuration/sourceDirs/*") if src.text
                ]
                if sources:
                    roots[execution.findtext("id") or execution.findtext("phase") or "default"] = sources
            if roots:
                entry["source_roots"] = roots
            result.append(entry)
    return result


def outline_java(lines: list[str], *, mapping_imports: dict[str, str] | None = None) -> list[OutlineItem]:
    """Extract Java classes, interfaces, enums, records, methods, and Spring annotations."""
    items: list[OutlineItem] = []
    masked = jvm_source_lines(lines)[1]
    for lineno, kind, name, cls_prefixes, end, ann_entries in iter_java_members(lines, mapping_imports=mapping_imports):
        ann_blob = " ".join(txt for _, txt in ann_entries)
        if kind not in ("method", "fn"):
            badges = [a for a in _SPRING_CLASS_BADGE_ANNS if a in ann_blob]
            badges.extend(prefix for prefix in cls_prefixes if isinstance(prefix, str) and prefix)
            items.append(OutlineItem(kind, name, lineno, end, extra=" ".join(badges)))
        else:
            specs = extract_spring_mapping_specs(ann_blob)
            badge_parts = ["@Deprecated"] if "@Deprecated" in ann_blob else []
            for verb, sub in specs:
                for prefix in cls_prefixes:
                    path = join_spring_paths(prefix, sub) if isinstance(prefix, str) and isinstance(sub, str) else "(unresolved)"
                    badge_parts.append(f"{verb} {path}")
            suspend = bool(re.search(r"\bsuspend\s+fun\b", lines[lineno - 1]))
            items.append(OutlineItem(kind, name, lineno, end, extra=", ".join(badge_parts),
                                     suspend=suspend, operators=_operators(lines, masked, lineno, end)))
    return items


_OPERATOR_NAMES = frozenset(
    "block blockFirst blockLast blockOptional fromCallable fromIterable defer justOrEmpty just "
    "subscribeOn publishOn timeout retryWhen retry onErrorResume onErrorReturn switchIfEmpty "
    "zipWith then collectList flatMapMany flatMapIterable flatMap verifyComplete expectError "
    "expectErrorMatches verifyError subscribe".split()
)
_TYPE_KT = re.compile(r"\b(\w+)\s*:\s*([A-Z]\w*)\b")
_TYPE_JAVA = re.compile(r"\b([A-Z]\w*)\s+([a-z]\w*)\s*[,;)=]")
_RECEIVER_CALL = re.compile(r"\b(\w+)\s*(?:\?\.|\.|::)\s*(\w+)\s*(?:\(|$)")


def jvm_dotted_call_pattern(query: str, *, case_sensitive: bool = False) -> re.Pattern[str] | None:
    parts = query.split(".")
    if len(parts) < 2 or not all(part.isidentifier() for part in parts):
        return None
    separator = r"\s*\??\.\s*"
    receiver = separator.join(re.escape(part) for part in parts[:-1])
    return re.compile(
        rf"(?<![\w$])({receiver}){separator}({re.escape(parts[-1])})\s*\(",
        0 if case_sensitive else re.IGNORECASE,
    )


def _query_hits_operator(query: str, q: str, *, exact: bool, case_sensitive: bool) -> bool:
    """True when the query can name a Reactor operator. Short substrings do not."""
    probe = query if case_sensitive else q
    if exact:
        return any((name if case_sensitive else name.lower()) == probe for name in _OPERATOR_NAMES)
    if len(probe) < 3:
        return False
    return any(probe in (name if case_sensitive else name.lower()) for name in _OPERATOR_NAMES)


def _field_types(masked: list[str]) -> dict[str, set[str]]:
    types: dict[str, set[str]] = {}
    for brackets in masked:
        for field in _TYPE_KT.finditer(brackets):
            types.setdefault(field[1], set()).add(field[2])
        for field in _TYPE_JAVA.finditer(brackets):
            types.setdefault(field[2], set()).add(field[1])
    return types


def _joined_call(masked: list[str], line: int) -> str:
    code = masked[line - 1]
    if line > 1 and code.lstrip().startswith("."):
        previous = masked[line - 2].rstrip()
        if previous and previous[-1].isalnum():
            return previous + code
    return code


def find_java_symbols(
    query: str,
    files: list[str],
    root: Path,
    cache: FileCache,
    limit: int = 40,
    exact: bool = False,
    case_sensitive: bool = False,
    covered_locs: set[tuple[str, int]] | None = None,
) -> dict[str, Any]:
    """Search Java/Kotlin files for class/method definitions, calls, and imports."""
    q = query.lower()
    needle = query if case_sensitive else q

    def _match_name(cand: str) -> bool:
        if case_sensitive:
            return cand == query if exact else query in cand
        cl = cand.lower()
        return cl == q if exact else q in cl

    def _name_equals(cand: str) -> bool:
        return cand == query if case_sensitive else cand.lower() == q

    wants_ops = _query_hits_operator(query, q, exact=exact, case_sensitive=case_sensitive)
    wants_step = _match_name("StepVerifier")
    defs: list[dict[str, Any]] = []
    imports: list[dict[str, Any]] = []
    contexts: list[dict[str, Any]] = []
    methods_by_file: dict[str, list[tuple[int, str]]] = {}
    lines_by_file: dict[str, list[str]] = {}
    exact_methods: list[tuple[str, int, str]] = []
    qualified = jvm_dotted_call_pattern(query, case_sensitive=case_sensitive)

    def _file_has_needle(lines: list[str]) -> bool:
        if case_sensitive:
            return any(needle in line for line in lines)
        return any(needle in line.lower() for line in lines)

    for fp in files:
        rel = rel_path(fp, root)
        lines = cache.read_lines(fp)
        if not _file_has_needle(lines) and not (qualified and qualified.search(cache.read_text(fp))):
            continue
        lines_by_file[rel] = lines
        for lineno, kind, name, _cls_prefixes, _end, _anns in iter_java_members(lines, include_end=False):
            short_name = name.rsplit(".", 1)[-1]
            if _match_name(short_name) or _match_name(name):
                defs.append({"name": name, "kind": kind, "file": rel, "line": lineno})
            if kind not in ("method", "fn"):
                continue
            methods_by_file.setdefault(rel, []).append((lineno, name))
            if _name_equals(short_name) or _name_equals(name):
                exact_methods.append((rel, lineno, name))
        for lineno, line in enumerate(lines, 1):
            if needle not in (line if case_sensitive else line.lower()):
                continue
            im = _JAVA_IMPORT_RE.match(line)
            if im:
                imp = im.group(1)
                short_imp = imp.rsplit(".", 1)[-1]
                short_hit = short_imp == query if case_sensitive else short_imp.lower() == q
                if _match_name(imp) or (exact and short_hit):
                    imports.append({"name": imp, "file": rel, "line": lineno})

    def_names = sorted({d["name"].rsplit(".", 1)[-1] for d in defs})
    candidates: dict[str, set[str]] = {}
    for definition in defs:
        if definition["kind"] == "method":
            name = definition["name"]
            candidates.setdefault(name.rsplit(".", 1)[-1], set()).add(name)
    calls: list[dict[str, Any]] = []
    alt = "|".join(re.escape(n) for n in def_names)
    call_pat = re.compile(rf"(?:(?<!\w)`?({alt})`?\s*\(|::`?({alt})`?\b)") if def_names else None
    masks: dict[str, list[str]] = {}

    def _masked(rel: str) -> list[str]:
        if rel not in masks:
            masks[rel] = jvm_source_lines(lines_by_file[rel])[1]
        return masks[rel]

    if qualified:
        for rel in lines_by_file:
            source = "\n".join(_masked(rel))
            newlines = [match.start() for match in re.finditer("\n", source)]
            seen_lines: set[int] = set()
            for site in qualified.finditer(source):
                lineno = bisect_right(newlines, site.start(2)) + 1
                if lineno in seen_lines:
                    continue
                seen_lines.add(lineno)
                receiver = re.sub(r"[\s?]+", "", site[1])
                calls.append({"name": site[2], "receiver": receiver, "file": rel, "line": lineno})
    text_pat = exact_text_pattern(query, case_sensitive=case_sensitive) if exact else None
    def_locs = {(d["file"], d["line"]) for d in defs}

    if not qualified and call_pat is not None:
        for rel, lines in lines_by_file.items():
            in_block = False
            for lineno, raw_line in enumerate(lines, 1):
                _code_line, bracket_line, in_block = mask_jvm_comments_and_strings(raw_line, in_block)
                if (rel, lineno) in def_locs:
                    continue
                if needle not in (bracket_line if case_sensitive else bracket_line.lower()):
                    continue
                if text_pat is not None and not text_pat.search(bracket_line):
                    continue
                for cname in {m.group(1) or m.group(2) for m in call_pat.finditer(bracket_line)}:
                    if not _match_name(cname):
                        continue
                    call = {"name": cname, "file": rel, "line": lineno}
                    if len(candidates.get(cname, ())) > 1:
                        call["candidates"] = sorted(candidates[cname])
                    calls.append(call)

    ends_by_file: dict[str, dict[int, int]] = {}

    def _owner(rel: str, line: int) -> str:
        methods = methods_by_file.get(rel) or []
        lines = lines_by_file[rel]
        ends = ends_by_file.setdefault(rel, {})
        idx = bisect_right(methods, (line, "\uffff")) - 1
        while idx >= 0:
            start, name = methods[idx]
            end = ends.get(start)
            if end is None:
                end = _java_block_end(lines, start - 1)
                ends[start] = end
            if start <= line <= end:
                return name
            idx -= 1
        return ""

    # Receiver types are useful for a handful of call sites. A substring such as
    # "get" matches hundreds of .get() calls, and resolving each one costs more
    # than the text can usefully show.
    exact_calls = calls if qualified else [call for call in calls if _name_equals(call["name"])]
    types_by_file: dict[str, dict[str, set[str]]] = {}

    def _types(rel: str) -> dict[str, set[str]]:
        if rel not in types_by_file:
            types_by_file[rel] = _field_types(_masked(rel))
        return types_by_file[rel]

    if 0 < len(exact_calls) <= 40:
        for call in exact_calls:
            rel = call["file"]
            if qualified:
                receivers = [call["receiver"].rsplit(".", 1)[-1]]
            else:
                code = _joined_call(_masked(rel), call["line"])
                receivers = [site[1] for site in _RECEIVER_CALL.finditer(code) if site[2] == call["name"]]
            for receiver in receivers:
                possible = _types(rel).get(receiver, ())
                if len(possible) == 1:
                    call["receiver_type"] = next(iter(possible))
                    call.pop("candidates", None)
                    break
            if owner := _owner(rel, call["line"]):
                call["owner"] = owner

    seen_contexts: set[tuple[str, int]] = set()

    def _add_context(
        rel: str, lineno: int, name: str, end: int, ops: tuple[dict[str, Any], ...],
        *, with_calls: bool,
    ) -> None:
        if (rel, lineno) in seen_contexts:
            return
        edges: list[dict[str, Any]] = []
        if with_calls:
            masked = _masked(rel)
            types = _types(rel)
            seen_edges: set[tuple[int, str, str]] = set()
            for line in range(lineno, end + 1):
                for site in _RECEIVER_CALL.finditer(_joined_call(masked, line)):
                    receiver, method = site.groups()
                    possible = types.get(receiver, ())
                    if len(possible) != 1:
                        continue
                    key = (line, receiver, method)
                    if key in seen_edges:
                        continue
                    seen_edges.add(key)
                    edges.append({
                        "receiver": receiver,
                        "type": next(iter(possible)),
                        "method": method,
                        "line": line,
                    })
        if not ops and not edges and not wants_step:
            return
        seen_contexts.add((rel, lineno))
        contexts.append({
            "name": name,
            "file": rel,
            "line": lineno,
            "end": end,
            "operators": list(ops),
            "calls": edges,
        })

    for rel, lineno, name in exact_methods:
        lines = lines_by_file[rel]
        end = _java_block_end(lines, lineno - 1)
        _add_context(rel, lineno, name, end, _operators(lines, _masked(rel), lineno, end), with_calls=True)

    if wants_ops or wants_step:
        for rel, methods in methods_by_file.items():
            lines = lines_by_file[rel]
            for lineno, name in methods:
                if (rel, lineno) in seen_contexts:
                    continue
                end = _java_block_end(lines, lineno - 1)
                body = "\n".join(lines[lineno - 1:end])
                probe = body if case_sensitive else body.lower()
                step_hit = wants_step and "StepVerifier" in body
                if step_hit or (wants_ops and needle in probe):
                    ops = _operators(lines, _masked(rel), lineno, end)
                    if step_hit or any(_match_name(op["name"]) for op in ops):
                        _add_context(rel, lineno, name, end, ops, with_calls=wants_ops)

    if covered_locs is not None:
        for ctx in contexts:
            for op in ctx["operators"]:
                covered_locs.add((ctx["file"], op["line"]))
            for edge in ctx["calls"]:
                covered_locs.add((ctx["file"], edge["line"]))
        for bucket in (defs, calls, imports):
            for item in bucket:
                covered_locs.add((item["file"], item["line"]))

    def _cap(items: list[dict[str, Any]], lim: int, label: str, trunc: dict[str, int]) -> list[dict[str, Any]]:
        def _rank(name_val: str) -> int:
            short_val = name_val.rsplit(".", 1)[-1]
            if short_val == query or name_val == query:
                return 0
            if short_val.lower() == q or name_val.lower() == q:
                return 1
            return 2

        ordered = sorted(
            items,
            key=lambda x: (
                _rank(str(x.get("name", ""))),
                x["file"],
                x["line"],
            ),
        )
        if lim <= 0 or len(ordered) <= lim:
            return ordered
        trunc[label] = len(ordered) - lim
        return ordered[:lim]

    trunc: dict[str, int] = {}
    return {
        "contexts": _cap(contexts, limit, "java_contexts", trunc),
        "definitions": _cap(defs, limit, "java_defs", trunc),
        "calls": _cap(calls, limit, "java_calls", trunc),
        "imports": _cap(imports, limit, "java_imports", trunc),
        "truncated": trunc,
    }


_CLIENT_BASE = re.compile(r'\b(\w+)\s*=\s*[\w.()]*\.baseUrl\(\s*("[^"]*"|\w+)\s*\)')
_CLIENT_URI = re.compile(
    r'\b(\w+)\s*\.\s*(get|post|put|patch|delete|head|options)\s*\(\s*\)\s*\.uri\s*\('
)
_CLIENT_LITERAL = re.compile(r'"([^"]*)"|(-?\d+|true|false)')


def webclient_calls(lines: list[str], rel: str) -> list[dict[str, Any]]:
    code_lines, masks = jvm_source_lines(lines)
    code = "\n".join(code_lines)
    mask = "\n".join(masks)
    bases = {}
    config_keys = {}
    for value in _VALUE_PAT.finditer(code):
        field = re.match(r"\s*(?:(?:private|final|protected)\s+)*String\s+(\w+)", code[value.end():])
        if field:
            config_keys[field[1]] = value[1]
    clients = set(re.findall(r"\bWebClient\s+(\w+)", mask))
    clients.update(re.findall(r"\b(\w+)\s*:\s*WebClient\b", mask))
    for match in _CLIENT_BASE.finditer(code):
        bases.setdefault(match[1], set()).add(match[2])
    calls = []
    for match in _CLIENT_URI.finditer(mask):
        if match[1] not in clients and match[1] not in bases:
            continue
        end, depth = _paren_end(mask, match.end(), 1)
        if depth:
            continue
        args = code[match.end():end - 1].strip()
        path = re.match(r'(?:\w+\s*->\s*\w+\.path\(\s*)?"([^"]*)"', args)
        if not path:
            continue
        template = path[1]
        call = {"method": match[2].upper(), "template": template, "file": rel,
                "line": code.count("\n", 0, match.start()) + 1}
        base = ""
        if len(bases.get(match[1], ())) == 1:
            value = next(iter(bases[match[1]]))
            if value.startswith('"'):
                base = value[1:-1]
                call["base_url"] = base
            else:
                call["base_ref"] = config_keys.get(value, value)
        uri = template
        values = args[path.end():].split(",")[1:] if args.startswith('"') else []
        for arg in values:
            literal = _CLIENT_LITERAL.fullmatch(arg.strip())
            if not literal:
                break
            uri = re.sub(r"\{[^}]+\}", lambda _, literal=literal: literal[0].strip('"'), uri, count=1)
        query = {}
        for param in re.finditer(r'\.queryParam\(\s*"([^"]+)"\s*,\s*([^)]*)\)', args):
            query[param[1]] = param[2].strip()
        if query:
            call["query_keys"] = list(query)
            if all(_CLIENT_LITERAL.fullmatch(v) for v in query.values()):
                uri += "?" + "&".join(k + "=" + v.strip('"') for k, v in query.items())
        if base and not uri.startswith(("http://", "https://")):
            uri = base.rstrip("/") + "/" + uri.lstrip("/")
        call["uri"] = uri
        calls.append(call)
    return calls


def _property_source_files(lines: list[str], source: Path, root: Path) -> Iterator[str]:
    """Resolve literal @PropertySource paths under the source module's resources."""
    # shortcut: use standard source roots and a leading literal value; extend for custom classpaths when needed.
    resources = root / "src/main/resources"
    for parent in source.relative_to(root).parents:
        if parent.name == "main" and parent.parent.name == "src":
            resources = root / parent / "resources"
            break
    for _, kind, _, _, _, entries in iter_java_members(lines, include_end=False):
        if kind in ("fn", "method"):
            continue
        for _, annotation in entries:
            if not (match := _PROPERTY_SOURCE.match(annotation)):
                continue
            for literal in match["locations"].strip("{}[]").split(","):
                if (location := _PROPERTY_LOCATION.fullmatch(literal.strip())):
                    path = Path(location[1])
                    if not path.is_absolute() and ".." not in path.parts:
                        yield str(resources / path)


def extract_java_facts(
    java_files: list[str],
    spring_config_files: list[str],
    root: Path,
    cache: FileCache,
    config: ProjectConfig,
    *,
    resource_files: list[str],
    include_webclient: bool = False,
) -> LayerFacts:
    """Extract Spring config keys, @Value(...) property reads, and System.getenv(...) reads."""
    facts = LayerFacts()
    def _add_defs(fp: str) -> None:
        lines = cache.read_lines(fp)
        keys = parse_spring_properties(lines) if fp.endswith(".properties") else spring_yaml_key_lines(lines)
        for k in keys:
            facts.config_defs.add(k)
            if k.startswith(_SPRING_BUILTIN_PREFIXES):
                facts.config_used_keys.add(k)

    config_files = set(spring_config_files)
    for fp in spring_config_files:
        _add_defs(fp)
    resources = None
    for fp in java_files:
        rel = rel_path(fp, root)
        src = cache.read_text(fp)
        if "PropertySource" in src:
            if resources is None:
                resources = set(resource_files)
            for resource in _property_source_files(cache.read_lines(fp), Path(fp), root):
                if resource in resources and resource not in config_files:
                    config_files.add(resource)
                    _add_defs(resource)
        if include_webclient and "WebClient" in src and ".uri" in src:
            facts.webclient.extend(webclient_calls(cache.read_lines(fp), rel))
        if "ConfigurationProperties" in src:
            for key in configuration_property_keys(cache.read_lines(fp)):
                facts.config_used_keys.add(key)
        if "ConditionalOnProperty" in src:
            for lineno, key in conditional_property_reads(cache.read_lines(fp)):
                facts.config_used_keys.add(key)
                facts.config_reads.setdefault(key, []).append({
                    "file": rel, "line": lineno, "via": "@ConditionalOnProperty",
                })
        has_val = "Value(" in src
        has_env = "System.getenv" in src
        if not has_val and not has_env:
            continue
        in_comment = False
        for lineno, raw in enumerate(cache.read_lines(fp), 1):
            if not in_comment and "/*" not in raw and "Value(" not in raw and "System.getenv" not in raw:
                continue
            line, masked, in_comment = mask_jvm_comments_and_strings(raw, in_comment)
            if has_val and "Value(" in masked:
                for m in _VALUE_PAT.finditer(line):
                    if masked[m.start()] != "@":
                        continue
                    key = m.group(1)
                    has_default = m.group(2) is not None
                    is_env_style = bool(re.fullmatch(r"[A-Z][A-Z0-9_]+", key))
                    facts.config_used_keys.add(key)
                    facts.config_reads.setdefault(key, []).append({"file": rel, "line": lineno, "via": "@Value"})
                    if is_env_style:
                        facts.env_reads.setdefault(key, []).append(Location(rel, lineno))
                    elif not has_default:
                        facts.config_strict_reads.add(key)
            if has_env and "System.getenv" in masked:
                for match in _SYS_ENV_PAT.finditer(line):
                    if masked[match.start()] == "S":
                        facts.env_reads.setdefault(match[1], []).append(Location(rel, lineno))
    if not config_files:
        facts.config_strict_reads.clear()
    return facts
