use std::fs;
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_codemap-lint")
}

#[test]
fn version_prints_crate_version() {
    let out = Command::new(bin()).arg("--version").output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.trim(), concat!("codemap-lint ", env!("CARGO_PKG_VERSION")));
}

#[test]
fn traces_chi_route_in_both_directions() {
    let tmp = tempfile_dir("chi-both");
    for directory in ["api", "scanner", "other", "web"] {
        fs::create_dir_all(tmp.join(directory)).unwrap();
    }
    fs::write(tmp.join("go.mod"), "module example.com/project\n").unwrap();
    fs::write(tmp.join("api/router.go"), r#"package api
import (
    "github.com/go-chi/chi/v5"
    scans "example.com/project/scanner"
)
type Server struct { scanner *scans.Service }
func Router() chi.Router {
    s := &Server{}
    r := chi.NewRouter()
    r.Route("/api", func(r chi.Router) {
        r.With(guard).Post("/scan", s.handleScan)
    })
    return r
}
"#).unwrap();
    fs::write(tmp.join("api/handlers.go"), "package api\nfunc (s *Server) handleScan() {\n    s.scanner.Scan()\n}\n").unwrap();
    for directory in ["scanner", "other"] {
        fs::write(tmp.join(directory).join("service.go"), format!(
            "package {directory}\ntype Service struct{{}}\nfunc (*Service) Scan() {{}}\n"
        )).unwrap();
    }
    fs::write(tmp.join("web/client.ts"), r#"export function scanProjectSql() {
    return fetch("/api/scan", { method: "POST" });
}
"#).unwrap();
    fs::write(tmp.join("web/view.tsx"), r#"import { scanProjectSql } from "./client";
export function ProjectScanner() {
    const handleScan = () => { scanProjectSql(); };
    const unrelated = () => { /* scanProjectSql(); */ };
    return <button onClick={handleScan}>Scan</button>;
}
"#).unwrap();

    let root = tmp.to_str().unwrap();
    let out = Command::new(bin())
        .args(["--root", root, "--trace", "/api/scan", "--direction", "both", "--depth", "2", "--json"])
        .output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let trace: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(trace["direction"], "both", "{trace}");
    let handlers = trace["chains"][0]["children"].as_array().unwrap();
    assert_eq!(handlers.len(), 1, "{trace}");
    let handler = &handlers[0];
    assert_eq!(handler["label"], "Server.handleScan", "{trace}");
    assert_eq!(handler["file"], "api/handlers.go", "{trace}");
    assert_eq!(handler["line"], 2, "{trace}");
    let services = handler["children"].as_array().unwrap();
    assert_eq!(services.len(), 1, "{trace}");
    assert_eq!(services[0]["label"], "Service.Scan", "{trace}");
    assert_eq!(services[0]["file"], "scanner/service.go", "{trace}");
    assert_eq!(services[0]["line"], 3, "{trace}");
    let clients = trace["upstream_chains"][0]["children"].as_array().unwrap();
    assert_eq!(clients.len(), 1, "{trace}");
    assert_eq!(clients[0]["label"], "scanProjectSql", "{trace}");
    let views = clients[0]["children"].as_array().unwrap();
    assert_eq!(views.len(), 1, "{trace}");
    assert_eq!(views[0]["label"], "handleScan", "{trace}");

    let out = Command::new(bin())
        .args([
            "--root", root, "--trace", views[0]["node"].as_str().unwrap(),
            "--to", services[0]["node"].as_str().unwrap(), "--json",
        ])
        .output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let path: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let kinds: Vec<_> = path["path"].as_array().unwrap().iter().map(|edge| edge["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["calls", "fetches", "handles", "calls"], "{path}");

    fs::write(
        tmp.join("web/view.templ"),
        "templ View() { <button hx-post=\"/api/scan\">Scan</button> }\n",
    ).unwrap();
    for (path, hooks) in [
        (".", &["POST /api/scan", "hx-post -> POST /api/scan"][..]),
        ("api/router.go", &["POST /api/scan"]),
        ("web/view.templ", &["hx-post -> POST /api/scan"]),
    ] {
        let result = Command::new(bin())
            .args(["--root", root, "--outline", path])
            .output().unwrap();
        assert!(result.status.success(), "{result:?}");
        let outline = String::from_utf8(result.stdout).unwrap();
        for hook in hooks {
            assert!(outline.contains(&format!("  {hook}\n")), "{outline}");
        }
    }
}

#[test]
fn check_reports_unmapped_fetch_and_missing_dom_id() {
    let tmp = tempfile_dir("check");
    fs::write(
        tmp.join("server.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n@app.get(\"/api/ping\")\ndef ping():\n    return {}\n@app.get(\"/api/orders\")\ndef orders():\n    return {}\n",
    )
    .unwrap();
    fs::create_dir_all(tmp.join("static")).unwrap();
    fs::write(tmp.join("static/app.js"), "fetch('/api/ping');\nfetch('/api/missing');\ndocument.getElementById('ghost');\n").unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--full"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains("/api/missing"), "{stdout}");
    assert!(stdout.contains("#ghost"), "{stdout}");
    assert!(stdout.contains("2 route paths, 1/2 requests matched by path"), "{stdout}");
}

#[test]
fn compact_check_is_default_and_full_aliases_restore_the_report() {
    let tmp = tempfile_dir("compact-check");
    let root = tmp.to_str().unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(bin()).args(["--root", root]).args(args).output().unwrap();
        (out.status.code(), String::from_utf8(out.stdout).unwrap())
    };
    fs::create_dir_all(tmp.join("static")).unwrap();
    fs::write(
        tmp.join("server.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/ping')\ndef ping():\n    return {}\n",
    ).unwrap();
    fs::write(tmp.join("static/index.html"), "<button id='save'>Save</button>\n").unwrap();
    fs::write(tmp.join("static/app.js"), "fetch('/api/ping');\n").unwrap();

    let clean = regex::Regex::new(r"\AOK \(3 files, 0 issues, \d+ms\)\n\z").unwrap();
    for args in [&[][..], &["--check"], &["--check", "--compact"]] {
        let (code, text) = run(args);
        assert_eq!(code, Some(0), "{text}");
        assert!(clean.is_match(&text), "{text}");
    }

    fs::write(tmp.join("static/index.html"), "<button id='save' onclick='saveOrder()'>Save</button>\n").unwrap();
    fs::write(tmp.join("static/app.js"), "fetch('/api/v2/save', {method: 'POST'});\n").unwrap();
    let fail = regex::Regex::new(r"^FAIL \(2 issues, \d+ms\)$").unwrap();
    for args in [&["--check"][..], &["--check", "--compact"]] {
        let (code, text) = run(args);
        assert_eq!(code, Some(1), "{text}");
        let mut lines = text.lines();
        assert!(fail.is_match(lines.next().unwrap()), "{text}");
        assert_eq!(lines.collect::<Vec<_>>(), [
            "[DOM->JS] static/index.html:1 saveOrder() (no handler)",
            "[JS->API] static/app.js:1 POST /api/v2/save (no matching route)",
        ]);
    }
    let full = run(&["--check", "--full"]);
    assert_eq!(full.0, Some(1));
    assert!(full.1.contains("missing_onclick_handlers:\n"), "{full:?}");
    assert!(full.1.contains("API coverage:"), "{full:?}");
    assert_eq!(full, run(&["--check", "-v"]));
    assert_eq!(full, run(&["--check", "--verbose"]));
    assert_eq!(full, run(&["--check", "--full", "--compact"]));
    assert_eq!(run(&["--check", "--json"]), run(&["--check", "--json", "--full", "--compact"]));
}

#[test]
fn compact_outline_groups_routes_and_dom_hooks_by_file() {
    let tmp = tempfile_dir("compact-outline");
    let root = tmp.to_str().unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(bin()).args(["--root", root, "--outline", "."]).args(args).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    fs::create_dir_all(tmp.join("app/api")).unwrap();
    fs::create_dir_all(tmp.join("static")).unwrap();
    fs::write(tmp.join("app/api/orders.py"), r#"from fastapi import FastAPI
app = FastAPI()
BATCH_SIZE = 4

@app.post("/orders")
def create_order():
    """Create an order."""
    bus.emit("order.created")
    if other_condition:
        bus.emit("order.created")
        def never_called():
            bus.emit("other.event")
    later = lambda: bus.emit("also.ignored")

@app.get("/orders/{id}")
def get_order(id: int):
    return {}
"#).unwrap();
    fs::write(tmp.join("static/orders.js"), r#"// Example: fetch('/not-a-request');
document.querySelector('#submit-order').addEventListener('click', () => {
    return fetch('/orders', { method: 'POST' });
});
fetch('/health');
"#).unwrap();

    let expected = concat!(
        "app/api/orders.py:\n",
        "  POST /orders -> create_order() [emits: order.created]\n",
        "  GET /orders/{id} -> get_order(id: int)\n",
        "static/orders.js:\n",
        "  #submit-order -> POST /orders\n",
        "  -> GET /health\n",
    );
    for args in [&[][..], &["--compact"], &["--detail", "docs"]] {
        assert_eq!(run(args), expected);
    }
    let full = run(&["--full", "--detail", "docs"]);
    assert!(full.contains("## app/api/orders.py ("), "{full}");
    assert!(full.contains("# Create an order."), "{full}");
    assert_eq!(full, run(&["--verbose", "--detail", "docs"]));
    assert_eq!(full, run(&["-v", "--detail", "docs"]));
    assert_eq!(run(&["--json"]), run(&["--json", "--compact", "--full"]));
}

#[test]
fn compact_outline_keeps_inline_requests_and_unicode_listener_links() {
    let tmp = tempfile_dir("compact-inline-requests");
    fs::write(tmp.join("server.js"), concat!(
        "const express = require('express');\nconst app = express();\n",
        "/* ไทย */ app.get('/api/route', () => fetch('/api/upstream'));\n",
        "const ไทย = 1; fetch('/api/report/' + orderId);\n",
    )).unwrap();
    let listener = concat!(
        "const label = \"a\u{2028}b\"; ",
        "document.querySelector(\"#save\").addEventListener(\"click\", () => fetch(\"/api/orders\"));",
    );
    fs::write(tmp.join("client.js"), format!("{listener}\n")).unwrap();
    fs::write(tmp.join("client.vue"), format!("<script>{listener}</script>\n")).unwrap();
    for (file, expected) in [
        ("server.js", "server.js:\n  GET /api/route\n  -> GET /api/upstream\n  -> GET /api/report/{}\n"),
        ("client.js", "client.js:\n  #save -> GET /api/orders\n"),
        ("client.vue", "client.vue:\n  #save -> GET /api/orders\n"),
    ] {
        let out = Command::new(bin()).arg("--root").arg(&tmp).args(["--outline", file]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
    }
}

#[test]
fn outline_budget_degrades_to_bridges_then_summary() {
    let tmp = tempfile_dir("outline-budget");
    let root = tmp.to_str().unwrap();
    fs::create_dir_all(tmp.join("static")).unwrap();
    fs::write(tmp.join("api.py"), r#"from fastapi import FastAPI
app = FastAPI()

@app.post("/api/orders")
def create_order():
    """Create an order and notify other components."""
    bus.emit("order.created")

def prepare_internal_order_validation_before_export():
    pass

def serialize_internal_order_details_for_background_processing():
    pass
"#).unwrap();
    fs::write(tmp.join("internal.py"), "def transform_order_into_internal_representation():\n    pass\n").unwrap();
    fs::write(tmp.join("static/orders.js"), concat!(
        "document.querySelector('#save-order').addEventListener('click', ",
        "() => fetch('/api/orders', { method: 'POST' }));\n",
    )).unwrap();
    fs::write(tmp.join("static/página.html"), "<button id=\"save-order\">Save</button>\n").unwrap();
    let run = |flags: &[&str]| {
        let output = Command::new(bin()).args(["--root", root, "--outline"]).args(flags).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let compact = run(&[]);
    let full_flags = ["--full", "--detail", "docs"];
    let full = run(&full_flags);
    let compact_budget = (compact.chars().count() / 4).to_string();
    let full_budget = (full.chars().count() / 4).to_string();
    assert_eq!(run(&["--budget", &compact_budget]), compact);
    assert_eq!(run(&["--full", "--detail", "docs", "--budget", &full_budget]), full);

    let bridges = concat!(
        "api.py:\n  POST /api/orders -> create_order() [emits: order.created]\n",
        "static/orders.js:\n  #save-order -> POST /api/orders\n",
        "static/página.html:\n  #save-order\n",
    );
    let summary_prefix = "3 files, 3 bridges\napi.py\nstatic/orders.js\n";
    let summary = format!("{summary_prefix}static/página.html\n");
    for (budget, level, body, flags) in [
        (93, 0, compact.as_str(), full_flags.as_slice()),
        (47, 1, bridges, &[]),
        (47, 1, bridges, &full_flags),
        (46, 2, summary.as_str(), &[]),
        (24, 2, summary.as_str(), &[]),
        (22, 2, summary_prefix, &[]),
        (8, 2, "", &[]),
        (0, 2, "", &[]),
    ] {
        let actual = run(&[flags, &["--budget", &budget.to_string()]].concat());
        let used = actual.chars().count() / 4;
        assert_eq!(actual, format!("{body}... [budget: {used}/{budget} tok, level: {level}]\n"));
        if budget == 0 {
            assert_eq!(used, 8);
        } else {
            assert!(used <= budget);
        }
    }
    let limited = run(&["--limit", "1", "--budget", "30"]);
    assert!(limited.contains("+3 files (--all)]"), "{limited}");
    assert!(limited.chars().count() / 4 <= 30);
    assert_eq!(
        run(&["--limit", "1", "--budget", "8"]),
        "... [budget: 8/8 tok, level: 2]\n",
    );
    for flags in [
        &["--check", "--budget", "40"][..],
        &["--outline", "--json", "--budget", "40"],
        &["--outline", "--budget", "-1"],
        &["--check-docs", "--outline", "--budget", "40"],
    ] {
        let result = Command::new(bin()).args(["--root", root]).args(flags).output().unwrap();
        assert_eq!(result.status.code(), Some(2));
    }
}

#[test]
fn compact_check_counts_strict_findings() {
    let tmp = tempfile_dir("compact-check-strict");
    fs::write(tmp.join(".env.example"), "UNUSED=1\n").unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--strict"])
        .output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.starts_with("FAIL (1 issue, "), "{text}");
    assert!(text.ends_with("[CODE->ENV] UNUSED (unused declaration)\n"), "{text}");
}

#[test]
fn fastapi_finds_routes_in_router_factories() {
    let tmp = tempfile_dir("router-factories");
    fs::write(
        tmp.join("server.py"),
        r#"from fastapi import APIRouter

router = APIRouter(prefix="/api/global")

@router.get("/status")
def global_status():
    return {}

def build_feed_router():
    router = APIRouter(prefix="/api/feed")

    @router.get("/health")
    async def feed_health():
        return {}

    return router

async def build_admin_router():
    router: APIRouter = APIRouter(prefix="/api/admin")

    @router.post("/status")
    def admin_status():
        return {}

    return router
"#,
    )
    .unwrap();
    fs::create_dir_all(tmp.join("static")).unwrap();
    fs::write(
        tmp.join("static/app.js"),
        "fetch('/api/global/status');\nfetch('/api/feed/health');\nfetch('/api/admin/status', {method: 'POST'});\n",
    )
    .unwrap();

    let root = tmp.to_str().unwrap();
    let out = Command::new(bin())
        .args(["--root", root, "--find", "/api/feed/health", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["routes"][0]["path"], "/api/feed/health", "{result}");
    assert_eq!(result["fetches"][0]["route_trace"]["status"], "matched", "{result}");

    let out = Command::new(bin())
        .args(["--root", root, "--check", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["coverage"]["route_paths"], 3, "{result}");
    assert_eq!(result["coverage"]["matched_paths"], 3, "{result}");
    assert_eq!(result["coverage"]["checked_requests"], 3, "{result}");
}

#[test]
fn fastapi_resolves_settings_and_factory_mount_prefixes() {
    let tmp = tempfile_dir("fastapi_static_prefixes");
    fs::create_dir_all(tmp.join("backend/app")).unwrap();
    fs::write(tmp.join("backend/app/settings.py"), r#"class Settings:
    API_PREFIX: str = "/api"

def get_settings() -> Settings:
    return settings_for_current_environment()
"#).unwrap();
    fs::write(tmp.join("backend/app/routes.py"), r#"from fastapi import APIRouter
def make_router(*, prefix="/device"):
    api = APIRouter(prefix=prefix)
    @api.get("/{id}")
    def get_device(id): pass
    return api
"#).unwrap();
    fs::write(tmp.join("backend/app/main.py"), r#"from fastapi import FastAPI, APIRouter
from app.routes import make_router as device_router
from app.settings import get_settings

app = FastAPI()
parent = APIRouter(prefix="/v1")
parent.include_router(device_router())

def configure():
    settings = get_settings()
    app.include_router(parent, prefix=settings.API_PREFIX)

app.include_router(device_router(prefix="/unit"), prefix="/v2")
"#).unwrap();
    fs::write(tmp.join("index.html"), concat!(
        "<button hx-get=\"/api/v1/device/{{ device.id }}\">Default</button>\n",
        "<button hx-get=\"/v2/unit/42\">Override</button>\n",
    )).unwrap();
    let check = Command::new(bin()).current_dir(&tmp).arg("--check").output().unwrap();
    assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stdout));
    let found = Command::new(bin()).current_dir(&tmp)
        .args(["--find", "/api/v1/device/42", "--kind", "route", "--json"]).output().unwrap();
    let result: serde_json::Value = serde_json::from_slice(&found.stdout).unwrap();
    assert_eq!(result["routes"][0]["path"], "/api/v1/device/{id}");
    assert_eq!(result["routes"][0]["line"], 4);
    for style in ["--compact", "--full"] {
        let outline = Command::new(bin()).current_dir(&tmp)
            .args(["--outline", "backend/app/routes.py", style]).output().unwrap();
        let text = String::from_utf8_lossy(&outline.stdout);
        assert!(text.contains("GET /api/v1/device/{id}"), "{text}");
        assert!(text.contains("GET /v2/unit/{id}"), "{text}");
        assert!(!text.contains("GET /{id}"), "{text}");
    }
    fs::remove_dir_all(&tmp).ok();
}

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
fn find_preserves_thai_and_reports_python_attribute_assignments() {
    let tmp = tempfile_dir("python-find");
    fs::write(
        tmp.join("app.py"),
        "message = 'รายการ root\\nถัดไป'\nrunner.BOT_MODE = 'save'\nmode = runner.BOT_MODE\n",
    )
    .unwrap();

    let root = tmp.to_str().unwrap();
    let out = Command::new(bin())
        .args(["--root", root, "--find", "root"])
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.contains(r#"รายการ root\nถัดไป"#), "{stdout}");

    let out = Command::new(bin())
        .args(["--root", root, "--find", "BOT_MODE", "--exact", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["python"]["attrs"][0]["line"], 2, "{result}");
    assert_eq!(result["python"]["const_refs"][0]["line"], 3, "{result}");
}

fn tempfile_dir(test: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("codemap-lint-test-{}-{test}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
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
fn outline_sql_extracts_ddl_items() {
    let tmp = tempfile_dir("outline-sql");
    let sql_dir = tmp.join("server/internal/storage/migrations");
    fs::create_dir_all(&sql_dir).unwrap();
    let rel = "server/internal/storage/migrations/001_init.sql";
    fs::write(
        tmp.join(rel),
        r#"-- Initial schema
/* Multi-line
   comment */
CREATE TABLE IF NOT EXISTS connections (
    id TEXT PRIMARY KEY,
    note TEXT DEFAULT 'CREATE TABLE fake;'
);

CREATE INDEX idx_runs_created ON runs(created_at);

CREATE VIEW v_recent_runs AS
SELECT id, created_at
FROM runs;

CREATE TRIGGER trg_runs_touch
AFTER INSERT ON runs
BEGIN
    UPDATE runs SET updated_at = CURRENT_TIMESTAMP WHERE id = NEW.id;
END;

ALTER TABLE runs ADD COLUMN summary TEXT;
"#,
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--outline", rel, "--json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    let res: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(res.get("parser_fallback").is_none(), "{res}");
    let items = res["items"].as_array().unwrap();
    assert_eq!(items.len(), 5, "{res}");
    assert_eq!(items[0]["kind"], "table");
    assert_eq!(items[0]["name"], "connections");
    assert_eq!(items[0]["lines"], "4-7");
    assert_eq!(items[1]["kind"], "index");
    assert_eq!(items[1]["name"], "idx_runs_created");
    assert_eq!(items[2]["kind"], "view");
    assert_eq!(items[2]["name"], "v_recent_runs");
    assert_eq!(items[3]["kind"], "trigger");
    assert_eq!(items[3]["name"], "trg_runs_touch");
    assert_eq!(items[3]["lines"], "15-19");
    assert_eq!(items[4]["kind"], "alter");
    assert_eq!(items[4]["name"], "runs");
}

#[test]
fn sql_command_extracts_across_languages_and_filters() {
    let tmp = tempfile_dir("sql-extract");
    fs::create_dir_all(tmp.join("migrations")).unwrap();
    fs::create_dir_all(tmp.join("server")).unwrap();
    fs::create_dir_all(tmp.join("apps/web")).unwrap();
    fs::create_dir_all(tmp.join("scripts")).unwrap();
    fs::create_dir_all(tmp.join("jvm")).unwrap();

    fs::write(
        tmp.join("migrations/001_init.sql"),
        "CREATE TABLE connections (id TEXT PRIMARY KEY, name TEXT);\nCREATE INDEX idx_conn ON connections(name);\n",
    )
    .unwrap();
    fs::write(
        tmp.join("server/repo.go"),
        r#"package repo

const label = "select an option from the menu"

const getConn = `SELECT id, name FROM connections WHERE id = ?`
"#,
    )
    .unwrap();
    fs::write(
        tmp.join("apps/web/query.ts"),
        "export const q = (runId: string) => `SELECT id FROM runs WHERE id = ${runId}`;\n",
    )
    .unwrap();
    fs::write(
        tmp.join("scripts/audit.py"),
        r#"'''SELECT * FROM ignored'''

def log_audit(run_id):
    ins = "INSERT INTO audit_events (id) VALUES (%s)"
    rem = f"DELETE FROM runs WHERE id = {run_id}"
    return ins, rem
"#,
    )
    .unwrap();
    fs::write(
        tmp.join("jvm/MerchantRepo.java"),
        "class MerchantRepo {\n    String Q = \"\"\"SELECT id FROM merchants WHERE active = 1\"\"\";\n}\n",
    )
    .unwrap();

    let root = tmp.to_str().unwrap();

    // JSON mode with no filter
    let out = Command::new(bin())
        .args(["--root", root, "--sql", "--json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    let res: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(res["total"], 7, "{res}");
    assert_eq!(res["by_lang"]["sql"], 2, "{res}");
    assert_eq!(res["by_lang"]["go"], 1, "{res}");
    assert_eq!(res["by_lang"]["ts"], 1, "{res}");
    assert_eq!(res["by_lang"]["python"], 2, "{res}");
    assert_eq!(res["by_lang"]["java"], 1, "{res}");
    assert!(!stdout.contains("select an option from the menu"), "{stdout}");
    assert!(!stdout.contains("ignored"), "{stdout}");

    let items = res["items"].as_array().unwrap();
    let ts_item = items.iter().find(|i| i["lang"] == "ts").unwrap();
    assert_eq!(ts_item["dynamic"], true, "{ts_item}");
    let py_insert = items.iter().find(|i| i["lang"] == "python" && i["kind"] == "insert").unwrap();
    assert_eq!(py_insert["dynamic"], false, "{py_insert}");
    let py_delete = items.iter().find(|i| i["lang"] == "python" && i["kind"] == "delete").unwrap();
    assert_eq!(py_delete["dynamic"], true, "{py_delete}");
    let go_item = items.iter().find(|i| i["lang"] == "go").unwrap();
    assert_eq!(go_item["dynamic"], false, "{go_item}");
    let java_item = items.iter().find(|i| i["lang"] == "java").unwrap();
    assert_eq!(java_item["dynamic"], false, "{java_item}");

    // Filter mode
    let out = Command::new(bin())
        .args(["--root", root, "--sql", "merchants", "--json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    let res: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(res["total"], 1, "{res}");
    assert_eq!(res["items"][0]["lang"], "java", "{res}");

    // Text mode
    let out = Command::new(bin())
        .args(["--root", root, "--sql"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.contains("# sql: 7 statement(s)"), "{stdout}");
    assert!(stdout.contains("[select|go]"), "{stdout}");
    assert!(stdout.contains("[ddl|sql]"), "{stdout}");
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
fn sql_parser_handles_leading_comments_replace_view_trigger_case_and_explain_options() {
    let tmp = tempfile_dir("sql-edge-cases");
    fs::create_dir_all(tmp.join("db")).unwrap();
    fs::create_dir_all(tmp.join("py")).unwrap();
    fs::create_dir_all(tmp.join("kt")).unwrap();

    fs::write(
        tmp.join("db/002_edges.sql"),
        r#"-- Header comment for accounts
CREATE TABLE accounts (
  id INTEGER PRIMARY KEY,
  status TEXT
);

CREATE OR REPLACE VIEW v_active_accounts AS
SELECT id FROM accounts WHERE status = 'active';

CREATE TRIGGER trg_account_status
AFTER UPDATE ON accounts
BEGIN
  UPDATE accounts
  SET status = CASE WHEN NEW.status IS NULL THEN 'pending' ELSE NEW.status END
  WHERE id = NEW.id;
END;

EXPLAIN (ANALYZE, FORMAT JSON) SELECT id FROM accounts;
"#,
    )
    .unwrap();
    fs::write(
        tmp.join("py/q.py"),
        r#"def queries(tbl, row_id):
    p = "SELECT id FROM accounts WHERE id = %s"
    d = "SELECT id FROM %s WHERE id = 1" % tbl
    return p, d
"#,
    )
    .unwrap();
    fs::write(
        tmp.join("kt/Repo.kt"),
        r#"class Repo {
    val pg = "SELECT id FROM accounts WHERE id = $1"
    fun dyn(table: String) = "SELECT id FROM $table WHERE id = 1"
}
"#,
    )
    .unwrap();

    let root = tmp.to_str().unwrap();

    // Outline checks
    let out = Command::new(bin())
        .args(["--root", root, "--outline", "db/002_edges.sql", "--json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    let res: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let items = res["items"].as_array().unwrap();
    assert_eq!(items.len(), 3, "{res}");
    assert_eq!(items[0]["kind"], "table");
    assert_eq!(items[0]["name"], "accounts");
    assert_eq!(items[0]["lines"], "2-5");
    assert_eq!(items[1]["kind"], "view");
    assert_eq!(items[1]["name"], "v_active_accounts");
    assert_eq!(items[2]["kind"], "trigger");
    assert_eq!(items[2]["name"], "trg_account_status");
    assert_eq!(items[2]["lines"], "10-16");

    // --sql checks
    let out = Command::new(bin())
        .args(["--root", root, "--sql", "--json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    let res: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let sql_items = res["items"].as_array().unwrap();

    let accounts_ddl = sql_items
        .iter()
        .find(|i| i["lang"] == "sql" && i["sql"].as_str().unwrap().starts_with("CREATE TABLE accounts"))
        .unwrap();
    assert_eq!(accounts_ddl["line"], 2, "{accounts_ddl}");

    let trigger_ddl = sql_items
        .iter()
        .find(|i| i["lang"] == "sql" && i["sql"].as_str().unwrap().starts_with("CREATE TRIGGER trg_account_status"))
        .unwrap();
    assert_eq!(trigger_ddl["line"], 10, "{trigger_ddl}");
    assert_eq!(trigger_ddl["end_line"], 16, "{trigger_ddl}");

    let explain = sql_items.iter().find(|i| i["kind"] == "explain").unwrap();
    assert_eq!(explain["line"], 18, "{explain}");

    let py_items: Vec<_> = sql_items.iter().filter(|i| i["lang"] == "python").collect();
    assert_eq!(py_items.len(), 2, "{res}");
    let py_param = py_items.iter().find(|i| i["sql"].as_str().unwrap().contains("= %s")).unwrap();
    assert_eq!(py_param["dynamic"], false, "{py_param}");
    let py_fmt = py_items.iter().find(|i| i["sql"].as_str().unwrap().contains("FROM %s")).unwrap();
    assert_eq!(py_fmt["dynamic"], true, "{py_fmt}");

    let kt_items: Vec<_> = sql_items.iter().filter(|i| i["lang"] == "kotlin").collect();
    assert_eq!(kt_items.len(), 2, "{res}");
    let kt_pg = kt_items.iter().find(|i| i["sql"].as_str().unwrap().contains("$1")).unwrap();
    assert_eq!(kt_pg["dynamic"], false, "{kt_pg}");
    let kt_dyn = kt_items.iter().find(|i| i["sql"].as_str().unwrap().contains("$table")).unwrap();
    assert_eq!(kt_dyn["dynamic"], true, "{kt_dyn}");
}

#[test]
fn sql_inventory_splits_mysql_delimiters_and_classifies_queries() {
    let tmp = tempfile_dir("mysql-delimiters");
    fs::write(tmp.join("schema.sql"), r#"-- Migration
CREATE TABLE items (a INT);
DELIMITER $$
CREATE PROCEDURE fill_items()
BEGIN
  INSERT INTO items VALUES (1);
END$$
DELIMITER ;
# Scan the inserted values
SELECT a FROM items;
INSERT INTO items VALUES ('it\'s; still one value');
ANALYZE TABLE items;
KILL QUERY 123;
"#).unwrap();
    fs::write(tmp.join("transactions.go"), r#"package db
const single = "START TRANSACTION READ ONLY"
const combined = "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY"
const label = "Start transaction processing now"
"#).unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--sql", "--all", "--json"])
        .output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let res: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let items = res["items"].as_array().unwrap();
    assert_eq!(items.iter().map(|item| item["kind"].as_str().unwrap()).collect::<Vec<_>>(),
        ["ddl", "ddl", "select", "insert", "analyze", "kill", "transaction", "transaction"], "{res}");
    assert_eq!(items[1]["line"], 4, "{res}");
    assert_eq!(items[1]["end_line"], 7, "{res}");
    assert!(items[1]["sql"].as_str().unwrap().ends_with("END"), "{res}");
    assert_eq!(items[2]["line"], 10, "{res}");
}

#[test]
fn explain_config_rejects_sql_flag() {
    let tmp = tempfile_dir("explain-config-sql");
    let root = tmp.to_str().unwrap();
    let out = Command::new(bin())
        .args(["--root", root, "--explain-config", "--sql"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn docs_respect_excludes_and_forwarded_go_routers() {
    let tmp = tempfile_dir("docs-excludes");
    fs::create_dir_all(tmp.join("legacy")).unwrap();
    fs::write(
        tmp.join(".codemap.toml"),
        "[project]\nexclude = [\"legacy/\", \"**/generated_?.go\"]\n",
    ).unwrap();
    let source = r#"package main
import "github.com/gin-gonic/gin"
func main() {
    app := gin.New()
    attach(app)
}
func attach(r *gin.Engine) { r.GET("/api/ready", handler) }
"#;
    fs::write(tmp.join("main.go"), source).unwrap();
    fs::write(tmp.join("legacy/main.go"), source.replace("ready", "legacy")).unwrap();
    fs::write(tmp.join("generated_1.go"), source.replace("ready", "generated")).unwrap();
    fs::write(
        tmp.join("routes.md"),
        "`/api/ready`\n`/api/legacy`\n`/api/generated`\n`main.go`\n`unknownHelper()`\n",
    ).unwrap();

    let out = Command::new(bin())
        .arg("--root").arg(&tmp)
        .args(["--check-docs", "routes.md", "--json"])
        .output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let missing: Vec<_> = result["missing"].as_array().unwrap().iter()
        .map(|item| item["token"].as_str().unwrap()).collect();
    assert_eq!(missing, ["/api/legacy", "/api/generated", "unknownHelper()"]);
}

#[test]
fn parallel_go_preserves_router_factories_and_order() {
    let tmp = tempfile_dir("parallel-go");
    fs::write(tmp.join("factory.go"), r#"package main
import "github.com/gin-gonic/gin"
func NewRouter() *gin.Engine { return gin.New() }
"#).unwrap();
    fs::write(tmp.join("main.go"), r#"package main
func main() {
    r := NewRouter()
    r.GET("/api/one", handler)
}
"#).unwrap();
    let run = || {
        let out = Command::new(bin()).arg("--root").arg(&tmp)
            .args(["--find", "/api/one", "--kind", "route", "--json"])
            .output().unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let expected = run();
    assert_eq!(expected["routes"].as_array().unwrap().len(), 1);
    for index in 0..12 {
        fs::write(tmp.join(format!("file{index}.go")), format!("package main\n// {}\n", "x".repeat(12000))).unwrap();
    }
    assert_eq!(run(), expected);
}

#[test]
fn js_cache_reuses_tokens_and_recovers_from_corruption_and_edits() {
    let tmp = tempfile_dir("cache-edits");
    let cache = tmp.join(".cache");
    let file = tmp.join("client.ts");
    fs::write(&file, "const sql = 'SELECT * FROM one'").unwrap();
    let run = || {
        let out = Command::new(bin()).arg("--root").arg(&tmp)
            .arg("--parse-cache").arg(&cache)
            .args(["--sql", "--all", "--json"])
            .output().unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let first = run();
    let entry = fs::read_dir(&cache).unwrap().next().unwrap().unwrap().path();
    let modified = fs::metadata(&entry).unwrap().modified().unwrap();
    assert_eq!(run(), first);
    assert_eq!(fs::metadata(&entry).unwrap().modified().unwrap(), modified);
    fs::write(&entry, "invalid").unwrap();
    assert_eq!(run(), first);
    fs::write(&file, "const sql = 'SELECT * FROM two'").unwrap();
    assert_ne!(run(), first);
}

fn git_cmd(root: &std::path::Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&status.stderr)
    );
}

#[cfg(unix)]
#[test]
fn outline_diff_preserves_whitespace_in_git_paths() {
    let repo = tempfile_dir("outline-diff-whitespace").join("repo ");
    let project = repo.join("child");
    fs::create_dir_all(&project).unwrap();
    git_cmd(&repo, &["init"]);
    let name = "api\rfile.py";
    let verify = |symbol: &str| {
        fs::write(project.join(name), format!("def {symbol}(): pass\n")).unwrap();
        let out = Command::new(bin()).arg("--root").arg(&project)
            .args(["--outline", "--diff", "--json"]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let files = report["files"].as_array().unwrap();
        assert_eq!(files.len(), 1, "{report}");
        assert_eq!(files[0]["file"], name, "{report}");
        assert_eq!(files[0]["items"][0]["name"], symbol, "{report}");
    };
    verify("first");
    git_cmd(&repo, &["add", "."]);
    git_cmd(&repo, &["commit", "-m", "initial"]);
    verify("second");
    let out = Command::new(bin()).arg("--root").arg(&project)
        .args(["--outline", "--diff"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "api\\rfile.py:\n  second()\n");
}

#[test]
fn outline_diff_keeps_changed_files_and_only_their_counterparts() {
    let tmp = tempfile_dir("outline-diff-real-git");
    let root = tmp.join("repo");
    fs::create_dir_all(root.join("api")).unwrap();
    fs::create_dir_all(root.join("web")).unwrap();
    git_cmd(&root, &["init", "-b", "main"]);
    for (path, text) in [
        ("api/orders.py", "from fastapi import FastAPI\napp = FastAPI()\n@app.get(\"/api/orders/{id}\")\ndef get_order(id):\n    pass\n"),
        ("web/orders.js", "fetch('/api/orders/42');\n"),
        ("web/controls.ts", "document.querySelector('#save');\n"),
        ("web/style.css", "#save { color: red; }\n"),
        ("web/events.js", "bus.subscribe('order.created', refresh);\n"),
        ("health.py", "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/health')\ndef healthy():\n    return {}\n"),
        ("web/unrelated.js", "fetch('/api/unrelated');\n"),
    ] {
        fs::write(root.join(path), text).unwrap();
    }
    git_cmd(&root, &["add", "."]);
    git_cmd(&root, &["commit", "-m", "initial"]);

    // Modify api/orders.py and stage new files so they appear in diff against main.
    for (path, text) in [
        ("api/orders.py", "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/orders/{id}')\ndef get_order(id):\n    bus.emit('order.created')\n"),
        ("web/page.html", "<button id='save'>Save</button>\n"),
        ("notes.md", "Changed with the feature.\n"),
        ("web/changed.js", "fetch('/health');\n"),
    ] {
        fs::write(root.join(path), text).unwrap();
    }
    git_cmd(&root, &["add", "web/page.html", "notes.md", "web/changed.js"]);
    let run = |args: &[&str]| {
        let out = Command::new(bin()).arg("--root").arg(&root).args(args).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let expected = [
        "api/orders.py", "notes.md", "web/changed.js", "web/page.html", "health.py",
        "web/controls.ts", "web/events.js", "web/orders.js", "web/style.css",
    ];
    for (args, full) in [
        (&["--outline", "--diff", "main"][..], false),
        (&["--outline", "--diff", "main", "--full"], true),
    ] {
        let report = run(args);
        let files: Vec<_> = if full {
            report.lines().filter_map(|line| line.strip_prefix("## ").and_then(|line| line.rsplit_once(" (")).map(|(path, _)| path)).collect()
        } else {
            report.lines().filter(|line| !line.starts_with(' ')).filter_map(|line| line.strip_suffix(':')).collect()
        };
        assert_eq!(files, expected, "{report}");
    }
    let json: serde_json::Value = serde_json::from_str(&run(&["--outline", "api", "--diff", "main", "--json"])).unwrap();
    let files: Vec<_> = json["files"].as_array().unwrap().iter().map(|entry| entry["file"].as_str().unwrap()).collect();
    assert_eq!(files, ["api/orders.py", "web/events.js", "web/orders.js"]);
    let compact = run(&["--outline", "--diff", "main"]);
    let budget = (compact.chars().count() / 4 + 10).to_string();
    let report = run(&["--outline", "--diff", "main", "--full", "--budget", &budget]);
    assert!(report.starts_with(&compact) && report.ends_with("level: 0]\n"), "{report}");
}

#[test]
fn outline_diff_keeps_optional_event_counterparts() {
    let root = tempfile_dir("outline-diff-optional-events");
    git_cmd(&root, &["init"]);
    for (file, text) in [
        ("publisher.ts", "bus.publish('order.closed');\n"),
        ("old-listener.ts", "bus?.subscribe?.('order.closed', refresh);\n"),
        ("listener.py", "bus.subscribe(\"\\x6frder.\" \"opened\", refresh)\n"),
        ("same-role.js", "bus.publish('order.closed');\n"),
        ("unrelated.js", "bus.subscribe?.('order.unrelated', refresh);\n"),
    ] {
        fs::write(root.join(file), text).unwrap();
    }
    git_cmd(&root, &["add", "."]);
    git_cmd(&root, &["commit", "-m", "initial"]);
    fs::write(root.join("publisher.ts"), "bus.publish?.<Order>('order.opened');\n").unwrap();

    for format in [None, Some("--full")] {
        let out = Command::new(bin())
            .arg("--root").arg(&root)
            .args(["--outline", "--diff"]).args(format)
            .output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        for name in ["publisher.ts", "old-listener.ts", "listener.py"] {
            assert!(text.contains(name), "{format:?} missing {name}: {text}");
        }
        for name in ["same-role.js", "unrelated.js"] {
            assert!(!text.contains(name), "{format:?} included {name}: {text}");
        }
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn check_diff_reports_affected_issues_from_deleted_git_files() {
    let root = tempfile_dir("check-diff-deleted");
    git_cmd(&root, &["init"]);
    for (path, text) in [
        ("api.py", "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/orders/{id}')\ndef get_order(id):\n    return {}\n"),
        ("old page.html", "<button id='save'>Save</button>\n"),
        ("handlers.js", "function saveOrder() {}\n"),
        ("client.js", "fetch('/api/orders/42');\nfetch('/api/unrelated');\ndocument.getElementById('save');\ndocument.getElementById('other-missing');\n"),
        ("index.html", "<button onclick='saveOrder()'>Save</button>\n"),
        (".codemap.toml", "[docs]\nfiles = ['README.md']\n"),
        ("README.md", "Call `/api/orders/42`. Ignore `/api/unrelated` for this test.\n"),
    ] {
        fs::write(root.join(path), text).unwrap();
    }
    git_cmd(&root, &["add", "."]);
    git_cmd(&root, &["commit", "-m", "initial"]);
    git_cmd(&root, &["rm", "--", "api.py", "old page.html", "handlers.js"]);
    fs::write(root.join("new.js"), "fetch('/api/new-broken');\n").unwrap();

    for (args, marker) in [
        (&["--check", "--diff"][..], "[DOC]"),
        (&["--check", "--diff", "--full"], "doc_issues:"),
    ] {
        let out = Command::new(bin()).arg("--root").arg(&root).args(args).output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(out.status.code(), Some(1), "{text}");
        for expected in ["/api/orders/42", "client.js:3", "saveOrder", "index.html:1", "/api/new-broken", "README.md:1", marker] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(!text.contains("/api/unrelated"), "{text}");
        assert!(!text.contains("other-missing"), "{text}");
    }
    let out = Command::new(bin()).arg("--root").arg(&root)
        .args(["--outline", "--diff", "--limit", "1", "--json"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let files = json["files"].as_array().unwrap();
    let deleted: Vec<_> = files.iter().filter(|entry| entry["deleted"] == true)
        .map(|entry| entry["file"].as_str().unwrap()).collect();
    assert_eq!(deleted, ["api.py", "handlers.js", "old page.html"]);
    assert!(files.iter().any(|entry| entry["file"] == "new.js"), "{json}");

    let out = Command::new(bin()).arg("--root").arg(&root)
        .args(["--outline", "./old page.html", "--diff", "--json"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let files: Vec<_> = json["files"].as_array().unwrap().iter().map(|entry| entry["file"].as_str().unwrap()).collect();
    assert_eq!(files, ["old page.html", "client.js"]);
}

#[test]
fn check_diff_clean_scope_and_git_unavailable() {
    let root = tempfile_dir("check-diff-unavailable");
    fs::write(root.join("client.js"), "fetch('/api/unrelated');\n").unwrap();
    for args in [&["--outline", "--diff"][..], &["--check", "--diff", "--full"]] {
        let out = Command::new(bin()).arg("--root").arg(&root).args(args).env("PATH", &root).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{err}");
        assert!(out.stdout.is_empty(), "{out:?}");
        assert!(err.contains("warning:") && err.contains("git unavailable"), "{err}");
    }
    git_cmd(&root, &["init"]);
    git_cmd(&root, &["add", "."]);
    git_cmd(&root, &["commit", "-m", "initial"]);
    fs::write(root.join("notes.txt"), "Unrelated change\n").unwrap();
    for args in [&["--check", "--diff"][..], &["--check", "--diff", "--full"]] {
        let out = Command::new(bin()).arg("--root").arg(&root).args(args).output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(out.status.success(), "{text}");
        assert!(text.starts_with("OK ("), "{text}");
        assert!(!text.contains("/api/unrelated"), "{text}");
    }
}

#[test]
fn diff_blast_radius_hub_detection_sql_and_errors() {
    let tmp = tempfile_dir("diff-blast-radius");
    // Non-git error
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--diff", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let ng: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(ng["scan_coverage"]["status"], "unavailable", "{ng}");
    assert_eq!(ng["scan_coverage"]["reason"], "git_unavailable", "{ng}");

    let out_txt = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--diff"])
        .output()
        .unwrap();
    assert_eq!(out_txt.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out_txt.stdout).contains("Coverage: unavailable (git_unavailable)"));

    // explain-config conflict
    let conflict = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--explain-config", "--diff"])
        .output()
        .unwrap();
    assert_eq!(conflict.status.code(), Some(2));

    git_cmd(&tmp, &["init"]);
    fs::write(
        tmp.join("server.py"),
        r#"from fastapi import FastAPI
app = FastAPI()

def shared_helper():
    return {"ok": True}

@app.get("/api/items")
def get_items():
    return shared_helper()

@app.get("/api/legacy")
def legacy():
    return {"old": True}
"#,
    )
    .unwrap();
    fs::write(
        tmp.join("client.js"),
        "export function loadItems() { return fetch('/api/items'); }\nexport function loadLegacy() { return fetch('/api/legacy'); }\n",
    )
    .unwrap();
    for idx in 1..=3 {
        fs::write(
            tmp.join(format!("svc{idx}.py")),
            format!("from server import shared_helper\ndef run_{idx}():\n    return shared_helper()\n"),
        )
        .unwrap();
    }
    git_cmd(&tmp, &["add", "."]);
    git_cmd(&tmp, &["commit", "-m", "initial"]);

    // Flag injection and invalid ref
    let bad_flag = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--diff=-p", "--json"])
        .output()
        .unwrap();
    assert_eq!(bad_flag.status.code(), Some(1));
    let bad_flag_json: serde_json::Value = serde_json::from_slice(&bad_flag.stdout).unwrap();
    assert_eq!(bad_flag_json["scan_coverage"]["reason"], "invalid_git_ref", "{bad_flag_json}");

    let bad_ref = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--diff", "nonexistent-ref-xyz", "--json"])
        .output()
        .unwrap();
    assert_eq!(bad_ref.status.code(), Some(1));
    let bad_ref_json: serde_json::Value = serde_json::from_slice(&bad_ref.stdout).unwrap();
    assert_eq!(bad_ref_json["scan_coverage"]["reason"], "invalid_git_ref", "{bad_ref_json}");

    // Modify server.py (drop /api/legacy, add SQL) and add untracked notes.py
    fs::write(
        tmp.join("server.py"),
        r#"from fastapi import FastAPI
app = FastAPI()

def shared_helper():
    return {"ok": True}

@app.get("/api/items")
def get_items():
    sql = "SELECT id FROM items WHERE active = 1"
    return shared_helper()
"#,
    )
    .unwrap();
    fs::write(tmp.join("notes.py"), "def extra():\n    return 1\n").unwrap();

    let diff_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--diff", "--json"])
        .output()
        .unwrap();
    assert!(diff_out.status.success(), "{diff_out:?}");
    let data: serde_json::Value = serde_json::from_slice(&diff_out.stdout).unwrap();
    assert_eq!(data["ref"], "HEAD", "{data}");
    assert_eq!(data["scan_coverage"]["status"], "complete", "{data}");
    assert_eq!(data["routes_in_changed"][0]["path"], "/api/items", "{data}");
    assert_eq!(data["impacted_callers"][0]["file"], "client.js", "{data}");
    assert_eq!(data["impacted_callers"][0]["in_changed_file"], false, "{data}");
    assert_eq!(data["sql_in_changed"][0]["kind"], "select", "{data}");
    assert_eq!(data["wiring_errors"]["unmapped_fetches"][0]["raw"], "/api/legacy", "{data}");
    assert!(data["wiring_error_count"].as_u64().unwrap() >= 1, "{data}");

    let cg = data["call_graph_impact"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["file"] == "server.py")
        .unwrap();
    assert_eq!(cg["hub"], true, "{cg}");
    let deps: Vec<&str> = cg["external_dependents"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    for expected in ["client.js", "svc1.py", "svc2.py", "svc3.py"] {
        assert!(deps.contains(&expected), "missing {expected} in {deps:?}");
    }

    let strict_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--diff", "--strict", "--json"])
        .output()
        .unwrap();
    assert_eq!(strict_out.status.code(), Some(1));

    let txt_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--diff"])
        .output()
        .unwrap();
    let txt = String::from_utf8(txt_out.stdout).unwrap();
    assert!(txt_out.status.success(), "{txt}");
    assert!(txt.contains("# diff: 2 changed file(s) (vs HEAD)"), "{txt}");
    assert!(txt.contains("[HUB: threshold 3+]"), "{txt}");
    assert!(txt.contains("Coverage: complete"), "{txt}");
    assert!(txt.contains("Next: codemap-lint --trace /api/items --direction both --depth 2"), "{txt}");

    git_cmd(&tmp, &["add", "."]);
    git_cmd(&tmp, &["commit", "-m", "drop legacy route"]);
    let ref_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--diff", "HEAD~1", "--json"])
        .output()
        .unwrap();
    assert!(ref_out.status.success(), "{ref_out:?}");
    let ref_data: serde_json::Value = serde_json::from_slice(&ref_out.stdout).unwrap();
    assert_eq!(ref_data["ref"], "HEAD~1", "{ref_data}");
    assert_eq!(ref_data["changed_files"].as_array().unwrap().len(), 2, "{ref_data}");
}

#[test]
fn scan_coverage_partial_and_text_hints() {
    let tmp = tempfile_dir("coverage-partial");
    fs::write(tmp.join(".codemap.toml"), "[project]\nmax_file_bytes = 200\n").unwrap();
    fs::write(tmp.join("big.py"), format!("x = '{}'\n", "a".repeat(400))).unwrap();
    fs::write(tmp.join("broken.py"), "from fastapi import FastAPI\n@app.get('/x')\ndef broken(:\n    pass\n").unwrap();
    fs::write(tmp.join("client.js"), "import axios from 'axios';\naxios.get('/api/x', {baseURL: host});\n").unwrap();
    fs::write(tmp.join("repo.py"), "def get_row(name):\n    q = f'SELECT * FROM users WHERE name = {name}'\n    return q\n").unwrap();

    let root = tmp.to_str().unwrap();
    let chk_out = Command::new(bin()).args(["--root", root, "--check", "--json"]).output().unwrap();
    assert!(chk_out.status.success());
    let chk: serde_json::Value = serde_json::from_slice(&chk_out.stdout).unwrap();
    assert_eq!(chk["scan_coverage"]["status"], "partial", "{chk}");
    let codes: Vec<&str> = chk["scan_coverage"]["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|g| g["code"].as_str())
        .collect();
    assert!(codes.contains(&"skipped_oversized"), "{codes:?}");
    assert!(codes.contains(&"unresolved_origins"), "{codes:?}");

    let chk_txt = String::from_utf8(Command::new(bin()).args(["--root", root, "--check", "--full"]).output().unwrap().stdout).unwrap();
    assert!(chk_txt.contains("Coverage: partial ("), "{chk_txt}");
    assert!(chk_txt.contains("Next: codemap-lint --doctor"), "{chk_txt}");

    let q_txt = String::from_utf8(Command::new(bin()).args(["--root", root, "--check", "--full", "-q"]).output().unwrap().stdout).unwrap();
    assert!(!q_txt.contains("Coverage:"), "{q_txt}");
    assert!(!q_txt.contains("Next:"), "{q_txt}");

    let q_json: serde_json::Value = serde_json::from_slice(&Command::new(bin()).args(["--root", root, "--check", "-q", "--json"]).output().unwrap().stdout).unwrap();
    assert!(q_json.get("scan_coverage").is_none(), "{q_json}");

    let sql_json: serde_json::Value = serde_json::from_slice(&Command::new(bin()).args(["--root", root, "--sql", "--json"]).output().unwrap().stdout).unwrap();
    assert_eq!(sql_json["scan_coverage"]["status"], "partial", "{sql_json}");
    let sql_txt = String::from_utf8(Command::new(bin()).args(["--root", root, "--sql"]).output().unwrap().stdout).unwrap();
    assert!(sql_txt.contains("Coverage: partial ("), "{sql_txt}");
    assert!(sql_txt.contains("Next: codemap-lint --sql --all --json"), "{sql_txt}");

    let doc_json: serde_json::Value = serde_json::from_slice(&Command::new(bin()).args(["--root", root, "--doctor", "--json"]).output().unwrap().stdout).unwrap();
    assert_eq!(doc_json["scan_coverage"]["status"], "partial", "{doc_json}");
    let doc_txt = String::from_utf8(Command::new(bin()).args(["--root", root, "--doctor"]).output().unwrap().stdout).unwrap();
    assert!(doc_txt.contains("Coverage: partial ("), "{doc_txt}");
    assert!(doc_txt.contains("skipped_oversized"), "{doc_txt}");

    let find_json: serde_json::Value = serde_json::from_slice(&Command::new(bin()).args(["--root", root, "--find", "get_row", "--json"]).output().unwrap().stdout).unwrap();
    assert_eq!(find_json["scan_coverage"]["status"], "partial", "{find_json}");
    let find_txt = String::from_utf8(Command::new(bin()).args(["--root", root, "--find", "get_row"]).output().unwrap().stdout).unwrap();
    assert!(find_txt.contains("Coverage: partial ("), "{find_txt}");

    let tr_json: serde_json::Value = serde_json::from_slice(&Command::new(bin()).args(["--root", root, "--trace", "get_row", "--json"]).output().unwrap().stdout).unwrap();
    assert_eq!(tr_json["scan_coverage"]["status"], "partial", "{tr_json}");
    let tr_txt = String::from_utf8(Command::new(bin()).args(["--root", root, "--trace", "get_row"]).output().unwrap().stdout).unwrap();
    assert!(tr_txt.contains("Coverage: partial ("), "{tr_txt}");
    assert!(tr_txt.contains("Next: codemap-lint --trace get_row --direction both --depth 4"), "{tr_txt}");
}

#[test]
fn diff_go_hub_wrapper_and_method_aware_dependents() {
    let tmp = tempfile_dir("diff-go-hub");
    git_cmd(&tmp, &["init"]);
    fs::write(tmp.join("go.mod"), "module example.com/app\n\ngo 1.22\n").unwrap();
    fs::write(tmp.join("helper.go"), "package main\nfunc CoreHelper() int { return 1 }\n").unwrap();
    for name in ["a", "b", "c"] {
        fs::write(
            tmp.join(format!("{name}.go")),
            format!("package main\nfunc Call{}() int {{ return CoreHelper() }}\n", name.to_uppercase()),
        )
        .unwrap();
    }
    git_cmd(&tmp, &["add", "."]);
    git_cmd(&tmp, &["commit", "-m", "init"]);
    fs::write(tmp.join("helper.go"), "package main\nfunc CoreHelper() int { return 2 }\n").unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--diff", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let cg = &data["call_graph_impact"][0];
    assert_eq!(cg["file"], "helper.go", "{data}");
    assert_eq!(cg["hub"], true, "{data}");
    assert_eq!(cg["external_dependents"], serde_json::json!(["a.go", "b.go", "c.go"]), "{data}");

    let tmp2 = tempfile_dir("diff-wrapper-method");
    git_cmd(&tmp2, &["init"]);
    fs::write(
        tmp2.join(".codemap.toml"),
        "[[wrappers.http]]\nmodule = \"http.js\"\nsymbol = \"req\"\nmethod_arg = 0\npath_arg = 1\n",
    )
    .unwrap();
    fs::write(tmp2.join("http.js"), "export function req(m, p) { return fetch(p, { method: m }); }\n").unwrap();
    fs::write(tmp2.join("client.js"), "import { req } from \"./http.js\";\nexport function go(p) { return req(\"GET\", p); }\n").unwrap();
    fs::write(tmp2.join("get_items.py"), "from fastapi import FastAPI\napp = FastAPI()\n@app.get(\"/api/items\")\ndef list_items(): return []\n").unwrap();
    fs::write(tmp2.join("post_items.py"), "from fastapi import FastAPI\napp = FastAPI()\n@app.post(\"/api/items\")\ndef create_item(): return {}\n").unwrap();
    fs::write(tmp2.join("ui.js"), "export function save() { return fetch(\"/api/items\", { method: \"POST\" }); }\n").unwrap();
    git_cmd(&tmp2, &["add", "."]);
    git_cmd(&tmp2, &["commit", "-m", "init"]);

    fs::write(tmp2.join("client.js"), "import { req } from \"./http.js\";\nexport function go(p) { return req(\"POST\", p); }\n").unwrap();
    fs::write(tmp2.join("get_items.py"), "from fastapi import FastAPI\napp = FastAPI()\n@app.get(\"/api/items\")\ndef list_items(): return [1]\n").unwrap();
    fs::write(tmp2.join("post_items.py"), "from fastapi import FastAPI\napp = FastAPI()\n@app.post(\"/api/items\")\ndef create_item(): return {\"ok\": 1}\n").unwrap();

    let out2 = Command::new(bin())
        .args(["--root", tmp2.to_str().unwrap(), "--diff", "--json"])
        .output()
        .unwrap();
    assert!(out2.status.success(), "{out2:?}");
    let d2: serde_json::Value = serde_json::from_slice(&out2.stdout).unwrap();
    assert_eq!(d2["calls_in_changed"][0]["status"], "unresolved_wrapper", "{d2}");
    assert_eq!(d2["calls_in_changed"][0]["wrapper"], "req", "{d2}");
    assert_eq!(d2["calls_in_changed"][0]["unresolved_arguments"], serde_json::json!(["path"]), "{d2}");
    let cg_arr = d2["call_graph_impact"].as_array().unwrap();
    assert_eq!(cg_arr.len(), 1, "{d2}");
    assert_eq!(cg_arr[0]["file"], "post_items.py", "{d2}");
    assert_eq!(cg_arr[0]["external_dependents"], serde_json::json!(["ui.js"]), "{d2}");

    let txt2 = String::from_utf8(
        Command::new(bin()).args(["--root", tmp2.to_str().unwrap(), "--diff"]).output().unwrap().stdout,
    )
    .unwrap();
    assert!(txt2.contains("POST req() -> client.js:2 [unresolved_wrapper]"), "{txt2}");
}

#[test]
fn trace_depth_hint_doctor_relative_diag_and_in_root_cache() {
    let tmp = tempfile_dir("misc-fixes");
    fs::write(tmp.join("app.py"), "def alpha():\n    return 1\ndef beta():\n    return 2\n").unwrap();
    let root = tmp.to_str().unwrap();

    let tr = Command::new(bin())
        .args(["--root", root, "--trace", "alpha", "--to", "beta", "--depth", "8"])
        .output()
        .unwrap();
    assert_eq!(tr.status.code(), Some(1));
    let tr_txt = String::from_utf8(tr.stdout).unwrap();
    assert!(tr_txt.contains("Next: codemap-lint --trace alpha --direction both --depth 10"), "{tr_txt}");
    let tr_json: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", root, "--trace", "alpha", "--to", "beta", "--depth", "8", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(tr_json.get("max_depth").is_none(), "{tr_json}");

    // In-root --parse-cache does not inflate files_scanned
    let pc = tmp.join(".codemap-cache");
    let _ = Command::new(bin())
        .args(["--root", root, "--parse-cache", pc.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    let d1: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", root, "--parse-cache", pc.to_str().unwrap(), "--doctor", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_eq!(d1["scan_coverage"]["files_scanned"], 1, "{d1}");

    // --doctor normalizes diagnostic paths relative to root
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked_tmp = tempfile_dir("doctor-rel-diag");
        let app = locked_tmp.join("app.py");
        fs::write(&app, "from fastapi import FastAPI\n").unwrap();
        fs::set_permissions(&app, fs::Permissions::from_mode(0o000)).unwrap();
        let doc_out = Command::new(bin())
            .args(["--root", locked_tmp.to_str().unwrap(), "--doctor", "--json"])
            .output()
            .unwrap();
        fs::set_permissions(&app, fs::Permissions::from_mode(0o644)).unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&doc_out.stdout).unwrap();
        assert_eq!(doc["diagnostics"][0]["file"], "app.py", "{doc}");
    }
}

#[test]
fn outline_directory_and_detail_levels_with_go_and_doc_guards() {
    let tmp = tempfile_dir("outline-dir-detail");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::create_dir_all(tmp.join("tests")).unwrap();
    fs::write(
        tmp.join("src/service.py"),
        "MAX_RETRIES = 3\n\nclass OrderService:\n    \"\"\"Manages customer orders.\"\"\"\n\n    async def fetch_order(self, order_id: str) -> dict:\n        \"\"\"Load a single order by id.\"\"\"\n        return {\"id\": order_id}\n\ndef helper(x: int) -> int:\n    \"\"\"Double the input.\"\"\"\n    return x * 2\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/ui.ts"),
        "/** Render an order badge. */\nexport function renderBadge(label: string): string {\n  return label;\n}\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/routes.go"),
        "package routes\n\ntype Server struct{}\n\n// ListOrders returns all visible orders.\nfunc ListOrders(limit int) []string {\n    return nil\n}\n\nfunc (s *Server) HandleUsers(w http.ResponseWriter, r *http.Request, extra string) error {\n    return nil\n}\n\nfunc (s *Server) Short(id int) error {\n    return nil\n}\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/util.js"),
        "// File copyright header\n\n\nexport function adder(a, b) {\n  return a + b;\n}\n",
    )
    .unwrap();
    fs::write(tmp.join("tests/test_service.py"), "def test_ok():\n    assert True\n").unwrap();

    let root = tmp.to_str().unwrap();

    // --detail without --outline -> exit 2
    let bad = Command::new(bin()).args(["--root", root, "--detail", "docs"]).output().unwrap();
    assert_eq!(bad.status.code(), Some(2));

    // Python signatures & docs
    let sig_py: serde_json::Value = serde_json::from_slice(
        &Command::new(bin()).args(["--root", root, "--outline", "src/service.py", "--detail", "signatures", "--json"]).output().unwrap().stdout,
    )
    .unwrap();
    let py_items = sig_py["items"].as_array().unwrap();
    assert!(!py_items.iter().any(|i| i["name"] == "MAX_RETRIES"), "{sig_py}");
    let fetch_it = py_items.iter().find(|i| i["name"] == "OrderService.fetch_order").unwrap();
    assert_eq!(fetch_it["signature"], "async (self, order_id: str) -> dict", "{fetch_it}");

    // Go receiver signatures
    let sig_go: serde_json::Value = serde_json::from_slice(
        &Command::new(bin()).args(["--root", root, "--outline", "src/routes.go", "--detail", "signatures", "--json"]).output().unwrap().stdout,
    )
    .unwrap();
    let go_items = sig_go["items"].as_array().unwrap();
    let handle_it = go_items.iter().find(|i| i["name"] == "Server.HandleUsers").unwrap();
    assert_eq!(handle_it["signature"], "(w http.ResponseWriter, r *http.Request, extra string) error", "{handle_it}");
    let short_it = go_items.iter().find(|i| i["name"] == "Server.Short").unwrap();
    assert_eq!(short_it["signature"], "(id int) error", "{short_it}");

    // Blank-line comment guard
    let doc_js: serde_json::Value = serde_json::from_slice(
        &Command::new(bin()).args(["--root", root, "--outline", "src/util.js", "--detail", "docs", "--json"]).output().unwrap().stdout,
    )
    .unwrap();
    let adder = doc_js["items"].as_array().unwrap().iter().find(|i| i["name"] == "adder").unwrap();
    assert!(adder.get("doc").is_none(), "{adder}");

    // Directory outline skips tests when app files exist, honors --limit, and prints docs
    let dir_full: serde_json::Value = serde_json::from_slice(
        &Command::new(bin()).args(["--root", root, "--outline", ".", "--detail", "docs", "--all", "--json"]).output().unwrap().stdout,
    )
    .unwrap();
    assert_eq!(dir_full["directory"], ".", "{dir_full}");
    assert_eq!(dir_full["detail"], "docs", "{dir_full}");
    let files: Vec<&str> = dir_full["files"].as_array().unwrap().iter().filter_map(|f| f["file"].as_str()).collect();
    assert_eq!(files, vec!["src/routes.go", "src/service.py", "src/ui.ts", "src/util.js"], "{dir_full}");

    let dir_txt = String::from_utf8(
        Command::new(bin()).args(["--root", root, "--outline", ".", "--full", "--detail", "docs", "--limit", "1"]).output().unwrap().stdout,
    )
    .unwrap();
    assert!(dir_txt.contains("# outline: . (4 file(s), detail=docs)"), "{dir_txt}");
    assert!(dir_txt.contains("... +3 more file(s) (use --all to show all)"), "{dir_txt}");

    // Test-only subdirectory falls back to test files
    let dir_tests: serde_json::Value = serde_json::from_slice(
        &Command::new(bin()).args(["--root", root, "--outline", "tests", "--json"]).output().unwrap().stdout,
    )
    .unwrap();
    assert_eq!(dir_tests["files"][0]["file"], "tests/test_service.py", "{dir_tests}");
}

#[test]
fn find_truncated_next_hint_prefers_kind_over_all() {
    let rendered = codemap_lint::formatters::format_find(
        &serde_json::json!({
            "query": "helper",
            "truncated": {"py_calls": 5},
        }),
        40,
    );
    assert!(rendered.contains("# truncated: py_calls +5 (rerun with --all)"), "{rendered}");
    assert!(
        rendered.contains(
            "Next: codemap-lint --find helper --kind definition --kind caller (--all includes docs/comments)"
        ),
        "{rendered}"
    );

    let with_routes = codemap_lint::formatters::format_find(
        &serde_json::json!({
            "query": "/api/items",
            "truncated": {"routes": 3},
            "routes": [{"method": "GET", "path": "/api/items", "file": "app.py", "line": 10}],
        }),
        40,
    );
    assert!(
        with_routes.contains(
            "Next: codemap-lint --trace /api/items --direction both --depth 2 · codemap-lint --find /api/items --kind route --kind caller"
        ),
        "{with_routes}"
    );
}

#[test]
fn mcp_serves_every_analysis_tool_over_stdio() {
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;

    let tmp = tempfile_dir("mcp");
    let root = tmp.join("project");
    fs::create_dir(&root).unwrap();
    fs::write(root.join(".codemap.toml"), "[output]\nlimit = 7\n").unwrap();
    fs::write(
        root.join("server.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n@app.get(\"/api/ping\")\ndef ping():\n    return {}\n",
    ).unwrap();
    fs::write(root.join("README.md"), "Call `/api/ping` from `server.py`.\n").unwrap();
    git_cmd(&root, &["init"]);
    git_cmd(&root, &["add", "."]);
    git_cmd(&root, &["commit", "-m", "Initial"]);
    fs::write(root.join("query.sql"), "SELECT id FROM orders;\n").unwrap();

    let outside = tmp.join("outside.sql");
    fs::write(&outside, "SELECT id FROM outside_project;\n").unwrap();

    let mut child = Command::new(bin())
        .args(["mcp", "--root"])
        .arg(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut id = 0;
    let mut request = |method: &str, params: Value| {
        id += 1;
        writeln!(input, "{}", json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).unwrap();
        let response: Value = serde_json::from_str(&output.next().unwrap().unwrap()).unwrap();
        assert_eq!(response["id"], id, "{response}");
        assert!(response.get("error").is_none(), "{response}");
        if method == "initialize" {
            writeln!(input, "{}", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();
        }
        response["result"].clone()
    };

    let init = request("initialize", json!({
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": {"name": "codemap-lint-test", "version": "1"}
    }));
    assert_eq!(init["protocolVersion"], "2025-11-25");
    assert_eq!(init["serverInfo"]["name"], "cmr");

    let listed = request("tools/list", json!({}));
    let tools = listed["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 9, "{listed}");
    let cases = [
        ("find", json!({"query": "/api/ping", "kinds": ["route"]}), vec!["--find", "/api/ping", "--kind", "route"]),
        ("outline", json!({"path": "server.py", "detail": "signatures"}), vec!["--outline", "server.py", "--detail", "signatures"]),
        ("trace", json!({"start": "/api/ping", "direction": "both"}), vec!["--trace", "/api/ping", "--direction", "both"]),
        ("diff", json!({}), vec!["--diff"]),
        ("check", json!({"min_confidence": "high"}), vec!["--check", "--min-confidence", "high"]),
        ("sql", json!({"filter": "orders"}), vec!["--sql", "orders"]),
        ("check_docs", json!({"files": ["README.md"]}), vec!["--check-docs", "README.md"]),
        ("doctor", json!({}), vec!["--doctor"]),
        ("explain_config", json!({}), vec!["--explain-config"]),
    ];
    let mut call = |name: &str, args: Value| request("tools/call", json!({"name": name, "arguments": args}));
    for (name, args, cli_flags) in cases {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");

        let cli = Command::new(bin())
            .arg("--root").arg(&root).args(cli_flags).arg("--json")
            .output().unwrap();
        let expected: Value = serde_json::from_slice(&cli.stdout).unwrap();
        let result = call(name, args);
        assert_eq!(result["isError"], false, "{name}: {result}");
        assert_eq!(result["structuredContent"], expected, "{name}");
    }

    let invalid_ref = call("diff", json!({"git_ref": "cmr-missing-ref"}));
    assert_eq!(invalid_ref["isError"], true, "{invalid_ref}");
    assert_eq!(invalid_ref["structuredContent"]["scan_coverage"]["reason"], "invalid_git_ref");

    fs::write(root.join("query.sql"), "SELECT id FROM updated_orders;\n").unwrap();
    let updated = call("sql", json!({"filter": "updated_orders"}));
    assert_eq!(updated["structuredContent"]["total"], 1, "{updated}");

    let outside_outline = call("outline", json!({"path": "../outside.sql"}));
    assert_eq!(outside_outline["isError"], true, "{outside_outline}");
    let outside_docs = call("check_docs", json!({"files": [outside]}));
    assert_eq!(outside_docs["isError"], true, "{outside_docs}");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, root.join("linked.sql")).unwrap();
        let linked_outline = call("outline", json!({"path": "linked.sql"}));
        assert_eq!(linked_outline["isError"], true, "{linked_outline}");
        let sql = call("sql", json!({"filter": "outside_project"}));
        assert_eq!(sql["structuredContent"]["total"], 0, "{sql}");
    }
    drop(input);
    assert!(child.wait().unwrap().success());
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn find_collapses_noise_only_when_primary_hits_exist() {
    let payload = serde_json::json!({
        "query": "helper",
        "python": {"definitions": [{"kind": "FunctionDef", "name": "helper", "file": "mod.py", "line": 3}]},
        "unclassified": [{"file": "mod.py", "line": 12, "text": "# helper comment"}],
        "unclassified_total": 3,
        "other": [
            {"file": "README.md", "line": 1, "text": "helper 1"},
            {"file": "docs/a.md", "line": 2, "text": "helper 2"},
        ],
        "truncated": {"other": 4},
    });
    let collapsed = codemap_lint::formatters::format_find(&payload, 40);
    assert!(collapsed.contains("[unclassified] 3 hit(s) in comments/docstrings/HTML (--kind text or --all)"), "{collapsed}");
    assert!(collapsed.contains("[other] 2+ hit(s) in 2 doc/script/config file(s) (--kind text or --all)"), "{collapsed}");
    assert!(!collapsed.contains("# helper comment"), "{collapsed}");
    assert!(!collapsed.contains("helper 1"), "{collapsed}");

    let expanded = codemap_lint::formatters::format_find(&payload, 0);
    assert!(expanded.contains("# helper comment"), "{expanded}");
    assert!(expanded.contains("helper 1"), "{expanded}");

    let explicit_text = codemap_lint::formatters::format_find_with_options(&payload, 40, false);
    assert!(explicit_text.contains("# helper comment"), "{explicit_text}");
    assert!(explicit_text.contains("helper 1"), "{explicit_text}");
}

#[test]
fn rust_language_support_end_to_end() {
    let tmp = tempfile_dir("rust-lang-e2e");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::create_dir_all(tmp.join("tests")).unwrap();
    fs::create_dir_all(tmp.join("web")).unwrap();
    fs::write(tmp.join("Cargo.toml"), "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n").unwrap();
    fs::write(tmp.join(".env.example"), "DATABASE_URL=postgres://localhost/demo\nAPI_KEY=secret\n").unwrap();
    fs::write(
        tmp.join("src/db.rs"),
        "/// Load a user row by id.\n\
         pub fn load_user(id: i64) -> String {\n\
             let _q = r#\"SELECT id, name FROM users WHERE id = $1\"#;\n\
             let _url = std::env::var(\"DATABASE_URL\").unwrap_or_default();\n\
             let _k = env!(\"API_KEY\");\n\
             format_row(id)\n\
         }\n\
         fn format_row(id: i64) -> String { format!(\"{id}\") }\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/models.rs"),
        "/* outer /* inner */ fn fake_commented() {} */\n\
         pub struct User { pub id: i64 }\n\
         pub trait Renderable { fn render(&self) -> String; }\n\
         impl Renderable for User {\n\
             fn render(&self) -> String { String::from(\"ok\") }\n\
         }\n\
         impl User {\n\
             pub fn new(id: i64) -> Self { Self { id } }\n\
         }\n\
         pub enum Status { Active }\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/main.rs"),
        "use axum::{routing::get, Router};\n\
         use crate::db::load_user;\n\
         /// Fetch a single user.\n\
         #[allow(dead_code)]\n\
         pub async fn get_user<'a>() -> String {\n\
             let _c = '\\n';\n\
             load_user(1)\n\
         }\n\
         pub async fn create_user() -> &'static str { \"created\" }\n\
         pub fn build_app() -> Router {\n\
             let api = Router::new().route(\"/users\", get(get_user).post(create_user));\n\
             Router::new().nest(\"/api\", api)\n\
         }\n",
    )
    .unwrap();
    fs::write(tmp.join("tests/api_test.rs"), "#[test]\nfn smoke_get_user() { let _ = 1; }\n").unwrap();
    fs::write(tmp.join("web/app.js"), "fetch(\"/api/users\");\n").unwrap();
    fs::write(tmp.join("README.md"), "# Demo\n\nSee `src/db.rs` and `load_user`.\n").unwrap();
    let root = tmp.to_str().unwrap();

    // --outline file (structure + docs) and directory
    let out_models = Command::new(bin())
        .args(["--root", root, "--outline", "src/models.rs", "--json"])
        .output()
        .unwrap();
    assert!(out_models.status.success(), "{out_models:?}");
    let models: serde_json::Value = serde_json::from_slice(&out_models.stdout).unwrap();
    let pairs: Vec<(&str, &str)> = models["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["kind"].as_str().unwrap(), i["name"].as_str().unwrap()))
        .collect();
    assert!(pairs.contains(&("struct", "User")), "{pairs:?}");
    assert!(pairs.contains(&("trait", "Renderable")), "{pairs:?}");
    assert!(pairs.contains(&("method", "Renderable::render")), "{pairs:?}");
    assert!(pairs.contains(&("impl", "Renderable for User")), "{pairs:?}");
    assert!(pairs.contains(&("method", "User::render")), "{pairs:?}");
    assert!(pairs.contains(&("method", "User::new")), "{pairs:?}");
    assert!(pairs.contains(&("enum", "Status")), "{pairs:?}");
    assert!(!pairs.iter().any(|(_, n)| *n == "fake_commented"), "{pairs:?}");

    let out_docs = Command::new(bin())
        .args(["--root", root, "--outline", "src/main.rs", "--detail", "docs", "--json"])
        .output()
        .unwrap();
    assert!(out_docs.status.success(), "{out_docs:?}");
    let docs_val: serde_json::Value = serde_json::from_slice(&out_docs.stdout).unwrap();
    let get_user = docs_val["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "get_user")
        .unwrap();
    assert_eq!(get_user["doc"], "Fetch a single user.");

    let out_dir = Command::new(bin())
        .args(["--root", root, "--outline", "src", "--json"])
        .output()
        .unwrap();
    assert!(out_dir.status.success(), "{out_dir:?}");
    let dir_val: serde_json::Value = serde_json::from_slice(&out_dir.stdout).unwrap();
    let files: Vec<&str> = dir_val["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    assert_eq!(files, vec!["src/db.rs", "src/main.rs", "src/models.rs"]);

    // --find (definitions, calls, imports, --exact, --kind, --path)
    let out_find = Command::new(bin())
        .args(["--root", root, "--find", "load_user", "--json"])
        .output()
        .unwrap();
    assert!(out_find.status.success(), "{out_find:?}");
    let fval: serde_json::Value = serde_json::from_slice(&out_find.stdout).unwrap();
    let rs = &fval["rust"];
    assert!(rs["definitions"].as_array().unwrap().iter().any(|d| d["name"] == "load_user" && d["file"] == "src/db.rs"), "{rs}");
    assert!(rs["calls"].as_array().unwrap().iter().any(|c| c["name"] == "load_user" && c["file"] == "src/main.rs"), "{rs}");
    assert!(rs["imports"].as_array().unwrap().iter().any(|i| i["name"] == "crate::db::load_user"), "{rs}");

    let out_def = Command::new(bin())
        .args(["--root", root, "--find", "load_user", "--exact", "--kind", "definition", "--json"])
        .output()
        .unwrap();
    assert!(out_def.status.success(), "{out_def:?}");
    let dval: serde_json::Value = serde_json::from_slice(&out_def.stdout).unwrap();
    assert_eq!(dval["rust"]["definitions"].as_array().unwrap().len(), 1);
    assert!(dval["rust"].get("calls").is_none());

    let out_scoped = Command::new(bin())
        .args(["--root", root, "--find", "load_user", "--path", "src/main.rs", "--json"])
        .output()
        .unwrap();
    assert!(out_scoped.status.success(), "{out_scoped:?}");
    let sval: serde_json::Value = serde_json::from_slice(&out_scoped.stdout).unwrap();
    assert!(sval["rust"].get("definitions").is_none_or(|v| v.as_array().unwrap().is_empty()));
    assert_eq!(sval["rust"]["calls"].as_array().unwrap().len(), 1);

    // --trace
    let out_tr = Command::new(bin())
        .args(["--root", root, "--trace", "load_user", "--direction", "both", "--depth", "2", "--json"])
        .output()
        .unwrap();
    assert!(out_tr.status.success(), "{out_tr:?}");
    let tval: serde_json::Value = serde_json::from_slice(&out_tr.stdout).unwrap();
    assert_eq!(tval["chains"][0]["children"][0]["label"], "format_row", "{tval}");
    assert_eq!(tval["upstream_chains"][0]["children"][0]["label"], "get_user", "{tval}");

    // --sql
    let out_sql = Command::new(bin())
        .args(["--root", root, "--sql", "--json"])
        .output()
        .unwrap();
    assert!(out_sql.status.success(), "{out_sql:?}");
    let sql_val: serde_json::Value = serde_json::from_slice(&out_sql.stdout).unwrap();
    assert_eq!(sql_val["by_lang"]["rust"], 1, "{sql_val}");

    // --check & --doctor
    let out_chk = Command::new(bin())
        .args(["--root", root, "--check", "--json"])
        .output()
        .unwrap();
    assert!(out_chk.status.success(), "{out_chk:?}");
    let chk: serde_json::Value = serde_json::from_slice(&out_chk.stdout).unwrap();
    assert!(chk["coverage"]["route_paths"].as_u64().unwrap() >= 1, "{chk}");
    assert!(chk.get("unmapped_fetches").is_none_or(|v| v.as_array().unwrap().is_empty()), "{chk}");

    let out_doc = Command::new(bin())
        .args(["--root", root, "--doctor", "--json"])
        .output()
        .unwrap();
    assert!(out_doc.status.success(), "{out_doc:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out_doc.stdout).unwrap();
    assert_eq!(doc["files"]["rust"], 3, "{doc}");
    assert!(doc["detected_frameworks"].as_array().unwrap().iter().any(|x| x == "rust_web"), "{doc}");

    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn rust_actix_and_rocket_routes() {
    let tmp = tempfile_dir("rust-actix-rocket");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::create_dir_all(tmp.join("web")).unwrap();
    fs::write(
        tmp.join("src/actix.rs"),
        "use actix_web::{get, web, HttpResponse};\n\
         #[get(\"/items\")]\n\
         async fn list_items() -> HttpResponse { HttpResponse::Ok().finish() }\n\
         pub fn config(cfg: &mut web::ServiceConfig) {\n\
             cfg.service(web::scope(\"/v1\").service(list_items));\n\
         }\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/rocket_app.rs"),
        "use rocket::{get, routes};\n\
         #[get(\"/widgets/<id>\")]\n\
         fn get_widget(id: u32) -> &'static str { \"ok\" }\n\
         fn rocket() { rocket::build().mount(\"/api\", routes![get_widget]); }\n",
    )
    .unwrap();
    fs::write(tmp.join("web/app.js"), "fetch(\"/v1/items\");\nfetch(\"/api/widgets/42\");\n").unwrap();
    let root = tmp.to_str().unwrap();

    let out = Command::new(bin())
        .args(["--root", root, "--check", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let chk: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(chk["coverage"]["route_paths"], 2, "{chk}");
    assert!(chk.get("unmapped_fetches").is_none_or(|v| v.as_array().unwrap().is_empty()), "{chk}");

    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn rust_const_use_lifetime_non_web_and_method_isolation() {
    let tmp = tempfile_dir("rust-regressions");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::write(
        tmp.join("src/other.rs"),
        "pub struct Bag;\nimpl Bag { pub fn collect(&self) -> usize { 0 } }\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/lib.rs"),
        "pub const MAX_ITEMS: usize = 10;\n\
         pub const fn helper() -> usize { MAX_ITEMS }\n\
         pub fn iter_demo<'a>() -> impl Iterator<Item = &'a str> + use<'a> {\n\
             let _v: Vec<i32> = (0..3).collect();\n\
             std::iter::empty()\n\
         }\n\
         impl crate::other::Bag {\n\
             pub fn size(&self) -> usize { 0 }\n\
         }\n",
    )
    .unwrap();
    let root = tmp.to_str().unwrap();

    // Non-web Rust crate must NOT detect rust_web
    let doc_out = Command::new(bin())
        .args(["--root", root, "--doctor", "--json"])
        .output()
        .unwrap();
    assert!(doc_out.status.success(), "{doc_out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&doc_out.stdout).unwrap();
    assert_eq!(doc["files"]["rust"], 2, "{doc}");
    assert!(
        !doc.get("detected_frameworks")
            .and_then(|v| v.as_array())
            .is_some_and(|arr| arr.iter().any(|x| x == "rust_web")),
        "{doc}"
    );

    // const MAX_ITEMS and const fn helper appear in --outline
    let out_lib = Command::new(bin())
        .args(["--root", root, "--outline", "src/lib.rs", "--json"])
        .output()
        .unwrap();
    assert!(out_lib.status.success(), "{out_lib:?}");
    let lib_val: serde_json::Value = serde_json::from_slice(&out_lib.stdout).unwrap();
    let pairs: Vec<(&str, &str)> = lib_val["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["kind"].as_str().unwrap(), i["name"].as_str().unwrap()))
        .collect();
    assert!(pairs.contains(&("const", "MAX_ITEMS")), "{pairs:?}");
    assert!(pairs.contains(&("fn", "helper")), "{pairs:?}");

    // use<'a> must not create bogus imports
    let f_out = Command::new(bin())
        .args(["--root", root, "--find", "iter_demo", "--json"])
        .output()
        .unwrap();
    assert!(f_out.status.success(), "{f_out:?}");
    let fval: serde_json::Value = serde_json::from_slice(&f_out.stdout).unwrap();
    assert!(
        fval["rust"].get("imports").is_none_or(|v| v.as_array().unwrap().is_empty()),
        "{fval}"
    );

    // .collect() must NOT trace to Bag::collect in another file
    let tr_out = Command::new(bin())
        .args(["--root", root, "--trace", "iter_demo", "--direction", "downstream", "--depth", "2", "--json"])
        .output()
        .unwrap();
    assert!(tr_out.status.success(), "{tr_out:?}");
    let tval: serde_json::Value = serde_json::from_slice(&tr_out.stdout).unwrap();
    let down: Vec<&str> = tval["chains"][0]
        .get("children")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().map(|c| c["label"].as_str().unwrap()).collect())
        .unwrap_or_default();
    assert!(!down.contains(&"Bag::collect"), "{down:?}");

    fs::remove_dir_all(tmp).unwrap();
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
fn css_id_selectors_outline_and_no_check_false_positive() {
    let tmp = tempfile_dir("css-ids-outline");
    fs::write(tmp.join("index.html"), "<html><body><div id=\"app\"></div></body></html>\n").unwrap();
    fs::write(
        tmp.join("styles.css"),
        "/* Layout */\n#app { display: block; }\n#unused-style { color: red; }\n",
    )
    .unwrap();
    let root = tmp.to_str().unwrap();

    let find_out = Command::new(bin())
        .args(["--root", root, "--find", "#unused-style", "--json"])
        .output()
        .unwrap();
    assert!(find_out.status.success(), "{find_out:?}");
    let res: serde_json::Value = serde_json::from_slice(&find_out.stdout).unwrap();
    assert!(res["dom_ids"]["unused-style"].as_array().unwrap().iter().any(|h| h["file"] == "styles.css"), "{res}");

    let chk_out = Command::new(bin())
        .args(["--root", root, "--check", "--json"])
        .output()
        .unwrap();
    assert!(chk_out.status.success(), "{chk_out:?}");
    let chk: serde_json::Value = serde_json::from_slice(&chk_out.stdout).unwrap();
    assert!(chk["missing_dom_ids"].get("unused-style").is_none(), "{chk}");

    let ol_out = Command::new(bin())
        .args(["--root", root, "--outline", "styles.css", "--json"])
        .output()
        .unwrap();
    assert!(ol_out.status.success(), "{ol_out:?}");
    let ol: serde_json::Value = serde_json::from_slice(&ol_out.stdout).unwrap();
    assert!(!ol["items"].as_array().unwrap().is_empty(), "{ol}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn inline_style_id_selectors_and_no_check_false_positive() {
    let tmp = tempfile_dir("inline-style-ids");
    fs::write(
        tmp.join("index.html"),
        "<html><head><style>\n#rageBar { width: 100%; }\n</style></head><body><div id=\"hud\"></div></body></html>\n",
    )
    .unwrap();
    let root = tmp.to_str().unwrap();

    let find_out = Command::new(bin())
        .args(["--root", root, "--find", "#rageBar", "--json"])
        .output()
        .unwrap();
    assert!(find_out.status.success(), "{find_out:?}");
    let res: serde_json::Value = serde_json::from_slice(&find_out.stdout).unwrap();
    assert!(res["dom_ids"]["rageBar"].as_array().unwrap().iter().any(|h| h["file"] == "index.html"), "{res}");

    let chk_out = Command::new(bin())
        .args(["--root", root, "--check", "--json"])
        .output()
        .unwrap();
    assert!(chk_out.status.success(), "{chk_out:?}");
    let chk: serde_json::Value = serde_json::from_slice(&chk_out.stdout).unwrap();
    assert!(chk["missing_dom_ids"].get("rageBar").is_none(), "{chk}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn html_outline_preserves_ids_after_apostrophes_in_text() {
    let tmp = tempfile_dir("html-outline-apostrophe");
    let root = tmp.to_str().unwrap();
    for (html, id) in [
        ("<p>company's</p><form id='consultation-form'></form>", "#consultation-form"),
        ("<p class=\"intro\">customer's</p><div id='customer-panel'></div>", "#customer-panel"),
        ("<br/><section id='after-break'></section>", "#after-break"),
    ] {
        fs::write(tmp.join("index.html"), html).unwrap();
        for format in [None, Some("--full")] {
            let out = Command::new(bin())
                .args(["--root", root, "--outline", "index.html"])
                .args(format)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(text.contains(id), "{format:?} missing {id}: {text}");
        }
    }
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn html_outline_multiline_comments_and_data_id_exclusion() {
    let tmp = tempfile_dir("html-outline-edge");
    fs::write(
        tmp.join("index.html"),
        "<html><body>\n\
         <!-- <div id=\"commented-out\"></div> -->\n\
         <main\n  class=\"hero\"\n  id=\"main-hero\">\n\
         <button data-id=\"not-real-id\" id=\"cta-btn\">Go</button>\n\
         </main>\n</body></html>\n",
    )
    .unwrap();
    let root = tmp.to_str().unwrap();

    let out = Command::new(bin())
        .args(["--root", root, "--outline", "index.html", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let ol: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let names: Vec<&str> = ol["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert!(!names.iter().any(|n| n.contains("commented-out")), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("not-real-id")), "{names:?}");
    assert!(names.iter().any(|n| n.contains("main-hero")), "{names:?}");
    assert!(names.iter().any(|n| n.contains("cta-btn")), "{names:?}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn json_discovery_and_lockfile_skipping() {
    let tmp = tempfile_dir("json-discovery");
    fs::write(tmp.join("config.json"), "{\"featureFlag\": \"JSON_FIND_TOKEN\"}\n").unwrap();
    fs::write(tmp.join("data.min.json"), "{\"k\":\"JSON_MIN_TOKEN\"}\n").unwrap();
    fs::write(tmp.join("npm-shrinkwrap.json"), "{\"k\":\"JSON_LOCK_TOKEN\"}\n").unwrap();
    let root = tmp.to_str().unwrap();

    let ok = Command::new(bin()).args(["--root", root, "--find", "JSON_FIND_TOKEN", "--json"]).output().unwrap();
    assert!(ok.status.success(), "{ok:?}");
    let ok_val: serde_json::Value = serde_json::from_slice(&ok.stdout).unwrap();
    assert!(!ok_val["other"].as_array().unwrap().is_empty(), "{ok_val}");

    let min_res = Command::new(bin()).args(["--root", root, "--find", "JSON_MIN_TOKEN", "--json"]).output().unwrap();
    let min_val: serde_json::Value = serde_json::from_slice(&min_res.stdout).unwrap();
    assert!(min_val.get("other").is_none_or(|v| v.as_array().unwrap().is_empty()), "{min_val}");

    let lock_res = Command::new(bin()).args(["--root", root, "--find", "JSON_LOCK_TOKEN", "--json"]).output().unwrap();
    let lock_val: serde_json::Value = serde_json::from_slice(&lock_res.stdout).unwrap();
    assert!(lock_val.get("other").is_none_or(|v| v.as_array().unwrap().is_empty()), "{lock_val}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn find_path_scoping_and_validation() {
    let tmp = tempfile_dir("find-path-scope");
    fs::create_dir_all(tmp.join("a")).unwrap();
    fs::create_dir_all(tmp.join("b")).unwrap();
    fs::write(tmp.join("a/one.js"), "export const SCOPED_TOKEN = 1;\n").unwrap();
    fs::write(tmp.join("b/two.js"), "export const SCOPED_TOKEN = 2;\n").unwrap();
    let root = tmp.to_str().unwrap();

    let bad = Command::new(bin()).args(["--root", root, "--path", "a"]).output().unwrap();
    assert_eq!(bad.status.code(), Some(2), "{bad:?}");

    let scoped = Command::new(bin())
        .args(["--root", root, "--find", "SCOPED_TOKEN", "--path", "a", "--json"])
        .output()
        .unwrap();
    assert!(scoped.status.success(), "{scoped:?}");
    let val: serde_json::Value = serde_json::from_slice(&scoped.stdout).unwrap();
    let text_hits = val["text"].as_array().unwrap();
    assert!(!text_hits.is_empty(), "{val}");
    assert!(text_hits.iter().all(|h| h["file"].as_str().unwrap().starts_with("a/")), "{val}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn inline_script_and_vue_trace() {
    let tmp = tempfile_dir("inline-script-trace");
    fs::write(
        tmp.join("index.html"),
        "<html><body>\n\
         <script src=\"ignored.js\">function ignoredExt() {}</script>\n\
         <script type=\"application/json\">function ignoredJson() {}</script>\n\
         <script>\n\
         function gameLoop() { nagaUpdate(); }\n\
         function nagaUpdate() { drawGlow(); }\n\
         function drawGlow() {}\n\
         </script>\n\
         </body></html>\n",
    )
    .unwrap();
    fs::write(
        tmp.join("App.vue"),
        "<template><div /></template>\n<script setup lang=\"ts\">\nfunction mountView() { loadItems(); }\nfunction loadItems() {}\n</script>\n",
    )
    .unwrap();
    let root = tmp.to_str().unwrap();

    let out = Command::new(bin())
        .args(["--root", root, "--trace", "nagaUpdate", "--direction", "both", "--depth", "2", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let res: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(res["chains"][0]["children"][0]["label"], "drawGlow", "{res}");
    assert_eq!(res["upstream_chains"][0]["children"][0]["label"], "gameLoop", "{res}");

    let out_vue = Command::new(bin())
        .args(["--root", root, "--trace", "mountView", "--depth", "2", "--json"])
        .output()
        .unwrap();
    assert!(out_vue.status.success(), "{out_vue:?}");
    let res_vue: serde_json::Value = serde_json::from_slice(&out_vue.stdout).unwrap();
    assert_eq!(res_vue["chains"][0]["children"][0]["label"], "loadItems", "{res_vue}");

    let out_ign = Command::new(bin())
        .args(["--root", root, "--trace", "ignoredExt", "--json"])
        .output()
        .unwrap();
    assert_eq!(out_ign.status.code(), Some(1), "{out_ign:?}");

    let out_json = Command::new(bin())
        .args(["--root", root, "--trace", "ignoredJson", "--json"])
        .output()
        .unwrap();
    assert_eq!(out_json.status.code(), Some(1), "{out_json:?}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn html_outline_docs_shows_all_ids_over_20() {
    let tmp = tempfile_dir("html-outline-docs-ids");
    let mut body = String::from("<html><body>\n");
    for i in 1..=25 {
        body.push_str(&format!("<div id=\"item-{i}\">x</div>\n"));
    }
    body.push_str("</body></html>\n");
    fs::write(tmp.join("index.html"), body).unwrap();
    let root = tmp.to_str().unwrap();

    let docs = Command::new(bin())
        .args(["--root", root, "--outline", "index.html", "--detail", "docs", "--json"])
        .output()
        .unwrap();
    assert!(docs.status.success(), "{docs:?}");
    let val: serde_json::Value = serde_json::from_slice(&docs.stdout).unwrap();
    let id_count = val["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == "dom")
        .count();
    assert_eq!(id_count, 25, "{val}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn robot_utf8_embedded_dynamic_path_curdir_outline_find_and_trace() {
    let tmp = tempfile_dir("robot-$1-suite");
    fs::create_dir_all(tmp.join(".git")).unwrap();
    fs::write(
        tmp.join("api.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/users/{uid}')\ndef get_user(uid: str): return {}\n",
    )
    .unwrap();
    fs::write(
        tmp.join("MyLib.py"),
        "class MyLib:\n    def do_python_work(self):\n        return 1\n",
    )
    .unwrap();
    fs::write(
        tmp.join("res.resource"),
        "*** Keywords ***\nHelper\n    No Operation\n",
    )
    .unwrap();
    fs::write(
        tmp.join("suite.robot"),
        concat!(
            "*** Settings ***\n",
            "Library    RequestsLibrary\n",
            "Library    MyLib.py\n",
            "Resource    ${CURDIR}/res.resource\n\n",
            "*** Variables ***\n",
            "${BASE}    http://localhost:8000\n",
            "${PATH}    /api/real\n\n",
            "*** Keywords ***\n",
            "Fetch ${who} From ${where}\n",
            "    [Arguments]    ${extra}\n",
            "    Create Session    api    ${BASE}\n",
            "    GET On Session    api    /api/users/${id}\n",
            "    GET On Session    api    /api/missing\n",
            "    GET    http://localhost:8000/\\${PATH}\n",
            "    Do Python Work\n",
            "    Helper\n\n",
            "*** Test Cases ***\n",
            "Check User\n",
            "    Fetch สวัสดี From บ้าน    full\n",
        ),
    )
    .unwrap();
    fs::write(
        tmp.join("output.xml"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<robot generator=\"Robot Framework 7.0\">\n</robot>\n",
    )
    .unwrap();
    let root = tmp.to_str().unwrap();

    // 1. UTF-8 3-part embedded keyword must not panic and must resolve.
    let tr = Command::new(bin())
        .args(["--root", root, "--trace", "Check User", "--direction", "downstream", "--json"])
        .output()
        .unwrap();
    assert!(tr.status.success(), "{tr:?}");
    let tr_val: serde_json::Value = serde_json::from_slice(&tr.stdout).unwrap();
    let tr_str = tr_val.to_string();
    assert!(tr_str.contains("Fetch ${who} From ${where}"), "{tr_str}");
    assert!(tr_str.contains("MyLib.do_python_work"), "{tr_str}");
    assert!(tr_str.contains("res.resource"), "{tr_str}");
    assert!(tr_str.contains("GET /\\\\{}"), "escaped var should normalize without expanding: {tr_str}");
    assert!(!tr_str.contains("/api/real"), "escaped var expanded wrongly: {tr_str}");

    // 2. Trace Python library keyword by its Robot name alias.
    let py_tr = Command::new(bin())
        .args(["--root", root, "--trace", "Do Python Work", "--direction", "both", "--json"])
        .output()
        .unwrap();
    assert!(py_tr.status.success(), "{py_tr:?}");
    let py_tr_str = String::from_utf8_lossy(&py_tr.stdout);
    assert!(py_tr_str.contains("MyLib.do_python_work"), "{py_tr_str}");

    // 3. Compact --check labels Robot issues [ROBOT->API] and normalizes /api/users/${id}.
    let chk = Command::new(bin())
        .args(["--root", root, "--check"])
        .output()
        .unwrap();
    assert_eq!(chk.status.code(), Some(1), "{chk:?}");
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(chk_out.contains("[ROBOT->API] suite.robot:"), "{chk_out}");
    assert!(chk_out.contains("/api/missing"), "{chk_out}");
    assert!(!chk_out.contains("/api/users/${id}"), "dynamic path flagged unmapped: {chk_out}");

    // 4. --outline ., --outline suite.robot, --full --detail signatures, and generated output.xml skip.
    let out_dir = Command::new(bin()).args(["--root", root, "--outline", "."]).output().unwrap();
    assert!(out_dir.status.success(), "{out_dir:?}");
    let out_dir_s = String::from_utf8_lossy(&out_dir.stdout);
    assert!(out_dir_s.contains("suite.robot:"), "{out_dir_s}");
    assert!(out_dir_s.contains("keyword Fetch ${who} From ${where}"), "{out_dir_s}");
    assert!(!out_dir_s.contains("robot_keyword"), "{out_dir_s}");

    let out_sig = Command::new(bin())
        .args(["--root", root, "--outline", "suite.robot", "--full", "--detail", "signatures"])
        .output()
        .unwrap();
    assert!(out_sig.status.success(), "{out_sig:?}");
    let out_sig_s = String::from_utf8_lossy(&out_sig.stdout);
    assert!(out_sig_s.contains("Fetch ${who} From ${where}    ${extra}"), "{out_sig_s}");
    assert!(!out_sig_s.contains("Check UserCheck User"), "{out_sig_s}");

    let out_xml = Command::new(bin())
        .args(["--root", root, "--outline", "output.xml"])
        .output()
        .unwrap();
    assert!(out_xml.status.success(), "{out_xml:?}");
    let out_xml_s = String::from_utf8_lossy(&out_xml.stdout);
    assert!(out_xml_s.contains("skipped Robot Framework output"), "{out_xml_s}");

    // 5. --find includes Robot definitions/calls and Robot requests.
    let fnd = Command::new(bin())
        .args(["--root", root, "--find", "Fetch", "--json"])
        .output()
        .unwrap();
    assert!(fnd.status.success(), "{fnd:?}");
    let fnd_val: serde_json::Value = serde_json::from_slice(&fnd.stdout).unwrap();
    assert!(fnd_val["robot"]["definitions"].as_array().is_some_and(|a| !a.is_empty()), "{fnd_val}");
    assert!(fnd_val["fetches"].as_array().is_some_and(|a| !a.is_empty()), "{fnd_val}");

    // 6. --outline . --diff on git repo includes modified .robot file.
    let init = Command::new("git").args(["init", "-q"]).current_dir(&tmp).status().unwrap();
    assert!(init.success());
    Command::new("git").args(["config", "user.email", "t@e.st"]).current_dir(&tmp).status().unwrap();
    Command::new("git").args(["config", "user.name", "t"]).current_dir(&tmp).status().unwrap();
    Command::new("git").args(["add", "."]).current_dir(&tmp).status().unwrap();
    Command::new("git").args(["commit", "-q", "-m", "init"]).current_dir(&tmp).status().unwrap();
    fs::write(
        tmp.join("suite.robot"),
        "*** Test Cases ***\nUpdated Test\n    No Operation\n",
    )
    .unwrap();
    let od = Command::new(bin()).args(["--root", root, "--outline", ".", "--diff"]).output().unwrap();
    assert!(od.status.success(), "{od:?}");
    let od_s = String::from_utf8_lossy(&od.stdout);
    assert!(od_s.contains("test Updated Test"), "{od_s}");

    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn python_parse_cache_preserves_py001_and_handles_edit_and_corruption() {
    let tmp = tempfile_dir("py-parse-cache-diags");
    let cache = tempfile_dir("py-parse-cache-store");
    fs::create_dir_all(tmp.join(".git")).unwrap();
    let broken = tmp.join("broken.py");
    fs::write(&broken, "import os\nx = os.getenv('MY_KEY')\ndef broken(:\n    pass\n").unwrap();
    let root = tmp.to_str().unwrap();
    let cache_dir = cache.to_str().unwrap();

    // Cold run records PY001
    let cold = Command::new(bin())
        .args(["--root", root, "--check", "--json", "--parse-cache", cache_dir])
        .output()
        .unwrap();
    assert!(cold.status.success(), "{cold:?}");
    let cold_val: serde_json::Value = serde_json::from_slice(&cold.stdout).unwrap();
    assert!(
        cold_val["diagnostics"].as_array().is_some_and(|a| a.iter().any(|d| d["code"] == "PY001")),
        "{cold_val}"
    );

    // Warm run must preserve PY001
    let warm = Command::new(bin())
        .args(["--root", root, "--check", "--json", "--parse-cache", cache_dir])
        .output()
        .unwrap();
    assert!(warm.status.success(), "{warm:?}");
    let warm_val: serde_json::Value = serde_json::from_slice(&warm.stdout).unwrap();
    assert_eq!(cold_val["diagnostics"], warm_val["diagnostics"], "warm diagnostics lost PY001");

    // Corrupt cache entry recovers cleanly
    for entry in fs::read_dir(&cache).unwrap().flatten() {
        fs::write(entry.path(), "{not valid json").unwrap();
    }
    let corrupt = Command::new(bin())
        .args(["--root", root, "--check", "--json", "--parse-cache", cache_dir])
        .output()
        .unwrap();
    assert!(corrupt.status.success(), "{corrupt:?}");
    let corrupt_val: serde_json::Value = serde_json::from_slice(&corrupt.stdout).unwrap();
    assert!(
        corrupt_val["diagnostics"].as_array().is_some_and(|a| a.iter().any(|d| d["code"] == "PY001")),
        "{corrupt_val}"
    );

    // Editing the file to fix the syntax error clears PY001
    fs::write(&broken, "import os\nx = os.getenv('MY_KEY')\ndef ok():\n    return x\n").unwrap();
    let edited = Command::new(bin())
        .args(["--root", root, "--check", "--json", "--parse-cache", cache_dir])
        .output()
        .unwrap();
    assert!(edited.status.success(), "{edited:?}");
    let edited_val: serde_json::Value = serde_json::from_slice(&edited.stdout).unwrap();
    let has_py001 = edited_val["diagnostics"]
        .as_array()
        .is_some_and(|a| a.iter().any(|d| d["code"] == "PY001"));
    assert!(!has_py001, "stale PY001 after edit: {edited_val}");

    fs::remove_dir_all(tmp).unwrap();
    fs::remove_dir_all(cache).unwrap();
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
fn vue_multiple_scripts_same_line_utf8_no_panic() {
    let tmp = tempfile_dir("vue-utf8-two-scripts");
    fs::write(
        tmp.join("App.vue"),
        "<script>const msg = \"สวัสดีครับ\";</script><script>function hi() { fetch(\"/api/hi\"); }</script>\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--outline", "App.vue"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("/api/hi"), "{stdout}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn rust_parse_cache_cold_warm_edit_corrupt_and_doctor_count() {
    let tmp = tempfile_dir("rs-parse-cache-src");
    let cache = tempfile_dir("rs-parse-cache-store");
    fs::create_dir_all(tmp.join(".git")).unwrap();
    fs::create_dir_all(tmp.join("src")).unwrap();
    let main_rs = tmp.join("src/main.rs");
    fs::write(
        &main_rs,
        "use axum::{Router, routing::get};\nasync fn hello() -> &'static str { \"ok\" }\nfn app() -> Router { Router::new().route(\"/api/v1\", get(hello)) }\n",
    )
    .unwrap();
    let root = tmp.to_str().unwrap();
    let cache_dir = cache.to_str().unwrap();

    // Cold run creates rust-*.json
    let cold = Command::new(bin())
        .args(["--root", root, "--outline", "src/main.rs", "--json", "--parse-cache", cache_dir])
        .output()
        .unwrap();
    assert!(cold.status.success(), "{cold:?}");
    let rust_entries: Vec<_> = fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.starts_with("rust-") && n.ends_with(".json")
        })
        .collect();
    assert_eq!(rust_entries.len(), 1, "expected 1 rust-*.json cache entry");

    // --doctor counts rust-*.json
    let doc = Command::new(bin())
        .args(["--root", root, "--doctor", "--json", "--parse-cache", cache_dir])
        .output()
        .unwrap();
    assert!(doc.status.success(), "{doc:?}");
    let doc_val: serde_json::Value = serde_json::from_slice(&doc.stdout).unwrap();
    assert_eq!(doc_val["parse_cache"]["entries"], 1, "{doc_val}");

    // Warm run matches cold output
    let warm = Command::new(bin())
        .args(["--root", root, "--outline", "src/main.rs", "--json", "--parse-cache", cache_dir])
        .output()
        .unwrap();
    assert!(warm.status.success(), "{warm:?}");
    assert_eq!(cold.stdout, warm.stdout);

    // Corrupt entry recovers cleanly
    fs::write(rust_entries[0].path(), "{corrupt").unwrap();
    let corrupt = Command::new(bin())
        .args(["--root", root, "--outline", "src/main.rs", "--json", "--parse-cache", cache_dir])
        .output()
        .unwrap();
    assert!(corrupt.status.success(), "{corrupt:?}");
    assert_eq!(cold.stdout, corrupt.stdout);

    // Editing file invalidates cached tokens
    fs::write(
        &main_rs,
        "fn updated_fn() -> i32 { 42 }\n",
    )
    .unwrap();
    let edited = Command::new(bin())
        .args(["--root", root, "--outline", "src/main.rs", "--json", "--parse-cache", cache_dir])
        .output()
        .unwrap();
    assert!(edited.status.success(), "{edited:?}");
    let edited_out = String::from_utf8_lossy(&edited.stdout);
    assert!(edited_out.contains("updated_fn"), "{edited_out}");

    fs::remove_dir_all(tmp).unwrap();
    fs::remove_dir_all(cache).unwrap();
}

#[test]
fn django_urlpatterns_include_and_ninja_routes() {
    let tmp = tempfile_dir("django-routes");
    fs::create_dir_all(tmp.join("orders")).unwrap();
    fs::write(
        tmp.join("urls.py"),
        "from django.urls import include, path\n\nurlpatterns = [\n    path('api/', include('orders.urls')),\n    path('health/', health_check),\n]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("orders/urls.py"),
        "from django.urls import path\nfrom . import views\n\nurlpatterns = [\n    path('orders/', views.list_orders),\n    path('orders/<int:id>/', views.OrderView.as_view()),\n]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("orders/api.py"),
        "from ninja import NinjaAPI, Router\n\napi = NinjaAPI()\nitems = Router()\n\n@items.get('/items')\ndef list_items(request):\n    return []\n\napi.add_router('/v2', items)\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/api/orders", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let routes = body["routes"].as_array().unwrap();
    assert!(routes.iter().any(|r| r["path"] == "/api/orders/" && r["handler"] == "views.list_orders"), "{body}");

    let ninja_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/v2/items", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(ninja_out.status.success(), "{ninja_out:?}");
    let ninja_body: serde_json::Value = serde_json::from_slice(&ninja_out.stdout).unwrap();
    let ninja_routes = ninja_body["routes"].as_array().unwrap();
    assert!(ninja_routes.iter().any(|r| r["method"] == "GET" && r["path"] == "/v2/items" && r["handler"] == "list_items"), "{ninja_body}");

    let doc_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--doctor", "--json"])
        .output()
        .unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&doc_out.stdout).unwrap();
    assert!(doc["detected_frameworks"].as_array().unwrap().iter().any(|v| v == "django"), "{doc}");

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
fn mcp_python_and_ts_tools_and_resources() {
    let tmp = tempfile_dir("mcp-tools");
    fs::write(
        tmp.join("server.py"),
        "from mcp.server.fastmcp import FastMCP\n\nmcp = FastMCP('demo')\n\n@mcp.tool()\ndef ping() -> str:\n    return 'pong'\n\n@mcp.tool(name='search_orders')\nasync def find_orders(q: str) -> list:\n    return []\n\n@mcp.resource('orders://{order_id}')\ndef get_order(order_id: str) -> str:\n    return order_id\n",
    )
    .unwrap();
    fs::write(
        tmp.join("server.ts"),
        "import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';\nconst server = new McpServer({ name: 'demo', version: '1.0.0' });\nserver.tool('ts_lookup', () => ({ content: [] }));\nserver.registerTool('ts_register', {}, () => ({ content: [] }));\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/mcp/", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let routes = body["routes"].as_array().unwrap();
    assert!(routes.iter().any(|r| r["method"] == "TOOL" && r["path"] == "/mcp/tools/ping" && r["handler"] == "ping"), "{body}");
    assert!(routes.iter().any(|r| r["method"] == "TOOL" && r["path"] == "/mcp/tools/search_orders" && r["handler"] == "find_orders"), "{body}");
    assert!(routes.iter().any(|r| r["method"] == "RESOURCE" && r["path"] == "/mcp/resources/orders://{order_id}"), "{body}");
    assert!(routes.iter().any(|r| r["method"] == "TOOL" && r["path"] == "/mcp/tools/ts_lookup"), "{body}");
    assert!(routes.iter().any(|r| r["method"] == "TOOL" && r["path"] == "/mcp/tools/ts_register"), "{body}");

    let doc_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--doctor", "--json"])
        .output()
        .unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&doc_out.stdout).unwrap();
    assert!(doc["detected_frameworks"].as_array().unwrap().iter().any(|v| v == "mcp"), "{doc}");

    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn java_utf8_literals_and_config_props_boundary_no_panic() {
    let tmp = tempfile_dir("java-utf8-boundary");
    fs::create_dir_all(tmp.join("src/main/java/demo")).unwrap();
    let pad = "a".repeat(795);
    fs::write(
        tmp.join("src/main/java/demo/AppConfig.java"),
        format!(
            "package demo;\nimport org.springframework.boot.context.properties.ConfigurationProperties;\n@ConfigurationProperties(prefix = \"app\")\npublic class AppConfig {{\n    String note = \"สวัสดีภาษาไทย {pad} สวัสดี\";\n    String token = System.getenv(\"DEMO_UTF8_TOKEN\");\n}}\n"
        ),
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let find = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "DEMO_UTF8_TOKEN", "--json"])
        .output()
        .unwrap();
    assert!(find.status.success(), "{find:?}");
    let val: serde_json::Value = serde_json::from_slice(&find.stdout).unwrap();
    assert!(val["env"]["DEMO_UTF8_TOKEN"]["reads"].as_array().is_some_and(|a| !a.is_empty()), "{val}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn go_malformed_generic_no_panic() {
    let tmp = tempfile_dir("go-malformed-generic");
    fs::write(
        tmp.join("main.go"),
        "package main\nimport \"os\"\nfunc foo[(a string) {\n    _ = os.Getenv(a)\n}\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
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
fn empty_api_prefixes_falls_back_to_default() {
    let tmp = tempfile_dir("empty-api-prefixes");
    fs::write(tmp.join(".codemap.toml"), "[project]\napi_prefixes = []\n").unwrap();
    fs::write(tmp.join("app.js"), "fetch('/api/orders');\n").unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stdout));
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        val["unmapped_fetches"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|c| c["norm"] == "/api/orders")),
        "{val}"
    );
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn rust_raw_string_three_hashes_sql_and_services_config() {
    let tmp = tempfile_dir("rust-sql-hashes-svc");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::write(
        tmp.join(".codemap.toml"),
        "[[services]]\nname = \"backend\"\nroute_files = [\"src/**/*.rs\"]\n\n[[services]]\nname = \"frontend\"\nweb_files = [\"web/**\"]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/main.rs"),
        "use axum::{Router, routing::get};\nasync fn users() -> &'static str {\n    let _q = r###\"SELECT id, name FROM users WHERE id = 1\"###;\n    \"ok\"\n}\nfn app() -> Router { Router::new().route(\"/api/users\", get(users)) }\n",
    )
    .unwrap();
    let sql_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--sql", "--json"])
        .output()
        .unwrap();
    assert!(sql_out.status.success(), "{sql_out:?}");
    let sql_val: serde_json::Value = serde_json::from_slice(&sql_out.stdout).unwrap();
    assert!(
        sql_val["items"]
            .as_array()
            .is_some_and(|a| a.iter().any(|s| s["sql"].as_str().is_some_and(|q| q.contains("FROM users")))),
        "{sql_val}"
    );

    fs::create_dir_all(tmp.join("web")).unwrap();
    fs::write(tmp.join("web/app.js"), "fetch('/api/users');\n").unwrap();
    let chk = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    let chk_val: serde_json::Value = serde_json::from_slice(&chk.stdout).unwrap();
    assert!(
        chk_val["cross_port_fetches"]
            .as_array()
            .is_some_and(|a| a.iter().any(|c| c["target_server"] == "backend")),
        "{chk_val}"
    );
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn route_matcher_matches_leaf_segment() {
    let tmp = tempfile_dir("route-leaf-seg");
    fs::write(
        tmp.join("app.js"),
        "const express = require('express');\nconst app = express();\napp.get('/api/leaf', (req, res) => res.send('ok'));\nfetch(`/api/${kind}`);\n",
    )
    .unwrap();
    let chk = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    let val: serde_json::Value = serde_json::from_slice(&chk.stdout).unwrap();
    assert!(
        val["unmapped_fetches"].as_array().is_none_or(|a| a.is_empty()),
        "expected /api/${{kind}} to match /api/leaf: {val}"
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
fn django_multilevel_include_and_augassign() {
    let tmp = tempfile_dir("django-multilevel");
    fs::create_dir_all(tmp.join("api/users")).unwrap();
    fs::write(
        tmp.join("urls.py"),
        "from django.urls import include, path\nurlpatterns = []\nurlpatterns += [path('api/', include('api.urls'))]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("api/urls.py"),
        "from django.urls import include, path\nurlpatterns = [path('v1/', include('api.users.urls'))]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("api/users/urls.py"),
        "from django.urls import path\nurlpatterns = [path('profile/', profile_view)] + [path('settings/', settings_view)]\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/api/v1/profile", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let routes = body["routes"].as_array().unwrap();
    assert!(routes.iter().any(|r| r["path"] == "/api/v1/profile/"), "{body}");

    let out2 = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/api/v1/settings", "--kind", "route", "--json"])
        .output()
        .unwrap();
    let body2: serde_json::Value = serde_json::from_slice(&out2.stdout).unwrap();
    assert!(body2["routes"].as_array().unwrap().iter().any(|r| r["path"] == "/api/v1/settings/"), "{body2}");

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
fn mcp_python_bare_tool_decorator_without_parens() {
    let tmp = tempfile_dir("mcp-bare-tool");
    fs::write(
        tmp.join("server.py"),
        "from mcp.server.fastmcp import FastMCP\n\nmcp = FastMCP('demo')\n\n@mcp.tool\ndef bare_ping() -> str:\n    return 'pong'\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/mcp/tools/bare_ping", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        body["routes"]
            .as_array()
            .is_some_and(|a| a.iter().any(|r| r["method"] == "TOOL" && r["path"] == "/mcp/tools/bare_ping")),
        "{body}"
    );
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn external_api_rejects_leading_space_empty_method() {
    let tmp = tempfile_dir("external-api-empty-method");
    fs::write(
        tmp.join(".codemap.toml"),
        "[external_api]\n\" /api/foo\" = \"billing\"\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "expected failure for empty method: {out:?}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn flask_resolves_cross_file_blueprint_url_prefixes() {
    let tmp = tempfile_dir("flask-cross-file-bp-prefix");
    fs::create_dir_all(tmp.join("app/auth")).unwrap();
    fs::create_dir_all(tmp.join("app/api")).unwrap();
    fs::create_dir_all(tmp.join("app/admin")).unwrap();
    fs::write(
        tmp.join("app/__init__.py"),
        "from flask import Flask\n\ndef create_app():\n    app = Flask(__name__)\n    from .auth import auth as auth_blueprint\n    app.register_blueprint(auth_blueprint, url_prefix='/auth')\n    from .api import api as api_blueprint\n    app.register_blueprint(api_blueprint, url_prefix='/api/v1')\n    from .admin import admin\n    app.register_blueprint(admin)\n    return app\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/auth/__init__.py"),
        "from flask import Blueprint\n\nauth = Blueprint('auth', __name__)\nfrom . import views\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/auth/views.py"),
        "from . import auth\n\n@auth.route('/login', methods=['GET', 'POST'])\ndef login():\n    return 'ok'\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/api/__init__.py"),
        "from flask import Blueprint\n\napi = Blueprint('api', __name__)\nfrom . import posts\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/api/posts.py"),
        "from app.api import api as api_bp\n\n@api_bp.route('/posts/')\ndef get_posts():\n    return []\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/admin/__init__.py"),
        "from flask import Blueprint\n\nadmin = Blueprint('admin', __name__, url_prefix='/admin')\nfrom . import views\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/admin/views.py"),
        "from . import admin\n\n@admin.route('/panel')\ndef panel():\n    return 'panel'\n",
    )
    .unwrap();

    for (query, expected) in [
        ("/auth/login", "/auth/login"),
        ("/api/v1/posts", "/api/v1/posts/"),
        ("/admin/panel", "/admin/panel"),
    ] {
        let out = Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", query, "--kind", "route", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{query}: {out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(
            body["routes"].as_array().is_some_and(|a| a.iter().any(|r| r["path"] == expected)),
            "expected {expected} for {query}, got {body}"
        );
    }

    let outline = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--outline", "app/api/posts.py"])
        .output()
        .unwrap();
    assert!(outline.status.success(), "{outline:?}");
    let text = String::from_utf8_lossy(&outline.stdout);
    assert!(text.contains("/api/v1/posts/"), "expected prefixed outline, got:\n{text}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn fiber_keeps_route_group_when_chaining_use() {
    let tmp = tempfile_dir("fiber-group-use");
    fs::create_dir_all(tmp.join("app/routes")).unwrap();
    fs::write(tmp.join("go.mod"), "module demo\n\ngo 1.24\n").unwrap();
    fs::write(
        tmp.join("app/routes/todo.routes.go"),
        "package routes\n\nimport \"github.com/gofiber/fiber/v3\"\n\nfunc TodoRoutes(app fiber.Router) {\n\tr := app.Group(\"/todo\").Use(authMW)\n\tr.Post(\"/create\", createTodo)\n\tr.Get(\"/list\", getTodos)\n\n\ti := app.Group(\"/items\").Use(mw1).Use(mw2)\n\ti.Get(\"/all\", getItems)\n}\n",
    )
    .unwrap();

    for expected in ["/todo/list", "/todo/create", "/items/all"] {
        let out = Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", expected, "--kind", "route", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{expected}: {out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(
            body["routes"].as_array().is_some_and(|a| a.iter().any(|r| r["path"] == expected)),
            "expected {expected}, got {body}"
        );
    }

    let outline = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--outline", "app/routes/todo.routes.go"])
        .output()
        .unwrap();
    assert!(outline.status.success(), "{outline:?}");
    let text = String::from_utf8_lossy(&outline.stdout);
    assert!(text.contains("/todo/list"), "expected /todo/list in outline, got:\n{text}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn check_emits_route001_for_silent_miss_and_no_false_positive_when_extracted() {
    let tmp = tempfile_dir("silent-miss-route001");
    fs::create_dir_all(tmp.join("app/routes")).unwrap();
    fs::create_dir_all(tmp.join("web")).unwrap();
    fs::write(tmp.join("go.mod"), "module demo\n\ngo 1.24\n").unwrap();
    fs::write(
        tmp.join("app/routes/custom.routes.go"),
        "package routes\n\nimport \"github.com/gofiber/fiber/v3\"\n\nfunc CustomRoutes(app fiber.Router) {\n\tr := app.Group(\"/todo\").UnknownChain(mw)\n\tr.Get(\"/list\", getTodos)\n}\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/routes/ok.routes.go"),
        "package routes\n\nimport \"github.com/gofiber/fiber/v3\"\n\nfunc OkRoutes(app fiber.Router) {\n\tr := app.Group(\"/ok\").Use(mw)\n\tr.Get(\"/ping\", ping)\n}\n",
    )
    .unwrap();
    fs::write(
        tmp.join("web/server.js"),
        "const express = require('express');\nconst app = makeCustomApp();\napp.get('/hidden', (req, res) => res.send('ok'));\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "ROUTE001 should warn without failing check: {out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["scan_coverage"]["status"], "partial", "{body}");
    let diags = body["diagnostics"].as_array().unwrap();
    assert!(
        diags.iter().any(|d| d["code"] == "ROUTE001" && d["file"] == "app/routes/custom.routes.go"),
        "expected ROUTE001 for Go silent miss, got {diags:?}"
    );
    assert!(
        !diags.iter().any(|d| d["file"] == "app/routes/ok.routes.go"),
        "did not expect ROUTE001 for extracted Fiber routes, got {diags:?}"
    );
    assert!(
        diags.iter().any(|d| d["code"] == "ROUTE001" && d["file"] == "web/server.js"),
        "expected ROUTE001 for JS silent miss, got {diags:?}"
    );
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn doctor_reports_offline_version_hints_from_manifests() {
    let tmp = tempfile_dir("doctor-version-hints");
    fs::create_dir_all(tmp.join("py-ok")).unwrap();
    fs::write(
        tmp.join("pyproject.toml"),
        "[project]\nname = \"future\"\nrequires-python = \">=3.15\"\ndependencies = [\"fastapi>=1.0.0\", \"flask==3.1.0\"]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("py-ok/pyproject.toml"),
        "[project]\nname = \"ok\"\nrequires-python = \">=3.11,<3.15\"\ndependencies = [\"fastapi>=0.115.0\"]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("go.mod"),
        "module future\n\ngo 1.28\n\nrequire (\n\tgithub.com/gofiber/fiber/v4 v4.0.0\n\tgithub.com/gin-gonic/gin v1.10.0\n)\n",
    )
    .unwrap();
    fs::write(
        tmp.join("package.json"),
        "{\"dependencies\":{\"express\":\"^6.0.0\",\"hono\":\"^4.6.0\"}}\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--doctor", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["scan_coverage"]["status"], "partial", "{body}");
    let hints = body["version_hints"].as_array().unwrap();
    let pkgs: Vec<&str> = hints.iter().filter_map(|h| h["package"].as_str()).collect();
    assert!(pkgs.contains(&"python"), "{hints:?}");
    assert!(pkgs.contains(&"fastapi"), "{hints:?}");
    assert!(!pkgs.contains(&"flask"), "{hints:?}");
    assert!(pkgs.contains(&"go"), "{hints:?}");
    assert!(pkgs.contains(&"github.com/gofiber/fiber"), "{hints:?}");
    assert!(!pkgs.contains(&"github.com/gin-gonic/gin"), "{hints:?}");
    assert!(pkgs.contains(&"express"), "{hints:?}");
    assert!(!pkgs.contains(&"hono"), "{hints:?}");
    assert!(
        !hints.iter().any(|h| h["manifest"] == "py-ok/pyproject.toml"),
        "range >=3.11,<3.15 should not warn: {hints:?}"
    );
    assert!(
        body["diagnostics"].as_array().is_some_and(|d| d.iter().any(|x| x["code"] == "VER001")),
        "{body}"
    );

    let txt = String::from_utf8(
        Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--doctor"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(txt.contains("version_hints:"), "{txt}");
    fs::remove_dir_all(tmp).unwrap();

    // Clean repo should have empty hints and complete coverage
    let ok = tempfile_dir("doctor-version-hints-clean");
    fs::write(
        ok.join("pyproject.toml"),
        "[project]\nname = \"ok\"\nrequires-python = \">=3.11\"\ndependencies = [\"flask>=3.0\"]\n",
    )
    .unwrap();
    fs::write(ok.join("go.mod"), "module ok\n\ngo 1.24\n").unwrap();
    fs::write(ok.join("package.json"), "{\"dependencies\":{\"express\":\"^5.0.0\"}}\n").unwrap();
    let clean_body: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", ok.to_str().unwrap(), "--doctor", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(clean_body.get("version_hints").is_none(), "{clean_body}");
    assert_eq!(clean_body["scan_coverage"]["status"], "complete", "{clean_body}");
    fs::remove_dir_all(ok).unwrap();
}

#[test]
fn py001_includes_upgrade_hint_when_pyproject_requires_newer_python() {
    let tmp = tempfile_dir("py001-upgrade-hint");
    fs::write(
        tmp.join("pyproject.toml"),
        "[project]\nname = \"demo\"\nrequires-python = \">=3.14\"\n",
    )
    .unwrap();
    fs::write(tmp.join("app.py"), "import os\nx = os.getenv('MY_KEY')\ndef broken(:\n    pass\n").unwrap();
    let body: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let py001 = body["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "PY001")
        .unwrap_or_else(|| panic!("missing PY001: {body}"));
    let msg = py001["message"].as_str().unwrap();
    assert!(msg.contains("pyproject.toml") && msg.contains(">=3.14") && msg.contains("updating codemap-lint"), "{msg}");
    fs::remove_dir_all(tmp).unwrap();

    // Without newer requires-python, PY001 must not suggest updating codemap-lint
    let old = tempfile_dir("py001-no-upgrade-hint");
    fs::write(
        old.join("pyproject.toml"),
        "[project]\nname = \"demo\"\nrequires-python = \">=3.11\"\n",
    )
    .unwrap();
    fs::write(old.join("app.py"), "import os\nx = os.getenv('MY_KEY')\ndef broken(:\n    pass\n").unwrap();
    let old_body: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", old.to_str().unwrap(), "--check", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let old_msg = old_body["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "PY001")
        .unwrap()["message"]
        .as_str()
        .unwrap();
    assert!(!old_msg.contains("updating codemap-lint"), "{old_msg}");
    fs::remove_dir_all(old).unwrap();
}

#[test]
fn mcp_python_nested_tools_and_enum_names() {
    let tmp = tempfile_dir("mcp-py-nested-enum");
    fs::write(
        tmp.join("server.py"),
        "from enum import Enum\nfrom mcp.server.mcpserver import MCPServer\n\n\
         class GitTools(str, Enum):\n    STATUS = \"git_status\"\n\n\
         def create_server():\n    server = MCPServer(\"demo\")\n\n    \
         @server.tool(name=\"fetch\")\n    def do_fetch(url: str) -> str:\n        return url\n\n    \
         @server.tool(name=GitTools.STATUS.value)\n    def status() -> str:\n        return \"ok\"\n\n    \
         return server\n",
    )
    .unwrap();

    let body: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", "/mcp/tools/", "--kind", "route", "--json"])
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
    assert!(paths.contains(&"/mcp/tools/fetch"), "{body}");
    assert!(paths.contains(&"/mcp/tools/git_status"), "{body}");

    let outline = String::from_utf8(
        Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--outline", "server.py"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(outline.contains("/mcp/tools/fetch") && outline.contains("/mcp/tools/git_status"), "{outline}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn mcp_fastmcp_ts_add_tool_and_add_resource() {
    let tmp = tempfile_dir("mcp-fastmcp-ts");
    fs::write(
        tmp.join("server.ts"),
        "import { FastMCP } from \"fastmcp\";\nconst server = new FastMCP({ name: \"demo\", version: \"1.0.0\" });\n\n\
         server.addTool({\n  description: \"Greet someone\",\n  execute: async ({ name }) => `hi ${name}`,\n  name: \"greet\",\n});\n\n\
         server.addResource({\n  async load() { return { text: \"ok\" }; },\n  name: \"App Logs\",\n  uri: \"file:///logs/app.log\",\n});\n",
    )
    .unwrap();

    let body: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", "/mcp/", "--kind", "route", "--json"])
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
    assert!(paths.contains(&"/mcp/tools/greet"), "{body}");
    assert!(paths.contains(&"/mcp/resources/file:///logs/app.log"), "{body}");

    let outline = String::from_utf8(
        Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--outline", "server.ts"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(outline.contains("TOOL /mcp/tools/greet"), "{outline}");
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
fn compatibility_ignores_sibling_go_modules_urls_and_parens_and_handles_line_comments() {
    let tmp = tempfile_dir("compat-recheck");
    fs::write(
        tmp.join("go.mod"),
        "module demo\n\ngo 1.24\n\nrequire (\n\tgithub.com/gin-gonic/gin v1.10.0\n\tgithub.com/gin-gonic/gin-swagger v2.0.0\n)\n",
    )
    .unwrap();
    fs::write(
        tmp.join("pyproject.toml"),
        "[project]\nname = \"demo\"\nrequires-python = \">=3.11\"\ndependencies = [\n  \"fastapi @ https://example.com/fastapi-1.0.tar.gz\",\n  \"flask (<4.0.0)\",\n]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("package.json"),
        "{\"dependencies\": {\"express\": \"npm:foo20@^4.0.0\", \"next\": \"^17.0.0 || ^15.0.0\"}}\n",
    )
    .unwrap();
    // Line comment containing `/*` and Go raw string ending in backslash must not break masking.
    fs::write(
        tmp.join("routes.go"),
        "package main\n\nimport \"github.com/gofiber/fiber/v3\"\n\n// matches /*\nvar p = `C:\\path\\`\nfunc f(app fiber.Router) {\n\tr := app.Group(\"/x\").UnknownChain(mw)\n\tr.Get(\"/real\", h)\n}\n",
    )
    .unwrap();

    let doctor: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--doctor", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let hints = doctor.get("version_hints").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    assert!(hints.is_empty(), "expected no false-positive version hints, got: {hints:?}");

    let check: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let diags = check["diagnostics"].as_array().cloned().unwrap_or_default();
    assert!(
        diags.iter().any(|d| d["code"] == "ROUTE001" && d["file"] == "routes.go"),
        "expected ROUTE001 on routes.go despite `// /*` and raw string backslash, got: {diags:?}"
    );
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
fn flask_resolves_blueprint_imports_inside_if_and_try_blocks() {
    let tmp = tempfile_dir("flask-nested-block-imports");
    fs::create_dir_all(tmp.join("app/admin")).unwrap();
    fs::create_dir_all(tmp.join("app/beta")).unwrap();
    fs::write(
        tmp.join("app/__init__.py"),
        "from flask import Flask\n\n"
            .to_string()
            + "def create_app(cfg):\n"
            + "    app = Flask(__name__)\n"
            + "    if cfg.get('ENABLE_ADMIN'):\n"
            + "        from .admin import admin_bp\n"
            + "        app.register_blueprint(admin_bp, url_prefix='/admin')\n"
            + "    try:\n"
            + "        from .beta import beta_bp\n"
            + "        app.register_blueprint(beta_bp, url_prefix='/beta')\n"
            + "    except ImportError:\n"
            + "        pass\n"
            + "    return app\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/admin/__init__.py"),
        "from flask import Blueprint\n\n"
            .to_string()
            + "admin_bp = Blueprint('admin', __name__)\n\n"
            + "@admin_bp.route('/users')\n"
            + "def list_users():\n"
            + "    return []\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/beta/__init__.py"),
        "from flask import Blueprint\n\n"
            .to_string()
            + "beta_bp = Blueprint('beta', __name__)\n\n"
            + "@beta_bp.get('/flags')\n"
            + "def list_flags():\n"
            + "    return []\n",
    )
    .unwrap();

    let body: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", "/admin/users", "--kind", "route", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(
        body["routes"].as_array().is_some_and(|a| a.iter().any(|r| r["path"] == "/admin/users")),
        "expected /admin/users from if-block import: {body}"
    );
    let beta: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", "/beta/flags", "--kind", "route", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(
        beta["routes"].as_array().is_some_and(|a| a.iter().any(|r| r["path"] == "/beta/flags")),
        "expected /beta/flags from try-block import: {beta}"
    );
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn mcp_python_outline_includes_nested_tool_routes() {
    let tmp = tempfile_dir("mcp-py-nested-outline");
    fs::write(
        tmp.join("server.py"),
        "from mcp.server.fastmcp import FastMCP\n\n"
            .to_string()
            + "def create_server():\n"
            + "    mcp = FastMCP('demo')\n\n"
            + "    @mcp.tool(name='nested_ping')\n"
            + "    def ping() -> str:\n"
            + "        return 'pong'\n\n"
            + "    return mcp\n",
    )
    .unwrap();
    let outline = String::from_utf8(
        Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--outline", "server.py"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(outline.contains("TOOL /mcp/tools/nested_ping"), "outline missing nested MCP tool: {outline}");
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn check_and_check_docs_emit_valid_sarif_210() {
    let tmp = tempfile_dir("sarif-output");
    fs::create_dir_all(tmp.join("templates")).unwrap();
    fs::write(
        tmp.join("app.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n@app.post('/api/orders')\ndef create_order():\n    return {'ok': True}\n",
    )
    .unwrap();
    fs::write(
        tmp.join("templates/orders.html"),
        "<button hx-get=\"/api/orders\">Create</button>\n",
    )
    .unwrap();
    fs::write(tmp.join("AGENTS.md"), "Check `src/missing_file.rs`.\n").unwrap();

    let check_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--format", "sarif"])
        .output()
        .unwrap();
    assert_eq!(check_out.status.code(), Some(1));
    let sarif: serde_json::Value = serde_json::from_slice(&check_out.stdout).unwrap();
    assert_eq!(sarif["version"], "2.1.0");
    assert_eq!(sarif["runs"][0]["tool"]["driver"]["name"], "codemap-lint");
    let results = sarif["runs"][0]["results"].as_array().unwrap();
    assert!(
        results.iter().any(|r| {
            r["ruleId"] == "method_mismatches"
                && r["level"] == "error"
                && r["locations"][0]["physicalLocation"]["artifactLocation"]["uri"] == "templates/orders.html"
                && r["locations"][0]["physicalLocation"]["region"]["startLine"] == 1
        }),
        "missing expected SARIF method_mismatches result: {sarif}"
    );

    let docs_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check-docs", "--format", "sarif"])
        .output()
        .unwrap();
    assert_eq!(docs_out.status.code(), Some(1));
    let docs_sarif: serde_json::Value = serde_json::from_slice(&docs_out.stdout).unwrap();
    assert_eq!(docs_sarif["version"], "2.1.0");
    let doc_results = docs_sarif["runs"][0]["results"].as_array().unwrap();
    assert!(
        doc_results.iter().any(|r| {
            r["ruleId"] == "doc_issues"
                && r["locations"][0]["physicalLocation"]["artifactLocation"]["uri"] == "AGENTS.md"
                && r["locations"][0]["physicalLocation"]["region"]["startLine"] == 1
        }),
        "missing expected SARIF doc_issues result: {docs_sarif}"
    );

    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn check_docs_v2_verifies_agent_doc_interop_and_size_limit() {
    let tmp = tempfile_dir("check-docs-v2");
    fs::write(tmp.join("AGENTS.md"), "# Agent Rules\nKeep edits focused.\n").unwrap();
    fs::write(tmp.join("CLAUDE.md"), "# Claude Rules\nCopied instructions.\n").unwrap();

    // Unlinked AGENTS.md + CLAUDE.md warns with exit 0 by default.
    let warn = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check-docs"])
        .output()
        .unwrap();
    assert_eq!(warn.status.code(), Some(0));
    let warn_text = String::from_utf8(warn.stdout).unwrap();
    assert!(warn_text.contains("[agent-docs] CLAUDE.md:"), "missing agent-docs warning: {warn_text}");
    assert!(warn_text.contains("without symlink or @AGENTS.md"), "{warn_text}");

    // --strict turns agent_doc_issues into exit 1.
    let strict_fail = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check-docs", "--strict", "--json"])
        .output()
        .unwrap();
    assert_eq!(strict_fail.status.code(), Some(1));
    let body: serde_json::Value = serde_json::from_slice(&strict_fail.stdout).unwrap();
    assert!(
        body["agent_doc_issues"].as_array().is_some_and(|a| a.iter().any(|i| i["kind"] == "unlinked_agent_docs")),
        "missing unlinked_agent_docs JSON: {body}"
    );

    // Linking CLAUDE.md with @AGENTS.md clears the interop warning.
    fs::write(tmp.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
    let linked_ok = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check-docs", "--strict", "--json"])
        .output()
        .unwrap();
    assert_eq!(linked_ok.status.code(), Some(0), "stdout: {}", String::from_utf8_lossy(&linked_ok.stdout));
    let ok_body: serde_json::Value = serde_json::from_slice(&linked_ok.stdout).unwrap();
    assert!(ok_body.get("agent_doc_issues").is_none(), "expected no agent_doc_issues: {ok_body}");

    // AGENTS.md exceeding 32 KiB triggers size_limit warning (exit 0 default, exit 1 --strict).
    fs::write(tmp.join("AGENTS.md"), "a".repeat(33 * 1024)).unwrap();
    let big_warn = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check-docs"])
        .output()
        .unwrap();
    assert_eq!(big_warn.status.code(), Some(0));
    let big_text = String::from_utf8(big_warn.stdout).unwrap();
    assert!(big_text.contains("exceeds 32 KiB"), "missing size limit warning: {big_text}");

    let big_strict = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check-docs", "--strict", "--json"])
        .output()
        .unwrap();
    assert_eq!(big_strict.status.code(), Some(1));
    let big_body: serde_json::Value = serde_json::from_slice(&big_strict.stdout).unwrap();
    assert!(
        big_body["agent_doc_issues"].as_array().is_some_and(|a| a.iter().any(|i| i["kind"] == "size_limit")),
        "missing size_limit JSON: {big_body}"
    );

    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn generate_baseline_and_ratchet_new_issues() {
    let tmp = tempfile_dir("baseline-ratchet");
    fs::create_dir_all(tmp.join("templates")).unwrap();
    fs::write(
        tmp.join("app.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n@app.post('/api/orders')\ndef create_order():\n    return {'ok': True}\n",
    )
    .unwrap();
    fs::write(
        tmp.join("templates/orders.html"),
        "<button hx-get=\"/api/orders\">Create</button>\n<button hx-post=\"/api/legacy-missing\">Old</button>\n",
    )
    .unwrap();
    let baseline_path = tmp.join(".codemap-baseline.toml");

    let gen_out = Command::new(bin())
        .args([
            "--root",
            tmp.to_str().unwrap(),
            "--check",
            "--generate-baseline",
            baseline_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(gen_out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&gen_out.stderr));
    let base_text = fs::read_to_string(&baseline_path).unwrap();
    assert!(base_text.contains("[baseline]"), "baseline missing header: {base_text}");
    assert!(base_text.contains("GET /api/orders"), "baseline missing method mismatch: {base_text}");
    assert!(base_text.contains("/api/legacy-missing"), "baseline missing unmapped fetch: {base_text}");

    // Existing issues are suppressed by baseline.
    let ok = Command::new(bin())
        .args([
            "--root",
            tmp.to_str().unwrap(),
            "--check",
            "--baseline",
            baseline_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(ok.status.code(), Some(0), "stdout: {}", String::from_utf8_lossy(&ok.stdout));

    // A newly introduced broken route still fails and reports only the new issue.
    fs::write(
        tmp.join("templates/orders.html"),
        "<button hx-get=\"/api/orders\">Create</button>\n<button hx-post=\"/api/legacy-missing\">Old</button>\n<button hx-delete=\"/api/new-broken\">New</button>\n",
    )
    .unwrap();
    let fail = Command::new(bin())
        .args([
            "--root",
            tmp.to_str().unwrap(),
            "--check",
            "--baseline",
            baseline_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(fail.status.code(), Some(1));
    let body: serde_json::Value = serde_json::from_slice(&fail.stdout).unwrap();
    assert!(body.get("method_mismatches").is_none(), "baselined mismatch should be suppressed: {body}");
    let unmapped = body["unmapped_fetches"].as_array().unwrap();
    assert_eq!(unmapped.len(), 1, "expected only new unmapped fetch: {body}");
    assert_eq!(unmapped[0]["raw"], "/api/new-broken");

    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn mcp_lean_exposes_five_core_tools_and_rejects_flag_without_mcp() {
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;

    let bad = Command::new(bin()).args(["--lean", "--check"]).output().unwrap();
    assert_eq!(bad.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("--lean requires mcp"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&bad.stderr)
    );

    let tmp = tempfile_dir("mcp-lean");
    fs::write(
        tmp.join("server.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/ping')\ndef ping():\n    return {}\n",
    )
    .unwrap();

    let mut child = Command::new(bin())
        .args(["mcp", "--lean", "--root"])
        .arg(&tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();

    writeln!(
        input,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "codemap-lint-test", "version": "1"}
            }
        })
    )
    .unwrap();
    let init: Value = serde_json::from_str(&output.next().unwrap().unwrap()).unwrap();
    assert!(init.get("error").is_none(), "{init}");
    writeln!(input, "{}", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();

    writeln!(input, "{}", json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}})).unwrap();
    let listed: Value = serde_json::from_str(&output.next().unwrap().unwrap()).unwrap();
    let tools = listed["result"]["tools"].as_array().unwrap();
    let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort();
    assert_eq!(names, vec!["check", "check_docs", "diff", "find", "trace"]);
    for tool in tools {
        assert_eq!(tool["annotations"]["readOnlyHint"], true, "tool missing readOnlyHint: {tool}");
    }

    drop(input);
    let _ = child.wait();
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn pr_summary_reports_routes_wiring_errors_and_unprotected_mutating_routes() {
    let tmp = tempfile_dir("pr-summary");
    fs::create_dir_all(tmp.join("templates")).unwrap();
    fs::write(
        tmp.join("app.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n\n@app.post('/api/orders')\ndef create_order():\n    return {'ok': True}\n",
    )
    .unwrap();
    fs::write(
        tmp.join("templates/orders.html"),
        "<button hx-post=\"/api/orders\">Create</button>\n",
    )
    .unwrap();
    git_cmd(&tmp, &["init"]);
    git_cmd(&tmp, &["add", "."]);
    git_cmd(&tmp, &["commit", "-m", "Initial"]);

    // Change POST -> GET (breaks HTMX caller) and add an unprotected DELETE route.
    fs::write(
        tmp.join("app.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n\n@app.get('/api/orders')\ndef create_order():\n    return {'ok': True}\n\n@app.delete('/api/admin/reset')\ndef reset_admin():\n    return {'reset': True}\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--diff", "HEAD", "--pr-summary", "--strict"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let md = String::from_utf8(out.stdout).unwrap();
    assert!(md.contains("## codemap-lint PR Summary"), "missing header: {md}");
    assert!(md.contains("### Impacted Routes"), "missing routes section: {md}");
    assert!(md.contains("/api/orders"), "missing /api/orders: {md}");
    assert!(md.contains("### Wiring Errors"), "missing wiring errors section: {md}");
    assert!(md.contains("Method mismatch"), "missing method mismatch: {md}");
    assert!(md.contains("### Unprotected Mutating Routes (Heuristic)"), "missing unprotected section: {md}");
    assert!(md.contains("/api/admin/reset"), "missing unprotected route: {md}");

    let json_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--diff", "HEAD", "--pr-summary", "--json"])
        .output()
        .unwrap();
    assert_eq!(json_out.status.code(), Some(0));
    let body: serde_json::Value = serde_json::from_slice(&json_out.stdout).unwrap();
    assert!(
        body["unprotected_route_warnings"].as_array().is_some_and(|a| a.iter().any(|w| w["path"] == "/api/admin/reset")),
        "missing unprotected_route_warnings in JSON: {body}"
    );

    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn test_phase1_outline_registry_and_syntax_gaps() {
    let tmp = tempfile_dir("phase1-syntax-gaps");
    fs::create_dir_all(tmp.join("app/api/items")).unwrap();
    fs::create_dir_all(tmp.join("src")).unwrap();

    // Next.js App Router .mts route file
    fs::write(
        tmp.join("app/api/items/route.mts"),
        "export async function GET() { return new Response('ok'); }\n",
    )
    .unwrap();

    // Java 21 text block with braces/comments followed by Spring 6 @GetExchange
    fs::write(
        tmp.join("src/ItemsClient.java"),
        "import org.springframework.web.service.annotation.GetExchange;\n\
         import org.springframework.web.service.annotation.HttpExchange;\n\
         @HttpExchange(\"/api/v2\")\n\
         public interface ItemsClient {\n\
             String TEMPLATE = \"\"\"\n\
                 { \"not\": \"code\", \"url\": \"//fake\" }\n\
                 \"\"\";\n\
             @GetExchange(\"/items\")\n\
             String listItems();\n\
         }\n",
    )
    .unwrap();

    // Outline via unified ALL_ADAPTERS registry includes Next.js and Spring
    let next_outline = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--outline", "app/api/items/route.mts", "--json"])
        .output()
        .unwrap();
    assert_eq!(next_outline.status.code(), Some(0));
    let next_text = String::from_utf8_lossy(&next_outline.stdout);
    assert!(next_text.contains("/api/items"), "missing Next.js .mts route in outline: {next_text}");

    let spring_outline = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--outline", "src/ItemsClient.java", "--json"])
        .output()
        .unwrap();
    assert_eq!(spring_outline.status.code(), Some(0));
    let spring_text = String::from_utf8_lossy(&spring_outline.stdout);
    assert!(spring_text.contains("/api/v2/items"), "missing Spring @GetExchange route in outline: {spring_text}");

    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn test_phase1_doctor_manifest_compatibility() {
    let tmp = tempfile_dir("phase1-compat");
    fs::write(
        tmp.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2027\"\n\n[dependencies]\naxum = \"0.9\"\n",
    )
    .unwrap();
    fs::write(
        tmp.join("pom.xml"),
        "<project><parent><artifactId>spring-boot-starter-parent</artifactId><version>5.0.0</version></parent><properties><java.version>29</java.version></properties></project>\n",
    )
    .unwrap();
    fs::write(
        tmp.join("pyproject.toml"),
        "[project]\nname = \"demo\"\nversion = \"0.1.0\"\ndependencies = [\"mcp>=2.0\"]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("package.json"),
        "{\"dependencies\": {\"@modelcontextprotocol/sdk\": \"^2.0.0\"}}\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--doctor", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let hints = body["version_hints"].as_array().expect("version_hints array");
    let pkgs: Vec<&str> = hints.iter().filter_map(|h| h["package"].as_str()).collect();
    for expected in ["edition", "axum", "spring-boot", "java", "mcp", "@modelcontextprotocol/sdk"] {
        assert!(pkgs.contains(&expected), "missing hint for {expected} in {hints:?}");
    }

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
fn test_phase3_declarative_route_rules() {
    let tmp = tempfile_dir("phase3-route-rules");
    fs::write(
        tmp.join(".codemap.toml"),
        "[[route_rules]]\n\
         name = \"internal-py\"\n\
         extensions = [\".py\"]\n\
         hint = \"@my_route\"\n\
         method = \"POST\"\n\
         prefix = \"/api/v3\"\n\
         pattern = '@my_route\\(\"(?P<path>/[^\"]+)\"\\)'\n",
    )
    .unwrap();
    fs::write(
        tmp.join("server.py"),
        "@my_route(\"/items\")\ndef create_item():\n    return {}\n",
    )
    .unwrap();
    fs::write(
        tmp.join("router.ts"),
        "import Router from '@koa/router';\nconst router = new Router();\nrouter.get('/api/koa/users', () => {});\n",
    )
    .unwrap();
    fs::write(
        tmp.join("client.js"),
        "fetch('/api/v3/items', { method: 'POST' });\nfetch('/api/koa/users', { method: 'GET' });\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "stdout: {}", String::from_utf8_lossy(&out.stdout));
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["unmapped_fetches"].as_array().map(|a| a.len()).unwrap_or(0), 0, "{body}");
    assert_eq!(body["method_mismatches"].as_array().map(|a| a.len()).unwrap_or(0), 0, "{body}");

    let doctor = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--doctor", "--json"])
        .output()
        .unwrap();
    assert_eq!(doctor.status.code(), Some(0));
    let doc_body: serde_json::Value = serde_json::from_slice(&doctor.stdout).unwrap();
    let detected = doc_body["detected_frameworks"].as_array().unwrap();
    assert!(
        detected.iter().any(|v| v == "custom_rules"),
        "expected custom_rules in doctor detected_frameworks: {detected:?}"
    );

    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn spring_unicode_and_kotlin_outlines_preserve_real_routes() {
    let root = tempfile_dir("spring-unicode-kotlin");
    fs::write(
        root.join("GreetingController.java"),
        r#"@RestController
class GreetingController {
    @GetMapping("/api/สวัสดี🙂")
    public String greeting() { return "hi"; }
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("WindowsController.kt"),
        r####"@RestController
class WindowsController {
    val path = """C:\tmp\"""
    @GetMapping("/api/windows")
    fun windows(): String = "ok"
}
"####,
    )
    .unwrap();
    for (file, route) in [
        ("GreetingController.java", "/api/สวัสดี🙂"),
        ("WindowsController.kt", "/api/windows"),
    ] {
        let out = Command::new(bin())
            .current_dir(&root)
            .args(["--outline", file, "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(
            body["items"].as_array().unwrap().iter().any(|item| {
                item["kind"] == "method" && item["route"] == format!("GET {route}")
            }),
            "{body}"
        );

        let out = Command::new(bin())
            .current_dir(&root)
            .args(["--find", route, "--kind", "route", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["routes"][0]["path"], route, "{body}");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn spring_exchange_requires_a_server_binding_for_wiring() {
    let root = tempfile_dir("spring-exchange-binding");
    fs::write(
        root.join("Remote.java"),
        r#"package clients;
@HttpExchange("/api")
interface Remote {
    @GetExchange("/remote")
    String call();
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("Published.java"),
        r#"package contracts;
@HttpExchange("/api")
public interface Published {
    @GetExchange("/published")
    String call();
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("Publisher.java"),
        r#"package server;
import contracts.Published; // The implementation is in another package.
@RestController
class Publisher implements Published {
    public String call() { return "ok"; }
    @GetExchange("/api/direct")
    public String direct() { return "ok"; }
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("client.js"),
        "fetch('/api/remote');\nfetch('/api/published');\nfetch('/api/direct');\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let unmapped = body["unmapped_fetches"].as_array().unwrap();
    assert_eq!(unmapped.len(), 1, "{body}");
    assert_eq!(unmapped[0]["raw"], "/api/remote", "{body}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn configured_routes_appear_in_outline_and_doctor_on_their_own() {
    let root = tempfile_dir("configured-route-tools");
    fs::write(
        root.join(".codemap.toml"),
        r#"[[route_rules]]
name = "internal"
extensions = [".ts", ".py"]
method = "GET"
pattern = '''mount\("(?P<path>[^"]+)"\)'''
"#,
    )
    .unwrap();
    for (file, path) in [("routes.ts", "/api/ts"), ("routes.py", "/api/py")] {
        fs::write(root.join(file), format!("mount(\"{path}\")\n")).unwrap();
        let out = Command::new(bin())
            .current_dir(&root)
            .args(["--outline", file, "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["items"][0]["name"], format!("GET {path}"), "{body}");
    }
    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--doctor", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        body["detected_frameworks"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("custom_rules")),
        "{body}"
    );
    fs::remove_dir_all(root).unwrap();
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
fn wiring_checks_keep_exact_template_methods_and_all_optional_segments() {
    let root = tempfile_dir("optional-and-exact-methods");
    fs::write(root.join("api.py"), "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/items/{id}')\ndef get(id): return {}\n@app.post('/api/items/new')\ndef create(): return {}\n").unwrap();
    fs::write(root.join("server.js"), "const express = require('express');\nconst app = express();\napp.get('/api/files/:a?/:b?/:c?/:d?/:e?/:f?/info', handler);\n").unwrap();
    fs::write(root.join("client.js"), "function save(id) { return fetch(`/api/items/${id}`, { method: 'POST' }); }\nfetch('/api/files/info');\nfetch('/api/files/x/y/z/w/v/u/info');\n").unwrap();
    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(body.get("unmapped_fetches").is_none(), "{body}");
    let methods = body["method_mismatches"].as_array().unwrap();
    assert_eq!(methods.len(), 1, "{body}");
    assert_eq!(methods[0]["allowed"], serde_json::json!(["GET"]), "{body}");
    assert_eq!(methods[0]["norm"], "/api/items/{}", "{body}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn rust_routes_keep_full_module_paths_and_multiple_mounts() {
    let root = tempfile_dir("rust-nested-module-mounts");
    for module in ["admin", "public"] {
        let dir = root.join("src").join(module);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("mod.rs"), "pub mod handlers;\n").unwrap();
        fs::write(
            dir.join("handlers.rs"),
            "use rocket::get;\n#[get(\"/health\")]\npub fn health() {}\n",
        )
        .unwrap();
    }
    fs::write(
        root.join("src/main.rs"),
        r#"
use rocket::{build, routes};
mod admin;
mod public;
fn rocket() {
    build().mount("/api/admin", routes![admin::handlers::health])
        .mount("/api/admin-legacy", routes![crate::admin::handlers::health])
        .mount("/api/public", routes![public::handlers::health]);
}
"#,
    )
    .unwrap();
    fs::write(root.join("client.js"), "fetch('/api/admin/health');\nfetch('/api/admin-legacy/health');\nfetch('/api/public/health');\n").unwrap();
    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--check", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["coverage"]["matched_paths"], 3, "{body}");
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
fn test_bug_fixes_trpc_rust_django_sarif_and_unborn_head() {
    // Bug #4: tRPC nested shorthand sub-router preserves parent prefix
    let tmp_trpc = tempfile_dir("bug4-trpc");
    fs::write(
        tmp_trpc.join("server.ts"),
        "import { initTRPC } from '@trpc/server';\n\
         const t = initTRPC.create();\n\
         const postRouter = t.router({ list: t.procedure.query(() => []) });\n\
         export const appRouter = t.router({ admin: { postRouter } });\n",
    )
    .unwrap();
    fs::write(
        tmp_trpc.join("client.ts"),
        "export function load(trpc: any) { return trpc.admin.postRouter.list.useQuery(); }\n",
    )
    .unwrap();
    let out_trpc = Command::new(bin())
        .args(["--root", tmp_trpc.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(out_trpc.status.code(), Some(0), "stdout: {}", String::from_utf8_lossy(&out_trpc.stdout));
    let body_trpc: serde_json::Value = serde_json::from_slice(&out_trpc.stdout).unwrap();
    assert_eq!(body_trpc["unmapped_fetches"].as_array().map(|a| a.len()).unwrap_or(0), 0, "{body_trpc}");
    fs::remove_dir_all(tmp_trpc).unwrap();

    // Bug #6: Rust web multi-module handlers with identical names keep distinct prefixes
    let tmp_rs = tempfile_dir("bug6-rust-web");
    fs::create_dir_all(tmp_rs.join("src")).unwrap();
    fs::write(tmp_rs.join("src/v1.rs"), "use rocket::get;\n#[get(\"/health\")]\npub fn health() {}\n").unwrap();
    fs::write(tmp_rs.join("src/v2.rs"), "use rocket::get;\n#[get(\"/health\")]\npub fn health() {}\n").unwrap();
    fs::write(
        tmp_rs.join("src/main.rs"),
        "use rocket::{routes, build};\n\
         fn rocket() { build().mount(\"/api/v1\", routes![v1::health]).mount(\"/api/v2\", routes![v2::health]); }\n",
    )
    .unwrap();
    fs::write(
        tmp_rs.join("client.js"),
        "fetch('/api/v1/health');\nfetch('/api/v2/health');\n",
    )
    .unwrap();
    let out_rs = Command::new(bin())
        .args(["--root", tmp_rs.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(out_rs.status.code(), Some(0), "stdout: {}", String::from_utf8_lossy(&out_rs.stdout));
    fs::remove_dir_all(tmp_rs).unwrap();

    // Bug #7: Django comment containing "ninja" doesn't enable Ninja decorator extraction
    let tmp_dj = tempfile_dir("bug7-django");
    fs::write(
        tmp_dj.join("views.py"),
        "from django.http import JsonResponse\n\
         # ninja comment only\n\
         @client.get(\"/not-a-route\")\n\
         def helper():\n    return JsonResponse({})\n",
    )
    .unwrap();
    let out_dj = Command::new(bin())
        .args(["--root", tmp_dj.to_str().unwrap(), "--find", "/not-a-route", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert_eq!(out_dj.status.code(), Some(0));
    let body_dj: serde_json::Value = serde_json::from_slice(&out_dj.stdout).unwrap();
    assert_eq!(body_dj["routes"].as_array().map(|a| a.len()).unwrap_or(0), 0, "{body_dj}");
    fs::remove_dir_all(tmp_dj).unwrap();

    // Bug #8: SARIF output for --check --diff --format sarif includes doc_issues message text
    let tmp_sarif = tempfile_dir("bug8-sarif");
    git_cmd(&tmp_sarif, &["init"]);
    fs::write(tmp_sarif.join("api.py"), "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/ok')\ndef ok(): return {}\n").unwrap();
    fs::write(tmp_sarif.join("README.md"), "See `/api/ok`.\n").unwrap();
    git_cmd(&tmp_sarif, &["add", "."]);
    git_cmd(&tmp_sarif, &["commit", "-m", "init"]);
    fs::write(tmp_sarif.join("README.md"), "See `/api/missing_route`.\n").unwrap();
    let out_sarif = Command::new(bin())
        .args(["--root", tmp_sarif.to_str().unwrap(), "--check", "--diff", "--format", "sarif"])
        .output()
        .unwrap();
    let sarif: serde_json::Value = serde_json::from_slice(&out_sarif.stdout).unwrap();
    let results = sarif["runs"][0]["results"].as_array().unwrap();
    let doc_res: Vec<_> = results.iter().filter(|r| r["ruleId"] == "doc_issues").collect();
    assert!(!doc_res.is_empty(), "expected doc_issues in SARIF: {sarif}");
    for r in doc_res {
        let text = r["message"]["text"].as_str().unwrap_or("");
        assert!(text.contains("Missing ") && !text.ends_with(": "), "bad SARIF message: {text}");
    }
    fs::remove_dir_all(tmp_sarif).unwrap();

    // Bug #10: unborn HEAD with --diff <ref> reports explicit error instead of deleting all files
    let tmp_git = tempfile_dir("bug10-unborn");
    git_cmd(&tmp_git, &["init"]);
    fs::write(tmp_git.join("a.py"), "def foo():\n    return 1\n").unwrap();
    git_cmd(&tmp_git, &["add", "a.py"]);
    git_cmd(&tmp_git, &["commit", "-m", "init"]);
    git_cmd(&tmp_git, &["branch", "other"]);
    git_cmd(&tmp_git, &["checkout", "--orphan", "unborn"]);
    let out_git = Command::new(bin())
        .args(["--root", tmp_git.to_str().unwrap(), "--diff", "other", "--json"])
        .output()
        .unwrap();
    let body_git: serde_json::Value = serde_json::from_slice(&out_git.stdout).unwrap();
    assert_eq!(body_git["scan_coverage"]["reason"], "unborn_head", "{body_git}");
    fs::remove_dir_all(tmp_git).unwrap();
}

#[test]
fn test_bug_fixes_js_corrupt_cache_and_multiline_callback() {
    // Bug #2 & #11: corrupt js-*.json cache entry falls back safely; multiline template literal doesn't panic
    let tmp = tempfile_dir("bug2-11-js-cache");
    let cache_dir = tmp.join("cache");
    fs::write(
        tmp.join("app.js"),
        "document.getElementById('btn').addEventListener('click', () => {\n\
           fetch('/api/ping');\n\
           const s = `line1\n\
         line2\n\
         line3`;\n\
           return s;\n\
         });\n",
    )
    .unwrap();
    fs::write(
        tmp.join("api.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/ping')\ndef ping(): return {'ok': True}\n",
    )
    .unwrap();

    // Warm cache
    let warm = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--parse-cache", cache_dir.to_str().unwrap(), "--outline", "app.js"])
        .output()
        .unwrap();
    assert_eq!(warm.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&warm.stderr));

    // Corrupt every js-*.json entry with valid key/hash but out-of-bounds line/column
    for entry in fs::read_dir(&cache_dir).unwrap() {
        let p = entry.unwrap().path();
        if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("js-")) {
            let mut val: serde_json::Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
            if let Some(tokens) = val.get_mut(1).and_then(|v| v.as_array_mut())
                && let Some(first) = tokens.first_mut().and_then(|v| v.as_array_mut())
            {
                first[1] = serde_json::json!(9999);
                first[2] = serde_json::json!(9999);
            }
            fs::write(&p, serde_json::to_vec(&val).unwrap()).unwrap();
        }
    }

    let after_corrupt = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--parse-cache", cache_dir.to_str().unwrap(), "--outline", "app.js"])
        .output()
        .unwrap();
    assert_eq!(
        after_corrupt.status.code(),
        Some(0),
        "expected graceful fallback on corrupt js cache, stderr: {}",
        String::from_utf8_lossy(&after_corrupt.stderr)
    );

    fs::remove_dir_all(tmp).unwrap();
}
