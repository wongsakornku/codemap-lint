"""Core orchestration engine for outline, cross-layer find, contract check, and docs check."""
from __future__ import annotations

import re
from collections import defaultdict
from pathlib import Path
from typing import Any

from code_map.checkers.config_env import check_config_and_env
from code_map.checkers.docs import check_docs as _run_check_docs
from code_map.checkers.wiring import check_wiring
from code_map.config import load_config
from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig
from code_map.discovery import discover_files, find_nested_git_repos, rel_path
from code_map.frameworks.common import match_route_methods, normalize_api_path, route_match_key
from code_map.frameworks.fastapi import FastAPIAdapter, fastapi_route_label
from code_map.frameworks.flask import FlaskAdapter, flask_route_label
from code_map.frameworks.go_web import GoWebAdapter
from code_map.frameworks.nextjs import NextJSAdapter, nextjs_route_path
from code_map.frameworks.node_web import NodeWebAdapter
from code_map.frameworks.spring import SpringBootAdapter
from code_map.frameworks.tanstack import TanStackStartAdapter
from code_map.frameworks.vite import ViteAdapter
from code_map.parsers.env_shell import extract_env_shell_facts
from code_map.parsers.go_lang import extract_go_facts, find_go_symbols, outline_go
from code_map.parsers.html_templates import extract_html_facts, outline_html
from code_map.parsers.java_spring import (
    extract_java_facts,
    find_java_symbols,
    index_kotlin_string_constants,
    jvm_dotted_call_pattern,
    kotlin_mapping_imports,
    maven_entries,
    outline_java,
    spring_yaml_key_lines,
)
from code_map.parsers.javascript import (
    extract_js_facts,
    find_js_symbols,
    imported_axios_clients,
    imported_http_wrappers,
    outline_js,
)
from code_map.parsers.js_source import LiteralPositions
from code_map.parsers.python_ast import (
    exact_text_pattern,
    extract_python_facts,
    extract_static_setting_keys,
    find_python_symbols,
    outline_python,
)
from code_map.parsers.typescript import extract_ts_facts, outline_ts_react
from code_map.parsers.vue_sfc import vue_script_lines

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

    def __init__(self, root: Path, config: ProjectConfig | None = None) -> None:
        self.root = root.resolve()
        self.config = config if config is not None else load_config(self.root)
        self.cache = FileCache()
        self.framework_adapters = (
            FastAPIAdapter(), FlaskAdapter(), NextJSAdapter(), SpringBootAdapter(), NodeWebAdapter(), GoWebAdapter(),
            ViteAdapter(), TanStackStartAdapter(),
        )

    def _discover(self) -> DiscoveredFiles:
        return discover_files(self.root, self.config)

    def _collect_facts(self, discovered: DiscoveredFiles, *, mode: str = "check") -> LayerFacts:
        facts = LayerFacts()
        route_literals: dict[str, LiteralPositions] = {}
        hono_files: set[str] = set()
        for adapter in self.framework_adapters:
            if mode != "docs" and isinstance(adapter, NodeWebAdapter):
                facts.merge(adapter.extract_facts(
                    discovered, self.root, self.cache, self.config, route_literals=route_literals, hono_files=hono_files,
                ))
            elif mode != "docs" and isinstance(adapter, (ViteAdapter, TanStackStartAdapter)):
                facts.merge(adapter.extract_facts(
                    discovered, self.root, self.cache, self.config, route_literals=route_literals,
                ))
            else:
                facts.merge(adapter.extract_facts(discovered, self.root, self.cache, self.config))
        html_and_jsp = discovered.html_files + discovered.jsp_files
        if mode == "docs":
            if discovered.js_files:
                facts.merge(
                    extract_js_facts(
                        discovered.js_files,
                        discovered.js_non_vendor_files,
                        html_and_jsp,
                        self.root,
                        self.cache,
                        self.config,
                        mode="docs",
                    )
                )
            if html_and_jsp:
                facts.merge(extract_html_facts(html_and_jsp, self.root, self.cache, self.config, mode="docs"))
        else:
            include_enclosing = mode == "find"
            axios_imports = imported_axios_clients(
                discovered.ts_files + discovered.js_non_vendor_files, self.root, self.cache,
            )
            http_imports = imported_http_wrappers(
                discovered.ts_files + discovered.js_non_vendor_files, self.root, self.cache, self.config.http_wrappers,
            )
            if discovered.py_files:
                facts.merge(extract_python_facts(discovered.py_files, self.root, self.cache, self.config))
            if discovered.js_files or (mode == "check" and html_and_jsp):
                facts.merge(
                    extract_js_facts(
                        discovered.js_files,
                        discovered.js_non_vendor_files,
                        html_and_jsp,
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
                )
            if discovered.ts_files:
                facts.merge(
                    extract_ts_facts(
                        discovered.ts_files,
                        self.root,
                        self.cache,
                        self.config,
                        include_enclosing_fn=include_enclosing,
                        route_literals=route_literals,
                        hono_files=hono_files,
                        axios_imports=axios_imports,
                        http_imports=http_imports,
                    )
                )
            if discovered.go_files:
                facts.merge(extract_go_facts(discovered.go_files, self.root, self.cache))
            if mode == "find":
                for fp in discovered.all_files:
                    if Path(fp).name == "pom.xml":
                        facts.maven.extend(maven_entries(self.cache.read_text(fp), rel_path(fp, self.root)))
            if discovered.java_files or discovered.spring_config_files:
                facts.merge(
                    extract_java_facts(
                        discovered.java_files,
                        discovered.spring_config_files,
                        self.root,
                        self.cache,
                        self.config,
                        resource_files=discovered.other_files,
                        include_webclient=mode == "find",
                    )
                )
            if html_and_jsp:
                facts.merge(extract_html_facts(html_and_jsp, self.root, self.cache, self.config, mode=mode))
            if discovered.env_files or discovered.shell_files:
                facts.merge(extract_env_shell_facts(discovered.env_files, discovered.shell_files, self.root, self.cache))

        if facts.routes:
            seen_routes: set[tuple[str, str, str, int, str, int]] = set()
            deduped = []
            for r in facts.routes:
                key = (r.method, r.path, r.file, r.line, r.service, r.order)
                if key not in seen_routes:
                    seen_routes.add(key)
                    deduped.append(r)
            facts.routes = deduped
        return facts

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
            items = outline_python(abs_path, self.cache, route_label_fn=_combined_route_label)
        elif rel.endswith(".vue"):
            items = outline_ts_react(vue_script_lines(self.cache.read_text(str(abs_path))))
        elif rel.endswith((".html", ".htm", ".jinja", ".jinja2", ".jsp", ".jspx", ".gohtml", ".tmpl", ".templ")):
            items = outline_html(lines, templ=rel.endswith(".templ"))
        elif rel.endswith((".ts", ".tsx", ".jsx", ".cts", ".mts")):
            rpath = nextjs_route_path(rel, self.config.api_prefixes) or ""
            items = outline_ts_react(lines, route_path=rpath)
        elif rel.endswith((".java", ".kt")):
            imports = None
            if (
                rel.endswith(".kt") and any("Mapping" in line for line in lines)
                and any(line.lstrip().startswith("import ") for line in lines)
            ):
                constants = index_kotlin_string_constants(self._discover().java_files, self.cache)
                imports = kotlin_mapping_imports(lines, constants)
            items = outline_java(lines, mapping_imports=imports)
        elif rel.endswith(".go"):
            items = outline_go(lines)
        else:
            rpath = nextjs_route_path(rel, self.config.api_prefixes) or ""
            items = outline_ts_react(lines, route_path=rpath) if rpath else outline_js(lines)
            parser_fallback = not rpath and not rel.endswith((".js", ".mjs", ".cjs"))
        return {
            "file": rel,
            "total_lines": len(lines),
            "items": [it.to_dict() for it in items],
            **({"parser_fallback": "javascript"} if parser_fallback else {}),
        }

    def check(self) -> dict[str, Any]:
        """Run all cross-layer contract checks."""
        self.cache.clear()
        discovered = self._discover()
        facts = self._collect_facts(discovered, mode="check")
        wiring = check_wiring(facts, self.config)
        cfg_env = check_config_and_env(facts, discovered, self.cache, self.config)
        return {**wiring, **cfg_env, "nested_git_repos": find_nested_git_repos(self.root)}

    def check_docs(self, doc_files: list[str] | None = None) -> dict[str, Any]:
        """Check backticked names, paths, routes, and #dom_ids in project documentation."""
        self.cache.clear()
        discovered = self._discover()
        facts = self._collect_facts(discovered, mode="docs")
        return _run_check_docs(self.root, self.cache, discovered, facts, self.config, doc_files=doc_files)

    def _scan_text(
        self,
        needle: str,
        files: list[str],
        limit: int = 40,
        text_pat: re.Pattern[str] | None = None,
        case_sensitive: bool = False,
    ) -> list[dict[str, Any]]:
        out: list[dict[str, Any]] = []
        for fp in files:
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
    ) -> dict[str, Any]:
        """Trace a query across backend, frontend, settings, env, tests, and docs."""
        return self.find_many([query], limit=limit, exact=exact, case_sensitive=case_sensitive)[0]

    def find_many(
        self,
        queries: list[str],
        limit: int | None = None,
        exact: bool = False,
        case_sensitive: bool = False,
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
            facts = self._collect_facts(discovered, mode="find")
            static_settings, _ = extract_static_setting_keys(self.root, self.cache, self.config)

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
                        discovered=discovered,
                        facts=facts,
                        static_settings=static_settings,
                    )
                )
        return out

    def _find_inner(
        self,
        query: str,
        limit: int = 40,
        exact: bool = False,
        case_sensitive: bool = False,
        discovered: DiscoveredFiles | None = None,
        facts: LayerFacts | None = None,
        static_settings: set[str] | None = None,
    ) -> dict[str, Any]:
        q = query.lower()
        needle = query if case_sensitive else q
        dotted = _DOTTED_PAT.fullmatch(query)
        text_pat = exact_text_pattern(query, case_sensitive=case_sensitive) if exact else None
        if discovered is None:
            discovered = self._discover()
        if facts is None:
            facts = self._collect_facts(discovered, mode="find")
        if static_settings is None:
            static_settings, _ = extract_static_setting_keys(self.root, self.cache, self.config)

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

        py_files = [
            fp
            for fp in discovered.py_files
            if (needle in self.cache.read_text(fp) if case_sensitive else needle in self.cache.read_text(fp).lower())
        ]
        web_files = [
            fp
            for fp in discovered.web_files
            if (needle in self.cache.read_text(fp) if case_sensitive else needle in self.cache.read_text(fp).lower())
        ]
        jvm_call = jvm_dotted_call_pattern(query, case_sensitive=case_sensitive) if dotted else None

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

        path_matches: set[str] = set()
        if query.startswith("/"):
            path_query = normalize_api_path(needle)
            path_matches.add(path_query)
            if "{}" not in path_query:
                templates: dict[str, set[str]] = defaultdict(set)
                for route in facts.routes:
                    key = route_match_key(route.path, route.norm)
                    templates[key if case_sensitive else key.lower()].add(route.norm if case_sensitive else route.norm.lower())
                path_matches.update(match_route_methods(path_query, templates) or ())

        def _path_match(path: str) -> bool:
            return (path if case_sensitive else path.lower()) in path_matches

        routes = sorted(
            (
                r.to_dict()
                for r in facts.routes
                if _match(r.path) or _match(r.norm) or _path_match(r.norm)
            ),
            key=lambda r: (min(_rank(r["path"]), _rank(r["norm"])), r["file"], r["line"]),
        )
        fetches: list[dict[str, Any]] = []
        owned_fetches: list[dict[str, Any]] = []
        for f in facts.api_calls:
            if f.norm and (_match(f.raw) or _match(f.norm) or _path_match(f.norm)):
                fetches.append(f.to_dict())
            elif f.via == "call" and (
                (f.wrapper and _match(f.wrapper))
                or (f.enclosing_fn if case_sensitive else f.enclosing_fn.lower()) == needle
            ):
                owned_fetches.append(f.to_dict())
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

        sub_lim = 0 if limit <= 0 else (15 if limit == 40 else limit)
        covered_all: set[tuple[str, int]] = {(x["file"], x["line"]) for x in py_path_refs}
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
        java_res = (
            find_java_symbols(
                query,
                java_files,
                self.root,
                self.cache,
                limit=limit,
                exact=exact,
                case_sensitive=case_sensitive,
                covered_locs=covered_all,
            )
            if java_files
            else {"definitions": [], "calls": [], "imports": [], "truncated": {}}
        )
        go_res = find_go_symbols(
            query, go_files, self.root, self.cache, limit,
            exact=exact, case_sensitive=case_sensitive, covered_locs=covered_all,
        )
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
        other_files = [
            fp
            for fp in discovered.other_files
            if (needle in self.cache.read_text(fp) if case_sensitive else needle in self.cache.read_text(fp).lower())
        ]
        other_hits = self._scan_text(
            needle,
            other_files,
            limit=sub_lim,
            text_pat=text_pat,
            case_sensitive=case_sensitive,
        )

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
            if not _IDENT_QUERY_PAT.fullmatch(query) or not _has_structured(res)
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
        if not res["text"]:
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
