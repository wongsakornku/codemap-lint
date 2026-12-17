"""Cross-layer wiring checkers: routes <-> fetches, events <-> handlers, DOM ids, window globals."""
from __future__ import annotations

from collections import defaultdict
import fnmatch
from typing import Any

from code_map.core.models import LayerFacts, ProjectConfig
from code_map.frameworks.common import match_route_methods


def _web_service(file_rel: str, config: ProjectConfig) -> str:
    for svc in config.services:
        for pat in svc.web_files:
            if file_rel == pat or fnmatch.fnmatch(file_rel, pat):
                return svc.name
    return ""


def _match_route_services(norm: str, route_services: dict[str, set[str]]) -> set[str]:
    """Return serving service names for a normalized fetch path, supporting `{}` wildcards."""
    if norm in route_services:
        return route_services[norm]
    if "{}" not in norm and not any("{}" in k for k in route_services):
        return set()
    segs = norm.split("/")
    found: set[str] = set()
    for rn, svcs in route_services.items():
        if "{}" not in norm and "{}" not in rn:
            continue
        rs = rn.split("/")
        if len(rs) == len(segs) and all(a == b or a == "{}" or b == "{}" for a, b in zip(segs, rs, strict=True)):
            found.update(svcs)
    return found


def check_wiring(facts: LayerFacts, config: ProjectConfig) -> dict[str, Any]:
    """Run route/fetch, cross-service, event handler, DOM ID, and unused window checks."""
    route_methods: dict[str, set[str]] = defaultdict(set)
    route_services: dict[str, set[str]] = defaultdict(set)
    for r in facts.routes:
        route_methods[r.norm].update(m.strip().upper() for m in r.method.split(",") if m.strip())
        if r.service:
            route_services[r.norm].add(r.service)

    unmapped_fetches: list[dict[str, Any]] = []
    method_mismatches: list[dict[str, Any]] = []
    cross_port_fetches: list[dict[str, Any]] = []

    base_unmapped = config.baseline.get("unmapped_fetches", set())
    base_method = config.baseline.get("method_mismatches", set())
    base_cross = config.baseline.get("cross_port_fetches", set())

    for f in facts.api_calls:
        allowed = match_route_methods(f.norm, route_methods)
        if allowed is None:
            if f.norm not in base_unmapped and f.raw not in base_unmapped:
                unmapped_fetches.append(f.to_dict())
            continue
        if f.method and "ANY" not in allowed and f.method not in allowed:
            sig = f"{f.method} {f.norm}"
            if sig not in base_method and f.norm not in base_method:
                method_mismatches.append({**f.to_dict(), "allowed": sorted(allowed)})
        if config.services and f.is_relative:
            svcs = _match_route_services(f.norm, route_services)
            if len(svcs) == 1:
                target_svc = next(iter(svcs))
                caller_svc = _web_service(f.file, config)
                if caller_svc != target_svc:
                    if f.norm not in base_cross and f.raw not in base_cross:
                        cross_port_fetches.append({**f.to_dict(), "target_server": target_svc})

    base_events = config.baseline.get("missing_onclick_handlers", set())
    missing_onclick_handlers = {
        fn: [loc.to_dict() for loc in locs]
        for fn, locs in sorted(facts.event_refs.items())
        if fn not in facts.handler_defs and fn not in base_events
    }

    base_dom = config.baseline.get("missing_dom_ids", set())
    missing_dom_ids = {
        el_id: [loc.to_dict() for loc in locs]
        for el_id, locs in sorted(facts.dom_refs.items())
        if el_id not in facts.dom_defs and el_id not in base_dom
    }

    unused_window_handlers = {
        fn: [loc.to_dict() for loc in locs]
        for fn, locs in sorted(facts.window_defs.items())
        if fn not in facts.window_used
    }

    return {
        "unmapped_fetches": unmapped_fetches,
        "method_mismatches": method_mismatches,
        "cross_port_fetches": cross_port_fetches,
        "missing_onclick_handlers": missing_onclick_handlers,
        "missing_dom_ids": missing_dom_ids,
        "unused_window_handlers": unused_window_handlers,
    }
