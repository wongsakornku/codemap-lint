"""Zero-Dependency Cross-Layer Code Map & Wiring Linter for AI Coding Agents."""
from __future__ import annotations

from typing import Any

__version__ = "0.1.6"

__all__ = ["CodeMapEngine", "ERROR_KEYS", "INFO_KEYS", "__version__"]


def __getattr__(name: str) -> Any:
    if name in ("CodeMapEngine", "ERROR_KEYS", "INFO_KEYS"):
        from code_map.core import engine

        return getattr(engine, name)
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")
