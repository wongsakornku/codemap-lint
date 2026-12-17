"""Tests for auto-discovery, .gitignore rules, and file classification."""
from __future__ import annotations

from code_map.config import load_config
from code_map.discovery import discover_files, find_project_root, rel_path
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

    def test_config_exclude_and_find_root(self) -> None:
        self.write(".codemap.toml", '[project]\nexclude = ["legacy/**"]\n')
        self.write("legacy/old.py", "x = 1\n")
        nested = self.write("pkg/mod/file.py", "x = 2\n")

        self.assertEqual(find_project_root(nested), self.root.resolve())
        cfg = load_config(self.root)
        disc = discover_files(self.root, cfg)
        py_rels = {rel_path(p, self.root) for p in disc.py_files}
        self.assertEqual(py_rels, {"pkg/mod/file.py"})
