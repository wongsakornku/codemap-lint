use std::fs;
use std::process::Command;
use crate::common::{bin, tempfile_dir};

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
