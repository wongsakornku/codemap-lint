"""Tests for auto-discovery, .gitignore rules, and file classification."""
from __future__ import annotations

import json
import tempfile
from pathlib import Path
from unittest.mock import patch

from code_map.config import load_config
from code_map.core.engine import CodeMapEngine
from code_map.discovery import (
    discover_files,
    find_nested_git_repos,
    find_project_root,
    rel_path,
    unsafe_auto_root_reason,
)
from code_map.formatters.json_fmt import format_json
from code_map.formatters.text import format_check
from tests.helpers import FakeRepoTestCase


class DiscoveryTests(FakeRepoTestCase):
    def test_gitignore_negation_and_default_ignores(self) -> None:
        self.write(
            ".gitignore",
            """
            # ignore logs and generated files
            *.log
            generated/*
            !generated/keep.py
            /root_only.py
            """,
        )
        self.write("app.py", "x = 1\n")
        self.write("debug.log", "ignored\n")
        self.write("root_only.py", "ignored = True\n")
        self.write("sub/root_only.py", "kept = True\n")
        self.write("generated/skip.py", "skip = 1\n")
        self.write("generated/keep.py", "keep = 1\n")
        self.write("node_modules/pkg/index.js", "function ignored() {}\n")
        self.write(".venv/lib/site.py", "x = 1\n")
        self.write("static/vendor/lib.js", "function v() {}\n")
        self.write("static/app.min.js", "function m() {}\n")
        self.write("static/app.js", "function ok() {}\n")
        self.write("tests/test_app.py", "def test_ok(): pass\n")
        self.write("templates/index.html", "<div></div>\n")
        self.write(".env.example", "API_KEY=\n")
        self.write("run.sh", "echo $API_KEY\n")

        cfg = load_config(self.root)
        disc = discover_files(self.root, cfg)

        py_rels = {rel_path(p, self.root) for p in disc.py_files}
        test_rels = {rel_path(p, self.root) for p in disc.py_test_files}
        js_rels = {rel_path(p, self.root) for p in disc.js_files}
        js_nv_rels = {rel_path(p, self.root) for p in disc.js_non_vendor_files}

        self.assertIn("app.py", py_rels)
        self.assertIn("sub/root_only.py", py_rels)
        self.assertNotIn("root_only.py", py_rels)
        self.assertNotIn("generated/skip.py", py_rels)
        self.assertIn("generated/keep.py", py_rels)
        self.assertNotIn(".venv/lib/site.py", py_rels)

        self.assertEqual(test_rels, {"tests/test_app.py"})
        self.assertEqual(js_rels, {"static/app.js", "static/app.min.js", "static/vendor/lib.js"})
        self.assertEqual(js_nv_rels, {"static/app.js"})
        self.assertEqual([rel_path(p, self.root) for p in disc.html_files], ["templates/index.html"])
        self.assertEqual([rel_path(p, self.root) for p in disc.env_files], [".env.example"])
        self.assertEqual([rel_path(p, self.root) for p in disc.shell_files], ["run.sh"])

    def test_gitignored_application_yml_still_satisfies_value_keys(self) -> None:
        self.write(".gitignore", "*application.yml\n")
        self.write(
            "src/main/resources/application.yml",
            """
            encryptPassword:
              aig: #placeholder#
            """,
        )
        self.write(
            "src/main/java/com/example/App.java",
            """
            package com.example;

            import org.springframework.beans.factory.annotation.Value;

            public class App {
                @Value("${encryptPassword.aig}")
                private String key;
            }
            """,
        )
        self.assertEqual(CodeMapEngine(self.root).check()["unknown_setting_reads"], [])
        self.write(".codemap.toml", '[project]\nexclude = ["**/application.yml"]\n')
        self.assertEqual(discover_files(self.root, load_config(self.root)).spring_config_files, [])

    def test_config_exclude_and_find_root(self) -> None:
        self.write(".codemap.toml", '[project]\nexclude = ["legacy/**"]\n')
        self.write("legacy/old.py", "x = 1\n")
        nested = self.write("pkg/mod/file.py", "x = 2\n")

        self.assertEqual(find_project_root(nested), self.root.resolve())
        cfg = load_config(self.root)
        disc = discover_files(self.root, cfg)
        py_rels = {rel_path(p, self.root) for p in disc.py_files}
        self.assertEqual(py_rels, {"pkg/mod/file.py"})

    def test_skips_generated_dirs_and_large_or_minified_bundles(self) -> None:
        self.write("app.py", "x = 1\n")
        self.write("static/app.js", "function ok() {}\n")
        self.write("graphify-out/graph.html", "<div>generated</div>\n")
        self.write("coverage/index.html", "<div>cov</div>\n")
        # >16 KB minified single-line JS bundle (>2000-char line)
        self.write("static/bundle.js", "var a=1;" * 2500 + "\n")
        # >512 KB multi-line HTML generated file
        self.write("static/huge.html", ("<div>line</div>\n" * 35000))

        cfg = load_config(self.root)
        disc = discover_files(self.root, cfg)
        all_rels = {rel_path(p, self.root) for p in disc.all_files}

        self.assertIn("app.py", all_rels)
        self.assertIn("static/app.js", all_rels)
        self.assertNotIn("graphify-out/graph.html", all_rels)
        self.assertNotIn("coverage/index.html", all_rels)
        self.assertNotIn("static/bundle.js", all_rels)
        self.assertNotIn("static/huge.html", all_rels)

        # Explicitly disabling max_file_bytes allows non-minified large files
        self.write(".codemap.toml", "[project]\nmax_file_bytes = 0\n")
        cfg_unlimited = load_config(self.root)
        disc_unlimited = discover_files(self.root, cfg_unlimited)
        unlimited_rels = {rel_path(p, self.root) for p in disc_unlimited.all_files}
        self.assertIn("static/huge.html", unlimited_rels)
        self.assertNotIn("static/bundle.js", unlimited_rels)

    def test_auto_ignores_ai_and_git_worktree_dirs(self) -> None:
        self.write("src/app.py", "def ok():\n    return 1\n")
        self.write(".kilo/worktrees/feature-a/src/app.py", "def dup():\n    return 2\n")
        self.write(".cursor/worktrees/feature-b/index.js", "function dup() {}\n")
        self.write(".claude/worktrees/feature-c/mod.py", "def dup():\n    return 3\n")
        self.write(".worktrees/hotfix/helper.py", "def dup():\n    return 4\n")

        cfg = load_config(self.root)
        disc = discover_files(self.root, cfg)
        all_rels = {rel_path(p, self.root) for p in disc.all_files}

        self.assertEqual(all_rels, {"src/app.py"})

    def test_cjs_cts_mts_and_scoped_nested_gitignore(self) -> None:
        self.write("sub_a/.gitignore", "*.generated.ts\n")
        self.write("sub_a/schema.generated.ts", "export const A = 1;\n")
        self.write("sub_b/schema.generated.ts", "export const B = 2;\n")
        self.write("scripts/worker.cjs", "function runCjs() {}\n")
        self.write("src/mod.cts", "export function runCts() {}\n")
        self.write("src/util.mts", "export const runMts = () => 1;\n")
        self.write("src/util.test.mts", "test('mts', () => {});\n")

        cfg = load_config(self.root)
        disc = discover_files(self.root, cfg)
        ts_rels = {rel_path(p, self.root) for p in disc.ts_files}
        ts_test_rels = {rel_path(p, self.root) for p in disc.ts_test_files}
        js_rels = {rel_path(p, self.root) for p in disc.js_files}

        self.assertNotIn("sub_a/schema.generated.ts", ts_rels)
        self.assertIn("sub_b/schema.generated.ts", ts_rels)
        self.assertIn("src/mod.cts", ts_rels)
        self.assertIn("src/util.mts", ts_rels)
        self.assertIn("src/util.test.mts", ts_test_rels)
        self.assertIn("scripts/worker.cjs", js_rels)

    def test_ignores_standard_ecosystem_cache_dirs(self) -> None:
        self.write("src/app.js", "function ok() {}\n")
        self.write(".cache/artifact.js", "function skip1() {}\n")
        self.write(".vite/deps/chunk.js", "function skip2() {}\n")
        self.write(".output/server/index.mjs", "function skip3() {}\n")
        self.write(".astro/types.ts", "export type T = string;\n")

        disc = discover_files(self.root, load_config(self.root))
        all_rels = {rel_path(p, self.root) for p in disc.all_files}
        self.assertEqual(all_rels, {"src/app.js"})

    def test_nested_git_repos_hint(self) -> None:
        (self.root / "repo_a" / ".git").mkdir(parents=True)
        (self.root / "repo_b" / ".git").mkdir(parents=True)
        self.write("repo_a/app.py", "def a(): return 1\n")
        self.write("repo_b/app.js", "fetch('/api/from-b');\n")

        self.assertEqual(find_nested_git_repos(self.root), ["repo_a", "repo_b"])
        check = CodeMapEngine(self.root).check()
        self.assertEqual(check["nested_git_repos"], ["repo_a", "repo_b"])
        self.assertEqual(check["skipped"], "nested_git_repos")
        self.assertEqual(check["duplicate_routes"], [])
        self.assertEqual(check["suspected_setting_typos"], {})
        self.assertEqual(check["unmapped_fetches"], [])
        self.assertEqual(check["coverage"]["route_paths"], 0)
        self.assertEqual(check["coverage"]["checked_requests"], 0)
        text = format_check(check)
        self.assertIn("SKIPPED", text)
        self.assertNotIn("OK (0 wiring issues)", text)
        self.assertIn("info nested_git_repos:", text)
        self.assertIn("repo_a, repo_b", text)

        import io
        from contextlib import redirect_stdout

        from code_map import cli

        buf = io.StringIO()
        with redirect_stdout(buf):
            rc = cli.main(["--root", str(self.root), "--check", "--full", "-q"])
        self.assertEqual(rc, 2)
        self.assertIn("SKIPPED", buf.getvalue())
        self.assertIn("info nested_git_repos:", buf.getvalue())
        self.assertNotIn("OK (0 wiring issues)", buf.getvalue())

        # Single child git repo or marked root suppresses hint and prunes from compact JSON
        (self.root / "repo_b" / ".git").rmdir()
        self.assertEqual(find_nested_git_repos(self.root), [])
        single_check = CodeMapEngine(self.root).check()
        self.assertEqual(single_check["nested_git_repos"], [])
        self.assertNotIn("nested_git_repos", json.loads(format_json(single_check)))

        (self.root / "repo_b" / ".git").mkdir(parents=True)
        (self.root / ".git").mkdir()
        self.assertEqual(find_nested_git_repos(self.root), [])

    def test_skips_sql_backup_dumps_but_keeps_migrations_and_schemas(self) -> None:
        self.write("db/migrations/V001.sql", "CREATE TABLE items (id INT);\n")
        self.write("migrations/001_backup_table.sql", "CREATE TABLE backup_log (id INT);\n")
        self.write("data/seed.sql", "INSERT INTO items VALUES (1);\n")
        self.write("data/backup_session_log_2026-01-15.sql", "INSERT INTO logs VALUES ('noise');\n")
        self.write("dumps/prod.dump.sql", "INSERT INTO items VALUES (2);\n")
        self.write("backups/session_backup_2026-01-01.sql", "INSERT INTO logs VALUES ('old');\n")

        disc = discover_files(self.root, load_config(self.root))
        other_rels = {rel_path(p, self.root) for p in disc.other_files}
        self.assertEqual(
            other_rels,
            {"db/migrations/V001.sql", "migrations/001_backup_table.sql", "data/seed.sql"},
        )

    def test_respects_git_info_exclude_with_git_precedence(self) -> None:
        self.write(".git/info/exclude", "scratch_notes.md\n*.log\n")
        self.write(".gitignore", "!keep.log\n")
        self.write("src/app.py", "def run():\n    return 1\n")
        self.write("scratch_notes.md", "# local\n")
        self.write("debug.log", "ignored log\n")
        self.write("keep.log", "kept log\n")

        disc = discover_files(self.root, load_config(self.root))
        all_rels = {rel_path(p, self.root) for p in disc.all_files}
        self.assertEqual(all_rels, {".gitignore", "keep.log", "src/app.py"})

    def test_respects_git_info_exclude_in_worktree(self) -> None:
        with tempfile.TemporaryDirectory() as git_tmp:
            main_git = Path(git_tmp) / "main_git"
            wt_git = main_git / "worktrees" / "wt1"
            (main_git / "info").mkdir(parents=True)
            wt_git.mkdir(parents=True)
            (main_git / "info" / "exclude").write_text("local_draft.md\n", encoding="utf-8")
            (wt_git / "commondir").write_text("../..\n", encoding="utf-8")

            self.write(".git", f"gitdir: {wt_git}\n")
            self.write("src/app.py", "def run():\n    return 1\n")
            self.write("local_draft.md", "# draft\n")

            disc = discover_files(self.root, load_config(self.root))
            all_rels = {rel_path(p, self.root) for p in disc.all_files}
            self.assertEqual(all_rels, {"src/app.py"})

    def test_skips_extra_ignored_dirs_lockfiles_generated_temp_and_min_css(self) -> None:
        self.write("src/app.py", "def ok():\n    return 1\n")
        self.write("src/styles.css", "body { color: #111; }\n")
        self.write("static/theme.min.css", "body{color:#111}\n")
        self.write("static/app.js", "function ok() {}\n")
        self.write("third_party/lib.js", "function thirdParty() {}\n")
        self.write("static/vendor.chunk.js", "function chunked() {}\n")

        # Ignored IDE/report/notebook directories
        self.write(".idea/workspace.xml", "<project/>\n")
        self.write("playwright-report/index.html", "<html></html>\n")
        self.write(".ipynb_checkpoints/nb.py", "x = 1\n")

        # Lockfiles
        self.write("pnpm-lock.yaml", "lockfileVersion: '9.0'\n")
        self.write("uv.lock", "version = 1\n")

        # Generated protobuf files
        self.write("proto/service_pb2.py", "class Msg: pass\n")
        self.write("proto/service_pb2_grpc.py", "class Stub: pass\n")
        self.write("proto/client_pb.ts", "export const Client = {};\n")
        self.write("proto/client_pb.js", "export const Client = {};\n")

        # Temp / backup / sourcemap files
        self.write("static/app.js.map", "{}\n")
        self.write("static/style.css.map", "{}\n")
        self.write("notes.md.bak", "old\n")
        self.write("draft.py~", "x = 1\n")
        self.write(".view.py.swp", "swap\n")

        disc = discover_files(self.root, load_config(self.root))
        all_rels = {rel_path(p, self.root) for p in disc.all_files}
        py_rels = {rel_path(p, self.root) for p in disc.py_files}
        ts_rels = {rel_path(p, self.root) for p in disc.ts_files}
        js_nv_rels = {rel_path(p, self.root) for p in disc.js_non_vendor_files}
        css_rels = {rel_path(p, self.root) for p in disc.css_files}
        other_rels = {rel_path(p, self.root) for p in disc.other_files}

        self.assertEqual(py_rels, {"src/app.py"})
        self.assertEqual(ts_rels, set())
        self.assertEqual(js_nv_rels, {"static/app.js"})
        self.assertEqual(css_rels, {"src/styles.css"})
        self.assertEqual(other_rels, set())
        for skipped in (
            ".idea/workspace.xml",
            "playwright-report/index.html",
            ".ipynb_checkpoints/nb.py",
            "static/app.js.map",
            "static/style.css.map",
            "notes.md.bak",
            "draft.py~",
            ".view.py.swp",
        ):
            self.assertNotIn(skipped, all_rels)

    def test_unsafe_auto_root_reason(self) -> None:
        users_root = self.root / "users"
        fake_home = users_root / "alice"
        normal_dir = fake_home / "work"
        normal_dir.mkdir(parents=True)

        with patch.object(Path, "home", return_value=fake_home):
            self.assertEqual(unsafe_auto_root_reason(Path(self.root.anchor)), "filesystem root")
            self.assertEqual(unsafe_auto_root_reason(fake_home), "home directory")
            self.assertEqual(unsafe_auto_root_reason(users_root), "users root directory")
            self.assertIsNone(unsafe_auto_root_reason(normal_dir))

            (fake_home / ".codemap.toml").write_text("", encoding="utf-8")
            self.assertIsNone(unsafe_auto_root_reason(fake_home))
            (fake_home / ".codemap.toml").unlink()
            (fake_home / ".git").mkdir()
            self.assertIsNone(unsafe_auto_root_reason(fake_home))

    def test_discovers_non_lockfile_json_and_skips_lockfiles_and_minified_json(self) -> None:
        self.write("package.json", '{"name": "demo"}\n')
        self.write("src/levels.json", '{"name": "Pine Hollow"}\n')
        self.write("package-lock.json", '{"lockfileVersion": 3}\n')
        self.write("npm-shrinkwrap.json", '{"lockfileVersion": 3}\n')
        self.write("data/large.min.json", '{"a":1}\n')
        # >16 KB single-line JSON dump (>2000-char line)
        self.write("data/dump.json", '{"items":[' + ",".join('{"k":"val"}' for _ in range(2000)) + "]}\n")

        disc = discover_files(self.root, load_config(self.root))
        other_rels = {rel_path(p, self.root) for p in disc.other_files}
        self.assertEqual(other_rels, {"package.json", "src/levels.json"})
