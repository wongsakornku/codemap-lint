"""Tests for multi-hop --trace, entry-point plugins, and optional git hotspots."""
from __future__ import annotations

import contextlib
import importlib.metadata
import io
import json
import subprocess
from unittest import mock

from code_map import cli
from code_map.core.engine import CodeMapEngine
from code_map.core.hotspots import git_change_counts
from code_map.core.models import Finding, LayerFacts, Location, RouteDef
from code_map.core.plugins import discover_contract_checkers, discover_framework_adapters
from code_map.frameworks.common import normalize_api_path
from tests.helpers import FakeRepoTestCase


class _SampleAdapter:
    name = "sample_ext_framework"

    def detect(self, files, cache) -> bool:
        return bool(files.py_files)

    def extract_facts(self, files, root, cache, config) -> LayerFacts:
        return LayerFacts(
            routes=[RouteDef("GET", "/api/plugin-ok", normalize_api_path("/api/plugin-ok"), "plugin.py", 1)]
        )


class _SampleChecker:
    rule_id = "sample_ext_rule"

    def check(self, facts, files, root, cache, config) -> list[Finding]:
        return [
            Finding(
                rule_id=self.rule_id,
                severity="info",
                message="plugin checked",
                location=Location("app.py", 1),
            )
        ]


class _FakeEP:
    def __init__(self, name: str, value: str, obj) -> None:
        self.name = name
        self.value = value
        self._obj = obj

    def load(self):
        if isinstance(self._obj, BaseException):
            raise self._obj
        return self._obj


class TraceAndExtensionsTests(FakeRepoTestCase):
    def test_multi_hop_trace_chain_and_shortest_path(self) -> None:
        self.write(
            "backend/service.py",
            """
            def db_fetch(item_id: str):
                return {"id": item_id}

            def helper_query(item_id: str):
                return db_fetch(item_id)
            """,
        )
        self.write(
            "backend/api.py",
            """
            from fastapi import FastAPI
            from backend.service import helper_query

            app = FastAPI()

            @app.get("/api/widgets/{item_id}")
            def get_widget(item_id: str):
                return helper_query(item_id)
            """,
        )
        self.write(
            "frontend/widget.ts",
            """
            export async function loadWidget(id: string) {
                return fetch(`/api/widgets/${id}`);
            }
            """,
        )

        engine = CodeMapEngine(self.root)
        chain_res = engine.trace("loadWidget", max_depth=5)
        self.assertEqual(len(chain_res["chains"]), 1)
        rendered = json.dumps(chain_res)
        self.assertIn("GET /api/widgets/{}", rendered)
        self.assertIn("get_widget", rendered)
        self.assertIn("helper_query", rendered)
        self.assertIn("db_fetch", rendered)

        path_res = engine.trace("loadWidget", to="db_fetch", max_depth=6)
        self.assertTrue(path_res["found"])
        edges = path_res["path"]
        self.assertEqual(edges[0]["kind"], "fetches")
        self.assertEqual(edges[-1]["to"], "db_fetch")

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = cli.main(["--root", str(self.root), "--trace", "loadWidget", "--to", "db_fetch"])
        self.assertEqual(rc, 0)
        self.assertIn("--[fetches]-->", out.getvalue())
        self.assertIn("--[calls]-->", out.getvalue())

    def test_entry_point_plugin_discovery_and_fault_isolation(self) -> None:
        eps_adapters = [
            _FakeEP("good", "pkg:SampleAdapter", _SampleAdapter),
            _FakeEP("broken", "pkg:Broken", RuntimeError("bad import")),
            _FakeEP("invalid", "pkg:Invalid", object),
        ]
        eps_checkers = [_FakeEP("sample_rule", "pkg:SampleChecker", _SampleChecker)]

        def _fake_eps(*, group: str):
            if group == "codemap_lint.framework_adapters":
                return importlib.metadata.EntryPoints(eps_adapters)
            if group == "codemap_lint.checkers":
                return importlib.metadata.EntryPoints(eps_checkers)
            return importlib.metadata.EntryPoints(())

        self.write("app.py", "x = 1\n")
        self.write("client.js", "fetch('/api/plugin-ok');\n")

        with mock.patch("code_map.core.plugins.importlib.metadata.entry_points", side_effect=_fake_eps):
            adapters, a_diags = discover_framework_adapters()
            checkers, c_diags = discover_contract_checkers()
            self.assertEqual([a.name for a in adapters], ["sample_ext_framework"])
            self.assertEqual([c.rule_id for c in checkers], ["sample_ext_rule"])
            self.assertEqual(len(a_diags), 2)
            self.assertEqual(c_diags, [])

            res = CodeMapEngine(self.root).check()
            self.assertEqual(res["unmapped_fetches"], [])
            self.assertEqual(len(res["plugin_findings"]), 1)
            self.assertEqual(res["plugin_findings"][0]["rule_id"], "sample_ext_rule")
            self.assertTrue(any(d["code"] == "PLUGIN_LOAD_ERROR" for d in res["diagnostics"]))

    def test_git_hotspots_graceful_fallback_and_repo_counts(self) -> None:
        self.write("plain.py", "x = 1\n")
        self.assertEqual(git_change_counts(self.root), {})

        env = {
            **subprocess.os.environ,
            "GIT_AUTHOR_NAME": "Test",
            "GIT_AUTHOR_EMAIL": "test@example.com",
            "GIT_COMMITTER_NAME": "Test",
            "GIT_COMMITTER_EMAIL": "test@example.com",
        }
        subprocess.run(["git", "-C", str(self.root), "init"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(self.root), "add", "plain.py"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(self.root), "commit", "-m", "init"], check=True, capture_output=True, env=env)
        self.write("plain.py", "x = 2\n")
        subprocess.run(["git", "-C", str(self.root), "add", "plain.py"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(self.root), "commit", "-m", "edit"], check=True, capture_output=True, env=env)

        counts = git_change_counts(self.root)
        self.assertEqual(counts.get("plain.py"), 2)

        chk = CodeMapEngine(self.root).check(hotspots=True)
        self.assertEqual(chk["hotspots"][0], {"file": "plain.py", "commits": 2})

    def test_nextjs_app_router_trace_traverses_into_handler_and_helper(self) -> None:
        self.write(
            "src/lib/repo.ts",
            """
            export function saveItem(name: string) {
                return name.trim();
            }
            """,
        )
        self.write(
            "src/app/api/items/route.ts",
            """
            import { saveItem } from "../../../lib/repo";

            export async function POST(req: Request) {
                return saveItem("sample");
            }
            """,
        )
        self.write(
            "src/components/Form.tsx",
            """
            export async function submitItem() {
                return fetch("/api/items", { method: "POST" });
            }
            """,
        )

        res = CodeMapEngine(self.root).trace("/api/items", max_depth=4)
        rendered = json.dumps(res)
        self.assertIn("POST /api/items", rendered)
        self.assertIn("POST", rendered)
        self.assertIn("saveItem", rendered)

        path_res = CodeMapEngine(self.root).trace("submitItem", to="saveItem", max_depth=5)
        self.assertTrue(path_res["found"])
        self.assertEqual([edge["kind"] for edge in path_res["path"]], ["fetches", "handles", "calls"])
