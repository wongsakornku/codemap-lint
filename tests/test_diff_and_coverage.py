"""Tests for --diff blast radius, scan_coverage honesty metadata, and Output Standard Next: hints."""
from __future__ import annotations

import contextlib
import io
import json
import subprocess
from pathlib import Path

from code_map import cli
from tests.helpers import FakeRepoTestCase


def _git(root: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [
            "git",
            "-C",
            str(root),
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            *args,
        ],
        capture_output=True,
        text=True,
        check=True,
    )


class DiffAndCoverageTests(FakeRepoTestCase):
    def _run_cli(self, *args: str) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = cli.main(["--root", str(self.root), *args])
        return rc, out.getvalue(), err.getvalue()

    def test_diff_working_tree_untracked_ref_and_hub_detection(self) -> None:
        _git(self.root, "init")
        self.write(
            "server.py",
            """
            from fastapi import FastAPI
            app = FastAPI()

            def shared_helper():
                return {"ok": True}

            @app.get("/api/items")
            def get_items():
                return shared_helper()

            @app.get("/api/legacy")
            def legacy():
                return {"old": True}
            """,
        )
        self.write(
            "client.js",
            """
            export function loadItems() {
                return fetch("/api/items");
            }
            export function loadLegacy() {
                return fetch("/api/legacy");
            }
            """,
        )
        for idx in (1, 2, 3):
            self.write(
                f"svc{idx}.py",
                f"""
                from server import shared_helper
                def run_{idx}():
                    return shared_helper()
                """,
            )
        _git(self.root, "add", ".")
        _git(self.root, "commit", "-m", "initial")

        # Edit server.py: remove /api/legacy and add SQL query; add untracked file
        self.write(
            "server.py",
            """
            from fastapi import FastAPI
            app = FastAPI()

            def shared_helper():
                return {"ok": True}

            @app.get("/api/items")
            def get_items():
                sql = "SELECT id FROM items WHERE active = 1"
                return shared_helper()
            """,
        )
        self.write("notes.py", "def extra():\n    return 1\n")

        rc, stdout, _ = self._run_cli("--diff", "--json")
        self.assertEqual(rc, 0)
        data = json.loads(stdout)
        self.assertEqual(data["ref"], "HEAD")
        changed_map = {e["file"]: e["status"] for e in data["changed_files"]}
        self.assertEqual(changed_map["server.py"], "M")
        self.assertEqual(changed_map["notes.py"], "A")
        self.assertEqual([r["path"] for r in data["routes_in_changed"]], ["/api/items"])
        self.assertEqual([c["file"] for c in data["impacted_callers"]], ["client.js"])
        self.assertFalse(data["impacted_callers"][0]["in_changed_file"])

        # Call-graph hub detection (svc1.py, svc2.py, svc3.py, plus client.js API caller)
        cg = {item["file"]: item for item in data["call_graph_impact"]}
        self.assertIn("server.py", cg)
        self.assertTrue(cg["server.py"]["hub"])
        self.assertGreaterEqual(len(cg["server.py"]["external_dependents"]), 3)
        for dep in ("svc1.py", "svc2.py", "svc3.py", "client.js"):
            self.assertIn(dep, cg["server.py"]["external_dependents"])

        # SQL in changed files
        self.assertEqual(len(data["sql_in_changed"]), 1)
        self.assertEqual(data["sql_in_changed"][0]["kind"], "select")

        # Deleted route surfaces as wiring error
        self.assertGreaterEqual(data["wiring_error_count"], 1)
        self.assertEqual(
            [f["raw"] for f in data["wiring_errors"]["unmapped_fetches"]],
            ["/api/legacy"],
        )
        self.assertEqual(data["scan_coverage"]["status"], "complete")

        # --strict exits 1 on wiring errors
        rc_strict, _, _ = self._run_cli("--diff", "--strict", "--json")
        self.assertEqual(rc_strict, 1)

        # Text output includes sections, HUB threshold, Coverage, and Next:
        rc_txt, text, _ = self._run_cli("--diff")
        self.assertEqual(rc_txt, 0)
        self.assertIn("# diff: 2 changed file(s) (vs HEAD)", text)
        self.assertIn("[HUB: threshold 3+]", text)
        self.assertIn("[routes_in_changed]", text)
        self.assertIn("[impacted_callers]", text)
        self.assertIn("[sql_in_changed]", text)
        self.assertIn("[wiring_errors]", text)
        self.assertIn("Coverage: complete", text)
        self.assertIn("Next: codemap-lint --trace /api/items --direction both --depth 2", text)

        # Commit changes and test --diff HEAD~1
        _git(self.root, "add", ".")
        _git(self.root, "commit", "-m", "drop legacy route")
        rc_ref, ref_out, _ = self._run_cli("--diff", "HEAD~1", "--json")
        self.assertEqual(rc_ref, 0)
        ref_data = json.loads(ref_out)
        self.assertEqual(ref_data["ref"], "HEAD~1")
        self.assertEqual({e["file"] for e in ref_data["changed_files"]}, {"server.py", "notes.py"})

    def test_diff_errors_for_non_git_invalid_ref_flag_injection_and_explain_config(self) -> None:
        self.write("app.py", "def ok(): return 1\n")

        # Non-git directory
        rc, out, _ = self._run_cli("--diff", "--json")
        self.assertEqual(rc, 1)
        data = json.loads(out)
        self.assertEqual(data["scan_coverage"]["status"], "unavailable")
        self.assertEqual(data["scan_coverage"]["reason"], "git_unavailable")

        rc_txt, txt, _ = self._run_cli("--diff")
        self.assertEqual(rc_txt, 1)
        self.assertIn("Coverage: unavailable (git_unavailable)", txt)

        # Explain-config conflict
        rc_conflict, _, _ = self._run_cli("--explain-config", "--diff")
        self.assertEqual(rc_conflict, 2)

        # Flag injection guard inside a git repo
        _git(self.root, "init")
        _git(self.root, "add", ".")
        _git(self.root, "commit", "-m", "init")
        rc_flag, flag_out, _ = self._run_cli("--diff=-p", "--json")
        self.assertEqual(rc_flag, 1)
        self.assertEqual(json.loads(flag_out)["scan_coverage"]["reason"], "invalid_git_ref")

        # Unknown ref
        rc_bad, bad_out, _ = self._run_cli("--diff", "nonexistent-ref-xyz", "--json")
        self.assertEqual(rc_bad, 1)
        self.assertEqual(json.loads(bad_out)["scan_coverage"]["reason"], "invalid_git_ref")

    def test_scan_coverage_partial_and_text_hints(self) -> None:
        self.write(".codemap.toml", "[project]\nmax_file_bytes = 200\n")
        self.write("big.py", "x = '" + ("a" * 400) + "'\n")
        self.write("broken.py", "from fastapi import FastAPI\n@app.get('/x')\ndef broken(:\n    pass\n")
        self.write("client.js", "import axios from 'axios';\naxios.get('/api/x', {baseURL: host});\n")
        self.write("repo.py", "def get_row(name):\n    q = f'SELECT * FROM users WHERE name = {name}'\n    return q\n")

        # --check partial coverage
        rc_chk, chk_json, _ = self._run_cli("--check", "--json")
        self.assertEqual(rc_chk, 0)
        chk = json.loads(chk_json)
        self.assertEqual(chk["scan_coverage"]["status"], "partial")
        codes = {g["code"] for g in chk["scan_coverage"]["gaps"]}
        self.assertEqual(codes, {"skipped_oversized", "diagnostics", "unresolved_origins"})

        _, chk_txt, _ = self._run_cli("--check")
        self.assertIn("Coverage: partial (", chk_txt)
        self.assertIn("Next: codemap-lint --doctor", chk_txt)

        # -q strips scan_coverage
        _, q_txt, _ = self._run_cli("--check", "-q")
        self.assertNotIn("Coverage:", q_txt)
        self.assertNotIn("Next:", q_txt)
        _, q_json, _ = self._run_cli("--check", "-q", "--json")
        self.assertNotIn("scan_coverage", json.loads(q_json))

        # --sql partial coverage (oversized + dynamic SQL)
        _, sql_json, _ = self._run_cli("--sql", "--json")
        sql_data = json.loads(sql_json)
        self.assertEqual(sql_data["scan_coverage"]["status"], "partial")
        sql_codes = {g["code"] for g in sql_data["scan_coverage"]["gaps"]}
        self.assertIn("skipped_oversized", sql_codes)
        self.assertIn("dynamic_sql", sql_codes)

        _, sql_txt, _ = self._run_cli("--sql")
        self.assertIn("Coverage: partial (", sql_txt)
        self.assertIn("Next: codemap-lint --sql --all --json", sql_txt)

        # --doctor always includes scan_coverage
        _, doc_json, _ = self._run_cli("--doctor", "--json")
        self.assertEqual(json.loads(doc_json)["scan_coverage"]["status"], "partial")
        _, doc_txt, _ = self._run_cli("--doctor")
        self.assertIn("Coverage: partial (", doc_txt)

        # --find includes scan_coverage when partial
        _, find_json, _ = self._run_cli("--find", "get_row", "--json")
        self.assertEqual(json.loads(find_json)["scan_coverage"]["status"], "partial")
        _, find_txt, _ = self._run_cli("--find", "get_row")
        self.assertIn("Coverage: partial (", find_txt)

        # --trace includes scan_coverage when partial and Next: hint
        _, tr_json, _ = self._run_cli("--trace", "get_row", "--json")
        self.assertEqual(json.loads(tr_json)["scan_coverage"]["status"], "partial")
        _, tr_txt, _ = self._run_cli("--trace", "get_row")
        self.assertIn("Coverage: partial (", tr_txt)
        self.assertIn("Next: codemap-lint --trace get_row --direction both --depth 4", tr_txt)

    def test_diff_go_call_graph_hub(self) -> None:
        self.write("go.mod", "module example.com/app\n\ngo 1.22\n")
        self.write("helper.go", "package main\nfunc CoreHelper() int { return 1 }\n")
        for name in ("a", "b", "c"):
            self.write(f"{name}.go", f"package main\nfunc Call{name.upper()}() int {{ return CoreHelper() }}\n")
        _git(self.root, "init")
        _git(self.root, "add", ".")
        _git(self.root, "commit", "-m", "init")
        self.write("helper.go", "package main\nfunc CoreHelper() int { return 2 }\n")

        rc, out, _ = self._run_cli("--diff", "--json")
        self.assertEqual(rc, 0)
        data = json.loads(out)
        self.assertEqual(len(data["call_graph_impact"]), 1)
        cg = data["call_graph_impact"][0]
        self.assertEqual(cg["file"], "helper.go")
        self.assertTrue(cg["hub"])
        self.assertEqual(cg["external_dependents"], ["a.go", "b.go", "c.go"])
        self.assertEqual(len(cg["callers"]), 3)

    def test_diff_unresolved_wrapper_and_method_aware_dependents(self) -> None:
        self.write(
            ".codemap.toml",
            '[[wrappers.http]]\nmodule = "http.js"\nsymbol = "req"\nmethod_arg = 0\npath_arg = 1\n',
        )
        self.write("http.js", "export function req(m, p) { return fetch(p, { method: m }); }\n")
        self.write("client.js", 'import { req } from "./http.js";\nexport function go(p) { return req("GET", p); }\n')
        self.write(
            "get_items.py",
            'from fastapi import FastAPI\napp = FastAPI()\n@app.get("/api/items")\ndef list_items(): return []\n',
        )
        self.write(
            "post_items.py",
            'from fastapi import FastAPI\napp = FastAPI()\n@app.post("/api/items")\ndef create_item(): return {}\n',
        )
        self.write("ui.js", 'export function save() { return fetch("/api/items", { method: "POST" }); }\n')
        _git(self.root, "init")
        _git(self.root, "add", ".")
        _git(self.root, "commit", "-m", "init")

        self.write("client.js", 'import { req } from "./http.js";\nexport function go(p) { return req("POST", p); }\n')
        self.write(
            "get_items.py",
            'from fastapi import FastAPI\napp = FastAPI()\n@app.get("/api/items")\ndef list_items(): return [1]\n',
        )
        self.write(
            "post_items.py",
            'from fastapi import FastAPI\napp = FastAPI()\n@app.post("/api/items")\ndef create_item(): return {"ok": 1}\n',
        )

        rc, out, _ = self._run_cli("--diff", "--json")
        self.assertEqual(rc, 0)
        data = json.loads(out)
        # Unresolved-path wrapper call appears in calls_in_changed
        self.assertEqual(len(data["calls_in_changed"]), 1)
        call = data["calls_in_changed"][0]
        self.assertEqual(call["status"], "unresolved_wrapper")
        self.assertEqual(call["wrapper"], "req")
        self.assertEqual(call["unresolved_arguments"], ["path"])

        _, txt, _ = self._run_cli("--diff")
        self.assertIn("POST req() -> client.js:2 [unresolved_wrapper]", txt)

        # Only post_items.py gets ui.js as external dependent
        cg_map = {item["file"]: item["external_dependents"] for item in data["call_graph_impact"]}
        self.assertEqual(cg_map, {"post_items.py": ["ui.js"]})

    def test_trace_to_depth_hint_and_in_root_parse_cache(self) -> None:
        self.write("app.py", "def alpha():\n    return 1\ndef beta():\n    return 2\n")
        rc, txt, _ = self._run_cli("--trace", "alpha", "--to", "beta", "--depth", "8")
        self.assertEqual(rc, 1)
        self.assertIn("Next: codemap-lint --trace alpha --direction both --depth 10", txt)
        _, json_out, _ = self._run_cli("--trace", "alpha", "--to", "beta", "--depth", "8", "--json")
        self.assertNotIn("max_depth", json.loads(json_out))

        # In-root --parse-cache keeps files_scanned stable across repeated runs
        cache_dir = self.root / ".codemap-cache"
        _, doc1, _ = self._run_cli("--parse-cache", str(cache_dir), "--check", "--json")
        self.assertEqual(json.loads(doc1)["scan_coverage"]["status"], "complete") if "scan_coverage" in json.loads(doc1) else None
        _, d1, _ = self._run_cli("--parse-cache", str(cache_dir), "--doctor", "--json")
        _, d2, _ = self._run_cli("--parse-cache", str(cache_dir), "--doctor", "--json")
        _, d3, _ = self._run_cli("--parse-cache", str(cache_dir), "--check", "--json")
        n1 = json.loads(d1)["scan_coverage"]["files_scanned"]
        n2 = json.loads(d2)["scan_coverage"]["files_scanned"]
        self.assertEqual(n1, 1)
        self.assertEqual(n2, 1)
        self.assertNotIn("scan_coverage", json.loads(d3))
