"""Lightweight pure-Python CSS parser for #id selector extraction and outlines."""
from __future__ import annotations

import re

from code_map.core.models import OutlineItem

_CSS_ID_SEL_RE = re.compile(r"(?<!\w)#([a-zA-Z_][a-zA-Z0-9_-]*)")
_CSS_STR_RE = re.compile(r"""(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')""")
_CSS_CONTAINER_AT_RE = re.compile(
    r"^@(?:media|supports|layer|container|scope|document)\b",
    re.I,
)
_CSS_OUTLINE_AT_RE = re.compile(
    r"^@(?:media|keyframes|layer|supports|container|font-face)\b",
    re.I,
)
_CSS_ROOT_RE = re.compile(r"(?<![\w-]):root(?![\w-])")
_CSS_COMMENT_NOISE_RE = re.compile(r"(?:stylelint-|eslint-|@license|\bcopyright\b)", re.I)
_WS_RE = re.compile(r"\s+")
_MAX_LABEL_LEN = 80
_SMALL_CSS_RULE_LIMIT = 25


def _cap_label(text: str, limit: int = _MAX_LABEL_LEN) -> str:
    return text if len(text) <= limit else text[: limit - 3] + "..."


def _normalize_header(text: str) -> str:
    return _WS_RE.sub(" ", text).strip()


def _clean_section_comment(raw: str) -> str:
    inner = raw.strip()
    if inner.startswith("/*"):
        inner = inner[2:]
    if inner.endswith("*/"):
        inner = inner[:-2]
    lines: list[str] = []
    for part in inner.splitlines():
        cleaned = part.strip().strip("*=-").strip()
        if cleaned:
            lines.append(cleaned)
    if not lines:
        return ""
    text = _normalize_header(lines[0])
    if not text or _CSS_COMMENT_NOISE_RE.search(text):
        return ""
    return _cap_label(text)


def _scan_css(
    lines: list[str],
) -> tuple[
    list[tuple[str, int]],
    list[tuple[str, int, int]],
    list[tuple[str, int, int]],
    list[tuple[str, int, int]],
]:
    """Scan CSS lines once, returning (id_selectors, sections, at_rules, rules)."""
    id_selectors: list[tuple[str, int]] = []
    seen_id_locs: set[tuple[str, int]] = set()
    sections: list[tuple[str, int, int]] = []
    at_rules: list[tuple[str, int, int]] = []
    rules: list[tuple[str, int, int]] = []

    block_stack: list[str] = []
    open_blocks: list[tuple[str, str, int] | None] = []
    header_segs: list[tuple[str, int]] = []

    in_comment = False
    comment_start = 0
    comment_buf: list[str] = []
    comment_standalone = False
    in_quote: str | None = None

    for lineno, raw_line in enumerate(lines, 1):
        n = len(raw_line)
        i = 0
        seg_chars: list[str] = []
        line_had_code = False

        while i < n:
            ch = raw_line[i]

            if in_comment:
                end_idx = raw_line.find("*/", i)
                if end_idx < 0:
                    if comment_standalone:
                        comment_buf.append(raw_line[i:])
                    break
                if comment_standalone:
                    comment_buf.append(raw_line[i : end_idx + 2])
                    rest = raw_line[end_idx + 2 :]
                    if not rest.strip() or rest.lstrip().startswith("/*"):
                        label = _clean_section_comment("\n".join(comment_buf))
                        if label:
                            sections.append((label, comment_start, lineno))
                    comment_buf.clear()
                    comment_standalone = False
                in_comment = False
                i = end_idx + 2
                continue

            if in_quote is not None:
                in_selector_ctx = not block_stack or block_stack[-1] == "container"
                if ch == "\\" and i + 1 < n:
                    if in_selector_ctx:
                        seg_chars.append(raw_line[i : i + 2])
                    i += 2
                    continue
                if in_selector_ctx:
                    seg_chars.append(ch)
                if ch == in_quote:
                    in_quote = None
                i += 1
                continue

            if ch == "/" and i + 1 < n and raw_line[i + 1] == "*":
                end_idx = raw_line.find("*/", i + 2)
                is_standalone = (
                    not block_stack
                    and not header_segs
                    and not line_had_code
                    and not "".join(seg_chars).strip()
                )
                if end_idx < 0:
                    in_comment = True
                    comment_start = lineno
                    comment_standalone = is_standalone
                    if is_standalone:
                        comment_buf = [raw_line[i:]]
                    break
                if is_standalone and not raw_line[end_idx + 2 :].strip():
                    label = _clean_section_comment(raw_line[i : end_idx + 2])
                    if label:
                        sections.append((label, lineno, lineno))
                i = end_idx + 2
                continue

            if ch in ("'", '"'):
                line_had_code = True
                in_quote = ch
                if not block_stack or block_stack[-1] == "container":
                    seg_chars.append(ch)
                i += 1
                continue

            if ch == "{":
                line_had_code = True
                if seg_chars:
                    header_segs.append(("".join(seg_chars), lineno))
                    seg_chars.clear()
                in_selector_ctx = not block_stack or block_stack[-1] == "container"
                header = _normalize_header(" ".join(seg for seg, _ in header_segs))
                start_line = next(
                    (sl for seg, sl in header_segs if seg.strip()),
                    lineno,
                )
                if in_selector_ctx and header:
                    if header.startswith("@"):
                        kind = "container" if _CSS_CONTAINER_AT_RE.match(header) else "decl"
                        block_stack.append(kind)
                        if _CSS_OUTLINE_AT_RE.match(header):
                            open_blocks.append(("at-rule", header, start_line))
                        else:
                            open_blocks.append(None)
                    else:
                        for seg, seg_line in header_segs:
                            unquoted = _CSS_STR_RE.sub(" ", seg) if ("'" in seg or '"' in seg) else seg
                            for m in _CSS_ID_SEL_RE.finditer(unquoted):
                                sig = (m.group(1), seg_line)
                                if sig not in seen_id_locs:
                                    seen_id_locs.add(sig)
                                    id_selectors.append(sig)
                        block_stack.append("decl")
                        open_blocks.append(("rule", header, start_line))
                else:
                    block_stack.append("decl")
                    open_blocks.append(None)
                header_segs.clear()
                i += 1
                continue

            if ch == "}":
                line_had_code = True
                header_segs.clear()
                seg_chars.clear()
                if block_stack:
                    block_stack.pop()
                if open_blocks:
                    entry = open_blocks.pop()
                    if entry is not None:
                        bkind, bheader, bstart = entry
                        if bkind == "at-rule":
                            at_rules.append((bheader, bstart, lineno))
                        else:
                            rules.append((bheader, bstart, lineno))
                i += 1
                continue

            if ch == ";":
                line_had_code = True
                if not block_stack or block_stack[-1] == "container":
                    header_segs.clear()
                    seg_chars.clear()
                i += 1
                continue

            if not ch.isspace():
                line_had_code = True
            if not block_stack or block_stack[-1] == "container":
                seg_chars.append(ch)
            i += 1

        if (not block_stack or block_stack[-1] == "container") and seg_chars:
            header_segs.append(("".join(seg_chars), lineno))
            seg_chars.clear()

    return id_selectors, sections, at_rules, rules


def extract_css_id_selectors(lines: list[str]) -> list[tuple[str, int]]:
    """Return deduplicated (id, lineno) pairs for CSS `#id` selectors, ignoring hex colors."""
    id_selectors, _sections, _at_rules, _rules = _scan_css(lines)
    return id_selectors


def outline_css(lines: list[str], *, detail: str = "structure") -> list[OutlineItem]:
    """Extract section comments, block at-rules, and selectors with line ranges from CSS."""
    return outline_css_views(lines, details=(detail,))[0]


def outline_css_views(lines: list[str], *, details: tuple[str, ...]) -> list[list[OutlineItem]]:
    _, sections, at_rules, rules = _scan_css(lines)
    return [_outline_rules(sections, at_rules, rules, detail) for detail in details]


def _outline_rules(
    sections: list[tuple[str, int, int]], at_rules: list[tuple[str, int, int]],
    rules: list[tuple[str, int, int]], detail: str,
) -> list[OutlineItem]:
    items: list[OutlineItem] = []

    if detail in ("structure", "docs"):
        for label, start_line, end_line in sections:
            items.append(OutlineItem("section", label, start_line, end_line))

    for header, start_line, end_line in at_rules:
        items.append(OutlineItem("at-rule", _cap_label(header), start_line, end_line))

    if detail == "docs" or len(rules) <= _SMALL_CSS_RULE_LIMIT:
        for header, start_line, end_line in rules:
            items.append(OutlineItem("selector", _cap_label(header), start_line, end_line))
    else:
        seen_ids: set[str] = set()
        matched_rules: list[OutlineItem] = []
        for header, start_line, end_line in rules:
            if _CSS_ROOT_RE.search(header):
                matched_rules.append(OutlineItem("selector", _cap_label(header), start_line, end_line))
                continue
            unquoted = _CSS_STR_RE.sub(" ", header) if ("'" in header or '"' in header) else header
            ids = _CSS_ID_SEL_RE.findall(unquoted)
            if not ids:
                continue
            if any(el_id not in seen_ids for el_id in ids):
                seen_ids.update(ids)
                matched_rules.append(OutlineItem("selector", _cap_label(header), start_line, end_line))
        if matched_rules:
            items.extend(matched_rules)
        elif not items:
            for header, start_line, end_line in rules:
                items.append(OutlineItem("selector", _cap_label(header), start_line, end_line))

    items.sort(key=lambda item: (item.start_line, item.end_line))
    return items
