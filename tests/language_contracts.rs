use codemap_lint::discovery::discover_files;
use codemap_lint::languages::LanguageId;
use codemap_lint::models::{
    ApiCall, ConfidenceLevel, ConfigRead, Diagnostic, DiagnosticSeverity, MavenEntry,
    ProjectConfig, TemplateInclude, UnresolvedRoute, WebClientCall,
};
use codemap_lint::parsers::go_lang::outline_go;
use codemap_lint::parsers::java_spring::outline_java;
use codemap_lint::parsers::rust_lang::{outline_rust, outline_rust_ast};
use codemap_lint::parsers::ts_ast::{outline_go_ast, outline_java_ast};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "codemap_lint_contract_{prefix}_{}_{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&path, content).expect("write temp file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture_dir(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("lang_versions")
        .join(name)
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create dst dir");
    for entry in fs::read_dir(src).expect("read src dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target);
        } else {
            fs::copy(&path, &target).expect("copy file");
        }
    }
}

fn run_cli(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_codemap-lint"))
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .expect("run codemap-lint")
}

fn run_json(root: &Path, args: &[&str]) -> (Output, String, Value) {
    let out = run_cli(root, args);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let val: Value = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!(
            "invalid JSON for args {args:?}: {e}\nstdout:\n{stdout}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        )
    });
    (out, stdout, val)
}

const FIXTURE_ENTRIES: &[(&str, &str)] = &[
    ("python312", "app.py"),
    ("ts_modern", "app.ts"),
    ("go124", "main.go"),
    ("rust2024", "src/main.rs"),
    ("jvm_modern", "UserController.java"),
];

#[test]
fn language_registry_is_complete_and_round_trips() {
    let mut seen_ids = HashSet::new();
    let mut seen_exts = HashSet::new();
    for &lang in LanguageId::ALL {
        let id = lang.id();
        assert!(!id.is_empty(), "{lang:?} has empty id");
        assert!(seen_ids.insert(id), "duplicate language id: {id}");
        let exts = lang.extensions();
        assert!(!exts.is_empty(), "{lang:?} has no extensions");
        for &ext in exts {
            assert!(
                ext.starts_with('.'),
                "{lang:?} extension must start with '.': {ext}"
            );
            assert!(
                seen_exts.insert(ext),
                "duplicate extension {ext} on {lang:?}"
            );
            let sample_path = format!("src/dir/sample{ext}");
            assert_eq!(
                LanguageId::from_path(&sample_path),
                Some(lang),
                "from_path({sample_path:?}) did not round-trip to {lang:?}"
            );
        }
        if lang.requires_sql_signal() {
            assert!(
                lang.supports_sql(),
                "{lang:?} requires sql signal without supports_sql"
            );
        }
    }
    assert_eq!(
        LanguageId::from_path("config/.env.production"),
        Some(LanguageId::EnvShell)
    );
    assert_eq!(LanguageId::from_path("README.md"), None);
}

#[test]
fn parse_cache_equivalence_edit_invalidation_and_corruption_resilience() {
    for &(fixture, entry) in FIXTURE_ENTRIES {
        let tmp = TempDir::new(fixture);
        let proj = tmp.0.join("proj");
        let cache = tmp.0.join("cache");
        let cache_s = cache.to_string_lossy().to_string();
        copy_dir_recursive(&fixture_dir(fixture), &proj);

        let args = ["--check", "--json", "--parse-cache", cache_s.as_str()];
        let (cold_out, cold_str, cold_val) = run_json(&proj, &args);
        assert!(
            cold_out.status.success(),
            "{fixture} cold check failed: {cold_val}"
        );

        let (warm_out, warm_str, warm_val) = run_json(&proj, &args);
        assert!(
            warm_out.status.success(),
            "{fixture} warm check failed: {warm_val}"
        );
        assert_eq!(
            cold_str, warm_str,
            "{fixture}: cold vs warm parse-cache output differed"
        );

        // Corrupt every cached JSON file with three different failure modes.
        let mut cache_files: Vec<PathBuf> = fs::read_dir(&cache)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        cache_files.sort();
        let corrupt_payloads = ["{truncated", "not-json-at-all\0\u{ff}", "{\"bad\":1}"];
        for (idx, cf) in cache_files.iter().enumerate() {
            fs::write(cf, corrupt_payloads[idx % corrupt_payloads.len()])
                .expect("corrupt cache file");
        }
        let (corrupt_out, corrupt_str, corrupt_val) = run_json(&proj, &args);
        assert!(
            corrupt_out.status.success(),
            "{fixture} corrupt-cache check failed: {corrupt_val}\nstderr: {}",
            String::from_utf8_lossy(&corrupt_out.stderr)
        );
        assert_eq!(
            cold_str, corrupt_str,
            "{fixture}: corrupt parse-cache output differed from cold output"
        );

        // Edit the entry file to introduce a known marker comment and confirm cache invalidation.
        let entry_path = proj.join(entry);
        let original = fs::read_to_string(&entry_path).expect("read entry");
        let marker = if fixture == "python312" {
            "\n# CONTRACT_EDIT_MARKER_123\ndef contract_added_fn():\n    return 1\n"
        } else if fixture == "go124" {
            "\n// CONTRACT_EDIT_MARKER_123\nfunc contractAddedFn() int { return 1 }\n"
        } else if fixture == "rust2024" {
            "\n// CONTRACT_EDIT_MARKER_123\npub fn contract_added_fn() -> i32 { 1 }\n"
        } else if fixture == "jvm_modern" {
            "\n// CONTRACT_EDIT_MARKER_123\n"
        } else {
            "\n// CONTRACT_EDIT_MARKER_123\nexport function contractAddedFn() { return 1; }\n"
        };
        fs::write(&entry_path, format!("{original}{marker}")).expect("edit entry");
        let (edited_out, _, edited_val) = run_json(
            &proj,
            &[
                "--outline",
                entry,
                "--json",
                "--parse-cache",
                cache_s.as_str(),
            ],
        );
        assert!(
            edited_out.status.success(),
            "{fixture} edited outline failed: {edited_val}"
        );
        if fixture != "jvm_modern" {
            let names = edited_val.to_string();
            assert!(
                names.contains("contract_added_fn") || names.contains("contractAddedFn"),
                "{fixture}: edited function missing after warm parse-cache invalidation: {edited_val}"
            );
        }
    }
}

#[test]
fn cli_outputs_are_deterministic_across_repeated_runs() {
    for &(fixture, entry) in FIXTURE_ENTRIES {
        let root = fixture_dir(fixture);
        for args in [
            vec!["--check", "--json"],
            vec!["--outline", entry, "--json"],
            vec!["--sql", "--json"],
        ] {
            let (out1, s1, v1) = run_json(&root, &args);
            let (out2, s2, v2) = run_json(&root, &args);
            assert!(
                out1.status.success(),
                "{fixture} {args:?} run 1 failed: {v1}"
            );
            assert!(
                out2.status.success(),
                "{fixture} {args:?} run 2 failed: {v2}"
            );
            assert_eq!(s1, s2, "{fixture} {args:?} produced non-deterministic JSON");
        }
    }
}

#[test]
fn commented_routes_and_fetches_are_never_reported() {
    let cases = [
        (
            "py_comments",
            "app.py",
            "# @app.get(\"/api/ghost\")\n\"\"\"\n@app.post(\"/api/ghost2\")\n\"\"\"\nx = 1\n",
        ),
        (
            "js_comments",
            "app.js",
            "// app.get(\"/api/ghost\", (req, res) => res.send(\"no\"));\n/*\nfetch(\"/api/ghost\");\naxios.get(\"/api/ghost2\");\n*/\nexport const ok = 1;\n",
        ),
        (
            "ts_comments",
            "app.ts",
            "// app.get(\"/api/ghost\", (c) => c.text(\"no\"));\n/*\nfetch(\"/api/ghost\");\n*/\nexport const ok: number = 1;\n",
        ),
        (
            "go_comments",
            "main.go",
            "package main\n// http.HandleFunc(\"/api/ghost\", func(w http.ResponseWriter, r *http.Request) {})\n/*\nr.GET(\"/api/ghost2\", nil)\n*/\nfunc ok() {}\n",
        ),
        (
            "rust_comments",
            "src/main.rs",
            "// Router::new().route(\"/api/ghost\", get(ok))\n/*\n.route(\"/api/ghost2\", post(ok))\n*/\nfn ok() {}\n",
        ),
        (
            "java_comments",
            "GhostController.java",
            "// @RestController\n// @GetMapping(\"/api/ghost\")\n/*\n@PostMapping(\"/api/ghost2\")\npublic void ghost() {}\n*/\npublic class GhostController {}\n",
        ),
        (
            "kotlin_comments",
            "GhostController.kt",
            "// @RestController\n// @GetMapping(\"/api/ghost\")\n/*\n@PostMapping(\"/api/ghost2\")\nfun ghost() {}\n*/\nclass GhostController\n",
        ),
    ];

    for (name, rel, content) in cases {
        let tmp = TempDir::new(name);
        tmp.write(rel, content);
        let (out, _, check) = run_json(&tmp.0, &["--check", "--json"]);
        assert!(
            out.status.success(),
            "{name}: unexpected check error/findings: {check}"
        );
        let routes = check["coverage"]["route_paths"].as_u64().unwrap_or(0);
        assert_eq!(routes, 0, "{name}: comment leaked route: {check}");
        let unmapped = check["unmapped_fetches"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(unmapped.is_empty(), "{name}: comment leaked fetch: {check}");
    }
}

#[test]
fn every_language_extension_is_classified_by_discovery() {
    let tmp = TempDir::new("discovery_all_langs");
    let samples = [
        "a.py",
        "b.js",
        "c.ts",
        "d.vue",
        "e.go",
        "f.rs",
        "g.java",
        "h.html",
        "i.css",
        "j.sql",
        "k.robot",
        ".env.example",
        "run.sh",
    ];
    for rel in samples {
        tmp.write(rel, "\n");
    }

    let discovered = discover_files(&tmp.0, &ProjectConfig::default());
    let has = |bucket: &[String], name: &str| {
        bucket
            .iter()
            .any(|p| Path::new(p).file_name().and_then(|s| s.to_str()) == Some(name))
    };

    for rel in samples {
        assert!(
            has(&discovered.all_files, rel),
            "{rel} missing from discovered.all_files"
        );
    }
    assert!(has(&discovered.py_files, "a.py"));
    assert!(has(&discovered.js_files, "b.js"));
    assert!(has(&discovered.js_non_vendor_files, "b.js"));
    assert!(has(&discovered.ts_files, "c.ts"));
    assert!(has(&discovered.html_files, "d.vue"));
    assert!(has(&discovered.go_files, "e.go"));
    assert!(has(&discovered.rust_files, "f.rs"));
    assert!(has(&discovered.java_files, "g.java"));
    assert!(has(&discovered.html_files, "h.html"));
    assert!(has(&discovered.css_files, "i.css"));
    assert!(has(&discovered.other_files, "j.sql"));
    assert!(has(&discovered.robot_files, "k.robot"));
    assert!(has(&discovered.env_files, ".env.example"));
    assert!(has(&discovered.shell_files, "run.sh"));
}

#[test]
fn confidence_and_severity_wire_format_is_stable() {
    assert!(ConfidenceLevel::Low < ConfidenceLevel::Medium);
    assert!(ConfidenceLevel::Medium < ConfidenceLevel::High);

    assert_eq!(
        serde_json::to_value(ConfidenceLevel::Low).unwrap(),
        Value::String("low".into())
    );
    assert_eq!(
        serde_json::to_value(ConfidenceLevel::Medium).unwrap(),
        Value::String("medium".into())
    );
    assert_eq!(
        serde_json::to_value(ConfidenceLevel::High).unwrap(),
        Value::String("high".into())
    );
    assert_eq!(
        serde_json::to_value(DiagnosticSeverity::Info).unwrap(),
        Value::String("info".into())
    );
    assert_eq!(
        serde_json::to_value(DiagnosticSeverity::Warning).unwrap(),
        Value::String("warning".into())
    );
    assert_eq!(
        serde_json::to_value(DiagnosticSeverity::Error).unwrap(),
        Value::String("error".into())
    );

    let diag = Diagnostic::new("TEST001", DiagnosticSeverity::Warning, "msg");
    assert_eq!(diag.to_value()["severity"], "warning");

    let mut call = ApiCall::new("/api/items", "/api/items", "app.js", 1, "fetch");
    assert_eq!(call.effective_confidence(), ConfidenceLevel::High);
    assert_eq!(call.to_value()["confidence"], "high");

    call.dynamic = true;
    assert_eq!(call.effective_confidence(), ConfidenceLevel::Medium);
    assert_eq!(call.to_value()["confidence"], "medium");

    call.dynamic = false;
    call.norm = "/api/items/{}".into();
    assert_eq!(call.effective_confidence(), ConfidenceLevel::Medium);

    call.norm = "/api/items".into();
    call.via = "ref".into();
    assert_eq!(call.effective_confidence(), ConfidenceLevel::Medium);

    call.via = "fetch".into();
    call.origin_dynamic = true;
    assert_eq!(call.effective_confidence(), ConfidenceLevel::Low);
    assert_eq!(call.to_value()["confidence"], "low");

    call.origin_dynamic = false;
    call.unresolved_arguments.push("path".into());
    assert_eq!(call.effective_confidence(), ConfidenceLevel::Low);
}

#[test]
fn check_min_confidence_filters_correctly() {
    let tmp = TempDir::new("min_confidence_filter");
    tmp.write(
        "app.js",
        "export function run(id) {\n  fetch('/api/static-missing');\n  fetch(`/api/dyn-missing/${id}`);\n}\n",
    );

    let (low_out, _, low_val) = run_json(&tmp.0, &["--check", "--json", "--min-confidence", "low"]);
    assert_eq!(low_out.status.code(), Some(1), "low check: {low_val}");
    let low_unmapped = low_val["unmapped_fetches"].as_array().unwrap();
    assert!(
        low_unmapped
            .iter()
            .any(|v| v["norm"].as_str() == Some("/api/static-missing")),
        "expected static unmapped fetch at low: {low_val}"
    );
    assert!(
        low_unmapped
            .iter()
            .any(|v| v["norm"].as_str() == Some("/api/dyn-missing/{}")),
        "expected dynamic unmapped fetch at low: {low_val}"
    );

    let (high_out, _, high_val) =
        run_json(&tmp.0, &["--check", "--json", "--min-confidence", "high"]);
    assert_eq!(high_out.status.code(), Some(1), "high check: {high_val}");
    let high_unmapped = high_val["unmapped_fetches"].as_array().unwrap();
    assert!(
        high_unmapped
            .iter()
            .any(|v| v["norm"].as_str() == Some("/api/static-missing")),
        "expected static unmapped fetch at high: {high_val}"
    );
    assert!(
        !high_unmapped
            .iter()
            .any(|v| v["norm"].as_str() == Some("/api/dyn-missing/{}")),
        "dynamic unmapped fetch should be filtered out at high: {high_val}"
    );
}

#[test]
fn layer_facts_typed_models_wire_format_is_stable() {
    let unresolved = UnresolvedRoute {
        file: "AppController.java".into(),
        line: 12,
        enclosing_fn: "getItems".into(),
        expressions: vec!["BASE_PATH".into()],
    };
    assert_eq!(
        serde_json::to_value(&unresolved).unwrap(),
        serde_json::json!({
            "file": "AppController.java",
            "line": 12,
            "fn": "getItems",
            "expressions": ["BASE_PATH"],
        })
    );

    let inc = TemplateInclude {
        name: "partials/nav.html".into(),
        file: "base.html".into(),
        line: 4,
    };
    assert_eq!(
        serde_json::to_value(&inc).unwrap(),
        serde_json::json!({
            "name": "partials/nav.html",
            "file": "base.html",
            "line": 4,
        })
    );

    let py_strict = ConfigRead {
        file: "app.py".into(),
        line: 8,
        enclosing_fn: Some(String::new()),
        via: None,
    };
    assert_eq!(
        serde_json::to_value(&py_strict).unwrap(),
        serde_json::json!({ "file": "app.py", "line": 8, "fn": "" })
    );

    let jvm_val = ConfigRead {
        file: "Cfg.java".into(),
        line: 5,
        enclosing_fn: None,
        via: Some("@Value".into()),
    };
    assert_eq!(
        serde_json::to_value(&jvm_val).unwrap(),
        serde_json::json!({ "file": "Cfg.java", "line": 5, "via": "@Value" })
    );

    let py_dict = ConfigRead {
        file: "cfg.py".into(),
        line: 10,
        enclosing_fn: Some("load".into()),
        via: Some("dict".into()),
    };
    assert_eq!(
        serde_json::to_value(&py_dict).unwrap(),
        serde_json::json!({ "file": "cfg.py", "line": 10, "fn": "load", "via": "dict" })
    );

    let dep = MavenEntry {
        kind: "dependency".into(),
        name: "spring-web".into(),
        file: "pom.xml".into(),
        line: 20,
        group: "org.springframework".into(),
        source_roots: BTreeMap::new(),
    };
    let dep_val = serde_json::to_value(&dep).unwrap();
    assert!(dep_val.get("source_roots").is_none());
    assert_eq!(
        dep_val,
        serde_json::json!({
            "kind": "dependency",
            "name": "spring-web",
            "file": "pom.xml",
            "line": 20,
            "group": "org.springframework",
        })
    );

    let mut roots = BTreeMap::new();
    roots.insert("gen".into(), vec!["src/gen".into()]);
    let plugin = MavenEntry {
        source_roots: roots,
        ..dep
    };
    assert_eq!(
        serde_json::to_value(&plugin).unwrap()["source_roots"],
        serde_json::json!({ "gen": ["src/gen"] })
    );

    let wc_min = WebClientCall {
        method: "GET".into(),
        template: "/items/{id}".into(),
        file: "Client.java".into(),
        line: 15,
        base_url: None,
        base_ref: None,
        query_keys: Vec::new(),
        uri: "/items/{id}".into(),
    };
    let wc_min_val = serde_json::to_value(&wc_min).unwrap();
    assert!(wc_min_val.get("base_url").is_none());
    assert!(wc_min_val.get("base_ref").is_none());
    assert!(wc_min_val.get("query_keys").is_none());

    let wc_full = WebClientCall {
        base_url: Some("https://api.example.com".into()),
        base_ref: Some("api.base".into()),
        query_keys: vec!["q".into()],
        ..wc_min
    };
    let wc_full_val = serde_json::to_value(&wc_full).unwrap();
    assert_eq!(wc_full_val["base_url"], "https://api.example.com");
    assert_eq!(wc_full_val["base_ref"], "api.base");
    assert_eq!(wc_full_val["query_keys"], serde_json::json!(["q"]));
}

#[test]
fn rust_syn_ast_outline_handles_modern_and_complex_syntax() {
    let source = r#"
/// Doc comment for Handler
#[derive(Debug, Clone)]
pub struct Handler<'a> {
    name: &'a str,
}

pub union Payload {
    a: u32,
    b: f32,
}

pub trait Service<T> {
    type Output;
    fn call(&self, input: T) -> Self::Output;
}

impl<'a, T: Clone> Service<T> for Handler<'a> {
    type Output = T;

    /// Call doc
    fn call(&self, input: T) -> Self::Output {
        input
    }
}

pub async fn health() -> &'static str {
    let x = Some(1);
    let y = Some(2);
    if let Some(_a) = x && let Some(_b) = y {
        let task = async || "ok";
        return task();
    }
    "ok"
}

pub mod inner {
    pub fn helper() -> usize {
        42
    }
}

macro_rules! my_macro {
    ($x:expr) => {
        $x
    };
}
"#;
    let items = outline_rust_ast(source).expect("syn should parse valid Rust 2024 source");
    let find_item = |kind: &str, name: &str| {
        items
            .iter()
            .find(|i| i.kind == kind && i.name == name)
            .unwrap_or_else(|| panic!("missing {kind} {name} in {items:?}"))
    };

    let handler = find_item("struct", "Handler");
    assert_eq!(
        handler.start_line, 4,
        "start_line should skip doc/derive attrs"
    );
    let _ = find_item("trait", "Service");
    let _ = find_item("union", "Payload");
    let _ = find_item("method", "Service::call");
    let _ = find_item("impl", "Service for Handler");
    let _ = find_item("method", "Handler::call");
    let _ = find_item("fn", "health");
    let _ = find_item("mod", "inner");
    let _ = find_item("fn", "helper");
    let _ = find_item("macro", "my_macro");

    let broken = "pub fn incomplete( {\n    let x =";
    assert!(
        outline_rust_ast(broken).is_none(),
        "invalid syntax must return None"
    );
    let broken_lines: Vec<String> = broken.lines().map(str::to_string).collect();
    let fallback = outline_rust(&broken_lines);
    assert!(
        fallback
            .iter()
            .any(|i| i.kind == "fn" && i.name == "incomplete"),
        "fallback scanner should recover incomplete fn: {fallback:?}"
    );
}

#[test]
fn go_tree_sitter_ast_outline_handles_generics_methods_and_type_groups() {
    let source = r#"package main

type (
    User struct {
        ID int
    }
    Service interface {
        Get(id int) User
    }
    UserID = int
)

func MapSlice[T any, U any](items []T, fn func(T) U) []U {
    return nil
}

func (u *User) Name() string {
    return "ok"
}

type Repo[T any] struct{}

func (r Repo[T]) Find() {}
"#;
    let items = outline_go_ast(source).expect("tree-sitter-go should parse valid Go source");
    let find_item = |kind: &str, name: &str| {
        items
            .iter()
            .find(|i| i.kind == kind && i.name == name)
            .unwrap_or_else(|| panic!("missing {kind} {name} in {items:?}"))
    };
    let _ = find_item("struct", "User");
    let _ = find_item("interface", "Service");
    let _ = find_item("type", "UserID");
    let _ = find_item("fn", "MapSlice");
    let _ = find_item("method", "User.Name");
    let _ = find_item("struct", "Repo");
    let _ = find_item("method", "Repo.Find");

    let broken = "package main\nfunc ok() { return }\nfunc incomplete( {\n";
    assert!(
        outline_go_ast(broken).is_none(),
        "invalid Go syntax must return None"
    );
    let broken_lines: Vec<String> = broken.lines().map(str::to_string).collect();
    let fallback = outline_go(&broken_lines);
    assert!(
        fallback.iter().any(|i| i.kind == "fn" && i.name == "ok"),
        "Go fallback scanner should recover valid fn ok: {fallback:?}"
    );
}

#[test]
fn java_and_kotlin_tree_sitter_ast_outline_handles_modern_syntax_and_spring_badges() {
    let java_src = r#"
@RestController
@RequestMapping("/api/v1")
public class ItemController {
    @GetMapping("/items")
    public String listItems() {
        return "ok";
    }
}

public record ItemDto(String id) {}

public interface ItemService {}
"#;
    let java_lines: Vec<String> = java_src.lines().map(str::to_string).collect();
    let java_items =
        outline_java_ast(java_src, &java_lines, None).expect("tree-sitter-java should parse");
    let ctrl = java_items
        .iter()
        .find(|i| i.kind == "class" && i.name == "ItemController")
        .unwrap_or_else(|| panic!("missing ItemController: {java_items:?}"));
    assert_eq!(
        ctrl.start_line, 4,
        "class start_line should skip annotations"
    );
    assert!(
        ctrl.extra.contains("@RestController"),
        "expected @RestController badge: {ctrl:?}"
    );
    let method = java_items
        .iter()
        .find(|i| i.kind == "method" && i.name == "ItemController.listItems")
        .unwrap_or_else(|| panic!("missing listItems: {java_items:?}"));
    assert!(
        method.extra.contains("GET /api/v1/items"),
        "expected GET /api/v1/items badge: {method:?}"
    );
    assert!(
        java_items
            .iter()
            .any(|i| i.kind == "record" && i.name == "ItemDto")
    );
    assert!(
        java_items
            .iter()
            .any(|i| i.kind == "interface" && i.name == "ItemService")
    );

    let broken_java = "public class Broken {\n    public void oops( {\n";
    let broken_java_lines: Vec<String> = broken_java.lines().map(str::to_string).collect();
    assert!(outline_java_ast(broken_java, &broken_java_lines, None).is_none());
    assert!(
        outline_java(&broken_java_lines, None)
            .iter()
            .any(|i| i.kind == "class" && i.name == "Broken")
    );

    let kt_src = r#"
@RestController
@RequestMapping("/kt")
class KtController {
    @GetMapping("/ping")
    suspend fun `ping ok`(): String = "pong"
}
"#;
    let tmp = TempDir::new("kt_outline_e2e");
    tmp.write("KtController.kt", kt_src);
    let (kt_out, _, kt_val) = run_json(&tmp.0, &["--outline", "KtController.kt", "--json"]);
    assert!(kt_out.status.success(), "kt outline failed: {kt_val}");
    let kt_items = kt_val["items"].as_array().expect("outline items");
    assert!(
        kt_items.iter().any(|v| v["kind"] == "class"
            && v["name"] == "KtController"
            && v["route"]
                .as_str()
                .is_some_and(|r| r.contains("@RestController"))),
        "missing KtController badge: {kt_val}"
    );
    assert!(
        kt_items.iter().any(|v| v["kind"] == "method"
            && v["name"] == "KtController.ping ok"
            && v["suspend"] == true
            && v["route"]
                .as_str()
                .is_some_and(|r| r.contains("GET /kt/ping"))),
        "missing ping ok badge/suspend: {kt_val}"
    );
}

#[test]
fn java_ast_outline_skips_comments_and_tracks_multiline_modifier_lines() {
    let java_src = r#"
@RestController
// user endpoints
public class UserController {
    @GetMapping("/users")
    /* list all */
    public
    String list() { return "ok"; }
}

@interface
MyAnn {}
"#;
    let java_lines: Vec<String> = java_src.lines().map(str::to_string).collect();
    let items =
        outline_java_ast(java_src, &java_lines, None).expect("tree-sitter-java should parse");

    let ctrl = items
        .iter()
        .find(|i| i.kind == "class" && i.name == "UserController")
        .unwrap_or_else(|| panic!("missing UserController: {items:?}"));
    assert_eq!(
        ctrl.start_line, 4,
        "class start_line should skip annotation and line comment: {ctrl:?}"
    );
    assert!(
        ctrl.extra.contains("@RestController"),
        "expected @RestController badge: {ctrl:?}"
    );

    let method = items
        .iter()
        .find(|i| i.kind == "method" && i.name == "UserController.list")
        .unwrap_or_else(|| panic!("missing UserController.list: {items:?}"));
    assert_eq!(
        method.start_line, 7,
        "method start_line should report modifier line, not comment or return type: {method:?}"
    );
    assert!(
        method.extra.contains("GET /users"),
        "expected GET /users badge: {method:?}"
    );

    let ann = items
        .iter()
        .find(|i| i.kind == "interface" && i.name == "MyAnn")
        .unwrap_or_else(|| panic!("missing MyAnn: {items:?}"));
    assert_eq!(
        ann.start_line, 11,
        "annotation type start_line should point to @interface: {ann:?}"
    );
}
