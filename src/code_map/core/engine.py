"""Core orchestration engine for outline, cross-layer find, contract check, and docs check."""
from __future__ import annotations

import hashlib
import json
import posixpath
import re
import sys
from collections import Counter, defaultdict
from collections.abc import Sequence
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
    ROBOT_EXTS,
    TS_EXTS,
)
from code_map.core.models import (
    ApiCall,
    Diagnostic,
    DiscoveredFiles,
    LayerFacts,
    OutlineItem,
    ProjectConfig,
    RouteDef,
)
from code_map.discovery import discover_files, find_nested_git_repos, is_robot_artifact, rel_path

if TYPE_CHECKING:
    from code_map.core.diff_scope import DiffScope
    from code_map.parsers.js_source import LiteralPositions

MIN_QUERY_LEN = 3

ERROR_KEYS: tuple[str, ...] = (
    "unknown_setting_reads",
    "unmapped_fetches",
    "method_mismatches",
    "cross_port_fetches",
    "missing_onclick_handlers",
    "missing_dom_ids",
    "doc_issues",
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
_FILE_EXTS = frozenset({"py", "js", "mjs", "ts", "tsx", "html", "htm", "css", "md", "json", "sh", "sql", "txt", "toml", "db", "env", "go", "gohtml", "tmpl", "templ", "vue", "rs"})
_IDENT_QUERY_PAT = re.compile(r"[A-Za-z0-9_./:#$-]+")

OUTLINE_DETAILS: tuple[str, ...] = ("structure", "signatures", "docs")
_SIGNATURE_OUTLINE_KINDS: frozenset[str] = frozenset(
    {
        "class", "interface", "struct", "type", "enum",
        "fn", "method", "route", "component", "table", "view",
        "function", "protocol", "trait",
    }
)
_CALLABLE_OUTLINE_KINDS: frozenset[str] = frozenset({"fn", "method", "function"})
_DIRECTIVE_DOC_PAT = re.compile(r"^(?:eslint-disable|@param\b|@returns?\b|@throws?\b|@type\b|@deprecated\b|nolint\b|TODO\b|FIXME\b|XXX\b|type:\s|noqa\b)", re.I)


def _cap_outline_text(text: str, limit: int = 140) -> str:
    return text if len(text) <= limit else text[: limit - 3] + "..."


def _find_balanced_paren_end(snippet: str, open_pos: int) -> int:
    depth = 0
    in_quote: str | None = None
    i = open_pos
    while i < len(snippet):
        ch = snippet[i]
        if in_quote is not None:
            if ch == "\\" and i + 1 < len(snippet):
                i += 2
                continue
            if ch == in_quote:
                in_quote = None
        else:
            if ch in ("'", '"', "`"):
                in_quote = ch
            elif ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
                if depth == 0:
                    return i
        i += 1
    return -1


def _extract_decl_signature(lines: list[str], start_line: int) -> str:
    """Extract a balanced parameter list (and optional return type) from 1-3 declaration lines."""
    idx = max(0, start_line - 1)
    if idx >= len(lines):
        return ""
    snippet = " ".join(line.strip() for line in lines[idx : idx + 3])
    search_from = 0
    if snippet.startswith("func"):
        rest = snippet[4:]
        stripped_rest = rest.lstrip()
        if stripped_rest.startswith("("):
            recv_open = len(snippet) - len(stripped_rest)
            recv_close = _find_balanced_paren_end(snippet, recv_open)
            if recv_close >= 0:
                search_from = recv_close + 1
    open_pos = snippet.find("(", search_from)
    if open_pos < 0:
        return ""
    # Do not scan past a body opener that precedes any parameter list.
    brace_before = snippet.find("{", search_from)
    if 0 <= brace_before < open_pos:
        return ""
    close_pos = _find_balanced_paren_end(snippet, open_pos)
    if close_pos < 0:
        return ""
    sig = snippet[open_pos : close_pos + 1]
    tail = snippet[close_pos + 1 :]
    for sep in ("{", "=>", ";"):
        pos = tail.find(sep)
        if pos >= 0:
            tail = tail[:pos]
    tail = tail.strip()
    if tail and not tail.startswith("="):
        # Avoid capturing full expression bodies on single-line functions.
        ret = " ".join(tail.split())
        if len(ret) <= 60:
            sig = f"{sig} {ret}"
    return _cap_outline_text(" ".join(sig.split()))


def _clean_doc_line(raw: str) -> str:
    text = raw.strip()
    if text.startswith("/**"):
        text = text[3:].strip()
    elif text.startswith("/*"):
        text = text[2:].strip()
    if text.endswith("*/"):
        text = text[:-2].strip()
    text = text.lstrip("*/ ").strip()
    if not text or _DIRECTIVE_DOC_PAT.match(text):
        return ""
    return text


def _extract_cstyle_doc(lines: list[str], start_line: int) -> str:
    """Extract the first summary line from an immediately preceding JSDoc or // comment block."""
    idx = start_line - 2
    while idx >= 0:
        stripped = lines[idx].strip()
        if not stripped:
            return ""
        if stripped.startswith("@"):
            idx -= 1
            continue
        if stripped.startswith("#["):
            idx -= 1
            continue
        break
    if idx < 0:
        return ""
    stripped = lines[idx].strip()
    if stripped.endswith("*/"):
        block: list[str] = []
        j = idx
        while j >= 0:
            line = lines[j].strip()
            block.append(line)
            if "/*" in line:
                break
            j -= 1
        block.reverse()
        if block and block[0].startswith(("/**", "/*")):
            for raw in block:
                cleaned = _clean_doc_line(raw)
                if cleaned:
                    return _cap_outline_text(cleaned)
        return ""
    if stripped.startswith("//"):
        comment_lines: list[str] = []
        j = idx
        while j >= 0 and lines[j].strip().startswith("//"):
            comment_lines.append(lines[j].strip())
            j -= 1
        comment_lines.reverse()
        for raw in comment_lines:
            cleaned = _clean_doc_line(raw)
            if cleaned:
                return _cap_outline_text(cleaned)
    return ""


def _apply_outline_detail(
    items: list[OutlineItem],
    lines: list[str],
    detail: str,
    *,
    is_python: bool = False,
    compact: bool = False,
) -> list[OutlineItem]:
    if detail == "structure":
        return items
    out: list[OutlineItem] = []
    for it in items:
        if detail == "signatures":
            if compact and it.kind == "const":
                continue
            if not compact and it.kind not in _SIGNATURE_OUTLINE_KINDS:
                continue
        if not is_python:
            sig = it.signature
            doc = it.doc
            if not sig and it.kind in _CALLABLE_OUTLINE_KINDS:
                sig = _extract_decl_signature(lines, it.start_line)
            if detail == "docs" and not doc:
                doc = _extract_cstyle_doc(lines, it.start_line)
            if sig != it.signature or doc != it.doc:
                it = replace(it, signature=sig, doc=doc)
        out.append(it)
    return out


def build_scan_coverage(
    files_scanned: int,
    skipped_oversized: int,
    diagnostics_count: int,
    *,
    unresolved_routes: int = 0,
    unresolved_origins: int = 0,
    unresolved_wrappers: int = 0,
    dynamic_sql: int = 0,
    unavailable_reason: str = "",
) -> dict[str, Any]:
    """Build structured coverage/honesty metadata describing scan completeness."""
    if unavailable_reason:
        return {"status": "unavailable", "reason": unavailable_reason}
    gaps: list[dict[str, Any]] = []
    if skipped_oversized > 0:
        gaps.append({
            "code": "skipped_oversized",
            "count": skipped_oversized,
            "detail": f"{skipped_oversized} file(s) exceeded max_file_bytes",
        })
    if diagnostics_count > 0:
        gaps.append({
            "code": "diagnostics",
            "count": diagnostics_count,
            "detail": f"{diagnostics_count} parse/adapter diagnostic(s)",
        })
    if unresolved_routes > 0:
        gaps.append({
            "code": "unresolved_routes",
            "count": unresolved_routes,
            "detail": f"{unresolved_routes} route mount/path unresolved",
        })
    if unresolved_origins > 0:
        gaps.append({
            "code": "unresolved_origins",
            "count": unresolved_origins,
            "detail": f"{unresolved_origins} request origin unresolved",
        })
    if unresolved_wrappers > 0:
        gaps.append({
            "code": "unresolved_wrappers",
            "count": unresolved_wrappers,
            "detail": f"{unresolved_wrappers} wrapper call(s) have unresolved arguments",
        })
    if dynamic_sql > 0:
        gaps.append({
            "code": "dynamic_sql",
            "count": dynamic_sql,
            "detail": f"{dynamic_sql} dynamic SQL statement(s)",
        })
    if gaps:
        return {"status": "partial", "files_scanned": files_scanned, "gaps": gaps}
    return {"status": "complete", "files_scanned": files_scanned}


def _route_methods_set(method: str) -> set[str]:
    return {m.strip().upper() for m in method.split(",") if m.strip()}


def _filter_discovered_for_sql(discovered: DiscoveredFiles, changed_rels: set[str], root: Path) -> DiscoveredFiles:
    def _keep(paths: list[str]) -> list[str]:
        return [fp for fp in paths if rel_path(fp, root) in changed_rels and Path(fp).is_file()]

    return DiscoveredFiles(
        other_files=_keep(discovered.other_files),
        go_files=_keep(discovered.go_files),
        rust_files=_keep(discovered.rust_files),
        js_non_vendor_files=_keep(discovered.js_non_vendor_files),
        ts_files=_keep(discovered.ts_files),
        py_files=_keep(discovered.py_files),
        java_files=_keep(discovered.java_files),
    )


def _normalize_path_filters(paths: Sequence[str] | None, root: Path) -> tuple[str, ...]:
    """Normalize repeatable --path entries into root-relative POSIX prefixes."""
    if not paths:
        return ()
    root_resolved = root.resolve()
    out: list[str] = []
    seen: set[str] = set()
    for raw in paths:
        entry = raw.strip()
        if not entry:
            continue
        p = Path(entry)
        norm = rel_path(p.resolve(), root_resolved) if p.is_absolute() else entry.replace("\\", "/")
        norm = posixpath.normpath(norm)
        while norm.startswith("./"):
            norm = norm[2:]
        norm = norm.rstrip("/")
        if not norm or norm == ".":
            return ()
        if norm not in seen:
            seen.add(norm)
            out.append(norm)
    return tuple(out)


def _matches_path_filters(rel: str, prefixes: tuple[str, ...]) -> bool:
    return not prefixes or any(rel == pref or rel.startswith(pref + "/") for pref in prefixes)


def _filter_discovered_by_paths(
    discovered: DiscoveredFiles,
    root: Path,
    prefixes: tuple[str, ...],
) -> DiscoveredFiles:
    if not prefixes:
        return discovered

    def _keep(paths: list[str]) -> list[str]:
        return [fp for fp in paths if _matches_path_filters(rel_path(fp, root), prefixes)]

    return DiscoveredFiles(
        py_files=_keep(discovered.py_files),
        py_test_files=_keep(discovered.py_test_files),
        html_files=_keep(discovered.html_files),
        js_files=_keep(discovered.js_files),
        js_non_vendor_files=_keep(discovered.js_non_vendor_files),
        ts_files=_keep(discovered.ts_files),
        ts_test_files=_keep(discovered.ts_test_files),
        java_files=_keep(discovered.java_files),
        java_test_files=_keep(discovered.java_test_files),
        go_files=_keep(discovered.go_files),
        go_test_files=_keep(discovered.go_test_files),
        rust_files=_keep(discovered.rust_files),
        rust_test_files=_keep(discovered.rust_test_files),
        jsp_files=_keep(discovered.jsp_files),
        spring_config_files=_keep(discovered.spring_config_files),
        css_files=_keep(discovered.css_files),
        env_files=_keep(discovered.env_files),
        shell_files=_keep(discovered.shell_files),
        doc_files=_keep(discovered.doc_files),
        robot_files=_keep(discovered.robot_files),
        other_files=_keep(discovered.other_files),
        all_files=_keep(discovered.all_files),
        skipped_oversized=[
            rel for rel in discovered.skipped_oversized if _matches_path_filters(rel, prefixes)
        ],
    )


def _config_cache_digest(config: ProjectConfig) -> str:
    """Deterministic SHA-256 digest of all ProjectConfig fields for cache keying."""

    def _normalize(obj: Any) -> Any:
        if isinstance(obj, Path):
            return str(obj)
        if isinstance(obj, set):
            return sorted(_normalize(v) for v in obj)
        if isinstance(obj, dict):
            return {str(k): _normalize(v) for k, v in sorted(obj.items(), key=lambda kv: str(kv[0]))}
        if isinstance(obj, (list, tuple)):
            return [_normalize(v) for v in obj]
        return obj

    payload = json.dumps(_normalize(asdict(config)), sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(payload.encode("utf-8", errors="surrogatepass")).hexdigest()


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
    return any(v for sec in ("js", "python", "java", "go", "rust", "robot") for k, v in (res.get(sec) or {}).items() if k != "truncated")


def _outline_web_hook_rows(facts: LayerFacts) -> dict[str, list[str]]:
    hooks: dict[str, set[str]] = {}
    for route in facts.routes:
        if route.file.endswith(".go"):
            suffix = " [unresolved mount]" if route.mount_unresolved else ""
            hooks.setdefault(route.file, set()).add(f"{route.method} {route.path}{suffix}")
    for call in facts.api_calls:
        if call.file.endswith(".templ") and call.via.startswith("hx-") and call.method:
            hooks.setdefault(call.file, set()).add(f"{call.via} -> {call.method} {call.raw}")
    return {file: sorted(rows) for file, rows in hooks.items()}


def _outline_routes_by_file(routes: Sequence[RouteDef]) -> dict[str, tuple[RouteDef, ...]]:
    by_file: dict[str, list[RouteDef]] = defaultdict(list)
    for route in routes:
        if route.file.endswith((".py", *JS_TS_EXTS)):
            by_file[route.file].append(route)
    return {
        file: tuple(sorted(dict.fromkeys(entries), key=lambda route: (route.line, route.method, route.path)))
        for file, entries in by_file.items()
    }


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
            from code_map.frameworks.rust_web import RustWebAdapter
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
                RustWebAdapter(),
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
        if discovered.rust_files:
            from code_map.frameworks.rust_web import RustWebAdapter

            adapters.append(RustWebAdapter())
        return tuple(adapters)

    def _discover(self) -> DiscoveredFiles:
        config = self.config
        cache_path = getattr(self.cache, "_parse_cache", None)
        if cache_path is not None:
            cache_dir = cache_path.resolve()
            if cache_dir != self.root and cache_dir.is_relative_to(self.root):
                rel_cache = cache_dir.relative_to(self.root).as_posix()
                config = replace(config, exclude=(*config.exclude, rel_cache))
        return discover_files(self.root, config)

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
        allow_facts_cache: bool = True,
    ) -> LayerFacts:
        from code_map.core.plugins import discover_framework_adapters

        ext_adapters, plugin_diags = discover_framework_adapters()
        can_cache = (
            self.cache._parse_cache is not None
            and needles is None
            and allow_facts_cache
            and self._framework_adapters is None
            and not ext_adapters
            and not plugin_diags
        )
        manifest_files: list[tuple[str, str]] = []
        manifest = None
        cfg_digest = ""
        if can_cache:
            assert self.cache._parse_cache is not None
            cache_dir_resolved = self.cache._parse_cache.resolve()
            seen_abs: set[str] = set()
            candidates: list[str] = list(discovered.all_files)
            for src_entry in self.config.settings.sources:
                p = Path(src_entry)
                resolved = p if p.is_absolute() else (self.root / src_entry)
                if resolved.is_file():
                    candidates.append(str(resolved))
            for fp in candidates:
                if fp in seen_abs:
                    continue
                if Path(fp).resolve().is_relative_to(cache_dir_resolved):
                    continue
                seen_abs.add(fp)
                manifest_files.append((rel_path(fp, self.root), fp))
            manifest_files.sort()
            cfg_digest = _config_cache_digest(self.config)
            cached = self.cache.load_facts(self.root, mode, cfg_digest, manifest_files)
            if cached is not None:
                return cached
            manifest = self.cache.snapshot_facts_inputs(manifest_files)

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
            if mode in ("check", "diff", "find", "trace") and adapter_name == "node_web":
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
            elif mode in ("check", "diff", "find", "trace") and adapter_name in ("vite", "tanstack", "nextjs"):
                _merge_guarded(
                    adapter_name,
                    adapter.extract_facts,
                    discovered,
                    self.root,
                    self.cache,
                    self.config,
                    route_literals=route_literals,
                )
            elif mode in ("trace", "diff") and adapter_name == "go_web":
                _merge_guarded(
                    adapter_name, adapter.extract_facts, discovered, self.root, self.cache, self.config, trace=True,
                )
            else:
                _merge_guarded(adapter_name, adapter.extract_facts, discovered, self.root, self.cache, self.config)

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
            rust_files = discovered.rust_files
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
                    txt = self.cache.lowercase_text(fp)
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
                rust_files = [fp for fp in rust_files if _has_needle(fp)]
                env_files = [fp for fp in env_files if _has_needle(fp)]
                shell_files = [fp for fp in shell_files if _has_needle(fp)]
                html_targets = [fp for fp in html_targets if _has_needle(fp)]

            parser_mode = "check" if mode == "diff" else mode
            if py_files or self.config.settings.sources:
                from code_map.parsers.python_ast import extract_python_facts

                _merge_guarded(
                    "python",
                    extract_python_facts,
                    py_files,
                    self.root,
                    self.cache,
                    self.config,
                    mode=parser_mode,
                    all_py_files=discovered.py_files if parser_mode == "find" else None,
                )
            if js_files or (parser_mode == "check" and html_targets):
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
                    mode=parser_mode,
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
            if rust_files:
                from code_map.parsers.rust_lang import extract_rust_facts

                _merge_guarded("rust", extract_rust_facts, rust_files, self.root, self.cache)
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

                _merge_guarded("html", extract_html_facts, html_targets, self.root, self.cache, self.config, mode=parser_mode)
            if env_files or shell_files:
                from code_map.parsers.env_shell import extract_env_shell_facts

                _merge_guarded("env_shell", extract_env_shell_facts, env_files, shell_files, self.root, self.cache)

        if discovered.robot_files and mode in ("check", "diff", "find", "trace"):
            from code_map.parsers.robot_wiring import extract_robot_facts

            _merge_guarded("robot", extract_robot_facts, discovered, self.root, self.cache)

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
        if manifest is not None:
            self.cache.save_facts(self.root, mode, cfg_digest, manifest_files, manifest, facts)
        return facts

    def extract_sql(
        self, query: str = "", *, limit: int = DEFAULT_OUTPUT_LIMIT, case_sensitive: bool = False,
    ) -> dict[str, Any]:
        """Inventory SQL statements found in project files and source literals."""
        from code_map.parsers.sql import iter_sql

        self.cache.clear()
        discovered = self._discover()
        snippets = iter_sql(discovered, self.root, self.cache)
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
        scan_cov = build_scan_coverage(
            len(discovered.all_files),
            len(discovered.skipped_oversized),
            len(self.cache.diagnostics),
            dynamic_sql=sum(1 for item in items if item.dynamic),
        )
        if scan_cov["status"] != "complete":
            result["scan_coverage"] = scan_cov
        return result

    def _outline_web_hooks(self, paths: list[str], discovered: DiscoveredFiles | None = None) -> dict[str, list[str]]:
        facts = LayerFacts()
        if any(path.endswith(".go") for path in paths):
            from code_map.frameworks.go_web import GoWebAdapter

            discovered = discovered if discovered is not None else self._discover()
            facts = GoWebAdapter().extract_facts(discovered, self.root, self.cache, self.config)
        templates = [path for path in paths if path.endswith(".templ")]
        if templates:
            from code_map.parsers.html_templates import extract_html_facts

            facts.merge(extract_html_facts(templates, self.root, self.cache, self.config, mode="find"))
        return _outline_web_hook_rows(facts)

    def _outline_project_routes(
        self, paths: list[str], discovered: DiscoveredFiles | None = None,
    ) -> dict[str, tuple[RouteDef, ...]]:
        from code_map.frameworks.fastapi import FastAPIAdapter
        from code_map.frameworks.node_web import NodeWebAdapter

        has_python_routers = any(
            path.endswith(".py") and "APIRouter" in self.cache.read_text(path) for path in paths
        )
        has_node_sources = any(path.endswith(JS_TS_EXTS) for path in paths)
        if not (has_python_routers or has_node_sources):
            return {}
        discovered = discovered if discovered is not None else self._discover()
        routes = []
        if has_python_routers:
            routes.extend(FastAPIAdapter().extract_facts(discovered, self.root, self.cache, self.config).routes)
        if has_node_sources:
            routes.extend(NodeWebAdapter().extract_facts(discovered, self.root, self.cache, self.config).routes)
        return _outline_routes_by_file(routes)

    def _outline_file(
        self,
        abs_path: Path,
        *,
        views: tuple[tuple[str, bool], ...],
        discovered: DiscoveredFiles | None = None,
        web_hooks: dict[str, list[str]] | None = None,
        routes: tuple[RouteDef, ...] = (),
    ) -> list[dict[str, Any]]:
        rel = rel_path(abs_path, self.root)
        lines = self.cache.read_lines(str(abs_path))
        parser_fallback = False
        is_python = rel.endswith(".py")
        compact_requested = any(compact for _, compact in views)
        details = tuple(detail for detail, _ in views)
        detailed = details[0]
        items_by_view = None
        route_literals: LiteralPositions = {}
        if is_python:
            from code_map.parsers.python_ast import outline_python

            labels: dict[int, list[str]] = defaultdict(list)
            for route in routes:
                if route.handler_line:
                    label = f"{route.method} {route.path}"
                    if label not in labels[route.handler_line]:
                        labels[route.handler_line].append(label)
            items = outline_python(
                abs_path, self.cache, route_label_fn=_combined_route_label, detail=detailed,
                include_emits=compact_requested, include_signatures=compact_requested,
                route_labels=labels,
            )
        elif rel.endswith(ROBOT_EXTS):
            from code_map.parsers.robot import outline_robot

            items_by_view = [outline_robot(str(abs_path), self.cache, detail) for detail in details]
        elif rel.endswith(".vue"):
            from code_map.parsers.typescript import outline_ts_react
            from code_map.parsers.vue_sfc import vue_script_lines

            vue_lines = vue_script_lines(self.cache.read_text(str(abs_path)))
            items = outline_ts_react(vue_lines)
        elif rel.endswith(HTML_EXTS + JSP_EXTS):
            from code_map.parsers.html_templates import outline_html_views

            items_by_view = outline_html_views(lines, templ=rel.endswith(".templ"), details=details)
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
                if routes or _maybe_imports_framework(src) or _maybe_raw_http_server(src):
                    items.extend(outline_node_routes(
                        rel, src, self.cache.read_js(str(abs_path)), route_literals, resolved=routes,
                    ))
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
                disc = discovered if discovered is not None else self._discover()
                constants = index_kotlin_string_constants(disc.java_files, self.cache)
                imports = kotlin_mapping_imports(lines, constants)
            items = outline_java(lines, mapping_imports=imports)
        elif rel.endswith(".go"):
            from code_map.parsers.go_lang import outline_go

            items = outline_go(lines, go=self.cache.read_go(str(abs_path)))
        elif rel.endswith(".rs"):
            from code_map.parsers.rust_lang import outline_rust

            items = outline_rust(lines, rs=self.cache.read_rust(str(abs_path)))
        elif rel.endswith(".sql"):
            from code_map.parsers.sql import outline_sql

            items = outline_sql(self.cache.read_text(str(abs_path)))
        elif rel.endswith(".css"):
            from code_map.parsers.css import outline_css_views

            items_by_view = outline_css_views(lines, details=details)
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
                if routes or _maybe_imports_framework(src) or _maybe_raw_http_server(src):
                    items.extend(outline_node_routes(
                        rel, src, self.cache.read_js(str(abs_path)), route_literals, resolved=routes,
                    ))
                    items.sort(key=lambda item: item.start_line)
            parser_fallback = not rpath and not rel.endswith(JS_EXTS)
        if items_by_view is None:
            items_by_view = [items] * len(views)

        results = []
        for (detail, compact), view_items in zip(views, items_by_view, strict=True):
            if not rel.endswith((*ROBOT_EXTS, ".css")):
                view_items = _apply_outline_detail(view_items, lines, detail, is_python=is_python, compact=compact)
                if is_python and detail == "structure" and compact_requested:
                    view_items = [replace(item, signature="", emits=()) for item in view_items]
            result = {
                "file": rel,
                "total_lines": len(lines),
                "items": [item.to_dict() for item in view_items],
                **({"parser_fallback": "javascript"} if parser_fallback else {}),
            }
            if compact and rel.endswith((*JS_TS_EXTS, ".vue")):
                from code_map.parsers.javascript import outline_js_hooks

                result["hooks"] = outline_js_hooks(
                    vue_lines if rel.endswith(".vue") else lines,
                    rel, str(abs_path), self.cache, self.config.api_prefixes, route_literals,
                )
            if compact and web_hooks and rel in web_hooks:
                result["hooks"] = web_hooks[rel]
            results.append(result)
        return results

    def outline(
        self,
        filepath: str,
        *,
        detail: str = "structure",
        limit: int = DEFAULT_OUTPUT_LIMIT,
        compact: bool = False,
        scope: DiffScope | None = None,
    ) -> dict[str, Any]:
        """Return compact structural outline (symbols + line ranges) for a file or directory."""
        return self.outline_views(filepath, views=((detail, compact),), limit=limit, scope=scope)[0]

    def outline_views(
        self,
        filepath: str,
        *,
        views: tuple[tuple[str, bool], ...],
        limit: int,
        scope: DiffScope | None = None,
    ) -> list[dict[str, Any]]:
        """Build detailed and compact results from the same discovery and file outlines."""
        for detail, _ in views:
            if detail not in OUTLINE_DETAILS:
                raise ValueError(f"unsupported outline detail: {detail!r}")
        views = tuple(("signatures" if compact else detail, compact) for detail, compact in views)
        self.cache.clear()
        compact_requested = any(compact for _, compact in views)
        p = Path(filepath)
        abs_path = p if p.is_absolute() else self.root / filepath
        if scope is not None:
            return self._outline_changes(abs_path, scope, views=views, limit=limit)
        if abs_path.is_file():
            if is_robot_artifact(abs_path):
                return [{
                    "file": rel_path(abs_path, self.root),
                    "total_lines": 0,
                    "items": [],
                    "skipped": "generated_robot_output",
                }] * len(views)
            hooks = self._outline_web_hooks([str(abs_path)]) if compact_requested else None
            routes = self._outline_project_routes([str(abs_path)])
            return self._outline_file(abs_path, views=views, web_hooks=hooks, routes=routes.get(rel_path(abs_path, self.root), ()))
        if abs_path.is_dir():
            abs_dir = abs_path.resolve()
            discovered = self._discover()
            app_pool = (
                discovered.py_files
                + discovered.js_non_vendor_files
                + discovered.ts_files
                + discovered.go_files
                + discovered.rust_files
                + discovered.java_files
                + discovered.html_files
                + discovered.jsp_files
                + discovered.robot_files
                + [fp for fp in discovered.other_files if fp.endswith(".sql")]
            )
            seen: set[str] = set()
            candidates: list[str] = []
            for fp in app_pool:
                if fp in seen:
                    continue
                if Path(fp).resolve().is_relative_to(abs_dir):
                    seen.add(fp)
                    candidates.append(fp)
            if not candidates:
                for fp in discovered.all_test_files:
                    if fp in seen:
                        continue
                    if Path(fp).resolve().is_relative_to(abs_dir):
                        seen.add(fp)
                        candidates.append(fp)
            candidates.sort(key=lambda fp: rel_path(fp, self.root))
            hooks = self._outline_web_hooks(candidates, discovered) if compact_requested else None
            routes = self._outline_project_routes(candidates, discovered)
            outlined = [[] for _ in views]
            for fp in candidates:
                entries = self._outline_file(
                    Path(fp), views=views, discovered=discovered, web_hooks=hooks,
                    routes=routes.get(rel_path(fp, self.root), ()),
                )
                for files, entry in zip(outlined, entries, strict=True):
                    if entry["items"] or entry.get("hooks"):
                        files.append(entry)
            rel_dir = "." if abs_dir == self.root else rel_path(abs_dir, self.root)
            results = []
            for (detail, _), files in zip(views, outlined, strict=True):
                shown = files[:limit] if limit else files
                result = {
                    "directory": rel_dir,
                    "detail": detail,
                    "files_scanned": len(candidates),
                    "total_files": len(files),
                    "files": shown,
                }
                if len(shown) < len(files):
                    result["truncated"] = len(files) - len(shown)
                results.append(result)
            return results
        return [{"file": filepath, "error": "not found", "items": []}] * len(views)

    def _outline_changes(
        self, target: Path, scope: DiffScope, *, views: tuple[tuple[str, bool], ...], limit: int,
    ) -> list[dict[str, Any]]:
        from code_map.core.diff_scope import DiffScope, outline_counterparts

        target = target.resolve()
        if not target.is_relative_to(self.root):
            return [{"file": str(target), "error": "outside project root", "items": []}] * len(views)
        entries = [
            entry for entry in scope.entries
            if any((self.root / entry[key]).is_relative_to(target) for key in ("file", "old_file") if key in entry)
        ]
        if not entries and not target.exists():
            return [{"file": rel_path(target, self.root), "error": "not found", "items": []}] * len(views)
        changed = {entry["file"] for entry in entries}
        related: set[str] = set()
        hooks = None
        routes = {}
        if changed:
            discovered = self._discover()
            live = self._collect_facts(discovered)
            routes = _outline_routes_by_file(live.routes)
            if any(compact for _, compact in views):
                hooks = _outline_web_hook_rows(live)
            related = outline_counterparts(self, DiffScope(scope.ref, entries), discovered, live)
        else:
            discovered = None
        visible = sorted(related)[:limit] if limit else sorted(related)
        outlined = [[] for _ in views]
        outline_exts = (".py", ".go", ".rs", ".sql", ".css", ".vue", *JS_TS_EXTS, *HTML_EXTS, *JSP_EXTS,
                        *JVM_EXTS, *ROBOT_EXTS)
        for rel in [*sorted(changed), *visible]:
            path = self.root / rel
            if (not path.is_symlink() and path.is_file() and path.resolve().is_relative_to(self.root)
                and rel.endswith(outline_exts) and not is_robot_artifact(path)
                and (not self.config.max_file_bytes or path.stat().st_size <= self.config.max_file_bytes)):
                entries = self._outline_file(path, views=views, discovered=discovered, web_hooks=hooks, routes=routes.get(rel, ()))
            else:
                entry: dict[str, Any] = {"file": rel, "items": [], "total_lines": 0}
                if not path.exists():
                    entry["deleted"] = True
                entries = [entry] * len(views)
            for files, entry in zip(outlined, entries, strict=True):
                files.append(entry)
        results = []
        for (detail, _), files in zip(views, outlined, strict=True):
            result = {
                "directory": "." if target == self.root else rel_path(target, self.root),
                "detail": detail,
                "files_scanned": len(files),
                "total_files": len(changed) + len(related),
                "files": files,
            }
            if len(related) > len(visible):
                result["truncated"] = len(related) - len(visible)
            results.append(result)
        return results

    def check(
        self, *, min_confidence: str = "low", hotspots: bool = False, include_scan_count: bool = False,
        scope: DiffScope | None = None,
    ) -> dict[str, Any]:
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
                "scan_coverage": build_scan_coverage(0, 0, 0, unavailable_reason="nested_git_repos"),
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
        scan_cov = build_scan_coverage(
            len(discovered.all_files),
            len(discovered.skipped_oversized),
            len(facts.diagnostics),
            unresolved_routes=len(wiring.get("unresolved_routes") or ()),
            unresolved_origins=len(wiring.get("unresolved_api_origins") or ()),
            unresolved_wrappers=len(wiring.get("unresolved_api_wrappers") or ()),
        )
        if scan_cov["status"] != "complete":
            out["scan_coverage"] = scan_cov
        if include_scan_count:
            out["files_scanned"] = scan_cov["files_scanned"]
        if scope is not None:
            from code_map.core.diff_scope import scope_check

            scope_check(self, scope, discovered, facts, out)
        return out

    def diff(
        self,
        ref: str = "",
        *,
        min_confidence: str = "low",
        limit: int = DEFAULT_OUTPUT_LIMIT,
    ) -> dict[str, Any]:
        """Compute cross-layer blast radius for git changes (vs HEAD or REF)."""
        from collections import deque

        from code_map.checkers.wiring import check_wiring
        from code_map.core.graph import build_call_graph
        from code_map.core.hotspots import git_diff_files
        from code_map.frameworks.common import RouteMatcher, route_match_key
        from code_map.parsers.sql import iter_sql

        diff_info = git_diff_files(self.root, ref)
        if diff_info.get("error"):
            return {
                "ref": diff_info["ref"],
                "error": diff_info["error"],
                "scan_coverage": build_scan_coverage(
                    0, 0, 0, unavailable_reason=diff_info.get("reason", "git_unavailable"),
                ),
            }

        changed_files: list[dict[str, str]] = diff_info["files"]
        target_ref: str = diff_info["ref"]
        changed_set: set[str] = set()
        for entry in changed_files:
            changed_set.add(entry["file"])
            if old_file := entry.get("old_file"):
                changed_set.add(old_file)

        self.cache.clear()
        discovered = self._discover()
        facts = self._collect_facts(discovered, mode="diff")
        wiring = check_wiring(facts, self.config, min_confidence=min_confidence)
        graph = build_call_graph(facts, discovered, self.root, self.cache)

        # 1. Routes defined in changed files
        routes_in_changed_defs: list[RouteDef] = sorted(
            (r for r in facts.routes if r.file in changed_set),
            key=lambda r: (r.file, r.line, r.method, r.path),
        )
        routes_in_changed: list[dict[str, Any]] = []
        changed_routes_by_key: dict[str, list[RouteDef]] = defaultdict(list)
        for r in routes_in_changed_defs:
            item: dict[str, Any] = {
                "method": r.method,
                "path": r.path,
                "file": r.file,
                "line": r.line,
            }
            if r.handler:
                item["handler"] = r.handler
            routes_in_changed.append(item)
            if not r.mount_unresolved:
                key = route_match_key(r.path, r.norm)
                changed_routes_by_key[key].append(r)

        # 2. Callers impacted by changed routes
        changed_route_key_matcher = (
            RouteMatcher({k: {k} for k in changed_routes_by_key}) if changed_routes_by_key else None
        )
        impacted_callers_all: list[dict[str, Any]] = []
        api_dependents_by_changed_file: dict[str, set[str]] = defaultdict(set)
        if changed_route_key_matcher is not None:
            for call in facts.api_calls:
                if not call.norm or call.via == "path_ref":
                    continue
                matched_keys = changed_route_key_matcher.match(call.norm)
                if not matched_keys:
                    continue
                call_method = (call.method or "").upper()
                matching_routes = [
                    r
                    for key in matched_keys
                    for r in changed_routes_by_key[key]
                    if (
                        not call_method
                        or "ANY" in (r_methods := _route_methods_set(r.method))
                        or call_method in r_methods
                    )
                ]
                if not matching_routes:
                    continue
                in_changed = call.file in changed_set
                entry_c: dict[str, Any] = {
                    "method": call.method or "",
                    "path": call.norm,
                    "raw": call.raw,
                    "file": call.file,
                    "line": call.line,
                    "in_changed_file": in_changed,
                }
                if call.enclosing_fn:
                    entry_c["fn"] = call.enclosing_fn
                impacted_callers_all.append(entry_c)
                if not in_changed:
                    for r in matching_routes:
                        api_dependents_by_changed_file[r.file].add(call.file)
        impacted_callers_all.sort(
            key=lambda c: (1 if c["in_changed_file"] else 0, c["file"], c["line"], c["path"])
        )

        # 3. API calls made inside changed files
        all_routes_by_key: dict[str, list[RouteDef]] = defaultdict(list)
        all_route_keys: dict[str, set[str]] = {}
        for r in facts.routes:
            if not r.mount_unresolved:
                key = route_match_key(r.path, r.norm)
                all_routes_by_key[key].append(r)
                all_route_keys[key] = {key}
        all_route_matcher = RouteMatcher(all_route_keys) if all_route_keys else None

        calls_in_changed_all: list[dict[str, Any]] = []
        for call in sorted(facts.api_calls, key=lambda c: (c.file, c.line, c.norm, c.wrapper)):
            if call.file not in changed_set or call.via == "path_ref" or (not call.norm and not call.unresolved_arguments):
                continue
            targets: list[dict[str, Any]] = []
            if call.unresolved_arguments:
                status = "unresolved_wrapper"
            elif call.origin_dynamic:
                status = "unresolved_origin"
            elif all_route_matcher is not None:
                matched_keys = sorted(all_route_matcher.match(call.norm) or ())
                call_method = (call.method or "").upper()
                for key in matched_keys:
                    for r in all_routes_by_key[key]:
                        r_methods = _route_methods_set(r.method)
                        if not call_method or "ANY" in r_methods or call_method in r_methods:
                            t_entry: dict[str, Any] = {
                                "method": r.method,
                                "path": r.path,
                                "file": r.file,
                                "line": r.line,
                            }
                            if r.handler:
                                t_entry["handler"] = r.handler
                            targets.append(t_entry)
                            if len(targets) >= 5:
                                break
                    if len(targets) >= 5:
                        break
                status = "matched" if targets else "unmapped"
            else:
                status = "unmapped"
            call_entry: dict[str, Any] = {
                "method": call.method or "",
                "path": call.norm,
                "raw": call.raw,
                "file": call.file,
                "line": call.line,
                "status": status,
                "targets": targets,
            }
            if call.wrapper:
                call_entry["wrapper"] = call.wrapper
            if call.unresolved_arguments:
                call_entry["unresolved_arguments"] = list(call.unresolved_arguments)
            calls_in_changed_all.append(call_entry)

        # 4. Call-graph upstream impact (depth 2) per changed file
        nodes_by_file: dict[str, list[str]] = defaultdict(list)
        for nid, node in graph.nodes.items():
            if node.file in changed_set:
                nodes_by_file[node.file].append(nid)

        call_graph_impact: list[dict[str, Any]] = []
        for rel in sorted(changed_set):
            ext_deps: set[str] = set(api_dependents_by_changed_file.get(rel, ()))
            callers: list[dict[str, Any]] = []
            seen_callers: set[tuple[str, str, int, str, int]] = set()
            seed_ids = nodes_by_file.get(rel, [])
            visited: set[str] = set(seed_ids)
            queue: deque[tuple[str, int]] = deque((nid, 0) for nid in seed_ids)
            while queue:
                cur_id, depth = queue.popleft()
                if depth >= 2:
                    continue
                cur_node = graph.nodes.get(cur_id)
                target_label = cur_node.label if cur_node is not None else cur_id
                for edge in graph.incoming.get(cur_id, ()):
                    src_node = graph.nodes.get(edge.source)
                    if src_node is None:
                        continue
                    next_depth = depth + 1
                    if src_node.file and src_node.file not in changed_set:
                        ext_deps.add(src_node.file)
                        sig = (src_node.label, src_node.file, edge.line or src_node.line, edge.kind, next_depth)
                        if sig not in seen_callers:
                            seen_callers.add(sig)
                            callers.append({
                                "caller": src_node.label,
                                "file": src_node.file,
                                "line": edge.line or src_node.line,
                                "edge": edge.kind,
                                "target": target_label,
                                "depth": next_depth,
                            })
                    if edge.source not in visited:
                        visited.add(edge.source)
                        queue.append((edge.source, next_depth))
            if ext_deps or callers:
                callers.sort(key=lambda c: (c["depth"], c["file"], c["line"], c["caller"]))
                ext_list = sorted(ext_deps)
                call_graph_impact.append({
                    "file": rel,
                    "external_dependents": ext_list,
                    "hub": len(ext_list) >= 3,
                    "callers": callers,
                })
        call_graph_impact.sort(key=lambda item: (-len(item["external_dependents"]), item["file"]))

        # 5. SQL snippets in changed files that still exist on disk
        sql_discovered = _filter_discovered_for_sql(discovered, changed_set, self.root)
        sql_items_all = sorted(
            iter_sql(sql_discovered, self.root, self.cache),
            key=lambda item: (item.file, item.line, item.end_line),
        )
        dynamic_sql_count = sum(1 for item in sql_items_all if item.dynamic)

        # 6. Scoped wiring errors
        wiring_errors: dict[str, Any] = {}
        error_count = 0
        if wiring.get("unmapped_fetches"):
            wiring_errors["unmapped_fetches"] = wiring["unmapped_fetches"]
            error_count += len(wiring["unmapped_fetches"])
        if wiring.get("method_mismatches"):
            wiring_errors["method_mismatches"] = wiring["method_mismatches"]
            error_count += len(wiring["method_mismatches"])
        cross_port = [f for f in wiring.get("cross_port_fetches", ()) if f.get("file") in changed_set]
        if cross_port:
            wiring_errors["cross_port_fetches"] = cross_port
            error_count += len(cross_port)
        for key in ("missing_onclick_handlers", "missing_dom_ids"):
            filtered = {
                name: locs
                for name, locs in (wiring.get(key) or {}).items()
                if any(loc.get("file") in changed_set for loc in locs)
            }
            if filtered:
                wiring_errors[key] = filtered
                error_count += len(filtered)

        # 7. Apply output limits
        truncated: dict[str, int] = {}
        impacted_callers = impacted_callers_all
        calls_in_changed = calls_in_changed_all
        sql_shown = sql_items_all
        if limit > 0:
            if len(impacted_callers) > limit:
                truncated["impacted_callers"] = len(impacted_callers) - limit
                impacted_callers = impacted_callers[:limit]
            if len(calls_in_changed) > limit:
                truncated["calls_in_changed"] = len(calls_in_changed) - limit
                calls_in_changed = calls_in_changed[:limit]
            if len(sql_shown) > limit:
                truncated["sql_in_changed"] = len(sql_shown) - limit
                sql_shown = sql_shown[:limit]

        # 8. Coverage metadata (always included in --diff)
        scan_cov = build_scan_coverage(
            len(discovered.all_files),
            len(discovered.skipped_oversized),
            len(facts.diagnostics),
            unresolved_routes=len(wiring.get("unresolved_routes") or ()),
            unresolved_origins=len(wiring.get("unresolved_api_origins") or ()),
            unresolved_wrappers=len(wiring.get("unresolved_api_wrappers") or ()),
            dynamic_sql=dynamic_sql_count,
        )

        result: dict[str, Any] = {
            "ref": target_ref,
            "changed_files": changed_files,
            "routes_in_changed": routes_in_changed,
            "impacted_callers": impacted_callers,
            "calls_in_changed": calls_in_changed,
            "call_graph_impact": call_graph_impact,
            "sql_in_changed": [asdict(item) for item in sql_shown],
            "wiring_errors": wiring_errors,
            "wiring_error_count": error_count,
            "scan_coverage": scan_cov,
        }
        if truncated:
            result["truncated"] = truncated
        return result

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
        scan_cov = build_scan_coverage(
            len(discovered.all_files),
            len(discovered.skipped_oversized),
            len(facts.diagnostics),
            unresolved_routes=len(facts.unresolved_routes),
        )
        if not starts:
            out: dict[str, Any] = {"start": start, "error": f"target not found in call graph: {start}"}
            if to:
                out["to"] = to
            if scan_cov["status"] != "complete":
                out["scan_coverage"] = scan_cov
            return out

        if to:
            ends = graph.resolve(to)
            if not ends:
                err_out: dict[str, Any] = {"start": start, "to": to, "error": f"target not found in call graph: {to}"}
                if scan_cov["status"] != "complete":
                    err_out["scan_coverage"] = scan_cov
                return err_out
            best: list[dict[str, Any]] | None = None
            for s in starts:
                for e in ends:
                    cand = shortest_path(graph, s, e, max_depth=max(max_depth, 1))
                    if cand is not None and (best is None or len(cand) < len(best)):
                        best = cand
            path_out: dict[str, Any] = {"start": start, "to": to, "found": best is not None, "path": best or []}
            if scan_cov["status"] != "complete":
                path_out["scan_coverage"] = scan_cov
            return path_out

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
        if scan_cov["status"] != "complete":
            result["scan_coverage"] = scan_cov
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
            cache_entries = sum(
                1 for path in cache_path.iterdir()
                if path.name.startswith(
                    ("js-", "go-", "rust-", "facts-", "py-env-", "py-http-", "py-call-sites-", "win-js-", "win-html-", "html-")
                )
                and path.suffix == ".json"
            )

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
                **({"robot": len(discovered.robot_files)} if discovered.robot_files else {}),
                "py_tests": len(discovered.py_test_files),
                "js": len(discovered.js_files),
                "ts": len(discovered.ts_files),
                "ts_tests": len(discovered.ts_test_files),
                "go": len(discovered.go_files),
                "rust": len(discovered.rust_files),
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
            "scan_coverage": build_scan_coverage(
                len(discovered.all_files),
                len(discovered.skipped_oversized),
                len(diagnostics),
            ),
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
            text = self.cache.read_text(fp) if case_sensitive else self.cache.lowercase_text(fp)
            if needle not in text:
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
            text = self.cache.read_text(fp) if case_sensitive else self.cache.lowercase_text(fp)
            if needle not in text:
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
        paths: Sequence[str] | None = None,
    ) -> dict[str, Any]:
        """Trace a query across backend, frontend, settings, env, tests, and docs."""
        return self.find_many(
            [query], limit=limit, exact=exact, case_sensitive=case_sensitive, kinds=kinds, paths=paths,
        )[0]

    def find_many(
        self,
        queries: list[str],
        limit: int | None = None,
        exact: bool = False,
        case_sensitive: bool = False,
        kinds: list[str] | tuple[str, ...] | None = None,
        paths: Sequence[str] | None = None,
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
            path_filters = _normalize_path_filters(paths, self.root)
            if path_filters:
                discovered = _filter_discovered_by_paths(discovered, self.root, path_filters)
            needles, has_slash = self._query_needles(queries)
            routes_only = kinds and set(kinds) == {"route"} and all(q.startswith("/") for q in queries)
            facts = self._collect_facts(
                discovered,
                mode="routes" if routes_only else "find",
                needles=None if has_slash else needles,
                allow_facts_cache=not path_filters,
            )
            if self.config.settings.sources and not routes_only:
                from code_map.parsers.python_ast import extract_static_setting_keys

                static_settings, _ = extract_static_setting_keys(self.root, self.cache, self.config)
            else:
                static_settings = set()

        out: list[dict[str, Any]] = []
        scan_cov: dict[str, Any] | None = None
        if discovered is not None and facts is not None:
            cov = build_scan_coverage(
                len(discovered.all_files),
                len(discovered.skipped_oversized),
                len(facts.diagnostics),
                unresolved_routes=len(facts.unresolved_routes),
            )
            if cov["status"] != "complete":
                scan_cov = cov
        for q in queries:
            if len(q.strip()) < MIN_QUERY_LEN:
                out.append(
                    {
                        "query": q,
                        "error": f"query too short (min {MIN_QUERY_LEN} chars): every file would match",
                    }
                )
            else:
                item = self._find_inner(
                    q,
                    limit=limit,
                    exact=exact,
                    case_sensitive=case_sensitive,
                    kinds=kinds,
                    discovered=discovered,
                    facts=facts,
                    static_settings=static_settings,
                )
                if scan_cov is not None and "error" not in item:
                    item["scan_coverage"] = scan_cov
                out.append(item)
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
            if (needle in self.cache.read_text(fp) if case_sensitive else needle in self.cache.lowercase_text(fp))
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
            if (needle in self.cache.read_text(fp) if case_sensitive else needle in self.cache.lowercase_text(fp))
        ]
        css_files = [
            fp
            for fp in discovered.css_files
            if (needle in self.cache.read_text(fp) if case_sensitive else needle in self.cache.lowercase_text(fp))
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
            if _jvm_candidate(source, source if case_sensitive else self.cache.lowercase_text(fp)):
                java_files.append(fp)
        for fp in discovered.java_test_files:
            source = self.cache.read_text(fp)
            searchable = source if case_sensitive else self.cache.lowercase_text(fp)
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
            if (needle in self.cache.read_text(fp) if case_sensitive else needle in self.cache.lowercase_text(fp))
        ]
        rust_files = [
            fp
            for fp in discovered.rust_files
            if (needle in self.cache.read_text(fp) if case_sensitive else needle in self.cache.lowercase_text(fp))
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
                if call.via != "robot":
                    return {"status": "explicit_origin"}
                from code_map.parsers.robot_wiring import is_local_robot_request

                if not is_local_robot_request(call):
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
            if (f.norm or f.via == "robot") and (_match(f.raw) or _match(f.norm) or _path_match(f.norm)):
                result = _with_enclosing_fn(f).to_dict()
                if trace_routes and f.via not in ("ref", "path_ref"):
                    result["route_trace"] = _route_trace(f)
                fetches.append(result)
            elif f.via == "robot":
                from code_map.parsers.robot import robot_name

                owner_matches = _match(f.enclosing_fn) or (
                    not case_sensitive and f.enclosing_fn and robot_name(f.enclosing_fn) == robot_name(query)
                )
                if _match(f.wrapper) or owner_matches:
                    owned_fetches.append(f.to_dict())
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
        if css_files:
            from code_map.parsers.css import extract_css_id_selectors

            added_dom_key = False
            for fp in css_files:
                rel = rel_path(fp, self.root)
                for el_id, lineno in extract_css_id_selectors(self.cache.read_lines(fp)):
                    if not _match(f"#{el_id}" if query.startswith("#") else el_id):
                        continue
                    sig = (el_id, rel, lineno)
                    if sig not in seen_dom:
                        if el_id not in dom_ids:
                            added_dom_key = True
                        seen_dom.add(sig)
                        dom_ids[el_id].append({"file": rel, "line": lineno})
            if added_dom_key:
                dom_ids = defaultdict(list, sorted(dom_ids.items(), key=lambda kv: (_rank(kv[0]), kv[0])))
        html_style_files = [
            fp
            for fp in web_files
            if fp.endswith((*HTML_EXTS, *JSP_EXTS, ".vue")) and "<style" in self.cache.lowercase_text(fp)
        ]
        if html_style_files:
            from code_map.parsers.css import extract_css_id_selectors
            from code_map.parsers.html_templates import extract_html_style_lines

            added_dom_key = False
            for fp in html_style_files:
                style_lines = extract_html_style_lines(self.cache.read_text(fp))
                if not style_lines:
                    continue
                rel = rel_path(fp, self.root)
                for el_id, lineno in extract_css_id_selectors(style_lines):
                    if not _match(f"#{el_id}" if query.startswith("#") else el_id):
                        continue
                    sig = (el_id, rel, lineno)
                    if sig not in seen_dom:
                        if el_id not in dom_ids:
                            added_dom_key = True
                        seen_dom.add(sig)
                        dom_ids[el_id].append({"file": rel, "line": lineno})
            if added_dom_key:
                dom_ids = defaultdict(list, sorted(dom_ids.items(), key=lambda kv: (_rank(kv[0]), kv[0])))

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
        if rust_files:
            from code_map.parsers.rust_lang import find_rust_symbols

            rust_res = find_rust_symbols(
                query, rust_files, self.root, self.cache, limit,
                exact=exact, case_sensitive=case_sensitive, covered_locs=covered_all,
            )
        else:
            rust_res = {"definitions": [], "calls": [], "imports": [], "truncated": {}}
        robot_res: dict[str, Any] = {}
        if discovered.robot_files and (kinds is None or set(kinds) & {"definition", "caller"}):
            from code_map.parsers.robot import find_robot_symbols

            robot_res = find_robot_symbols(
                query, discovered, self.root, self.cache, limit,
                exact=exact, case_sensitive=case_sensitive,
            )
        need_text_layers = kinds is None or "text" in kinds
        if need_text_layers:
            test_files = discovered.all_test_files
            if any("receiver" in call for call in java_res["calls"]):
                test_files = discovered.py_test_files + discovered.ts_test_files + discovered.go_test_files + discovered.rust_test_files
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
        truncated.update(rust_res.get("truncated") or {})
        truncated.update(robot_res.pop("truncated", {}))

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
            "rust": rust_res,
            **({"robot": robot_res} if robot_res else {}),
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
                py_files + web_files + css_files + java_files + go_files + rust_files + discovered.robot_files,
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
            for fp in py_files + web_files + css_files + java_files + go_files + rust_files + discovered.robot_files:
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
