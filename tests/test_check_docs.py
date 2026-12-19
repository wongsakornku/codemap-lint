"""Tests for --check-docs documentation drift linter."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class CheckDocsTests(FakeRepoTestCase):
    def test_reads_dart_and_robot_names_and_recognizes_their_paths(self) -> None:
        self.write("lib/item_controller.dart", "class ItemController {}\n")
        self.write("suites/sample_api.robot", "*** Settings ***\nLibrary    RequestsLibrary\n")
        self.write(
            "AGENTS.md",
            "`ItemController` in `item_controller.dart`, `RequestsLibrary` in `sample_api.robot`.\n"
            "Old entries: `OldItemController`, `old_sample_api.robot:12`, `old_item_controller.dart#setup`.\n",
        )

        res = CodeMapEngine(self.root).check_docs()
        self.assertEqual(
            [(m["kind"], m["missing"]) for m in res["missing"]],
            [("name", "OldItemController"), ("path", "old_sample_api.robot:12"), ("path", "old_item_controller.dart#setup")],
        )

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

    def test_wildcard_routes_ts_java_test_corpus_and_inside_worktree_root(self) -> None:
        wt_root = self.root / ".worktrees" / "feature-x"
        wt_root.mkdir(parents=True)
        (wt_root / "app.py").write_text(
            "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/users/{id}')\ndef get_user(id: int):\n    return {}\n",
            encoding="utf-8",
        )
        (wt_root / "src").mkdir()
        (wt_root / "src" / "helper.test.ts").write_text("export function tsTestSymbol() {}\n", encoding="utf-8")
        (wt_root / "AGENTS.md").write_text(
            "Example call `/api/users/123` uses `get_user` and `tsTestSymbol`.\n",
            encoding="utf-8",
        )

        res = CodeMapEngine(wt_root).check_docs()
        self.assertEqual(res["docs_checked"], ["AGENTS.md"])
        self.assertEqual(res["missing"], [])

    def test_ignores_mcp_tools_and_supports_glob_ignore_tokens(self) -> None:
        self.write(
            ".codemap.toml",
            """
            [docs]
            ignore_tokens = ["LLMWIKI/**"]
            """,
        )
        self.write("app.py", "def ok_fn():\n    return 1\n")
        self.write(
            "AGENTS.md",
            """
            Call `mcp__context7__query-docs` or `mcp__boardmark__create_task()` and read `LLMWIKI/notes/plan.md:12`.
            Broken: `missing_dir/ghost.md`, `stale_symbol_name`.
            """,
        )

        res = CodeMapEngine(self.root).check_docs()
        got = {(m["kind"], m["missing"]) for m in res["missing"]}
        self.assertEqual(got, {("path", "missing_dir/ghost.md"), ("name", "stale_symbol_name")})

    def test_recognizes_code_and_test_module_stems_without_extension(self) -> None:
        self.write("tests/test_billing_sync.py", "def test_ok():\n    assert True\n")
        self.write("src/sync_worker.ts", "export const ok = 1;\n")
        self.write(
            "AGENTS.md",
            "Run `test_billing_sync` and check `sync_worker`, not `test_deleted_module`.\n",
        )

        res = CodeMapEngine(self.root).check_docs()
        got = {(m["kind"], m["missing"]) for m in res["missing"]}
        self.assertEqual(got, {("name", "test_deleted_module")})

    def test_recognizes_gitignored_runtime_files_on_disk_but_honors_excludes(self) -> None:
        self.write(".gitignore", "*.json\n")
        self.write(".codemap.toml", '[project]\nexclude = ["ignored_dir/**"]\n')
        self.write("app/runtime_state.json", "{}\n")
        self.write("ignored_dir/excluded_state.json", "{}\n")
        self.write(
            "AGENTS.md",
            "Reads `runtime_state.json`, skips `excluded_state.json`, misses `missing_state.json`.\n",
        )

        res = CodeMapEngine(self.root).check_docs()
        got = {(m["kind"], m["missing"]) for m in res["missing"]}
        self.assertEqual(got, {("path", "excluded_state.json"), ("path", "missing_state.json")})

    def test_ignores_default_ignored_build_dir_tokens_but_flags_missing_paths(self) -> None:
        self.write("src/app.py", "def ok_fn():\n    return 1\n")
        self.write(
            "AGENTS.md",
            "Output goes to `dist/` and `build/`, never `src/missing.py`.\n",
        )

        res = CodeMapEngine(self.root).check_docs()
        self.assertEqual([(m["kind"], m["missing"]) for m in res["missing"]], [("path", "src/missing.py")])

    def test_ignores_language_builtins_external_docs_and_prefixed_names(self) -> None:
        sibling = self.root.parent / f"{self.root.name}-shared-notes"
        sibling.mkdir()
        (sibling / "index.md").write_text("shared notes\n", encoding="utf-8")
        self.write("src/risk.py", "risk_limit_usd = 1\nrisk_limit_pct = 2\n")
        self.write("docs/ops.md", "The host backup helper is `~/.local/bin/backup-tool.sh`.\n")
        self.write(
            "AGENTS.md",
            f"""
            Do not use `toISOString` for local dates. Ignore `otherOptions.enabled`.
            Limits live in `risk_limit`. Broken name: `ghost_limit`.
            Read `{sibling.name}/index.md` and `wiki/page.md` for background.
            Profile data lives in `~/.config/sample/PROFILE.md` next to `PROFILE.md`.
            Still flag `docs/missing.md`.
            Host helper `backup-tool.sh` is documented with the profile files.

            ## Task gate
            Call `get_workspace` then `move_task`.
            """,
        )
        try:
            res = CodeMapEngine(self.root).check_docs()
        finally:
            (sibling / "index.md").unlink(missing_ok=True)
            sibling.rmdir()
        self.assertEqual(
            [(m["kind"], m["missing"]) for m in res["missing"]],
            [("name", "ghost_limit"), ("path", "docs/missing.md")],
        )
