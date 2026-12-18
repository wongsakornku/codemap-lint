"""Tests for Java / Spring Boot --outline, routes <-> Thymeleaf/JSP/JS fetch(), and @Value checks."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class SpringBootIntegrationTests(FakeRepoTestCase):
    def test_kotlin_imported_mapping_constants_and_unresolved_expressions(self) -> None:
        self.write("src/main/kotlin/Paths.kt", """
            package fixtures
            object Paths {
                const val PREFIX: String = "/api/v1/catalog"
                const val LIST = "/items"
                const val COMPUTED = "/com"
                    + "puted"
            }
        """)
        self.write("src/main/kotlin/ItemController.kt", """
            import fixtures.Paths.PREFIX as BASE
            import fixtures.Paths as Routes
            @RequestMapping(BASE)
            class ItemController {
                @PostMapping(Routes.LIST)
                fun list() {}
                @GetMapping(Routes.COMPUTED)
                fun unknown() {}
            }
        """)
        engine = CodeMapEngine(self.root)
        route, = engine.find("/api/v1/catalog/items", exact=True)["routes"]
        self.assertEqual((route["method"], route["handler"]), ("POST", "ItemController.list"))
        unresolved, = engine.check()["unresolved_routes"]
        self.assertEqual(unresolved["expressions"], ["Routes.COMPUTED"])
        items = {item["name"]: item for item in engine.outline("src/main/kotlin/ItemController.kt")["items"]}
        self.assertEqual(items["ItemController.list"]["route"], "POST /api/v1/catalog/items")
        self.assertEqual(items["ItemController.unknown"]["route"], "GET (unresolved)")

    def test_yaml_key_locations_and_conditional_property_reads(self) -> None:
        self.write("src/main/resources/application.yml", """
            search:
              retention-days: 10
            cache:
              "retention-days": 30
            app:
              features-toggle:
                cache-enabled: true
                index-enabled: true
                commented-enabled: false
            ---
            cache:
              'retention-days': 60
        """)
        self.write("src/main/kotlin/Features.kt", '''
            // @ConditionalOnProperty(name = ["app.features-toggle.commented-enabled"])
            @ConditionalOnProperty(
                name = ["cache-enabled", "index-enabled"],
                prefix = "app.features-toggle."
            )
            class Features
        ''')
        engine = CodeMapEngine(self.root)
        result = engine.find("retention-days")
        self.assertEqual(
            {key: [loc["line"] for loc in locs] for key, locs in result["settings_decl"].items()},
            {"search.retention-days": [2], "cache.retention-days": [4, 12]},
        )
        result = engine.find("app.features-toggle")
        self.assertEqual(
            set(result["settings_uses"]),
            {"app.features-toggle.cache-enabled", "app.features-toggle.index-enabled"},
        )
        self.assertEqual(
            engine.check()["unused_settings"],
            ["app.features-toggle.commented-enabled", "cache.retention-days", "search.retention-days"],
        )

    def test_config_reads_skip_commented_and_quoted_annotations(self) -> None:
        self.write("src/main/resources/application.properties", "live.key=yes\n")
        self.write("src/main/kotlin/Reader.kt", r'''
            class Reader {
                // @Value("\${comment.line}")
                /*
                 * @Value("\${comment.block}")
                 * System.getenv("COMMENT_ENV")
                 */
                private val sample = "@Value('\${quoted.annotation}')"
                @Value("\${live.key}") private val live: String
                @Value("\${misspelled.key}") private val misspelled: String
            }
        ''')
        result = CodeMapEngine(self.root).check()
        self.assertEqual(result["unknown_setting_reads"], ["misspelled.key"])
        self.assertEqual(result["undeclared_env_reads"], [])
        self.assertEqual(result["unused_settings"], [])

    def test_property_source_loads_only_referenced_module_resources(self) -> None:
        self.write("service/src/main/java/AReader.java", '''
            class AReader {
                @Value("${info.build.version}")
                private String version;
                @Value("${another.setting}")
                private String another;
                @Value("${info.build.typo}")
                private String typo;
                @Value("${unreferenced.key}")
                private String unreferenced;
            }
        ''')
        self.write("service/src/main/java/ZApplication.java", '''
            @PropertySource(
                value = {"classpath:/build-metadata.properties", "classpath:nested/extra.properties"},
                ignoreResourceNotFound = true
            )
            // @PropertySource("classpath:unreferenced.properties")
            class ZApplication {}
        ''')
        self.write("service/src/main/resources/build-metadata.properties", "info.build.version=1\n")
        self.write("service/src/main/resources/nested/extra.properties", "another.setting=1\n")
        self.write("service/src/main/resources/unreferenced.properties", "unreferenced.key=1\n")
        self.write("src/main/resources/build-metadata.properties", "info.build.typo=1\n")
        result = CodeMapEngine(self.root).check()
        self.assertEqual(result["unknown_setting_reads"], ["info.build.typo", "unreferenced.key"])
        self.assertEqual(result["unused_settings"], [])

    def test_pom_entries_and_kotlin_source_roots(self) -> None:
        self.write("pom.xml", """
            <project xmlns="http://maven.apache.org/POM/4.0.0">
              <!-- <artifactId>ignored</artifactId> -->
              <dependencies><dependency>
                <groupId>io.projectreactor</groupId><artifactId>reactor-core</artifactId>
              </dependency></dependencies>
              <build><plugins><plugin>
                <artifactId>kotlin-maven-plugin</artifactId>
                <executions><execution><id>compile</id>
                  <configuration><sourceDirs>
                    <source>src/main/java</source>
                    <sourceDir>${project.basedir}/target/generated-sources</sourceDir>
                  </sourceDirs></configuration>
                </execution></executions>
              </plugin></plugins></build>
            </project>
        """)
        self.write("broken/pom.xml", "<project>")
        engine = CodeMapEngine(self.root)
        dep, plugin = engine.find_many(["reactor-core", "kotlin-maven-plugin"], exact=True)
        self.assertEqual(dep["maven"][0]["line"], 4)
        self.assertEqual(plugin["maven"][0]["source_roots"], {"compile": ["src/main/java", "target/generated-sources"]})

    def test_kotlin_handler_and_reactive_calls(self) -> None:
        self.write("Router.kt", """
            class Router(private val repo: OrderRepository) {
                fun routes() = coRouter {
                    accept(MediaType.APPLICATION_JSON).nest {
                        GET("/api/orders", ::show)
                    }
                    GET("/api/orders", ::fallback)
                }
                suspend fun show(req: ServerRequest) {
                    `load orders`()
                }
                fun `load orders`() {
                    Mono.fromCallable {
                        repo
                            .load()
                    }.subscribeOn(elastic())
                    // .block()
                }
            }
        """)
        engine = CodeMapEngine(self.root)
        routes = engine.find("/api/orders", exact=True)["routes"]
        self.assertEqual([r["order"] for r in routes], [1, 2])
        self.assertEqual(routes[0]["accept"], "MediaType.APPLICATION_JSON")
        self.assertEqual(routes[0]["handler"], "::show")
        self.assertNotIn("accept", routes[1])
        items = {item["name"]: item for item in engine.outline("Router.kt")["items"]}
        self.assertTrue(items["Router.show"]["suspend"])
        self.assertEqual([op["name"] for op in items["Router.load orders"]["operators"]], ["fromCallable", "subscribeOn"])
        self.assertEqual(items["Router.load orders"]["operators"][0]["end"], 15)
        result = engine.find("load orders", exact=True)["java"]
        self.assertEqual(result["calls"][0]["owner"], "Router.show")
        site, = result["contexts"][0]["calls"]
        self.assertEqual((site["type"], site["method"], site["line"]), ("OrderRepository", "load", 14))
        operator_match, = engine.find("fromCallable", exact=True)["java"]["contexts"]
        self.assertIn(site, operator_match["calls"])

    def test_webclient_templates_and_reactor_order(self) -> None:
        self.write("Api.java", """
            class Api {
                WebClient client = WebClient.builder().baseUrl("https://example.invalid").build();
                Mono<String> request() {
                    return client.get().uri("/api/items/{id}", 42)
                        .retrieve().bodyToMono(String.class)
                        .timeout(Duration.ofMillis(250)).retryWhen(Retry.max(2))
                        .onErrorResume(this::fallback);
                }
                void update() {
                    client.post().uri(uri -> uri.path("/api/items")
                        .queryParam("active", true).build());
                }
            }
        """)
        engine = CodeMapEngine(self.root)
        get, post = engine.find("/api/items")["webclient"]
        self.assertEqual(get["uri"], "https://example.invalid/api/items/42")
        self.assertEqual(post["uri"], "https://example.invalid/api/items?active=true")
        self.assertEqual(post["method"], "POST")
        ctx, = engine.find("retryWhen", exact=True)["java"]["contexts"]
        self.assertEqual((ctx["name"], ctx["line"], ctx["end"]), ("Api.request", 3, 8))
        self.assertEqual([op["name"] for op in ctx["operators"]], ["timeout", "retryWhen", "onErrorResume"])
        self.assertIn(".retryWhen(Retry.max(2))", ctx["operators"][1]["text"])

    def test_webclient_config_reference_and_unrelated_client(self) -> None:
        self.write("Api.java", """
            class Api {
                @Value("${partner.url}")
                private String host;
                WebClient client = WebClient.builder().baseUrl(host).build();
                void load() {
                    client.get().uri("/api/items/{id}", id);
                    other.get().uri("/api/items/other");
                }
            }
        """)
        call, = CodeMapEngine(self.root).find("/api/items")["webclient"]
        self.assertEqual(call["base_ref"], "partner.url")
        self.assertEqual(call["uri"], "/api/items/{id}")

    def test_receiver_and_ambiguous_calls(self) -> None:
        self.write("Orders.java", """
            interface Orders {
                void load();
            }
            interface Invoices {
                void load();
            }
            class Handler {
                private Orders orders;
                void handle() {
                    orders.load();
                    select().load();
                }
            }
        """)
        typed, ambiguous = CodeMapEngine(self.root).find("load", exact=True)["java"]["calls"]
        self.assertEqual(typed["receiver_type"], "Orders")
        self.assertEqual(ambiguous["owner"], "Handler.handle")
        self.assertEqual(ambiguous["candidates"], ["Invoices.load", "Orders.load"])

    def test_substring_find_keeps_method_bodies_out_of_the_listing(self) -> None:
        self.write("Handler.java", """
            class Handler {
                private Orders orders;
                void getOrder() {
                    orders.save();
                }
                void save() { orders.save(); }
            }
            class Orders {
                void save() {}
            }
        """)
        java = CodeMapEngine(self.root).find("get")["java"]
        self.assertIn("Handler.getOrder", [item["name"] for item in java["definitions"]])
        self.assertEqual(java["contexts"], [])
        body = CodeMapEngine(self.root).find("getOrder", exact=True)["java"]["contexts"]
        self.assertEqual(
            [(site["type"], site["method"]) for site in body[0]["calls"]],
            [("Orders", "save")],
        )

    def test_short_query_does_not_index_every_matching_test_class(self) -> None:
        self.write("src/test/java/com/example/GetOrdersTest.java", """
            class GetOrdersTest {
                void getOrders() { orders.get(); }
            }
        """)
        broad = CodeMapEngine(self.root).find("get")
        self.assertFalse(broad["java"]["definitions"])
        self.assertEqual([t["file"] for t in broad["tests"]], ["src/test/java/com/example/GetOrdersTest.java"])
        named = CodeMapEngine(self.root).find("GetOrdersTest")["java"]["definitions"]
        self.assertIn("GetOrdersTest", [item["name"] for item in named])

    def test_nested_responses_and_class_scoped_mapping_constants(self) -> None:
        self.write("Controller.java", """
            @RequestMapping("/api")
            class Controller {
                @GetMapping(PATH)
                @ApiResponses(value = { @ApiResponse(code = 200),
                    @ApiResponse(code = 500, message = ")") })
                String read() { return ""; }
                @PutMapping(path = PATH, produces = "application/json")
                @ApiResponses({
                    @ApiResponse(code = 200) }) void update() {}
                static final String PATH = "/item";
            }
            @RequestMapping("/api")
            class Other {
                @GetMapping(PATH)
                void unknown() {}
            }
        """)
        engine = CodeMapEngine(self.root)
        routes = engine.find("/api/item", exact=True)["routes"]
        self.assertEqual([(r["method"], r["line"]) for r in routes], [("GET", 3), ("PUT", 7)])
        self.assertFalse(engine.find("/api", exact=True)["routes"])
        self.assertEqual(engine.check()["unresolved_routes"], [
            {"file": "Controller.java", "line": 14, "fn": "Other.unknown", "expressions": ["PATH"]},
        ])
        items = engine.outline("Controller.java")["items"]
        badges = {item["name"]: item.get("route") for item in items}
        self.assertEqual(badges["Controller.read"], "GET /api/item")
        self.assertEqual(badges["Other.unknown"], "GET (unresolved)")

    def test_multiline_and_composed_webflux_wiring(self) -> None:
        self.write("Routes.java", """
            class Routes {
                RouterFunction<ServerResponse> routes() {
                    return RouterFunctions.route()
                        .path("/api", b -> b.GET(
                            "/list", this::list))
                        .route(RequestPredicates.method(HttpMethod.PATCH)
                            .and(RequestPredicates.path("/api/edit"))
                            .and(RequestPredicates.accept(MediaType.APPLICATION_JSON)), this::edit)
                        .build();
                }
            }
        """)
        self.write("frontend.js", """
            fetch("/api/list");
            fetch("/api/edit", {method: "PATCH"});
            fetch("/api/missing");
            fetch("/api/list", {method: "DELETE"});
        """)
        engine = CodeMapEngine(self.root)
        for path, verb, line in [("list", "GET", 4), ("edit", "PATCH", 6)]:
            route, = engine.find("/api/" + path, exact=True)["routes"]
            self.assertEqual((route["method"], route["line"], route["handler"]), (verb, line, "this::" + path))
            self.assertEqual(route.get("accept"), "MediaType.APPLICATION_JSON" if path == "edit" else None)
        result = engine.check()
        self.assertEqual([f["raw"] for f in result["unmapped_fetches"]], ["/api/missing"])
        mismatch, = result["method_mismatches"]
        self.assertEqual((mismatch["method"], mismatch["raw"], mismatch["allowed"]), ("DELETE", "/api/list", ["GET"]))

    def test_spring_class_mapping_aliases_and_qualified_local_constant(self) -> None:
        self.write("Controller.java", """
            @RequestMapping(path = {"/api/v1", "/api/v2"})
            class Controller {
                private static final String PATH = "/orders";
                @GetMapping(Controller.PATH)
                public String read() { return "ok"; }
            }
        """)
        self.write("ui.js", "fetch('/api/v1/orders'); fetch('/api/v2/orders');\n")
        engine = CodeMapEngine(self.root)
        self.assertEqual(engine.check()["unmapped_fetches"], [])
        self.assertEqual(engine.check()["unresolved_routes"], [])
        self.assertEqual(
            engine.outline("Controller.java")["items"][-1]["route"],
            "GET /api/v1/orders, GET /api/v2/orders",
        )

    def test_same_line_webflux_accept_variants_preserve_order(self) -> None:
        self.write("Media.java", """
            class Media {
                RouterFunction<ServerResponse> routes() {
                    return RouterFunctions.route()
                        .GET("/api/media", accept(TEXT_PLAIN), this::plain).GET("/api/media", accept(APPLICATION_JSON), this::json)
                        .build();
                }
            }
        """)
        routes = CodeMapEngine(self.root).find("/api/media", exact=True)["routes"]
        self.assertEqual(
            [(r["order"], r["accept"], r["handler"]) for r in routes],
            [(1, "TEXT_PLAIN", "this::plain"), (2, "APPLICATION_JSON", "this::json")],
        )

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
        self.assertEqual(by_name["CustomerDto"]["kind"], "data class")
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

    def test_webflux_functional_routes_and_method_references(self) -> None:
        self.write(
            "src/main/java/com/example/OrderRouter.java",
            """
            package com.example;

            import org.springframework.context.annotation.Bean;
            import org.springframework.context.annotation.Configuration;
            import org.springframework.web.reactive.function.server.RequestPredicates;
            import org.springframework.web.reactive.function.server.RouterFunction;
            import org.springframework.web.reactive.function.server.RouterFunctions;
            import org.springframework.web.reactive.function.server.ServerResponse;

            @Configuration
            public class OrderRouter {
                @Bean
                public RouterFunction<ServerResponse> orderRoutes(OrderHandler handler) {
                    return RouterFunctions.route()
                        .path("/api/orders", b -> b
                            .GET("", handler::listOrders)
                            .POST("/{id}", handler::createOrder)
                        )
                        .build();
                }

                @Bean
                public RouterFunction<ServerResponse> legacyRoutes(OrderHandler handler) {
                    return RouterFunctions.route(RequestPredicates.DELETE("/api/orders/{id}"), handler::deleteOrder)
                        .andRoute(RequestPredicates.GET("/api/health"), handler::health);
                }
            }
            """,
        )
        self.write(
            "src/main/java/com/example/OrderHandler.java",
            """
            package com.example;

            import org.springframework.stereotype.Component;
            import org.springframework.web.reactive.function.server.ServerRequest;
            import org.springframework.web.reactive.function.server.ServerResponse;
            import reactor.core.publisher.Mono;

            @Component
            public class OrderHandler {
                private final OrderService orderService;

                public Mono<ServerResponse> listOrders(ServerRequest req) {
                    return req.bodyToMono(String.class)
                        .flatMap(orderService::processOrder)
                        .flatMap(res -> ServerResponse.ok().bodyValue(res));
                }

                public Mono<ServerResponse> createOrder(ServerRequest req) {
                    return ServerResponse.ok().build();
                }

                public Mono<ServerResponse> deleteOrder(ServerRequest req) {
                    return ServerResponse.noContent().build();
                }

                public Mono<ServerResponse> health(ServerRequest req) {
                    return ServerResponse.ok().build();
                }
            }
            """,
        )
        self.write(
            "src/main/kotlin/com/example/OrderService.kt",
            """
            package com.example

            import reactor.core.publisher.Mono

            class OrderService {
                fun processOrder(payload: String): Mono<String> {
                    return Mono.just(payload)
                }
            }
            """,
        )
        self.write(
            "src/main/kotlin/com/example/CustomerRouter.kt",
            """
            package com.example

            import org.springframework.context.annotation.Bean
            import org.springframework.context.annotation.Configuration
            import org.springframework.web.reactive.function.server.coRouter

            @Configuration
            class CustomerRouter {
                @Bean
                fun customerRoutes(handler: CustomerHandler) = coRouter {
                    "/api/customers".nest {
                        GET("", handler::listCustomers)
                        PUT("/{id}", handler::updateCustomer)
                    }
                }
            }
            """,
        )
        self.write(
            "static/app.js",
            """
            fetch('/api/orders');
            fetch('/api/orders/1', { method: 'POST' });
            fetch('/api/orders/1', { method: 'DELETE' });
            fetch('/api/health');
            fetch('/api/customers');
            fetch('/api/customers/9', { method: 'PUT' });
            fetch('/api/customers/9', { method: 'DELETE' });
            fetch('/api/missing');
            """,
        )

        engine = CodeMapEngine(self.root)

        chk = engine.check()
        self.assertEqual([f["norm"] for f in chk["unmapped_fetches"]], ["/api/missing"])
        self.assertEqual(len(chk["method_mismatches"]), 1)
        self.assertEqual(chk["method_mismatches"][0]["method"], "DELETE")
        self.assertEqual(chk["method_mismatches"][0]["norm"], "/api/customers/9")
        self.assertEqual(chk["method_mismatches"][0]["allowed"], ["PUT"])

        svc_find = engine.find("processOrder", exact=True)
        self.assertEqual(
            [d["file"] for d in svc_find["java"]["definitions"]],
            ["src/main/kotlin/com/example/OrderService.kt"],
        )
        self.assertEqual(
            [c["file"] for c in svc_find["java"]["calls"]],
            ["src/main/java/com/example/OrderHandler.java"],
        )

        handler_find = engine.find("listOrders", exact=True)
        self.assertEqual(
            [c["file"] for c in handler_find["java"]["calls"]],
            ["src/main/java/com/example/OrderRouter.java"],
        )

    def test_spring_inline_annotation_requestmapping_any_string_comment_and_services(self) -> None:
        self.write(
            ".codemap.toml",
            """
            [[services]]
            name = "core"
            route_files = ["src/main/java/com/example/AnyController.java"]
            web_files = ["static/core.js"]

            [[services]]
            name = "billing"
            route_files = ["src/main/java/com/example/BillingController.java"]
            web_files = ["static/billing.js"]
            """,
        )
        self.write(
            "src/main/java/com/example/AnyController.java",
            """
            package com.example;
            import org.springframework.web.bind.annotation.*;

            @RestController
            public class AnyController {
                private static final String GLOB = "/*";

                @RequestMapping("/api/any")
                public String handleAny() { return GLOB; }

                @GetMapping("/api/inline") public String handleInline() { return "ok"; }
            }
            """,
        )
        self.write(
            "src/main/java/com/example/BillingController.java",
            """
            package com.example;
            import org.springframework.web.bind.annotation.*;

            @RestController
            public class BillingController {
                @PostMapping("/api/billing/charge")
                public String charge() { return "ok"; }
            }
            """,
        )
        self.write(
            "static/core.js",
            """
            fetch('/api/any', { method: 'POST' });
            fetch('/api/inline');
            fetch('/api/billing/charge', { method: 'POST' });
            """,
        )
        self.write("static/billing.js", "fetch('/api/billing/charge', { method: 'POST' });\n")

        engine = CodeMapEngine(self.root)
        out = engine.outline("src/main/java/com/example/AnyController.java")
        by_name = {it["name"]: it for it in out["items"]}
        self.assertEqual(by_name["AnyController.handleInline"]["route"], "GET /api/inline")

        chk = engine.check()
        self.assertEqual(chk["unmapped_fetches"], [])
        self.assertEqual(chk["method_mismatches"], [])
        self.assertEqual(len(chk["cross_port_fetches"]), 1)
        self.assertEqual(chk["cross_port_fetches"][0]["target_server"], "billing")

    def test_configuration_properties_bind_flattened_yaml_leaves(self) -> None:
        self.write(
            "src/main/java/com/example/ApplicationConfig.java",
            """
            package com.example;

            import org.springframework.boot.context.properties.ConfigurationProperties;

            @ConfigurationProperties(prefix = "application")
            public class ApplicationConfig {
                private WorkerPool workerPool;
                private String secret;

                public static class WorkerPool {
                    private int requestTimeOutInMs;
                }
            }
            """,
        )
        self.write(
            "src/main/kotlin/com/example/RabbitConfig.kt",
            """
            package com.example

            import org.springframework.boot.context.properties.ConfigurationProperties

            @ConfigurationProperties("rabbitmq")
            data class RabbitConfig(
                val username: String,
                val password: String,
            )
            """,
        )
        self.write(
            "src/main/java/com/example/Reader.java",
            """
            package com.example;

            import org.springframework.beans.factory.annotation.Value;

            public class Reader {
                @Value("${application.worker-pool.request-timeout-in-ms}")
                private int wrongSpelling;

                @Value("${sampleSettings.label}")
                private String sampleSettings;
            }
            """,
        )
        self.write(
            "src/main/resources/application.yml",
            """
            application:
              worker-pool:
                request-time-out-in-ms: 3000
              secret: kept
              unused-leaf: 1
            rabbitmq:
              username: app
              password: hidden
            sampleSettings:
              label: #placeholder#
            """,
        )
        chk = CodeMapEngine(self.root).check()
        self.assertEqual(
            chk["unknown_setting_reads"],
            ["application.worker-pool.request-timeout-in-ms"],
        )
        self.assertEqual(chk["unused_settings"], ["application.unused-leaf"])
        self.assertNotIn("sampleSettings.label", chk["unknown_setting_reads"])
