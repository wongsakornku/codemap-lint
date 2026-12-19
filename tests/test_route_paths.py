"""Tests for the URL templates shared by framework adapters and client parsers."""
from code_map.core.engine import CodeMapEngine
from code_map.frameworks.common import RouteMatcher, match_route_methods, normalize_api_path
from tests.helpers import FakeRepoTestCase


class RoutePathTests(FakeRepoTestCase):
    def test_exact_and_template_routes_are_both_considered(self) -> None:
        self.write("server.py", """
            from fastapi import FastAPI
            app = FastAPI()
            @app.post("/api/items/42")
            def exact(): pass
            @app.get("/api/items/{key}")
            def template(): pass
            """)
        self.write("client.js", "fetch('/api/items/42');\n")
        engine = CodeMapEngine(self.root)
        self.assertEqual(engine.check()["method_mismatches"], [])
        self.assertEqual(
            match_route_methods("/api/items/42", {
                "/api/items/42": {"POST"}, "/api/items/{}": {"GET"}, "/api/{**}": {"PUT"},
            }),
            {"POST", "GET", "PUT"},
        )
        routes = engine.find("/api/items/42", exact=True)["routes"]
        self.assertEqual({r["path"] for r in routes}, {"/api/items/42", "/api/items/{key}"})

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

    def test_route_matcher_matches_overlapping_param_and_catch_all_routes(self) -> None:
        matcher = RouteMatcher({
            "/api/items/42": {"POST"},
            "/api/items/{}": {"GET"},
            "/api/{**}": {"PUT"},
            "/api/files/{*}": {"HEAD"},
            "/users/exports/{}": {"GET"},
        })
        self.assertEqual(matcher.match("/api/items/42"), {"POST", "GET", "PUT"})
        # Parameterized lookup with exact match does not absorb static sibling /api/items/42.
        self.assertEqual(matcher.match("/api/items/{}"), {"GET", "PUT"})
        self.assertIsNone(matcher.match("/users/{}/password"))
        self.assertEqual(matcher.match("/api/files"), {"PUT"})
        self.assertEqual(matcher.match("/api/files/one/two"), {"PUT", "HEAD"})
        self.assertEqual(matcher.match("/api"), {"PUT"})

        required_catch_all = RouteMatcher({"/api/files/{*}": {"HEAD"}})
        self.assertIsNone(required_catch_all.match("/api/files"))
        self.assertEqual(required_catch_all.match("/api/files/one"), {"HEAD"})

        static_only = RouteMatcher({"/api/items/42": {"POST"}, "/api/items/99": {"DELETE"}})
        self.assertEqual(static_only.match("/api/items/{}"), {"POST", "DELETE"})
        self.assertEqual(static_only.match("/api/items/42"), {"POST"})
        self.assertIsNone(static_only.match("/api/items/77"))
