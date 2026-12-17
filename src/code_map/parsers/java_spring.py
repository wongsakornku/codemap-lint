"""Java & Spring Boot parser: --outline, --find symbols, @Value checks, and application.{properties,yml}."""
from __future__ import annotations

from pathlib import Path
import re
from typing import Any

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
    r"fun\s+(?:<[^>]+>\s+)?(?:[A-Za-z_][\w$<>?]*\.)?([A-Za-z_][\w$]*)\s*\("
)
_JAVA_CONTROL = frozenset({"if", "for", "while", "switch", "catch", "try", "synchronized", "return", "new", "throw", "else"})
_JAVA_IMPORT_RE = re.compile(r"^\s*import\s+(?:static\s+)?([A-Za-z_][\w$.*]+)(?:\s+as\s+[A-Za-z_][\w$]*)?\s*;?")

_VALUE_PAT = re.compile(
    r"""@(?:[a-z]+:)?Value\(\s*(?:""" + '"""' + r"""|["'])\\?\$\{([A-Za-z0-9_.-]+)(?::([^}"']*))?\}(?:""" + '"""' + r"""|["'])\s*\)"""
)
_SYS_ENV_PAT = re.compile(r"""\bSystem\.getenv\(\s*["']([A-Z][A-Z0-9_]*)["']\s*\)""")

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


def extract_spring_mapping_specs(ann_text: str, default_method: str | None = None) -> list[tuple[str, str]]:
    """Parse one or more @*Mapping(...) annotations into [(METHOD, path), ...]."""
    out: list[tuple[str, str]] = []
    for m in _SPRING_METHOD_MAP_RE.finditer(ann_text):
        kind = m.group(1).upper()
        args = (m.group(2) or "").strip()
        if kind == "REQUEST":
            methods = _REQ_METHOD_RE.findall(args) or ([default_method] if default_method else ["GET"])
        else:
            methods = [kind]
        paths = _QUOTED_STR_RE.findall(args) if args else [""]
        if not paths:
            paths = [""]
        for path in paths:
            for verb in methods:
                out.append((verb, path))
    return out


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


def parse_spring_yaml(lines: list[str]) -> set[str]:
    """Flatten Spring application*.yml/.yaml keys into dot-separated names."""
    keys: set[str] = set()
    stack: list[tuple[int, str]] = []
    for raw in lines:
        cleaned = _strip_yaml_comment(raw).rstrip()
        stripped = cleaned.strip()
        if not stripped or stripped in ("---", "..."):
            continue
        if stripped.startswith("-"):
            continue
        m = re.match(r"^(\s*)([A-Za-z0-9_.\[\]-]+)\s*:(?:\s*(.*))?$", cleaned)
        if not m:
            continue
        indent = len(m.group(1).expandtabs(2))
        key = m.group(2)
        val = (m.group(3) or "").strip()
        while stack and stack[-1][0] >= indent:
            stack.pop()
        full_key = ".".join([*(part for _, part in stack), key])
        if val and not val.startswith(("|", ">")):
            keys.add(full_key)
        else:
            stack.append((indent, key))
    return keys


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
            return idx + 1
        if not seen_open and paren_depth <= 0 and cleaned.rstrip().endswith(")") and "{" not in cleaned:
            nxt = ""
            for j in range(idx + 1, min(len(lines), idx + 4)):
                s = lines[j].strip()
                if s and not s.startswith("//"):
                    nxt = s
                    break
            if not nxt.startswith(("{", ":", "=")):
                return idx + 1
    return start_idx + 1


def _match_jvm_class(line: str) -> re.Match[str] | None:
    return _JAVA_CLASS_RE.match(line) or _KOTLIN_CLASS_RE.match(line)


def iter_java_members(lines: list[str]):
    """Yield (lineno, kind, name, cls_prefix, end_line, ann_entries) for Java types & methods.

    ``ann_entries`` is a list of ``(start_lineno, full_annotation_text)``.
    """
    pending_anns: list[tuple[int, str]] = []
    in_ann_parens = 0
    brace_depth = 0
    class_stack: list[tuple[int, str, str]] = []  # (body_depth, class_name, req_prefix)
    pending_class: tuple[int, str, str] | None = None  # (outer_depth, class_name, req_prefix)
    in_block_comment = False

    def _advance_braces(delta: int) -> None:
        nonlocal brace_depth, pending_class
        prev = brace_depth
        brace_depth += delta
        if pending_class is not None and brace_depth > prev == pending_class[0]:
            class_stack.append((brace_depth, pending_class[1], pending_class[2]))
            pending_class = None

    for idx, raw in enumerate(lines):
        lineno = idx + 1
        line = raw
        if in_block_comment:
            if "*/" in line:
                line = line.split("*/", 1)[1]
                in_block_comment = False
            else:
                continue
        if "/*" in line:
            before, after = line.split("/*", 1)
            if "*/" in after:
                line = before + " " + after.split("*/", 1)[1]
            else:
                line = before
                in_block_comment = True

        stripped = line.strip()
        if not stripped or stripped.startswith("//"):
            continue

        while class_stack and brace_depth < class_stack[-1][0]:
            class_stack.pop()

        cleaned = _JAVA_STR_COMMENT_RE.sub("", line)
        delta = cleaned.count("{") - cleaned.count("}")
        if in_ann_parens > 0 and pending_anns:
            prev_ln, prev_txt = pending_anns[-1]
            pending_anns[-1] = (prev_ln, prev_txt + " " + stripped)
            in_ann_parens += cleaned.count("(") - cleaned.count(")")
            _advance_braces(delta)
            continue

        if stripped.startswith("@") and not _match_jvm_class(line) and not _KOTLIN_FUN_RE.match(line) and not _JAVA_METHOD_RE.match(line):
            pending_anns.append((lineno, stripped))
            in_ann_parens = max(0, cleaned.count("(") - cleaned.count(")"))
            _advance_braces(delta)
            continue

        cm = _match_jvm_class(line)
        if cm:
            kind, name = cm.group(1), cm.group(2)
            end = _java_block_end(lines, idx)
            ann_blob = " ".join(txt for _, txt in pending_anns)
            class_specs = extract_spring_mapping_specs(ann_blob)
            class_prefix = class_specs[0][1] if class_specs else ""
            yield (lineno, kind, name, class_prefix, end, list(pending_anns))
            pending_anns.clear()
            pending_class = None
            outer = brace_depth
            _advance_braces(delta)
            if "{" in cleaned:
                class_stack.append((brace_depth, name, class_prefix))
            elif ";" not in cleaned:
                pending_class = (outer, name, class_prefix)
            continue

        kfm = _KOTLIN_FUN_RE.match(line)
        if kfm and (brace_depth == 0 or (class_stack and brace_depth == class_stack[-1][0])):
            if pending_class is not None and brace_depth == pending_class[0]:
                pending_class = None
            mname = kfm.group(1)
            end = _java_block_end(lines, idx)
            if class_stack and brace_depth == class_stack[-1][0]:
                cls_name = class_stack[-1][1]
                cls_prefix = class_stack[-1][2]
                yield (lineno, "method", f"{cls_name}.{mname}", cls_prefix, end, list(pending_anns))
            else:
                yield (lineno, "fn", mname, "", end, list(pending_anns))
            pending_anns.clear()
            _advance_braces(delta)
            continue

        in_class_body = bool(class_stack and brace_depth == class_stack[-1][0])
        if in_class_body and "=" not in line.split("(", 1)[0]:
            mm = _JAVA_METHOD_RE.match(line)
            if mm and mm.group(1) not in _JAVA_CONTROL:
                mname = mm.group(1)
                cls_name = class_stack[-1][1]
                cls_prefix = class_stack[-1][2]
                end = _java_block_end(lines, idx)
                yield (lineno, "method", f"{cls_name}.{mname}", cls_prefix, end, list(pending_anns))
                pending_anns.clear()
                _advance_braces(delta)
                continue

        pending_anns.clear()
        _advance_braces(delta)


def outline_java(lines: list[str]) -> list[OutlineItem]:
    """Extract Java classes, interfaces, enums, records, methods, and Spring annotations."""
    items: list[OutlineItem] = []
    for lineno, kind, name, cls_prefix, end, ann_entries in iter_java_members(lines):
        ann_blob = " ".join(txt for _, txt in ann_entries)
        if kind != "method":
            badges = [a for a in _SPRING_CLASS_BADGE_ANNS if a in ann_blob]
            if cls_prefix:
                badges.append(cls_prefix)
            items.append(OutlineItem(kind, name, lineno, end, extra=" ".join(badges)))
        else:
            specs = extract_spring_mapping_specs(ann_blob)
            badge_parts = [f"{verb} {join_spring_paths(cls_prefix, sub)}" for verb, sub in specs]
            items.append(OutlineItem("method", name, lineno, end, extra=", ".join(badge_parts)))
    return items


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

    def _match_name(cand: str) -> bool:
        if case_sensitive:
            return cand == query if exact else query in cand
        cl = cand.lower()
        return cl == q if exact else q in cl

    defs: list[dict[str, Any]] = []
    imports: list[dict[str, Any]] = []

    for fp in files:
        rel = rel_path(fp, root)
        lines = cache.read_lines(fp)
        for item in outline_java(lines):
            short_name = item.name.rsplit(".", 1)[-1]
            if _match_name(short_name) or _match_name(item.name):
                defs.append({"name": item.name, "kind": item.kind, "file": rel, "line": item.start_line})
        for lineno, line in enumerate(lines, 1):
            im = _JAVA_IMPORT_RE.match(line)
            if im:
                imp = im.group(1)
                short_imp = imp.rsplit(".", 1)[-1]
                short_hit = (short_imp == query) if case_sensitive else (short_imp.lower() == q)
                if _match_name(imp) or (exact and short_hit):
                    imports.append({"name": imp, "file": rel, "line": lineno})

    def_names = sorted({d["name"].rsplit(".", 1)[-1] for d in defs})
    calls: list[dict[str, Any]] = []
    alt = "|".join(re.escape(n) for n in def_names)
    call_pat = re.compile(rf"(?:\b({alt})\s*\(|::({alt})\b)") if def_names else None
    text_pat = exact_text_pattern(query, case_sensitive=case_sensitive) if exact else None
    def_locs = {(d["file"], d["line"]) for d in defs}

    if call_pat is not None:
        for fp in files:
            rel = rel_path(fp, root)
            for lineno, line in enumerate(cache.read_lines(fp), 1):
                if (rel, lineno) in def_locs:
                    continue
                if text_pat is not None and not text_pat.search(line):
                    continue
                for cname in {m.group(1) or m.group(2) for m in call_pat.finditer(line)}:
                    if _match_name(cname):
                        calls.append({"name": cname, "file": rel, "line": lineno})

    if covered_locs is not None:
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
        "definitions": _cap(defs, limit, "java_defs", trunc),
        "calls": _cap(calls, limit, "java_calls", trunc),
        "imports": _cap(imports, limit, "java_imports", trunc),
        "truncated": trunc,
    }


def extract_java_facts(
    java_files: list[str],
    spring_config_files: list[str],
    root: Path,
    cache: FileCache,
    config: ProjectConfig,
) -> LayerFacts:
    """Extract Spring config keys, @Value(...) property reads, and System.getenv(...) reads."""
    facts = LayerFacts()
    for fp in spring_config_files:
        lines = cache.read_lines(fp)
        keys = parse_spring_properties(lines) if fp.endswith(".properties") else parse_spring_yaml(lines)
        for k in keys:
            facts.config_defs.add(k)
            if k.startswith(_SPRING_BUILTIN_PREFIXES):
                facts.config_used_keys.add(k)

    has_spring_cfg = bool(spring_config_files)
    for fp in java_files:
        rel = rel_path(fp, root)
        src = cache.read_text(fp)
        has_val = "Value(" in src
        has_env = "System.getenv" in src
        if not has_val and not has_env:
            continue
        for lineno, line in enumerate(cache.read_lines(fp), 1):
            if has_val and "Value(" in line:
                for m in _VALUE_PAT.finditer(line):
                    key = m.group(1)
                    has_default = m.group(2) is not None
                    is_env_style = bool(re.fullmatch(r"[A-Z][A-Z0-9_]+", key))
                    facts.config_used_keys.add(key)
                    facts.config_reads.setdefault(key, []).append({"file": rel, "line": lineno, "via": "@Value"})
                    if is_env_style:
                        facts.env_reads.setdefault(key, []).append(Location(rel, lineno))
                    elif has_spring_cfg and not has_default:
                        facts.config_strict_reads.add(key)
            if has_env and "System.getenv" in line:
                for env_key in _SYS_ENV_PAT.findall(line):
                    facts.env_reads.setdefault(env_key, []).append(Location(rel, lineno))
    return facts
