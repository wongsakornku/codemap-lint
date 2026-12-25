"""Command-line interface for codemap."""
from __future__ import annotations

import argparse
import sys
from dataclasses import asdict
from pathlib import Path
from time import perf_counter
from typing import TYPE_CHECKING, Any, NoReturn

from code_map import __version__
from code_map.config import load_config
from code_map.discovery import find_project_root, unsafe_auto_root_reason
from code_map.formatters.json_fmt import format_json

if TYPE_CHECKING:
    from code_map.core.diff_scope import DiffScope
    from code_map.core.engine import CodeMapEngine


def build_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(
        prog="codemap-lint",
        description="Zero-dependency cross-layer code map & wiring linter for AI coding agents",
    )
    ap.add_argument("--version", action="version", version=f"codemap-lint {__version__}")
    ap.add_argument("--root", default="", help="Project root directory (auto-detected if omitted)")
    ap.add_argument("--config", default="", metavar="FILE", help="Path to a .codemap.toml (or pyproject.toml) config file")
    ap.add_argument("--parse-cache", type=Path, metavar="DIR", help="Reuse parsed source facts across commands in DIR")
    ap.add_argument("--explain-config", action="store_true", help="Show the selected config and effective output limit")
    ap.add_argument("--doctor", action="store_true", help="Inspect discovered files, adapters, plugins, cache, and diagnostics")
    ap.add_argument("--outline", nargs="?", const=".", default="", metavar="PATH",
                    help="Show structural signatures and hooks (PATH defaults to project root)")
    ap.add_argument(
        "--detail",
        choices=("structure", "signatures", "docs"),
        default=None,
        help="Detail level for --outline --full or --json (structure, signatures, or docs)",
    )
    ap.add_argument(
        "--sql", nargs="?", const="", default=None, metavar="FILTER",
        help="List SQL statements in project files and source literals, optionally filtered by substring",
    )
    ap.add_argument(
        "--find",
        default="",
        metavar="QUERY",
        help="Trace symbols, routes, DOM ids, env vars, or settings across layers (comma-separated for multiple)",
    )
    ap.add_argument("--trace", default="", metavar="TARGET", help="Trace multi-hop call chain from a route or function")
    ap.add_argument("--to", default="", metavar="TARGET", help="Target route or function for shortest-path --trace")
    ap.add_argument("--depth", type=int, default=4, help="Maximum hop depth for --trace (default: 4)")
    ap.add_argument("--direction", choices=("downstream", "upstream", "both"),
                    help="Direction for --trace without --to (default: downstream)")
    ap.add_argument("--check", action="store_true", help="Check cross-layer wiring contracts (default mode)")
    ap.add_argument("--full", "-v", "--verbose", action="store_true", help="Show detailed text for --outline and --check")
    ap.add_argument("--compact", action="store_true", help="Compatibility flag for the default compact text output")
    ap.add_argument("--budget", type=int, metavar="TOKENS", help="Limit --outline text to approximately TOKENS tokens")
    ap.add_argument(
        "--diff",
        nargs="?",
        const="",
        default=None,
        metavar="REF",
        help="Show Git impact, or scope --outline/--check to changes vs HEAD or REF",
    )
    ap.add_argument(
        "--min-confidence",
        choices=("low", "medium", "high"),
        default="low",
        help="Minimum confidence level for --check request findings (default: low)",
    )
    ap.add_argument("--hotspots", action="store_true", help="Include 90-day git change hotspots in --check --full or --json")
    ap.add_argument(
        "--check-docs",
        nargs="*",
        default=None,
        metavar="DOC",
        help="Check backticked names/paths/routes/#ids in docs (AGENTS.md, CLAUDE.md, docs/*.md)",
    )
    ap.add_argument("--limit", type=int,
                    help="Max outline files, SQL results, or items per --find or --check --full info section (0 = unlimited)")
    ap.add_argument("--all", action="store_true", help="Lift result limits (alias for --limit 0)")
    ap.add_argument("--kind", action="append", choices=("definition", "caller", "route", "text"),
                    help="Show only this kind of --find result (repeatable)")
    ap.add_argument(
        "--path",
        action="append",
        metavar="PATH",
        help="Limit --find results to a file or directory prefix (repeatable)",
    )
    ap.add_argument("--exact", action="store_true", help="Match whole-word / exact symbol names in --find")
    ap.add_argument("-s", "--case-sensitive", action="store_true", help="Case-sensitive matching in --find and --sql")
    ap.add_argument("--strict", action="store_true", help="Exit 1 on info findings as well as errors in --check")
    ap.add_argument("-q", "--errors-only", action="store_true", help="Hide info findings in --check output")
    ap.add_argument("--json", action="store_true", dest="as_json", help="Emit JSON output")
    ap.add_argument(
        "command",
        nargs="?",
        choices=("update",),
        help="Reinstall this machine's pipx copy from the checkout it came from (or upgrade a PyPI install)",
    )
    return ap


def _update_mixed(args: argparse.Namespace) -> bool:
    return any((
        args.root,
        args.config,
        args.parse_cache,
        args.explain_config,
        args.doctor,
        args.outline,
        args.detail is not None,
        args.sql is not None,
        args.find,
        args.trace,
        args.to,
        args.depth != 4,
        args.direction is not None,
        args.check,
        args.full,
        args.compact,
        args.budget is not None,
        args.diff is not None,
        args.min_confidence != "low",
        args.hotspots,
        args.check_docs is not None,
        args.kind,
        args.path,
        args.exact,
        args.case_sensitive,
        args.strict,
        args.errors_only,
        args.all,
        args.as_json,
        args.limit is not None,
    ))


def _input_error(message: str, as_json: bool) -> int:
    if as_json:
        print(format_json({"error": message}))
    else:
        print(f"codemap-lint: {message}", file=sys.stderr)
    return 2


def _select_kinds(result: dict[str, Any], kinds: list[str]) -> dict[str, Any]:
    keys = {"query", "error", "note", "scan_coverage"}
    if "route" in kinds:
        keys.add("routes")
    if "caller" in kinds:
        keys.update(("fetches", "webclient"))
    if "text" in kinds:
        keys.update(("text", "other", "unclassified", "unclassified_total"))
    selected = {k: v for k, v in result.items() if k in keys}
    for lang in ("js", "python", "java", "go", "rust", "robot"):
        symbols = result.get(lang, {})
        for kind, key in (("definition", "definitions"), ("caller", "calls")):
            if kind in kinds and symbols.get(key):
                selected.setdefault(lang, {})[key] = symbols[key]
    suffixes = tuple(s for k, s in (("definition", "_defs"), ("caller", "_calls")) if k in kinds)
    selected["truncated"] = {k: v for k, v in result.get("truncated", {}).items() if k in keys or k.endswith(suffixes)}
    return selected


def main(argv: list[str] | None = None) -> int:
    ap = build_parser()
    args = ap.parse_args(argv)

    if args.command == "update":
        if _update_mixed(args):
            return _input_error("update takes no other options", args.as_json)
        from code_map.self_update import run_self_update

        return run_self_update()

    if args.kind and not args.find:
        return _input_error("--kind requires --find", args.as_json)
    if args.path and not args.find:
        return _input_error("--path requires --find", args.as_json)
    if args.detail and not args.outline:
        return _input_error("--detail requires --outline", args.as_json)
    if args.budget is not None:
        if not args.outline or args.as_json or args.check_docs is not None:
            return _input_error("--budget requires text output from --outline", args.as_json)
        if args.budget < 0:
            return _input_error("--budget must be a non-negative integer", args.as_json)
    if args.limit is not None and args.limit < 0:
        return _input_error("--limit must be a non-negative integer", args.as_json)
    if args.depth < 0:
        return _input_error("--depth must be a non-negative integer", args.as_json)
    if args.to and not args.trace:
        return _input_error("--to requires --trace", args.as_json)
    if args.direction and (not args.trace or args.to):
        return _input_error("--direction requires --trace without --to", args.as_json)
    if args.explain_config and (
        args.check or args.diff is not None or args.find or args.outline or args.sql is not None
        or args.check_docs is not None or args.doctor or args.trace
    ):
        return _input_error("--explain-config cannot be combined with a search or check", args.as_json)
    root = Path(args.root).resolve() if args.root else find_project_root(Path.cwd())
    if not root.is_dir():
        return _input_error(f"project root is not a directory: {root}", args.as_json)
    outline_is_dir = False
    if args.outline:
        op = Path(args.outline)
        outline_target = op if op.is_absolute() else (root / op)
        outline_is_dir = outline_target.is_dir()
    if not args.root and not args.explain_config and (not args.outline or outline_is_dir):
        unsafe_reason = unsafe_auto_root_reason(root)
        if unsafe_reason is not None:
            return _input_error(
                f"refusing to scan {unsafe_reason} ({root}) without a project marker "
                "(.git, .codemap.toml, pyproject.toml); cd into a project or pass --root <dir>",
                args.as_json,
            )
    cfg_cand = None
    if args.config:
        cfg_cand = Path(args.config)
        if not cfg_cand.is_absolute():
            cwd_cand = Path.cwd() / cfg_cand
            cfg_cand = cwd_cand if cwd_cand.is_file() else root / cfg_cand
        if not cfg_cand.is_file():
            return _input_error(f"config file not found: {args.config}", args.as_json)
    try:
        config = load_config(root, config_path=cfg_cand)
    except (ValueError, OSError, AttributeError, TypeError) as exc:
        return _input_error(f"invalid configuration in {cfg_cand or root}: {exc}", args.as_json)
    limit = config.output_limit if args.limit is None else args.limit
    if args.all:
        limit = 0
    if args.explain_config:
        source = str(config.source) if config.source else "defaults"
        if args.as_json:
            print(format_json({
                "root": str(root), "config": source, "limit": limit,
                "http_wrappers": [asdict(rule) for rule in config.http_wrappers],
            }))
        else:
            print(f"root: {root}\nconfig: {source}\nlimit: {limit}")
            for rule in config.http_wrappers:
                print(f"wrapper: {rule.module}:{rule.symbol} (method_arg={rule.method_arg}, path_arg={rule.path_arg})")
        return 0
    from code_map.core.engine import CodeMapEngine

    engine = CodeMapEngine(root, config=config, parse_cache=args.parse_cache)

    if args.check_docs is not None:
        res = engine.check_docs(args.check_docs or None)
        if args.as_json:
            print(format_json(res))
        else:
            from code_map.formatters.text import format_check_docs

            print(format_check_docs(res))
        if res.get("missing_docs"):
            return 2
        return 1 if res.get("missing") else 0

    if args.outline:
        scope = None
        if args.diff is not None:
            scope = _load_diff_scope(root, args.diff, args.as_json)
            if scope is None:
                return 1
        compact = not (args.full or args.as_json)
        views = ((args.detail or "structure", compact),)
        if args.full and args.budget is not None:
            views += (("signatures", True),)
        res, *fallback = engine.outline_views(args.outline, views=views, limit=limit, scope=scope)
        if args.as_json:
            print(format_json(res))
        else:
            from code_map.formatters.compact import format_budget_outline, format_compact_outline, outline_fits
            from code_map.formatters.text import format_outline

            output = format_compact_outline(res) if compact else format_outline(res)
            if args.budget is not None and not (res.get("error") or res.get("skipped")):
                if not outline_fits(output, args.budget):
                    if not compact:
                        output = format_compact_outline(fallback[0])
                    output = format_budget_outline(
                        fallback[0] if fallback else res, output, args.budget, from_full=not compact,
                    )
            if output:
                print(output)
        return 1 if res.get("error") else 0

    if args.doctor:
        res = engine.doctor()
        if args.as_json:
            print(format_json(res))
        else:
            from code_map.formatters.text import format_doctor

            print(format_doctor(res))
        return 0

    scope = None
    if args.diff is not None and args.check:
        scope = _load_diff_scope(root, args.diff, args.as_json)
        if scope is None:
            return 1
    elif args.diff is not None:
        res = engine.diff(args.diff, min_confidence=args.min_confidence, limit=limit)
        if args.as_json:
            print(format_json(res))
        else:
            from code_map.formatters.text import format_diff

            print(format_diff(res))
        if res.get("error"):
            if res.get("scan_coverage", {}).get("reason") == "git_unavailable":
                print(f"codemap-lint: warning: {res['error']}", file=sys.stderr)
            return 1
        if args.strict and res.get("wiring_error_count", 0) > 0:
            return 1
        return 0

    if args.sql is not None and scope is None:
        res = engine.extract_sql(args.sql, limit=limit, case_sensitive=args.case_sensitive)
        if args.as_json:
            print(format_json(res, compact=False))
        else:
            from code_map.formatters.text import format_sql

            print(format_sql(res))
        return 0

    if args.trace and scope is None:
        res = engine.trace(args.trace, to=args.to, max_depth=args.depth, direction=args.direction or "downstream")
        if args.as_json:
            print(format_json(res))
        else:
            from code_map.formatters.text import format_trace

            print(format_trace(res, max_depth=args.depth))
        if res.get("error"):
            return 1
        if args.to and not res.get("found"):
            return 1
        return 0

    # A one-shot CLI scan retains its ASTs and tokens until output is complete.
    # Collecting these live objects every few thousand allocations is expensive.
    if argv is not None or sys.implementation.name != "cpython":
        return _find_or_check(engine, args, limit, scope)
    import gc

    thresholds = gc.get_threshold()
    if not 0 < thresholds[0] < 500_000:
        return _find_or_check(engine, args, limit, scope)
    try:
        gc.set_threshold(500_000, *thresholds[1:])
        return _find_or_check(engine, args, limit, scope)
    finally:
        del engine
        gc.set_threshold(*thresholds)


def _load_diff_scope(root: Path, ref: str, as_json: bool) -> DiffScope | None:
    from code_map.core.diff_scope import DiffScope
    from code_map.core.hotspots import git_diff_files

    diff = git_diff_files(root, ref)
    if error := diff.get("error"):
        print(f"codemap-lint: warning: {error}; diff scope unavailable", file=sys.stderr)
        if as_json:
            print(format_json({"error": error, "ref": diff["ref"]}))
        return None
    return DiffScope(diff["ref"], diff["files"])


def _find_or_check(
    engine: CodeMapEngine, args: argparse.Namespace, limit: int, scope: DiffScope | None = None,
) -> int:
    from code_map.core.engine import ERROR_KEYS, INFO_KEYS

    if args.find and scope is None:
        queries = [q.strip() for q in args.find.split(",") if q.strip()] or [args.find]
        results = engine.find_many(
            queries,
            limit=limit,
            exact=args.exact,
            case_sensitive=args.case_sensitive,
            kinds=args.kind,
            paths=args.path,
        )
        if args.kind:
            results = [_select_kinds(r, args.kind) for r in results]
        if args.as_json:
            print(format_json(results if len(results) > 1 else results[0]))
        else:
            from code_map.formatters.text import format_find

            print("\n".join(format_find(r, limit=limit) for r in results))
        return 1 if any(r.get("error") for r in results) else 0

    # Default or --check
    compact = not (args.full or args.as_json)
    started = perf_counter() if compact else 0.0
    res = engine.check(
        min_confidence=args.min_confidence, hotspots=args.hotspots and not compact, include_scan_count=compact,
        scope=scope,
    )
    elapsed_ms = round((perf_counter() - started) * 1000) if compact else 0
    plugin_errors = any(item.get("severity") == "error" for item in res.get("plugin_findings", ()))
    has_errors = any(bool(res.get(k)) for k in ERROR_KEYS) or plugin_errors
    has_info = any(bool(res.get(k)) for k in INFO_KEYS)
    status = 2 if res.get("skipped") else int(has_errors or (args.strict and has_info))
    if compact:
        from code_map.formatters.compact import format_compact_check

        print(format_compact_check(res, elapsed_ms, strict=args.strict, errors_only=args.errors_only))
        return status

    hidden = set(INFO_KEYS) | {"coverage", "scan_coverage", "diagnostics", "hotspots"}
    if args.errors_only:
        effective_hidden = hidden - {"nested_git_repos"} if res.get("skipped") else hidden
        out_res = {k: v for k, v in res.items() if k not in effective_hidden}
        if "plugin_findings" in out_res:
            err_findings = [item for item in out_res["plugin_findings"] if item.get("severity") == "error"]
            if err_findings:
                out_res["plugin_findings"] = err_findings
            else:
                out_res.pop("plugin_findings", None)
    else:
        out_res = res
    if args.as_json:
        print(format_json(out_res))
    else:
        from code_map.formatters.text import format_check

        print(format_check(out_res, info_limit=limit))
    return status


def run() -> NoReturn:
    """Run the CLI and propagate its status from launchers such as zipapp."""
    try:
        raise SystemExit(main())
    except KeyboardInterrupt:
        print("codemap-lint: interrupted", file=sys.stderr)
        raise SystemExit(130) from None


if __name__ == "__main__":
    run()
