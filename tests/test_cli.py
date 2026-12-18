"""End-to-end CLI subprocess tests verifying flags, JSON output, and exit codes."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import zipapp
from pathlib import Path

from tests.helpers import FakeRepoTestCase

_SRC_DIR = str(Path(__file__).resolve().parent.parent / "src")


class CLITests(FakeRepoTestCase):
    def _run_cli(self, *args: str) -> subprocess.CompletedProcess[str]:
        env = {**os.environ, "PYTHONPATH": _SRC_DIR}
        return subprocess.run(
            [sys.executable, "-m", "code_map", "--root", str(self.root), *args],
            capture_output=True,
            text=True,
            env=env,
        )

    def test_cli_check_exit_codes_and_json(self) -> None:
        self.write(
            "server.py",
            """
            from fastapi import FastAPI
            app = FastAPI()
            @app.get("/api/ping")
            def ping(): return {}
            """,
        )
        self.write("static/app.js", "fetch('/api/ping');\n")

        clean = self._run_cli("--check")
        self.assertEqual(clean.returncode, 0)
        self.assertIn("OK (0 wiring issues)", clean.stdout)

        # Add an unmapped fetch -> exit 1
        self.write("static/app.js", "fetch('/api/ping');\nfetch('/api/broken');\n")
        broken = self._run_cli("--check", "--json")
        self.assertEqual(broken.returncode, 1)
        data = json.loads(broken.stdout)
        self.assertEqual(data["unmapped_fetches"][0]["norm"], "/api/broken")

    def test_cli_reports_invalid_root_and_config(self) -> None:
        root_error = self._run_cli("--root", str(self.root / "absent"), "--check", "--json")
        self.assertEqual(root_error.returncode, 2)
        self.assertIn("project root", json.loads(root_error.stdout)["error"])

        config = self.write(".codemap.toml", "[project\n")
        for args in ((), ("--config", str(config))):
            with self.subTest(args=args):
                invalid = self._run_cli(*args, "--check", "--json")
                self.assertEqual(invalid.returncode, 2)
                self.assertIn("invalid configuration", json.loads(invalid.stdout)["error"])
                self.assertEqual(invalid.stderr, "")

    def test_zipapp_propagates_cli_exit_status(self) -> None:
        bundle = self.root / "codemap.pyz"
        zipapp.create_archive(_SRC_DIR, bundle, main="code_map.cli:run", compressed=True)
        self.write("client.js", "fetch('/api/unknown');")
        for args, code in ((("--check",), 1), (("--check-docs", "missing.md"), 2)):
            with self.subTest(args=args):
                proc = subprocess.run(
                    [sys.executable, str(bundle), "--root", str(self.root), *args, "--json"],
                    capture_output=True, text=True,
                )
                self.assertEqual(proc.returncode, code)
                self.assertTrue(json.loads(proc.stdout))

    def test_cli_checks_the_requested_hidden_doc_and_reports_missing_docs(self) -> None:
        self.write(".notes.md", "Call `missing_helper`.\n")
        self.write("notes.md", "Regular notes.\n")
        checked = self._run_cli("--check-docs", "./.notes.md", "--json")
        self.assertEqual(checked.returncode, 1)
        self.assertEqual(json.loads(checked.stdout)["docs_checked"], [".notes.md"])

        missing = self._run_cli("--check-docs", "notes.md", "missing.md", "*.txt", "--json")
        self.assertEqual(missing.returncode, 2)
        self.assertEqual(json.loads(missing.stdout), {
            "docs_checked": ["notes.md"], "missing_docs": ["missing.md", "*.txt"],
        })

    def test_cli_outline_find_and_strict(self) -> None:
        self.write("mod.py", "def my_helper():\n    return 1\n")
        self.write(".env.example", "DEAD_VAR=1\n")

        out = self._run_cli("--outline", "mod.py")
        self.assertEqual(out.returncode, 0)
        self.assertIn("my_helper", out.stdout)

        fnd = self._run_cli("--find", "my_helper")
        self.assertEqual(fnd.returncode, 0)
        self.assertIn("my_helper -> mod.py:1", fnd.stdout)

        # Info-only finding: exit 0 normally, exit 1 under --strict
        self.assertEqual(self._run_cli("--check").returncode, 0)
        self.assertEqual(self._run_cli("--check", "--strict").returncode, 1)

    def test_cli_external_config_flag(self) -> None:
        self.write("static/app.js", "fetch('/api/legacy');\n")
        ext_cfg = self.root / "_external_cfg.toml"
        ext_cfg.write_text('[baseline]\nunmapped_fetches = ["/api/legacy"]\n', encoding="utf-8")

        without_cfg = self._run_cli("--check")
        self.assertEqual(without_cfg.returncode, 1)

        with_cfg = self._run_cli("--config", str(ext_cfg), "--check")
        self.assertEqual(with_cfg.returncode, 0)
        self.assertIn("OK (0 wiring issues)", with_cfg.stdout)

        missing_cfg = self._run_cli("--config", "no_such_file.toml", "--check")
        self.assertEqual(missing_cfg.returncode, 2)

    def test_cli_find_exact_flag(self) -> None:
        self.write("a.py", "def on_message_received(): pass\n")
        self.write("b.py", "def on_message(): pass\n")
        res = self._run_cli("--find", "on_message", "--exact", "--json")
        self.assertEqual(res.returncode, 0)
        data = json.loads(res.stdout)
        defs = [d["name"] for d in data["python"]["definitions"]]
        self.assertEqual(defs, ["on_message"])

    def test_cli_find_case_sensitive_flag(self) -> None:
        self.write("a.py", "def port(): return 1\n")
        self.write("b.py", "PORT = 8080\n")
        res = self._run_cli("--find", "PORT", "--exact", "-s", "--json")
        self.assertEqual(res.returncode, 0)
        data = json.loads(res.stdout)
        defs = [d["name"] for d in data["python"]["definitions"]]
        self.assertEqual(defs, ["PORT"])

    def test_cli_json_prunes_empty_sections(self) -> None:
        self.write("Foo.java", "class Foo {\n    void run() {}\n}\n")

        fnd = self._run_cli("--find", "run", "--exact", "--json")
        self.assertEqual(fnd.returncode, 0)
        data = json.loads(fnd.stdout)
        self.assertEqual(data["query"], "run")
        self.assertIn("java", data)
        self.assertEqual([d["name"] for d in data["java"]["definitions"]], ["Foo.run"])
        for empty_key in ("python", "js", "routes", "fetches", "html", "dom_ids", "env", "tests"):
            self.assertNotIn(empty_key, data)

        chk = self._run_cli("--check", "--json")
        self.assertEqual(chk.returncode, 0)
        self.assertEqual(json.loads(chk.stdout), {})

    def test_cli_errors_only_and_compact_find_json(self) -> None:
        self.write("mod.py", "def my_helper():\n    return 1\n")
        self.write(".env.example", "DEAD_VAR=1\n")

        quiet_chk = self._run_cli("--check", "--errors-only")
        self.assertEqual(quiet_chk.returncode, 0)
        self.assertEqual(quiet_chk.stdout.strip(), "OK (0 wiring issues)")

        quiet_strict = self._run_cli("--check", "-q", "--strict", "--json")
        self.assertEqual(quiet_strict.returncode, 1)
        self.assertEqual(json.loads(quiet_strict.stdout), {})

        fnd = self._run_cli("--find", "my_helper", "--exact", "--json")
        self.assertEqual(fnd.returncode, 0)
        data = json.loads(fnd.stdout)
        self.assertNotIn("tests_total", data)
        self.assertNotIn("unclassified_total", data)

    def test_find_kind_filters_text_and_json(self) -> None:
        self.write("pages/api/tasks.ts", "export default function handler(req, res) {}")
        self.write("client.ts", "fetch('/api/tasks');")
        args = ("--find", "/api/tasks", "--kind", "caller")
        result = self._run_cli(*args)
        self.assertIn("[fetches]", result.stdout)
        self.assertNotIn("[routes]", result.stdout)
        data = json.loads(self._run_cli(*args, "--kind", "route", "--json").stdout)
        self.assertEqual(set(data), {"query", "routes", "fetches"})
        self.assertEqual(self._run_cli("--kind", "route").returncode, 2)
