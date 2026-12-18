"""Compact, AI-friendly text formatters for --outline, --find, --check, and --check-docs."""
from __future__ import annotations

from collections import defaultdict
from typing import Any


def format_locs(locs: list[dict[str, Any]]) -> str:
    """Format locations as `file:1,5,9, other.py:2` preserving first-seen file order."""
    by_file: dict[str, list[str]] = {}
    for x in locs:
        by_file.setdefault(x["file"], []).append(str(x["line"]))
    return ", ".join(f"{f}:{','.join(ls)}" for f, ls in by_file.items())


def _context_lines(operators: list[dict[str, Any]], calls: list[dict[str, Any]]) -> list[str]:
    """One compact line per source line: operator names, then typed calls."""
    by_line: dict[int, list[str]] = {}
    for op in operators:
        line = op["line"]
        span = f"{line}-{op['end']}" if op.get("end") and op["end"] != line else str(line)
        by_line.setdefault(line, []).append(f"{span} {op['name']}")
    for site in calls:
        by_line.setdefault(site["line"], []).append(
            f"{site['receiver']}.{site['method']} ({site['type']})"
        )
    return [f"    {', '.join(by_line[line])}" for line in sorted(by_line)]


def format_outline(res: dict[str, Any]) -> str:
    if res.get("error"):
        return f"{res.get('file')}: {res['error']}"
    lines = [f"# {res['file']} ({res['total_lines']} lines)"]
    for it in res.get("items", []):
        suffix = f"\t{it['route']}" if it.get("route") else ""
        modifier = "suspend " if it.get("suspend") else ""
        lines.append(f"{it['lines']}\t{modifier}{it['kind']}\t{it['name']}{suffix}")
        lines.extend(_context_lines(it.get("operators", []), []))
    return "\n".join(lines)


def format_find(res: dict[str, Any], limit: int = 40) -> str:
    lines = [f"# find: {res['query']}"]
    if res.get("error"):
        return lines[0] + "\n" + res["error"]
    if res.get("note"):
        lines.append(f"# note: {res['note']}")

    if res.get("routes"):
        lines.append("[routes]")
        for r in res["routes"]:
            status = " (mount unresolved)" if r.get("mount_unresolved") else ""
            if r.get("order"):
                status += f" #{r['order']}"
            if r.get("accept"):
                status += f" Accept={r['accept']}"
            if r.get("handler"):
                status += f" ({r['handler']})"
            lines.append(f"  {r['method']} {r['path']} -> {r['file']}:{r['line']}{status}")

    if res.get("fetches"):
        lines.append("[fetches]")
        for f in res["fetches"]:
            if f.get("origin_dynamic"):
                tag = "  (unresolved origin)"
            elif f.get("via") in ("ref", "path_ref"):
                tag = "  (literal)"
            else:
                tag = ""
            fn = f" (in {f['fn']})" if f.get("fn") else ""
            method = f"{f['method']} " if f.get("method") else ""
            lines.append(f"  {method}{f['raw']} -> {f['file']}:{f['line']}{fn}{tag}")

    if res.get("includes"):
        lines.append("[template_includes]")
        by_inc: dict[str, list[dict[str, Any]]] = defaultdict(list)
        for i in res["includes"]:
            by_inc[i["name"]].append(i)
        for n, locs in by_inc.items():
            lines.append(f"  {n}: {format_locs(locs)}")

    if res.get("py_path_refs"):
        lines.append("[py_path_refs]")
        lines.append(f"  {format_locs(res['py_path_refs'])}")

    js = res.get("js") or {}
    if js.get("definitions"):
        lines.append("[js_defs]")
        for d in js["definitions"]:
            lines.append(f"  {d['name']} -> {d['file']}:{d['line']}")
    for key, title, fmt_key in (
        ("calls", "[js_calls]", lambda n: f"{n}()"),
        ("str_refs", "[js_str_refs]", lambda n: f"'{n}'"),
        ("props", "[js_props]", lambda n: f".{n}"),
        ("obj_keys", "[js_obj_keys]", lambda n: n),
    ):
        if js.get(key):
            lines.append(title)
            by_name: dict[str, list[dict[str, Any]]] = defaultdict(list)
            for item in js[key]:
                by_name[item["name"]].append(item)
            for n, locs in by_name.items():
                lines.append(f"  {fmt_key(n)}: {format_locs(locs)}")

    py = res.get("python") or {}
    if py.get("definitions"):
        lines.append("[py_defs]")
        for d in py["definitions"]:
            lines.append(f"  {d['kind']} {d['name']} -> {d['file']}:{d['line']}")
    for key, title, fmt_key in (
        ("calls", "[py_calls]", lambda n: f"{n}()"),
        ("attrs", "[py_attrs]", lambda n: f".{n}"),
        ("const_refs", "[py_const_refs]", lambda n: n),
        ("dict_keys", "[py_dict_keys]", lambda n: f'"{n}"'),
        ("imports", "[py_imports]", lambda n: n),
        ("sql_refs", "[py_sql_refs]", lambda n: n),
    ):
        if py.get(key):
            lines.append(title)
            by_name = defaultdict(list)
            for item in py[key]:
                by_name[item["name"]].append(item)
            for n, locs in by_name.items():
                lines.append(f"  {fmt_key(n)}: {format_locs(locs)}")

    if py.get("args"):
        lines.append("[py_args] (kw= in calls / def params)")
        by_arg: dict[str, list[dict[str, Any]]] = defaultdict(list)
        for a in py["args"]:
            by_arg[f"{a['name']}{'=' if a['kind'] == 'kw' else ' (param)'}"].append(a)
        for n, locs in sorted(by_arg.items()):
            lines.append(f"  {n}: {format_locs(locs)}")

    if py.get("strings"):
        lines.append("[py_strings]")
        for st in py["strings"]:
            lines.append(f"  {st['file']}:{st['line']}: {st['name']!r}")

    for language in ("java", "go"):
        symbols = res.get(language) or {}
        if symbols.get("contexts"):
            contexts = symbols["contexts"]
            # A common name such as process() matches many methods. Their locations
            # are already in defs, so expand bodies only for a few matches and keep
            # a context section when it adds operator chains.
            show_calls = len(contexts) <= 3
            has_operators = any(ctx.get("operators") for ctx in contexts)
            if show_calls or has_operators:
                lines.append("[java_contexts]")
                hidden_calls = 0
                for ctx in contexts:
                    lines.append(f"  {ctx['name']} -> {ctx['file']}:{ctx['line']}-{ctx['end']}")
                    calls = ctx.get("calls") or []
                    if not show_calls:
                        hidden_calls += len(calls)
                        calls = []
                    lines.extend(_context_lines(ctx.get("operators") or [], calls))
                if hidden_calls:
                    lines.append(
                        f"  ({hidden_calls} typed calls omitted; search one method name to expand its body)"
                    )
        if symbols.get("definitions"):
            lines.append(f"[{language}_defs]")
            by_file: dict[str, list[str]] = defaultdict(list)
            for d in symbols["definitions"]:
                by_file[d["file"]].append(f"{d['kind']} {d['name']}:{d['line']}")
            for f, items in by_file.items():
                lines.append(f"  {f}: {', '.join(items)}")
        for key, fmt_key in (("calls", lambda n: f"{n}()"), ("imports", lambda n: n)):
            if symbols.get(key):
                lines.append(f"[{language}_{key}]")
                by_name = defaultdict(list)
                candidates = {}
                for item in symbols[key]:
                    by_name[fmt_key(item["name"])].append(item)
                    if item.get("candidates"):
                        candidates[item["name"]] = item["candidates"]
                for label, locs in by_name.items():
                    typed = [item["receiver_type"] for item in locs if item.get("receiver_type")]
                    prefix = f"{typed[0]}." if len(typed) == len(locs) and len(set(typed)) == 1 else ""
                    lines.append(f"  {prefix}{label}: {format_locs(locs)}")
                for name, targets in candidates.items():
                    lines.append(f"  {name} candidates: {', '.join(targets)}")

    if res.get("env"):
        lines.append("[env]")
        for k, d in res["env"].items():
            parts = [
                f"{lbl}: {format_locs(d[key])}"
                for key, lbl in (("reads", "read"), ("example", "example"), ("sh", "sh"))
                if d.get(key)
            ]
            lines.append(f"  {k}: " + " | ".join(parts or ["(declared nowhere)"]))

    for sec in ("settings_uses", "settings_decl", "settings_web", "onclicks", "dom_ids"):
        data = res.get(sec) or {}
        if not data:
            continue
        lines.append(f"[{sec}]")
        if sec == "dom_ids" and len(data) > 15 and limit > 0:
            per_file: dict[str, list[str]] = defaultdict(list)
            for k, locs in data.items():
                per_file[locs[0]["file"]].append(k)
            for f, ids in per_file.items():
                shown = ", ".join(ids[:6]) + (f", ... +{len(ids) - 6}" if len(ids) > 6 else "")
                lines.append(f"  {f}: {len(ids)} ids ({shown})")
            lines.append("  (--all lists every id with its lines)")
            continue
        for k, locs in data.items():
            if sec == "settings_uses":
                reads = ", ".join(
                    f"{x['file']}:{x['line']}" + (f" (in {x['fn']})" if x.get("fn") else "")
                    for x in locs
                )
                lines.append(f"  {k}: {reads}")
            else:
                lines.append(f"  {k}: {format_locs(locs)}")

    if res.get("maven"):
        lines.append("[maven]")
        for entry in res["maven"]:
            roots = entry.get("source_roots") or {}
            suffix = ""
            if roots:
                folded = "; ".join(f"{phase}: {', '.join(paths)}" for phase, paths in roots.items())
                suffix = f" [{folded}]"
            lines.append(
                f"  {entry['kind']} {entry['group']}:{entry['name']} -> {entry['file']}:{entry['line']}{suffix}"
            )
    if res.get("webclient"):
        lines.append("[webclient]")
        for call in res["webclient"]:
            uri = call["uri"]
            if call.get("template") and call["template"] != uri:
                uri = f"{uri} [{call['template']}]"
            base = f"base={call['base_ref']} " if call.get("base_ref") else ""
            query = f" query={','.join(call['query_keys'])}" if call.get("query_keys") else ""
            lines.append(f"  {call['method']} {base}{uri}{query} -> {call['file']}:{call['line']}")
    if res.get("text"):
        lines.append("[text]")
        for t in res["text"]:
            lines.append(f"  {t['file']}:{t['line']}: {t['text']}")

    if res.get("unclassified"):
        total = res.get("unclassified_total", len(res["unclassified"]))
        more = f", showing {len(res['unclassified'])} of {total}" if total > len(res["unclassified"]) else ""
        lines.append(f"[unclassified] (comments, docstrings, HTML text{more})")
        for t in res["unclassified"]:
            lines.append(f"  {t['file']}:{t['line']}: {t['text']}")

    trunc = res.get("truncated") or {}
    if trunc:
        lines.append(
            "# truncated: " + ", ".join(f"{k} +{v}" for k, v in sorted(trunc.items())) + " (rerun with --all)"
        )

    if res.get("tests"):
        total_t = res.get("tests_total", len(res["tests"]))
        extra = total_t - len(res["tests"])
        hdr = f"[tests] (top {len(res['tests'])} of {total_t} files, --all for all)" if extra > 0 else "[tests]"
        lines.append(hdr)
        for t in res["tests"]:
            lines.append(f"  {t['file']}:{t['line']} ({t['hits']} hits)")

    if res.get("other"):
        lines.append("[other] (docs, scripts, configs)")
        per_file_other: dict[str, list[dict[str, Any]]] = defaultdict(list)
        for t in res["other"]:
            per_file_other[t["file"]].append(t)
        for f, items_f in per_file_other.items():
            for t in items_f[:2]:
                lines.append(f"  {t['file']}:{t['line']}: {t['text']}")
            if len(items_f) > 2:
                lines.append(f"  {f}: (+{len(items_f) - 2} more hits)")

    if len(lines) == 1:
        lines.append("(no matches)")
    return "\n".join(lines)


def format_check(res: dict[str, Any]) -> str:
    lines: list[str] = []
    if res.get("unknown_setting_reads"):
        lines.append("unknown_setting_reads: " + ", ".join(res["unknown_setting_reads"]))
    if res.get("unmapped_fetches"):
        lines.append("unmapped_fetches:")
        for f in res["unmapped_fetches"]:
            hint = "  [hint: use explicit literal '/api/...' strings instead of dynamic prefix]" if f["raw"].startswith("${") else ""
            lines.append(f"  {f['raw']} -> {f['file']}:{f['line']}{hint}")
    if res.get("method_mismatches"):
        lines.append("method_mismatches:")
        for f in res["method_mismatches"]:
            lines.append(
                f"  {f['method']} {f['raw']} (allowed: {','.join(f['allowed'])}) -> {f['file']}:{f['line']}"
            )
    if res.get("cross_port_fetches"):
        lines.append("cross_port_fetches:")
        for f in res["cross_port_fetches"]:
            lines.append(f"  {f['raw']} (served only on {f['target_server']}) -> {f['file']}:{f['line']}")
    if res.get("missing_onclick_handlers"):
        lines.append("missing_onclick_handlers:")
        for fn, locs in res["missing_onclick_handlers"].items():
            lines.append(f"  {fn}: {format_locs(locs)}")
    if res.get("missing_dom_ids"):
        lines.append("missing_dom_ids:")
        for el_id, locs in res["missing_dom_ids"].items():
            lines.append(f"  #{el_id}: {format_locs(locs)}")

    if not lines:
        lines.append("OK (0 wiring issues)")

    if coverage := res.get("coverage"):
        lines.append(
            f"API coverage: {coverage['route_paths']} route paths, "
            f"{coverage['matched_paths']}/{coverage['checked_requests']} requests matched by path, "
            f"{coverage['unresolved_origins']} unresolved origins"
        )
    if res.get("unresolved_routes"):
        lines.append("info unresolved_routes:")
        for route in res["unresolved_routes"]:
            lines.append(f"  {route['fn']} -> {route['file']}:{route['line']}")
    if res.get("unresolved_api_origins"):
        lines.append("info unresolved_api_origins:")
        for f in res["unresolved_api_origins"]:
            lines.append(f"  {f['norm']} -> {f['file']}:{f['line']}")
    if res.get("proxied_fetches"):
        lines.append("info proxied_fetches:")
        for f in res["proxied_fetches"]:
            lines.append(f"  {f['raw']} -> {f['file']}:{f['line']}")
    if res.get("unused_settings"):
        lines.append("info unused_settings: " + ", ".join(res["unused_settings"]))
    if res.get("unused_window_handlers"):
        lines.append("info unused_window_handlers: " + ", ".join(res["unused_window_handlers"]))
    if res.get("unused_env_example"):
        lines.append("info unused_env_example: " + ", ".join(res["unused_env_example"]))
    if res.get("undeclared_env_reads"):
        lines.append("info undeclared_env_reads: " + ", ".join(res["undeclared_env_reads"]))
    if res.get("suspected_setting_typos"):
        lines.append("info suspected_setting_typos:")
        for k, locs in res["suspected_setting_typos"].items():
            lines.append(f"  {k}: {format_locs(locs)}")
    if res.get("duplicate_helpers"):
        lines.append("info duplicate_helpers (reuse canonical shared helper):")
        for name, locs in res["duplicate_helpers"].items():
            canon = locs[0]["canonical"]
            lines.append(f"  {name} (use {canon}): {format_locs(locs)}")
    if res.get("nested_git_repos"):
        repos = res["nested_git_repos"]
        shown = ", ".join(repos[:5]) + (f", ... (+{len(repos) - 5} more)" if len(repos) > 5 else "")
        lines.append(
            f"info nested_git_repos: root has no .git/.codemap.toml but contains {len(repos)} git repos ({shown}); rerun with --root <repo>"
        )
    return "\n".join(lines)


def format_check_docs(res: dict[str, Any]) -> str:
    checked = res.get("docs_checked") or []
    count = len(checked)
    label = "file" if count == 1 else "files"
    lines = [f"# check-docs ({count} {label})" + (f": {', '.join(checked)}" if checked else "")]
    for doc in res.get("missing_docs", []):
        lines.append(f"  document not found: {doc}")
    for m in res.get("missing") or []:
        extra = f" ({m['missing']})" if m["missing"] != m["token"] else ""
        lines.append(f"  {m['file']}:{m['line']}  {m['kind']}  `{m['token']}`{extra}")
    if checked and not (res.get("missing") or res.get("missing_docs")):
        lines.append("OK (every backticked name/path/route/#id exists)")
    return "\n".join(lines)
