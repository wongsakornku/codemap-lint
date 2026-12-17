"""Tests for --check-docs documentation drift linter."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class CheckDocsTests(FakeRepoTestCase):
    def test_flags_stale_names_paths_routes_and_ids(self) -> None:
        self.write(
            ".codemap.toml",
            """
            [docs]
            ignore_tokens = ["/api/ignored_doc_route"]
            """,
        )
        self.write(
            "app.py",
            """
            from fastapi import FastAPI
            app = FastAPI()

            @app.get("/api/ping")
            def ping_server():
                return {"ok": True}
            """,
        )
        self.write("templates/index.html", '<button id="btn-go">Go</button>\n')
        self.write(
            "AGENTS.md",
            """
            Call `ping_server()` via `/api/ping` in `app.py` (`#btn-go`) or `/api/ignored_doc_route`.
            Broken: `ghost_function`, `/api/ghost`, `missing_dir/ghost.py`, `#ghost-id`.
            `old_helper.py` was removed on 2026-01-01.
            ```python
            `inside_fence_symbol`
            ```
            ## Known Gaps
            - `known_gap_symbol` is intentionally missing.
            """,
        )
        res = CodeMapEngine(self.root).check_docs()
        got = {(m["kind"], m["missing"]) for m in res["missing"]}
        self.assertEqual(
            got,
            {
                ("name", "ghost_function"),
                ("route", "/api/ghost"),
                ("path", "missing_dir/ghost.py"),
                ("dom_id", "ghost-id"),
            },
        )

    def test_suffix_path_matching_and_default_top_level_docs_glob(self) -> None:
        self.write("server/routers/items.py", "def list_items():\n    return []\n")
        self.write("docs/architecture.md", "See `routers/items.py` and `list_items`.\n")
        self.write("docs/plans/old_plan.md", "Stale `nonexistent_plan_symbol` in `ghost/path.py`.\n")

        res = CodeMapEngine(self.root).check_docs()
        self.assertEqual(res["docs_checked"], ["docs/architecture.md"])
        self.assertEqual(res["missing"], [])

    def test_allows_identifier_pairs_and_external_package_subpaths(self) -> None:
        self.write(
            "src/lib/metrics.ts",
            """
            import dynamic from "next/dynamic";
            export function readStats(cpuUsage: number, memoryUsage: number) {
              return { cpuUsage, memoryUsage };
            }
            """,
        )
        self.write(
            "AGENTS.md",
            """
            Uses `next/dynamic` for lazy loading and reports `cpuUsage/memoryUsage` metrics.
            Broken repo references: `src/lib/missing.ts`, `src/lib/missingModule`, and `missing_dir/`.
            """,
        )

        res = CodeMapEngine(self.root).check_docs()
        got = {(m["kind"], m["missing"]) for m in res["missing"]}
        self.assertEqual(
            got,
            {
                ("path", "src/lib/missing.ts"),
                ("path", "src/lib/missingModule"),
                ("path", "missing_dir/"),
            },
        )
