use std::fs;
use std::process::Command;
use crate::common::{bin, git_cmd, tempfile_dir};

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
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "api\\rfile.py:\n  second() :1\n");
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
fn python_trace_ignores_other_receiver_method_calls() {
    let tmp = tempfile_dir("py-trace-attr");
    fs::write(
        tmp.join("widget.py"),
        "class Widget:\n    def draw(self, ctx):\n        self.helper()\n        ctx.restore()\n\n    def helper(self):\n        pass\n",
    )
    .unwrap();
    fs::write(tmp.join("state.py"), "def restore():\n    pass\n").unwrap();

    let out = Command::new(bin())
        .args([
            "--root",
            tmp.to_str().unwrap(),
            "--trace",
            "draw",
            "--direction",
            "downstream",
            "--depth",
            "2",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let rendered = body.to_string();
    assert!(rendered.contains("Widget.helper"), "expected self.helper edge: {body}");
    assert!(!rendered.contains("state.py"), "unexpected ctx.restore -> state.py:restore edge: {body}");

    fs::remove_dir_all(tmp).ok();
}
