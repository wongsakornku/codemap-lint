"""Tests for parser resilience on malformed files and polyglot cross-layer wiring."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class ResilienceAndPolyglotTests(FakeRepoTestCase):
    def test_malformed_sources_across_languages_do_not_crash_or_hang(self) -> None:
        broken_files = {
            "broken.py": "def broken(:\n    x = [\n",
            "broken.js": '/* unclosed comment\nfunction foo() { const s = "unclosed\n',
            "broken.ts": "export const fn = (x: number => { const r = /unclosed\n",
            "Broken.java": 'public class Broken { @GetMapping("/api/a"\n /* unclosed',
            "Broken.kt": 'class BrokenKt { fun run( { val s = "unclosed',
            "broken.go": "package main\nfunc main() { s := `unclosed\n/* unclosed",
            "broken.html": "<div id=\"x\"><script>fetch('/api/ok'",
            "Broken.vue": '<template><div id="v"></template><script setup lang="ts">const x = "',
        }
        for rel, content in broken_files.items():
            self.write(rel, content)

        engine = CodeMapEngine(self.root)
        check_res = engine.check()
        find_res = engine.find("broken")
        self.assertIsInstance(check_res, dict)
        self.assertIsInstance(find_res, dict)
        for rel in broken_files:
            out = engine.outline(rel)
            self.assertIsInstance(out, dict)
            self.assertIsInstance(out.get("items"), list)

    def test_polyglot_spring_fastapi_vite_vue_wiring_and_find(self) -> None:
        self.write(
            ".codemap.toml",
            """
            [project]
            api_prefixes = ["/api/", "/external-api/"]
            """,
        )
        self.write(
            "backend-jvm/application.yml",
            """
            orders:
              limit: 100
            """,
        )
        self.write(
            "backend-jvm/OrderController.kt",
            """
            package com.example.orders

            @RestController
            @RequestMapping("/api/orders")
            class OrderController(@Value("${orders.limit}") private val limit: Int) {
                @GetMapping("")
                fun listOrders() = emptyList<String>()

                @PostMapping("")
                fun createOrder() = mapOf("ok" to true)
            }
            """,
        )
        self.write(
            "backend-py/metrics.py",
            """
            from fastapi import FastAPI

            app = FastAPI()

            @app.get("/api/metrics")
            def get_metrics():
                return {"ok": True}
            """,
        )
        self.write(
            "frontend/vite.config.ts",
            """
            import { defineConfig } from 'vite';

            export default defineConfig({
                server: {
                    proxy: {
                        '/api': 'http://127.0.0.1:8080',
                        '/external-api': 'http://127.0.0.1:9000',
                    },
                },
            });
            """,
        )
        self.write(
            "frontend/OrdersView.vue",
            """
            <template>
              <div id="orders-root"></div>
            </template>
            <script setup lang="ts">
            async function load() {
              await fetch('/api/orders');
              await fetch('/api/orders', { method: 'DELETE' });
              await fetch('/api/metrics');
              await fetch('/external-api/ping');
              await fetch('/api/missing');
            }
            </script>
            """,
        )

        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual([f["norm"] for f in check["unmapped_fetches"]], ["/api/missing"])
        self.assertEqual(
            [(m["method"], m["norm"]) for m in check["method_mismatches"]],
            [("DELETE", "/api/orders")],
        )
        self.assertEqual([f["norm"] for f in check["proxied_fetches"]], ["/external-api/ping"])
        self.assertEqual(check["unknown_setting_reads"], [])

        found = engine.find("/api/orders", exact=True)
        self.assertIn("backend-jvm/OrderController.kt", [r["file"] for r in found["routes"]])
        self.assertIn("frontend/OrdersView.vue", [f["file"] for f in found["fetches"]])
