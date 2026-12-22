"""Robot Framework discovery, symbol search, and static wiring."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

from tests.helpers import FakeRepoTestCase

_SRC = Path(__file__).resolve().parent.parent / "src"


class RobotTests(FakeRepoTestCase):
    def run_cli(self, *args: str) -> dict:
        result = subprocess.run(
            [sys.executable, "-m", "code_map", "--root", str(self.root.resolve()), *args, "--json"],
            capture_output=True, text=True, env={**os.environ, "PYTHONPATH": str(_SRC)},
        )
        self.assertEqual(result.returncode, 0, result.stderr or result.stdout)
        return json.loads(result.stdout)

    def test_outline_find_and_trace_resource_cycle(self) -> None:
        self.write("tests/checkout.robot", """
            *** Settings ***
            Resource    ../resources/imports.robot
            Test Setup    Prepare Cart

            *** Test Cases ***
            Checkout an order
                And Submit_Order
                [Teardown]    Run Keywords    Prepare Cart    AND    Check Result
        """)
        self.write("resources/imports.robot", """
            *** Settings ***
            Resource    ${CURDIR}/orders.resource
            Library    ../helper.py    AS    Helper
        """)
        self.write("resources/orders.resource", """
            | *** Settings *** |
            | Resource | imports.robot |
            | *** Keyword *** |
            | Submit Order |
            | | [Arguments] | ${payload}=default |
            | | [Documentation] | Submit the cart. |
            | | Run Keyword If | ${ready} | Helper.Store Order |
            | | ... | ELSE | Check Result |
            | Prepare Cart |
            | | No Operation |
            | Check Result |
            | | No Operation |
        """)
        self.write("helper.py", """
            def keyword(name):
                raise RuntimeError("Static analysis must never import this file")

            @keyword("Store Order")
            def save():
                pass
        """)

        directory = self.run_cli("--outline", "tests")
        self.assertIn("tests/checkout.robot", json.dumps(directory))
        outline = self.run_cli("--outline", "resources/orders.resource", "--detail", "docs")
        self.assertNotIn("parser_fallback", outline)
        order = next(item for item in outline["items"] if item["name"] == "Submit Order")
        self.assertEqual(order["lines"], "4-8")
        self.assertEqual(order["signature"], "Submit Order    ${payload}=default")
        self.assertEqual(order["doc"], "Submit the cart.")

        result = self.run_cli("--find", "submit_order", "--exact", "--kind", "caller", "--kind", "definition")
        self.assertEqual([item["name"] for item in result["robot"]["definitions"]], ["Submit Order"])
        self.assertEqual([item["name"] for item in result["robot"]["calls"]], ["And Submit_Order"])

        both = self.run_cli("--trace", "SUBMIT_ORDER", "--direction", "both", "--depth", "1")
        self.assertEqual({node["label"] for node in both["chains"][0]["children"]}, {"save", "Check Result"})
        self.assertEqual(both["upstream_chains"][0]["children"][0]["label"], "Checkout an order")
        library = self.run_cli("--trace", "Store Order", "--direction", "upstream", "--depth", "1")
        self.assertEqual(library["chains"][0]["label"], "save")
        self.assertEqual(library["chains"][0]["children"][0]["label"], "Submit Order")
        suite = self.run_cli("--trace", "Checkout an order", "--depth", "1")
        self.assertEqual({node["label"] for node in suite["chains"][0]["children"]},
                         {"Submit Order", "Prepare Cart", "Check Result"})

    def test_ambiguous_imports_and_embedded_keywords(self) -> None:
        self.write("jobs.robot", """
            *** Settings ***
            Resource    a.resource
            Resource    b.resource

            *** Tasks ***
            Run a job
                Same Name
                a.Same Name
                Use item archive with tag latest
                Never Imported
        """)
        for name in ("a", "b"):
            self.write(f"{name}.resource", """
                *** Keywords ***
                Same Name
                    No Operation
            """)
        with self.root.joinpath("a.resource").open("a") as fp:
            fp.write("Use item ${name} with tag ${tag}\n    No Operation\n")
        self.write("unrelated.resource", "*** Keywords ***\nNever Imported\n    No Operation\n")
        found = self.run_cli("--find", "Same Name", "--kind", "definition", "--exact")
        self.assertEqual(len(found["robot"]["definitions"]), 2)
        trace = self.run_cli("--trace", "Run a job")
        children = trace["chains"][0]["children"]
        self.assertEqual([(node["file"], node["label"]) for node in children],
                         [("a.resource", "Same Name"), ("a.resource", "Use item ${name} with tag ${tag}")])

    def test_requests_find_route_trace_and_unresolved_origin(self) -> None:
        self.write("api.py", """
            from flask import Flask
            app = Flask(__name__)

            @app.post("/api/orders")
            def orders():
                return ""
        """)
        self.write("endpoint.yaml", "orders_url: /api/orders\n")
        self.write("requests.robot", """
            *** Settings ***
            Library    RequestsLibrary    AS    HTTP
            Variables    endpoint.yaml
            Suite Setup    HTTP.Create Session    shop    http://localhost

            *** Test Cases ***
            Post an order
                ${response}=    HTTP.POST On Session    shop    ${orders_url}
            Against configured host
                Create Session    dynamic    ${ENV_URL}
                POST On Session    dynamic    ${orders_url}
            Against missing path
                POST On Session    shop    ${UNKNOWN}
            External service
                HTTP.POST    https://example.test/api/orders
            Bad session URL
                HTTP.Create Session    broken    http://[bad
                POST On Session    broken    /api/orders
        """)
        found = self.run_cli("--find", "/api/orders", "--exact", "--kind", "caller", "--kind", "route")
        calls = {item["fn"]: item for item in found["fetches"]}
        self.assertEqual(calls["Post an order"]["method"], "POST")
        self.assertEqual(calls["Post an order"]["route_trace"]["status"], "matched")
        self.assertEqual(calls["External service"]["route_trace"]["status"], "explicit_origin")
        self.assertTrue(calls["Against configured host"]["origin_dynamic"])
        unresolved = self.run_cli("--find", "Against missing path", "--kind", "caller")
        self.assertEqual(unresolved["fetches"][0]["unresolved_arguments"], ["path"])

        trace = self.run_cli("--trace", "Post an order")
        route, = trace["chains"][0]["children"]
        self.assertEqual((route["kind"], route["label"]), ("route", "POST /api/orders"))
        self.assertEqual(route["children"][0]["label"], "orders")
        for name in ("Against configured host", "External service"):
            trace = self.run_cli("--trace", name)
            request, = trace["chains"][0]["children"]
            self.assertEqual(request["kind"], "robot_request")

    def test_keyword_override_does_not_expand_builtin_arguments(self) -> None:
        self.write("suite.robot", """
            *** Test Case ***
            Use a wrapper
                Run Keyword    Never Executed
                BuiltIn.Run Keyword    Run Keyword    Never Executed
                Run Keyword    BuiltIn.Run Keyword    Never Executed
                No Operation
                [Teardown]    Run Keywords    BuiltIn.Run Keyword    Actually Executed
                ...    AND    Run Keywords    Also Executed

            *** Keyword ***
            Run Keyword
                [Arguments]    ${unused}
                No Operation
            Never Executed
                No Operation
            Actually Executed
                No Operation
            Also Executed
                No Operation
        """)
        trace = self.run_cli("--trace", "Use a wrapper")
        self.assertEqual({node["label"] for node in trace["chains"][0]["children"]},
                         {"Run Keyword", "Actually Executed", "Also Executed"})
        found = self.run_cli("--find", "Never Executed", "--exact", "--kind", "caller")
        self.assertNotIn("robot", found)
        for keyword in ("Actually Executed", "Also Executed"):
            found = self.run_cli("--find", keyword, "--exact", "--kind", "caller")
            call, = found["robot"]["calls"]
            self.assertEqual(call["owner"], "Use a wrapper")

    def test_find_limits_robot_call_locations_and_trace_keeps_inherited_owners(self) -> None:
        self.write("suite.robot", """
            *** Settings ***
            Test Setup    Run Keywords    Open Cart    AND    Check Cart

            *** Test Cases ***
            First cart
                Open Cart
            Second cart
                No Operation
            Third cart
                [Setup]    NONE
                Open Cart

            *** Keywords ***
            Open Cart
                No Operation
            Check Cart
                No Operation
        """)
        result = self.run_cli("--find", "cart", "--kind", "caller", "--limit", "2")
        calls = result["robot"]["calls"]
        self.assertEqual([(call["name"], call["line"]) for call in calls],
                         [("Open Cart", 2), ("Check Cart", 2), ("Open Cart", 6)])
        self.assertEqual(calls[0]["owner_count"], 2)
        self.assertEqual(calls[0]["owner"], "First cart")
        self.assertEqual(result["truncated"], {"robot_calls": 1})
        result = self.run_cli("--find", "Open Cart", "--exact", "--kind", "caller", "--all")
        self.assertEqual([call["line"] for call in result["robot"]["calls"]], [2, 6, 11])
        trace = self.run_cli("--trace", "Open Cart", "--direction", "upstream", "--depth", "1")
        self.assertEqual({node["label"] for node in trace["chains"][0]["children"]},
                         {"First cart", "Second cart", "Third cart"})

    def test_sessions_respect_hooks_branches_and_variable_scope(self) -> None:
        self.write("api.py", """
            from flask import Flask
            app = Flask(__name__)

            @app.get("/api/orders")
            def orders():
                return ""
        """)
        self.write("suite.robot", """
            *** Setting ***
            Library    RequestsLibrary
            Suite Teardown    Create Session    shutdown    http://localhost
            *** Variable ***
            ${endpoint}    http://localhost/api/orders
            *** Test Case ***
            Local setup declared late
                GET On Session    shop    /api/orders
                [Setup]    Create Session    shop    http://localhost
            Teardown session unavailable
                GET On Session    shutdown    /api/orders
            Conditional session unavailable
                IF    ${use_local}
                    Create Session    branch    http://localhost
                END
                GET On Session    branch    /api/orders
            Hostless base unavailable
                Create Session    relative    /prefix
                GET On Session    relative    /api/orders
            *** Keyword ***
            Fetch override
                [Arguments]    ${endpoint}
                GET    ${endpoint}
            Fetch assigned
                ${endpoint}=    Set Variable    https://example.test/api/orders
                GET    ${endpoint}
        """)
        for name in ("Teardown session unavailable", "Conditional session unavailable", "Hostless base unavailable"):
            trace = self.run_cli("--trace", name)
            request, = trace["chains"][0]["children"]
            self.assertEqual(request["kind"], "robot_request")
            self.assertEqual(request["label"], "GET /api/orders")
        for name in ("Fetch override", "Fetch assigned"):
            found = self.run_cli("--find", name, "--kind", "caller")
            self.assertEqual(found["fetches"][0]["unresolved_arguments"], ["path"])
        trace = self.run_cli("--trace", "Local setup declared late")
        route, = trace["chains"][0]["children"]
        self.assertEqual(route["kind"], "route")

    def test_generated_reports_do_not_count_toward_scan_coverage(self) -> None:
        self.write("log.html", '<meta content="Robot Framework 6.0.2" name="Generator">\n' + "x" * 600_000)
        self.write("results/report.html", '<meta name="Generator" content="Robot Framework 7">')
        self.write("results/output.xml", '<?xml version="1.0"?>\n<robot generator="Robot 6.0.2">\n' + "x" * 600_000)
        self.write("results/rerun2.xml", '<robot generator="Robot 6.0.2">')
        self.write("app/report.html", '<main id="ordinary-control"></main>')
        self.write("app/output.xml", "<application/>")
        self.write("suite.robot", "*** Test Cases ***\nSmoke\n    No Operation\n")
        doctor = self.run_cli("--doctor")
        self.assertEqual(doctor["files"]["total"], 3)
        self.assertEqual(doctor["files"]["html"], 1)
        self.assertEqual(doctor["scan_coverage"]["status"], "complete")

    def test_explicit_outline_skips_robot_output_regardless_of_filename(self) -> None:
        self.write("custom-log.html", '<meta name="Generator" content="Robot Framework 7">')
        self.write("custom-results.xml", '<robot generator="Robot 6.0.2">')
        self.write("report.html", '<main id="ordinary-control"></main>')

        for path in ("custom-log.html", "custom-results.xml"):
            result = self.run_cli("--outline", path)
            self.assertEqual(result["skipped"], "generated_robot_output")
            self.assertEqual(result["total_lines"], 0)
        outline = self.run_cli("--outline", "report.html")
        self.assertEqual(outline["items"][0]["name"], "#ordinary-control")
