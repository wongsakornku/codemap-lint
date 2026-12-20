"""Synthetic Go symbol, environment, routing, and HTMX integration tests."""
from __future__ import annotations

import json

from code_map.core.engine import CodeMapEngine
from code_map.formatters.json_fmt import format_json
from code_map.formatters.text import format_find
from code_map.parsers.go_lang import mask_go_comments_and_strings
from tests.helpers import FakeRepoTestCase


class GoIntegrationTests(FakeRepoTestCase):
    def test_cached_router_factory_without_direct_framework_import(self) -> None:
        cache = self.root / ".cache"
        self.write("router.go", """
            package main
            import "github.com/gin-gonic/gin"
            func NewRouter() *gin.Engine { return gin.New() }
        """)
        main = self.write("main.go", """
            package main
            func main() {
                r := NewRouter()
                r.GET("/api/one", handler)
            }
        """)
        engine = CodeMapEngine(self.root, parse_cache=cache)
        expected = CodeMapEngine(self.root).find("/api/one", kinds=["route"])
        self.assertEqual(len(expected["routes"]), 1)
        self.assertEqual(engine.find("/api/one", kinds=["route"]), expected)
        entries = list(cache.glob("go-*.json"))
        self.assertEqual(len(entries), 2)
        before = [p.stat().st_mtime_ns for p in entries]
        self.assertEqual(engine.find("/api/one", kinds=["route"]), expected)
        self.assertEqual([p.stat().st_mtime_ns for p in entries], before)
        for entry in entries:
            entry.write_text("incomplete")
        self.assertEqual(engine.find("/api/one", kinds=["route"]), expected)
        main.write_text(main.read_text().replace("/api/one", "/api/two"))
        self.assertFalse(engine.find("/api/one", kinds=["route"])["routes"])
        self.assertEqual(len(engine.find("/api/two", kinds=["route"])["routes"]), 1)

    def test_unused_go_registration_does_not_satisfy_a_request(self) -> None:
        self.write("main.go", """
            package main
            import "github.com/gin-gonic/gin"
            func main() {
                app := gin.New()
                app.GET("/api/status", handler)
                attach(app)
            }
            func attach(r *gin.Engine) { r.GET("/api/ready", handler) }
            func unused(r *gin.Engine) { r.GET("/api/detached", handler) }
            """)
        self.write("client.js", "fetch('/api/ready'); fetch('/api/detached');\n")
        engine = CodeMapEngine(self.root)
        self.assertEqual([f["norm"] for f in engine.check()["unmapped_fetches"]], ["/api/detached"])
        self.assertTrue(engine.find("/api/detached", exact=True)["routes"][0]["mount_unresolved"])
    def test_outline_masks_raw_strings_and_supports_generics_and_grouped_types(self) -> None:
        source = """
            package service
            import "fmt"

            type Box[T any] struct {
                value T
                field string `json:"value"`
            }
            type (
                Loader interface {
                    Load() error
                }
                Label = string
            )

            func (b *Box[T]) Load() error {
                const text = `{"closed": "}"}
            func Bogus() {}
            // still inside the string
            `
                /*
                func AlsoBogus() { } }
                */
                fmt.Println(text, "escaped \\" block {", '}')
                return nil
            }

            func Make[T any](value T) Box[T] {
                return Box[T]{value: value}
            }

            func MakeLoader() func() (*Box[int], error) {
                return nil
            }
        """
        fp = self.write("service.go", source)
        lines = fp.read_text().splitlines()
        masked = mask_go_comments_and_strings(lines)
        self.assertEqual(list(map(len, masked)), list(map(len, lines)))
        self.assertNotIn("Bogus", "\n".join(masked))
        self.assertIn("fmt.Println", "\n".join(masked))
        result = CodeMapEngine(self.root).outline("service.go")
        kinds = {item["name"]: item["kind"] for item in result["items"]}
        self.assertEqual(kinds, {"Box": "struct", "Loader": "interface", "Label": "type", "Box.Load": "method", "Make": "fn", "MakeLoader": "fn"})
        spans = {item["name"]: item["lines"] for item in result["items"]}
        self.assertEqual(spans["Box.Load"], "15-25")
        self.assertEqual(spans["Make"], "27-29")
        self.assertEqual(spans["MakeLoader"], "31-33")

    def test_exact_case_sensitive_find_tests_and_truncation(self) -> None:
        self.write(
            "server.go",
            """
            package server
            import (
                logger "log/slog"
                "fmt"
            )
            type Server struct {}
            func (s *Server) Serve() {}
            func serve() {
                s.Serve()
                s.Serve()
                someone.ServeMore()
                logger.Info("ready")
                fmt.Println("Serve")
            }
            """,
        )
        self.write("server_test.go", "package server\nfunc TestServe() { s.Serve() }\n")
        self.write("vendor/server.go", "package vendor\nfunc Serve() {}\n")
        self.write("rpc/messages.pb.go", "package rpc\nfunc Serve() {}\n")
        self.write("site/index_templ.go", "package site\nfunc Serve() {}\n")
        engine = CodeMapEngine(self.root)

        result = engine.find("Serve", exact=True, case_sensitive=True, limit=1)
        self.assertEqual([item["name"] for item in result["go"]["definitions"]], ["Server.Serve"])
        self.assertEqual([item["name"] for item in result["go"]["calls"]], ["s.Serve"])
        self.assertEqual(result["truncated"]["go_calls"], 1)
        self.assertEqual([item["file"] for item in result["tests"]], ["server_test.go"])
        self.assertEqual([item["line"] for item in result["unclassified"]], [13])
        self.assertFalse(result["other"])
        self.assertIn("[go_defs]", format_find(result))
        self.assertIn("[go_calls]", format_find(result))
        self.assertEqual(engine.find("logger", exact=True)["go"]["imports"][0]["name"], "log/slog")
        self.assertIn("[go_imports]", format_find(engine.find("fmt", exact=True)))
        self.assertTrue(engine.find("Server.Serve", exact=True)["go"]["definitions"])
        self.assertNotIn("go", json.loads(format_json(engine.find("absent", exact=True))))

    def test_gin_echo_fiber_http_routes_and_environment(self) -> None:
        self.write(
            "gin.go",
            """
            package api
            import (
                web "github.com/gin-gonic/gin"
                system "os"
                protocol "net/http"
            )
            func setup() {
                r := web.Default()
                v1 := r.Group("/api")
                orders := v1.Group("/orders")
                orders.GET("/:id", handler)
                orders.Handle(protocol.MethodPatch, "/:id", handler)
                orders.Any("/health", handler)
                _ = system.Getenv("ORDERS_TOKEN")
                _, _ = system.LookupEnv(`MISSING_FLAG`)
                _ = "system.Getenv(\\"IGNORED\\")"
            }
            """,
        )
        self.write(
            "echo.go",
            """
            package api
            import (
                "github.com/labstack/echo/v4"
                "net/http"
            )
            func mountEcho() {
                e := echo.New()
                orders := e.Group("/api/echo")
                orders.Match([]string{http.MethodGet, "POST"}, "/orders/:id", handler)
                e.Any("/api/echo/health", handler)
                unknown.GET("/api/decoy", handler)
            }
            """,
        )
        self.write(
            "fiber.go",
            """
            package api
            import f "github.com/gofiber/fiber/v2"
            func mountFiber(app *f.App) {
                g := app.Group("/api/fiber")
                g.Delete("/orders/:id", handler)
                g.Add(f.MethodGet, "/inventory", handler)
                g.All("/health", handler)
            }
            """,
        )
        self.write(
            "http.go",
            """
            package api
            import protocol "net/http"
            func setupMux() {
                mux := protocol.NewServeMux()
                mux.HandleFunc("GET /api/mux/{id}", handler)
                mux.Handle("POST example.test/api/mux", handler)
                protocol.HandleFunc("/api/health", handler)
            }
            """,
        )
        self.write(
            "client.js",
            """
            fetch('/api/orders/7', { method: 'PATCH' });
            fetch('/api/echo/orders/7', { method: 'POST' });
            fetch('/api/fiber/orders/7', { method: 'DELETE' });
            fetch('/api/fiber/inventory');
            fetch('/api/mux/7');
            fetch('/api/mux', { method: 'POST' });
            fetch('/api/health', { method: 'PUT' });
            """,
        )
        self.write(".env.example", "ORDERS_TOKEN=\nSTALE_TOKEN=\n")
        self.write(
            ".codemap.toml",
            """
            [[services]]
            name = "orders"
            route_files = ["gin.go"]
            web_files = ["client.js"]
            """,
        )

        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual(check["unmapped_fetches"], [])
        self.assertEqual(check["method_mismatches"], [])
        self.assertEqual(check["cross_port_fetches"], [])
        self.assertEqual(check["undeclared_env_reads"], ["MISSING_FLAG"])
        self.assertEqual(check["unused_env_example"], ["STALE_TOKEN"])
        routes = engine.find("/api/orders/:id", exact=True)["routes"]
        self.assertEqual({(route["method"], route["service"]) for route in routes}, {("GET", "orders"), ("PATCH", "orders")})
        result = engine.find("ORDERS_TOKEN", exact=True)
        self.assertEqual(result["env"]["ORDERS_TOKEN"]["reads"], [{"file": "gin.go", "line": 14}])
        self.assertFalse(engine.find("/api/decoy", exact=True).get("routes"))

    def test_env_helper_resolves_literal_keys_within_its_package(self) -> None:
        self.write("config/env.go", '''
            package config
            import system "os"
            func readInt(fallback int, key string) int {
                if _, ok := system.LookupEnv(key); ok { return 0 }
                return fallback
            }
        ''')
        self.write("config/load.go", 'package config\nvar limit = readInt(10, "JOB_LIMIT")\n')
        self.write("config/load_test.go", 'package config_test\nvar limit = readInt(10, "EXTERNAL_TEST")\n')
        self.write("other/env.go", 'package other\nvar limit = readInt(10, "OTHER_PACKAGE")\n')
        self.write(".env.example", "JOB_LIMIT=\nEXTERNAL_TEST=\nOTHER_PACKAGE=\n")
        engine = CodeMapEngine(self.root)
        report = engine.check()
        self.assertEqual(report["unused_env_example"], ["EXTERNAL_TEST", "OTHER_PACKAGE"])
        self.assertEqual(report["undeclared_env_reads"], [])
        self.assertEqual(engine.find("JOB_LIMIT", exact=True)["env"]["JOB_LIMIT"]["reads"],
                         [{"file": "config/load.go", "line": 2}])

    def test_go_module_routes_follow_imported_factories_and_router_arguments(self) -> None:
        self.write("go.mod", "module example.test/catalog\n")
        self.write(
            "cmd/site/main.go",
            """
            package main
            import (
                "example.test/catalog/router"
                endpoints "example.test/catalog/handlers"
                "github.com/go-chi/chi/v5"
            )
            func main() {
                web := routing.New()
                web.GET("/api/health", health)
                second := web.Group("/api/second")
                endpoints.Register("catalog", web.Group("/api/first"))
                h := endpoints.NewCatalog()
                h.Mount(second)
                r := chi.NewRouter()
                r.Mount("/api/a", endpoints.New())
                r.Mount("/api/b", endpoints.NewCatalog().Router())
            }
            """,
        )
        self.write(
            "router/router.go",
            """
            package routing
            import "github.com/labstack/echo/v4"
            func New() *echo.Echo {
                e := echo.New()
                return e
            }
            """,
        )
        self.write(
            "handlers/mount.go",
            """
            package handlers
            import (
                "github.com/go-chi/chi/v5"
                "github.com/labstack/echo/v4"
                "net/http"
            )
            type Catalog struct{}
            func NewCatalog() *Catalog { return &Catalog{} }
            func New() http.Handler {
                c := NewCatalog()
                return c.Router()
            }
            func (c *Catalog) Router() chi.Router {
                r := chi.NewRouter()
                r.Get("/items/{id}", list)
                return r
            }
            func Register(name string, group *echo.Group) {
                group.GET("/items", list)
            }
            func (c *Catalog) Mount(group *echo.Group) {
                group.POST("/items", create)
            }
            """,
        )
        self.write(
            "client.js",
            """
            fetch('/api/health');
            fetch('/api/first/items');
            fetch('/api/second/items', { method: 'POST' });
            fetch('/api/a/items/7');
            fetch('/api/b/items/7');
            """,
        )

        engine = CodeMapEngine(self.root)
        result = engine.check()
        self.assertEqual(result["unmapped_fetches"], [])
        self.assertEqual(result["method_mismatches"], [])
        self.assertFalse(engine.find("/items", exact=True).get("routes"))
        for prefix, method in (("first", "GET"), ("second", "POST")):
            route, = engine.find(f"/api/{prefix}/items", exact=True)["routes"]
            self.assertEqual((route["method"], route["file"]), (method, "handlers/mount.go"))
        for prefix in ("a", "b"):
            route, = engine.find(f"/api/{prefix}/items/{{id}}", exact=True)["routes"]
            self.assertEqual((route["method"], route["file"]), ("GET", "handlers/mount.go"))

    def test_chi_nested_routes_mounts_and_htmx_go_templates(self) -> None:
        self.write(
            "web/router.go",
            """
            package web
            import (
                "github.com/go-chi/chi/v5"
                "net/http"
            )
            func makeRouter() chi.Router {
                r := chi.NewRouter()
                r.Route("/api", func(api chi.Router) {
                    api.Route("/orders", func(r chi.Router) {
                        const stuff = `}} r.Get("/api/fake", f) //`
                        r.With(trace).With(auth).Get("/{id:[0-9]+}", handler)
                        r.Method(http.MethodPost, "/", handler)
                        r.Patch("/{id}", handler)
                        r.Put("/{id}", handler)
                        /* } bogus closing brace */
                    })
                    api.Mount("/admin", adminRouter())
                })
                r.Get("/api/health", handler)
                return r
            }
            """,
        )
        self.write(
            "web/admin.go",
            """
            package web
            import "github.com/go-chi/chi/v5"
            func adminRouter() chi.Router {
                router := chi.NewRouter()
                router.Delete("/orders/{id}", handler)
                return router
            }
            """,
        )
        self.write(
            "views/orders.gohtml",
            """
            {{ template "orderCard" . }}
            {{- block "ordersBody" . }}{{ end }}
            {{/* {{ template "ignoreInclude" . }} */}}
            <section id="order-list">
              <button
                hx-get="/api/orders/{{ .ID }}"
                hx-target="#order-list">Fetch</button>
              <button hx-post="/api/orders/" hx-target="closest tr">Create</button>
              <button hx-patch="/api/orders/{{.ID}}" hx-target="next .row">Update</button>
              <button data-hx-put="/api/orders/2" hx-target="#order-list .child">Replace</button>
              <button hx-delete="/api/admin/orders/7" hx-target="#missing-panel">Delete</button>
              <button hx-post="/api/health" hx-target="this">Mismatch</button>
              <button hx-get="/api/absent" hx-target="find .result">Missing</button><script>fetch('/api/health')</script>
              <button title="hx-get='/api/ignored'">Ignore text</button>
              <!-- <button hx-get="/api/commented">Ignore comments</button> -->
            </section>
            """,
        )
        self.write("views/card.tmpl", '<section id="card-body"><div hx-get="/api/health"></div></section>\n')
        self.write("views/card.templ", 'templ Card() { <div hx-get="/api/health"></div> }\n')
        self.write("scripts/client.js", "fetch('/api/orders/7');\n")
        self.write(
            "docs/usage.md",
            "Use `makeRouter` in `web/router.go`, `views/orders.gohtml`, `views/card.tmpl`, or `views/card.templ`. "
            "Visit `/api/orders/7` or `/api/admin/orders/7`. Missing `web/ghost.go`.\n",
        )

        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual([item["norm"] for item in check["unmapped_fetches"]], ["/api/absent"])
        self.assertEqual([item["via"] for item in check["unmapped_fetches"]], ["hx-get"])
        mismatch, = check["method_mismatches"]
        self.assertEqual((mismatch["method"], mismatch["allowed"]), ("POST", ["GET"]))
        self.assertEqual(set(check["missing_dom_ids"]), {"missing-panel"})
        self.assertFalse(engine.find("/api/fake", exact=True).get("routes"))
        self.assertFalse(engine.find("/orders/{id}", exact=True).get("routes"))

        calls = engine.find("/api/orders/{}", exact=True)["fetches"]
        self.assertIn(("GET", "hx-get", 6), [(call["method"], call["via"], call["line"]) for call in calls])
        self.assertEqual(engine.find("orderCard", exact=True)["includes"][0]["line"], 1)
        items = engine.outline("views/orders.gohtml")["items"]
        self.assertEqual([(item["kind"], item["name"]) for item in items[:2]], [("template", "orderCard"), ("block", "ordersBody")])
        self.assertFalse(engine.find("ignoreInclude", exact=True).get("includes"))
        missing = engine.check_docs()["missing"]
        self.assertEqual([(item["kind"], item["missing"]) for item in missing], [("path", "web/ghost.go")])

    def test_templ_sprintf_htmx_without_api_prefix(self) -> None:
        self.write(
            "views/credits.templ",
            """
            package views
            templ Credits() {
              <div id="credit-row">
                <button hx-delete={ fmt.Sprintf("/ledger/credit/%d", row.Number) }
                        hx-target="#credit-row">Delete</button>
                <button hx-get={ makeURL("/api/not-static") }>Skip</button>
                <button hx-get="//external.example/api/credits">External</button>
              </div>
            }
            """,
        )
        self.write(
            "main.go",
            """
            package main
            import "github.com/gin-gonic/gin"
            func main() {
                router := gin.Default()
                router.DELETE("/ledger/credit/:id", erase)
            }
            """,
        )
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual(check["unmapped_fetches"], [])
        self.assertEqual(check["method_mismatches"], [])
        result = engine.find("/ledger/credit/{}", exact=True)
        self.assertEqual([(c["method"], c["via"]) for c in result["fetches"]], [("DELETE", "hx-delete")])
        self.assertIn("Credits", [item["name"] for item in engine.outline("views/credits.templ")["items"]])
