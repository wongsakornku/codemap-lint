"""Tests for the URL templates shared by framework adapters and client parsers."""
from code_map.core.engine import CodeMapEngine
from code_map.frameworks.common import normalize_api_path
from tests.helpers import FakeRepoTestCase


class RoutePathTests(FakeRepoTestCase):
    def test_node_and_go_route_templates(self) -> None:
        paths = {
            "/api/items/:item-id": "/api/items/{}",
            "/api/items/:id?": "/api/items/{}",
            "/api/items/:id?/history": "/api/items/{}/history",
            "/api/items/:id?detail=1": "/api/items/{}",
            "/api/items/:id??detail=1": "/api/items/{}",
            "/api/files/*": "/api/files/{}",
            "/api/files/*filepath": "/api/files/{}",
            "/api/items/{{ .ID }}": "/api/items/{}",
            "/api/items/{id:[0-9]+}": "/api/items/{}",
            "http://localhost:3000/api/items/:id": "http://localhost:3000/api/items/{}",
            "http://localhost:3000/api/items": "http://localhost:3000/api/items",
            "/api/files/star*literal/?q=1": "/api/files/star*literal",
            "/api/items/${id}${qs}": "/api/items/{}",
            "/api/items/[...slug]": "/api/items/{}",
            "/api/items/<int:id>": "/api/items/{}",
            "/": "/",
        }
        for path, expected in paths.items():
            with self.subTest(path=path):
                self.assertEqual(normalize_api_path(path), expected)

    def test_collects_catch_all_routes_for_wiring_and_docs(self) -> None:
        self.write("app/api/files/[...segments]/route.ts", "export function GET() {}")
        self.write("app/api/catalog/[[...segments]]/route.ts", "export function GET() {}")
        self.write("server.js", """
            const express = require('express');
            const app = express();
            app.get('/api/links/*segments', handler);
            app.get('/api/single/:value', handler);
            """)
        self.write("client.js", """
            fetch('/api/files/one/two#details');
            fetch('/api/catalog');
            fetch('/api/catalog/one/two');
            fetch('/api/links/one/two');
            fetch('/api/files');
            fetch('/api/single/one/two');
            """)
        self.write("README.md", "See `/api/files/one/two` and `/api/catalog`.")
        engine = CodeMapEngine(self.root)
        self.assertEqual([f["norm"] for f in engine.check()["unmapped_fetches"]], ["/api/files", "/api/single/one/two"])
        self.assertEqual(engine.check_docs()["missing"], [])
        route, = engine.find("/api/files/{}", exact=True)["routes"]
        self.assertEqual(route["norm"], "/api/files/{}")

    def test_python_frameworks_append_router_prefixes_even_when_repeated(self) -> None:
        self.write("service.py", """
            from fastapi import FastAPI, APIRouter
            app = FastAPI()
            router = APIRouter()
            @router.get("/api/catalog")
            def catalog(): pass
            app.include_router(router, prefix="/api")
            """)
        self.write("site.py", """
            from flask import Flask, Blueprint
            app = Flask(__name__)
            routes = Blueprint("portal", __name__)
            @routes.get("/api/portal")
            def portal(): pass
            app.register_blueprint(routes, url_prefix="/api")
            """)
        self.write("client.js", """
            fetch('/api/api/catalog'); fetch('/api/api/portal');
            fetch('/api/catalog'); fetch('/api/portal');
            """)
        engine = CodeMapEngine(self.root)
        self.assertEqual([f["norm"] for f in engine.check()["unmapped_fetches"]], ["/api/catalog", "/api/portal"])
