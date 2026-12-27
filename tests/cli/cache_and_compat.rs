use std::fs;
use std::process::Command;
use crate::common::{bin, git_cmd, tempfile_dir};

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
