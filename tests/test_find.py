"""Tests for --find across Python AST, JS, HTML, SQL, Env, Tests, and fallback layers."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from code_map.formatters.text import format_find
from tests.helpers import FakeRepoTestCase


class FindTests(FakeRepoTestCase):
    def test_find_column_in_sql_migration_and_kotlin_entity(self) -> None:
        self.write("db/migrations/V001.sql", "ALTER TABLE items ADD archived_on date;\n")
        self.write("src/main/kotlin/Item.kt", '''
            data class Item(
                @Column(name = "archived_on") val archivedOn: String
            )
        ''')
        result = CodeMapEngine(self.root).find("archived_on", exact=True)
        self.assertEqual([(hit["file"], hit["line"]) for hit in result["other"]], [("db/migrations/V001.sql", 1)])
        self.assertIn("src/main/kotlin/Item.kt", {hit["file"] for hit in result["text"]})

    def test_jvm_find_qualified_calls_without_widening_to_other_receivers(self) -> None:
        self.write("src/main/kotlin/ItemService.kt", '''
            class ItemService(private val itemClient: ItemClient) {
                fun process() {
                    otherClient.loadItem()
                    oldItemClient.loadItem()
                    itemClient.loadItemLater()
                    println("itemClient.loadItem()")
                    // itemClient.loadItem()
                    itemClient.loadItem(
                        request
                    )
                }
            }
        ''')
        self.write("src/test/kotlin/ItemServiceTest.kt", '''
            class ItemServiceTest {
                fun verifyLoad() {
                    verify {
                        itemClient
                            ?.loadItem(request)
                    }
                }
            }
        ''')
        self.write("src/main/java/LegacyItemService.java", '''
            class LegacyItemService {
                void process() { otherClient.loadItem(); }
            }
        ''')
        engine = CodeMapEngine(self.root)
        query = "itemClient.loadItem"
        result = engine.find(query)
        self.assertNotIn("note", result)
        self.assertEqual(result["tests"], [])
        calls = result["java"]["calls"]
        self.assertEqual(
            [(call["file"], call["line"], call["receiver"]) for call in calls],
            [
                ("src/main/kotlin/ItemService.kt", 8, "itemClient"),
                ("src/test/kotlin/ItemServiceTest.kt", 5, "itemClient"),
            ],
        )
        self.assertEqual(calls[0]["receiver_type"], "ItemClient")
        self.assertEqual(engine.find(query.upper(), exact=True)["java"]["calls"], calls)
        self.assertEqual(engine.find(query.upper(), case_sensitive=True)["java"]["calls"], [])
        limited = engine.find(query, limit=1)
        self.assertEqual(limited["java"]["calls"], calls[:1])
        self.assertEqual(limited["truncated"]["java_calls"], 1)

    def test_find_links_service_method_to_requests_inside_it(self) -> None:
        self.write("src/http.ts", """
            import axios from 'axios';
            export const jobs = axios.create({baseURL: '/api'});
        """)
        self.write("src/services/jobs.ts", """
            import { jobs } from '../http';
            export const Jobs = {
              loadJobs: async () => {
                const example = '/api/example';
                await jobs.get('jobs');
                await jobs.get('stats');
              },
              loadJobsLater: async () => {
                await jobs.get('later');
              },
            };
        """)
        self.write("src/page.tsx", """
            import { Jobs } from './services/jobs';
            Jobs.loadJobs();
        """)
        engine = CodeMapEngine(self.root)
        result = engine.find("loadJobs", limit=0, exact=True)
        self.assertEqual(
            [(f["method"], f["raw"], f["file"], f["fn"]) for f in result["fetches"]],
            [
                ("GET", "/api/jobs", "src/services/jobs.ts", "loadJobs"),
                ("GET", "/api/stats", "src/services/jobs.ts", "loadJobs"),
            ],
        )
        self.assertEqual([call["file"] for call in result["js"]["calls"]], ["src/page.tsx"])
        self.assertEqual(engine.find("load")["fetches"], [])
        self.assertEqual(engine.find("LOADJOBS", exact=True, case_sensitive=True)["fetches"], [])
        limited = engine.find("loadJobs", limit=1)
        self.assertEqual([f["raw"] for f in limited["fetches"]], ["/api/jobs"])
        self.assertEqual(limited["truncated"]["fetches"], 1)
        self.assertEqual(
            engine.find("/api/jobs", exact=True)["fetches"],
            [{**result["fetches"][0], "route_trace": {"status": "no_match", "candidates": []}}],
        )

    def test_python_ast_js_props_sql_and_unclassified(self) -> None:
        self.write(
            "app/orders.py",
            '''
            """Docstring mentions order_origin_z."""
            ORDER_LIMIT = 10
            SYMBOLS = ("ORDER_ORIGIN_Z_A", "x")

            class OrderEngine:
                def save(self, order_origin_z=None):
                    # comment about order_origin_z
                    self.last_status = "ok"
                    emit(order_origin_z=order_origin_z)

            def read(row):
                if "order_origin_z" in row:
                    return row.get("order_origin_z")
                return getattr(row, "last_status", "")

            QUERY = """
                SELECT id, closed_at
                FROM orders
                WHERE status = 'open'
            """
            FRAG = " AND order_origin_z LIKE ?"
            ''',
        )
        self.write(
            "static/orders.js",
            """
            const cfg = { order_origin_z: 1 };
            export function showOrder(o) {
              const t = o.closed_at || o?.closed_at;
              return fetch('/api/orders');
            }
            """,
        )
        self.write("templates/orders.html", "<h3>รายการออเดอร์</h3>\n{% include 'part/order_origin_z.html' %}\n")
        self.write("tests/test_orders.py", "def test_origin():\n    assert 'order_origin_z'\n")

        engine = CodeMapEngine(self.root)
        res = engine.find("order_origin_z")
        py = res["python"]
        self.assertEqual({d["line"] for d in py["dict_keys"]}, {12, 13})
        self.assertIn(("order_origin_z", "param", 6), {(a["name"], a["kind"], a["line"]) for a in py["args"]})
        self.assertIn(("order_origin_z", "kw", 9), {(a["name"], a["kind"], a["line"]) for a in py["args"]})
        self.assertEqual({s["line"] for s in py["strings"]}, {3})
        self.assertEqual([r["line"] for r in py["sql_refs"]], [21])
        self.assertEqual([(k["name"], k["line"]) for k in res["js"]["obj_keys"]], [("order_origin_z", 1)])
        self.assertEqual([i["file"] for i in res["includes"]], ["templates/orders.html"])
        self.assertEqual(res["tests"][0]["file"], "tests/test_orders.py")
        unc = {(u["file"], u["line"]) for u in res["unclassified"]}
        self.assertEqual(unc, {("app/orders.py", 1), ("app/orders.py", 7)})

        # SQL & JS property
        col = engine.find("closed_at")
        self.assertEqual([(p["name"], p["line"]) for p in col["js"]["props"]], [("closed_at", 3)])
        self.assertEqual([r["line"] for r in col["python"]["sql_refs"]], [17])

        # Unicode free-text fallback
        th = engine.find("รายการออเดอร์")
        self.assertEqual([(t["file"], t["line"]) for t in th["text"]], [("templates/orders.html", 1)])

    def test_dotted_fallback_min_len_and_caps(self) -> None:
        lines = "".join(f"state['risk']['streak_item_{i}'] = {i}\n" for i in range(50))
        self.write("state.py", lines)
        engine = CodeMapEngine(self.root)

        short = engine.find("ab")
        self.assertIn("error", short)

        dotted = engine.find("risk.streak_item")
        self.assertIn("note", dotted)
        self.assertTrue(dotted["python"]["dict_keys"])

        capped = engine.find("streak_item", limit=40)
        self.assertEqual(len(capped["python"]["dict_keys"]), 40)
        self.assertEqual(capped["truncated"]["py_dict_keys"], 10)
        self.assertIn("# truncated: py_dict_keys +10", format_find(capped))

        full = engine.find("streak_item", limit=0)
        self.assertEqual(len(full["python"]["dict_keys"]), 50)

    def test_exact_flag_and_exact_match_ranking(self) -> None:
        self.write(
            "a_partial.py",
            """
            def on_message_received(payload):
                return extract_session_messages_content(payload)
            """,
        )
        self.write(
            "z_exact.py",
            """
            # note: on_message and on_message_received
            def on_message(msg):
                return msg

            def dispatch(msg):
                return on_message(msg)
            """,
        )
        self.write(
            "static/chat.js",
            """
            function on_message_received(e) { return e; }
            function on_message(e) { return e; }
            """,
        )
        self.write(
            "tests/test_chat.py",
            """
            def test_partial():
                assert on_message_received("hi")
            """,
        )
        self.write(
            "tests/test_z_exact.py",
            """
            def test_exact():
                assert on_message("hi")
            """,
        )

        engine = CodeMapEngine(self.root)

        # Default (substring) ranks exact matches ahead of partial matches
        ranked = engine.find("on_message")
        py_defs = [d["name"] for d in ranked["python"]["definitions"]]
        self.assertEqual(py_defs, ["on_message", "on_message_received"])
        js_defs = [d["name"] for d in ranked["js"]["definitions"]]
        self.assertEqual(js_defs, ["on_message", "on_message_received"])

        # --exact returns only whole-word/exact symbol matches
        exact_res = engine.find("on_message", exact=True)
        self.assertEqual([d["name"] for d in exact_res["python"]["definitions"]], ["on_message"])
        self.assertEqual([c["name"] for c in exact_res["python"]["calls"]], ["on_message"])
        self.assertEqual([d["name"] for d in exact_res["js"]["definitions"]], ["on_message"])
        self.assertEqual([t["file"] for t in exact_res["tests"]], ["tests/test_z_exact.py"])
        self.assertEqual([(u["file"], u["line"]) for u in exact_res["unclassified"]], [("z_exact.py", 1)])

    def test_find_case_sensitive_flag_and_exact_case_ranking(self) -> None:
        self.write(
            "a_lower.py",
            """
            # lowercase port comment
            def port():
                return 8080
            """,
        )
        self.write(
            "z_upper.py",
            """
            import os
            PORT = int(os.environ.get("PORT", "3000"))
            """,
        )
        self.write(
            "web/client.js",
            """
            const endpoint = { port: 3000 };
            function port() { return 1; }
            function PORT() { return endpoint.port; }
            """,
        )
        self.write(".env.example", "PORT=3000\n")

        engine = CodeMapEngine(self.root)

        # Default (case-insensitive) ranks exact-case PORT ahead of lowercase port
        insensitive = engine.find("PORT", exact=True)
        py_defs = [d["name"] for d in insensitive["python"]["definitions"]]
        self.assertEqual(py_defs, ["PORT", "port"])

        # case_sensitive=True + exact=True filters out lowercase port/endpoint.port
        sensitive = engine.find("PORT", exact=True, case_sensitive=True)
        self.assertEqual([d["name"] for d in sensitive["python"]["definitions"]], ["PORT"])
        self.assertEqual([d["name"] for d in sensitive["js"]["definitions"]], ["PORT"])
        self.assertEqual(sensitive["js"]["props"], [])
        self.assertEqual(sensitive["js"]["obj_keys"], [])
        self.assertEqual(sensitive["unclassified"], [])
        self.assertIn("PORT", sensitive["env"])

    def test_truncated_hits_not_in_unclassified_class_methods_dedup_and_grouped_text(self) -> None:
        calls = "\n".join(f"                helper_item({i})" for i in range(10))
        self.write(
            "service.py",
            f"""
            import os
            # os.environ.get("IGNORED_COMMENT_ENV")
            class ItemWorker:
                def helper_item(self, x):
                    return x

            def run_many():
{calls}
                helper_item(helper_item(99))
            """,
        )
        self.write("Foo.java", "class Foo {\n    void run_many() {}\n    void callIt() { run_many(); run_many(); }\n}\n")
        self.write("notes.md", "\n".join(f"helper_item mention {i}" for i in range(5)))

        engine = CodeMapEngine(self.root)

        # Truncated calls must NOT leak into unclassified
        limited = engine.find("helper_item", limit=3)
        self.assertEqual(len(limited["python"]["calls"]), 3)
        self.assertGreater(limited["truncated"].get("py_calls", 0), 0)
        self.assertEqual(limited["unclassified"], [])

        # Python Class.method defs, deduped calls on same line, and grouped [py_calls] + [other] collapsing
        full = engine.find("helper_item", limit=0)
        self.assertEqual([d["name"] for d in full["python"]["definitions"]], ["ItemWorker.helper_item"])
        same_line_calls = [c for c in full["python"]["calls"] if c["line"] == 18]
        self.assertEqual(len(same_line_calls), 1)
        rendered = format_find(full, limit=0)
        self.assertIn("helper_item(): service.py:", rendered)
        self.assertIn("notes.md: (+3 more hits)", rendered)

        # find_many shares cache/facts and skips commented env read
        many = engine.find_many(["helper_item", "IGNORED_COMMENT_ENV", "run_many"], exact=True)
        self.assertEqual(len(many), 3)
        self.assertEqual(many[1]["env"], {})
        java_rendered = format_find(many[2])
        self.assertIn("[java_calls]\n  Foo.java\n    3: Foo.callIt -> run_many()", java_rendered)

    def test_typescript_find_symbols_obj_keys_and_single_line_arrow_calls(self) -> None:
        self.write(
            "src/types.ts",
            """
            export interface WidgetState {
              widgetPayload: string;
            }
            export type WidgetConfig = {
              widgetPayload: number;
            };
            export function formatWidget(x: string) {
              return x;
            }
            export const runWidget = (s: string) => formatWidget(s);
            // formatWidget("commented out")
            """,
        )
        engine = CodeMapEngine(self.root)

        iface_res = engine.find("WidgetState", exact=True)
        self.assertEqual([d["name"] for d in iface_res["js"]["definitions"]], ["WidgetState"])

        type_res = engine.find("WidgetConfig", exact=True)
        self.assertEqual([d["name"] for d in type_res["js"]["definitions"]], ["WidgetConfig"])

        key_res = engine.find("widgetPayload", exact=True)
        self.assertEqual([k["line"] for k in key_res["js"]["obj_keys"]], [2, 5])

        fn_res = engine.find("formatWidget", exact=True)
        self.assertEqual([d["name"] for d in fn_res["js"]["definitions"]], ["formatWidget"])
        self.assertEqual([(c["file"], c["line"]) for c in fn_res["js"]["calls"]], [("src/types.ts", 10)])

    def test_find_resolves_js_enclosing_fn_lazily_without_scanning_unrelated_js(self) -> None:
        self.write("app.py", "def py_only_target():\n    return 1\n")
        js_fp = self.write(
            "static/dashboard.js",
            """
            export function refreshPanel() {
              return fetch('/api/panel');
            }
            """,
        )
        engine = CodeMapEngine(self.root)

        py_res = engine.find("py_only_target", exact=True)
        self.assertEqual([d["name"] for d in py_res["python"]["definitions"]], ["py_only_target"])
        self.assertIsNone(engine.cache.get_js_spans(str(js_fp)))

        route_res = engine.find("/api/panel", exact=True)
        self.assertEqual(route_res["fetches"][0]["fn"], "refreshPanel")
        self.assertIsNotNone(engine.cache.get_js_spans(str(js_fp)))

        fn_res = engine.find("refreshPanel", exact=True)
        self.assertEqual(fn_res["fetches"][0]["raw"], "/api/panel")

    def test_find_with_non_text_kinds_skips_other_and_test_reads(self) -> None:
        self.write("app.py", "def target_sym():\n    return 1\n")
        test_fp = self.write("tests/test_app.py", "def test_target():\n    assert target_sym() == 1\n")
        note_fp = self.write("docs/notes.md", "Mentions `target_sym`.\n")
        engine = CodeMapEngine(self.root)

        res = engine.find("target_sym", kinds=("definition",))
        self.assertEqual([d["name"] for d in res["python"]["definitions"]], ["target_sym"])
        self.assertEqual(res["tests"], [])
        self.assertEqual(res["other"], [])
        self.assertNotIn(str(test_fp), engine.cache._text)
        self.assertNotIn(str(note_fp), engine.cache._text)

    def test_find_prefilters_html_env_shell_while_preserving_dom_and_settings(self) -> None:
        self.write(".codemap.toml", '[settings]\nsources = ["settings.py:DEFAULTS"]\n')
        self.write("settings.py", 'DEFAULTS = {"grid_limit": 5}\n')
        self.write("app.py", "def py_worker():\n    return 1\n")
        self.write("templates/panel.html", '<button id="btn-run" onclick="runPanel()">Go</button>\n')
        unrelated_html = self.write("templates/other.html", "<div>empty</div>\n")
        self.write(".env.example", "GRID_TOKEN=\n")
        self.write("run.sh", "echo $GRID_TOKEN\n")
        engine = CodeMapEngine(self.root)

        py_res = engine.find("py_worker", exact=True)
        self.assertEqual([d["name"] for d in py_res["python"]["definitions"]], ["py_worker"])
        # Prefilter read text of other.html once, but never splitlines/parsed HTML facts for it
        self.assertNotIn(str(unrelated_html), engine.cache._lines)

        dom_res = engine.find("#btn-run", exact=True)
        self.assertIn("btn-run", dom_res["dom_ids"])
        self.assertEqual(engine.find("runPanel", exact=True)["onclicks"]["runPanel"][0]["file"], "templates/panel.html")
        self.assertIn("GRID_TOKEN", engine.find("GRID_TOKEN", exact=True)["env"])
        self.assertIn("grid_limit", engine.find("grid_limit", exact=True)["settings_decl"])

    def test_find_skips_vendor_and_minified_js_files(self) -> None:
        self.write("static/app.js", "function renderWidget() { return 1; }\n")
        self.write("static/vendor/lib.js", "function renderWidget() { return 2; }\n")
        self.write("static/app.min.js", "function renderWidget() { return 3; }\n")
        engine = CodeMapEngine(self.root)

        res = engine.find("renderWidget", exact=True)
        def_files = {d["file"] for d in res["js"]["definitions"]}
        self.assertEqual(def_files, {"static/app.js"})
        self.assertEqual(res["text"], [])
        self.assertEqual(res["unclassified"], [])

    def test_typescript_class_method_defs_callers_outline_and_trace(self) -> None:
        self.write(
            "src/lib/taskService.ts",
            """
            export function helperFilter(items: string[]): string[] {
              return items;
            }
            export class TaskService {
              public async listItemsWithMeta(includeArchived = false): Promise<string[]> {
                return helperFilter(includeArchived ? ["a"] : []);
              }
            }
            """,
        )
        self.write(
            "src/app/api/items/route.ts",
            """
            const taskService = new TaskService();
            export async function GET() {
              return taskService.listItemsWithMeta(true);
            }
            """,
        )
        engine = CodeMapEngine(self.root)

        outline_names = {it["name"]: it["kind"] for it in engine.outline("src/lib/taskService.ts")["items"]}
        self.assertEqual(outline_names["listItemsWithMeta"], "method")

        defs = engine.find("listItemsWithMeta", exact=True, kinds=("definition",))
        self.assertEqual([(d["name"], d["line"]) for d in defs["js"]["definitions"]], [("listItemsWithMeta", 5)])

        callers = engine.find("listItemsWithMeta", exact=True, kinds=("caller",))
        self.assertEqual(
            [(c["file"], c["line"]) for c in callers["js"]["calls"]],
            [("src/app/api/items/route.ts", 3)],
        )

        traced = engine.trace("/api/items", to="helperFilter", max_depth=4)
        self.assertTrue(traced["found"])
        self.assertEqual([edge["to"] for edge in traced["path"]], ["GET", "listItemsWithMeta", "helperFilter"])

    def test_find_includes_css_id_selectors_and_class_text(self) -> None:
        self.write("index.html", '<div id="panel-id" class="shot-dock"></div>\n')
        self.write(
            "src/style.css",
            """
            #panel-id { color: #abcdef; }
            @media (min-width: 600px) {
              #panel-id { padding: 4px; }
            }
            #unused-id { display: none; }
            .shot-dock { position: relative; }
            a[href="#panel-id"] { color: #fff; }
            """,
        )
        self.write("src/style.min.css", ".shot-dock{display:block}\n")
        engine = CodeMapEngine(self.root)

        check_res = engine.check()
        self.assertEqual(check_res["missing_dom_ids"], {})

        for query in ("#panel-id", "panel-id"):
            with self.subTest(query=query):
                res = engine.find(query, exact=True)
                self.assertEqual(
                    [(loc["file"], loc["line"]) for loc in res["dom_ids"]["panel-id"]],
                    [("index.html", 1), ("src/style.css", 1), ("src/style.css", 3)],
                )
                self.assertFalse(any(u["file"] == "src/style.css" and u["line"] in (1, 3) for u in res["unclassified"]))

        hex_res = engine.find("#abcdef", exact=True)
        self.assertEqual(hex_res["dom_ids"], {})

        class_res = engine.find("shot-dock")
        class_files = {hit["file"] for hit in class_res["text"]}
        self.assertEqual(class_files, {"index.html", "src/style.css"})
        class_text_res = engine.find("shot-dock", kinds=("text",))
        self.assertEqual({hit["file"] for hit in class_text_res["text"]}, {"index.html", "src/style.css"})

    def test_find_json_and_path_scoping_without_clobbering_cache(self) -> None:
        self.write("index.html", "<h1>Pine Hollow</h1>\n")
        self.write("src/levels.json", '{"name": "Pine Hollow"}\n')
        self.write("src/a.ts", "export const title = 'Pine Hollow';\n")
        self.write("src2/other.ts", "export const other = 'Pine Hollow';\n")
        self.write("plan.md", "Notes about Pine Hollow\n")
        self.write("package-lock.json", '{"name": "Pine Hollow"}\n')
        cache_dir = self.root / ".cache"

        engine = CodeMapEngine(self.root, parse_cache=cache_dir)
        all_hits = engine.find("Pine Hollow", kinds=("text",))
        self.assertEqual(
            {hit["file"] for hit in all_hits["other"]},
            {"plan.md", "src/levels.json"},
        )

        # Path boundary: "src" must exclude "src2/" and "plan.md"
        src_hits = engine.find("Pine Hollow", paths=["src"])
        self.assertEqual({hit["file"] for hit in src_hits["other"]}, {"src/levels.json"})
        self.assertEqual({hit["file"] for hit in src_hits["text"]}, {"src/a.ts"})

        # Leading ./, trailing /, and absolute path inside root
        multi_hits = engine.find(
            "Pine Hollow",
            paths=["./src/a.ts", str(self.root / "index.html"), "src/missing/"],
        )
        self.assertEqual({hit["file"] for hit in multi_hits["text"]}, {"index.html", "src/a.ts"})
        self.assertEqual(multi_hits["other"], [])

        # Confirm scoped find did not overwrite full-repo facts cache entry
        full_again = engine.find("Pine Hollow", kinds=("text",))
        self.assertEqual(
            {hit["file"] for hit in full_again["other"]},
            {"plan.md", "src/levels.json"},
        )
        # No facts cache file should have been written for scoped query
        self.assertEqual(list(cache_dir.glob("facts-*.json")), [])

    def test_find_includes_inline_style_id_selectors(self) -> None:
        self.write(
            "index.html",
            """
            <style>
              #rageBar { height: 12px; color: #ffb02e; }
              #unused-style { display: none; }
            </style>
            <!-- <style>#ghostBar { color: red; }</style> -->
            <div id="rageBar"></div>
            """,
        )
        self.write(
            "Widget.vue",
            """
            <template><div id="rageBar"></div></template>
            <style scoped>
              #rageBar { margin: 0; }
            </style>
            """,
        )
        engine = CodeMapEngine(self.root)
        self.assertEqual(engine.check()["missing_dom_ids"], {})

        for query in ("#rageBar", "rageBar"):
            with self.subTest(query=query):
                res = engine.find(query, exact=True)
                self.assertEqual(
                    [(loc["file"], loc["line"]) for loc in res["dom_ids"]["rageBar"]],
                    [("Widget.vue", 1), ("index.html", 6), ("Widget.vue", 3), ("index.html", 2)],
                )
                self.assertEqual(res["unclassified"], [])

        self.assertEqual(engine.find("#ffb02e", exact=True)["dom_ids"], {})
        self.assertEqual(engine.find("#ghostBar", exact=True)["dom_ids"], {})

    def test_find_path_normpath_and_crlf_inline_style(self) -> None:
        self.write("src/a.ts", "export const marker = 'Pine Hollow';\n")
        self.write("src/b.ts", "export const other = 'Pine Hollow';\n")
        crlf_path = self.root / "crlf.html"
        crlf_path.write_bytes(
            b"<html>\r\n<style>\r\n#crlfBox { color: #fff; }\r\n</style>\r\n<div id=\"crlfBox\"></div>\r\n</html>\r\n"
        )
        engine = CodeMapEngine(self.root)

        for scoped_path in ("src//a.ts", "src/sub/../a.ts"):
            with self.subTest(path=scoped_path):
                res = engine.find("Pine Hollow", paths=[scoped_path])
                self.assertEqual({h["file"] for h in res["text"]}, {"src/a.ts"})

        crlf_res = engine.find("#crlfBox", exact=True)
        self.assertEqual(
            sorted((loc["file"], loc["line"]) for loc in crlf_res["dom_ids"]["crlfBox"]),
            [("crlf.html", 3), ("crlf.html", 5)],
        )
        self.assertEqual(crlf_res["unclassified"], [])
