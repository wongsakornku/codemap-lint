# Extending `codemap-lint` with New Languages & Frameworks

`codemap-lint` stays **zero-dependency pure-Python 3.11+** (`dependencies = []`, no native extensions or external binaries such as `ast-grep`). It separates parsing from contract checking via a 3-layer pipeline defined in [interfaces.py](../src/code_map/core/interfaces.py) and [models.py](../src/code_map/core/models.py):

1. **Discovery & Parsers** (`src/code_map/discovery.py`, `src/code_map/parsers/`) classify files into `DiscoveredFiles` and extract outlines, SQL literals, and symbols using `FileCache`.
2. **Adapters** (`LanguageAdapter` / `FrameworkAdapter`) emit normalized facts into `LayerFacts` (`RouteDef`, `ApiCall`, `dom_defs`, `dom_refs`, `event_refs`, `handler_defs`, `env_reads`, `env_decls`, etc.).
3. **Checkers** (`src/code_map/checkers/`) validate contracts purely on `LayerFacts`, so new languages automatically inherit route-to-fetch, method mismatch, env var, and docs checks.

> **Plugin discovery note:** [plugins.py](../src/code_map/core/plugins.py) currently discovers external `FrameworkAdapter` (`codemap_lint.framework_adapters`) and `ContractChecker` (`codemap_lint.checkers`) entry points. Built-in language parsers and `LanguageAdapter` implementations are wired directly in [engine.py](../src/code_map/core/engine.py) (`CodeMapEngine`).

## Checklist for Adding a New Language

1. **Register extensions**
   - Add a tuple constant (e.g. `JS_EXTS`, `TS_EXTS`, `JVM_EXTS`) in [constants.py](../src/code_map/core/constants.py).
   - Categorize the files into `DiscoveredFiles` in [models.py](../src/code_map/core/models.py) and [discovery.py](../src/code_map/discovery.py).
   - Keep `slots=True` on any dataclass added to [models.py](../src/code_map/core/models.py) or [graph.py](../src/code_map/core/graph.py).

2. **Add a parser module**
   - Create a pure-Python parser under `src/code_map/parsers/` returning `OutlineItem` objects and normalized facts via `FileCache`.
   - If the language embeds SQL strings, add a branch in `iter_sql` in [sql.py](../src/code_map/parsers/sql.py) and pre-filter with the SQL keyword check before full lexing/parsing.
   - If you add a reusable parse cache payload, test cold, warm, aged-mtime, edited, and corrupt entries.

3. **Wire dispatch in `CodeMapEngine`**
   - Handle the new extension tuple in `CodeMapEngine._outline_file` in [engine.py](../src/code_map/core/engine.py) so `--outline` does not set `parser_fallback`.
   - For framework routing, implement `FrameworkAdapter` under `src/code_map/frameworks/` and register it in `CodeMapEngine.framework_adapters` and `CodeMapEngine._adapters_for`.

4. **Preserve scan honesty (`scan_coverage`)**
   - Report `complete` only when parsing succeeded without skipped files, diagnostics, unresolved routes/origins/wrappers, or dynamic SQL.
   - When a construct cannot be resolved statically, emit a `Diagnostic` or mark the corresponding gap so `build_scan_coverage` reports `partial` with `gaps`.

5. **Add a conformance case (enforced)**
   - Add an entry to `CONFORMANCE_CASES` and include the extensions in `REGISTERED_EXTENSIONS` in [test_language_conformance.py](../tests/test_language_conformance.py).
   - `LanguageConformanceTests` fails if any registered extension lacks a conformance case, falls back to JavaScript outlining, misses an expected route-to-fetch match, misses SQL extraction, or misreports `scan_coverage`.

6. **Update documentation**
   - Document supported frameworks and stack behavior in [supported-stacks.md](supported-stacks.md).

## `LanguageAdapter` Template

Match the `LanguageAdapter` protocol in [interfaces.py](../src/code_map/core/interfaces.py):

```python
from __future__ import annotations

from pathlib import Path
from typing import Any

from code_map.core.cache import FileCache
from code_map.core.models import LayerFacts, OutlineItem, ProjectConfig


class ExampleLanguageAdapter:
    """Minimal zero-dependency adapter skeleton matching LanguageAdapter."""

    name = "example"
    extensions: tuple[str, ...] = (".ex",)

    def outline(self, rel_path: str, abs_path: Path, cache: FileCache) -> list[OutlineItem]:
        lines = cache.read_lines(str(abs_path))
        items: list[OutlineItem] = []
        # Populate OutlineItem(kind=..., name=..., start_line=..., end_line=...)
        return items

    def find(
        self,
        query: str,
        files: list[str],
        root: Path,
        cache: FileCache,
        limit: int,
        exclude_keys: set[str] | None = None,
    ) -> dict[str, Any]:
        return {"definitions": [], "calls": [], "imports": [], "truncated": {}}

    def extract_facts(
        self,
        files: list[str],
        root: Path,
        cache: FileCache,
        config: ProjectConfig,
    ) -> LayerFacts:
        return LayerFacts()
```

## Verification

Run the standard checks after adding a language or modifying hot parsers:

```bash
PYTHONPATH=src python -m unittest discover -s tests
ruff check src tests
PYTHONPATH=src python -m code_map --check-docs
PYTHONPATH=src python scripts/benchmark.py --runs 5 --json
```
