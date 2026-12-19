"""Zero-dependency entry-point discovery for external adapters and checkers."""
from __future__ import annotations

import importlib.metadata
from typing import Any

from code_map.core.interfaces import ContractChecker, FrameworkAdapter
from code_map.core.models import Diagnostic

FRAMEWORK_ADAPTER_GROUP = "codemap_lint.framework_adapters"
CHECKER_GROUP = "codemap_lint.checkers"


def _discover_group(
    group: str,
    protocol: type[Any],
) -> tuple[tuple[Any, ...], list[Diagnostic]]:
    loaded: list[Any] = []
    diagnostics: list[Diagnostic] = []
    try:
        eps = importlib.metadata.entry_points(group=group)
    except Exception as exc:  # pragma: no cover - defensive
        diagnostics.append(
            Diagnostic(
                code="PLUGIN_LOAD_ERROR",
                severity="warning",
                message=f"failed to query entry_points({group!r}): {exc}",
                producer="plugins",
            )
        )
        return (), diagnostics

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


def discover_framework_adapters() -> tuple[tuple[Any, ...], list[Diagnostic]]:
    """Discover external ``FrameworkAdapter`` plugins via entry points."""
    return _discover_group(FRAMEWORK_ADAPTER_GROUP, FrameworkAdapter)


def discover_contract_checkers() -> tuple[tuple[Any, ...], list[Diagnostic]]:
    """Discover external ``ContractChecker`` plugins via entry points."""
    return _discover_group(CHECKER_GROUP, ContractChecker)
