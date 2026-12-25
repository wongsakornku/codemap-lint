"""Synthetic Node.js route, client, and environment wiring integration tests."""
from __future__ import annotations

from unittest.mock import patch

from code_map.core.engine import CodeMapEngine
from code_map.frameworks.node_web import NodeWebAdapter
from code_map.parsers import js_source as js_source_mod
from tests.helpers import FakeRepoTestCase


class NodeWebIntegrationTests(FakeRepoTestCase):
    def test_fastify_autoload_activates_typebox_plugins_and_both_outlines(self) -> None:
        self.write("src/server.ts", """
            import Fastify from 'fastify'
            import fp from 'fastify-plugin'
            import service from './app.js'
            const app = Fastify()
            app.register(fp(service))
            """)
        self.write("src/app.ts", """
            import path from 'node:path'
            import autoload from '@fastify/autoload'
            export default async function (server: FastifyInstance) {
                server.register(autoload, { dir: path.join(import.meta.dirname, 'routes') })
            }
            """)
        self.write("src/routes/api/index.ts", """
            import { FastifyInstance } from 'fastify'
            export default async function (server: FastifyInstance) {
                server.get('/', handler)
            }
            """)
        tasks = "src/routes/api/tasks/index.ts"
        self.write(tasks, """
            import { FastifyPluginAsyncTypebox } from '@fastify/type-provider-typebox'
            const plugin: FastifyPluginAsyncTypebox = async (server) => {
                server.get('/', handler)
                server.get('/:id', handler)
            }
            export default plugin
            """)
        self.write("src/routes/api/tasks/unused.ts", """
            export default (server) => { server.get('/ignored', handler) }
            """)
        self.write("src/routes/api/autohooks.ts", """
            export default (server) => { server.get('/ignored', handler) }
            """)
        self.write("src/unrelated/index.ts", """
            export default (server) => { server.get('/ignored', handler) }
            """)
        self.write("client.js", "fetch('/api/tasks'); fetch('/api/tasks/42'); fetch('/api/tasks/ignored/1');\n")
        engine = CodeMapEngine(self.root)
        self.assertEqual([call["norm"] for call in engine.check()["unmapped_fetches"]], ["/api/tasks/ignored/1"])
        self.assertFalse(engine.find("ignored", kinds=["route"]).get("routes"))
        for compact in (True, False):
            outline = engine.outline(tasks, compact=compact)
            self.assertEqual(
                [(item["name"], item["lines"]) for item in outline["items"] if item["kind"] == "route"],
                [("GET /api/tasks/", "3"), ("GET /api/tasks/:id", "4")],
            )
            self.assertFalse(outline.get("hooks"))
            api_outline = engine.outline("src/routes/api/index.ts", compact=compact)
            self.assertEqual([item["name"] for item in api_outline["items"] if item["kind"] == "route"], ["GET /api/"])

    def test_express_require_factory_mounts_its_router(self) -> None:
        self.write("server.js", """
            const express = require('express')
            const app = express()
            require('./routes')(app)
            """)
        routes = "routes/index.js"
        self.write(routes, """
            const express = require('express')
            const register = (app) => {
                const router = express.Router()
                router.post('/todos', handler)
                app.use('/api', router)
            }
            module.exports = register
            """)
        self.write("unused.js", """
            module.exports = function (app) { app.post('/unbound', handler) }
            """)
        self.write("client.js", """
            fetch('/api/todos', {method: 'POST'})
            fetch('/api/unused', {method: 'POST'})
            """)
        engine = CodeMapEngine(self.root)
        self.assertEqual([call["norm"] for call in engine.check()["unmapped_fetches"]], ["/api/unused"])
        route = engine.find("/api/todos", exact=True)["routes"][0]
        self.assertEqual((route["method"], route["file"], route["line"]), ("POST", routes, 4))
        self.assertFalse(route.get("mount_unresolved"))
        self.assertFalse(engine.find("/todos", exact=True).get("routes"))
        self.assertFalse(engine.find("/unbound", exact=True).get("routes"))

    def test_regex_literals_preserve_following_routes_and_requests(self) -> None:
        self.write("server.js", r"""
            const express = require('express');
            const app = express();
            const stripTrailing = value => value.replace(/\/*$/, '');
            app.get('/api/ready', handler);
            app.get('/api/characters', (req, res) => res.send(/[)]/.test(req.url)));
            """)
        self.write("client.js", r"""
            const trim = value => value.replace(/\/*$/, ''); // fetch('/api/commented');
            const ratio = hits / total;
            fetch('/api/ready#details');
            fetch('/api/characters');
            fetch('/api/unknown');
            """)
        engine = CodeMapEngine(self.root)
        self.assertEqual([f["norm"] for f in engine.check()["unmapped_fetches"]], ["/api/unknown"])
        ready = engine.find("/api/ready", exact=True)
        self.assertEqual(ready["routes"][0]["line"], 4)
        self.assertEqual(ready["fetches"][0]["line"], 3)

    def test_axios_base_urls_inherit_and_override_per_request(self) -> None:
        self.write("client.ts", """
            import axios from 'axios';
            const remote = axios.create({ baseURL: settings.origin });
            remote.get('/api/uncertain');
            remote.get('/api/local', { baseURL: '' });
            remote.get('https://remote.example/api/absolute');
            axios.get('/api/read', { baseURL: 'https://remote.example' });
            axios.post('/api/write', {}, { baseURL: 'https://remote.example/api/' });
            axios.request({ url: '/api/config', baseURL: settings.origin });
            """)
        engine = CodeMapEngine(self.root)
        result = engine.check()
        self.assertEqual([f["norm"] for f in result["unmapped_fetches"]], ["/api/local"])
        self.assertEqual([f["norm"] for f in result["unresolved_api_origins"]], ["/api/uncertain", "/api/config"])
        self.assertEqual(engine.find("/api/api/write", exact=True)["fetches"][0]["host"], "remote.example")

    def test_express_router_without_a_mount_cannot_satisfy_a_request(self) -> None:
        self.write("server.js", """
            const express = require('express');
            const app = express();
            const detached = express.Router();
            const live = express.Router();
            detached.use('/private', live);
            live.get('/item', handler);
            app.get('/api/status', handler);
            """)
        self.write("client.js", "fetch('/api/status'); fetch('/api/item');\n")
        self.write("routes.js", """
            import { Router } from 'express';
            export default Router().get('/api/item', handler);
            """)
        engine = CodeMapEngine(self.root)
        self.assertEqual([f["norm"] for f in engine.check()["unmapped_fetches"]], ["/api/item"])
        self.assertTrue(engine.find("/api/item", exact=True)["routes"][0]["mount_unresolved"])
        self.assertTrue(engine.find("/private/item", exact=True)["routes"][0]["mount_unresolved"])
    def test_express_nested_routers_and_client_calls_on_same_line(self) -> None:
        self.write("package.json", '{"dependencies":{"express":"*","axios":"*"}}')
        self.write(
            "server.mjs",
            """
            import makeApp from 'express';
            import { orders as ordersRouter } from './routes/orders.js';
            const app = makeApp();
            app.use('/api/v1', authMiddleware, ordersRouter);
            app.use('/api/v2', ordersRouter);
            app.get('env');
            app.all('/api/health', handler); fetch('/api/health', { method: 'DELETE' });
            """,
        )
        self.write(
            "routes/orders.ts",
            """
            import { Router as createRouter } from 'express';
            import items from './items';
            export const orders = createRouter();
            orders.use('/orders', items);
            """,
        )
        self.write(
            "routes/items/index.cjs",
            """
            const express = require('express');
            const router = express.Router();
            module.exports = router;
            router.route('/items/:id')
              .get(handler)
              .patch(handler);
            /* router.get('/api/ignored', handler); */
            router.get('/api/internal', handler); fetch('/api/v1/orders/api/internal');
            """,
        )
        self.write(
            "client.ts",
            """
            import http from 'axios';
            fetch(`/api/v1/orders/items/${id}`);
            http.patch('/api/v2/orders/items/7', payload);
            http.delete('/api/v2/orders/items/7');
            fetch('/api/missing');
            """,
        )
        self.write("app/api/next-only/route.ts", "export function GET() {}\n")
        self.write("next-client.js", "fetch('/api/next-only');\n")
        self.write("docs/routes.md", "Use `/api/v1/orders/items/7` or `/api/stale` to load an item.\n")

        engine = CodeMapEngine(self.root)
        self.assertTrue(NodeWebAdapter().detect(engine._discover(), engine.cache))
        check = engine.check()
        self.assertEqual([call["norm"] for call in check["unmapped_fetches"]], ["/api/missing"])
        mismatch, = check["method_mismatches"]
        self.assertEqual((mismatch["method"], mismatch["allowed"]), ("DELETE", ["GET", "PATCH"]))
        result = engine.find("/api/v1/orders/items/:id", exact=True)
        self.assertEqual({route["method"] for route in result["routes"]}, {"GET", "PATCH"})
        health = engine.find("/api/health", exact=True)
        self.assertEqual([route["method"] for route in health["routes"]], ["ANY"])
        self.assertEqual([call["method"] for call in health["fetches"]], ["DELETE"])
        self.assertFalse(engine.find("/api/internal", exact=True).get("fetches"))
        self.assertTrue(engine.find("/api/next-only", exact=True)["routes"])
        missing = engine.check_docs()["missing"]
        self.assertEqual([(ref["kind"], ref["missing"]) for ref in missing], [("route", "/api/stale")])

    def test_fastify_scoped_plugins_and_axios_config(self) -> None:
        self.write(
            ".codemap.toml",
            """
            [[services]]
            name = "shop"
            route_files = ["plugins/*.cts"]
            web_files = ["client.*"]
            """,
        )
        self.write(
            "main.cjs",
            """
            const makeServer = require('fastify');
            const { orders: ordersPlugin } = require('./plugins/orders.cjs');
            const server = makeServer();
            server.register(ordersPlugin, { prefix: '/api' });
            server.get('/api/status', handler);
            """,
        )
        self.write(
            "plugins/orders.cts",
            """
            const { admin } = require('./admin');
            exports.orders = async function (instance: FastifyInstance) {
                instance.register(admin, { prefix: '/admin' });
                instance.route({
                    method: ['DELETE', 'PATCH'],
                    url: '/orders/:id',
                    handler: deleteOrder,
                });
            };
            const ordinary = (instance) => { instance.get('/decoy', handler); };
            """,
        )
        self.write(
            "plugins/admin.cjs",
            """
            module.exports = { admin };
            async function admin(app) {
                app.get('/status', handler);
            }
            """,
        )
        self.write(
            "client.js",
            """
            const ax = require('axios');
            const api = ax.create({ baseURL: '/api' });
            ax({
                method: 'delete',
                url: '/api/orders/1',
            });
            ax('/api/orders/2', { method: 'PATCH' });
            api.delete('/orders/3');
            ax.get('/api/admin/status');
            ax.get('/api/status');
            """,
        )
        self.write(
            "client.ts",
            """
            import axios from 'axios';
            const api = axios.create({ baseURL: '/api' });
            api.request({ url: '/orders/4', method: 'PATCH' });
            """,
        )
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual(check["unmapped_fetches"], [])
        self.assertEqual(check["method_mismatches"], [])
        self.assertEqual(check["cross_port_fetches"], [])
        routes = engine.find("/api/orders/:id", exact=True)["routes"]
        self.assertEqual({(route["method"], route["service"]) for route in routes}, {("DELETE", "shop"), ("PATCH", "shop")})
        self.assertEqual([call["method"] for call in engine.find("/api/orders/2", exact=True)["fetches"]], ["PATCH"])
        self.assertEqual([call["method"] for call in engine.find("/api/orders/4", exact=True)["fetches"]], ["PATCH"])
        self.assertFalse(engine.find("/api/decoy", exact=True).get("routes"))

    def test_fastify_autoload_skips_dts_before_index_selection(self) -> None:
        self.write(
            "app.js",
            """
            const Fastify = require('fastify');
            const AutoLoad = require('@fastify/autoload');
            const path = require('path');
            const app = Fastify();
            app.register(AutoLoad, { dir: path.join(__dirname, 'routes') });
            """,
        )
        self.write("routes/users/index.d.ts", "export default function(f: any): Promise<void>;\n")
        self.write(
            "routes/users/index.js",
            "module.exports = async function (fastify) { fastify.get('/list', async () => []); };\n",
        )
        self.write("routes/items/index.d.ts", "export {};\n")
        self.write(
            "routes/items/items.js",
            "module.exports = async function (fastify) { fastify.get('/all', async () => []); };\n",
        )
        engine = CodeMapEngine(self.root)
        user_routes = engine.find("/users/list", exact=True).get("routes", [])
        item_routes = engine.find("/items/all", exact=True).get("routes", [])
        self.assertEqual([(r["method"], r["file"]) for r in user_routes], [("GET", "routes/users/index.js")])
        self.assertEqual([(r["method"], r["file"]) for r in item_routes], [("GET", "routes/items/items.js")])

    def test_hono_base_path_sub_app_methods_and_env(self) -> None:
        self.write(
            "main.mts",
            """
            import { Hono } from 'hono';
            import hooks from './hooks.mjs';
            const app = new Hono<Bindings>().basePath('/api');
            app.route('/webhooks', hooks);
            app.on('GET', '/api/repeated', handler);
            const other = { get: () => {} };
            // app.get('/api/commented', handler);
            """,
        )
        self.write(
            "hooks.mts",
            """
            import { Hono as Web } from 'hono';
            const hooks = new Web().basePath('/v2');
            hooks.on(['GET', 'POST'], '/events', (c) => c.env.HOOK_SECRET);
            hooks.get('/ready', (c) => c.env.UNDECLARED_WORKER_SECRET);
            export default hooks;
            """,
        )
        self.write(
            "bot.mjs",
            """
            const {
                BOT_TOKEN,
                WEBHOOK_SECRET,
            } = process.env;
            const channel = process.env['CHANNEL_SECRET'];
            const unrelated = c.env.IGNORE_THIS;
            """,
        )
        self.write(".env.example", "HOOK_SECRET=\nBOT_TOKEN=\nWEBHOOK_SECRET=\nCHANNEL_SECRET=\n")
        self.write("client.js", "fetch('/api/webhooks/v2/events', { method: 'POST' });\n")
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual(check["unmapped_fetches"], [])
        self.assertEqual(check["method_mismatches"], [])
        self.assertEqual(check["undeclared_env_reads"], ["UNDECLARED_WORKER_SECRET"])
        self.assertEqual(check["unused_env_example"], [])
        self.assertEqual([r["method"] for r in engine.find("/api/webhooks/v2/events", exact=True)["routes"]], ["GET", "POST"])
        self.assertTrue(engine.find("/api/api/repeated", exact=True)["routes"])
        hook_secret = engine.find("HOOK_SECRET", exact=True)["env"]["HOOK_SECRET"]
        self.assertEqual([loc["file"] for loc in hook_secret["reads"]], ["hooks.mts"])
        self.assertFalse(engine.find("IGNORE_THIS", exact=True).get("env"))

    def test_mount_cycle_terminates_without_unprefixed_aliases(self) -> None:
        self.write(
            "server.js",
            """
            const express = require('express');
            const app = express();
            const first = express.Router();
            const second = express.Router();
            app.use('/api', first);
            first.use('/child', second);
            second.use('/cycle', first);
            second.get('/resource', handler);
            """,
        )
        engine = CodeMapEngine(self.root)
        self.assertTrue(engine.find("/api/child/resource", exact=True)["routes"])
        self.assertFalse(engine.find("/resource", exact=True).get("routes"))

    def test_manifest_detection_and_server_receiver_named_axios(self) -> None:
        self.write("nested/package.json", '{"devDependencies":{"hono":"*"}}')
        engine = CodeMapEngine(self.root)
        self.assertTrue(NodeWebAdapter().detect(engine._discover(), engine.cache))
        self.write(
            "server.js",
            """
            const makeApp = require('express');
            const { Router } = require('express');
            const app = makeApp();
            const axios = Router();
            axios.post('/api/server', handler);
            app.use(axios);
            """,
        )
        result = engine.find("/api/server", exact=True)
        self.assertTrue(result["routes"])
        self.assertFalse(result.get("fetches"))

    def test_fastify_cli_activates_chained_and_inline_plugins(self) -> None:
        self.write("srv/package.json", '{"scripts":{"start":"fastify start server.cjs"}}')
        self.write(
            "srv/server.cjs",
            """
            module.exports = async function (server) {
                server.addHook('onRequest', hook)
                server.register(require('./read'), { prefix: '/api/read' })
                    .register(async (server) => {
                        server.get('/items', handler)
                        server.get('/extra', handler)
                    }, { prefix: '/api/extra' })
                server.post('/api/action', handler)
            }
            """,
        )
        self.write(
            "srv/read.cjs",
            """
            module.exports = function (instance) {
                instance
                    .get('/', handler)
                    .get('/:id', handler)
            }
            """,
        )
        self.write("srv/unrelated.cjs", "module.exports = (s) => { s.get('/decoy', handler) };")
        self.write(
            "client.js",
            """
            fetch('/api/read')
            fetch('/api/read/4')
            fetch('/api/extra/items')
            fetch('/api/extra/extra')
            fetch('/api/action', {method: 'POST'})
            fetch('/api/missing')
            """,
        )
        engine = CodeMapEngine(self.root)
        self.assertEqual([c["norm"] for c in engine.check()["unmapped_fetches"]], ["/api/missing"])
        self.assertFalse(engine.find("/decoy", exact=True).get("routes"))
        self.assertFalse(engine.find("/items", exact=True).get("routes"))
        self.assertFalse(engine.find("/api/extra", exact=True).get("fetches"))

    def test_express_constructor_and_literal_route_table_mounts(self) -> None:
        self.write(
            "server.ts",
            """
            import express from 'express';
            import gateway from './gateway';
            const server = express().use(gateway);
            """,
        )
        self.write(
            "gateway.ts",
            """
            import { Router } from 'express';
            import gallery from './gallery';
            const routes = [{ prefix: '/gallery', child: gallery }];
            const api = Router().get('/ready', handler);
            routes.forEach((item) => {
                api.use(item.prefix, item.child);
            });
            export default Router().use('/api', api);
            """,
        )
        self.write(
            "gallery.ts",
            """
            import { Router } from 'express';
            const gallery = Router();
            gallery.route('/pictures').get(handler).post(handler);
            export default gallery;
            """,
        )
        self.write("client.js", "fetch('/api/gallery/pictures'); fetch('/api/ready');")
        engine = CodeMapEngine(self.root)
        self.assertEqual(engine.check()["unmapped_fetches"], [])
        self.assertEqual(
            {route["method"] for route in engine.find("/api/gallery/pictures", exact=True)["routes"]},
            {"GET", "POST"},
        )
        self.assertFalse(engine.find("/pictures", exact=True).get("routes"))

    def test_external_http_and_module_paths_are_outside_local_wiring(self) -> None:
        self.write(
            "client.ts",
            """
            import axios from 'axios';
            export * from
                './api/definitions.js';
            const lazy = import('./api/components.js'); fetch('/api/missing');
            fetch('https://service.example.com/api/remote');
            axios.get('//service.example.com/api/secondary');
            fetch('http://localhost:8000/api/local');
            """,
        )
        self.write(
            "app.html",
            """
            <div id="app"></div>
            <script>
            fetch('https://service.example.com/api/from-html');
            </script>
            """,
        )
        engine = CodeMapEngine(self.root)
        self.assertEqual(
            [c["norm"] for c in engine.check()["unmapped_fetches"]],
            ["/api/missing", "/api/local"],
        )
        self.assertEqual(
            engine.find("/api/remote", exact=True)["fetches"][0]["host"], "service.example.com",
        )
        self.assertFalse(engine.find("/api/definitions.js", exact=True).get("fetches"))
        self.assertEqual(engine.find("#app", exact=True)["dom_ids"], engine.find("app", exact=True)["dom_ids"])

    def test_client_wrappers_generics_and_path_predicates(self) -> None:
        self.write(
            "client.ts",
            """
            import axios from 'axios';
            class CreditClient {
                private root = '/api';
                private async send<T>(suffix: string, options: RequestInit = {}): Promise<T> {
                    return fetch(`${this.root}${suffix}`, { ...options });
                }
                replace(id: string) {
                    return this.send<Result>(`/credits/${id}`, { method: 'PUT' });
                }
                list(filter: string) {
                    const query = filter ? `?filter=${filter}` : '';
                    return this.send(`/credits${query}`);
                }
            }
            axios.post<Result>('/api/credits');
            path.startsWith('/api/guard'); path.includes('/api/another-guard');
            fetch(`${otherOrigin}/api/remote`);
            """,
        )
        engine = CodeMapEngine(self.root)
        self.assertEqual(
            {(call["method"], call["norm"]) for call in engine.check()["unmapped_fetches"]},
            {("GET", "/api/credits"), ("POST", "/api/credits"), ("PUT", "/api/credits/{}")},
        )
        self.assertTrue(engine.find("/api/remote", exact=True)["fetches"][0]["origin_dynamic"])
        self.assertEqual([c["norm"] for c in engine.check()["unresolved_api_origins"]], ["/api/remote"])
        self.assertEqual(engine.find("/api/guard", exact=True)["fetches"][0]["via"], "path_ref")

    def test_vite_connect_path_guard_and_delegated_methods(self) -> None:
        self.write(
            "vite.config.ts",
            """
            import { defineConfig } from 'vite';
            import { connect as mount } from './src/middleware.js';
            export default defineConfig({ plugins: [{
                configureServer(server) { mount(server.middlewares); },
                configurePreviewServer(server) { mount(server.middlewares); },
            }] });
            """,
        )
        self.write(
            "src/middleware.ts",
            """
            export function connect(stack) {
                stack.use((req, res, next) => {
                    const pathname = req.url?.split('?')[0];
                    if (pathname !== '/api/credits') return next();
                    serve(req, res);
                });
            }
            export function detached(stack) {
                stack.use((req, res, next) => {
                    if (req.url !== '/api/detached') return next();
                    serve(req, res);
                });
            }
            function serve(request, response) {
                if (request.method === 'GET') read(response);
                if (request.method === 'PATCH') write(response);
            }
            """,
        )
        self.write("client.js", "fetch('/api/credits', { method: 'PATCH' });")
        engine = CodeMapEngine(self.root)
        routes = engine.find("/api/credits", exact=True)["routes"]
        self.assertEqual([(r["method"], r["file"]) for r in routes], [
            ("GET", "src/middleware.ts"), ("PATCH", "src/middleware.ts"),
        ])
        self.assertFalse(engine.find("/api/detached", exact=True).get("routes"))
        self.assertFalse(engine.check()["method_mismatches"])
        self.assertFalse(engine.check()["unmapped_fetches"])

    def test_vite_connect_mounts_count_as_prefixes_and_not_requests(self) -> None:
        self.write("vite.config.js", """
            import { defineConfig } from 'vite';
            function handler(req, res) { res.end(); }
            function plugin() {
                function install(stack) { stack.use('/api/local', handler); }
                return {
                    configureServer(server) {
                        server.middlewares.use('/api/direct', handler);
                        install(server.middlewares);
                    },
                };
            }
            function another() {
                const install = (server) => { server.middlewares.use('/api/preview', handler); };
                return { configurePreviewServer: install };
            }
            function detached(stack) { stack.use('/api/detached', handler); }
            export default defineConfig({ plugins: [plugin(), another()] });
        """)
        self.write("client.js", """
            fetch('/api/local');
            fetch('/api/direct/child');
            fetch('/api/preview');
            fetch('/api/direct-other');
            fetch('/api/detached');
        """)
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual([call["norm"] for call in check["unmapped_fetches"] if call["file"] == "client.js"],
                         ["/api/direct-other", "/api/detached"])
        self.assertEqual(check["coverage"]["matched_paths"], 3)
        route_result = engine.find("/api/direct/child", exact=True)
        self.assertEqual([route["path"] for route in route_result["routes"]], ["/api/direct/*"])
        self.assertEqual([call["file"] for call in route_result["fetches"]], ["client.js"])

    def test_root_mount_and_typed_commonjs_require(self) -> None:
        self.write(
            "server.ts",
            """
            const express = require('express');
            const rootRouter: Router = require('./routes/root');
            const app = express();
            app.use('/', rootRouter);
            """,
        )
        self.write(
            "routes/root.ts",
            """
            const { Router } = require('express');
            const router = Router();
            router.get('/', handler);
            router.post('/ping', handler);
            module.exports = router;
            """,
        )
        self.write("client.js", "fetch('/ping', { method: 'POST' });")
        engine = CodeMapEngine(self.root)
        self.assertEqual(engine.check()["unmapped_fetches"], [])
        routes = {(r["method"], r["path"], r["norm"]) for r in engine.find("/ping", exact=True)["routes"]}
        self.assertEqual(routes, {("POST", "/ping", "/ping")})
        facts = engine._collect_facts(engine._discover())
        self.assertEqual(
            {(r.method, r.path, r.norm) for r in facts.routes},
            {("GET", "/", "/"), ("POST", "/ping", "/ping")},
        )

    def test_mid_path_api_substrings_are_not_extracted_as_routes(self) -> None:
        self.write(
            "client.ts",
            """
            view_file("/docs/api/router.md");
            const p = "src/api/foo.ts";
            fetch("https://example.com/docs/api/router.md");
            fetch(`${dir}/docs/api/router.md`);
            fetch("/api/real");
            fetch("http://localhost:8000/api/local");
            fetch(`${base}/api/dyn`);
            """,
        )
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual(
            [c["norm"] for c in check["unmapped_fetches"]],
            ["/api/real", "/api/local"],
        )
        self.assertEqual([c["norm"] for c in check["unresolved_api_origins"]], ["/api/dyn"])
        self.assertFalse(engine.find("/api/router.md", exact=True).get("fetches"))

    def test_vite_proxy_downgrades_frontend_only_fetches_to_info(self) -> None:
        self.write(".codemap.toml", '[project]\napi_prefixes = ["/api/", "/rpc/", "/preview-api/"]\n')
        self.write(
            "vite.config.ts",
            """
            const proxy = {
                '/api': { target: process.env.API_TARGET || 'http://127.0.0.1:8000', changeOrigin: true },
                '/api/': 'http://127.0.0.1:8000/api/',
                '^/rpc/.*': 'http://127.0.0.1:8001',
            };
            export default {
                server: { proxy },
                preview: {
                    proxy: {
                        '/preview-api': 'http://127.0.0.1:8002',
                    },
                },
            };
            """,
        )
        self.write(
            "src/client.ts",
            """
            fetch('/api/status');
            fetch('/api/history?limit=30');
            fetch('/rpc/ping');
            fetch('/preview-api/health');
            fetch('http://localhost:9000/api/direct');
            """,
        )
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual([c["norm"] for c in check["unmapped_fetches"]], ["/api/direct"])
        self.assertEqual(
            [c["norm"] for c in check["proxied_fetches"]],
            ["/api/status", "/api/history", "/rpc/ping", "/preview-api/health"],
        )
        self.assertFalse(engine.find("/api/status", exact=True)["fetches"] == [])
        self.assertEqual(
            [c["file"] for c in engine.find("/api/status", exact=True)["fetches"]],
            ["src/client.ts"],
        )

    def test_vite_proxy_does_not_mask_local_backend_routes(self) -> None:
        self.write(
            "vite.config.ts",
            """
            import { defineConfig } from 'vite';
            export default defineConfig({
                server: {
                    proxy: {
                        '/api': 'http://127.0.0.1:8000',
                    },
                },
            });
            """,
        )
        self.write(
            "server.js",
            """
            const express = require('express');
            const app = express();
            app.get('/api/status', handler);
            """,
        )
        self.write(
            "src/client.js",
            """
            fetch('/api/status');
            fetch('/api/status', { method: 'POST' });
            fetch('/api/typo');
            """,
        )
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual(check["proxied_fetches"], [])
        self.assertEqual([c["norm"] for c in check["unmapped_fetches"]], ["/api/typo"])
        self.assertEqual(
            [(c["method"], c["norm"]) for c in check["method_mismatches"]],
            [("POST", "/api/status")],
        )

    def test_js_source_is_cached_across_node_adapter_and_api_extractor(self) -> None:
        self.write(
            "server.js",
            """
            const express = require('express');
            const axios = require('axios');
            const app = express();
            app.get('/api/health', handler);
            axios.get('/api/health');
            """,
        )
        engine = CodeMapEngine(self.root)
        real_js_source = js_source_mod.JSSource
        init_sources: list[str] = []

        def _counting_js_source(src: str) -> js_source_mod.JSSource:
            init_sources.append(src)
            return real_js_source(src)

        with patch.object(js_source_mod, "JSSource", side_effect=_counting_js_source):
            check = engine.check()

        self.assertEqual(check["unmapped_fetches"], [])
        self.assertEqual(check["method_mismatches"], [])
        self.assertEqual(len(init_sources), 1)
        fp = str(self.root / "server.js")
        self.assertIs(engine.cache.read_js(fp), engine.cache.read_js(fp))

    def test_unrelated_js_ts_files_with_expression_substring_skip_tokenization(self) -> None:
        self.write(
            "src/helper.ts",
            """
            // regular expression utilities
            export const cronExpression = '* * * * *';
            export function formatLabel(name: string): string {
                return name.trim();
            }
            """,
        )
        self.write(
            "src/main.js",
            """
            import { formatLabel } from './helper';
            // expression parser helper without web routes or API prefixes
            export const label = formatLabel('status');
            """,
        )
        engine = CodeMapEngine(self.root)
        real_js_source = js_source_mod.JSSource
        init_count = 0

        def _counting_js_source(src: str) -> js_source_mod.JSSource:
            nonlocal init_count
            init_count += 1
            return real_js_source(src)

        with patch.object(js_source_mod, "JSSource", side_effect=_counting_js_source):
            check = engine.check()

        self.assertEqual(init_count, 0)
        self.assertEqual(check["unmapped_fetches"], [])

    def test_tanstack_counts_only_server_routes_and_real_requests(self) -> None:
        self.write("src/routes/api.jobs.ts", """
            export const Route = createFileRoute ('/api/jobs/$id')({
              server: {handlers: {async GET() { return new Response('ok'); }}},
            });
        """)
        self.write("src/routes/api.panel.ts", "export const Route = createFileRoute('/api/panel')({component: Panel});")
        self.write("client.ts", "fetch('/api/jobs/123');\nfetch('/api/panel');\n")
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual([r["norm"] for r in check["unmapped_fetches"]], ["/api/panel"])
        self.assertEqual(check["coverage"], {
            "route_paths": 1, "checked_requests": 2, "matched_paths": 1, "unresolved_origins": 0,
        })
        self.assertEqual([r["method"] for r in engine.find("/api/jobs/123", exact=True)["routes"]], ["GET"])

    def test_tanstack_file_route_matches_and_localhost_keeps_origin(self) -> None:
        self.write(
            "src/routes/api.resume-chat.ts",
            """
            import { createFileRoute } from '@tanstack/react-router';
            export const Route = createFileRoute('/api/resume-chat')({
              server: {
                handlers: {
                  POST: async () => new Response('ok'),
                },
              },
            });
            """,
        )
        self.write(
            "src/routes/about.ts",
            """
            import { createFileRoute } from '@tanstack/react-router';
            export const Route = createFileRoute('/about')({ component: About });
            """,
        )
        self.write(
            "src/lib/resume-ai-hook.ts",
            """
            fetchServerSentEvents('/api/resume-chat');
            fetch('http://localhost:11434/api/generate', { method: 'POST' });
            fetch('/api/missing');
            """,
        )
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual(
            [(item["method"], item["norm"]) for item in engine.find("/api/resume-chat", exact=True)["routes"]],
            [("POST", "/api/resume-chat")],
        )
        self.assertEqual(engine.find("/about", exact=True)["routes"], [])
        self.assertEqual(check["method_mismatches"], [])
        unmapped = check["unmapped_fetches"]
        self.assertEqual(
            [(item["raw"], item["norm"]) for item in unmapped],
            [
                ("http://localhost:11434/api/generate", "/api/generate"),
                ("/api/missing", "/api/missing"),
            ],
        )

    def test_raw_node_http_server_routes_outline_check_and_trace(self) -> None:
        self.write(
            "src/server.ts",
            """
            import http from "node:http";

            function readStatus() {
              return { ok: true };
            }

            export const server = http.createServer((req, res) => {
              const url = new URL(req.url || "/", "http://localhost");
              if (url.pathname === "/api/status" && req.method === "GET") {
                return readStatus();
              }
              if (url.pathname.startsWith("/api/items/")) {
                return res.end("item");
              }
            });
            """,
        )
        self.write(
            "src/client.ts",
            """
            export function loadAll(id: string) {
              if (location.pathname === "/api/frontend-only") return;
              fetch("/api/status");
              fetch(`/api/items/${id}`);
            }
            """,
        )
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual(check["unmapped_fetches"], [])
        self.assertEqual(engine.find("/api/frontend-only", exact=True)["routes"], [])

        outline_routes = [it["name"] for it in engine.outline("src/server.ts")["items"] if it["kind"] == "route"]
        self.assertEqual(outline_routes, ["GET /api/status", "ANY /api/items/*"])

        traced = engine.trace("/api/status", to="readStatus", max_depth=3)
        self.assertTrue(traced["found"])
        self.assertEqual(traced["path"][-1]["to"], "readStatus")

    def test_express_routes_in_function_appear_in_outline_and_trace_handler(self) -> None:
        self.write(
            "server.ts",
            """
            import express from "express";

            export function buildClient() {
              return { ok: true };
            }

            export function startServer() {
              const app = express();
              app.post("/api/generate", async (req, res) => {
                const client = buildClient();
                res.json(client);
              });
              app.listen(3000);
            }
            """,
        )
        engine = CodeMapEngine(self.root)
        outline_items = engine.outline("server.ts")["items"]
        self.assertIn("POST /api/generate", [it["name"] for it in outline_items if it["kind"] == "route"])
        traced = engine.trace("/api/generate", to="buildClient", max_depth=3)
        self.assertTrue(traced["found"])
        self.assertEqual(traced["path"][-1]["to"], "buildClient")

    def test_concat_query_suffix_matches_static_route(self) -> None:
        self.write(
            "server.ts",
            """
            import http from "node:http";
            export const server = http.createServer((req, res) => {
              const url = new URL(req.url || "/", "http://localhost");
              if (url.pathname === "/api/history") {
                res.end("ok");
              }
              if (url.pathname.startsWith("/api/items/")) {
                res.end("item");
              }
            });
            """,
        )
        self.write(
            "index.html",
            """
            <script>
              async function api(path) { return fetch(path); }
              async function loadHistory(qs) { return api("/api/history" + qs); }
              async function loadItem(id) { return api("/api/items/" + id); }
            </script>
            """,
        )
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual(check["unmapped_fetches"], [])
        self.assertEqual(engine.find("/api/history", exact=True)["fetches"][0]["norm"], "/api/history")
        self.assertEqual(engine.find("/api/items", exact=True)["fetches"][0]["norm"], "/api/items/{}")
