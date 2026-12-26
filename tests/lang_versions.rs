use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Output};

fn fixture_dir(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("lang_versions")
        .join(name)
}

fn run_cli(root: &PathBuf, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_codemap-lint"))
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .expect("run codemap-lint")
}

fn run_json(root: &PathBuf, args: &[&str]) -> (Output, Value) {
    let out = run_cli(root, args);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let val: Value = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!(
            "invalid JSON for args {args:?}: {e}\nstdout:\n{stdout}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        )
    });
    (out, val)
}

#[test]
fn python312_fixture_outline_find_and_check() {
    let root = fixture_dir("python312");
    let (out, outline) = run_json(&root, &["--outline", "app.py", "--json"]);
    assert!(out.status.success(), "{outline}");
    let items = outline["items"].as_array().expect("items array");
    assert!(
        items.iter().any(|i| i["kind"] == "type" && i["name"] == "UserId"),
        "expected type UserId in {items:?}"
    );
    assert!(
        items.iter().any(|i| {
            i["route"]
                .as_str()
                .is_some_and(|e| e.contains("/api/py/items/{item_id}"))
        }),
        "expected FastAPI route in {items:?}"
    );

    let (out, found) = run_json(&root, &["--find", "UserId", "--json"]);
    assert!(out.status.success(), "{found}");
    let defs = found["python"]["definitions"].as_array().expect("definitions");
    assert!(
        defs.iter().any(|d| d["kind"] == "TypeAlias" && d["name"] == "UserId"),
        "expected TypeAlias UserId in {defs:?}"
    );

    let (out, check) = run_json(&root, &["--check", "--json"]);
    assert!(out.status.success(), "check failed: {check}");
    let diags = check["diagnostics"].as_array().cloned().unwrap_or_default();
    assert!(
        !diags.iter().any(|d| d["code"] == "PY001"),
        "unexpected PY001 in {diags:?}"
    );
    assert!(
        check["coverage"]["route_paths"].as_u64().unwrap_or(0) >= 1,
        "{check}"
    );
}

#[test]
fn ts_modern_fixture_outline_and_check() {
    let root = fixture_dir("ts_modern");
    let (out, app_outline) = run_json(&root, &["--outline", "app.ts", "--json"]);
    assert!(out.status.success(), "{app_outline}");
    let app_items = app_outline["items"].as_array().expect("app items");
    assert!(
        app_items
            .iter()
            .any(|i| i["kind"] == "using" && i["name"] == "resource"),
        "expected using resource in {app_items:?}"
    );
    assert!(
        app_items
            .iter()
            .any(|i| i["kind"] == "fn" && i["name"] == "identity"),
        "expected fn identity in {app_items:?}"
    );

    let (out, card_outline) = run_json(&root, &["--outline", "Card.tsx", "--json"]);
    assert!(out.status.success(), "{card_outline}");
    let card_names: Vec<&str> = card_outline["items"]
        .as_array()
        .expect("card items")
        .iter()
        .filter_map(|i| i["name"].as_str())
        .collect();
    for expected in ["Card", "useCardState", "onSelect"] {
        assert!(
            card_names.contains(&expected),
            "missing {expected} in {card_names:?}"
        );
    }

    let (out, check) = run_json(&root, &["--check", "--json"]);
    assert!(out.status.success(), "ts_modern check failed: {check}");
    let unmapped = check["unmapped_fetches"].as_array().cloned().unwrap_or_default();
    assert!(unmapped.is_empty(), "unexpected unmapped_fetches: {unmapped:?}");
    assert!(
        check["coverage"]["route_paths"].as_u64().unwrap_or(0) >= 1,
        "{check}"
    );

    let (out, env_find) = run_json(&root, &["--find", "API_KEY", "--json"]);
    assert!(out.status.success(), "{env_find}");
    assert!(
        env_find.to_string().contains("API_KEY"),
        "expected API_KEY in {env_find}"
    );
}

#[test]
fn rust2024_fixture_outline_and_check() {
    let root = fixture_dir("rust2024");
    let (out, outline) = run_json(&root, &["--outline", "src/main.rs", "--json"]);
    assert!(out.status.success(), "{outline}");
    let items = outline["items"].as_array().expect("items");
    assert!(
        items.iter().any(|i| i["name"] == "health"),
        "expected health fn in {items:?}"
    );

    let (out, check) = run_json(&root, &["--check", "--json"]);
    assert!(out.status.success(), "rust2024 check failed: {check}");
    assert!(
        check["coverage"]["route_paths"].as_u64().unwrap_or(0) >= 1,
        "{check}"
    );
}

#[test]
fn go124_fixture_outline_and_check() {
    let root = fixture_dir("go124");
    let (out, outline) = run_json(&root, &["--outline", "main.go", "--json"]);
    assert!(out.status.success(), "{outline}");
    let items = outline["items"].as_array().expect("items");
    assert!(
        items.iter().any(|i| i["name"] == "Map"),
        "expected Map generic fn in {items:?}"
    );

    let (out, found_mux) = run_json(&root, &["--find", "/api/go/mux", "--kind", "route", "--json"]);
    assert!(out.status.success(), "{found_mux}");
    let routes = found_mux["routes"].as_array().expect("routes array");
    let mux_methods: Vec<&str> = routes
        .iter()
        .filter(|r| r["path"] == "/api/go/mux")
        .filter_map(|r| r["method"].as_str())
        .collect();
    assert!(
        mux_methods.contains(&"GET") && mux_methods.contains(&"POST"),
        "expected GET and POST for /api/go/mux in {routes:?}"
    );

    let (out, found_item) = run_json(&root, &["--find", "/api/go/items", "--kind", "route", "--json"]);
    assert!(out.status.success(), "{found_item}");
    let item_routes = found_item["routes"].as_array().expect("routes array");
    assert!(
        item_routes
            .iter()
            .any(|r| r["method"] == "GET" && r["path"] == "/api/go/items/{id}"),
        "expected ServeMux GET /api/go/items/{{id}} in {item_routes:?}"
    );

    let (out, found_v2) = run_json(&root, &["--find", "/api/go/v2/items", "--kind", "route", "--json"]);
    assert!(out.status.success(), "{found_v2}");
    let v2_routes = found_v2["routes"].as_array().expect("v2 routes");
    assert!(
        v2_routes.iter().any(|r| r["method"] == "DELETE" && r["path"] == "/api/go/v2/items"),
        "expected Gorilla subrouter DELETE /api/go/v2/items in {v2_routes:?}"
    );
    assert!(
        !v2_routes.iter().any(|r| r["method"] == "ANY" && r["path"] == "/api/go/v2/items"),
        "unexpected duplicate ANY route in {v2_routes:?}"
    );

    let (out, found_fluent) = run_json(&root, &["--find", "/api/go/fluent", "--kind", "route", "--json"]);
    assert!(out.status.success(), "{found_fluent}");
    let fluent_routes = found_fluent["routes"].as_array().expect("fluent routes");
    assert!(
        fluent_routes.iter().any(|r| r["method"] == "PUT" && r["path"] == "/api/go/fluent"),
        "expected Gorilla fluent PUT /api/go/fluent in {fluent_routes:?}"
    );
}

#[test]
fn jvm_modern_fixture_outline_and_check() {
    let root = fixture_dir("jvm_modern");
    let (out, java_outline) = run_json(&root, &["--outline", "UserController.java", "--json"]);
    assert!(out.status.success(), "{java_outline}");
    let java_str = java_outline.to_string();
    assert!(java_str.contains("UserController.getUsers"), "expected UserController.getUsers in {java_outline}");
    assert!(java_str.contains("/api/jvm/users"), "{java_outline}");
    assert!(!java_str.contains("/fake"), "text block leaked fake route: {java_outline}");

    let (out, found_jvm) = run_json(&root, &["--find", "/api/jvm/users", "--kind", "route", "--json"]);
    assert!(out.status.success(), "{found_jvm}");
    assert!(
        found_jvm["routes"]
            .as_array()
            .is_some_and(|rs| rs.iter().any(|r| r["method"] == "GET" && r["path"] == "/api/jvm/users")),
        "expected full joined route /api/jvm/users in {found_jvm}"
    );

    let (out, kt_outline) = run_json(&root, &["--outline", "KotlinController.kt", "--json"]);
    assert!(out.status.success(), "{kt_outline}");
    let kt_str = kt_outline.to_string();
    assert!(kt_str.contains("/api/kt/ping"), "{kt_outline}");
    assert!(!kt_str.contains("/fake"), "raw string leaked fake route: {kt_outline}");

    let (out, check) = run_json(&root, &["--check", "--json"]);
    assert!(out.status.success(), "jvm_modern check failed: {check}");
    assert!(
        check["coverage"]["route_paths"].as_u64().unwrap_or(0) >= 2,
        "{check}"
    );
}
