"""Framework adapter for Rust web servers: Axum, Actix-web, and Rocket."""
from __future__ import annotations

import re
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path
from code_map.parsers.rust_lang import RustSource, is_rust_identifier

_PREFILTER_TOKENS: tuple[str, ...] = (
    "axum",
    "actix_web",
    "actix",
    "rocket",
    ".route(",
    ".nest(",
    "#[get(",
    "#[post(",
    "#[put(",
    "#[delete(",
    "#[patch(",
    "#[head(",
    "#[route(",
    "web::resource(",
    "web::scope(",
)
_HTTP_VERBS: frozenset[str] = frozenset({"get", "post", "put", "delete", "patch", "head", "options", "any"})
_ROCKET_PARAM_RE = re.compile(r"<([A-Za-z_][A-Za-z0-9_]*)(?:\.\.)?>")


def _join_route_paths(prefix: str, path: str) -> str:
    p = prefix.strip()
    s = path.strip()
    if not p or p == "/":
        return s if s.startswith("/") else f"/{s}"
    if not s or s == "/":
        return p if p.startswith("/") else f"/{p}"
    return f"{p.rstrip('/')}/{s.lstrip('/')}"


def _norm_rust_route(path: str) -> str:
    # Convert Rocket `<param>` / `<param..>` segments to `{param}` before normalizing.
    converted = _ROCKET_PARAM_RE.sub(r"{\1}", path)
    return normalize_api_path(converted)


def _extract_handler_name(rs: RustSource, start: int, stop: int) -> str:
    """Extract the handler function name from an argument span like `handlers::get_item`."""
    ident = ""
    i = start
    while i < stop:
        t = rs.text(i)
        if t == "::":
            i += 1
            continue
        if is_rust_identifier(t):
            ident = t
            i += 1
            continue
        break
    return ident


def _extract_axum_method_router(rs: RustSource, start: int, stop: int) -> list[tuple[str, str]]:
    """Parse `get(h1).post(h2)` chains inside the 2nd argument of Axum `.route(...)`."""
    out: list[tuple[str, str]] = []
    i = start
    while i < stop:
        tok = rs.text(i)
        low = tok.lower()
        if low in _HTTP_VERBS and i + 1 < stop and rs.text(i + 1) == "(" and (i + 1) in rs.closes:
            # Skip Actix `web::get().to(handler)` inside this helper (handled separately)
            if i >= 2 and rs.text(i - 1) == "::" and rs.text(i - 2) == "web":
                open_p = i + 1
                close_p = rs.closes[open_p]
                # Look for `.to(handler)` right after
                if close_p + 3 < stop and rs.text(close_p + 1) == "." and rs.text(close_p + 2) == "to" and rs.text(close_p + 3) == "(":
                    to_args = rs.parts(close_p + 3)
                    handler = _extract_handler_name(rs, *to_args[0]) if to_args else ""
                    method = "ANY" if low == "any" else low.upper()
                    out.append((method, handler))
                    i = rs.closes.get(close_p + 3, close_p + 3) + 1
                    continue
                i = close_p + 1
                continue
            args = rs.parts(i + 1)
            handler = _extract_handler_name(rs, *args[0]) if args else ""
            method = "ANY" if low == "any" else low.upper()
            out.append((method, handler))
            i = rs.closes[i + 1] + 1
            continue
        if i in rs.closes:
            i = rs.closes[i] + 1
            continue
        i += 1
    return out


def _extract_attr_routes(rs: RustSource) -> list[tuple[str, str, str, int]]:
    """Return list of (method, raw_path, handler_name, line) for Actix/Rocket attribute macros."""
    out: list[tuple[str, str, str, int]] = []
    n = len(rs.tokens)
    i = 0
    while i < n:
        if rs.text(i) != "#" or i + 1 >= n or rs.text(i + 1) != "[" or (i + 1) not in rs.closes:
            i += 1
            continue
        bracket_open = i + 1
        bracket_close = rs.closes[bracket_open]
        macro_idx = bracket_open + 1
        macro_name = rs.text(macro_idx).lower()
        # Handle qualified forms like `actix_web::get(...)` or `rocket::get(...)`
        while macro_idx + 2 < bracket_close and rs.text(macro_idx + 1) == "::":
            macro_idx += 2
            macro_name = rs.text(macro_idx).lower()

        if macro_name in (_HTTP_VERBS | {"route"}) and macro_idx + 1 < bracket_close and rs.text(macro_idx + 1) == "(":
            args = rs.parts(macro_idx + 1)
            if args:
                raw_path = rs.string(*args[0])
                if raw_path is not None:
                    methods: list[str] = []
                    if macro_name == "route":
                        for a_start, a_end in args[1:]:
                            if (
                                a_end - a_start >= 3
                                and rs.text(a_start) == "method"
                                and rs.text(a_start + 1) == "="
                            ):
                                m_val = rs.string(a_start + 2, a_end)
                                if m_val:
                                    methods.append(m_val.upper())
                        if not methods:
                            methods.append("ANY")
                    else:
                        methods.append("ANY" if macro_name == "any" else macro_name.upper())
                    line = rs.line(macro_idx)
                    # Find the following `fn <handler>` skipping other attributes/visibility/qualifiers
                    k = bracket_close + 1
                    handler = ""
                    while k < n:
                        t = rs.text(k)
                        if t == "#" and k + 1 < n and rs.text(k + 1) == "[" and (k + 1) in rs.closes:
                            k = rs.closes[k + 1] + 1
                            continue
                        if t == "pub":
                            k += 1
                            if k < n and rs.text(k) == "(" and k in rs.closes:
                                k = rs.closes[k] + 1
                            continue
                        if t in ("async", "unsafe", "const", "default"):
                            k += 1
                            continue
                        if t == "fn" and k + 1 < n and is_rust_identifier(rs.text(k + 1)):
                            handler = rs.text(k + 1)
                        break
                    for method in methods:
                        out.append((method, raw_path, handler, line))
        i = bracket_close + 1
    return out


def _extract_routes_in_range(
    rs: RustSource, start: int, stop: int,
) -> list[tuple[str, str, str, int]]:
    """Extract `.route(...)` and `.nest(...)` pairs in token range [start, stop)."""
    out: list[tuple[str, str, str, int]] = []
    i = start
    while i < stop:
        if rs.text(i) == "." and i + 2 < stop and rs.text(i + 1) == "route" and rs.text(i + 2) == "(":
            call_open = i + 2
            args = rs.parts(call_open)
            if len(args) >= 2:
                raw_path = rs.string(*args[0])
                if raw_path is not None:
                    line = rs.line(i + 1)
                    for method, handler in _extract_axum_method_router(rs, *args[1]):
                        out.append((method, raw_path, handler, line))
            i = rs.closes.get(call_open, call_open) + 1
            continue
        i += 1
    return out


def _collect_local_routers(rs: RustSource) -> dict[str, list[tuple[str, str, str, int]]]:
    """Collect `let var = ... .route(...) ...;` bindings for resolving `.nest("/p", var)`."""
    routers: dict[str, list[tuple[str, str, str, int]]] = {}
    n = len(rs.tokens)
    i = 0
    while i < n:
        if rs.text(i) == "let":
            k = i + 1
            if k < n and rs.text(k) == "mut":
                k += 1
            if k < n and is_rust_identifier(rs.text(k)):
                var_name = rs.text(k)
                eq = k + 1
                while eq < n and rs.text(eq) not in ("=", ";"):
                    if eq in rs.closes:
                        eq = rs.closes[eq] + 1
                        continue
                    eq += 1
                if eq < n and rs.text(eq) == "=":
                    semi = eq + 1
                    while semi < n and rs.text(semi) != ";":
                        if semi in rs.closes:
                            semi = rs.closes[semi] + 1
                            continue
                        semi += 1
                    found = _extract_routes_in_range(rs, eq + 1, semi)
                    if found:
                        routers[var_name] = found
                    i = semi + 1
                    continue
        i += 1
    return routers


def _collect_scope_prefixes(rs: RustSource) -> tuple[dict[str, str], list[tuple[str, str, str, int]]]:
    """Collect Actix `web::scope("/prefix")` `.service(h)` mappings and inline `.route(...)` calls."""
    service_prefixes: dict[str, str] = {}
    inline_routes: list[tuple[str, str, str, int]] = []
    n = len(rs.tokens)
    i = 0
    while i < n:
        if (
            rs.text(i) == "web"
            and i + 3 < n
            and rs.text(i + 1) == "::"
            and rs.text(i + 2) == "scope"
            and rs.text(i + 3) == "("
            and (i + 3) in rs.closes
        ):
            args = rs.parts(i + 3)
            prefix = rs.string(*args[0]) if args else None
            k = rs.closes[i + 3] + 1
            if prefix is not None:
                # Follow chained `.service(...)` and `.route(...)` calls on this scope
                while k < n and rs.text(k) == ".":
                    method_tok = rs.text(k + 1)
                    if k + 2 >= n or rs.text(k + 2) != "(" or (k + 2) not in rs.closes:
                        break
                    call_open = k + 2
                    call_close = rs.closes[call_open]
                    call_args = rs.parts(call_open)
                    if method_tok == "service" and call_args:
                        h = _extract_handler_name(rs, *call_args[0])
                        if h:
                            service_prefixes[h] = prefix
                    elif method_tok == "route" and len(call_args) >= 2:
                        sub = rs.string(*call_args[0])
                        if sub is not None:
                            line = rs.line(k + 1)
                            full = _join_route_paths(prefix, sub)
                            for m, h in _extract_axum_method_router(rs, *call_args[1]):
                                inline_routes.append((m, full, h, line))
                    k = call_close + 1
            i = k
            continue
        i += 1
    return service_prefixes, inline_routes


def _collect_rocket_mounts(rs: RustSource) -> dict[str, str]:
    """Collect Rocket `.mount("/prefix", routes![h1, h2])` handler prefixes."""
    prefixes: dict[str, str] = {}
    n = len(rs.tokens)
    i = 0
    while i < n:
        if rs.text(i) == "." and i + 2 < n and rs.text(i + 1) == "mount" and rs.text(i + 2) == "(":
            call_open = i + 2
            args = rs.parts(call_open)
            if len(args) >= 2:
                prefix = rs.string(*args[0])
                if prefix is not None:
                    a_start, a_end = args[1]
                    for j in range(a_start, a_end):
                        if (
                            rs.text(j) == "routes"
                            and j + 2 < a_end
                            and rs.text(j + 1) == "!"
                            and rs.text(j + 2) == "["
                            and (j + 2) in rs.closes
                        ):
                            for h_start, h_end in rs.parts(j + 2):
                                h = _extract_handler_name(rs, h_start, h_end)
                                if h:
                                    prefixes[h] = prefix
                            break
            i = rs.closes.get(call_open, call_open) + 1
            continue
        i += 1
    return prefixes


class RustWebAdapter:
    name = "rust_web"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        for fp in files.rust_files:
            src = cache.read_text(fp)
            if any(tok in src for tok in _PREFILTER_TOKENS):
                return True
        return False

    def extract_facts(
        self,
        files: DiscoveredFiles,
        root: Path,
        cache: FileCache,
        config: ProjectConfig,
        *,
        trace: bool = False,
    ) -> LayerFacts:
        facts = LayerFacts()
        if not files.rust_files:
            return facts

        candidates: list[tuple[str, str, RustSource]] = []
        for fp in files.rust_files:
            src = cache.read_text(fp)
            if not any(tok in src for tok in _PREFILTER_TOKENS):
                continue
            candidates.append((fp, rel_path(fp, root), cache.read_rust(fp)))

        if not candidates:
            return facts

        # Collect cross-file Rocket mounts and Actix service prefixes when available
        handler_prefixes: dict[str, str] = {}
        for _, _, rs in candidates:
            handler_prefixes.update(_collect_rocket_mounts(rs))
            svc_prefixes, _ = _collect_scope_prefixes(rs)
            handler_prefixes.update(svc_prefixes)

        seen: set[tuple[str, str, str, int, str]] = set()

        def emit(method: str, raw_path: str, rel: str, line: int, handler: str) -> None:
            norm = _norm_rust_route(raw_path)
            key = (method, norm, rel, line, handler)
            if key in seen:
                return
            seen.add(key)
            facts.routes.append(
                RouteDef(
                    method=method,
                    path=raw_path,
                    norm=norm,
                    file=rel,
                    line=line,
                    service="rust_web",
                    handler=handler,
                )
            )

        for _, rel, rs in candidates:
            # 1. Attribute routes (Actix-web / Rocket)
            for method, raw_path, handler, line in _extract_attr_routes(rs):
                prefix = handler_prefixes.get(handler, "")
                full_path = _join_route_paths(prefix, raw_path) if prefix else raw_path
                emit(method, full_path, rel, line, handler)

            # 2. Actix web::scope inline .route(...)
            _, scope_inline = _collect_scope_prefixes(rs)
            scope_lines = {line for _, _, _, line in scope_inline}
            for method, full_path, handler, line in scope_inline:
                emit(method, full_path, rel, line, handler)

            # 3. Axum .nest("/prefix", ...) and .route(...)
            local_routers = _collect_local_routers(rs)
            consumed_ranges: list[tuple[int, int]] = []
            n = len(rs.tokens)
            i = 0
            while i < n:
                if rs.text(i) == "." and i + 2 < n and rs.text(i + 1) == "nest" and rs.text(i + 2) == "(" and (i + 2) in rs.closes:
                    call_open = i + 2
                    call_close = rs.closes[call_open]
                    args = rs.parts(call_open)
                    if len(args) >= 2:
                        prefix = rs.string(*args[0])
                        if prefix is not None:
                            a_start, a_end = args[1]
                            inline = _extract_routes_in_range(rs, a_start, a_end)
                            if inline:
                                consumed_ranges.append((a_start, a_end))
                                for method, sub_path, handler, line in inline:
                                    emit(method, _join_route_paths(prefix, sub_path), rel, line, handler)
                            else:
                                var = _extract_handler_name(rs, a_start, a_end)
                                for method, sub_path, handler, line in local_routers.get(var, ()):
                                    emit(method, _join_route_paths(prefix, sub_path), rel, line, handler)
                    i = call_close + 1
                    continue
                i += 1

            # Collect top-level / un-nested `.route(...)` calls (excluding those consumed by `.nest`/`.scope`)
            local_bound_lines = {
                line for routes in local_routers.values() for _, _, _, line in routes
            }
            # Track which local router variables were actually nested so un-nested ones still emit
            nested_vars: set[str] = set()
            i = 0
            while i < n:
                if rs.text(i) == "." and i + 2 < n and rs.text(i + 1) == "nest" and rs.text(i + 2) == "(" and (i + 2) in rs.closes:
                    args = rs.parts(i + 2)
                    if len(args) >= 2:
                        var = _extract_handler_name(rs, *args[1])
                        if var in local_routers:
                            nested_vars.add(var)
                    i = rs.closes[i + 2] + 1
                    continue
                i += 1
            nested_lines = {
                line for var in nested_vars for _, _, _, line in local_routers.get(var, ())
            }
            _ = local_bound_lines

            i = 0
            while i < n:
                if rs.text(i) == "." and i + 2 < n and rs.text(i + 1) == "route" and rs.text(i + 2) == "(" and (i + 2) in rs.closes:
                    call_open = i + 2
                    line = rs.line(i + 1)
                    in_consumed = any(lo <= i < hi for lo, hi in consumed_ranges)
                    if not in_consumed and line not in scope_lines and line not in nested_lines:
                        args = rs.parts(call_open)
                        if len(args) >= 2:
                            raw_path = rs.string(*args[0])
                            if raw_path is not None:
                                for method, handler in _extract_axum_method_router(rs, *args[1]):
                                    emit(method, raw_path, rel, line, handler)
                    i = rs.closes[call_open] + 1
                    continue
                i += 1

        return facts
