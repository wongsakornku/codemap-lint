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

    def test_trace_both_directions_for_chi_route(self) -> None:
        self.write("go.mod", "module example.com/project\n")
        self.write("api/router.go", '''
            package api
            import (
                "github.com/go-chi/chi/v5"
                scans "example.com/project/scanner"
            )
            type Server struct { scanner *scans.Service }
            func Router() chi.Router {
                s := &Server{}
                r := chi.NewRouter()
                r.Route("/api", func(r chi.Router) {
                    r.With(guard).Post("/scan", s.handleScan)
                })
                return r
            }
        ''')
        self.write("api/handlers.go", '''
            package api
            func (s *Server) handleScan() {
                s.scanner.Scan()
            }
        ''')
        for directory in ("scanner", "other"):
            self.write(f"{directory}/service.go", f"package {directory}\ntype Service struct{{}}\nfunc (*Service) Scan() {{}}\n")
        self.write("web/client.ts", '''
            export function scanProjectSql() {
                return fetch("/api/scan", { method: "POST" });
            }
        ''')
        self.write("web/view.tsx", '''
            import { scanProjectSql } from "./client";
            export function ProjectScanner() {
                const handleScan = () => { scanProjectSql(); };
                const unrelated = () => { /* scanProjectSql(); */ };
                return <button onClick={handleScan}>Scan</button>;
            }
        ''')
        result = self._run_cli("--trace", "/api/scan", "--direction", "both", "--depth", "2", "--json")
        self.assertEqual(result.returncode, 0, result.stderr)
        trace = json.loads(result.stdout)
        self.assertEqual(trace["direction"], "both")
        handler, = trace["chains"][0]["children"]
        self.assertEqual((handler["label"], handler["file"], handler["line"]), ("Server.handleScan", "api/handlers.go", 2))
        service, = handler["children"]
        self.assertEqual((service["label"], service["file"], service["line"]), ("Service.Scan", "scanner/service.go", 3))
        client, = trace["upstream_chains"][0]["children"]
        view, = client["children"]
        self.assertEqual((client["label"], view["label"]), ("scanProjectSql", "handleScan"))
        path = self._run_cli("--trace", view["node"], "--to", service["node"], "--json")
        self.assertEqual(path.returncode, 0, path.stdout + path.stderr)
        self.assertEqual([edge["kind"] for edge in json.loads(path.stdout)["path"]], ["calls", "fetches", "handles", "calls"])
        self.write("web/view.templ", 'templ View() { <button hx-post="/api/scan">Scan</button> }\n')
        for path, hooks in (
            (".", ("POST /api/scan", "hx-post -> POST /api/scan")),
            ("api/router.go", ("POST /api/scan",)),
            ("web/view.templ", ("hx-post -> POST /api/scan",)),
        ):
            outline = self._run_cli("--outline", path)
            self.assertEqual(outline.returncode, 0, outline.stderr)
            for hook in hooks:
                self.assertIn(f"  {hook}\n", outline.stdout)

    def test_sql_inventory_reports_inline_queries_and_stable_json_fields(self) -> None:
        self.write("db/001.sql", 'CREATE TABLE orders (id INTEGER);\n')
        self.write("api/queries.go", '''
            package api
            const label = "select an option from the menu"
            const query = "SELECT id FROM orders WHERE id = ?"
        ''')
        self.write("web/queries.ts", 'const q = (id: number) => `SELECT id FROM orders WHERE id = ${id}`;\n')
        self.write("web/queries.js", 'const q = "DELETE FROM orders WHERE id = ?";\n')
        self.write("worker.py", '''
            """SELECT id FROM documentation"""
            static = "SELECT id FROM orders WHERE id = %s"
            dynamic = f"SELECT id FROM orders WHERE id = {order_id}"
            formatted = "SELECT id FROM %s WHERE id = 1" % table
        ''')
        self.write("jvm/Repo.java", 'class Repo { String q = """\nSELECT id FROM orders\n"""; }\n')
        self.write("jvm/Repo.kt", 'val q = "SELECT id FROM $table WHERE id = $1"\n')
        self.write(".gitignore", "ignored.sql\n")
        self.write("ignored.sql", "DROP TABLE orders;\n")

        result = self._run_cli("--sql", "--all", "--json")
        self.assertEqual(result.returncode, 0, result.stderr)
        data = json.loads(result.stdout)
        self.assertEqual(data["by_lang"], {"go": 1, "java": 1, "js": 1, "kotlin": 1, "python": 3, "sql": 1, "ts": 1})
        self.assertEqual(data["by_kind"], {"ddl": 1, "delete": 1, "select": 7})
        self.assertEqual(data["total"], 9)
        self.assertNotIn("truncated", data)
        self.assertEqual(data["items"][0], {
            "file": "api/queries.go", "line": 3, "end_line": 3, "lang": "go", "source": "inline",
            "kind": "select", "dynamic": False, "sql": "SELECT id FROM orders WHERE id = ?",
        })
        self.assertEqual([item["dynamic"] for item in data["items"] if item["lang"] == "python"], [False, True, True])
        self.assertEqual([item["lang"] for item in data["items"] if item["dynamic"]], ["kotlin", "ts", "python", "python"])
        java = next(item for item in data["items"] if item["lang"] == "java")
        self.assertEqual((java["line"], java["end_line"]), (1, 3))

    def test_sql_splits_mysql_migrations_and_inventory_filters_before_limiting(self) -> None:
        self.write("db/schema.sql", '''
            -- Migration for Orders
            CREATE TABLE Orders (id INTEGER, note TEXT);
            DELIMITER $$
            CREATE TRIGGER before_insert BEFORE INSERT ON Orders FOR EACH ROW
            BEGIN
              SET NEW.note = 'a;b';
            END$$
            DELIMITER ;
            INSERT INTO Orders (id, note) VALUES (1, 'a'';b');
            ANALYZE TABLE Orders;
            KILL QUERY 123;
            SELECT a FROM Orders;
        ''')
        self.write(".codemap.toml", "[output]\nlimit = 1\n")

        result = self._run_cli("--sql", "orders", "--json")
        self.assertEqual(result.returncode, 0, result.stderr)
        data = json.loads(result.stdout)
        self.assertEqual((data["total"], data["truncated"], data["filter"]), (5, 4, "orders"))
        self.assertEqual(data["by_kind"], {"analyze": 1, "ddl": 2, "insert": 1, "select": 1})
        self.assertEqual(len(data["items"]), 1)

        all_items = json.loads(self._run_cli("--sql", "--all", "--limit", "2", "--json").stdout)["items"]
        self.assertEqual([item["kind"] for item in all_items], ["ddl", "ddl", "insert", "analyze", "kill", "select"])
        self.assertEqual((all_items[1]["line"], all_items[1]["end_line"]), (4, 7))
        self.assertTrue(all_items[1]["sql"].endswith("END"))
        self.assertTrue(all(item["source"] == "file" and not item["dynamic"] for item in all_items))

        empty = self._run_cli("--sql", "orders", "-s", "--json")
        self.assertEqual(json.loads(empty.stdout), {
            "total": 0, "by_lang": {}, "by_kind": {}, "items": [], "filter": "orders",
        })
        text = self._run_cli("--sql")
        self.assertIn("# sql: 6 statement(s) (sql=6)", text.stdout)
        self.assertIn("[ddl|sql] db/schema.sql:2", text.stdout)
        self.assertIn("... +5 more", text.stdout)

        outline = json.loads(self._run_cli("--outline", "db/schema.sql", "--json").stdout)
        self.assertNotIn("parser_fallback", outline)
        self.assertEqual(outline["items"], [
            {"kind": "table", "name": "Orders", "lines": "2"},
            {"kind": "trigger", "name": "before_insert", "lines": "4-7"},
        ])

    def test_sql_inventory_extracts_mysql_transaction_modes(self) -> None:
        self.write("transactions.go", '''
            package db
            const single = "START TRANSACTION READ ONLY"
            const combined = "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY"
            const label = "Start transaction processing now"
        ''')
        result = self._run_cli("--sql", "--all", "--json")
        self.assertEqual(result.returncode, 0, result.stderr)
        data = json.loads(result.stdout)
        self.assertEqual(data["by_kind"], {"transaction": 2})
        self.assertEqual([item["line"] for item in data["items"]], [2, 3])

    def test_sql_rejects_incompatible_config_and_update_modes(self) -> None:
        for args in (("--explain-config", "--sql"), ("update", "--sql")):
            result = self._run_cli(*args, "--json")
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn("error", json.loads(result.stdout))

    def test_route_search_reuses_tokens_and_refreshes_cross_file_mounts(self) -> None:
        mount = self.write("src/app.js", '''
            import express from "express";
            import router from "./routes.js";
            const app = express();
            app.use("/api/old", router);
        ''')
        child = self.write("src/routes.js", '''
            import express from "express";
            const router = express.Router();
            router.get("/items/:id", handler);
            export default router;
        ''')
        cache = self.root / ".cache" / "tokens"

        def search(prefix: str, *options: str):
            return self._run_cli("--find", f"/api/{prefix}/items/42", "--exact", "--json", *options)

        flags = ("--kind", "route", "--parse-cache", str(cache))
        initial = search("old", *flags)
        self.assertEqual(initial.returncode, 0, initial.stderr)
        self.assertEqual(json.loads(initial.stdout)["routes"], json.loads(search("old").stdout)["routes"])
        entries = list(cache.glob("js-*.json"))
        self.assertEqual(len(entries), 2)
        before = {entry: entry.stat().st_mtime_ns for entry in entries}
        self.assertEqual(search("old", *flags).stdout, initial.stdout)
        self.assertEqual({entry: entry.stat().st_mtime_ns for entry in entries}, before)

        mount.write_text(mount.read_text().replace("/api/old", "/api/new"))
        self.assertNotIn("routes", json.loads(search("old", *flags).stdout))
        self.assertEqual(json.loads(search("new", *flags).stdout)["routes"][0]["path"], "/api/new/items/:id")
        self.assertEqual(sum(entry.stat().st_mtime_ns != before[entry] for entry in entries), 1)
        config = self.write("scan.toml", '[project]\nexclude = ["src/routes.js"]\n')
        self.assertNotIn("routes", json.loads(search("new", *flags, "--config", str(config)).stdout))
        for entry in entries:
            entry.write_text("{")
        self.assertEqual(json.loads(search("new", *flags).stdout)["routes"][0]["path"], "/api/new/items/:id")
        child.unlink()
        self.assertNotIn("routes", json.loads(search("new", *flags).stdout))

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
        routes_only = self._run_cli("--check", "--full")
        self.assertEqual(routes_only.returncode, 0)
        self.assertIn("1 route paths, 0/0 requests matched by path", routes_only.stdout)

        self.write("static/app.js", "fetch('/api/ping');\n")

        clean = self._run_cli("--check", "--full")
        self.assertEqual(clean.returncode, 0)
        self.assertIn("OK (0 wiring issues)", clean.stdout)
        self.assertIn("1/1 requests matched by path, 0 unresolved origins", clean.stdout)

        # Add an unmapped fetch -> exit 1
        self.write("static/app.js", "fetch('/api/ping');\nfetch('/api/broken');\n")
        broken = self._run_cli("--check", "--json")
        self.assertEqual(broken.returncode, 1)
        data = json.loads(broken.stdout)
        self.assertEqual(data["unmapped_fetches"][0]["norm"], "/api/broken")

    def test_compact_check_default_and_output_flags(self) -> None:
        self.write("app.py", '''
            from fastapi import FastAPI
            app = FastAPI()
            @app.get("/api/ping")
            def ping():
                return {}
        ''')
        self.write("static/index.html", '<button id="save">Save</button>\n')
        self.write("static/app.js", "fetch('/api/ping');\n")
        clean = self._run_cli("--check")
        self.assertEqual(clean.returncode, 0, clean.stderr)
        self.assertRegex(clean.stdout, r"\AOK \(3 files, 0 issues, \d+ms\)\n\Z")
        implicit = self._run_cli()
        self.assertEqual(implicit.returncode, 0, implicit.stderr)
        self.assertRegex(implicit.stdout, r"\AOK \(3 files, 0 issues, \d+ms\)\n\Z")

        self.write("static/index.html", '<button id="save" onclick="saveOrder()">Save</button>\n')
        self.write("static/app.js", "fetch('/api/v2/save', {method: 'POST'});\n")
        for flags in ((), ("--compact",)):
            with self.subTest(flags=flags):
                failed = self._run_cli("--check", *flags)
                self.assertEqual(failed.returncode, 1, failed.stderr)
                header, *issues = failed.stdout.splitlines()
                self.assertRegex(header, r"^FAIL \(2 issues, \d+ms\)$")
                self.assertEqual(issues, [
                    "[DOM->JS] static/index.html:1 saveOrder() (no handler)",
                    "[JS->API] static/app.js:1 POST /api/v2/save (no matching route)",
                ])

        full = self._run_cli("--check", "--full")
        self.assertEqual(full.returncode, 1)
        self.assertIn("missing_onclick_handlers:\n", full.stdout)
        self.assertIn("API coverage:", full.stdout)
        for flags in (("--verbose",), ("-v",), ("--full", "--compact")):
            with self.subTest(flags=flags):
                result = self._run_cli("--check", *flags)
                self.assertEqual((result.returncode, result.stdout), (full.returncode, full.stdout))
        as_json = self._run_cli("--check", "--json")
        self.assertEqual(self._run_cli("--check", "--json", "--full", "--compact").stdout, as_json.stdout)

    def test_compact_outline_default_and_output_flags(self) -> None:
        self.write("app/api/orders.py", '''
            from fastapi import FastAPI
            app = FastAPI()
            BATCH_SIZE = 4

            @app.post("/orders")
            def create_order():
                """Create an order."""
                bus.emit("order.created")
                def never_called():
                    bus.emit("other.event")

            @app.get("/orders/{id}")
            def get_order(id: int):
                return {}
        ''')
        self.write("static/orders.js", '''
            // Example: fetch('/not-a-request');
            document.querySelector('#submit-order').addEventListener('click', () => {
                return fetch('/orders', { method: 'POST' });
            });
            fetch('/health');
        ''')
        expected = (
            "app/api/orders.py:\n"
            "  POST /orders -> create_order() [emits: order.created]\n"
            "  GET /orders/{id} -> get_order(id: int)\n"
            "static/orders.js:\n"
            "  #submit-order -> POST /orders\n"
            "  -> GET /health\n"
        )
        for flags in ((), ("--compact",), ("--detail", "docs")):
            with self.subTest(flags=flags):
                outline = self._run_cli("--outline", ".", *flags)
                self.assertEqual(outline.returncode, 0, outline.stderr)
                self.assertEqual(outline.stdout, expected)

        full = self._run_cli("--outline", ".", "--full", "--detail", "docs")
        self.assertEqual(full.returncode, 0, full.stderr)
        self.assertIn("## app/api/orders.py (", full.stdout)
        self.assertIn("# Create an order.", full.stdout)
        self.assertEqual(self._run_cli("--outline", ".", "--verbose", "--detail", "docs").stdout, full.stdout)

    def test_compact_outline_keeps_inline_requests_and_unicode_listener_links(self) -> None:
        self.write("server.js", '''
            const express = require('express');
            const app = express();
            /* ไทย */ app.get('/api/route', () => fetch('/api/upstream'));
            const ไทย = 1; fetch('/api/report/' + orderId);
        ''')
        listener = (
            'const label = "a\u2028b"; '
            'document.querySelector("#save").addEventListener("click", () => fetch("/api/orders"));'
        )
        self.write("client.js", listener + "\n")
        self.write("client.vue", "<script>" + listener + "</script>\n")
        server = self._run_cli("--outline", "server.js")
        self.assertEqual(server.returncode, 0, server.stderr)
        self.assertEqual(server.stdout, "server.js:\n  GET /api/route\n  -> GET /api/upstream\n  -> GET /api/report/{}\n")
        for name in ("client.js", "client.vue"):
            with self.subTest(name=name):
                result = self._run_cli("--outline", name)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout, f"{name}:\n  #save -> GET /api/orders\n")

    def test_outline_budget_degrades_to_bridges_then_summary(self) -> None:
        self.write("api.py", '''
            from fastapi import FastAPI
            app = FastAPI()

            @app.post("/api/orders")
            def create_order():
                """Create an order and notify other components."""
                bus.emit("order.created")

            def prepare_internal_order_validation_before_export():
                pass

            def serialize_internal_order_details_for_background_processing():
                pass
        ''')
        self.write("internal.py", "def transform_order_into_internal_representation():\n    pass\n")
        self.write("static/orders.js", (
            "document.querySelector('#save-order').addEventListener('click', "
            "() => fetch('/api/orders', { method: 'POST' }));\n"
        ))
        self.write("static/página.html", '<button id="save-order">Save</button>\n')

        def run(*flags: str) -> str:
            result = self._run_cli("--outline", *flags)
            self.assertEqual(result.returncode, 0, result.stderr)
            return result.stdout

        compact = run()
        full_flags = ("--full", "--detail", "docs")
        full = run(*full_flags)
        self.assertEqual(run("--budget", str(len(compact) // 4)), compact)
        self.assertEqual(run(*full_flags, "--budget", str(len(full) // 4)), full)
        bridges = (
            "api.py:\n  POST /api/orders -> create_order() [emits: order.created]\n"
            "static/orders.js:\n  #save-order -> POST /api/orders\n"
            "static/página.html:\n  #save-order\n"
        )
        summary_prefix = "3 files, 3 bridges\napi.py\nstatic/orders.js\n"
        for budget, level, body, flags in (
            (93, 0, compact, full_flags),
            (47, 1, bridges, ()),
            (47, 1, bridges, full_flags),
            (46, 2, summary_prefix + "static/página.html\n", ()),
            (24, 2, summary_prefix + "static/página.html\n", ()),
            (22, 2, summary_prefix, ()),
            (8, 2, "", ()),
            (0, 2, "", ()),
        ):
            with self.subTest(budget=budget, flags=flags):
                actual = run(*flags, "--budget", str(budget))
                used = len(actual) // 4
                self.assertEqual(actual, f"{body}... [budget: {used}/{budget} tok, level: {level}]\n")
                if budget:
                    self.assertLessEqual(used, budget)
                else:
                    self.assertEqual(used, 8)

        limited = run("--limit", "1", "--budget", "30")
        self.assertIn("+3 files (--all)]", limited)
        self.assertLessEqual(len(limited) // 4, 30)
        self.assertEqual(run("--limit", "1", "--budget", "8"), "... [budget: 8/8 tok, level: 2]\n")

        for flags in (
            ("--check", "--budget", "40"),
            ("--outline", "--json", "--budget", "40"),
            ("--outline", "--budget", "-1"),
            ("--check-docs", "--outline", "--budget", "40"),
        ):
            with self.subTest(flags=flags):
                self.assertEqual(self._run_cli(*flags).returncode, 2)

    def test_compact_check_strict_includes_info(self) -> None:
        self.write(".env.example", "UNUSED=1\n")
        report = self._run_cli("--check", "--strict")
        self.assertEqual(report.returncode, 1, report.stderr)
        self.assertRegex(report.stdout, r"\AFAIL \(1 issue, \d+ms\)\n")
        self.assertIn("[CODE->ENV] UNUSED (unused declaration)\n", report.stdout)

    def test_project_output_limit_and_explain_config_follow_root_and_cli(self) -> None:
        self.write("one/.codemap.toml", "[output]\nlimit = 1\n")
        self.write("one/pyproject.toml", "[tool.codemap.output]\nlimit = 9\n")
        self.write("two/pyproject.toml", "[tool.codemap.output]\nlimit = 2\n")
        for name, filename, limit in (("one", ".codemap.toml", 1), ("two", "pyproject.toml", 2)):
            self.write(f"{name}/notes.md", "tracking\ntracking\ntracking\n")
            root = str((self.root / name).resolve())
            explain = self._run_cli("--root", root, "--explain-config", "--json")
            self.assertEqual(explain.returncode, 0)
            self.assertEqual(json.loads(explain.stdout), {
                "root": root, "config": str(Path(root) / filename), "limit": limit,
            })
            result = self._run_cli("--root", root, "--find", "tracking", "--json")
            self.assertEqual(result.returncode, 0)
            self.assertEqual(len(json.loads(result.stdout)["other"]), limit)
            nested = Path(root) / "nested"
            nested.mkdir()
            auto = subprocess.run(
                [sys.executable, "-m", "code_map", "--explain-config", "--json"],
                cwd=nested, env={**os.environ, "PYTHONPATH": _SRC_DIR}, capture_output=True, text=True,
            )
            self.assertEqual(auto.returncode, 0)
            self.assertEqual(json.loads(auto.stdout), json.loads(explain.stdout))
        root = str((self.root / "one").resolve())
        override = self.write("override.toml", "[output]\nlimit = 3\n")
        result = self._run_cli("--root", root, "--config", str(override), "--explain-config", "--limit", "5", "--json")
        self.assertEqual(json.loads(result.stdout), {"root": root, "config": str(override.resolve()), "limit": 5})
        result = self._run_cli("--root", root, "--find", "tracking", "--limit", "1", "--all", "--json")
        self.assertEqual(len(json.loads(result.stdout)["other"]), 3)

    def test_configured_http_wrappers_match_import_and_report_unresolved_arguments(self) -> None:
        self.write(".codemap.toml", '''
            [[wrappers.http]]
            module = "src/http.ts"
            symbol = "requestApi"
            method_arg = 0
            path_arg = 1
        ''')
        self.write("src/http.ts", "export function requestApi(method: string, path: string) {}")
        self.write("src/other.ts", "export function requestApi(method: string, path: string) {}")
        self.write("server.py", '''
            from fastapi import FastAPI
            app = FastAPI()
            @app.post("/api/accounts")
            def create_account(): return {}
        ''')
        self.write("src/client.ts", '''
            import { requestApi as send } from "./http.js";
            export function loadAccounts(method: string, path: string) {
                send(
                    "post",
                    "/api/accounts",
                    { data: [1, 2] },
                );
                send("GET", "/api/accounts");
                send("POST", path + "/api/unknown");
                send(method, "/api/accounts");
                send(...args);
            }
        ''')
        self.write("src/client.js", '''
            import { requestApi } from "./http";
            requestApi("POST", "/outside-default-prefix");
        ''')
        self.write("src/unrelated.js", '''
            import { requestApi } from "./other";
            requestApi("POST", "/also-not-an-api-reference");
        ''')
        self.write("src/shadowed.ts", '''
            import { requestApi } from "./http";
            function run(requestApi: unknown) {
                requestApi("POST", "/do-not-infer");
            }
        ''')
        result = self._run_cli("--check", "--json")
        self.assertEqual(result.returncode, 1)
        report = json.loads(result.stdout)
        self.assertEqual(report["coverage"]["checked_requests"], 4)
        self.assertEqual(report["coverage"]["matched_paths"], 3)
        self.assertEqual([(call["method"], call["line"]) for call in report["method_mismatches"]], [("GET", 8)])
        self.assertEqual([call["norm"] for call in report["unmapped_fetches"]], ["/outside-default-prefix"])
        self.assertEqual(
            [(call["line"], call["unresolved_arguments"]) for call in report["unresolved_api_wrappers"]],
            [(9, ["path"]), (10, ["method"]), (11, ["method", "path"])],
        )
        self.assertEqual(
            [call["reason"] for call in report["unresolved_api_wrappers"]],
            [
                "path unavailable for route matching",
                "HTTP method unavailable for comparison",
                "path unavailable for route matching",
            ],
        )
        result = self._run_cli("--find", "/api/accounts", "--exact", "--kind", "caller", "--json")
        calls = json.loads(result.stdout)["fetches"]
        self.assertEqual([(call["line"], call.get("method"), call["fn"], call["via"]) for call in calls], [
            (3, "POST", "loadAccounts", "call"),
            (8, "GET", "loadAccounts", "call"),
            (10, None, "loadAccounts", "call"),
        ])
        result = self._run_cli("--find", "send", "--kind", "caller")
        self.assertIn("send() -> src/client.ts:9 (in loadAccounts)  (unresolved path)", result.stdout)
        explain = self._run_cli("--explain-config")
        self.assertIn("src/http.ts:requestApi (method_arg=0, path_arg=1)", explain.stdout)

    def test_invalid_output_limit_and_wrapper_positions_are_input_errors(self) -> None:
        result = self._run_cli("--limit", "-1", "--explain-config", "--json")
        self.assertEqual(result.returncode, 2)
        self.assertIn("--limit", json.loads(result.stdout)["error"])
        for config in (
            "[output]\nlimit = false\n",
            '[wrappers]\nhttp = "wrong shape"\n',
            '[[wrappers.http]]\nmodule = "../http.ts"\nsymbol = "send"\nmethod_arg = 0\npath_arg = 1\n',
            '[[wrappers.http]]\nmodule = "http.ts"\nsymbol = "send"\nmethod_arg = 0\npath_arg = 0\n',
        ):
            with self.subTest(config=config):
                self.write(".codemap.toml", config)
                result = self._run_cli("--explain-config", "--json")
                self.assertEqual(result.returncode, 2)
                self.assertIn("invalid configuration", json.loads(result.stdout)["error"])

    def test_pyproject_rejects_a_scalar_codemap_section(self) -> None:
        config = self.write("pyproject.toml", '[tool]\ncodemap = "invalid"')
        for args in ((), ("--config", str(config))):
            result = self._run_cli("--explain-config", "--json", *args)
            self.assertEqual(result.returncode, 2)
            self.assertIn("tool.codemap must be a table", json.loads(result.stdout)["error"])

    def test_http_wrapper_argument_positions_follow_each_project(self) -> None:
        for name, method_arg, path_arg, args in (
            ("one", 0, 1, '"POST", "/accounts"'),
            ("two", 1, 0, '"/accounts", "POST"'),
        ):
            self.write(f"{name}/.codemap.toml", f'''
                [[wrappers.http]]
                module = "http.ts"
                symbol = "default"
                method_arg = {method_arg}
                path_arg = {path_arg}
            ''')
            self.write(f"{name}/http.ts", "export default function request(...args: string[]) {}")
            self.write(f"{name}/client.ts", f'import request from "./http";\nrequest({args});')
            result = self._run_cli("--root", str(self.root / name), "--find", "/accounts", "--kind", "caller", "--json")
            self.assertEqual(result.returncode, 0)
            call, = json.loads(result.stdout)["fetches"]
            self.assertEqual((call["method"], call["norm"], call["file"]), ("POST", "/accounts", "client.ts"))

    def test_http_wrapper_resolves_jsx_module_and_ignores_conditional_guard(self) -> None:
        self.write(".codemap.toml", '''
            [[wrappers.http]]
            module = "http.jsx"
            symbol = "send"
            method_arg = 0
            path_arg = 1
        ''')
        self.write("http.jsx", "export function send(method, path) {}")
        self.write("client.ts", '''
            import { send } from "./http";
            if (send) {
                send("POST", "/orders");
            }
            send?.("DELETE", "/orders");
        ''')
        result = self._run_cli("--find", "/orders", "--kind", "caller", "--json")
        self.assertEqual(result.returncode, 0)
        self.assertEqual(
            [(call["method"], call["line"]) for call in json.loads(result.stdout)["fetches"]],
            [("POST", 3), ("DELETE", 5)],
        )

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

    def test_cli_reports_invalid_docs_history_pattern(self) -> None:
        self.write(".codemap.toml", '[docs]\nhistory_patterns = ["("]\n')
        result = self._run_cli("--check-docs", "--json")
        self.assertEqual(result.returncode, 2)
        self.assertIn("invalid docs.history_patterns", json.loads(result.stdout)["error"])
        self.assertEqual(result.stderr, "")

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

    def test_cli_groups_stale_doc_references_with_all_locations(self) -> None:
        route = "/api/v1/catalogs/[catalogId]/items/[itemId]/old-tags"
        method = "getOldTags"
        self.write("pages/api/v1/catalogs/[catalogId]/items/[itemId]/tags.ts", "export default function handler() {}")
        self.write("src/client.ts", "export function listItemTags() {}")
        self.write("docs/item-tags.md", f"# Item tags\n\nUse `{method}` via `{route}`.\nRepeat `{method}`.\n")
        self.write("AGENTS.md", f"Call `{method}`.\n")

        args = ("--check-docs", "docs/item-tags.md", "AGENTS.md")
        compact = self._run_cli(*args)
        self.assertEqual(compact.returncode, 1)
        self.assertEqual(compact.stdout.count(method), 1)
        self.assertIn(f"name `{method}` -> docs/item-tags.md:3,4, AGENTS.md:1", compact.stdout)
        self.assertIn(f"route `{route}` -> docs/item-tags.md:3", compact.stdout)

        full = self._run_cli(*args, "--json")
        self.assertEqual(full.returncode, 1)
        self.assertEqual([m["token"] for m in json.loads(full.stdout)["missing"]], [method, route, method, method])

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

        with_cfg = self._run_cli("--config", str(ext_cfg), "--check", "--full")
        self.assertEqual(with_cfg.returncode, 0)
        self.assertIn("OK (0 wiring issues)", with_cfg.stdout)

        missing_cfg = self._run_cli("--config", "no_such_file.toml", "--check")
        self.assertEqual(missing_cfg.returncode, 2)

    def test_cli_explains_empty_navigation_results(self) -> None:
        self.write("src/sample.xyz", "codemapProbeToken\n")
        self.write("empty.py", "# No symbols\n")
        for query in ("codemapProbeToken", "obj.unknownSymbol"):
            with self.subTest(query=query):
                found = self._run_cli("--find", query)
                self.assertEqual(found.returncode, 0)
                self.assertIn("(no matches in scanned files)", found.stdout)

        self.assertEqual(self._run_cli("--outline", "empty.py").stdout, "empty.py:\n")
        empty = self._run_cli("--outline", "empty.py", "--full")
        self.assertEqual(empty.returncode, 0)
        self.assertIn("(no symbols found)", empty.stdout)
        self.assertNotIn("fallback", empty.stdout)

        fallback = self._run_cli("--outline", "src/sample.xyz", "--full")
        self.assertEqual(fallback.returncode, 0)
        self.assertIn("(used JavaScript fallback parser)", fallback.stdout)
        self.assertIn("(no symbols found)", fallback.stdout)
        fallback_json = self._run_cli("--outline", "src/sample.xyz", "--json")
        self.assertEqual(json.loads(fallback_json.stdout)["parser_fallback"], "javascript")

        missing = self._run_cli("--outline", "missing.py")
        self.assertEqual(missing.returncode, 1)
        self.assertIn("not found", missing.stdout)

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
        self.assertEqual(json.loads(chk.stdout), {"coverage": {
            "route_paths": 0, "checked_requests": 0, "matched_paths": 0, "unresolved_origins": 0,
        }})
        empty_api = self._run_cli("--check", "--full")
        self.assertEqual(empty_api.returncode, 0)
        self.assertIn("API coverage: no routes or requests detected", empty_api.stdout)

    def test_cli_reports_unresolved_origins_without_a_local_path_check(self) -> None:
        self.write("client.js", "import axios from 'axios';\naxios.get('/api/remote', {baseURL: host});\n")
        checked = self._run_cli("--check", "--full")
        self.assertEqual(checked.returncode, 0)
        self.assertIn("0/0 requests matched by path, 1 unresolved origins", checked.stdout)
        self.assertIn("info unresolved_api_origins:", checked.stdout)
        reason = "host or base URL could not be determined statically"
        self.assertIn(reason, checked.stdout)
        result = self._run_cli("--check", "--json")
        self.assertEqual(result.returncode, 0)
        self.assertEqual(json.loads(result.stdout)["unresolved_api_origins"][0]["reason"], reason)
        self.assertEqual(self._run_cli("--check", "--strict").returncode, 1)

    def test_cli_explains_how_route_matches_were_found(self) -> None:
        self.write("app.py", '''
            from fastapi import FastAPI
            app = FastAPI()

            @app.get("/api/items/{item_id}")
            def item(): pass

            @app.get("/api/files/{name:path}")
            def files(): pass

            @app.get("/api/files/{name}")
            def file(): pass
        ''')
        for query, exact, path, match in (
            ("/api/items/{item_id}", True, "/api/items/{item_id}", "literal"),
            ("/api/items/42?view=full", True, "/api/items/{item_id}", "template"),
            ("/api/items/{key}", True, "/api/items/{item_id}", "normalized"),
            ("/api/items", False, "/api/items/{item_id}", "text"),
            ("/api/files/a/b", True, "/api/files/{name:path}", "template"),
        ):
            with self.subTest(query=query):
                args = ["--find", query, "--kind", "route"]
                if exact:
                    args.append("--exact")
                result = self._run_cli(*args, "--json")
                self.assertEqual(result.returncode, 0)
                self.assertEqual([(r["path"], r["match"]) for r in json.loads(result.stdout)["routes"]], [(path, match)])
                result = self._run_cli(*args)
                self.assertEqual(result.returncode, 0)
                self.assertIn(f"[match: {match}]", result.stdout)

    def test_api_search_traces_requests_to_handler_candidates(self) -> None:
        self.write("server.py", '''
            from fastapi import FastAPI
            app = FastAPI()

            @app.get("/api/items/{key}")
            def first(): pass

            @app.get("/api/items/{other}")
            def second(): pass

            @app.post("/api/items/42")
            def create(): pass
        ''')
        self.write("client.js", '''
            import axios from "axios";
            fetch("/api/items/42", { method: "GET" });
            fetch("/api/items/42", { method: "POST" });
            fetch("/api/items/42", { method: "PATCH" });
            axios.get("/api/items/42", { baseURL: host });
        ''')
        args = ("--find", "/api/items/42", "--exact", "--kind", "route", "--kind", "caller")
        result = self._run_cli(*args, "--json")
        self.assertEqual(result.returncode, 0, result.stderr)
        traces = [f["route_trace"] for f in json.loads(result.stdout)["fetches"] if "route_trace" in f]
        self.assertEqual([trace["status"] for trace in traces], ["ambiguous", "matched", "no_match", "unresolved_origin"])
        self.assertEqual(
            [(r["handler"], r["handler_line"], r["match"]) for r in traces[0]["candidates"]],
            [("first", 5, "template"), ("second", 8, "template")],
        )
        self.assertEqual([r["handler"] for r in traces[1]["candidates"]], ["create"])
        rendered = self._run_cli(*args)
        self.assertEqual(rendered.returncode, 0)
        self.assertIn("GET /api/items/{key} -> server.py:5 (first) [match: template]", rendered.stdout)
        self.assertIn("no matching local route", rendered.stdout)

    def test_cli_errors_only_and_compact_find_json(self) -> None:
        self.write("mod.py", "def my_helper():\n    return 1\n")
        self.write(".env.example", "DEAD_VAR=1\n")

        quiet_chk = self._run_cli("--check", "--full", "--errors-only")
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

    def test_check_text_limits_info_without_changing_errors_or_json(self) -> None:
        self.write("mod.py", "def helper(): return 1\n")
        self.write(".env.example", "".join(f"UNUSED_{n:02}=1\n" for n in range(41)))

        default = self._run_cli("--check", "--full", "--strict")
        self.assertEqual(default.returncode, 1)
        self.assertIn("unused_env_example +1", default.stdout)
        self.assertNotIn("UNUSED_40", default.stdout)
        full = self._run_cli("--check", "--full", "--all", "--strict")
        self.assertEqual(full.returncode, 1)
        self.assertIn("UNUSED_40", full.stdout)

        self.write("static/app.js", "fetch('/api/one');\nfetch('/api/two');\n")
        limited = self._run_cli("--check", "--full", "--limit", "1")
        self.assertEqual(limited.returncode, 1)
        self.assertIn("/api/one", limited.stdout)
        self.assertIn("/api/two", limited.stdout)
        payload = self._run_cli("--check", "--json", "--limit", "1")
        self.assertEqual(payload.returncode, 1)
        self.assertEqual(len(json.loads(payload.stdout)["unused_env_example"]), 41)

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

    def test_check_external_api_declarations_preserve_local_checks(self) -> None:
        self.write(".codemap.toml", '''
            [external_api]
            "GET /api/remote" = "remote-service"
            "POST /api/local" = "other-service"
            "/api/referenced" = "remote-service"
        ''')
        self.write("pages/api/local.ts", """
            export default function handler(req, res) {
                if (req.method === 'GET') return res.status(200).json({});
            }
        """)
        self.write("src/client.ts", """
            fetch('/api/remote');
            fetch('/api/remote', { method: 'POST' });
            fetch('/api/remote/typo');
            fetch('/api/local', { method: 'POST' });
            fetch('/api/locall');
            const url = '/api/referenced';
            fetch('/api/referenced');
        """)
        result = self._run_cli("--check", "--json")
        self.assertEqual(result.returncode, 1)
        data = json.loads(result.stdout)
        self.assertEqual(
            [(call.get("method"), call["norm"]) for call in data["external_api_requests"]],
            [("GET", "/api/remote"), (None, "/api/referenced")],
        )
        self.assertEqual(data["external_api_requests"][0]["target_service"], "remote-service")
        self.assertEqual(
            [(call["method"], call["norm"]) for call in data["unmapped_fetches"]],
            [("POST", "/api/remote"), ("GET", "/api/remote/typo"), ("GET", "/api/locall"), ("GET", "/api/referenced")],
        )
        self.assertEqual([(call["method"], call["norm"]) for call in data["method_mismatches"]], [("POST", "/api/local")])
        self.assertIn("  remote-service\n    GET /api/remote:", self._run_cli("--check", "--full").stdout)
        self.assertNotIn("external_api_requests", self._run_cli("--check", "--full", "-q").stdout)

    def test_check_external_api_invalid_config(self) -> None:
        self.write(".codemap.toml", '[external_api]\n"GET /api/*" = "remote-service"\n')
        result = self._run_cli("--check")
        self.assertEqual(result.returncode, 2)
        self.assertIn("external_api entries", result.stderr)

    def test_cli_lazy_imports_skip_unused_modules(self) -> None:
        self.write("app.py", "def ping():\n    return 1\n")
        env = {**os.environ, "PYTHONPATH": _SRC_DIR}
        script = (
            "import json, sys\n"
            "from pathlib import Path\n"
            "import code_map.cli as cli\n"
            "after_cli = set(sys.modules)\n"
            "from code_map.core.engine import CodeMapEngine\n"
            f"CodeMapEngine(Path({str(self.root)!r})).outline('app.py')\n"
            "after_outline = set(sys.modules)\n"
            "print(json.dumps({\n"
            "  'cli_self_update': 'code_map.self_update' in after_cli,\n"
            "  'cli_java': 'code_map.parsers.java_spring' in after_cli,\n"
            "  'outline_java': 'code_map.parsers.java_spring' in after_outline,\n"
            "}))\n"
        )
        proc = subprocess.run([sys.executable, "-c", script], capture_output=True, text=True, env=env)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        loaded = json.loads(proc.stdout)
        self.assertEqual(loaded, {"cli_self_update": False, "cli_java": False, "outline_java": False})

    def test_cli_refuses_markerless_home_auto_root_until_root_or_marker_given(self) -> None:
        self.write("app.py", "def ping():\n    return 1\n")
        env = {**os.environ, "PYTHONPATH": _SRC_DIR, "HOME": str(self.root)}

        def run_home(*args: str) -> subprocess.CompletedProcess[str]:
            return subprocess.run(
                [sys.executable, "-m", "code_map", *args],
                cwd=self.root,
                capture_output=True,
                text=True,
                env=env,
            )

        refused = run_home()
        self.assertEqual(refused.returncode, 2)
        self.assertIn("refusing to scan home directory", refused.stderr)

        refused_json = run_home("--json")
        self.assertEqual(refused_json.returncode, 2)
        self.assertIn("refusing to scan home directory", json.loads(refused_json.stdout)["error"])

        explain = run_home("--explain-config")
        self.assertEqual(explain.returncode, 0, explain.stderr)

        explicit_root = run_home("--root", str(self.root))
        self.assertEqual(explicit_root.returncode, 0, explicit_root.stderr)

        self.write(".codemap.toml", "")
        marked = run_home()
        self.assertEqual(marked.returncode, 0, marked.stderr)

    def test_cli_find_path_flag_and_validation(self) -> None:
        self.write("index.html", '<div class="shot-dock"></div>\n')
        self.write("src/style.css", ".shot-dock { display: flex; }\n")
        self.write("src2/extra.css", ".shot-dock { display: block; }\n")
        self.write("plan.md", "shot-dock notes\n")

        scoped = self._run_cli("--find", "shot-dock", "--path", "src", "--path", "index.html", "--json")
        self.assertEqual(scoped.returncode, 0, scoped.stderr)
        data = json.loads(scoped.stdout)
        self.assertEqual({h["file"] for h in data["text"]}, {"index.html", "src/style.css"})
        self.assertNotIn("other", data)

        bad_text = self._run_cli("--path", "src")
        self.assertEqual(bad_text.returncode, 2)
        self.assertIn("--path requires --find", bad_text.stderr)

        bad_json = self._run_cli("--path", "src", "--json")
        self.assertEqual(bad_json.returncode, 2)
        self.assertIn("--path requires --find", json.loads(bad_json.stdout)["error"])

        bad_update = self._run_cli("update", "--path", "src")
        self.assertEqual(bad_update.returncode, 2)
        self.assertIn("update takes no other options", bad_update.stderr)

    def test_robot_outline_full_signatures_no_duplicate_name(self) -> None:
        self.write(
            "suite.robot",
            "*** Keywords ***\n"
            "Fetch ${who} Profile\n"
            "    [Arguments]    ${extra}\n"
            "    No Operation\n\n"
            "*** Test Cases ***\n"
            "Check User\n"
            "    Fetch alice Profile    full\n",
        )
        res = self._run_cli("--outline", "suite.robot", "--full", "--detail", "signatures")
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertIn("Fetch ${who} Profile    ${extra}", res.stdout)
        self.assertNotIn("Fetch ${who} ProfileFetch ${who} Profile", res.stdout)
        self.assertIn("Check User", res.stdout)
        self.assertNotIn("Check UserCheck User", res.stdout)
