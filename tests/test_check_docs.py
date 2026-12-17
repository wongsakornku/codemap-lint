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
