"""Core orchestration engine for outline, cross-layer find, contract check, and docs check."""
from __future__ import annotations

import re
import sys
from collections import Counter, defaultdict
from dataclasses import asdict, replace
from pathlib import Path
from typing import TYPE_CHECKING, Any

from code_map import __version__
from code_map.config import load_config
from code_map.core.cache import FileCache
from code_map.core.constants import (
    DEFAULT_OUTPUT_LIMIT,
    HTML_EXTS,
    JS_EXTS,
    JS_TS_EXTS,
    JSP_EXTS,
    JVM_EXTS,
    TS_EXTS,
)
from code_map.core.models import ApiCall, Diagnostic, DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import discover_files, find_nested_git_repos, rel_path

if TYPE_CHECKING:
    from code_map.parsers.js_source import LiteralPositions

MIN_QUERY_LEN = 3

ERROR_KEYS: tuple[str, ...] = (
    "unknown_setting_reads",
    "unmapped_fetches",
    "method_mismatches",
    "cross_port_fetches",
    "missing_onclick_handlers",
    "missing_dom_ids",
)

INFO_KEYS: tuple[str, ...] = (
    "unresolved_routes",
    "duplicate_routes",
    "unresolved_api_origins",
    "unresolved_api_wrappers",
    "proxied_fetches",
    "external_api_requests",
    "unused_settings",
    "unused_window_handlers",
    "unused_env_example",
    "undeclared_env_reads",
    "suspected_setting_typos",
    "duplicate_helpers",
    "nested_git_repos",
)

_DOTTED_PAT = re.compile(r"[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*\.([A-Za-z_]\w*)")
_FILE_EXTS = frozenset({"py", "js", "mjs", "ts", "tsx", "html", "htm", "css", "md", "json", "sh", "sql", "txt", "toml", "db", "env", "go", "gohtml", "tmpl", "templ", "vue"})
_IDENT_QUERY_PAT = re.compile(r"[A-Za-z0-9_./:#$-]+")


def _combined_route_label(node: Any) -> str:
    from code_map.frameworks.fastapi import fastapi_route_label
    from code_map.frameworks.flask import flask_route_label

    return fastapi_route_label(node) or flask_route_label(node)


def _iter_locs(obj: Any):
    if isinstance(obj, dict):
        if "file" in obj and "line" in obj:
            yield (obj["file"], obj["line"])
        for v in obj.values():
            yield from _iter_locs(v)
    elif isinstance(obj, list):
        for v in obj:
            yield from _iter_locs(v)


def _has_structured(res: dict[str, Any]) -> bool:
    if any(
        res.get(k)
        for k in (
            "py_path_refs",
            "settings_uses",
            "settings_decl",
            "settings_web",
            "routes",
            "maven",
            "webclient",
            "fetches",
            "onclicks",
            "dom_ids",
            "env",
            "includes",
        )
    ):
        return True
    return any(v for sec in ("js", "python", "java", "go") for k, v in (res.get(sec) or {}).items() if k != "truncated")


class CodeMapEngine:
    """Zero-cache live code map & cross-layer wiring linter."""

    def __init__(
        self, root: Path, config: ProjectConfig | None = None, *, parse_cache: Path | None = None,
    ) -> None:
        self.root = root.resolve()
        self.config = config if config is not None else load_config(self.root)
        self.cache = FileCache(parse_cache)
        self._framework_adapters: tuple[Any, ...] | None = None

    @property
    def framework_adapters(self) -> tuple[Any, ...]:
        if self._framework_adapters is None:
            from code_map.frameworks.fastapi import FastAPIAdapter
            from code_map.frameworks.flask import FlaskAdapter
            from code_map.frameworks.go_web import GoWebAdapter
            from code_map.frameworks.nextjs import NextJSAdapter
            from code_map.frameworks.node_web import NodeWebAdapter
            from code_map.frameworks.spring import SpringBootAdapter
            from code_map.frameworks.tanstack import TanStackStartAdapter
            from code_map.frameworks.vite import ViteAdapter

            self._framework_adapters = (
                FastAPIAdapter(),
                FlaskAdapter(),
                NextJSAdapter(),
                SpringBootAdapter(),
                NodeWebAdapter(),
                GoWebAdapter(),
                ViteAdapter(),
                TanStackStartAdapter(),
            )
        return self._framework_adapters

    @framework_adapters.setter
    def framework_adapters(self, adapters: tuple[Any, ...]) -> None:
        self._framework_adapters = adapters

    def _adapters_for(self, discovered: DiscoveredFiles) -> tuple[Any, ...]:
        if self._framework_adapters is not None:
            return self._framework_adapters
        adapters: list[Any] = []
        if discovered.py_files:
            from code_map.frameworks.fastapi import FastAPIAdapter
            from code_map.frameworks.flask import FlaskAdapter

            adapters.extend((FastAPIAdapter(), FlaskAdapter()))
        if discovered.js_non_vendor_files or discovered.ts_files:
            from code_map.frameworks.nextjs import NextJSAdapter
            from code_map.frameworks.node_web import NodeWebAdapter
            from code_map.frameworks.tanstack import TanStackStartAdapter
            from code_map.frameworks.vite import ViteAdapter

            adapters.extend((NextJSAdapter(), NodeWebAdapter(), ViteAdapter(), TanStackStartAdapter()))
        if discovered.java_files or discovered.spring_config_files:
            from code_map.frameworks.spring import SpringBootAdapter

            adapters.append(SpringBootAdapter())
        if discovered.go_files:
            from code_map.frameworks.go_web import GoWebAdapter

            adapters.append(GoWebAdapter())
        return tuple(adapters)

    def _discover(self) -> DiscoveredFiles:
        return discover_files(self.root, self.config)

    def _query_needles(self, queries: list[str]) -> tuple[set[str], bool]:
        """Return (lowercase_needles, has_slash_query) for prefiltering find() fact extraction."""
        needles: set[str] = set()
        has_slash = False
        for raw_q in queries:
            qs = raw_q.strip()
            if len(qs) < MIN_QUERY_LEN:
                continue
            if "/" in qs:
                has_slash = True
            ql = qs.lower()
            needles.add(ql)
            if ql.startswith("#") and len(ql) > 1:
                needles.add(ql[1:])
            dotted = _DOTTED_PAT.fullmatch(qs)
            if dotted and len(dotted[1]) >= MIN_QUERY_LEN:
                needles.add(dotted[1].lower())
        return needles, has_slash

    def _collect_facts(
        self,
        discovered: DiscoveredFiles,
        *,
        mode: str = "check",
        needles: set[str] | None = None,
    ) -> LayerFacts:
        from code_map.core.plugins import discover_framework_adapters

        facts = LayerFacts()
        route_literals: dict[str, LiteralPositions] = {}
        hono_files: set[str] = set()

        def _merge_guarded(producer: str, fn: Any, *args: Any, **kwargs: Any) -> None:
            try:
                facts.merge(fn(*args, **kwargs))
            except Exception as exc:
                facts.diagnostics.append(
                    Diagnostic(
                        code="ADAPTER_ERROR",
                        severity="warning",
                        message=f"{producer} failed: {type(exc).__name__}: {exc}",
                        producer=producer,
                    )
                )

        for adapter in self._adapters_for(discovered):
            adapter_name = getattr(adapter, "name", type(adapter).__name__)
            if mode in ("check", "find", "trace") and adapter_name == "node_web":
                _merge_guarded(
                    adapter_name,
                    adapter.extract_facts,
                    discovered,
                    self.root,
                    self.cache,
                    self.config,
                    route_literals=route_literals,
                    hono_files=hono_files,
                )
            elif mode in ("check", "find", "trace") and adapter_name in ("vite", "tanstack", "nextjs"):
                _merge_guarded(
                    adapter_name,
                    adapter.extract_facts,
                    discovered,
                    self.root,
                    self.cache,
                    self.config,
                    route_literals=route_literals,
                )
            elif mode == "trace" and adapter_name == "go_web":
                _merge_guarded(
                    adapter_name, adapter.extract_facts, discovered, self.root, self.cache, self.config, trace=True,
                )
            else:
                _merge_guarded(adapter_name, adapter.extract_facts, discovered, self.root, self.cache, self.config)

        ext_adapters, plugin_diags = discover_framework_adapters()
        facts.diagnostics.extend(plugin_diags)
        for ext_adapter in ext_adapters:
            ext_name = getattr(ext_adapter, "name", type(ext_adapter).__name__)
            try:
                if ext_adapter.detect(discovered, self.cache):
                    facts.merge(ext_adapter.extract_facts(discovered, self.root, self.cache, self.config))
            except Exception as exc:
                facts.diagnostics.append(
                    Diagnostic(
                        code="ADAPTER_ERROR",
                        severity="warning",
                        message=f"{ext_name} failed: {type(exc).__name__}: {exc}",
                        producer=ext_name,
                    )
                )

        html_and_jsp = discovered.html_files + discovered.jsp_files
        if mode == "docs":
            if discovered.js_files:
                from code_map.parsers.javascript import extract_js_facts

                _merge_guarded(
                    "javascript",
                    extract_js_facts,
                    discovered.js_files,
                    discovered.js_non_vendor_files,
                    html_and_jsp,
                    self.root,
                    self.cache,
                    self.config,
                    mode="docs",
                )
            if html_and_jsp:
                from code_map.parsers.html_templates import extract_html_facts

                _merge_guarded("html", extract_html_facts, html_and_jsp, self.root, self.cache, self.config, mode="docs")
        elif mode == "trace":
            js_non_vendor = discovered.js_non_vendor_files
            ts_files = discovered.ts_files
            if ts_files or js_non_vendor:
                from code_map.parsers.javascript import imported_axios_clients, imported_http_wrappers

                axios_imports = imported_axios_clients(
                    ts_files + js_non_vendor, self.root, self.cache,
                )
                http_imports = imported_http_wrappers(
                    ts_files + js_non_vendor, self.root, self.cache, self.config.http_wrappers,
                )
            else:
                axios_imports = {}
                http_imports = {}
            vue_targets = [fp for fp in html_and_jsp if fp.endswith(".vue")]
            if js_non_vendor or vue_targets:
                from code_map.parsers.javascript import extract_js_facts

                _merge_guarded(
                    "javascript",
                    extract_js_facts,
                    js_non_vendor,
                    js_non_vendor,
                    vue_targets,
                    self.root,
                    self.cache,
                    self.config,
                    mode="find",
                    include_enclosing_fn=False,
                    route_literals=route_literals,
                    hono_files=hono_files,
                    axios_imports=axios_imports,
                    http_imports=http_imports,
                )
            if ts_files:
                from code_map.parsers.typescript import extract_ts_facts

                _merge_guarded(
                    "typescript",
                    extract_ts_facts,
                    ts_files,
                    self.root,
                    self.cache,
                    self.config,
                    include_enclosing_fn=False,
                    route_literals=route_literals,
                    hono_files=hono_files,
                    axios_imports=axios_imports,
                    http_imports=http_imports,
                )
        elif mode != "routes":
            # Resolve enclosing JS function lazily in find() so unrelated JS files are skipped.
            include_enclosing = False
            py_files = discovered.py_files
            js_files = discovered.js_files
            js_non_vendor = discovered.js_non_vendor_files
            ts_files = discovered.ts_files
            go_files = discovered.go_files
            env_files = discovered.env_files
            shell_files = discovered.shell_files
            html_targets = html_and_jsp

            if ts_files or js_non_vendor:
                from code_map.parsers.javascript import imported_axios_clients, imported_http_wrappers

                axios_imports = imported_axios_clients(
                    ts_files + js_non_vendor, self.root, self.cache,
                )
                http_imports = imported_http_wrappers(
                    ts_files + js_non_vendor, self.root, self.cache, self.config.http_wrappers,
                )
            else:
                axios_imports = {}
                http_imports = {}
            if mode == "find" and needles:
                def _has_needle(fp: str) -> bool:
                    txt = self.cache.read_text(fp).lower()
                    return any(n in txt for n in needles)

                py_files = [fp for fp in py_files if _has_needle(fp)]
                js_files = [
                    fp for fp in js_files
                    if (r := rel_path(fp, self.root)) in axios_imports or r in http_imports or _has_needle(fp)
                ]
                js_fact_set = set(js_files)
                js_non_vendor = [fp for fp in js_non_vendor if fp in js_fact_set]
                ts_files = [
                    fp for fp in ts_files
                    if (r := rel_path(fp, self.root)) in axios_imports or r in http_imports or _has_needle(fp)
                ]
                go_files = [fp for fp in go_files if _has_needle(fp)]
                # A Go env key can appear at the call site in a different file from its reader.
                go_dirs = {Path(fp).parent for fp in go_files}
                go_matches = set(go_files)
                go_files.extend(
                    fp for fp in discovered.go_files
                    if fp not in go_matches and Path(fp).parent in go_dirs
                    and any(name in self.cache.read_text(fp) for name in ("Getenv", "LookupEnv"))
                )
                env_files = [fp for fp in env_files if _has_needle(fp)]
                shell_files = [fp for fp in shell_files if _has_needle(fp)]
                html_targets = [fp for fp in html_targets if _has_needle(fp)]

            if py_files or self.config.settings.sources:
                from code_map.parsers.python_ast import extract_python_facts

                _merge_guarded(
                    "python",
                    extract_python_facts,
                    py_files,
                    self.root,
                    self.cache,
                    self.config,
                    mode=mode,
                    all_py_files=discovered.py_files if mode == "find" else None,
                )
            if js_files or (mode == "check" and html_targets):
                from code_map.parsers.javascript import extract_js_facts

                _merge_guarded(
                    "javascript",
                    extract_js_facts,
                    js_files,
                    js_non_vendor,
                    html_targets,
                    self.root,
                    self.cache,
                    self.config,
                    mode=mode,
                    include_enclosing_fn=include_enclosing,
                    route_literals=route_literals,
                    hono_files=hono_files,
                    axios_imports=axios_imports,
                    http_imports=http_imports,
                )
            if ts_files:
                from code_map.parsers.typescript import extract_ts_facts

                _merge_guarded(
                    "typescript",
                    extract_ts_facts,
                    ts_files,
                    self.root,
                    self.cache,
                    self.config,
                    include_enclosing_fn=include_enclosing,
                    route_literals=route_literals,
                    hono_files=hono_files,
                    axios_imports=axios_imports,
                    http_imports=http_imports,
                )
            if go_files:
                from code_map.parsers.go_lang import extract_go_facts

                _merge_guarded("go", extract_go_facts, go_files, self.root, self.cache)
            if mode == "find":
                pom_files = [fp for fp in discovered.all_files if Path(fp).name == "pom.xml"]
                if pom_files:
                    from code_map.parsers.java_spring import maven_entries

                    for fp in pom_files:
                        facts.maven.extend(maven_entries(self.cache.read_text(fp), rel_path(fp, self.root)))
            if discovered.java_files or discovered.spring_config_files:
                from code_map.parsers.java_spring import extract_java_facts

                _merge_guarded(
                    "java_spring",
                    extract_java_facts,
                    discovered.java_files,
                    discovered.spring_config_files,
                    self.root,
                    self.cache,
                    self.config,
                    resource_files=discovered.other_files,
                    include_webclient=mode == "find",
                )
            if html_targets:
                from code_map.parsers.html_templates import extract_html_facts

                _merge_guarded("html", extract_html_facts, html_targets, self.root, self.cache, self.config, mode=mode)
            if env_files or shell_files:
                from code_map.parsers.env_shell import extract_env_shell_facts

                _merge_guarded("env_shell", extract_env_shell_facts, env_files, shell_files, self.root, self.cache)

        if facts.routes:
            seen_routes: set[tuple[str, str, str, int, str, int]] = set()
            deduped = []
            for r in facts.routes:
                key = (r.method, r.path, r.file, r.line, r.service, r.order)
                if key not in seen_routes:
                    seen_routes.add(key)
                    deduped.append(r)
            facts.routes = deduped

        if self.cache.diagnostics:
            seen_diag = set(facts.diagnostics)
            for diag in self.cache.diagnostics:
                rel_diag = (
                    replace(diag, file=rel_path(diag.file, self.root))
                    if diag.file and Path(diag.file).is_absolute()
                    else diag
                )
                if rel_diag not in seen_diag:
                    seen_diag.add(rel_diag)
                    facts.diagnostics.append(rel_diag)
        return facts

    def extract_sql(
        self, query: str = "", *, limit: int = DEFAULT_OUTPUT_LIMIT, case_sensitive: bool = False,
    ) -> dict[str, Any]:
        """Inventory SQL statements found in project files and source literals."""
        from code_map.parsers.sql import iter_sql

        self.cache.clear()
        snippets = iter_sql(self._discover(), self.root, self.cache)
        if query:
            needle = query if case_sensitive else query.casefold()
            snippets = (
                item for item in snippets
                if any(needle in (value if case_sensitive else value.casefold())
                       for value in (item.sql, item.file, item.kind, item.lang))
            )
        items = sorted(snippets, key=lambda item: (item.file, item.line, item.end_line))
        shown = items[:limit] if limit else items
        result: dict[str, Any] = {
            "total": len(items),
            "by_lang": dict(sorted(Counter(item.lang for item in items).items())),
            "by_kind": dict(sorted(Counter(item.kind for item in items).items())),
            "items": [asdict(item) for item in shown],
        }
        if query:
            result["filter"] = query
        if len(shown) < len(items):
            result["truncated"] = len(items) - len(shown)
        return result

    def outline(self, filepath: str) -> dict[str, Any]:
        """Return compact structural outline (symbols + line ranges) for a file."""
        self.cache.clear()
        p = Path(filepath)
        abs_path = p if p.is_absolute() else self.root / filepath
        if not abs_path.is_file():
            return {"file": filepath, "error": "not found", "items": []}
        rel = rel_path(abs_path, self.root)
        lines = self.cache.read_lines(str(abs_path))
        parser_fallback = False
        if rel.endswith(".py"):
            from code_map.parsers.python_ast import outline_python

            items = outline_python(abs_path, self.cache, route_label_fn=_combined_route_label)
        elif rel.endswith(".vue"):
            from code_map.parsers.typescript import outline_ts_react
            from code_map.parsers.vue_sfc import vue_script_lines

            items = outline_ts_react(vue_script_lines(self.cache.read_text(str(abs_path))))
        elif rel.endswith(HTML_EXTS + JSP_EXTS):
            from code_map.parsers.html_templates import outline_html

            items = outline_html(lines, templ=rel.endswith(".templ"))
        elif rel.endswith(TS_EXTS):
            from code_map.frameworks.nextjs import nextjs_route_path
            from code_map.frameworks.node_web import (
                _maybe_imports_framework,
                _maybe_raw_http_server,
                outline_node_routes,
            )
            from code_map.parsers.typescript import outline_ts_react

            rpath = nextjs_route_path(rel, self.config.api_prefixes) or ""
            items = outline_ts_react(lines, route_path=rpath)
            if not rpath:
                src = self.cache.read_text(str(abs_path))
                if _maybe_imports_framework(src) or _maybe_raw_http_server(src):
                    items.extend(outline_node_routes(rel, src, self.cache.read_js(str(abs_path))))
                    items.sort(key=lambda item: item.start_line)
        elif rel.endswith(JVM_EXTS):
            from code_map.parsers.java_spring import (
                index_kotlin_string_constants,
                kotlin_mapping_imports,
                outline_java,
            )

            imports = None
            if (
                rel.endswith(".kt") and any("Mapping" in line for line in lines)
                and any(line.lstrip().startswith("import ") for line in lines)
            ):
                constants = index_kotlin_string_constants(self._discover().java_files, self.cache)
                imports = kotlin_mapping_imports(lines, constants)
            items = outline_java(lines, mapping_imports=imports)
        elif rel.endswith(".go"):
            from code_map.parsers.go_lang import outline_go

            items = outline_go(lines)
        elif rel.endswith(".sql"):
            from code_map.parsers.sql import outline_sql

            items = outline_sql(self.cache.read_text(str(abs_path)))
        else:
            from code_map.frameworks.nextjs import nextjs_route_path
            from code_map.frameworks.node_web import (
                _maybe_imports_framework,
                _maybe_raw_http_server,
                outline_node_routes,
            )

            rpath = nextjs_route_path(rel, self.config.api_prefixes) or ""
            if rpath:
                from code_map.parsers.typescript import outline_ts_react

                items = outline_ts_react(lines, route_path=rpath)
            else:
                from code_map.parsers.javascript import outline_js

                items = outline_js(lines)
                src = self.cache.read_text(str(abs_path))
                if _maybe_imports_framework(src) or _maybe_raw_http_server(src):
                    items.extend(outline_node_routes(rel, src, self.cache.read_js(str(abs_path))))
                    items.sort(key=lambda item: item.start_line)
            parser_fallback = not rpath and not rel.endswith(JS_EXTS)
        return {
            "file": rel,
            "total_lines": len(lines),
            "items": [it.to_dict() for it in items],
            **({"parser_fallback": "javascript"} if parser_fallback else {}),
        }

    def check(self, *, min_confidence: str = "low", hotspots: bool = False) -> dict[str, Any]:
        """Run all cross-layer contract checks."""
        from code_map.checkers.config_env import check_config_and_env
        from code_map.checkers.wiring import check_wiring
        from code_map.core.plugins import discover_contract_checkers

        self.cache.clear()
        nested_repos = find_nested_git_repos(self.root)
        if nested_repos:
            return {
                "coverage": {
                    "route_paths": 0,
                    "checked_requests": 0,
                    "matched_paths": 0,
                    "unresolved_origins": 0,
                },
                "unresolved_routes": [],
                "duplicate_routes": [],
                "unmapped_fetches": [],
                "method_mismatches": [],
                "cross_port_fetches": [],
                "unresolved_api_origins": [],
                "unresolved_api_wrappers": [],
                "proxied_fetches": [],
                "external_api_requests": [],
                "missing_onclick_handlers": {},
                "missing_dom_ids": {},
                "unused_window_handlers": {},
                "unknown_setting_reads": [],
                "unused_settings": [],
                "unused_env_example": [],
                "undeclared_env_reads": [],
                "suspected_setting_typos": {},
                "duplicate_helpers": {},
                "nested_git_repos": nested_repos,
                "skipped": "nested_git_repos",
                "diagnostics": [],
            }
        discovered = self._discover()
        facts = self._collect_facts(discovered, mode="check")
        wiring = check_wiring(facts, self.config, min_confidence=min_confidence)
        cfg_env = check_config_and_env(facts, discovered, self.cache, self.config)

        checkers, plugin_diags = discover_contract_checkers()
        facts.diagnostics.extend(plugin_diags)
        plugin_findings: list[dict[str, Any]] = []
        for checker in checkers:
            cname = getattr(checker, "rule_id", type(checker).__name__)
            try:
                for item in checker.check(facts, discovered, self.root, self.cache, self.config):
                    entry: dict[str, Any] = {
                        "rule_id": item.rule_id,
                        "severity": item.severity,
                        "message": item.message,
                    }
                    if item.location is not None:
                        entry["location"] = item.location.to_dict()
                    if item.meta:
                        entry["meta"] = item.meta
                    plugin_findings.append(entry)
            except Exception as exc:
                facts.diagnostics.append(
                    Diagnostic(
                        code="CHECKER_ERROR",
                        severity="warning",
                        message=f"{cname} failed: {type(exc).__name__}: {exc}",
                        producer=cname,
                    )
                )

        out: dict[str, Any] = {
            **wiring,
            **cfg_env,
            "nested_git_repos": nested_repos,
            "diagnostics": [d.to_dict() for d in facts.diagnostics],
        }
        if plugin_findings:
            out["plugin_findings"] = plugin_findings
        if hotspots:
            from code_map.core.hotspots import git_change_counts

            counts = git_change_counts(self.root)
            out["hotspots"] = [
                {"file": path, "commits": count}
                for path, count in sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))[:20]
            ]
        return out

    def trace(
        self,
        start: str,
        *,
        to: str = "",
        max_depth: int = 4,
        direction: str = "downstream",
    ) -> dict[str, Any]:
        """Trace multi-hop call chains or shortest path between two symbols/routes."""
        from code_map.core.graph import build_call_graph, shortest_path, walk_chain

        self.cache.clear()
        discovered = self._discover()
        facts = self._collect_facts(discovered, mode="trace")
        graph = build_call_graph(facts, discovered, self.root, self.cache)

        starts = graph.resolve(start)
        if not starts:
            out: dict[str, Any] = {"start": start, "error": f"target not found in call graph: {start}"}
            if to:
                out["to"] = to
            return out

        if to:
            ends = graph.resolve(to)
            if not ends:
                return {"start": start, "to": to, "error": f"target not found in call graph: {to}"}
            best: list[dict[str, Any]] | None = None
            for s in starts:
                for e in ends:
                    cand = shortest_path(graph, s, e, max_depth=max(max_depth, 1))
                    if cand is not None and (best is None or len(cand) < len(best)):
                        best = cand
            return {"start": start, "to": to, "found": best is not None, "path": best or []}

        primary = "upstream" if direction == "upstream" else "downstream"
        result = {
            "start": start,
            "direction": direction,
            "max_depth": max_depth,
            "chains": [walk_chain(graph, nid, max_depth=max_depth, direction=primary) for nid in starts],
        }
        if direction == "both":
            result["upstream_chains"] = [
                walk_chain(graph, nid, max_depth=max_depth, direction="upstream") for nid in starts
            ]
        return result

    def doctor(self) -> dict[str, Any]:
        """Inspect project discovery, active adapters/plugins, config, cache, and diagnostics."""
        from code_map.core.plugins import discover_contract_checkers, discover_framework_adapters

        self.cache.clear()
        discovered = self._discover()
        diagnostics: list[Diagnostic] = []

        detected: list[str] = []
        for adapter in self._adapters_for(discovered):
            name = getattr(adapter, "name", type(adapter).__name__)
            try:
                if adapter.detect(discovered, self.cache):
                    detected.append(name)
            except Exception as exc:
                diagnostics.append(
                    Diagnostic(
                        code="ADAPTER_ERROR",
                        severity="warning",
                        message=f"{name}.detect failed: {type(exc).__name__}: {exc}",
                        producer=name,
                    )
                )

        ext_adapters, a_diags = discover_framework_adapters()
        ext_checkers, c_diags = discover_contract_checkers()
        diagnostics.extend(a_diags)
        diagnostics.extend(c_diags)

        for ext_adapter in ext_adapters:
            name = getattr(ext_adapter, "name", type(ext_adapter).__name__)
            try:
                if ext_adapter.detect(discovered, self.cache):
                    detected.append(name)
            except Exception as exc:
                diagnostics.append(
                    Diagnostic(
                        code="ADAPTER_ERROR",
                        severity="warning",
                        message=f"{name}.detect failed: {type(exc).__name__}: {exc}",
                        producer=name,
                    )
                )

        for diag in self.cache.diagnostics:
            rel_diag = (
                replace(diag, file=rel_path(diag.file, self.root))
                if diag.file and Path(diag.file).is_absolute()
                else diag
            )
            diagnostics.append(rel_diag)

        cache_path = getattr(self.cache, "_parse_cache", None)
        cache_entries = 0
        if cache_path is not None and cache_path.is_dir():
            cache_entries = sum(1 for p in cache_path.iterdir() if p.name.startswith("js-") and p.suffix == ".json")

        return {
            "version": __version__,
            "python_version": ".".join(str(x) for x in sys.version_info[:3]),
            "root": str(self.root),
            "config": {
                "source": str(self.config.source) if self.config.source else "defaults",
                "output_limit": self.config.output_limit,
                "max_file_bytes": self.config.max_file_bytes,
            },
            "files": {
                "total": len(discovered.all_files),
                "python": len(discovered.py_files),
                "py_tests": len(discovered.py_test_files),
                "js": len(discovered.js_files),
                "ts": len(discovered.ts_files),
                "ts_tests": len(discovered.ts_test_files),
                "go": len(discovered.go_files),
                "java_kotlin": len(discovered.java_files),
                "html": len(discovered.html_files),
                "jsp": len(discovered.jsp_files),
                "spring_config": len(discovered.spring_config_files),
                "env": len(discovered.env_files),
                "shell": len(discovered.shell_files),
                "docs": len(discovered.doc_files),
            },
            "skipped_oversized": discovered.skipped_oversized,
            "detected_frameworks": detected,
            "plugins": {
                "framework_adapters": [getattr(a, "name", type(a).__name__) for a in ext_adapters],
                "contract_checkers": [getattr(c, "rule_id", type(c).__name__) for c in ext_checkers],
            },
            "parse_cache": {
                "enabled": cache_path is not None,
                "path": str(cache_path) if cache_path is not None else "",
                "entries": cache_entries,
            },
            "diagnostics": [d.to_dict() for d in diagnostics],
        }

    def check_docs(self, doc_files: list[str] | None = None) -> dict[str, Any]:
        """Check backticked names, paths, routes, and #dom_ids in project documentation."""
        from code_map.checkers.docs import check_docs as _run_check_docs

        self.cache.clear()
        discovered = self._discover()
        facts = self._collect_facts(discovered, mode="docs")
        return _run_check_docs(self.root, self.cache, discovered, facts, self.config, doc_files=doc_files)

    def _scan_text(
        self,
        needle: str,
        files: list[str],
        limit: int = DEFAULT_OUTPUT_LIMIT,
        text_pat: re.Pattern[str] | None = None,
        case_sensitive: bool = False,
    ) -> list[dict[str, Any]]:
        out: list[dict[str, Any]] = []
        for fp in files:
            text = self.cache.read_text(fp)
            if not (needle in text if case_sensitive else needle in text.lower()):
                continue
            rel = rel_path(fp, self.root)
            for lineno, line in enumerate(self.cache.read_lines(fp), 1):
                matched = (
                    bool(text_pat.search(line))
                    if text_pat is not None
                    else (needle in line if case_sensitive else needle in line.lower())
                )
                if matched:
                    out.append({"file": rel, "line": lineno, "text": line.strip()[:140]})
                    if limit > 0 and len(out) >= limit:
                        return out
        return out

    def _scan_tests(
        self,
        needle: str,
        test_files: list[str],
        limit: int,
        text_pat: re.Pattern[str] | None = None,
        case_sensitive: bool = False,
    ) -> tuple[list[dict[str, Any]], int]:
        out: list[dict[str, Any]] = []
        for fp in test_files:
            text = self.cache.read_text(fp)
            if not (needle in text if case_sensitive else needle in text.lower()):
                continue
            rel = rel_path(fp, self.root)
            first, hits = 0, 0
            for lineno, line in enumerate(self.cache.read_lines(fp), 1):
                matched = (
                    bool(text_pat.search(line))
                    if text_pat is not None
                    else (needle in line if case_sensitive else needle in line.lower())
                )
                if matched:
                    hits += 1
                    first = first or lineno
            if hits:
                out.append({"file": rel, "line": first, "hits": hits})
        out.sort(key=lambda x: (-x["hits"], x["file"]))
        total = len(out)
        return (out if limit <= 0 else out[:limit]), total

    def find(
        self,
        query: str,
        limit: int | None = None,
        exact: bool = False,
        case_sensitive: bool = False,
        kinds: list[str] | tuple[str, ...] | None = None,
    ) -> dict[str, Any]:
        """Trace a query across backend, frontend, settings, env, tests, and docs."""
        return self.find_many([query], limit=limit, exact=exact, case_sensitive=case_sensitive, kinds=kinds)[0]

    def find_many(
        self,
        queries: list[str],
        limit: int | None = None,
        exact: bool = False,
        case_sensitive: bool = False,
        kinds: list[str] | tuple[str, ...] | None = None,
    ) -> list[dict[str, Any]]:
        """Trace multiple queries sharing discovery, file cache, and extracted facts."""
        self.cache.clear()
        if limit is None:
            limit = self.config.output_limit
        has_valid = any(len(q.strip()) >= MIN_QUERY_LEN for q in queries)
        discovered: DiscoveredFiles | None = None
        facts: LayerFacts | None = None
        static_settings: set[str] | None = None
        if has_valid:
            discovered = self._discover()
            needles, has_slash = self._query_needles(queries)
            routes_only = kinds and set(kinds) == {"route"} and all(q.startswith("/") for q in queries)
            facts = self._collect_facts(
                discovered, mode="routes" if routes_only else "find", needles=None if has_slash else needles,
            )
            if self.config.settings.sources and not routes_only:
                from code_map.parsers.python_ast import extract_static_setting_keys

                static_settings, _ = extract_static_setting_keys(self.root, self.cache, self.config)
            else:
                static_settings = set()

        out: list[dict[str, Any]] = []
        for q in queries:
            if len(q.strip()) < MIN_QUERY_LEN:
                out.append(
                    {
                        "query": q,
                        "error": f"query too short (min {MIN_QUERY_LEN} chars): every file would match",
                    }
                )
            else:
                out.append(
                    self._find_inner(
                        q,
                        limit=limit,
                        exact=exact,
                        case_sensitive=case_sensitive,
                        kinds=kinds,
                        discovered=discovered,
                        facts=facts,
                        static_settings=static_settings,
                    )
                )
        return out

    def _find_inner(
        self,
        query: str,
        limit: int = DEFAULT_OUTPUT_LIMIT,
        exact: bool = False,
        case_sensitive: bool = False,
        kinds: list[str] | tuple[str, ...] | None = None,
        discovered: DiscoveredFiles | None = None,
        facts: LayerFacts | None = None,
        static_settings: set[str] | None = None,
    ) -> dict[str, Any]:
        q = query.lower()
        needle = query if case_sensitive else q
        dotted = _DOTTED_PAT.fullmatch(query)
        if exact:
            from code_map.parsers.common import exact_text_pattern

            text_pat = exact_text_pattern(query, case_sensitive=case_sensitive)
        else:
            text_pat = None
        if discovered is None:
            discovered = self._discover()
        if facts is None:
            facts = self._collect_facts(discovered, mode="find")
        if static_settings is None:
            if self.config.settings.sources:
                from code_map.parsers.python_ast import extract_static_setting_keys

                static_settings, _ = extract_static_setting_keys(self.root, self.cache, self.config)
            else:
                static_settings = set()

        def _match(cand: str) -> bool:
            if case_sensitive:
                return cand == query if exact else query in cand
            cl = cand.lower()
            return cl == q if exact else q in cl

        def _rank(cand: str) -> int:
            if cand == query:
                return 0
            if cand.lower() == q:
                return 1
            return 2

        path_matches: set[str] = set()
        matched_templates: set[str] = set()
        path_query = None
        if query.startswith("/"):
            from code_map.frameworks.common import (
                RouteMatcher,
                match_route_methods,
                normalize_api_path,
                route_match_key,
            )

            path_query = normalize_api_path(needle)
            path_matches.add(path_query)
            if "{}" not in path_query:
                templates: dict[str, set[str]] = defaultdict(set)
                for route in facts.routes:
                    key = route_match_key(route.path, route.norm)
                    templates[key if case_sensitive else key.lower()].add(route.norm if case_sensitive else route.norm.lower())
                matched_templates = match_route_methods(path_query, {key: {key} for key in templates}) or set()
                for key in matched_templates:
                    path_matches.update(templates[key])

        def _path_match(path: str) -> bool:
            return (path if case_sensitive else path.lower()) in path_matches

        routes = []
        for route in facts.routes:
            path = route.path if case_sensitive else route.path.lower()
            norm = route.norm if case_sensitive else route.norm.lower()
            if path == needle:
                match = "literal"
            elif norm == path_query:
                match = "normalized"
            elif matched_templates and route_match_key(route.path, norm) in matched_templates:
                match = "template"
            elif _match(route.path) or _match(route.norm):
                match = "text"
            else:
                continue
            routes.append({**route.to_dict(), "match": match})
        routes.sort(key=lambda r: (min(_rank(r["path"]), _rank(r["norm"])), r["file"], r["line"]))
        if query.startswith("/") and kinds and set(kinds) == {"route"}:
            return {"query": query, "routes": routes, "truncated": {}}

        py_files = [
            fp
            for fp in discovered.py_files
            if (needle in self.cache.read_text(fp) if case_sensitive else needle in self.cache.read_text(fp).lower())
        ]
        searchable_web_files = (
            discovered.html_files
            + discovered.js_non_vendor_files
            + discovered.ts_files
            + discovered.jsp_files
        )
        web_files = [
            fp
            for fp in searchable_web_files
            if (needle in self.cache.read_text(fp) if case_sensitive else needle in self.cache.read_text(fp).lower())
        ]
        if dotted and (discovered.java_files or discovered.java_test_files):
            from code_map.parsers.java_spring import jvm_dotted_call_pattern

            jvm_call = jvm_dotted_call_pattern(query, case_sensitive=case_sensitive)
        else:
            jvm_call = None

        def _jvm_candidate(source: str, searchable: str) -> bool:
            return needle in searchable or bool(jvm_call and jvm_call.search(source))

        java_files = []
        for fp in discovered.java_files:
            source = self.cache.read_text(fp)
            if _jvm_candidate(source, source if case_sensitive else source.lower()):
                java_files.append(fp)
        for fp in discovered.java_test_files:
            source = self.cache.read_text(fp)
            searchable = source if case_sensitive else source.lower()
            if not _jvm_candidate(source, searchable):
                continue
            # A short query such as "get" matches dozens of *Test stems. Index symbols
            # only when the file name itself is the query; the [tests] section still lists hits.
            stem = Path(fp).stem
            stem_hit = stem == query if case_sensitive else stem.lower() == q
            if dotted or stem_hit or "StepVerifier" in source or f"`{needle}`" in searchable:
                java_files.append(fp)

        go_files = [
            fp
            for fp in discovered.go_files
            if (needle in self.cache.read_text(fp) if case_sensitive else needle in self.cache.read_text(fp).lower())
        ]

        # Settings (if configured via [settings].sources or Spring application.{properties,yml})
        known_settings = static_settings | facts.config_defs
        matched_keys = sorted(
            (k for k in known_settings if _match(k)),
            key=lambda k: (_rank(k), k),
        )
        settings_uses: dict[str, list[dict[str, Any]]] = {}
        settings_decl: dict[str, list[dict[str, Any]]] = defaultdict(list)
        settings_web: dict[str, list[dict[str, Any]]] = defaultdict(list)
        if matched_keys:
            spring_properties = []
            if discovered.spring_config_files:
                from code_map.parsers.java_spring import spring_yaml_key_lines

                for fp in discovered.spring_config_files:
                    if fp.endswith(".properties"):
                        spring_properties.append(fp)
                        continue
                    rel = rel_path(fp, self.root)
                    key_lines = spring_yaml_key_lines(self.cache.read_lines(fp))
                    for key in matched_keys:
                        settings_decl[key].extend({"file": rel, "line": line} for line in key_lines.get(key, ()))
            read_locs: set[tuple[str, int]] = set()
            for k in matched_keys:
                if k in facts.config_reads:
                    settings_uses[k] = facts.config_reads[k]
                    for u in facts.config_reads[k]:
                        read_locs.add((u["file"], u["line"]))
                qpat = re.compile(r"""["']""" + re.escape(k) + r"""["']|^\s*""" + re.escape(k) + r"""\s*:\s*\S""")
                wpat = re.compile(r"""(?<![\w-])""" + re.escape(k) + r"""(?![\w-])""")
                prop_pat = re.compile(r"""^\s*""" + re.escape(k) + r"""\s*[=:]""")
                for fp in py_files:
                    rel = rel_path(fp, self.root)
                    for lineno, line in enumerate(self.cache.read_lines(fp), 1):
                        if (rel, lineno) not in read_locs and qpat.search(line):
                            settings_decl[k].append({"file": rel, "line": lineno})
                for fp in spring_properties:
                    rel = rel_path(fp, self.root)
                    for lineno, line in enumerate(self.cache.read_lines(fp), 1):
                        if prop_pat.search(line):
                            settings_decl[k].append({"file": rel, "line": lineno})
                for fp in web_files:
                    rel = rel_path(fp, self.root)
                    for lineno, line in enumerate(self.cache.read_lines(fp), 1):
                        if wpat.search(line):
                            settings_web[k].append({"file": rel, "line": lineno})

        web_rel_set = {rel_path(fp, self.root) for fp in web_files}
        trace_routes = path_query is not None and (kinds is None or {"route", "caller"} <= set(kinds))
        routes_by_key: dict[str, list[RouteDef]] = defaultdict(list)
        if trace_routes:
            for route in facts.routes:
                if not route.mount_unresolved:
                    routes_by_key[route_match_key(route.path, route.norm)].append(route)
        route_key_matcher = RouteMatcher({key: {key} for key in routes_by_key}) if trace_routes else None
        traces: dict[tuple[str, str], dict[str, Any]] = {}

        def _route_trace(call: ApiCall) -> dict[str, Any]:
            if call.origin_dynamic:
                return {"status": "unresolved_origin"}
            if not call.is_relative or call.host or call.raw.startswith("//"):
                return {"status": "explicit_origin"}
            if not call.method or call.unresolved_arguments:
                return {"status": "unresolved_request"}
            signature = (call.method, call.norm)
            if signature not in traces:
                assert route_key_matcher is not None
                keys = route_key_matcher.match(call.norm) or ()
                candidates = [
                    {**route.to_dict(), "match": "normalized" if call.norm == key else "template"}
                    for key in sorted(keys)
                    for route in routes_by_key[key]
                    if any(method.strip().upper() in (call.method.upper(), "ANY") for method in route.method.split(","))
                ]
                status = "ambiguous" if len(candidates) > 1 else "matched" if candidates else "no_match"
                traces[signature] = {"status": status, "candidates": candidates}
            return traces[signature]

        def _with_enclosing_fn(call: ApiCall) -> ApiCall:
            if call.enclosing_fn or not call.file.endswith(JS_TS_EXTS):
                return call
            from code_map.parsers.javascript import js_fn_at

            fn = js_fn_at(str(self.root / call.file), call.line, self.cache)
            return replace(call, enclosing_fn=fn) if fn else call

        fetches: list[dict[str, Any]] = []
        owned_fetches: list[dict[str, Any]] = []
        for f in facts.api_calls:
            if f.norm and (_match(f.raw) or _match(f.norm) or _path_match(f.norm)):
                result = _with_enclosing_fn(f).to_dict()
                if trace_routes and f.via not in ("ref", "path_ref"):
                    result["route_trace"] = _route_trace(f)
                fetches.append(result)
            elif f.via == "call":
                if f.wrapper and _match(f.wrapper):
                    owned_fetches.append(_with_enclosing_fn(f).to_dict())
                elif f.file in web_rel_set:
                    resolved = _with_enclosing_fn(f)
                    if (resolved.enclosing_fn if case_sensitive else resolved.enclosing_fn.lower()) == needle:
                        owned_fetches.append(resolved.to_dict())
        fetches.sort(key=lambda f: (min(_rank(f["raw"]), _rank(f["norm"])), f["file"], f["line"]))
        owned_fetches.sort(key=lambda f: (f["file"], f["line"]))
        fetches.extend(owned_fetches if limit <= 0 else owned_fetches[:limit])

        onclicks: dict[str, list[dict[str, Any]]] = {
            fn: [loc.to_dict() for loc in locs]
            for fn, locs in sorted(facts.event_refs.items(), key=lambda kv: (_rank(kv[0]), kv[0]))
            if _match(fn)
        }

        dom_ids: dict[str, list[dict[str, Any]]] = defaultdict(list)
        seen_dom: set[tuple[str, str, int]] = set()
        dom_keys = sorted(
            (
                el_id
                for el_id in set(facts.dom_defs) | set(facts.dom_refs)
                if _match(f"#{el_id}" if query.startswith("#") else el_id)
            ),
            key=lambda k: (_rank(k), k),
        )
        for el_id in dom_keys:
            for source_map in (facts.dom_defs, facts.dom_refs):
                for loc in source_map.get(el_id, ()):
                    sig = (el_id, loc.file, loc.line)
                    if sig not in seen_dom:
                        seen_dom.add(sig)
                        dom_ids[el_id].append(loc.to_dict())

        includes = [
            inc
            for inc in facts.template_includes
            if _match(inc["name"])
        ]

        py_path_refs: list[dict[str, Any]] = []
        if query.startswith("/"):
            route_locs = {(r["file"], r["line"]) for r in routes}
            for fp in py_files:
                rel = rel_path(fp, self.root)
                for lineno, line in enumerate(self.cache.read_lines(fp), 1):
                    line_hit = (
                        bool(text_pat.search(line))
                        if text_pat is not None
                        else (needle in line if case_sensitive else needle in line.lower())
                    )
                    if line_hit and (rel, lineno) not in route_locs:
                        py_path_refs.append({"file": rel, "line": lineno})

        env_hits: dict[str, dict[str, list[dict[str, Any]]]] = {}
        env_keys = sorted(
            (
                k
                for k in set(facts.env_reads) | set(facts.env_decls) | set(facts.env_sh)
                if _match(k)
            ),
            key=lambda k: (_rank(k), k),
        )
        for k in env_keys:
            env_hits[k] = {
                "reads": [loc.to_dict() for loc in facts.env_reads.get(k, [])],
                "example": [loc.to_dict() for loc in facts.env_decls.get(k, [])],
                "sh": [loc.to_dict() for loc in facts.env_sh.get(k, [])],
            }

        from code_map.parsers.common import sub_limit

        sub_lim = sub_limit(limit, 15)
        covered_all: set[tuple[str, int]] = {(x["file"], x["line"]) for x in py_path_refs}
        if web_files:
            from code_map.parsers.javascript import find_js_symbols

            js_res = find_js_symbols(
                query,
                web_files,
                self.root,
                self.cache,
                limit=limit,
                exclude_keys=set(matched_keys) | set(dom_ids.keys()) | set(onclicks.keys()),
                exact=exact,
                case_sensitive=case_sensitive,
                covered_locs=covered_all,
                api_prefixes=self.config.api_prefixes,
            )
        else:
            js_res = {"definitions": [], "calls": [], "str_refs": [], "props": [], "obj_keys": [], "truncated": {}}
        if py_files:
            from code_map.parsers.python_ast import find_python_symbols

            py_res = find_python_symbols(
                query,
                py_files,
                self.root,
                self.cache,
                limit=limit,
                exclude_dict_keys=set(matched_keys),
                exact=exact,
                case_sensitive=case_sensitive,
                covered_locs=covered_all,
            )
        else:
            py_res = {
                "definitions": [],
                "calls": [],
                "attrs": [],
                "const_refs": [],
                "dict_keys": [],
                "args": [],
                "strings": [],
                "imports": [],
                "sql_refs": [],
                "truncated": {},
            }
        outbound = [
            call for call in facts.webclient
            if any(_match(call.get(key, "")) for key in ("template", "uri", "base_url", "base_ref"))
        ]
        maven = [
            entry for entry in facts.maven
            if _match(entry["name"]) or any(
                _match(src) for paths in entry.get("source_roots", {}).values() for src in paths
            )
        ]
        if java_files:
            from code_map.parsers.java_spring import find_java_symbols

            java_res = find_java_symbols(
                query,
                java_files,
                self.root,
                self.cache,
                limit=limit,
                exact=exact,
                case_sensitive=case_sensitive,
                covered_locs=covered_all,
            )
        else:
            java_res = {"definitions": [], "calls": [], "imports": [], "truncated": {}}
        if go_files:
            from code_map.parsers.go_lang import find_go_symbols

            go_res = find_go_symbols(
                query, go_files, self.root, self.cache, limit,
                exact=exact, case_sensitive=case_sensitive, covered_locs=covered_all,
            )
        else:
            go_res = {"definitions": [], "calls": [], "imports": [], "truncated": {}}
        need_text_layers = kinds is None or "text" in kinds
        if need_text_layers:
            test_files = discovered.all_test_files
            if any("receiver" in call for call in java_res["calls"]):
                test_files = discovered.py_test_files + discovered.ts_test_files + discovered.go_test_files
            tests_list, tests_total = self._scan_tests(
                needle,
                test_files,
                limit=sub_lim,
                text_pat=text_pat,
                case_sensitive=case_sensitive,
            )
            other_hits = self._scan_text(
                needle,
                discovered.other_files,
                limit=sub_lim,
                text_pat=text_pat,
                case_sensitive=case_sensitive,
            )
        else:
            tests_list, tests_total = [], 0
            other_hits = []

        py_path_total = len(py_path_refs)
        py_path_capped = py_path_refs if limit <= 0 else py_path_refs[:limit]

        truncated: dict[str, int] = {}
        if py_path_total > len(py_path_capped):
            truncated["py_path_refs"] = py_path_total - len(py_path_capped)
        if limit > 0:
            if len(owned_fetches) > limit:
                truncated["fetches"] = len(owned_fetches) - limit
            for key, entries in (("webclient", outbound), ("maven", maven)):
                if len(entries) > limit:
                    truncated[key] = len(entries) - limit
                    del entries[limit:]
        truncated.update(js_res.get("truncated") or {})
        truncated.update(py_res.get("truncated") or {})
        truncated.update(java_res.get("truncated") or {})
        truncated.update(go_res.get("truncated") or {})

        res: dict[str, Any] = {
            "query": query,
            "py_path_refs": py_path_capped,
            "settings_uses": settings_uses,
            "settings_decl": {k: settings_decl[k] for k in matched_keys if settings_decl.get(k)},
            "settings_web": dict(settings_web),
            "routes": routes,
            "maven": maven,
            "webclient": outbound,
            "fetches": fetches,
            "onclicks": onclicks,
            "dom_ids": dict(dom_ids),
            "includes": includes,
            "js": js_res,
            "python": py_res,
            "java": java_res,
            "go": go_res,
            "tests": tests_list,
            "env": env_hits,
            "other": other_hits,
            "truncated": truncated,
        }
        if tests_total > 0:
            res["tests_total"] = tests_total

        res["text"] = (
            self._scan_text(
                needle,
                py_files + web_files + java_files + go_files,
                limit=limit,
                text_pat=text_pat,
                case_sensitive=case_sensitive,
            )
            if need_text_layers and (not _IDENT_QUERY_PAT.fullmatch(query) or not _has_structured(res))
            else []
        )

        # Remove python.strings lines already explained by another section
        if py_res.get("strings"):
            other_locs = set(_iter_locs({k: v for k, v in res.items() if k != "python"}))
            other_locs.update(_iter_locs({k: v for k, v in py_res.items() if k != "strings"}))
            py_res["strings"] = [x for x in py_res["strings"] if (x["file"], x["line"]) not in other_locs]

        # Dotted fallback (`obj.attr` -> `attr`)
        if (
            dotted and len(dotted[1]) >= MIN_QUERY_LEN and not _has_structured(res)
            and dotted[1].lower() not in _FILE_EXTS
        ):
            sub = self._find_inner(
                dotted[1],
                limit=limit,
                exact=exact,
                case_sensitive=case_sensitive,
                kinds=kinds,
                discovered=discovered,
                facts=facts,
                static_settings=static_settings,
            )
            sub["query"] = query
            sub["note"] = (
                f"no symbol named '{query}': showing '{dotted[1]}' "
                f"(filter by '{query.rsplit('.', 1)[0]}' yourself)"
            )
            return sub

        # Unclassified lines (comments, docstrings, HTML text) for 100% recall
        res["unclassified"] = []
        if need_text_layers and not res["text"]:
            covered_all.update(_iter_locs(res))
            unc: list[dict[str, Any]] = []
            unc_total = 0
            for fp in py_files + web_files + java_files + go_files:
                rel = rel_path(fp, self.root)
                for lineno, line in enumerate(self.cache.read_lines(fp), 1):
                    if (rel, lineno) in covered_all:
                        continue
                    matched = (
                        bool(text_pat.search(line))
                        if text_pat is not None
                        else (needle in line if case_sensitive else needle in line.lower())
                    )
                    if matched:
                        unc_total += 1
                        if limit <= 0 or len(unc) < sub_lim:
                            unc.append({"file": rel, "line": lineno, "text": line.strip()[:140]})
            if unc_total:
                res["unclassified"] = unc
                res["unclassified_total"] = unc_total

        return res
