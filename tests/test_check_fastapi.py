"""Tests for FastAPI route extraction, include_router, method mismatches, and multi-service checks."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class FastAPICheckTests(FakeRepoTestCase):
    def test_static_settings_defaults_resolve_router_mounts(self) -> None:
        self.write("backend/app/settings.py", """
            BASE = "/api"
            class Settings:
                API_PREFIX: str = BASE
            settings = Settings()

            def get_settings() -> Settings:
                return make_environment_settings()
            """)
        self.write("backend/app/routes.py", """
            from fastapi import APIRouter
            VERSION = "/v1"
            router = APIRouter(prefix=VERSION)
            @router.get("/login")
            def login(): pass
            """)
        self.write("backend/app/main.py", """
            from fastapi import FastAPI
            from app.settings import settings as configured, get_settings
            from app.routes import router

            app = FastAPI()
            app.include_router(router, prefix=configured.API_PREFIX)

            def setup():
                settings = get_settings()
                app.include_router(router, prefix=settings.API_PREFIX)
            """)
        self.write("client.js", "fetch('/api/v1/login'); fetch('/api/login');\n")
        engine = CodeMapEngine(self.root)
        self.assertEqual([call["norm"] for call in engine.check()["unmapped_fetches"]], ["/api/login"])
        route = engine.find("/api/v1/login", exact=True)["routes"]
        self.assertEqual([(item["file"], item["line"]) for item in route], [("backend/app/routes.py", 4)])
        for compact in (True, False):
            items = engine.outline("backend/app/routes.py", compact=compact)["items"]
            self.assertEqual([item["route"] for item in items if "route" in item], ["GET /api/v1/login"])

    def test_fastapi_factory_prefixes_are_scoped_to_calls(self) -> None:
        self.write("routes.py", """
            from fastapi import APIRouter
            def make_router(*, prefix="/device"):
                api = APIRouter(prefix=prefix)
                @api.get("/{id}")
                def get_device(id): pass
                return api

            def make_other_router():
                api = APIRouter(prefix="/other")
                @api.get("/status")
                def status(): pass
                return api
            """)
        self.write("main.py", """
            from fastapi import FastAPI, APIRouter
            from routes import make_router as device_router
            app = FastAPI()
            parent = APIRouter(prefix="/api")
            parent.include_router(device_router())
            app.include_router(parent, prefix="/live")
            app.include_router(device_router(prefix="/unit"), prefix="/v2")
            """)
        self.write("index.html", """
            <button hx-get="/live/api/device/{{ item.id }}">Default</button>
            <button hx-get="/v2/unit/1">Override</button>
            <button hx-get="/other/status">Other</button>
            <button hx-get="/live/api/1">Unprefixed</button>
            """)
        engine = CodeMapEngine(self.root)
        self.assertEqual([call["norm"] for call in engine.check()["unmapped_fetches"]], ["/live/api/1"])
        for compact in (True, False):
            items = engine.outline("routes.py", compact=compact)["items"]
            self.assertEqual(
                [item["route"] for item in items if "route" in item],
                ["GET /live/api/device/{id}", "GET /v2/unit/{id}", "GET /other/status"],
            )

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

    def test_python_http_wrapper_requests_count_toward_coverage(self) -> None:
        self.write(
            "app.py",
            """
            from fastapi import FastAPI
            app = FastAPI()

            @app.get("/api/items")
            def list_items():
                return []

            @app.get("/api/items/{item_id}")
            def get_item(item_id: str):
                return {"id": item_id}
            """,
        )
        self.write(
            "client.py",
            """
            import asyncio
            import urllib.request

            class ItemClient:
                def __init__(self, base_url: str):
                    self.base_url = base_url.rstrip("/")

                def _request_sync(self, method: str, path: str):
                    url = f"{self.base_url}{path}"
                    req = urllib.request.Request(url, method=method)
                    with urllib.request.urlopen(req) as resp:
                        return resp.read()

                async def list_items(self):
                    return await asyncio.to_thread(self._request_sync, "GET", "/api/items")

                async def get_item(self, item_id: str):
                    return await asyncio.to_thread(self._request_sync, "GET", f"/api/items/{item_id}")

                async def missing(self):
                    return await asyncio.to_thread(self._request_sync, "GET", "/api/missing")
            """,
        )
        engine = CodeMapEngine(self.root)
        result = engine.check()
        self.assertEqual(result["coverage"]["checked_requests"], 2)
        self.assertEqual(result["coverage"]["matched_paths"], 2)
        self.assertEqual(result["unmapped_fetches"], [])
        self.assertEqual(engine.find("/api/missing", exact=True)["fetches"][0]["norm"], "/api/missing")
        found = engine.find("/api/items", exact=True)
        self.assertEqual([(f["file"], f["method"], f["norm"]) for f in found["fetches"]], [("client.py", "GET", "/api/items")])
        templated = engine.find("/api/items/{}", exact=True)
        self.assertEqual(
            [(f["file"], f["method"], f["norm"]) for f in templated["fetches"]],
            [("client.py", "GET", "/api/items/{}")],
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

    def test_prefix_collision_relative_import_nested_router_and_wildcard_cross_port(self) -> None:
        self.write(
            ".codemap.toml",
            """
            [[services]]
            name = "main"
            route_files = ["app/main.py", "app/routers/v1.py", "app/routers/items.py"]
            web_files = ["static/main.js"]

            [[services]]
            name = "admin"
            route_files = ["app/admin.py"]
            web_files = ["static/admin.js"]
            """,
        )
        self.write("app/__init__.py", "")
        self.write("app/routers/__init__.py", "")
        self.write(
            "app/routers/items.py",
            """
            from fastapi import APIRouter
            router = APIRouter(prefix="/items")

            @router.get("/api-keys")
            def list_keys():
                return []
            """,
        )
        self.write(
            "app/routers/v1.py",
            """
            from fastapi import APIRouter
            from . import items

            v1_router = APIRouter(prefix="/v1")
            v1_router.include_router(items.router)
            """,
        )
        self.write(
            "app/main.py",
            """
            from fastapi import FastAPI
            from .routers import v1

            app = FastAPI()
            app.include_router(v1.v1_router, prefix="/api")
            """,
        )
        self.write(
            "app/admin.py",
            """
            from fastapi import FastAPI
            app = FastAPI()
            @app.delete("/api/admin/users/{user_id}")
            def del_user(user_id: int):
                return {}
            """,
        )
        self.write(
            "static/main.js",
            """
            fetch('/api/v1/items/api-keys');
            fetch('/api/admin/users/42', { method: 'DELETE' });
            """,
        )
        self.write(
            "static/admin.js",
            "fetch('/api/admin/users/42', { method: 'DELETE' });\n",
        )

        res = CodeMapEngine(self.root).check()
        self.assertEqual(res["unmapped_fetches"], [])
        self.assertEqual(len(res["cross_port_fetches"]), 1)
        self.assertEqual(res["cross_port_fetches"][0]["file"], "static/main.js")
        self.assertEqual(res["cross_port_fetches"][0]["norm"], "/api/admin/users/42")
