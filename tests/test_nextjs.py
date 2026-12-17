"""Tests for Next.js (TS/React) App Router routes, .tsx/.ts --outline, and process.env checks."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class NextJSIntegrationTests(FakeRepoTestCase):
    def test_app_router_routes_fetches_and_process_env(self) -> None:
        self.write(
            "app/api/orders/route.ts",
            """
            import { NextResponse } from 'next/server';

            const API_VERSION = 1;

            export async function GET() {
              const stripe = process.env.STRIPE_KEY;
              return NextResponse.json({ version: API_VERSION, ok: Boolean(stripe) });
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
            test('reads STRIPE_KEY flow', () => {
              expect('STRIPE_KEY').toBeTruthy();
            });
            """,
        )
        self.write(".env.example", "STRIPE_KEY=\nPUBLIC_URL=\nDB_URL=\nSTALE_NEXT_VAR=1\n")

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
        fnd = engine.find("STRIPE_KEY", exact=True)
        self.assertTrue(fnd["env"]["STRIPE_KEY"]["reads"])
        self.assertTrue(fnd["env"]["STRIPE_KEY"]["example"])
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
