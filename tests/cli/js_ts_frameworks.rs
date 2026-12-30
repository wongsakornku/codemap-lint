use std::fs;
use std::process::Command;
use crate::common::{bin, tempfile_dir};

#[test]
fn fastify_autoload_routes_appear_in_check_and_both_outlines() {
    let tmp = tempfile_dir("fastify_autoload_mounts");
    fs::create_dir_all(tmp.join("src/routes/api/tasks")).unwrap();
    fs::write(tmp.join("src/server.ts"), r#"import Fastify from 'fastify'
import fp from 'fastify-plugin'
import service from './app.js'
const app = Fastify()
app.register(fp(service))
"#).unwrap();
    fs::write(tmp.join("src/app.ts"), r#"import path from 'node:path'
import autoload from '@fastify/autoload'
export default async function (server: FastifyInstance) {
  server.register(autoload, { dir: path.join(import.meta.dirname, 'routes') })
}
"#).unwrap();
    fs::write(tmp.join("src/routes/api/index.ts"), r#"import { FastifyInstance } from 'fastify'
export default async function (server: FastifyInstance) {
  server.get('/', handler)
}
"#).unwrap();
    let tasks = "src/routes/api/tasks/index.ts";
    fs::write(tmp.join(tasks), r#"import { FastifyPluginAsyncTypebox } from '@fastify/type-provider-typebox'
const plugin: FastifyPluginAsyncTypebox = async (server) => {
  server.get('/', handler)
  server.get('/:id', handler)
}
export default plugin
"#).unwrap();
    fs::write(tmp.join("src/routes/api/tasks/unused.ts"),
              "export default (server) => { server.get('/ignored', handler) }\n").unwrap();
    fs::write(tmp.join("client.js"), "fetch('/api/tasks'); fetch('/api/tasks/42');\n").unwrap();
    let check = Command::new(bin()).current_dir(&tmp).arg("--check").output().unwrap();
    assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stdout));
    for style in ["--compact", "--full"] {
        let outline = Command::new(bin()).current_dir(&tmp)
            .args(["--outline", "src/routes/api", style]).output().unwrap();
        let text = String::from_utf8_lossy(&outline.stdout);
        assert!(text.contains("GET /api/tasks/"), "{text}");
        assert!(text.contains("GET /api/tasks/:id"), "{text}");
        assert!(text.contains("GET /api/\n"), "{text}");
        assert!(!text.contains("GET /api/tasks/ignored"), "{text}");
        assert!(!text.contains("-> GET /api/tasks"), "{text}");
    }
    fs::remove_dir_all(&tmp).ok();
}


#[test]
fn express_require_factory_resolves_its_router_mount() {
    let tmp = tempfile_dir("express_required_factory");
    fs::create_dir_all(tmp.join("routes")).unwrap();
    fs::write(tmp.join("server.js"), r#"const express = require('express')
const app = express()
require('./routes')(app)
"#).unwrap();
    fs::write(tmp.join("routes/index.js"), r#"const express = require('express')
const register = (app) => {
  const router = express.Router()
  router.post('/todos', handler)
  app.use('/api', router)
}
module.exports = register
"#).unwrap();
    fs::write(tmp.join("client.js"), "fetch('/api/todos', {method: 'POST'});\n").unwrap();
    let check = Command::new(bin()).current_dir(&tmp).arg("--check").output().unwrap();
    assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stdout));
    let find = Command::new(bin()).current_dir(&tmp)
        .args(["--find", "/api/todos", "--kind", "route", "--json"]).output().unwrap();
    let result: serde_json::Value = serde_json::from_slice(&find.stdout).unwrap();
    assert_eq!(result["routes"][0]["file"], "routes/index.js");
    assert_eq!(result["routes"][0]["line"], 4);
    assert_eq!(result["routes"][0]["path"], "/api/todos");
    fs::remove_dir_all(&tmp).ok();
}


#[test]
fn querylens_monorepo_nextjs_go_chi_sse_and_env_wiring() {
    let tmp = tempfile_dir("querylens-monorepo");
    fs::create_dir_all(tmp.join("apps/web/src/lib/api")).unwrap();
    fs::create_dir_all(tmp.join("server/internal/api")).unwrap();
    fs::create_dir_all(tmp.join("server/internal/config")).unwrap();

    fs::write(
        tmp.join("apps/web/next.config.ts"),
        r#"import type { NextConfig } from 'next';

const nextConfig: NextConfig = {
  async rewrites(): Promise<Array<{ source: string; destination: string }>> {
    return [
      {
        source: '/api/v1/:path*',
        destination: 'http://127.0.0.1:8080/api/v1/:path*',
      },
    ];
  },
};

export default nextConfig;
"#,
    )
    .unwrap();

    fs::write(
        tmp.join("apps/web/src/lib/api/client.ts"),
        r#"export async function listConnections() {
  return fetch('/api/v1/connections');
}

export async function runExplain(body: unknown) {
  return fetch('/api/v1/jobs/explain', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function subscribeJobEvents(id: string) {
  return new EventSource(`/api/v1/jobs/${id}/events`);
}
"#,
    )
    .unwrap();

    fs::write(tmp.join("server/go.mod"), "module example.com/querylens\n\ngo 1.23\n").unwrap();
    let router_path = tmp.join("server/internal/api/router.go");
    fs::write(
        &router_path,
        r#"package api

import (
	"net/http"
	"github.com/go-chi/chi/v5"
)

func NewRouter() chi.Router {
	r := chi.NewRouter()
	r.Route("/api/v1", func(r chi.Router) {
		r.Get("/connections", func(w http.ResponseWriter, r *http.Request) {})
		r.Post("/jobs/explain", func(w http.ResponseWriter, r *http.Request) {})
		r.Get("/jobs/{id}/events", func(w http.ResponseWriter, r *http.Request) {})
	})
	return r
}
"#,
    )
    .unwrap();

    fs::write(tmp.join(".env.example"), "QUERYLENS_ADDR=127.0.0.1:8080\nJOB_LIMIT=10\n").unwrap();
    fs::write(
        tmp.join("server/internal/config/config.go"),
        r#"package config

import "os"

func Addr() string {
	return os.Getenv("QUERYLENS_ADDR")
}

func readInt(fallback int, key string) int {
	if _, ok := os.LookupEnv(key); ok { return 0 }
	return fallback
}
"#,
    )
    .unwrap();
    fs::write(
        tmp.join("server/internal/config/load.go"),
        "package config\nvar limit = readInt(10, \"JOB_LIMIT\")\n",
    ).unwrap();
    fs::write(
        tmp.join("server/internal/config/load_test.go"),
        "package config_test\nvar limit = readInt(10, \"EXTERNAL_TEST\")\n",
    ).unwrap();

    let root = tmp.to_str().unwrap();
    let out = Command::new(bin())
        .args(["--root", root, "--check", "--json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    let res: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(res.get("unmapped_fetches").is_none(), "{res}");
    assert!(res.get("method_mismatches").is_none(), "{res}");
    assert!(res.get("unused_env_example").is_none(), "{res}");
    assert!(res.get("undeclared_env_reads").is_none(), "{res}");
    assert!(!stdout.contains("next.config.ts"), "{stdout}");

    let out = Command::new(bin())
        .args(["--root", root, "--find", "JOB_LIMIT", "--exact", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let res: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        res["env"]["JOB_LIMIT"]["reads"],
        serde_json::json!([{"file": "server/internal/config/load.go", "line": 2}]),
        "{res}"
    );

    // Flip SSE route from GET to POST to verify EventSource infers GET.
    fs::write(
        &router_path,
        r#"package api

import (
	"net/http"
	"github.com/go-chi/chi/v5"
)

func NewRouter() chi.Router {
	r := chi.NewRouter()
	r.Route("/api/v1", func(r chi.Router) {
		r.Get("/connections", func(w http.ResponseWriter, r *http.Request) {})
		r.Post("/jobs/explain", func(w http.ResponseWriter, r *http.Request) {})
		r.Post("/jobs/{id}/events", func(w http.ResponseWriter, r *http.Request) {})
	})
	return r
}
"#,
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", root, "--check", "--json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stdout}");
    let res: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let mismatches = res["method_mismatches"].as_array().unwrap();
    assert!(
        mismatches.iter().any(|m| m["norm"].as_str() == Some("/api/v1/jobs/{}/events")),
        "{res}"
    );
}


#[test]
fn nextjs_standalone_rewrites_marks_proxied_fetches() {
    let tmp = tempfile_dir("nextjs-rewrites");
    fs::create_dir_all(tmp.join("apps/web/src/lib/api")).unwrap();
    fs::write(
        tmp.join("apps/web/next.config.ts"),
        r#"export default {
  async rewrites() {
    return [
      { source: '/api/v1/:path*', destination: 'http://127.0.0.1:8080/api/v1/:path*' },
    ];
  },
};
"#,
    )
    .unwrap();
    fs::write(
        tmp.join("apps/web/src/lib/api/client.ts"),
        "export const health = () => fetch('/api/v1/health');\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    let res: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(res.get("unmapped_fetches").is_none(), "{res}");
    let proxied = res["proxied_fetches"].as_array().unwrap();
    assert!(
        proxied.iter().any(|p| p["raw"].as_str() == Some("/api/v1/health")),
        "{res}"
    );
}


#[test]
fn nextjs_rewrites_template_destination_and_inline_object_return_type() {
    let tmp = tempfile_dir("nextjs-rewrites-ts-inline");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::write(
        tmp.join("next.config.ts"),
        r#"const API_ORIGIN = process.env.API_ORIGIN || 'http://127.0.0.1:8080';

const nextConfig = {
  rewrites: (): { source: string; destination: string }[] => [
    {
      source: '/api/v1/:path*',
      destination: `${API_ORIGIN}/api/v1/:path*`,
    },
  ],
};

export default nextConfig;
"#,
    )
    .unwrap();
    fs::write(
        tmp.join("src/client.ts"),
        "export const list = () => fetch('/api/v1/connections');\n",
    )
    .unwrap();

    let root = tmp.to_str().unwrap();
    let out = Command::new(bin())
        .args(["--root", root, "--check", "--json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    let res: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(res.get("unmapped_fetches").is_none(), "{res}");
    assert!(res.get("unresolved_api_origins").is_none(), "{res}");
    let proxied = res["proxied_fetches"].as_array().unwrap();
    assert_eq!(proxied.len(), 1, "{res}");
    assert_eq!(proxied[0]["raw"], "/api/v1/connections", "{res}");
    assert!(!stdout.contains("next.config.ts"), "{stdout}");
}


#[test]
fn ts_generic_query_selector_dom_ref() {
    let tmp = tempfile_dir("ts-generic-qs");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::write(tmp.join("index.html"), "<html><body><canvas id=\"course-canvas\"></canvas></body></html>\n").unwrap();
    fs::write(
        tmp.join("src/main.ts"),
        "const c = document.querySelector<HTMLCanvasElement>('#course-canvas');\n\
         const m = document.querySelectorAll<HTMLDivElement>('#missing-el');\n\
         console.log(c, m);\n",
    )
    .unwrap();
    let root = tmp.to_str().unwrap();

    let out = Command::new(bin())
        .args(["--root", root, "--find", "#course-canvas", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let res: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let hits = res["dom_ids"]["course-canvas"].as_array().unwrap();
    assert!(hits.iter().any(|h| h["file"] == "src/main.ts"), "{res}");

    let chk_out = Command::new(bin())
        .args(["--root", root, "--check", "--json"])
        .output()
        .unwrap();
    let chk: serde_json::Value = serde_json::from_slice(&chk_out.stdout).unwrap();
    assert!(chk["missing_dom_ids"].get("missing-el").is_some(), "{chk}");
    assert!(chk["missing_dom_ids"].get("course-canvas").is_none(), "{chk}");
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn fastify_autoload_ignores_dts_before_picking_index() {
    let tmp = tempfile_dir("fastify-autoload-dts");
    fs::create_dir_all(tmp.join("routes/users")).unwrap();
    fs::create_dir_all(tmp.join("routes/items")).unwrap();
    fs::write(
        tmp.join("app.js"),
        concat!(
            "const Fastify = require('fastify');\n",
            "const AutoLoad = require('@fastify/autoload');\n",
            "const path = require('path');\n",
            "const app = Fastify();\n",
            "app.register(AutoLoad, { dir: path.join(__dirname, 'routes') });\n",
        ),
    )
    .unwrap();
    fs::write(tmp.join("routes/users/index.d.ts"), "export default function(f: any): Promise<void>;\n").unwrap();
    fs::write(
        tmp.join("routes/users/index.js"),
        "module.exports = async function (fastify) { fastify.get('/list', async () => []); };\n",
    )
    .unwrap();
    fs::write(tmp.join("routes/items/index.d.ts"), "export {};\n").unwrap();
    fs::write(
        tmp.join("routes/items/items.js"),
        "module.exports = async function (fastify) { fastify.get('/all', async () => []); };\n",
    )
    .unwrap();
    let root = tmp.to_str().unwrap();

    for (q, expected) in [("/users/list", "routes/users/index.js"), ("/items/all", "routes/items/items.js")] {
        let out = Command::new(bin()).args(["--root", root, "--find", q, "--json"]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let val: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let files: Vec<_> = val["routes"].as_array().unwrap().iter().filter_map(|r| r["file"].as_str()).collect();
        assert_eq!(files, vec![expected], "{q}: {val}");
    }
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn sveltekit_server_endpoints_and_wiring() {
    let tmp = tempfile_dir("sveltekit-routes");
    fs::create_dir_all(tmp.join("src/routes/(app)/api/orders/[id]")).unwrap();
    fs::create_dir_all(tmp.join("src/lib")).unwrap();
    fs::write(
        tmp.join("src/routes/(app)/api/orders/[id]/+server.ts"),
        "export async function GET() { return new Response('ok'); }\nexport const DELETE = async () => new Response('deleted');\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/lib/client.ts"),
        "export const loadOrder = (id: string) => fetch(`/api/orders/${id}`);\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/api/orders/42", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let routes = body["routes"].as_array().unwrap();
    assert!(routes.iter().any(|r| r["method"] == "GET" && r["path"] == "/api/orders/{id}"), "{body}");
    assert!(routes.iter().any(|r| r["method"] == "DELETE" && r["path"] == "/api/orders/{id}"), "{body}");

    let chk = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert!(chk.status.success(), "{}", String::from_utf8_lossy(&chk.stdout));

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn trpc_router_procedures_and_broken_client_call() {
    let tmp = tempfile_dir("trpc-wiring");
    fs::create_dir_all(tmp.join("src/server")).unwrap();
    fs::write(
        tmp.join("src/server/router.ts"),
        "import { initTRPC } from '@trpc/server';\nconst t = initTRPC.create();\nexport const appRouter = t.router({\n  user: t.router({\n    getById: t.procedure.query(() => ({ id: 1 })),\n    update: t.procedure.mutation(() => ({ ok: true })),\n  }),\n});\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/client.ts"),
        "export const good = () => trpc.user.getById.useQuery();\nexport const bad = () => trpc.user.missingProc.useMutation();\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/trpc/user.getById", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let routes = body["routes"].as_array().unwrap();
    assert!(routes.iter().any(|r| r["method"] == "GET" && r["path"] == "/trpc/user.getById"), "{body}");

    let chk = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(chk.status.code(), Some(1), "{}", String::from_utf8_lossy(&chk.stdout));
    let chk_body: serde_json::Value = serde_json::from_slice(&chk.stdout).unwrap();
    let issues = chk_body.to_string();
    assert!(issues.contains("/trpc/user.missingProc"), "{chk_body}");

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn js_double_quoted_relative_import_not_flagged_and_multiline_fn_enclosing() {
    let tmp = tempfile_dir("js-import-and-multiline");
    fs::create_dir_all(tmp.join("api")).unwrap();
    fs::write(tmp.join("api/client.js"), "export function ping() { return true; }\n").unwrap();
    fs::write(
        tmp.join("app.js"),
        "import api from \"./api/client\";\nfunction loadData(\n  id,\n  opts\n)\n{\n  return fetch(\"/api/items/\" + id, opts);\n}\nexport { api, loadData };\n",
    )
    .unwrap();
    let chk = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&chk.stdout).unwrap();
    let unmapped = body["unmapped_fetches"].as_array().cloned().unwrap_or_default();
    assert!(
        !unmapped.iter().any(|u| u["raw"].as_str().is_some_and(|r| r.contains("./api/client"))),
        "relative double-quoted import falsely flagged: {body}"
    );
    let find = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/api/items", "--kind", "caller", "--json"])
        .output()
        .unwrap();
    assert!(find.status.success(), "{find:?}");
    let fval: serde_json::Value = serde_json::from_slice(&find.stdout).unwrap();
    assert!(
        fval["fetches"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|c| c["fn"] == "loadData")),
        "{fval}"
    );
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn trpc_nested_inline_router_no_root_dup_and_ignores_comments() {
    let tmp = tempfile_dir("trpc-nested-no-dup");
    fs::create_dir_all(tmp.join("src/server")).unwrap();
    fs::write(
        tmp.join("src/server/router.ts"),
        "import { initTRPC } from '@trpc/server';\nconst t = initTRPC.create();\nexport const appRouter = t.router({\n  user: t.router({\n    getById: t.procedure.query(() => ({ id: 1 })),\n  }),\n});\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/client.ts"),
        "// trpc.ghost.list.useQuery();\nexport const ok = () => trpc.user.getById.useQuery();\nexport const dbCall = () => api.db.query('SELECT 1');\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/trpc/", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let paths: Vec<_> = body["routes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["path"].as_str())
        .collect();
    assert!(paths.contains(&"/trpc/user.getById"), "{body}");
    assert!(!paths.contains(&"/trpc/getById"), "spurious root route emitted: {body}");

    let chk = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert!(chk.status.success(), "{}", String::from_utf8_lossy(&chk.stdout));
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn sveltekit_rest_param_catch_all_matches_multilevel() {
    let tmp = tempfile_dir("sveltekit-catchall");
    fs::create_dir_all(tmp.join("src/routes/api/docs/[...rest]")).unwrap();
    fs::create_dir_all(tmp.join("src/lib")).unwrap();
    fs::write(
        tmp.join("src/routes/api/docs/[...rest]/+server.ts"),
        "export async function GET() { return new Response('doc'); }\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/lib/client.ts"),
        "export const load = () => fetch('/api/docs/a/b/c');\n",
    )
    .unwrap();
    let chk = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert!(chk.status.success(), "{}", String::from_utf8_lossy(&chk.stdout));
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn trpc_cross_file_composition_and_router_record() {
    let tmp = tempfile_dir("trpc-cross-file");
    fs::create_dir_all(tmp.join("src/server/routers")).unwrap();
    fs::create_dir_all(tmp.join("src/pages")).unwrap();
    fs::write(
        tmp.join("src/server/routers/post.ts"),
        "import type { TRPCRouterRecord } from '@trpc/server';\nimport { publicProcedure } from '../trpc';\n\n\
         export const postRouter = {\n  all: publicProcedure.query(() => []),\n  create: publicProcedure.mutation(() => ({ ok: true })),\n} satisfies TRPCRouterRecord;\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/server/routers/tag.ts"),
        "import { createTRPCRouter, publicProcedure } from '../trpc';\n\n\
         export const tagRouter = createTRPCRouter({\n  all: publicProcedure.query(() => []),\n});\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/server/routers/_app.ts"),
        "import { createTRPCRouter, publicProcedure } from '../trpc';\n\
         import { postRouter } from './post';\n\
         import { tagRouter } from '~/server/routers/tag';\n\n\
         export const appRouter = createTRPCRouter({\n  healthcheck: publicProcedure.query(() => 'ok'),\n  posts: postRouter,\n  tags: tagRouter,\n});\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/pages/index.tsx"),
        "export const page = () => {\n  const a = trpc.posts.all.queryOptions();\n  const b = trpc.posts.create.mutationOptions();\n  const c = trpc.tags.all.useQuery();\n  return [a, b, c];\n};\n",
    )
    .unwrap();

    let body: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", "/trpc/", "--kind", "route", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let paths: Vec<&str> = body["routes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["path"].as_str())
        .collect();
    assert!(paths.contains(&"/trpc/healthcheck"), "{body}");
    assert!(paths.contains(&"/trpc/posts.all"), "{body}");
    assert!(paths.contains(&"/trpc/posts.create"), "{body}");
    assert!(paths.contains(&"/trpc/tags.all"), "{body}");
    assert!(!paths.contains(&"/trpc/all"), "unprefixed child route leaked: {body}");

    let chk = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(chk.status.code(), Some(0), "{}", String::from_utf8_lossy(&chk.stdout));

    let outline = String::from_utf8(
        Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--outline", "src/server/routers/post.ts"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(outline.contains("GET /trpc/posts.all") && outline.contains("POST /trpc/posts.create"), "{outline}");
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn sveltekit_outline_includes_route_paths() {
    let tmp = tempfile_dir("sveltekit-outline");
    fs::create_dir_all(tmp.join("src/routes/api/feedbacks")).unwrap();
    fs::write(
        tmp.join("src/routes/api/feedbacks/+server.ts"),
        "export async function GET({ url }) { return new Response('ok'); }\n\
         export async function POST({ request }) { return new Response('ok'); }\n",
    )
    .unwrap();

    let outline = String::from_utf8(
        Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--outline", "src/routes/api/feedbacks/+server.ts"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(outline.contains("GET /api/feedbacks") && outline.contains("POST /api/feedbacks"), "{outline}");
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn trpc_handles_leading_dot_router_quoted_keys_mixed_imports_generics_and_cycles() {
    // Regression: `t.router({` at token index 2 previously underflowed `call_name_idx - 3`.
    let tmp_panic = tempfile_dir("trpc-leading-dot");
    fs::write(
        tmp_panic.join("router.ts"),
        "t.router({ ping: publicProcedure.query(() => 'ok') });\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp_panic.to_str().unwrap(), "--find", "/trpc/ping", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    fs::remove_dir_all(tmp_panic).unwrap();

    let tmp = tempfile_dir("trpc-edge-cases");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::write(
        tmp.join("src/sub.ts"),
        "import type { TRPCRouterRecord } from '@trpc/server';\n\
         export default {};\n\
         export const subRouter: Record<string, TRPCRouterRecord> = {\n\
           \"hello-world\": publicProcedure.query(() => 'hi'),\n\
         };\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/root.ts"),
        "import { initTRPC } from '@trpc/server';\n\
         import unusedDefault, { subRouter } from './sub';\n\
         const t = initTRPC.create();\n\
         export const appRouter = t.router({ sub: subRouter });\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/cycle.ts"),
        "import { initTRPC } from '@trpc/server';\n\
         const t = initTRPC.create();\n\
         export const aRouter = t.router({ ping: publicProcedure.query(() => 'a'), b: bRouter });\n\
         export const bRouter = t.router({ pong: publicProcedure.query(() => 'b'), a: aRouter });\n",
    )
    .unwrap();

    let body: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", "/trpc/", "--kind", "route", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let paths: Vec<&str> = body["routes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["path"].as_str())
        .collect();
    assert!(paths.contains(&"/trpc/sub.hello-world"), "missing unquoted mixed-import generic route: {paths:?}");
    assert!(paths.contains(&"/trpc/ping") || paths.contains(&"/trpc/b.pong"), "cyclic routers dropped: {paths:?}");
    assert!(paths.iter().any(|p| p.ends_with("ping")), "missing ping from cyclic router: {paths:?}");
    assert!(paths.iter().any(|p| p.ends_with("pong")), "missing pong from cyclic router: {paths:?}");
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn trpc_barrel_reexport_generic_call_and_shorthand_refs() {
    let tmp = tempfile_dir("trpc-barrel-generic-shorthand");
    fs::create_dir_all(tmp.join("src/routers")).unwrap();
    fs::write(
        tmp.join("src/routers/post.ts"),
        "import { initTRPC } from '@trpc/server';\n\
         const t = initTRPC.create();\n\
         export const postRouter = t.router<AppContext>({\n\
           list: t.procedure.query(() => []),\n\
         });\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/routers/auth.ts"),
        "import { initTRPC } from '@trpc/server';\n\
         const t = initTRPC.create();\n\
         export const authRouter = t.router({\n\
           me: t.procedure.query(() => ({})),\n\
         });\n",
    )
    .unwrap();
    // Barrel file with no router keyword: mixes `export *` and aliased named re-export.
    fs::write(
        tmp.join("src/routers/index.ts"),
        "export * from './post';\n\
         export { authRouter as sessionRouter } from './auth';\n",
    )
    .unwrap();
    // Root mounts via barrel import, generic router call, and shorthand property.
    fs::write(
        tmp.join("src/root.ts"),
        "import { initTRPC } from '@trpc/server';\n\
         import { postRouter, sessionRouter } from './routers';\n\
         const t = initTRPC.create();\n\
         export const appRouter = t.router<AppContext>({\n\
           postRouter,\n\
           session: sessionRouter,\n\
         });\n",
    )
    .unwrap();

    let body: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", "/trpc/", "--kind", "route", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let paths: Vec<&str> = body["routes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["path"].as_str())
        .collect();
    assert!(paths.contains(&"/trpc/postRouter.list"), "missing barrel+generic+shorthand route: {paths:?}");
    assert!(paths.contains(&"/trpc/session.me"), "missing aliased barrel route: {paths:?}");
    assert!(!paths.contains(&"/trpc/list"), "mounted postRouter leaked at root: {paths:?}");
    assert!(!paths.contains(&"/trpc/me"), "mounted authRouter leaked at root: {paths:?}");

    let outline = String::from_utf8(
        Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--outline", "src/routers/post.ts"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(outline.contains("/trpc/postRouter.list"), "outline missing generic router route: {outline}");
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn test_phase2_oxc_ts_outline_modern_syntax() {
    let tmp = tempfile_dir("phase2-oxc-ts");
    fs::write(
        tmp.join("modern.ts"),
        "export enum Status { Ok = 1, Fail = 2 }\n\
         export namespace Api {\n\
           export type Id = string;\n\
         }\n\
         export interface Item { id: Api.Id }\n\
         export const CONFIG = { url: `/v1/${`nested-${1}`}` } satisfies Record<string, string>;\n\
         export { Status as CurrentStatus } from './modern';\n\
         export function useItems<T extends Item = Item>(x: T): T {\n\
           using handle = { [Symbol.dispose]() {} };\n\
           return x;\n\
         }\n\
         @sealed\n\
         export class Store {\n\
           accessor count = 0;\n\
           @log\n\
           async load<T = string>(url: string): Promise<T> {\n\
             return Promise.resolve('' as T);\n\
           }\n\
         }\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--outline", "modern.ts", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout);
    for needle in ["Status", "Api", "Item", "CONFIG", "useItems", "Store", "count", "load"] {
        assert!(text.contains(needle), "missing {needle} in oxc TS outline: {text}");
    }

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn koa_rules_distinguish_registrations_from_http_clients_and_comments() {
    let root = tempfile_dir("koa-receivers");
    fs::write(
        root.join("koa.ts"),
        r#"import CustomRouter from '@koa/router';
import axios from 'axios';
const api = new CustomRouter();
api.get('/api/real', handle);
axios.get('/api/missing');
/*
api.get('/api/comment', handle);
*/
"#,
    )
    .unwrap();
    fs::write(
        root.join("legacy.cjs"),
        r#"const Router = require('koa-router');
const legacy = new Router();
legacy.get('/api/legacy', handle);
"#,
    )
    .unwrap();
    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--find", "/api/", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let paths: std::collections::BTreeSet<_> = body["routes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|route| route["path"].as_str())
        .collect();
    assert_eq!(
        paths,
        std::collections::BTreeSet::from(["/api/legacy", "/api/real"]),
        "{body}"
    );
    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        body["unmapped_fetches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["raw"] == "/api/missing"),
        "{body}"
    );
    fs::remove_dir_all(root).unwrap();
}


#[test]
fn built_in_js_route_rules_follow_call_structure_and_router_bindings() {
    let root = tempfile_dir("structured-js-routes");
    fs::write(
        root.join("koa.ts"),
        r#"import Router from '@koa/router';
import axios from 'axios';
const router = new Router();
router
    .post(
        '/api/koa-multiline', handle
    );
const registered = router.put('/api/koa-assigned', handle);
function setup() { router.delete('/api/koa-inline', handle); }
router.all(`/api/koa-static-template`, handle);
router.get('/api/koa-concat/' + name, handle);
axios.get('/api/koa-client', { timeout: 1000 });
"#,
    )
    .unwrap();
    fs::write(
        root.join("elysia.ts"),
        r#"import { Elysia as Server } from 'elysia';
import axios from 'axios';
const app = new Server()
    .get('/api/elysia-chain', wrap(handle));
app.post(/* path */ '/api/elysia-variable', handle);
/* app.get('/api/elysia-comment', handle); */
const text = "app.get('/api/elysia-string', handle)";
axios.get('/api/elysia-client', { timeout: 1000 });
app.get(`/api/elysia-dynamic/${name}`, handle);
app.get('/api/elysia-concat/' + name, handle);
"#,
    )
    .unwrap();

    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--find", "/api/", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let routes: std::collections::BTreeSet<_> = body["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|route| {
            (
                route["method"].as_str().unwrap(),
                route["path"].as_str().unwrap(),
                route["line"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        routes,
        std::collections::BTreeSet::from([
            ("ANY", "/api/koa-static-template", 10),
            ("DELETE", "/api/koa-inline", 9),
            ("GET", "/api/elysia-chain", 4),
            ("POST", "/api/elysia-variable", 5),
            ("POST", "/api/koa-multiline", 6),
            ("PUT", "/api/koa-assigned", 8),
        ]),
        "{body}"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn ts_outline_preserves_object_methods_and_js_urls_accept_unicode_spaces() {
    let root = tempfile_dir("ts-object-methods");
    fs::write(root.join("client.ts"), "export const client = {\n  fetchUsers() { return [] },\n  saveUser: (id: string) => id,\n};\nfetch('/api/'\u{00a0}+\u{feff}'users');\n").unwrap();
    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--outline", "client.ts", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    for (name, line) in [("fetchUsers", "2"), ("saveUser", "3")] {
        assert!(
            body["items"].as_array().unwrap().iter().any(|item| {
                item["kind"] == "method" && item["name"] == name && item["lines"] == line
            }),
            "{body}"
        );
    }
    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--find", "/api/", "--all", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["fetches"][0]["raw"], "/api/users", "{body}");
    fs::remove_dir_all(root).unwrap();
}


#[test]
fn trpc_directory_variant_import_prefixes_routes_and_rejects_unmapped() {
    let tmp = tempfile_dir("trpc-dir-variants");
    fs::create_dir_all(tmp.join("cli/template/extras/src/server/api/routers/post")).unwrap();
    fs::write(
        tmp.join("cli/template/extras/src/server/api/root.ts"),
        "import { postRouter } from '~/server/api/routers/post';\n\
         import { createTRPCRouter } from '~/server/api/trpc';\n\
         export const appRouter = createTRPCRouter({\n\
           post: postRouter,\n\
         });\n",
    )
    .unwrap();
    fs::write(
        tmp.join("cli/template/extras/src/server/api/routers/post/base.ts"),
        "import { createTRPCRouter, publicProcedure } from '~/server/api/trpc';\n\
         export const postRouter = createTRPCRouter({\n\
           hello: publicProcedure.query(() => ({ greeting: 'hi' })),\n\
         });\n",
    )
    .unwrap();
    fs::write(
        tmp.join("cli/template/extras/src/server/api/routers/post/with-prisma.ts"),
        "import { createTRPCRouter, publicProcedure } from '~/server/api/trpc';\n\
         export const postRouter = createTRPCRouter({\n\
           create: publicProcedure.mutation(() => ({ ok: true })),\n\
         });\n",
    )
    .unwrap();
    fs::write(
        tmp.join("cli/template/extras/src/client.ts"),
        "export const ok = (api: any) => api.post.hello.useQuery();\n\
         export const ok2 = (api: any) => api.post.create.useMutation();\n",
    )
    .unwrap();

    let find = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/trpc/post.hello", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(find.status.success(), "{find:?}");
    let find_body: serde_json::Value = serde_json::from_slice(&find.stdout).unwrap();
    assert!(
        find_body["routes"].as_array().unwrap().iter().any(|r| r["path"] == "/trpc/post.hello"),
        "missing prefixed variant route: {find_body}"
    );

    let chk_ok = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(chk_ok.status.code(), Some(0), "{}", String::from_utf8_lossy(&chk_ok.stdout));

    fs::write(
        tmp.join("cli/template/extras/src/bad_client.ts"),
        "export const bad = (api: any) => api.post.nonexistent.useQuery();\n",
    )
    .unwrap();
    let chk_bad = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(chk_bad.status.code(), Some(1), "{}", String::from_utf8_lossy(&chk_bad.stdout));
    let bad_body: serde_json::Value = serde_json::from_slice(&chk_bad.stdout).unwrap();
    assert!(
        bad_body["unmapped_fetches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["norm"] == "/trpc/post.nonexistent"),
        "expected unmapped /trpc/post.nonexistent: {bad_body}"
    );

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn trpc_fetch_request_handler_endpoint_avoids_false_positive() {
    let tmp = tempfile_dir("trpc-handler-endpoint");
    fs::create_dir_all(tmp.join("src/app/api/trpc/[trpc]")).unwrap();
    fs::write(
        tmp.join("src/app/api/trpc/[trpc]/route.ts"),
        "import { fetchRequestHandler } from '@trpc/server/adapters/fetch';\n\
         const handler = (req: Request) =>\n\
           fetchRequestHandler({\n\
             endpoint: '/api/trpc',\n\
             req,\n\
           });\n\
         export { handler as GET, handler as POST };\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/trpc.ts"),
        "import { httpBatchStreamLink } from '@trpc/client';\n\
         export const link = httpBatchStreamLink({ url: getBaseUrl() + '/api/trpc' });\n",
    )
    .unwrap();

    let chk = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(chk.status.code(), Some(0), "{}", String::from_utf8_lossy(&chk.stdout));
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn js_find_caller_matches_service_method_calls_not_plain_property_access() {
    let tmp = tempfile_dir("js-service-caller");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::write(
        tmp.join("src/api.service.js"),
        "export const ArticlesService = {\n\
           query(type, params) { return ApiService.get('articles', params); },\n\
           baseUrl: '/articles',\n\
         };\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/home.js"),
        "import { ArticlesService } from './api.service';\n\
         export async function load() { return ArticlesService.query('all', {}); }\n\
         export const maybe = () => ArticlesService?.query('feed', {});\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/meta.js"),
        "import { ArticlesService } from './api.service';\n\
         export const endpoint = ArticlesService.baseUrl;\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "ArticlesService", "--kind", "caller", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let calls = body["js"]["calls"].as_array().unwrap();
    assert!(
        calls.iter().any(|c| c["file"] == "src/home.js" && c["line"] == 2),
        "expected method call at src/home.js:2: {body}"
    );
    assert!(
        calls.iter().any(|c| c["file"] == "src/home.js" && c["line"] == 3),
        "expected optional-chain method call at src/home.js:3: {body}"
    );
    assert!(
        !calls.iter().any(|c| c["file"] == "src/meta.js"),
        "plain property access should not be reported as caller: {body}"
    );
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn non_request_config_and_docs_refs_are_ignored_while_real_fetch_fails() {
    let tmp = tempfile_dir("js-non-request-refs");
    fs::create_dir_all(tmp.join("docs/.vitepress")).unwrap();
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::write(
        tmp.join("src/swagger.ts"),
        "await fastify.register(fastifySwaggerUi, {\n\
           routePrefix: '/api/docs'\n\
         });\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/auth.ts"),
        "req.url = `/api/auth/mcp/authorize${qs ? `?${qs}` : ''}`;\n\
         const authorizeUrl = new URL('/api/auth/mcp/authorize', authServerUrl);\n",
    )
    .unwrap();
    fs::write(
        tmp.join("docs/.vitepress/config.mts"),
        "export default { nav: [{ text: 'API Reference', link: '/api/', activeMatch: '^/api/' }] };\n",
    )
    .unwrap();

    let chk_ok = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(chk_ok.status.code(), Some(0), "{}", String::from_utf8_lossy(&chk_ok.stdout));

    fs::write(tmp.join("src/real.ts"), "export const run = () => fetch('/api/missing');\n").unwrap();
    let chk_bad = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(chk_bad.status.code(), Some(1), "{}", String::from_utf8_lossy(&chk_bad.stdout));
    let body: serde_json::Value = serde_json::from_slice(&chk_bad.stdout).unwrap();
    let unmapped = body["unmapped_fetches"].as_array().unwrap();
    assert_eq!(unmapped.len(), 1, "expected only real fetch: {body}");
    assert_eq!(unmapped[0]["raw"], "/api/missing");
    fs::remove_dir_all(tmp).unwrap();
}
