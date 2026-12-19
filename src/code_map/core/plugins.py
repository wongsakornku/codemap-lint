"""Zero-dependency entry-point discovery for external adapters and checkers."""
from __future__ import annotations

import importlib.metadata
from typing import Any

from code_map.core.interfaces import ContractChecker, FrameworkAdapter
from code_map.core.models import Diagnostic

FRAMEWORK_ADAPTER_GROUP = "codemap_lint.framework_adapters"
CHECKER_GROUP = "codemap_lint.checkers"

_REAL_ENTRY_POINTS = importlib.metadata.entry_points
_GROUP_PROTOCOLS: dict[str, type[Any]] = {
    FRAMEWORK_ADAPTER_GROUP: FrameworkAdapter,
    CHECKER_GROUP: ContractChecker,
}
_CACHE: dict[str, tuple[tuple[Any, ...], list[Diagnostic]]] = {}


def _load_group_eps(
    group: str,
    eps: Any,
    protocol: type[Any],
) -> tuple[tuple[Any, ...], list[Diagnostic]]:
    loaded: list[Any] = []
    diagnostics: list[Diagnostic] = []
    for ep in sorted(eps, key=lambda item: item.name):
        try:
            obj = ep.load()
            instance = obj() if isinstance(obj, type) else obj
        except Exception as exc:
            diagnostics.append(
                Diagnostic(
                    code="PLUGIN_LOAD_ERROR",
                    severity="warning",
                    message=f"failed to load plugin {ep.name!r} from {group}: {exc}",
                    producer=ep.name,
                )
            )
            continue
        if not isinstance(instance, protocol):
            diagnostics.append(
                Diagnostic(
                    code="PLUGIN_LOAD_ERROR",
                    severity="warning",
                    message=f"plugin {ep.name!r} ({ep.value}) does not satisfy {protocol.__name__}",
                    producer=ep.name,
                )
            )
            continue
        loaded.append(instance)
    return tuple(loaded), diagnostics


def _discover_group(
    group: str,
    protocol: type[Any],
) -> tuple[tuple[Any, ...], list[Diagnostic]]:
    if importlib.metadata.entry_points is _REAL_ENTRY_POINTS:
        if group in _CACHE:
            return _CACHE[group]
        try:
            all_eps = importlib.metadata.entry_points()
        except Exception as exc:  # pragma: no cover - defensive
            res: tuple[tuple[Any, ...], list[Diagnostic]] = (
                (),
                [
                    Diagnostic(
                        code="PLUGIN_LOAD_ERROR",
                        severity="warning",
                        message=f"failed to query entry_points({group!r}): {exc}",
                        producer="plugins",
                    )
                ],
            )
            _CACHE[group] = res
            return res
        for grp, proto in _GROUP_PROTOCOLS.items():
            selected = all_eps.select(group=grp) if hasattr(all_eps, "select") else ()
            _CACHE[grp] = _load_group_eps(grp, selected, proto)
        if group not in _CACHE:
            selected = all_eps.select(group=group) if hasattr(all_eps, "select") else ()
            _CACHE[group] = _load_group_eps(group, selected, protocol)
        return _CACHE[group]

    try:
        eps = importlib.metadata.entry_points(group=group)
    except Exception as exc:  # pragma: no cover - defensive
        return (), [
            Diagnostic(
                code="PLUGIN_LOAD_ERROR",
                severity="warning",
                message=f"failed to query entry_points({group!r}): {exc}",
                producer="plugins",
            )
        ]
    return _load_group_eps(group, eps, protocol)


def discover_framework_adapters() -> tuple[tuple[Any, ...], list[Diagnostic]]:
    """Discover external ``FrameworkAdapter`` plugins via entry points."""
    return _discover_group(FRAMEWORK_ADAPTER_GROUP, FrameworkAdapter)


def discover_contract_checkers() -> tuple[tuple[Any, ...], list[Diagnostic]]:
    """Discover external ``ContractChecker`` plugins via entry points."""
    return _discover_group(CHECKER_GROUP, ContractChecker)
