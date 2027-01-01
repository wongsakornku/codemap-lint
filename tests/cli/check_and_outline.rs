use std::fs;
use std::process::Command;
use crate::common::{bin, tempfile_dir};

#[test]
fn version_prints_crate_version() {
    let out = Command::new(bin()).arg("--version").output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.trim(), concat!("codemap-lint ", env!("CARGO_PKG_VERSION")));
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
        "  POST /orders -> create_order() [emits: order.created] :6-13\n",
        "  GET /orders/{id} -> get_order(id: int) :16-17\n",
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
        ("server.js", "server.js:\n  GET /api/route :3\n  -> GET /api/upstream\n  -> GET /api/report/{}\n"),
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
        "api.py:\n  POST /api/orders -> create_order() [emits: order.created] :5-7\n",
        "static/orders.js:\n  #save-order -> POST /api/orders\n",
        "static/página.html:\n  #save-order :1\n",
    );
    let summary_prefix = "3 files, 3 bridges\napi.py\nstatic/orders.js\n";
    let summary = format!("{summary_prefix}static/página.html\n");
    let compact_budget_num = (compact.chars().count() + 1) / 4;
    let full_budget_num = (compact.chars().count() + "... [budget: 99/99 tok, level: 0]".len() + 1) / 4;
    let bridges_budget_num = (bridges.chars().count() + "... [budget: 99/99 tok, level: 1]".len() + 1) / 4;
    for (budget, level, body, flags) in [
        (full_budget_num, 0, compact.as_str(), full_flags.as_slice()),
        (compact_budget_num - 1, 1, bridges, &[]),
        (full_budget_num - 1, 1, bridges, &full_flags),
        (bridges_budget_num - 1, 2, summary.as_str(), &[]),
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
