"""Tests for FastAPI route extraction, include_router, method mismatches, and multi-service checks."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class FastAPICheckTests(FakeRepoTestCase):
    def test_routers_include_router_add_api_route_and_fetches(self) -> None:
        self.write(
            "app/routers/slots.py",
            """
            from fastapi import APIRouter
            router = APIRouter(prefix="/slots")

            @router.get("/{slot_id}/live")
            def live(slot_id: int):
                return {}

            @router.post("/{slot_id}/reset")
            def reset(slot_id: int):
                return {}

            @router.delete("/{slot_id}")
            def delete_slot(slot_id: int):
                return {}
            """,
        )
        self.write(
            "app/main.py",
            """
            from fastapi import FastAPI
            from app.routers import slots

            app = FastAPI()
            app.include_router(slots.router, prefix="/api")

            @app.get("/api/ping")
            def ping():
                return {"ok": True}

            def _redir(p):
                return lambda: p

            for _p in ("/health", "/metrics"):
                app.add_api_route(_p, _redir(_p), methods=["GET"])
            """,
        )
        self.write(
            "static/app.js",
            """
            export async function run(sid, action) {
              await fetch('/api/ping');
              await api('GET', '/api/slots/' + sid + '/live');
              await api('POST', '/api/slots/' + sid + '/' + action);
              await api('DELETE', '/api/slots/' + sid);
              await api('GET', '/api/slots/' + sid + '/reset');
              await fetch('/api/missing');
            }
            """,
        )
        res = CodeMapEngine(self.root).check()
        self.assertEqual([f["norm"] for f in res["unmapped_fetches"]], ["/api/missing"])
        self.assertEqual(
            [(m["method"], m["norm"], m["allowed"]) for m in res["method_mismatches"]],
            [("GET", "/api/slots/{}/reset", ["POST"])],
        )

    def test_cross_port_services_from_config(self) -> None:
        self.write(
            ".codemap.toml",
            """
            [[services]]
            name = "main"
            route_files = ["main_server.py"]
            web_files = ["templates/main.html"]

            [[services]]
            name = "admin"
            route_files = ["admin_server.py"]
            web_files = ["templates/admin.html"]
            """,
        )
        self.write(
            "main_server.py",
            """
            from fastapi import FastAPI
            app = FastAPI()
            @app.get("/api/status")
            def status(): return {}
            """,
        )
        self.write(
            "admin_server.py",
            """
            from fastapi import FastAPI
            app = FastAPI()
            @app.post("/api/admin/reset")
            def reset(): return {}
            """,
        )
        self.write("templates/main.html", "<script>fetch('/api/admin/reset', { method: 'POST' });</script>\n")
        self.write("templates/admin.html", "<script>fetch('/api/admin/reset', { method: 'POST' });</script>\n")

        res = CodeMapEngine(self.root).check()
        self.assertEqual(len(res["cross_port_fetches"]), 1)
        self.assertEqual(res["cross_port_fetches"][0]["file"], "templates/main.html")
        self.assertEqual(res["cross_port_fetches"][0]["target_server"], "admin")

    def test_fastapi_routes_not_duplicated_when_route_dot_text_exists(self) -> None:
        self.write(
            "app/routers/settings.py",
            """
            from fastapi import APIRouter
            router = APIRouter(prefix="/api")

            @router.post("/restart_headless_mt5")
            def restart_headless():
                return {}
            """,
        )
        self.write(
            "app/main.py",
            """
            from fastapi import FastAPI
            from app.routers import settings
            # note: legacy check looks for helper.route('/unused')
            app = FastAPI()
            app.include_router(settings.router)
            """,
        )
        found = CodeMapEngine(self.root).find("/api/restart_headless_mt5")
        self.assertEqual(len(found["routes"]), 1)
        self.assertEqual(found["routes"][0]["path"], "/api/restart_headless_mt5")
