"""Tests for Flask Blueprint, register_blueprint, Werkzeug params, and method checks."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class FlaskCheckTests(FakeRepoTestCase):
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
