"""Tests for Flask Blueprint, register_blueprint, Werkzeug params, and method checks."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class FlaskCheckTests(FakeRepoTestCase):
    def test_flask_route_inside_match_case(self) -> None:
        self.write("app.py", """
            from flask import Flask
            app = Flask(__name__)
            match mode:
                case "enabled":
                    @app.post("/api/orders")
                    def create_order(): return {}
        """)
        self.write("client.js", "fetch('/api/orders', {method: 'POST'});")
        report = CodeMapEngine(self.root).check()
        self.assertEqual(report["coverage"]["matched_paths"], 1)
        self.assertEqual(report["unmapped_fetches"], [])

    def test_flask_blueprints_and_converters(self) -> None:
        self.write(
            "bp_orders.py",
            """
            from flask import Blueprint
            orders_bp = Blueprint("orders", __name__, url_prefix="/orders")

            @orders_bp.route("/<int:order_id>", methods=["GET", "DELETE"])
            def order_detail(order_id):
                return {}

            @orders_bp.post("/create")
            def create_order():
                return {}
            """,
        )
        self.write(
            "app.py",
            """
            from flask import Flask
            from bp_orders import orders_bp

            app = Flask(__name__)
            app.register_blueprint(orders_bp, url_prefix="/api/orders")

            @app.route("/api/health")
            def health():
                return "ok"
            """,
        )
        self.write(
            "static/client.js",
            """
            fetch('/api/health');
            fetch(`/api/orders/${id}`);
            fetch(`/api/orders/${id}`, { method: 'DELETE' });
            fetch('/api/orders/create', { method: 'POST' });
            fetch('/api/orders/create');
            fetch('/api/unknown');
            """,
        )
        res = CodeMapEngine(self.root).check()
        self.assertEqual([f["norm"] for f in res["unmapped_fetches"]], ["/api/unknown"])
        self.assertEqual(
            [(m["method"], m["norm"], m["allowed"]) for m in res["method_mismatches"]],
            [("GET", "/api/orders/create", ["POST"])],
        )

    def test_flask_module_alias_multiple_prefixes_rule_kw_and_outline(self) -> None:
        self.write(
            "bp_items.py",
            """
            from flask import Blueprint
            items_bp = Blueprint("items", __name__, url_prefix="/ignored")

            @items_bp.route(rule="/<int:item_id>", methods=("GET", "PUT"))
            def item_detail(item_id):
                return {}

            @items_bp.patch("/<int:item_id>")
            def patch_item(item_id):
                return {}

            @items_bp.delete("/<int:item_id>")
            def delete_item(item_id):
                return {}
            """,
        )
        self.write(
            "app.py",
            """
            from flask import Flask
            import bp_items as items_mod

            app = Flask(__name__)
            app.register_blueprint(items_mod.items_bp, url_prefix="/api/v1/items")
            app.register_blueprint(items_mod.items_bp, url_prefix="/api/v2/items")
            """,
        )
        self.write(
            "static/app.js",
            """
            fetch(`/api/v1/items/${id}`);
            fetch(`/api/v2/items/${id}`, { method: 'PUT' });
            fetch(`/api/v1/items/${id}`, { method: 'PATCH' });
            fetch(`/api/v2/items/${id}`, { method: 'DELETE' });
            fetch(`/api/v1/items/${id}`, { method: 'POST' });
            """,
        )
        engine = CodeMapEngine(self.root)
        res = engine.check()
        self.assertEqual(res["unmapped_fetches"], [])
        self.assertEqual(
            [(m["method"], m["norm"]) for m in res["method_mismatches"]],
            [("POST", "/api/v1/items/{}")],
        )
        outline_items = engine.outline("bp_items.py")["items"]
        routes = {it["name"]: it.get("route", "") for it in outline_items}
        self.assertIn("GET,PUT /<int:item_id>", routes["item_detail"])
        self.assertIn("PATCH /<int:item_id>", routes["patch_item"])
        self.assertIn("DELETE /<int:item_id>", routes["delete_item"])

    def test_flask_and_fastapi_coexist_without_cross_contaminating_routes(self) -> None:
        self.write(
            "flask_app.py",
            """
            from flask import Flask
            app = Flask(__name__)

            @app.get("/api/flask-ping")
            def flask_ping():
                return "ok"
            """,
        )
        self.write(
            "fastapi_app.py",
            """
            from fastapi import APIRouter, FastAPI
            app = FastAPI()
            router = APIRouter(prefix="/api/fast")

            @router.get("/ping")
            def fast_ping():
                return {"ok": True}

            app.include_router(router)
            """,
        )
        self.write(
            "client.js",
            """
            fetch('/api/flask-ping');
            fetch('/api/fast/ping');
            fetch('/api/ping');
            """,
        )
        engine = CodeMapEngine(self.root)
        res = engine.check()
        self.assertEqual([f["norm"] for f in res["unmapped_fetches"]], ["/api/ping"])
        self.assertEqual(len(engine.find("/api/fast/ping", exact=True)["routes"]), 1)
