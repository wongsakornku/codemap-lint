"""Tests for Next.js (TS/React) App Router routes, .tsx/.ts --outline, and process.env checks."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class NextJSIntegrationTests(FakeRepoTestCase):
    def test_rewrite_config_literals_are_not_requests(self) -> None:
        self.write("next.config.ts", """
            const origin = process.env.API_ORIGIN;
            export default {
              async rewrites() {
                return [{source: '/api/v1/:path*', destination: `${origin}/api/v1/:path*`}];
              },
            };
        """)
        self.write("client.ts", "fetch('/api/v1/orders');\nfetch('/api/other');\n")
        report = CodeMapEngine(self.root).check()
        self.assertEqual([item["raw"] for item in report["proxied_fetches"]], ["/api/v1/orders"])
        self.assertEqual([item["raw"] for item in report["unmapped_fetches"]], ["/api/other"])
        self.assertEqual(report["unresolved_api_origins"], [])

    def test_route_exports_ignore_comments_and_handle_multiline_aliases(self) -> None:
        self.write("app/api/orders/route.ts", """
            /*
            export function DELETE() {}
            */
            function list() {}
            export {
                list as GET,
            };
        """)
        self.write("pages/api/orders/[id].ts", """
            function handler(req, res) {
                if (req.method === 'POST') return res.status(200).end();
            }
            export { handler as default };
        """)
        self.write("client.js", """
            fetch('/api/orders');
            fetch('/api/orders', {method: 'DELETE'});
            fetch('/api/orders/42', {method: 'POST'});
        """)
        engine = CodeMapEngine(self.root)
        self.assertEqual([route["method"] for route in engine.find("/api/orders", exact=True)["routes"]], ["GET"])
        report = engine.check()
        self.assertEqual(report["unmapped_fetches"], [])
        self.assertEqual([(call["method"], call["allowed"]) for call in report["method_mismatches"]], [
            ("DELETE", ["GET"]),
        ])

    def test_app_router_routes_fetches_and_process_env(self) -> None:
        self.write(
            "app/api/orders/route.ts",
            """
            import { NextResponse } from 'next/server';

            const API_VERSION = 1;

            export async function GET() {
              const apiKey = process.env.SAMPLE_API_KEY;
              return NextResponse.json({ version: API_VERSION, ok: Boolean(apiKey) });
            }

            export const POST = async (req: Request) => {
              const pub = process.env["PUBLIC_URL"];
              return NextResponse.json({ pub });
            };
            """,
        )
        self.write(
            "src/app/api/(admin)/orders/[id]/route.ts",
            """
            export async function GET(_req: Request) {
              return Response.json({});
            }

            export async function DELETE(_req: Request) {
              const { DB_URL } = process.env;
              return Response.json({ db: Boolean(DB_URL) });
            }
            """,
        )
        self.write(
            "src/components/OrdersPanel.tsx",
            """
            export interface OrderItem {
              id: string;
              total: number;
            }

            export type OrderStatus = "open" | "closed";

            export function useOrders() {
              return [];
            }

            export const OrderCard = ({ id }: { id: string }) => (
              <div data-id={id}>
                <span>{id}</span>
              </div>
            );

            export default function OrdersPanel() {
              const envMode = process.env.NODE_ENV;
              const missingEnv = process.env.UNDECLARED_SECRET;
              fetch('/api/orders');
              fetch(`/api/orders/${id}`, { method: 'DELETE' });
              fetch('/api/orders', { method: 'PUT' });
              fetch('/api/not-a-route');
              return null;
            }
            """,
        )
        self.write(
            "src/components/__tests__/OrdersPanel.test.tsx",
            """
            test('reads SAMPLE_API_KEY flow', () => {
              expect('SAMPLE_API_KEY').toBeTruthy();
            });
            """,
        )
        self.write(".env.example", "SAMPLE_API_KEY=\nPUBLIC_URL=\nDB_URL=\nSTALE_NEXT_VAR=1\n")

        engine = CodeMapEngine(self.root)

        # --outline on .tsx
        tsx_outline = engine.outline("src/components/OrdersPanel.tsx")
        by_name = {it["name"]: it for it in tsx_outline["items"]}
        self.assertEqual(by_name["OrderItem"]["kind"], "interface")
        self.assertEqual(by_name["OrderStatus"]["kind"], "type")
        self.assertEqual(by_name["useOrders"]["kind"], "hook")
        self.assertEqual(by_name["OrderCard"]["kind"], "component")
        self.assertGreater(int(by_name["OrderCard"]["lines"].split("-")[-1]), int(by_name["OrderCard"]["lines"].split("-")[0]))
        self.assertEqual(by_name["OrdersPanel"]["kind"], "component")

        # --outline on route.ts includes HTTP verb route badges
        route_outline = engine.outline("app/api/orders/route.ts")
        route_by_name = {it["name"]: it for it in route_outline["items"]}
        self.assertEqual(route_by_name["API_VERSION"]["kind"], "const")
        self.assertEqual(route_by_name["GET"]["route"], "GET /api/orders")
        self.assertEqual(route_by_name["POST"]["route"], "POST /api/orders")

        # --check across route.ts <-> .tsx fetch() <-> .env.example
        chk = engine.check()
        self.assertEqual([f["norm"] for f in chk["unmapped_fetches"]], ["/api/not-a-route"])
        self.assertEqual(len(chk["method_mismatches"]), 1)
        self.assertEqual(chk["method_mismatches"][0]["method"], "PUT")
        self.assertEqual(chk["method_mismatches"][0]["allowed"], ["GET", "POST"])
        self.assertEqual(chk["unused_env_example"], ["STALE_NEXT_VAR"])
        # NODE_ENV is a built-in runtime var and must not be flagged; UNDECLARED_SECRET is flagged
        self.assertEqual(chk["undeclared_env_reads"], ["UNDECLARED_SECRET"])

        # --find traces across TS route + .env.example + TS tests
        fnd = engine.find("SAMPLE_API_KEY", exact=True)
        self.assertTrue(fnd["env"]["SAMPLE_API_KEY"]["reads"])
        self.assertTrue(fnd["env"]["SAMPLE_API_KEY"]["example"])
        self.assertEqual([t["file"] for t in fnd["tests"]], ["src/components/__tests__/OrdersPanel.test.tsx"])

    def test_concat_fetch_window_fetch_comments_multiline_arrow_and_env(self) -> None:
        self.write(
            "app/api/orders/[id]/route.ts",
            """
            export async function GET() {
              return Response.json({});
            }
            """,
        )
        self.write(
            "src/components/MultiModal.tsx",
            """
            const {
              MULTILINE_KEY_A,
              MULTILINE_KEY_B = "default",
            } = process.env;

            export const MultiModal = (
              { id }: { id: string }
            ) => (
              <section>
                <span>{MULTILINE_KEY_A}:{MULTILINE_KEY_B}:{id}</span>
              </section>
            );

            export function loadOrder(id: string) {
              // fetch('/api/commented-out-single');
              /*
                fetch('/api/commented-out-block');
              */
              const innerCallback = () => id;
              window.fetch('/api/orders/' + innerCallback());
            }
            """,
        )
        self.write(".env.example", "MULTILINE_KEY_A=\nMULTILINE_KEY_B=\n")

        engine = CodeMapEngine(self.root)
        outline = engine.outline("src/components/MultiModal.tsx")
        by_name = {it["name"]: it for it in outline["items"]}
        self.assertEqual(by_name["MultiModal"]["kind"], "component")
        self.assertEqual(by_name["MultiModal"]["lines"], "6-12")
        self.assertNotIn("innerCallback", by_name)

        chk = engine.check()
        self.assertEqual(chk["unmapped_fetches"], [])
        self.assertEqual(chk["method_mismatches"], [])
        self.assertEqual(chk["unused_env_example"], [])
        self.assertEqual(chk["undeclared_env_reads"], [])

    def test_pages_router_and_shared_axios_clients(self) -> None:
        self.write("src/pages/api/jobs/[id].ts", """
            export default withAuth(roles, async (req, res) => {
              // req.method === "DELETE"
              if (req.method === "GET") return res.end();
            });
        """)
        self.write("pages/api/jobs/index.js", """
            export default function handler(req, res) {
              switch (req.method) {
                case 'POST': return res.end();
                case 'PUT': return res.end();
              }
            }
        """)
        self.write("src/http/index.ts", """
            import axios from 'axios';
            const config: AxiosRequestConfig = {baseURL: '/api/'};
            export const client = axios.create(config);
            export default axios.create({baseURL: '/api'});
        """)
        self.write("src/services/jobs.js", """
            import api, {client as jobs} from '../http';
            jobs.post('jobs');
            api.delete(`/jobs/${jobId}`);
            jobs.get('missing');
            api.get('/api/remote', {baseURL: host});
        """)
        engine = CodeMapEngine(self.root)
        result = engine.find("/api/jobs/[id]", exact=True)
        self.assertEqual([r["method"] for r in result["routes"]], ["GET"])
        self.assertEqual([f["method"] for f in result["fetches"]], ["DELETE"])
        concrete = engine.find("/api/jobs/42", exact=True)
        self.assertEqual(result["routes"][0]["match"], "literal")
        self.assertEqual(concrete["routes"], [{**result["routes"][0], "match": "template"}])
        self.assertEqual(concrete["fetches"], result["fetches"])
        check = engine.check()
        self.assertEqual(check["coverage"], {
            "route_paths": 2, "checked_requests": 3, "matched_paths": 2, "unresolved_origins": 1,
        })
        self.assertEqual([f["allowed"] for f in check["method_mismatches"]], [["GET"]])
        self.assertEqual([f["raw"] for f in check["unmapped_fetches"]], ["/api/missing"])
        self.assertEqual(engine.outline("src/pages/api/jobs/[id].ts")["items"][0]["lines"], "1-4")

    def test_next_dispatch_does_not_hide_broken_paths_or_docs(self) -> None:
        self.write("server.js", """
            const express = require('express');
            const app = require('next')({});
            const handle = app.getRequestHandler();
            const server = express();
            server.all('*', (req, res) => handle(req, res));
        """)
        self.write("pages/api/users/[id]/password.js", "export default function handler(req, res) {}")
        self.write("client.ts", "fetch(`/api/users/exports/${jobId}`);")
        self.write("docs/api.md", "`oldMethod` calls `/api/users/[uid]/old` or `/api/users/[uid]/password`")
        engine = CodeMapEngine(self.root)
        self.assertEqual([f["norm"] for f in engine.check()["unmapped_fetches"]], ["/api/users/exports/{}"])
        self.assertEqual([m["missing"] for m in engine.check_docs(["docs/api.md"])["missing"]],
                         ["oldMethod", "/api/users/[uid]/old"])

    def test_component_callbacks_and_object_methods(self) -> None:
        self.write("panel.tsx", """
            export function Panel() {
              const retry = useCallback(() => {
                service.load();
              }, []);
              const reset = () => {};
            }
            const service = {
              load: async(id: string) => {
                return id;
              },
            };
        """)
        engine = CodeMapEngine(self.root)
        items = {i["name"]: i["lines"] for i in engine.outline("panel.tsx")["items"]}
        self.assertEqual(items, {"Panel": "1-6", "retry": "2-4", "reset": "5", "load": "8-10"})
        self.assertEqual([c["line"] for c in engine.find("load", exact=True)["js"]["calls"]], [3])

    def test_pages_rejecting_guard_and_unknown_method(self) -> None:
        self.write("pages/api/upload.ts", """
            export default function handler(req, res) {
              if (req.method !== "POST") return res.status(405).end();
            }
        """)
        self.write("pages/api/log.ts", """
            export default function handler(req, res) {
              if (req.method === "GET") log(req);
              return res.status(200).end();
            }
        """)
        self.write("pages/api/fallback.ts", """
            export default function handler(req, res) {
              if (req.method !== "GET") return res.status(200).end();
              return res.status(405).end();
            }
        """)
        self.write("pages/api/rejected.ts", """
            export default function handler(req, res) {
              if (req.method === "GET") return res.status(405).end();
              return res.status(200).end();
            }
        """)
        self.write("ui.js", """
            fetch('/api/upload');
            fetch('/api/log', {method: 'POST'});
            fetch('/api/fallback', {method: 'POST'});
            fetch('/api/rejected', {method: 'POST'});
        """)
        check = CodeMapEngine(self.root).check()
        self.assertEqual([f["allowed"] for f in check["method_mismatches"]], [["POST"]])
        self.assertEqual(check["unmapped_fetches"], [])

    def test_app_route_accepts_trailing_comma_in_export_list(self) -> None:
        self.write("app/api/orders/route.ts", "const handler = () => Response.json({});\nexport { handler as GET, };\n")
        self.write("ui.js", "fetch('/api/orders');\n")
        engine = CodeMapEngine(self.root)
        self.assertEqual(engine.check()["unmapped_fetches"], [])
        self.assertEqual([r["method"] for r in engine.find("/api/orders", exact=True)["routes"]], ["GET"])
