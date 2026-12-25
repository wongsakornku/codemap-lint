"""Compact, AI-friendly text formatters for --outline, --find, --check, and --check-docs."""
from __future__ import annotations

from collections import defaultdict
from itertools import islice
from typing import Any

from code_map.core.constants import DEFAULT_OUTPUT_LIMIT
from code_map.core.engine import INFO_KEYS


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
        entry = f"{span} {op.get('text') or op['name']}"
        entries = by_line.setdefault(line, [])
        if entry not in entries:
            entries.append(entry)
    for site in calls:
        by_line.setdefault(site["line"], []).append(
            f"{site['receiver']}.{site['method']} ({site['type']})"
        )
    return [f"    {', '.join(by_line[line])}" for line in sorted(by_line)]


def _format_outline_item(it: dict[str, Any]) -> list[str]:
    suffix = f"\t{it['route']}" if it.get("route") else ""
    modifier = "suspend " if it.get("suspend") else ""
    sig = it.get("signature", "")
    if it["kind"].startswith("robot_"):
        name = sig or it["name"]
    elif sig.startswith("async "):
        name = f"{it['name']} {sig}"
    else:
        name = f"{it['name']}{sig}"
    doc = f"\t# {it['doc']}" if it.get("doc") else ""
    out = [f"{it['lines']}\t{modifier}{it['kind']}\t{name}{suffix}{doc}"]
    out.extend(_context_lines(it.get("operators", []), []))
    return out


def format_outline(res: dict[str, Any]) -> str:
    if res.get("error"):
        return f"{res.get('file')}: {res['error']}"
    if res.get("skipped") == "generated_robot_output":
        return f"{res['file']}: skipped Robot Framework output"
    if "directory" in res:
        lines = [f"# outline: {res['directory']} ({res['total_files']} file(s), detail={res['detail']})"]
        files = res.get("files", [])
        if not files:
            lines.append("  (no symbols found)")
            return "\n".join(lines)
        for entry in files:
            if entry.get("deleted"):
                lines.append(f"## {entry['file']} (deleted)")
                continue
            lines.append(f"## {entry['file']} ({entry['total_lines']} lines)")
            for it in entry.get("items", []):
                lines.extend(_format_outline_item(it))
        if truncated := res.get("truncated"):
            lines.append(f"... +{truncated} more file(s) (use --all to show all)")
        return "\n".join(lines)
    lines = [f"# {res['file']} ({res['total_lines']} lines)"]
    for it in res.get("items", []):
        lines.extend(_format_outline_item(it))
    if res.get("parser_fallback"):
        lines.append("(used JavaScript fallback parser)")
    if not res.get("items"):
        lines.append("(no symbols found)")
    return "\n".join(lines)


def _format_coverage_line(scan_coverage: dict[str, Any] | None) -> str:
    """Format a Coverage: status line per Output Standard."""
    if not scan_coverage:
        return "Coverage: complete"
    status = scan_coverage.get("status", "complete")
    if status == "unavailable":
        return f"Coverage: unavailable ({scan_coverage.get('reason', 'unknown')})"
    if status == "partial":
        details = [g.get("detail") or g.get("code", "") for g in scan_coverage.get("gaps") or ()]
        joined = "; ".join(d for d in details if d)
        return f"Coverage: partial ({joined})" if joined else "Coverage: partial"
    return "Coverage: complete"


def format_sql(res: dict[str, Any]) -> str:
    header = f"# sql: {res['total']} statement(s)"
    if query := res.get("filter"):
        header += f" [filter: {query}]"
    if res["by_lang"]:
        header += " (" + ", ".join(f"{lang}={count}" for lang, count in res["by_lang"].items()) + ")"
    filter_arg = f" {query}" if query else ""
    has_dynamic = any(item.get("dynamic") for item in res.get("items", ()))
    if not res["total"]:
        lines = [header, "  (no SQL statements found)", _format_coverage_line(res.get("scan_coverage")), "Next: codemap-lint --check"]
        return "\n".join(lines)

    lines = [header]
    for item in res["items"]:
        loc = f"{item['file']}:{item['line']}"
        if item["end_line"] > item["line"]:
            loc += f"-{item['end_line']}"
        dynamic = " [dynamic]" if item["dynamic"] else ""
        lines.append(f"  [{item['kind']}|{item['lang']}] {loc}{dynamic}")
        sql_lines = item["sql"].splitlines()
        lines.extend(f"    {line}" for line in sql_lines[:6])
        if len(sql_lines) > 6:
            lines.append(f"    ... (+{len(sql_lines) - 6} more lines)")
    if truncated := res.get("truncated"):
        lines.append(f"... +{truncated} more (use --all to show all)")
    lines.append(_format_coverage_line(res.get("scan_coverage")))
    if res.get("truncated"):
        lines.append(f"Next: codemap-lint --sql{filter_arg} --all")
    elif has_dynamic:
        lines.append(f"Next: codemap-lint --sql{filter_arg} --all --json")
    else:
        lines.append("Next: codemap-lint --check · codemap-lint --find <table_or_symbol>")
    return "\n".join(lines)


def format_find(res: dict[str, Any], limit: int = DEFAULT_OUTPUT_LIMIT) -> str:
    lines = [f"# find: {res['query']}"]
    if res.get("error"):
        return lines[0] + "\n" + res["error"]
    if res.get("note"):
        lines.append(f"# note: {res['note']}")
    header_lines = len(lines)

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
            if r.get("match"):
                status += f" [match: {r['match']}]"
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
            if missing := f.get("unresolved_arguments"):
                tag = "  (unresolved " + ", ".join(missing) + ")"
            destination = f.get("norm") if f.get("via") == "robot" else f["raw"]
            destination = destination or f["raw"] or f"{f['wrapper']}()"
            lines.append(f"  {method}{destination} -> {f['file']}:{f['line']}{fn}{tag}")
            if trace := f.get("route_trace"):
                status = {
                    "matched": "route candidate",
                    "ambiguous": "multiple route candidates",
                    "no_match": "no matching local route",
                    "explicit_origin": "request specifies an origin",
                    "unresolved_origin": "request origin could not be resolved",
                    "unresolved_request": "request path or method could not be resolved",
                }[trace["status"]]
                lines.append(f"    {status}")
                for route in trace.get("candidates", ()):
                    handler = f" ({route['handler']})" if route.get("handler") else ""
                    line = route.get("handler_line", route["line"])
                    lines.append(
                        f"      {route['method']} {route['path']} -> {route['file']}:{line}"
                        f"{handler} [match: {route['match']}]"
                    )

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

    for language in ("java", "go", "rust", "robot"):
        symbols = res.get(language) or {}
        if symbols.get("contexts"):
            contexts = symbols["contexts"]
            query = res["query"].casefold()
            by_context_file = defaultdict(list)
            hidden_calls = 0
            for ctx in contexts:
                operators = ctx.get("operators") or []
                calls = ctx.get("calls") or []
                # shortcut: summarize broad searches; use JSON for every typed call.
                if len(contexts) > 3:
                    kept = [
                        call for call in calls
                        if query in call["type"].casefold() or query in call["method"].casefold()
                        or any(op["line"] <= call["line"] <= (op.get("end") or op["line"]) for op in operators)
                    ]
                    hidden_calls += len(calls) - len(kept)
                    calls = kept
                if operators or calls:
                    by_context_file[ctx["file"]].append((ctx, operators, calls))
            if by_context_file or hidden_calls:
                lines.append("[java_contexts]")
                for file, methods in by_context_file.items():
                    lines.append(f"  {file}")
                    for ctx, operators, calls in methods:
                        lines.append(f"    {ctx['name']}:{ctx['line']}-{ctx['end']}")
                        lines.extend("  " + line for line in _context_lines(operators, calls))
                if hidden_calls:
                    lines.append(f"  ({hidden_calls} typed calls omitted; use --json for all within the search limit)")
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
                by_call_file = defaultdict(lambda: defaultdict(list))
                for item in symbols[key]:
                    label = fmt_key(item["name"])
                    if language == "java" and key == "calls":
                        if receiver := item.get("receiver_type") or item.get("receiver"):
                            label = f"{receiver}.{label}"
                        if item.get("owner"):
                            label = f"{item['owner']} -> {label}"
                        by_call_file[item["file"]][label].append(str(item["line"]))
                    elif language == "robot" and key == "calls" and item.get("owner"):
                        owner = item["owner"]
                        if count := item.get("owner_count"):
                            owner = f"{owner} (+{count - 1} more)"
                        by_name[f"{owner} -> {item['name']}"].append(item)
                    else:
                        by_name[label].append(item)
                    if item.get("candidates"):
                        candidates[item["name"]] = item["candidates"]
                for file, labels in by_call_file.items():
                    lines.append(f"  {file}")
                    for label, numbers in labels.items():
                        lines.append(f"    {','.join(numbers)}: {label}")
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

    no_matches = len(lines) == header_lines
    if no_matches:
        lines.append("(no matches in scanned files)")
    if scan_cov := res.get("scan_coverage"):
        lines.append(_format_coverage_line(scan_cov))
    if trunc:
        if res.get("routes"):
            first_path = res["routes"][0]["path"]
            lines.append(
                f"Next: codemap-lint --trace {first_path} --direction both --depth 2"
                f" · codemap-lint --find {res['query']} --kind route --kind caller"
            )
        else:
            lines.append(
                f"Next: codemap-lint --find {res['query']} --kind definition --kind caller"
                " (--all includes docs/comments)"
            )
    elif res.get("routes"):
        first_path = res["routes"][0]["path"]
        lines.append(f"Next: codemap-lint --trace {first_path} --direction both --depth 2")
    elif no_matches:
        lines.append("Next: codemap-lint --doctor · codemap-lint --outline .")
    return "\n".join(lines)


def format_check(res: dict[str, Any], info_limit: int = 40) -> str:
    omitted = []
    if info_limit > 0:
        res = res.copy()
        for key in INFO_KEYS:
            items = res.get(key)
            if key == "nested_git_repos" or not items or len(items) <= info_limit:
                continue
            omitted.append(f"{key} +{len(items) - info_limit}")
            if isinstance(items, dict):
                res[key] = dict(islice(items.items(), info_limit))
            else:
                res[key] = items[:info_limit]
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
    if res.get("doc_issues"):
        lines.append("doc_issues:")
        for item in res["doc_issues"]:
            lines.append(f"  {item['file']}:{item['line']} `{item['token']}` (missing {item['kind']})")

    skipped = res.get("skipped")
    has_plugin_errors = any(item.get("severity") == "error" for item in res.get("plugin_findings") or ())
    if skipped and not lines and not has_plugin_errors:
        lines.append("SKIPPED (multi-repo parent root; rerun with --root <repo>)")
    elif not lines and not has_plugin_errors:
        lines.append("OK (0 wiring issues)")

    if not skipped and (coverage := res.get("coverage")):
        if any(coverage.values()):
            count = coverage.get("unresolved_wrapper_calls", 0)
            wrapper_info = f", {count} wrapper calls with unresolved arguments" if count else ""
            lines.append(
                f"API coverage: {coverage['route_paths']} route paths, "
                f"{coverage['matched_paths']}/{coverage['checked_requests']} requests matched by path, "
                f"{coverage['unresolved_origins']} unresolved origins{wrapper_info}"
            )
        else:
            lines.append("API coverage: no routes or requests detected")
    if res.get("unresolved_routes"):
        lines.append("info unresolved_routes:")
        for route in res["unresolved_routes"]:
            expressions = ", ".join(route["expressions"])
            lines.append(f"  {route['fn']} -> {route['file']}:{route['line']} ({expressions})")
    if res.get("duplicate_routes"):
        lines.append("info duplicate_routes:")
        for dup in res["duplicate_routes"]:
            svc = f" [{dup['service']}]" if dup.get("service") else ""
            lines.append(f"  {dup['method']} {dup['path']}{svc}: {format_locs(dup['locations'])}")
    if res.get("unresolved_api_origins"):
        lines.append("info unresolved_api_origins:")
        for f in res["unresolved_api_origins"]:
            reason = f" ({f['reason']})" if f.get("reason") else ""
            lines.append(f"  {f['norm']} -> {f['file']}:{f['line']}{reason}")
    if res.get("unresolved_api_wrappers"):
        lines.append("info unresolved_api_wrappers:")
        for f in res["unresolved_api_wrappers"]:
            missing = ", ".join(f["unresolved_arguments"])
            reason = f" ({f['reason']})" if f.get("reason") else ""
            lines.append(f"  {f['wrapper']}() unresolved {missing} -> {f['file']}:{f['line']}{reason}")
    if res.get("proxied_fetches"):
        lines.append("info proxied_fetches:")
        for f in res["proxied_fetches"]:
            lines.append(f"  {f['raw']} -> {f['file']}:{f['line']}")
    if res.get("external_api_requests"):
        lines.append("info external_api_requests:")
        external_groups = defaultdict(lambda: defaultdict(list))
        for call in res["external_api_requests"]:
            external_groups[call["target_service"]][call.get("method"), call["norm"]].append(call)
        for target, signatures in external_groups.items():
            lines.append(f"  {target}")
            for (method, path), locs in signatures.items():
                signature = f"{method} {path}" if method else path
                lines.append(f"    {signature}: {format_locs(locs)}")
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
    if res.get("plugin_findings"):
        lines.append("plugin_findings:")
        for item in res["plugin_findings"]:
            loc = item.get("location")
            where = f" -> {loc['file']}:{loc['line']}" if loc else ""
            lines.append(f"  [{item['severity']}] {item['rule_id']}: {item['message']}{where}")
    if res.get("diagnostics"):
        lines.append("diagnostics:")
        for diag in res["diagnostics"]:
            line_part = f":{diag['line']}" if diag.get("line") else ""
            loc = f" ({diag['file']}{line_part})" if diag.get("file") else ""
            lines.append(f"  [{diag['severity']}] {diag['code']}{loc}: {diag['message']}")
    if res.get("hotspots"):
        lines.append("git_hotspots (90d):")
        for item in res["hotspots"]:
            lines.append(f"  {item['commits']:>4}  {item['file']}")
    if omitted:
        lines.append("# info omitted: " + ", ".join(omitted) + " (rerun with --all for details)")
    has_cov_meta = "coverage" in res or "scan_coverage" in res
    if has_cov_meta:
        scan_cov = res.get("scan_coverage")
        if scan_cov:
            lines.append(_format_coverage_line(scan_cov))
        elif skipped:
            lines.append("Coverage: unavailable (nested_git_repos)")
        else:
            lines.append("Coverage: complete")
        if skipped:
            lines.append("Next: codemap-lint --root <repo> --check")
        elif res.get("unmapped_fetches") or res.get("method_mismatches"):
            first_item = (res.get("unmapped_fetches") or res.get("method_mismatches"))[0]
            target_p = first_item.get("norm") or first_item.get("raw") or ""
            lines.append(
                f"Next: codemap-lint --find {target_p} · codemap-lint --trace {target_p} --direction both --depth 2"
            )
        elif omitted:
            lines.append("Next: codemap-lint --check --all · codemap-lint --diff")
        elif scan_cov and scan_cov.get("status") == "partial":
            lines.append("Next: codemap-lint --doctor · codemap-lint --diff")
        else:
            lines.append("Next: codemap-lint --diff · codemap-lint --find <symbol>")
    return "\n".join(lines)


def format_diff(res: dict[str, Any]) -> str:
    """Render --diff cross-layer blast radius output."""
    if res.get("error"):
        cov = res.get("scan_coverage") or {"status": "unavailable", "reason": "error"}
        return f"# diff: {res['error']}\n{_format_coverage_line(cov)}"
    changed_files = res.get("changed_files") or []
    lines = [f"# diff: {len(changed_files)} changed file(s) (vs {res.get('ref', 'HEAD')})"]
    if changed_files:
        lines.append("[changed_files]")
        for entry in changed_files:
            if old := entry.get("old_file"):
                lines.append(f"  {entry['status']} {old} -> {entry['file']}")
            else:
                lines.append(f"  {entry['status']} {entry['file']}")
    if routes := res.get("routes_in_changed"):
        lines.append("[routes_in_changed]")
        for r in routes:
            handler = f" ({r['handler']})" if r.get("handler") else ""
            lines.append(f"  {r['method']} {r['path']} -> {r['file']}:{r['line']}{handler}")
    if callers := res.get("impacted_callers"):
        lines.append("[impacted_callers]")
        for c in callers:
            scope = "changed" if c.get("in_changed_file") else "external"
            method = f"{c['method']} " if c.get("method") else ""
            lines.append(f"  {method}{c['path']} -> {c['file']}:{c['line']} ({scope})")
    if own_calls := res.get("calls_in_changed"):
        lines.append("[calls_in_changed]")
        for c in own_calls:
            method = f"{c['method']} " if c.get("method") else ""
            targets = c.get("targets") or []
            if c["status"] == "matched" and targets:
                t0 = targets[0]
                badge = f"matched -> {t0['file']}:{t0['line']}"
            else:
                badge = c["status"]
            dest = c["path"] or c.get("raw") or (f"{c['wrapper']}()" if c.get("wrapper") else "<unresolved>")
            lines.append(f"  {method}{dest} -> {c['file']}:{c['line']} [{badge}]")
    if cg := res.get("call_graph_impact"):
        lines.append("[call_graph_impact]")
        for item in cg:
            deps = item.get("external_dependents") or []
            hub_tag = " [HUB: threshold 3+]" if item.get("hub") else ""
            dep_preview = ", ".join(deps[:5]) + (f", ... (+{len(deps) - 5} more)" if len(deps) > 5 else "")
            lines.append(
                f"  {item['file']}: {len(deps)} external dependent(s){hub_tag}"
                + (f" -> {dep_preview}" if dep_preview else "")
            )
            for caller in (item.get("callers") or ())[:5]:
                lines.append(
                    f"    d={caller['depth']} {caller['caller']} ({caller['file']}:{caller['line']}) --[{caller['edge']}]--> {caller['target']}"
                )
    if sql_items := res.get("sql_in_changed"):
        lines.append("[sql_in_changed]")
        for item in sql_items:
            loc = f"{item['file']}:{item['line']}"
            if item["end_line"] > item["line"]:
                loc += f"-{item['end_line']}"
            dynamic = " [dynamic]" if item.get("dynamic") else ""
            lines.append(f"  [{item['kind']}|{item['lang']}] {loc}{dynamic}")
    if wiring_errs := res.get("wiring_errors"):
        lines.append("[wiring_errors]")
        for f in wiring_errs.get("unmapped_fetches") or ():
            lines.append(f"  unmapped_fetch: {f['raw']} -> {f['file']}:{f['line']}")
        for f in wiring_errs.get("method_mismatches") or ():
            allowed = ",".join(f.get("allowed") or ())
            lines.append(f"  method_mismatch: {f['method']} {f['raw']} (allowed: {allowed}) -> {f['file']}:{f['line']}")
        for f in wiring_errs.get("cross_port_fetches") or ():
            lines.append(f"  cross_port_fetch: {f['raw']} (served only on {f['target_server']}) -> {f['file']}:{f['line']}")
        for fn, locs in (wiring_errs.get("missing_onclick_handlers") or {}).items():
            lines.append(f"  missing_onclick_handler: {fn}: {format_locs(locs)}")
        for el_id, locs in (wiring_errs.get("missing_dom_ids") or {}).items():
            lines.append(f"  missing_dom_id: #{el_id}: {format_locs(locs)}")
    if trunc := res.get("truncated"):
        lines.append("# truncated: " + ", ".join(f"{k} +{v}" for k, v in sorted(trunc.items())) + " (rerun with --all)")
    lines.append(_format_coverage_line(res.get("scan_coverage")))
    if res.get("routes_in_changed"):
        first_path = res["routes_in_changed"][0]["path"]
        lines.append(f"Next: codemap-lint --trace {first_path} --direction both --depth 2 · codemap-lint --check")
    else:
        non_deleted = [e["file"] for e in changed_files if e.get("status") != "D"]
        if non_deleted:
            lines.append(f"Next: codemap-lint --outline {non_deleted[0]} · codemap-lint --check")
        else:
            lines.append("Next: codemap-lint --check · codemap-lint --diff HEAD~1")
    return "\n".join(lines)


def format_doctor(res: dict[str, Any]) -> str:
    """Render --doctor inspection output."""
    lines = [
        f"codemap-lint {res['version']} (Python {res['python_version']})",
        f"root: {res['root']}",
        f"config: {res['config']['source']} (limit={res['config']['output_limit']}, max_file_bytes={res['config']['max_file_bytes']})",
    ]
    files = res.get("files") or {}
    nonzero = ", ".join(f"{k}={v}" for k, v in files.items() if k != "total" and v)
    lines.append(f"files: total={files.get('total', 0)}" + (f" ({nonzero})" if nonzero else ""))
    lines.append("frameworks: " + (", ".join(res.get("detected_frameworks") or ()) or "(none detected)"))
    plugins = res.get("plugins") or {}
    lines.append(
        "plugins: "
        f"adapters={','.join(plugins.get('framework_adapters') or ()) or 'none'} "
        f"checkers={','.join(plugins.get('contract_checkers') or ()) or 'none'}"
    )
    pc = res.get("parse_cache") or {}
    lines.append(
        f"parse_cache: enabled ({pc['entries']} entries) -> {pc['path']}" if pc.get("enabled") else "parse_cache: disabled"
    )
    if oversized := res.get("skipped_oversized"):
        lines.append(f"skipped_oversized ({len(oversized)}): {', '.join(oversized[:10])}")
    if diags := res.get("diagnostics"):
        lines.append("diagnostics:")
        for diag in diags:
            line_part = f":{diag['line']}" if diag.get("line") else ""
            loc = f" ({diag['file']}{line_part})" if diag.get("file") else ""
            lines.append(f"  [{diag['severity']}] {diag['code']}{loc}: {diag['message']}")
    lines.append(_format_coverage_line(res.get("scan_coverage")))
    return "\n".join(lines)


def format_trace(res: dict[str, Any], *, max_depth: int | None = None) -> str:
    """Render --trace call chains or shortest path."""
    if res.get("error"):
        return f"trace: {res['error']}"
    if "path" in res:
        if not res.get("found"):
            lines = [f"No path found from {res['start']} to {res['to']}"]
            if scan_cov := res.get("scan_coverage"):
                lines.append(_format_coverage_line(scan_cov))
            base_depth = res.get("max_depth")
            if base_depth is None:
                base_depth = max_depth if max_depth is not None else 4
            next_depth = base_depth + 2
            lines.append(f"Next: codemap-lint --trace {res['start']} --direction both --depth {next_depth}")
            return "\n".join(lines)
        lines = [f"# trace path: {res['start']} -> {res['to']} ({len(res['path'])} hops)"]
        for idx, edge in enumerate(res["path"], 1):
            where = f" ({edge['file']}:{edge['line']})" if edge.get("file") else ""
            lines.append(f"  {idx}. {edge['from']} --[{edge['kind']}]--> {edge['to']}{where}")
        if scan_cov := res.get("scan_coverage"):
            lines.append(_format_coverage_line(scan_cov))
        lines.append(f"Next: codemap-lint --find {res['start']}")
        return "\n".join(lines)

    lines = [f"# trace: {res['start']} (depth={res['max_depth']})"]

    def _walk_lines(node: dict[str, Any], indent: int) -> None:
        pad = "  " * indent
        edge = f" via {node['edge']}" if node.get("edge") else ""
        where = f" -> {node['file']}:{node['line']}" if node.get("file") else ""
        lines.append(f"{pad}{node['label']}{edge}{where}")
        for child in node.get("children", ()):
            _walk_lines(child, indent + 1)

    direction = res.get("direction", "downstream")
    if direction == "both":
        lines.append("Downstream")
    elif direction == "upstream":
        lines.append("Upstream")
    for chain in res.get("chains", ()):
        _walk_lines(chain, 1)
    if direction == "both":
        lines.append("Upstream")
        for chain in res.get("upstream_chains", ()):
            _walk_lines(chain, 1)
    if scan_cov := res.get("scan_coverage"):
        lines.append(_format_coverage_line(scan_cov))
    if direction == "downstream":
        lines.append(f"Next: codemap-lint --trace {res['start']} --direction both --depth {res['max_depth']}")
    else:
        lines.append(f"Next: codemap-lint --find {res['start']}")
    return "\n".join(lines)


def format_check_docs(res: dict[str, Any]) -> str:
    checked = res.get("docs_checked") or []
    count = len(checked)
    label = "file" if count == 1 else "files"
    lines = [f"# check-docs ({count} {label})" + (f": {', '.join(checked)}" if checked else "")]
    for doc in res.get("missing_docs", []):
        lines.append(f"  document not found: {doc}")
    findings: dict[tuple[str, str, str], dict[tuple[str, int], dict[str, Any]]] = defaultdict(dict)
    for m in res.get("missing") or []:
        findings[m["kind"], m["token"], m["missing"]][m["file"], m["line"]] = m
    for (kind, token, missing), locs in findings.items():
        extra = f" ({missing})" if missing != token else ""
        lines.append(f"  {kind} `{token}`{extra} -> {format_locs(list(locs.values()))}")
    if checked and not (findings or res.get("missing_docs")):
        lines.append("OK (every backticked name/path/route/#id exists)")
    elif findings:
        lines.append("Next: codemap-lint --find <symbol> · codemap-lint --check")
    return "\n".join(lines)
