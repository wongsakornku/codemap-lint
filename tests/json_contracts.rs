use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_codemap-lint")
}

fn fixture_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "codemap-lint-json-contract-{}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("backend")).unwrap();
    fs::create_dir_all(dir.join("frontend")).unwrap();

    fs::write(
        dir.join("backend/app.py"),
        r#"import os
from fastapi import FastAPI

app = FastAPI()

TOKEN = os.getenv("APP_TOKEN")
SECRET = os.getenv("MISSING_SECRET")

@app.get("/api/items")
def list_items():
    return {"token": TOKEN, "secret": SECRET}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("frontend/api.ts"),
        r#"export async function loadItems() {
  const res = await fetch("/api/items");
  const ghost = await fetch("/api/ghost");
  return { res, ghost };
}
"#,
    )
    .unwrap();

    fs::write(dir.join(".env.example"), "APP_TOKEN=demo\n").unwrap();
    dir
}

fn normalize_json(value: &mut Value, root: &Path) {
    let root_str = root.to_string_lossy().replace('\\', "/");
    let root_raw = root.to_string_lossy().to_string();
    let canonical = root.canonicalize().ok();
    let canonical_str = canonical
        .as_ref()
        .map(|p| p.to_string_lossy().replace('\\', "/"));
    let canonical_raw = canonical.as_ref().map(|p| p.to_string_lossy().to_string());

    fn walk(
        v: &mut Value,
        root_str: &str,
        root_raw: &str,
        canonical_str: Option<&str>,
        canonical_raw: Option<&str>,
    ) {
        match v {
            Value::Object(map) => {
                for key in ["elapsed_ms", "duration_ms", "version"] {
                    if map.contains_key(key) {
                        map.insert(key.to_string(), Value::String("<normalized>".to_string()));
                    }
                }
                for val in map.values_mut() {
                    walk(val, root_str, root_raw, canonical_str, canonical_raw);
                }
            }
            Value::Array(items) => {
                for item in items {
                    walk(item, root_str, root_raw, canonical_str, canonical_raw);
                }
            }
            Value::String(s) => {
                if let Some(cs) = canonical_str {
                    *s = s.replace(cs, "<ROOT>");
                }
                if let Some(cr) = canonical_raw {
                    *s = s.replace(cr, "<ROOT>");
                }
                *s = s.replace(root_str, "<ROOT>").replace(root_raw, "<ROOT>");
            }
            _ => {}
        }
    }

    walk(
        value,
        &root_str,
        &root_raw,
        canonical_str.as_deref(),
        canonical_raw.as_deref(),
    );
}

fn snapshot_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/snapshots")
        .join(format!("{name}.json"))
}

fn assert_snapshot(name: &str, actual: &Value) {
    let path = snapshot_path(name);
    let rendered = format!("{}\n", serde_json::to_string_pretty(actual).unwrap());
    if std::env::var("UPDATE_SNAPSHOTS").ok().as_deref() == Some("1") {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, rendered).unwrap();
        return;
    }
    let expected_raw = fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "missing snapshot {}: {err}\nrun `UPDATE_SNAPSHOTS=1 cargo test --test json_contracts` to generate it",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&expected_raw)
        .unwrap_or_else(|err| panic!("invalid snapshot JSON {}: {err}", path.display()));
    assert_eq!(
        actual,
        &expected,
        "snapshot mismatch for {} ({})\nrun `UPDATE_SNAPSHOTS=1 cargo test --test json_contracts` if the contract change is intentional\n--- actual ---\n{}",
        name,
        path.display(),
        rendered
    );
}

fn run_cli_json(root: &Path, args: &[&str], expected_exit: i32) -> Value {
    let output = Command::new(bin())
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .expect("failed to execute codemap-lint");
    assert_eq!(
        output.status.code(),
        Some(expected_exit),
        "unexpected exit code for {:?}\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let mut parsed: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
        panic!(
            "invalid JSON output for {:?}: {err}\nstdout: {}",
            args,
            String::from_utf8_lossy(&output.stdout)
        )
    });
    normalize_json(&mut parsed, root);
    parsed
}

#[test]
fn contract_check_json() {
    let root = fixture_dir("check");
    let actual = run_cli_json(&root, &["--check", "--json"], 1);
    assert_snapshot("check", &actual);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn contract_outline_json() {
    let root = fixture_dir("outline");
    let actual = run_cli_json(
        &root,
        &["--outline", "backend/app.py", "--full", "--json"],
        0,
    );
    assert_snapshot("outline", &actual);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn contract_find_json() {
    let root = fixture_dir("find");
    let actual = run_cli_json(&root, &["--find", "/api/items", "--json"], 0);
    assert_snapshot("find", &actual);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn contract_trace_json() {
    let root = fixture_dir("trace");
    let actual = run_cli_json(
        &root,
        &[
            "--trace",
            "/api/items",
            "--direction",
            "both",
            "--depth",
            "2",
            "--json",
        ],
        0,
    );
    assert_snapshot("trace", &actual);
    let _ = fs::remove_dir_all(&root);
}
