"""Protocol interfaces for modular language, framework, and checker plugins."""
from __future__ import annotations

from pathlib import Path
from typing import Any, Protocol, runtime_checkable

from code_map.core.cache import FileCache
from code_map.core.models import (
    DiscoveredFiles,
    Finding,
    LayerFacts,
    OutlineItem,
    ProjectConfig,
)


@runtime_checkable
class LanguageAdapter(Protocol):
    """Adapter that extracts outlines, symbol matches, and cross-layer facts for a language."""

    name: str
    extensions: tuple[str, ...]

    def outline(self, rel_path: str, abs_path: Path, cache: FileCache) -> list[OutlineItem]:
        """Return structural outline items for a single file."""
        ...

    def find(
        self,
        query: str,
        files: list[str],
        root: Path,
        cache: FileCache,
        limit: int,
        exclude_keys: set[str] | None = None,
    ) -> dict[str, Any]:
        """Search symbols/references in files of this language."""
        ...

    def extract_facts(
        self,
        files: list[str],
        root: Path,
        cache: FileCache,
        config: ProjectConfig,
    ) -> LayerFacts:
        """Extract cross-layer wiring facts for contract checking."""
        ...


@runtime_checkable
class FrameworkAdapter(Protocol):
    """Adapter for web/backend frameworks (FastAPI, Flask, Next.js, Spring Boot, etc.)."""

    name: str

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        """Return True if this framework appears to be used in the repository."""
        ...

    def extract_facts(
        self,
        files: DiscoveredFiles,
        root: Path,
        cache: FileCache,
        config: ProjectConfig,
    ) -> LayerFacts:
        """Extract routes and framework-specific wiring facts."""
        ...


@runtime_checkable
class ContractChecker(Protocol):
    """Cross-layer contract checker operating on unified LayerFacts."""

    rule_id: str

    def check(
        self,
        facts: LayerFacts,
        files: DiscoveredFiles,
        root: Path,
        cache: FileCache,
        config: ProjectConfig,
    ) -> list[Finding]:
        """Validate wiring contracts and return findings."""
        ...
