"""Default text output for outlines and wiring checks."""
from __future__ import annotations

from typing import Any

from code_map.core.constants import HTML_EXTS, JS_TS_EXTS, JSP_EXTS, JVM_EXTS, ROBOT_EXTS
from code_map.formatters.text import format_locs, format_outline

_CALLABLES = {"fn", "method", "function", "handler", "component", "hook"}
_REQUEST_BRIDGES = (
    (JS_TS_EXTS + (".vue",), "JS"),
    (HTML_EXTS + JSP_EXTS, "HTML"),
    ((".py",), "PY"),
    ((".go",), "GO"),
    ((".rs",), "RUST"),
    (JVM_EXTS, "JVM"),
    (ROBOT_EXTS, "ROBOT"),
)
_STRICT_INFO = (
    ("unresolved_routes", "API", "unresolved route"),
    ("duplicate_routes", "API", "duplicate route"),
    ("unresolved_api_origins", "CLIENT->API", "unresolved origin"),
    ("unresolved_api_wrappers", "CLIENT->API", "unresolved request arguments"),
    ("proxied_fetches", "CLIENT->API", "proxied request"),
    ("external_api_requests", "CLIENT->API", "external request"),
    ("unused_settings", "CODE->CONFIG", "unused setting"),
    ("unused_window_handlers", "DOM->JS", "unused handler"),
    ("unused_env_example", "CODE->ENV", "unused declaration"),
    ("undeclared_env_reads", "CODE->ENV", "undeclared environment variable"),
    ("suspected_setting_typos", "CODE->CONFIG", "possible typo"),
    ("duplicate_helpers", "HELPER", "duplicate helper"),
)


def format_compact_outline(res: dict[str, Any]) -> str:
    if res.get("error") or res.get("skipped"):
        return format_outline(res)
    lines: list[str] = []
    for entry in res.get("files", [res]):
        lines.append(f"{_outline_path(entry['file'])}:")
        if entry.get("deleted"):
            lines.append("  (deleted)")
        lines.extend(_compact_item(item) for item in entry["items"])
        lines.extend(f"  {_one_line(hook)}" for hook in entry.get("hooks", ()))
    if truncated := res.get("truncated"):
        lines.append(f"... +{truncated} files (--all)")
    return "\n".join(lines)


def _outline_path(path: str) -> str:
    return path.replace("\\", "\\\\").replace("\r", "\\r").replace("\n", "\\n").replace("\t", "\\t")


def _compact_item(item: dict[str, Any]) -> str:
    kind = item["kind"]
    name = item["name"]
    signature = item.get("signature", "")
    route = item.get("route", "")
    if kind in _CALLABLES:
        prefix = "suspend " if item.get("suspend") else ""
        if signature.startswith("async "):
            prefix += "async "
            signature = signature.removeprefix("async ")
        name = f"{prefix}{name}{signature}"
    elif kind not in {"dom", "route", "script", "style", "selector", "at-rule"}:
        name = f"{kind.removeprefix('robot_')} {signature or name}" if kind.startswith("robot_") else (
            f"{kind} {name}{signature}"
        )
    if route:
        if kind in _CALLABLES:
            name = f"{route} -> {name}"
        else:
            name = f"{name} [{route}]"
    if events := item.get("emits"):
        name += f" [emits: {', '.join(events)}]"
    return f"  {_one_line(name)}"


def outline_fits(text: str, budget: int) -> bool:
    return (len(text) + bool(text)) // 4 <= budget


def _budget_note(used: int, budget: int, level: int, omitted: str) -> str:
    return f"... [budget: {used}/{budget} tok, level: {level}{omitted}]"


def _with_budget_footer(text: str, budget: int, level: int, omitted: str) -> str:
    if text:
        text += "\n"
    # The printed count includes the footer, whose length depends on the count.
    used = 0
    while True:
        footer = _budget_note(used, budget, level, omitted)
        actual = (len(text) + len(footer) + 1) // 4
        if actual == used:
            return text + footer
        used = actual


def format_budget_outline(res: dict[str, Any], compact: str, budget: int, *, from_full: bool) -> str:
    truncated = res.get("truncated", 0)
    omitted = f", +{truncated} files (--all)" if truncated else ""
    if omitted and not outline_fits(_with_budget_footer("", budget, 2, omitted), budget):
        omitted = ""
    if from_full:
        # The compact renderer already prints the omission as a separate line.
        body = compact.rsplit("\n", 1)[0] if truncated else compact
        candidate = _with_budget_footer(body, budget, 0, omitted)
        if outline_fits(candidate, budget):
            return candidate

    bridges: list[str] = []
    files: list[str] = []
    count = 0
    for entry in res.get("files", [res]):
        rows = [
            _compact_item(item) for item in entry["items"]
            if item["kind"] in {"route", "dom", "selector"} or item.get("route") or item.get("emits")
        ]
        rows.extend(f"  {_one_line(hook)}" for hook in entry.get("hooks", ()))
        if rows:
            file = _outline_path(entry["file"])
            files.append(file)
            bridges.extend([f"{file}:", *rows])
            count += len(rows)

    candidate = _with_budget_footer("\n".join(bridges), budget, 1, omitted)
    if outline_fits(candidate, budget):
        return candidate

    # Reserve a newline for every emitted line, including the footer.
    max_size = budget * 4 + 3 - len(_budget_note(budget, budget, 2, omitted)) - 1
    size = 0
    kept = []
    for line in [f"{len(files)} files, {count} bridges", *files]:
        next_size = size + len(line) + 1
        if next_size > max_size:
            break
        kept.append(line)
        size = next_size
    return _with_budget_footer("\n".join(kept), budget, 2, omitted)


def _one_line(value: str) -> str:
    return " ".join(value.splitlines())


def _request_label(item: dict[str, Any]) -> str:
    return " ".join(filter(None, (item.get("method"), item.get("raw") or item.get("path"))))


def _request_bridge(file: str) -> str:
    source = next((name for extensions, name in _REQUEST_BRIDGES if file.endswith(extensions)), "CLIENT")
    return f"{source}->API"


def _check_errors(res: dict[str, Any]) -> list[str]:
    lines: list[str] = []
    for key, bridge, prefix, suffix, reason in (
        ("missing_onclick_handlers", "DOM->JS", "", "()", "no handler"),
        ("missing_dom_ids", "JS->DOM", "#", "", "missing ID"),
    ):
        for name, locations in res.get(key, {}).items():
            lines.extend(
                f"[{bridge}] {loc['file']}:{loc['line']} {prefix}{name}{suffix} ({reason})"
                for loc in locations
            )
    for key in ("unmapped_fetches", "method_mismatches", "cross_port_fetches"):
        for item in res.get(key, ()):
            if key == "method_mismatches":
                reason = f"allowed: {','.join(item['allowed'])}"
            elif key == "cross_port_fetches":
                reason = f"served on {item['target_server']}"
            else:
                reason = "no matching route"
            file = item["file"]
            lines.append(f"[{_request_bridge(file)}] {file}:{item['line']} {_request_label(item)} ({reason})")
    lines.extend(f"[CODE->CONFIG] {key} (unknown setting)" for key in res.get("unknown_setting_reads", ()))
    lines.extend(
        f"[DOC] {item['file']}:{item['line']} `{item['token']}` (missing {item['kind']})"
        for item in res.get("doc_issues", ())
    )
    for item in res.get("plugin_findings", ()):
        if item["severity"] == "error":
            location = item.get("location")
            where = f"{location['file']}:{location['line']} " if location else ""
            lines.append(f"[{item['rule_id']}] {where}{item['message']}")
    return lines


def _check_strict_info(res: dict[str, Any]) -> list[str]:
    lines = []
    for key, bridge, reason in _STRICT_INFO:
        items = res.get(key, ())
        if isinstance(items, dict):
            lines.extend(f"[{bridge}] {format_locs(locs)} {name} ({reason})" for name, locs in items.items())
            continue
        for item in items:
            if isinstance(item, str):
                lines.append(f"[{bridge}] {item} ({reason})")
                continue
            where = format_locs(item.get("locations") or [item])
            label = item.get("wrapper") or item.get("fn") or _request_label(item)
            lines.append(f"[{bridge}] {where} {label} ({reason})")
    return lines


def format_compact_check(
    res: dict[str, Any], elapsed_ms: int, *, strict: bool = False, errors_only: bool = False,
) -> str:
    if res.get("skipped"):
        return f"SKIPPED ({elapsed_ms}ms, multi-repo root; use --root <repo>)"
    errors = _check_errors(res)
    info = _check_strict_info(res) if strict else []
    count = len(errors) + len(info)
    coverage = ", partial scan" if res.get("scan_coverage") and not errors_only else ""
    if not count:
        return f"OK ({res['files_scanned']} files, 0 issues, {elapsed_ms}ms{coverage})"
    header = f"FAIL ({count} {'issue' if count == 1 else 'issues'}, {elapsed_ms}ms{coverage})"
    issues = errors if errors_only else errors + info
    return "\n".join([header, *map(_one_line, issues)])
