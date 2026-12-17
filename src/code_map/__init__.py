"""Zero-Dependency Cross-Layer Code Map & Wiring Linter for AI Coding Agents."""
from __future__ import annotations

__version__ = "0.1.0"

from code_map.core.engine import ERROR_KEYS, INFO_KEYS, CodeMapEngine

__all__ = ["CodeMapEngine", "ERROR_KEYS", "INFO_KEYS", "__version__"]
