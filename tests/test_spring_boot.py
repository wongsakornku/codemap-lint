"""Tests for Java / Spring Boot --outline, routes <-> Thymeleaf/JSP/JS fetch(), and @Value checks."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class SpringBootIntegrationTests(FakeRepoTestCase):
    def test_spring_routes_thymeleaf_jsp_outline_and_value_properties(self) -> None:
        self.write(
            "src/main/java/com/example/OrderController.java",
            """
            package com.example;

            import org.springframework.beans.factory.annotation.Value;
            import org.springframework.web.bind.annotation.*;

            @RestController
            @RequestMapping("/api/orders")
            public class OrderController {

                @Value("${app.max-retries}")
                private int maxRetries;

                @Value("${app.optional-flag:false}")
                private boolean optionalFlag;

                @Value("${app.missing-key}")
                private String missingKey;

                @GetMapping
                public String listOrders() {
                    return "orders";
                }

                @PostMapping
                public String createOrder() {
                    return "created";
                }

                @DeleteMapping("/{id}")
                public String deleteOrder() {
                    return "deleted";
                }

                @RequestMapping(
                    value = "/summary",
                    method = RequestMethod.GET
                )
                public String summary() {
                    return "summary";
                }
            }
            """,
        )
        self.write(
            "src/main/resources/application.yml",
            """
            server:
              port: 8080
            app:
              max-retries: 3
              unused-custom-key: abc
            """,
        )
        self.write(
            "src/main/resources/templates/orders.html",
            """
            <!DOCTYPE html>
            <html xmlns:th="http://www.thymeleaf.org">
            <body>
              <form th:action="@{/api/orders}" method="post">
                <button type="submit">Create</button>
              </form>
              <a th:href="@{/api/orders/{id}(id=${order.id})}">Bad Link</a>
              <a th:href="@{/api/orders/summary}">Summary</a>
              <script>
                fetch('/api/orders/42', { method: 'DELETE' });
                fetch('/api/unknown');
              </script>
            </body>
            </html>
            """,
        )
        self.write(
            "src/main/webapp/WEB-INF/jsp/legacy.jsp",
            """
            <form action="${pageContext.request.contextPath}/api/orders" method="post"></form>
            <script>
              fetch('/api/orders/summary', { method: 'POST' });
            </script>
            """,
        )
        self.write(
            "src/test/java/com/example/OrderControllerTest.java",
            """
            class OrderControllerTest {
                void testList() {
                    new OrderController().listOrders();
                }
            }
            """,
        )

        engine = CodeMapEngine(self.root)

        # --outline Java class, methods, and route annotations
        out = engine.outline("src/main/java/com/example/OrderController.java")
        by_name = {it["name"]: it for it in out["items"]}
        self.assertEqual(by_name["OrderController"]["kind"], "class")
        self.assertIn("@RestController", by_name["OrderController"]["route"])
        self.assertIn("/api/orders", by_name["OrderController"]["route"])
        self.assertEqual(by_name["OrderController.listOrders"]["route"], "GET /api/orders")
        self.assertEqual(by_name["OrderController.createOrder"]["route"], "POST /api/orders")
        self.assertEqual(by_name["OrderController.deleteOrder"]["route"], "DELETE /api/orders/{id}")
        self.assertEqual(by_name["OrderController.summary"]["route"], "GET /api/orders/summary")

        # --check: routes <-> Thymeleaf/JSP/JS fetches and @Value <-> application.yml
        chk = engine.check()
        self.assertEqual([f["norm"] for f in chk["unmapped_fetches"]], ["/api/unknown"])
        mismatches = {(m["method"], m["norm"]) for m in chk["method_mismatches"]}
        # th:href @{/api/orders/{id}} defaults to GET against DELETE-only /{id}; JSP fetch POST against GET-only /summary
        self.assertEqual(mismatches, {("GET", "/api/orders/{}"), ("POST", "/api/orders/summary")})
        self.assertEqual(chk["unknown_setting_reads"], ["app.missing-key"])
        # server.port is built-in Spring property so not flagged; app.unused-custom-key is flagged
        self.assertEqual(chk["unused_settings"], ["app.unused-custom-key"])

        # --find across Java classes, tests, and application.yml properties
        java_find = engine.find("OrderController", exact=True)
        self.assertTrue(java_find["java"]["definitions"])
        self.assertEqual([t["file"] for t in java_find["tests"]], ["src/test/java/com/example/OrderControllerTest.java"])

        prop_find = engine.find("app.max-retries", exact=True)
        self.assertTrue(prop_find["settings_uses"]["app.max-retries"])
        self.assertEqual(prop_find["settings_decl"]["app.max-retries"][0]["file"], "src/main/resources/application.yml")

    def test_mixed_java_and_kotlin_spring_boot_project(self) -> None:
        self.write(
            "src/main/java/com/example/OrderController.java",
            """
            package com.example;

            import org.springframework.web.bind.annotation.*;

            @RestController
            @RequestMapping("/api/orders")
            public class OrderController {
                @GetMapping
                public String listOrders() {
                    return "orders";
                }
            }
            """,
        )
        self.write(
            "src/main/kotlin/com/example/CustomerController.kt",
            """
            package com.example

            import org.springframework.beans.factory.annotation.Value
            import org.springframework.web.bind.annotation.*

            data class CustomerDto(val id: Long, val name: String)

            @RestController
            @RequestMapping("/api/customers")
            class CustomerController(
                @field:Value("\\${app.customer-limit}")
                private val limit: Int,
            ) {
                @Value("\\${app.missing-kt-key}")
                lateinit var missingKt: String

                @GetMapping
                fun listCustomers() = listOf(CustomerDto(1L, formatCustomerName("Ada")))

                @DeleteMapping("/{id}")
                suspend fun deleteCustomer(id: Long): String {
                    return "deleted"
                }
            }

            fun formatCustomerName(raw: String): String {
                return raw.trim()
            }
            """,
        )
        self.write(
            "src/main/resources/application.properties",
            "server.port=8080\napp.customer-limit=50\n",
        )
        self.write(
            "static/app.js",
            """
            fetch('/api/orders');
            fetch('/api/customers');
            fetch('/api/customers/7', { method: 'DELETE' });
            fetch('/api/customers/7', { method: 'PUT' });
            """,
        )
        self.write(
            "src/test/kotlin/com/example/CustomerControllerTest.kt",
            """
            class CustomerControllerTest {
                fun testCustomers(ctrl: CustomerController) {
                    ctrl.listCustomers()
                }
            }
            """,
        )

        engine = CodeMapEngine(self.root)

        # --outline on .kt
        kt_outline = engine.outline("src/main/kotlin/com/example/CustomerController.kt")
        by_name = {it["name"]: it for it in kt_outline["items"]}
        self.assertEqual(by_name["CustomerDto"]["kind"], "class")
        self.assertEqual(by_name["CustomerController"]["kind"], "class")
        self.assertIn("@RestController", by_name["CustomerController"]["route"])
        self.assertIn("/api/customers", by_name["CustomerController"]["route"])
        self.assertEqual(by_name["CustomerController.listCustomers"]["route"], "GET /api/customers")
        self.assertEqual(by_name["CustomerController.deleteCustomer"]["route"], "DELETE /api/customers/{id}")
        self.assertEqual(by_name["formatCustomerName"]["kind"], "fn")

        # --check across mixed Java + Kotlin controllers + JS + application.properties
        chk = engine.check()
        self.assertEqual(chk["unmapped_fetches"], [])
        self.assertEqual(len(chk["method_mismatches"]), 1)
        self.assertEqual(chk["method_mismatches"][0]["method"], "PUT")
        self.assertEqual(chk["method_mismatches"][0]["norm"], "/api/customers/7")
        self.assertEqual(chk["method_mismatches"][0]["allowed"], ["DELETE"])
        self.assertEqual(chk["unknown_setting_reads"], ["app.missing-kt-key"])
        self.assertEqual(chk["unused_settings"], [])

        # --find across Java/Kotlin symbols and application.properties
        kt_find = engine.find("CustomerController", exact=True)
        self.assertTrue(kt_find["java"]["definitions"])
        self.assertEqual([t["file"] for t in kt_find["tests"]], ["src/test/kotlin/com/example/CustomerControllerTest.kt"])

        prop_find = engine.find("app.customer-limit", exact=True)
        self.assertTrue(prop_find["settings_uses"]["app.customer-limit"])
        self.assertEqual(
            prop_find["settings_decl"]["app.customer-limit"][0]["file"],
            "src/main/resources/application.properties",
        )
