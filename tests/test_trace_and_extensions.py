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

    def test_trace_multi_method_route_depth_limit_nested_fn_and_verb_isolation(self) -> None:
        self.write(
            "backend/routes.py",
            """
            from fastapi import FastAPI
            app = FastAPI()

            def leaf_step():
                return 1

            def nested_only():
                return 2

            def outer_handler(item_id: str):
                def inner():
                    return nested_only()
                return leaf_step()

            @app.get("/api/widgets/{item_id}")
            def read_widget(item_id: str):
                return outer_handler(item_id)

            @app.post("/api/widgets/{item_id}")
            def write_widget(item_id: str):
                return outer_handler(item_id)
            """,
        )
        self.write(
            "src/app/api/alpha/route.ts",
            """
            const wrap = (fn: unknown) => fn;
            export const GET = wrap(async () => ({ ok: true }));
            """,
        )
        self.write(
            "src/app/api/beta/route.ts",
            """
            export function helperBeta() {
                return "beta";
            }
            export async function GET() {
                return helperBeta();
            }
            """,
        )

        engine = CodeMapEngine(self.root)
        # 1) Parameterized path lookup resolves both GET and POST routes.
        multi_res = engine.trace("/api/widgets/123", max_depth=2)
        roots = {c["node"] for c in multi_res["chains"]}
        self.assertEqual(roots, {"route:GET /api/widgets/{}", "route:POST /api/widgets/{}"})

        # 2) Nested function inside outer_handler does not leak its callees to outer_handler.
        outer_trace = json.dumps(engine.trace("outer_handler", max_depth=2))
        self.assertIn("leaf_step", outer_trace)
        self.assertNotIn("nested_only", outer_trace)

        # 3) max_depth is enforced on total hops (read_widget -> outer_handler -> leaf_step = 2 hops;
        #    route:GET -> read_widget -> outer_handler -> leaf_step = 3 hops).
        too_shallow = engine.trace("/api/widgets/123", to="leaf_step", max_depth=2)
        self.assertFalse(too_shallow["found"])
        exact_depth = engine.trace("/api/widgets/123", to="leaf_step", max_depth=3)
        self.assertTrue(exact_depth["found"])
        self.assertEqual(len(exact_depth["path"]), 3)

        # 4) Next.js GET constant export in alpha must not link to GET() in beta.
        alpha_trace = json.dumps(engine.trace("/api/alpha", max_depth=4))
        self.assertNotIn("helperBeta", alpha_trace)

    def test_plugin_error_suppresses_ok_banner_and_respects_errors_only(self) -> None:
        class _MixedChecker:
            rule_id = "sample_mixed_rule"

            def check(self, facts, files, root, cache, config) -> list[Finding]:
                return [
                    Finding(
                        rule_id="sample_err_rule",
                        severity="error",
                        message="contract broken",
                        location=Location("app.py", 1),
                    ),
                    Finding(
                        rule_id="sample_info_rule",
                        severity="info",
                        message="advisory note",
                        location=Location("app.py", 1),
                    ),
                ]

        eps_checkers = [_FakeEP("mixed_rule", "pkg:MixedChecker", _MixedChecker)]

        def _fake_eps(*, group: str):
            if group == "codemap_lint.checkers":
                return importlib.metadata.EntryPoints(eps_checkers)
            return importlib.metadata.EntryPoints(())

        self.write("app.py", "x = 1\n")
        with mock.patch("code_map.core.plugins.importlib.metadata.entry_points", side_effect=_fake_eps):
            out_full, out_err_only = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out_full):
                rc_full = cli.main(["--root", str(self.root), "--check", "--full"])
            with contextlib.redirect_stdout(out_err_only):
                rc_err = cli.main(["--root", str(self.root), "--check", "--full", "--errors-only"])

        self.assertEqual(rc_full, 1)
        self.assertNotIn("OK (0 wiring issues)", out_full.getvalue())
        self.assertIn("sample_err_rule", out_full.getvalue())
        self.assertIn("sample_info_rule", out_full.getvalue())

        self.assertEqual(rc_err, 1)
        self.assertNotIn("OK (0 wiring issues)", out_err_only.getvalue())
        self.assertIn("sample_err_rule", out_err_only.getvalue())
        self.assertNotIn("sample_info_rule", out_err_only.getvalue())

    def test_vite_middleware_route_traces_into_handler_callees(self) -> None:
        self.write(
            "src/store.js",
            """
            export function loadStore() {
              return { ok: true };
            }
            """,
        )
        self.write(
            "vite.config.js",
            """
            import { defineConfig } from "vite";
            import { loadStore } from "./src/store.js";

            export default defineConfig({
              plugins: [
                {
                  name: "local-state",
                  configureServer(server) {
                    server.middlewares.use((req, res, next) => {
                      if (req.url !== "/api/state") return next();
                      if (req.method === "GET") {
                        return res.end(JSON.stringify(loadStore()));
                      }
                    });
                  },
                },
              ],
            });
            """,
        )
        traced = CodeMapEngine(self.root).trace("/api/state", to="loadStore", max_depth=3)
        self.assertTrue(traced["found"])
        self.assertEqual(traced["path"][-1]["to"], "loadStore")

    def test_trace_inline_html_and_vue_scripts(self) -> None:
        self.write(
            "game.html",
            """
            <script src="three.min.js">function extFn() { return 1; }</script>
            <script type="application/json">{"fn": "function jsonFn() {}"}</script>
            <script>
              function helperLeaf() { return 1; }
              function stepFrame() { return helperLeaf(); }
              function loopMain() { return stepFrame(); }
            </script>
            """,
        )
        self.write(
            "Panel.vue",
            """
            <template><div id="panel"></div></template>
            <script setup lang="ts">
              function formatVal(): string { return "ok"; }
              function renderPanel(): string { return formatVal(); }
            </script>
            """,
        )
        engine = CodeMapEngine(self.root)

        both = engine.trace("stepFrame", direction="both", max_depth=2)
        self.assertEqual(both["chains"][0]["children"][0]["label"], "helperLeaf")
        self.assertEqual(both["upstream_chains"][0]["children"][0]["label"], "loopMain")

        shortest = engine.trace("loopMain", to="helperLeaf", max_depth=4)
        self.assertTrue(shortest["found"])
        self.assertEqual([e["to"] for e in shortest["path"]], ["stepFrame", "helperLeaf"])

        vue_trace = engine.trace("renderPanel", to="formatVal", max_depth=2)
        self.assertTrue(vue_trace["found"])
        self.assertEqual([e["to"] for e in vue_trace["path"]], ["formatVal"])

        self.assertIn("error", engine.trace("extFn"))
        self.assertIn("error", engine.trace("jsonFn"))
