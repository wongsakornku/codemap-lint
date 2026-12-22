"""Cross-layer wiring checkers: routes <-> fetches, duplicate routes, events, DOM ids."""
from __future__ import annotations

import fnmatch
from collections import defaultdict
from ipaddress import ip_address
from typing import Any

from code_map.core.models import LayerFacts, ProjectConfig
from code_map.frameworks.common import RouteMatcher, route_match_key

_CONFIDENCE_RANK: dict[str, int] = {"low": 0, "medium": 1, "high": 2}


def _web_service(file_rel: str, config: ProjectConfig) -> str:
    for svc in config.services:
        for pat in svc.web_files:
            if file_rel == pat or fnmatch.fnmatch(file_rel, pat):
                return svc.name
    return ""


def _is_public_host(host: str) -> bool:
    if not host:
        return False
    try:
        return ip_address(host).is_global
    except ValueError:
        name = host.rstrip(".").lower()
        return "." in name and not name.endswith((".localhost", ".local", ".internal", ".test", ".invalid"))


def _matches_prefix(path: str, prefix: str) -> bool:
    return path == prefix or path.startswith(prefix + "/")


def _python_request_in_scope(path: str, route_methods: dict[str, set[str]], prefixes: tuple[str, ...]) -> bool:
    if any(path == pref.rstrip("/") or path.startswith(pref) for pref in prefixes):
        return True
    if path in route_methods:
        return True
    head = "/" + path.strip("/").split("/", 1)[0]
    return any(route == head or route.startswith(head + "/") or route.startswith(head + "{") for route in route_methods)


def check_wiring(
    facts: LayerFacts,
    config: ProjectConfig,
    *,
    min_confidence: str = "low",
) -> dict[str, Any]:
    """Run route/fetch, duplicate route, cross-service, event handler, DOM ID, and unused window checks."""
    conf_threshold = _CONFIDENCE_RANK.get(min_confidence, 0)
    route_methods: dict[str, set[str]] = defaultdict(set)
    route_services: dict[str, set[str]] = defaultdict(set)
    grouped_routes: dict[tuple[str, str, str, str], dict[tuple[str, int], dict[str, Any]]] = defaultdict(dict)
    for r in facts.routes:
        if r.mount_unresolved:
            continue
        key = route_match_key(r.path, r.norm)
        methods = [m.strip().upper() for m in r.method.split(",") if m.strip()]
        route_methods[key].update(methods)
        if r.service:
            route_services[key].add(r.service)
        for method in methods:
            loc_key = (r.file, r.line)
            loc_entry: dict[str, Any] = {"file": r.file, "line": r.line, "path": r.path}
            if r.handler:
                loc_entry["handler"] = r.handler
            grouped_routes[(r.service, method, key, r.accept)][loc_key] = loc_entry

    base_dup_routes = config.baseline.get("duplicate_routes", set())
    duplicate_routes: list[dict[str, Any]] = []
    for (service, method, key, _accept), locs_map in sorted(grouped_routes.items()):
        if len(locs_map) <= 1:
            continue
        sig = f"{method} {key}"
        if sig in base_dup_routes or key in base_dup_routes:
            continue
        entry: dict[str, Any] = {
            "method": method,
            "path": key,
            "locations": list(locs_map.values()),
        }
        if service:
            entry["service"] = service
        duplicate_routes.append(entry)

    external_proxy_prefixes = tuple(
        sorted(
            pref
            for pref in facts.proxy_prefixes
            if not any(_matches_prefix(rk, pref) for rk in route_methods)
        )
    )

    unmapped_fetches: list[dict[str, Any]] = []
    method_mismatches: list[dict[str, Any]] = []
    cross_port_fetches: list[dict[str, Any]] = []
    unresolved_api_origins: list[dict[str, Any]] = []
    unresolved_api_wrappers: list[dict[str, Any]] = []
    proxied_fetches: list[dict[str, Any]] = []
    external_api_requests: list[dict[str, Any]] = []

    base_unmapped = config.baseline.get("unmapped_fetches", set())
    base_method = config.baseline.get("method_mismatches", set())
    base_cross = config.baseline.get("cross_port_fetches", set())
    base_proxied = config.baseline.get("proxied_fetches", set())

    route_matcher = RouteMatcher(route_methods)
    service_matcher = RouteMatcher(route_services) if config.services else None

    checked = matched = 0
    for f in facts.api_calls:
        if f.unresolved_arguments:
            missing_path = "path" in f.unresolved_arguments
            reason = "path unavailable for route matching" if missing_path else "HTTP method unavailable for comparison"
            unresolved_api_wrappers.append({**f.to_dict(), "reason": reason})
            if missing_path:
                continue
        if f.via == "path_ref" or _is_public_host(f.host):
            continue
        if f.file.endswith(".py"):
            if not _python_request_in_scope(f.norm, route_methods, config.api_prefixes):
                continue
            # Unmatched Python calls often target another local service; count only local hits.
            if route_matcher.match(f.norm) is None:
                continue
        if f.via == "ref" and any(char.isspace() for char in f.norm):
            continue
        if f.origin_dynamic:
            unresolved_api_origins.append({**f.to_dict(), "reason": "host or base URL could not be determined statically"})
            continue
        if f.via == "robot":
            from code_map.parsers.robot_wiring import is_local_robot_request

            if not is_local_robot_request(f):
                continue
        checked += 1
        call_conf = _CONFIDENCE_RANK.get(f.effective_confidence, 2)
        allowed = route_matcher.match(f.norm)
        if allowed is None:
            signature = f"{f.method} {f.norm}" if f.method else f.norm
            if f.is_relative and (target := config.external_api.get(signature)):
                external_api_requests.append({**f.to_dict(), "target_service": target})
                continue
            if f.is_relative and any(_matches_prefix(f.norm, pref) for pref in external_proxy_prefixes):
                if f.norm not in base_proxied and f.raw not in base_proxied:
                    proxied_fetches.append(f.to_dict())
                continue
            if call_conf >= conf_threshold and f.norm not in base_unmapped and f.raw not in base_unmapped:
                unmapped_fetches.append(f.to_dict())
            continue
        matched += 1
        if f.method and "ANY" not in allowed and f.method not in allowed:
            sig = f"{f.method} {f.norm}"
            if call_conf >= conf_threshold and sig not in base_method and f.norm not in base_method:
                method_mismatches.append({**f.to_dict(), "allowed": sorted(allowed)})
        if service_matcher is not None and f.is_relative:
            svcs = service_matcher.match(f.norm)
            if svcs is not None and len(svcs) == 1:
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
    known_dom = set(facts.dom_defs.keys()) | set(base_dom)
    missing_dom_ids: dict[str, list[dict[str, Any]]] = {}
    for el_id, locs in sorted(facts.dom_refs.items()):
        if el_id in known_dom:
            continue
        unresolved = [
            loc.to_dict()
            for loc in locs
            if not any(alt in known_dom for alt in facts.dom_fallback_groups.get((loc.file, loc.line), ()))
        ]
        if unresolved:
            missing_dom_ids[el_id] = unresolved

    unused_window_handlers = {
        fn: [loc.to_dict() for loc in locs]
        for fn, locs in sorted(facts.window_defs.items())
        if fn not in facts.window_used
    }

    return {
        "coverage": {
            "route_paths": len(route_methods),
            "checked_requests": checked,
            "matched_paths": matched,
            "unresolved_origins": len(unresolved_api_origins),
            **({"unresolved_wrapper_calls": len(unresolved_api_wrappers)} if unresolved_api_wrappers else {}),
        },
        "unresolved_routes": facts.unresolved_routes,
        "duplicate_routes": duplicate_routes,
        "unmapped_fetches": unmapped_fetches,
        "method_mismatches": method_mismatches,
        "cross_port_fetches": cross_port_fetches,
        "unresolved_api_origins": unresolved_api_origins,
        "unresolved_api_wrappers": unresolved_api_wrappers,
        "proxied_fetches": proxied_fetches,
        "external_api_requests": external_api_requests,
        "missing_onclick_handlers": missing_onclick_handlers,
        "missing_dom_ids": missing_dom_ids,
        "unused_window_handlers": unused_window_handlers,
    }
