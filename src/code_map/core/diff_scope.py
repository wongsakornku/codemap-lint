"""Project a live outline or check onto changed Git paths and their bridges."""
from __future__ import annotations

import ast
import re
from collections import defaultdict
from collections.abc import Iterable
from dataclasses import dataclass, fields
from itertools import chain
from pathlib import Path
from typing import TYPE_CHECKING, Any

from code_map.core.cache import FileCache
from code_map.core.constants import HTML_EXTS, JS_TS_EXTS, JSP_EXTS
from code_map.core.hotspots import git_previous_text
from code_map.discovery import classify_file, rel_path
from code_map.frameworks.common import RouteMatcher, normalize_api_path, route_match_key

if TYPE_CHECKING:
    from code_map.core.engine import CodeMapEngine
    from code_map.core.models import DiscoveredFiles, LayerFacts, Location

_PUBLISH = {"emit", "publish", "CustomEvent"}
_SUBSCRIBE = {"on", "once", "subscribe", "addEventListener"}
_TOPIC_FUNCTIONS = _PUBLISH | _SUBSCRIBE
_TOPIC_SIGNAL = re.compile(r"\b(?:emit|publish|CustomEvent|on|once|subscribe|addEventListener)\b")
_AST_LEAVES = {ast.Constant, ast.Name, ast.Load, ast.Store, ast.Del}
_WORD = re.compile(r"[A-Za-z_$][\w$-]*")


@dataclass(frozen=True, slots=True)
class DiffScope:
    ref: str
    entries: list[dict[str, str]]

    @property
    def changed(self) -> set[str]:
        return {
            path for entry in self.entries
            for path in (entry["file"], entry.get("old_file") if entry["status"] == "R" else None)
            if path
        }

    def previous(self, engine: CodeMapEngine, discovered: DiscoveredFiles) -> tuple[LayerFacts, dict[str, str]]:
        """Overlay former changed blobs on unchanged project context for the old bridge endpoints."""
        from code_map.core.engine import CodeMapEngine
        from code_map.core.models import DiscoveredFiles, LayerFacts

        texts = {}
        for entry in self.entries:
            if entry["status"] in {"A", "C"}:
                continue
            rel = entry.get("old_file", entry["file"])
            if text := git_previous_text(engine.root, self.ref, rel):
                limit = engine.config.max_file_bytes
                if not limit or len(text.encode("utf-8", errors="surrogateescape")) <= limit:
                    texts[str(engine.root / rel)] = text
        if not texts:
            return LayerFacts(), texts

        added = {
            str(engine.root / entry["file"]) for entry in self.entries if entry["status"] in {"A", "C", "R"}
        } - texts.keys()
        historic = DiscoveredFiles(**{
            field.name: [path for path in getattr(discovered, field.name) if path not in added]
            for field in fields(DiscoveredFiles)
        })
        known = set(historic.all_files)
        for fp in texts.keys() - known:
            classify_file(historic, fp, rel_path(fp, engine.root))
        previous = CodeMapEngine(engine.root, config=engine.config)
        previous.cache = engine.cache.fork_with_overrides(texts, exclude_paths=added)
        return previous._collect_facts(historic, allow_facts_cache=False), texts


def _changed_names(locations: dict[str, list[Location]], changed: set[str]) -> set[str]:
    return {name for name, locs in locations.items() if any(loc.file in changed for loc in locs)}


def _locations_for(locations: dict[str, list[Location]], names: set[str]) -> set[str]:
    return {loc.file for name in names for loc in locations.get(name, ())}


def _routes(facts: LayerFacts, changed: set[str]) -> set[str]:
    return {
        route_match_key(route.path, route.norm) for route in facts.routes
        if route.file in changed and not route.mount_unresolved
    }


def _matcher(paths: Iterable[str]) -> RouteMatcher:
    return RouteMatcher({path: {path} for path in paths})


def _selector_ids(fp: str, cache: FileCache) -> set[str]:
    from code_map.parsers.css import extract_css_id_selectors
    from code_map.parsers.html_templates import extract_html_style_lines

    if fp.endswith(".css"):
        lines = cache.read_lines(fp)
    elif fp.endswith((*HTML_EXTS, *JSP_EXTS, ".vue")):
        lines = extract_html_style_lines(cache.read_text(fp))
    else:
        return set()
    return {name for name, _ in extract_css_id_selectors(lines)}


def _topics(fp: str, cache: FileCache) -> tuple[set[str], set[str]]:
    from code_map.parsers.js_source import JSSource
    from code_map.parsers.vue_sfc import vue_script_lines

    publishes: set[str] = set()
    subscribes: set[str] = set()
    if not fp.endswith((".py", ".vue", *JS_TS_EXTS)):
        return publishes, subscribes
    text = cache.read_text(fp)
    if not _TOPIC_SIGNAL.search(text):
        return publishes, subscribes
    if fp.endswith(".py"):
        tree = cache.parse_ast(fp)
        if tree is not None:
            last_signal = [0]
            # Python normalizes Unicode identifiers. An ASCII source is safe to
            # prune by the source spelling of the event method.
            if text.isascii():
                lines = text.replace("\r\n", "\n").replace("\r", "\n").split("\n")
                for line, source in enumerate(lines, 1):
                    last_signal.append(line if _TOPIC_SIGNAL.search(source) else last_signal[-1])
            pending = [tree]
            while pending:
                node = pending.pop()
                if type(node) in _AST_LEAVES:
                    continue
                end = getattr(node, "end_lineno", None)
                if end and len(last_signal) > 1 and last_signal[end] < node.lineno:
                    continue
                if isinstance(node, ast.Call) and node.args and isinstance(node.args[0], ast.Constant):
                    name = getattr(node.func, "attr", getattr(node.func, "id", ""))
                    value = node.args[0].value
                    if isinstance(value, str) and value:
                        if name in _PUBLISH:
                            publishes.add(value)
                        elif name in _SUBSCRIBE:
                            subscribes.add(value)
                pending.extend(ast.iter_child_nodes(node))
    else:
        js = JSSource("\n".join(vue_script_lines(text))) if fp.endswith(".vue") else cache.read_js(fp)
        for index, token in enumerate(js.tokens):
            if token.text not in _TOPIC_FUNCTIONS:
                continue
            start = index + 1
            if js.words(start, start + 2) == ("?", "."):
                question, dot = js.tokens[start:start + 2]
                if question.line == dot.line and question.column + 1 == dot.column:
                    start += 2
            opening = js.call_opening(start)
            args = js.parts(opening) if opening >= 0 else []
            literal = js.literal(args[0]) if args else None
            if literal and (value := literal.literal()):
                (publishes if token.text in _PUBLISH else subscribes).add(value)
    return publishes, subscribes


def outline_counterparts(
    engine: CodeMapEngine, scope: DiffScope, discovered: DiscoveredFiles, live: LayerFacts,
) -> set[str]:
    from code_map.parsers.javascript import extract_api_calls_from_lines
    from code_map.parsers.vue_sfc import vue_script_lines

    changed = scope.changed
    old, texts = scope.previous(engine, discovered)
    previous_cache = FileCache(source_text=texts)
    routes = _routes(live, changed) | _routes(old, changed)
    # Include literal requests to routes outside the configured checker prefixes.
    calls = list(live.api_calls)
    old_calls = list(old.api_calls)
    if any(
        not key.startswith(engine.config.api_prefixes)
        for key in routes | {route.path for route in live.routes if not route.mount_unresolved}
    ):
        for cache, files, target in (
            (engine.cache, discovered.js_non_vendor_files + discovered.ts_files + discovered.html_files, calls),
            (previous_cache, texts, old_calls),
        ):
            for fp in files:
                rel = rel_path(fp, engine.root)
                if not rel.endswith((*JS_TS_EXTS, ".vue")):
                    continue
                lines = vue_script_lines(cache.read_text(fp)) if rel.endswith(".vue") else cache.read_lines(fp)
                target.extend(
                    call for call in extract_api_calls_from_lines(lines, rel, fp, cache, ("/",), True,
                                                                 include_enclosing_fn=False)
                    if call.via == "call" and call.method
                )

    route_matcher = _matcher(routes)
    related = {
        call.file for call in calls if call.norm and call.via != "path_ref" and route_matcher.match(call.norm)
    }
    route_files: dict[str, set[str]] = defaultdict(set)
    for route in live.routes:
        if not route.mount_unresolved:
            route_files[route_match_key(route.path, route.norm)].add(route.file)
    live_routes = _matcher(route_files.keys())
    for call in chain(calls, old_calls):
        if call.file in changed and call.norm and call.via != "path_ref":
            for key in live_routes.match(call.norm) or ():
                related.update(route_files[key])

    css_candidates = list(chain(discovered.css_files, discovered.html_files, discovered.jsp_files))
    changed_css_ids = [
        ids for fp in css_candidates
        if rel_path(fp, engine.root) in changed and (ids := _selector_ids(fp, engine.cache))
    ]
    dom = set().union(
        *(_changed_names(locations, changed) for facts in (live, old)
          for locations in (facts.dom_defs, facts.dom_refs)),
        *changed_css_ids,
        *(_selector_ids(fp, previous_cache) for fp in texts),
    )
    related.update(_locations_for(live.dom_defs, dom))
    related.update(_locations_for(live.dom_refs, dom))
    if dom:
        for fp in css_candidates:
            rel = rel_path(fp, engine.root)
            if rel in changed or rel in related:
                continue
            if "#" not in engine.cache.read_text(fp):
                continue
            if _selector_ids(fp, engine.cache) & dom:
                related.add(rel)

    handlers = _changed_names(live.event_refs, changed) | _changed_names(old.event_refs, changed)
    events = _changed_names(live.handler_defs, changed) | _changed_names(old.handler_defs, changed)
    related.update(_locations_for(live.handler_defs, handlers))
    related.update(_locations_for(live.event_refs, events))

    publishes: set[str] = set()
    subscribes: set[str] = set()
    for fp, cache in chain(
        ((fp, engine.cache) for fp in discovered.all_files if rel_path(fp, engine.root) in changed),
        ((fp, previous_cache) for fp in texts),
    ):
        pub, sub = _topics(fp, cache)
        publishes.update(pub)
        subscribes.update(sub)
    if publishes or subscribes:
        for fp in discovered.all_files:
            rel = rel_path(fp, engine.root)
            if rel not in changed and rel not in related:
                pub, sub = _topics(fp, engine.cache)
                if not pub.isdisjoint(subscribes) or not sub.isdisjoint(publishes):
                    related.add(rel)
    return related.intersection(rel_path(fp, engine.root) for fp in discovered.all_files) - changed


def scope_check(
    engine: CodeMapEngine, scope: DiffScope, discovered: DiscoveredFiles, live: LayerFacts, result: dict[str, Any],
) -> None:
    from code_map.checkers.docs import _doc_file_path, check_docs

    changed = scope.changed
    old, texts = scope.previous(engine, discovered)
    routes = _matcher(_routes(live, changed) | _routes(old, changed))
    dom_defs = _changed_names(live.dom_defs, changed) | _changed_names(old.dom_defs, changed)
    changed_events = _changed_names(live.event_refs, changed) | _changed_names(old.event_refs, changed)
    handlers = _changed_names(live.handler_defs, changed) | _changed_names(old.handler_defs, changed)
    env = set().union(*(
        _changed_names(locations, changed) for facts in (live, old)
        for locations in (facts.env_reads, facts.env_decls)
    ))

    def in_changed(item: dict[str, Any]) -> bool:
        return item.get("file") in changed

    for key in ("unmapped_fetches", "method_mismatches", "cross_port_fetches", "unresolved_api_origins",
                "unresolved_api_wrappers", "proxied_fetches", "external_api_requests"):
        result[key] = [
            item for item in result.get(key, ())
            if in_changed(item) or (item.get("norm") and routes.match(item["norm"]))
        ]
    for key, affected in (
        ("missing_onclick_handlers", handlers),
        ("missing_dom_ids", dom_defs),
        ("unused_window_handlers", changed_events),
        ("suspected_setting_typos", set()),
        ("duplicate_helpers", set()),
    ):
        groups = {}
        for name, locs in result.get(key, {}).items():
            selected = [
                loc for loc in locs if name in affected or in_changed(loc)
                or (key == "duplicate_helpers" and changed.intersection(loc.get("canonical", "").split(", ")))
                or (key == "missing_dom_ids" and dom_defs.intersection(
                    live.dom_fallback_groups.get((loc["file"], loc["line"]), ()),
                ))
            ]
            if selected:
                groups[name] = selected
        result[key] = groups

    result["duplicate_routes"] = [
        item for item in result.get("duplicate_routes", ()) if any(map(in_changed, item["locations"]))
    ]
    for key in ("unresolved_routes", "diagnostics", "hotspots"):
        if key in result:
            result[key] = [item for item in result[key] if in_changed(item)]
    if "plugin_findings" in result:
        result["plugin_findings"] = [
            item for item in result["plugin_findings"] if in_changed(item.get("location", {}))
        ]
    for key in ("unused_env_example", "undeclared_env_reads"):
        result[key] = [name for name in result.get(key, ()) if name in env]

    words: set[str] = set()
    settings: set[str] = set()
    discovered_paths = set(discovered.all_files)
    setting_files = {str((engine.root / path).resolve()) for path in engine.config.settings.sources}
    for rel in changed:
        fp = str(engine.root / rel)
        text = texts.get(fp, "")
        if fp in discovered_paths:
            text += "\n" + engine.cache.read_text(fp)
        names = set(_WORD.findall(text))
        if not rel.endswith(".md"):
            words.update(names)
            words.add(Path(rel).stem)
        if fp in setting_files:
            settings.update(names)
    for key in ("unknown_setting_reads", "unused_settings"):
        result[key] = [
            name for name in result.get(key, ()) if name in settings
            or any(in_changed(loc) for facts in (live, old) for loc in facts.config_reads.get(name, ()))
        ]

    if not changed:
        return
    doc_files = [*engine.config.docs.files, *sorted(
        rel for rel in changed if rel.endswith(".md") and (engine.root / rel).is_file()
    )]
    docs = check_docs(engine.root, engine.cache, discovered, live, engine.config, doc_files=doc_files)
    paths = {part for rel in changed for part in (rel, Path(rel).name, *(p.as_posix() for p in Path(rel).parents))}

    def affected_doc(item: dict[str, Any]) -> bool:
        if in_changed(item):
            return True
        value = item["missing"]
        match item["kind"]:
            case "route":
                return bool(routes.match(normalize_api_path(value)))
            case "dom_id":
                return value in dom_defs
            case "path":
                return _doc_file_path(value).rstrip("/").removeprefix("./") in paths
            case _:
                return value in words

    result["doc_issues"] = [item for item in docs["missing"] if affected_doc(item)]
