use codemap_lint::cache::FileCache;
use codemap_lint::engine::CodeMapEngine;
use codemap_lint::models::{OutlineItem, ProjectConfig};
use codemap_lint::parsers::css::outline_css;
use codemap_lint::parsers::env_shell::extract_env_shell_facts;
use codemap_lint::parsers::go_lang::{GoSource, extract_go_facts, outline_go_source};
use codemap_lint::parsers::html_templates::{extract_html_facts, outline_html};
use codemap_lint::parsers::java_spring::{extract_java_facts, outline_java};
use codemap_lint::parsers::javascript::{JsExtractContext, extract_js_facts, outline_js};
use codemap_lint::parsers::js_source::JsSource;
use codemap_lint::parsers::oxc_ts::parse_oxc_summary;
use codemap_lint::parsers::python::{extract_python_facts, outline_python_with_detail};
use codemap_lint::parsers::robot::outline_robot;
use codemap_lint::parsers::rust_lang::{
    RustSource, extract_rust_facts, outline_rust_ast, outline_rust_source,
};
use codemap_lint::parsers::sql::{
    extract_sql_from_go, extract_sql_from_js, extract_sql_from_jvm, extract_sql_from_python,
    extract_sql_from_rust, extract_sql_from_sql_file, outline_sql,
};
use codemap_lint::parsers::ts_ast::{outline_go_ast, outline_java_ast};
use codemap_lint::parsers::typescript::{extract_ts_facts, outline_ts_react};
use codemap_lint::parsers::vue_sfc::vue_script_lines;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "codemap_lint_inv_{prefix}_{}_{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn write(&self, rel: &str, content: &str) -> String {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&path, content).expect("write temp file");
        path.to_string_lossy().to_string()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            seed
        })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn usize(&mut self, max: usize) -> usize {
        if max == 0 {
            0
        } else {
            (self.next_u64() as usize) % max
        }
    }

    fn pick<'a>(&mut self, items: &'a [&'a str]) -> &'a str {
        items[self.usize(items.len())]
    }
}

fn split_lines(src: &str) -> Vec<String> {
    src.lines().map(ToString::to_string).collect()
}

fn check_outline_invariants(context: &str, items: &[OutlineItem]) {
    for item in items {
        assert!(
            item.end_line == 0 || item.start_line <= item.end_line,
            "{context}: invalid outline span start={} end={} name={:?} kind={:?}",
            item.start_line,
            item.end_line,
            item.name,
            item.kind
        );
    }
}

fn adversarial_corpus() -> Vec<(&'static str, String)> {
    let deep_open = "{".repeat(120);
    let deep_paren = "(".repeat(120);
    let deep_bracket = "[".repeat(120);
    let long_line = format!(
        "const s = \"{}\"; // {}\n",
        "กขคง🚀a".repeat(200),
        "x".repeat(500)
    );
    vec![
        ("empty", String::new()),
        ("whitespace", "   \t\n\r\n  \r  ".to_string()),
        ("single_quote", "'".to_string()),
        ("single_double_quote", "\"".to_string()),
        ("single_backtick", "`".to_string()),
        ("single_backslash", "\\".to_string()),
        ("single_slash", "/".to_string()),
        ("single_hash", "#".to_string()),
        ("single_nul", "\0".to_string()),
        ("thai_cjk_emoji", "สวัสดี 你好 🚀 e\u{0301} @app.get(\"/api/สวัสดี/{id}\")\nfetch(\"/api/你好\")\n".to_string()),
        ("crlf_and_bare_cr", "line1\r\nline2\rline3\r\n@GetMapping(\"/api/x\")\rpublic void f() {}\r\n".to_string()),
        ("unclosed_triple_quotes", "def f():\n    x = \"\"\"unclosed\nSELECT * FROM users\n".to_string()),
        ("unclosed_single_triple", "def f():\n    x = '''unclosed\n@app.get('/api/x')\n".to_string()),
        ("rust_raw_string_unclosed", "fn main() { let s = r###\"SELECT * FROM users \"##; }\n".to_string()),
        ("go_raw_string_unclosed", "package main\nfunc f() { s := `SELECT * FROM users\n".to_string()),
        ("kotlin_raw_string_unclosed", "@GetMapping(\"/api/สวัสดี\")\nfun f() = \"\"\"SELECT * FROM users\n".to_string()),
        ("java_text_block", "class A { String q = \"\"\"\nSELECT * FROM \"users\"\nWHERE id = 'สวัสดี'\n".to_string()),
        ("nested_block_comments", "/* /* nested * / unclosed\nfetch(\"/api/commented\")\n".to_string()),
        ("unclosed_html_comment", "<!-- <script>fetch(\"/api/x\")</script>\n<div id=\"สวัสดี\">\n".to_string()),
        ("unclosed_script_tag", "<script type=\"module\">const a = \"`สวัสดี\n".to_string()),
        ("unclosed_template_tag", "<template><div id=\"a\">{{ x }}</div>\n<script setup lang=\"ts\">const y = `hello ${z\n".to_string()),
        ("deep_braces", format!("fn f() {deep_open} return 1; ")),
        ("deep_parens", format!("fetch{deep_paren}\"/api/a\"")),
        ("deep_brackets", format!("const a = {deep_bracket}1")),
        ("embedded_nul", "SELECT * FROM\0users;\0fetch(\"/api/\0a\");\0# เอกสาร\0".to_string()),
        ("sql_escaped_quotes", "SELECT 'it''s \\'สวัสดี\\'' FROM \"t\"\"b\" -- comment\n/* block /*".to_string()),
        ("long_single_line", long_line),
        ("mixed_escapes", "const x = \"\\\\\\\"'`;\n// comment 🚀\n/* */ \"\\".to_string()),
        ("route_edge", "@app.get(\"/api/{a}/{b:int}\")\napp.get(\"/api/:id?\", (req, res) => res.send(`ok ${req}`))\n".to_string()),
        ("robot_edge", "*** Test Cases ***\nสวัสดี Test\n    ${r}=    GET    ${BASE}/api/🚀\n    [Documentation]    unclosed \"quote\n".to_string()),
        ("env_edge", "export API_KEY=\"สวัสดี\\\"unclosed\nDB_URL=${HOST}/api\n# COMMENT=1\n\0BAD=2\n".to_string()),
        ("css_edge", "/* unclosed\n#สวัสดี { color: url(\"a\\\"\"); }\n@media (min-width: 1px) { .a { ".to_string()),
    ]
}

fn fuzz_snippets(lang: &str, tokens: &[&str], count: usize, seed: u64) -> Vec<(String, String)> {
    let mut rng = XorShift64::new(seed);
    let universal = [
        "\"",
        "'",
        "`",
        "\"\"\"",
        "'''",
        "\\",
        "\\\\",
        "/*",
        "*/",
        "//",
        "#",
        "--",
        "{",
        "}",
        "(",
        ")",
        "[",
        "]",
        "\n",
        "\r\n",
        "\r",
        "\0",
        " ",
        "\t",
        "สวัสดี",
        "你好",
        "🚀",
        "e\u{0301}",
        "/api/users/{id}",
        "SELECT * FROM users",
    ];
    let mut out = Vec::with_capacity(count);
    for idx in 0..count {
        let len = 4 + rng.usize(24);
        let mut s = String::new();
        for _ in 0..len {
            if rng.usize(100) < 55 {
                s.push_str(rng.pick(tokens));
            } else {
                s.push_str(rng.pick(&universal));
            }
            if rng.usize(100) < 35 {
                s.push(' ');
            }
        }
        out.push((format!("{lang}_fuzz_{idx}"), s));
    }
    out
}

fn collect_fixture_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                collect_fixture_files(&path, out);
            } else if path.is_file() {
                out.push(path);
            }
        }
    }
}

fn utf8_truncations(src: &str) -> Vec<(&'static str, String)> {
    let indices: Vec<usize> = src.char_indices().map(|(i, _)| i).collect();
    if indices.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for pct in [10usize, 25, 50, 75, 90] {
        let cut_idx = (indices.len() * pct) / 100;
        let byte_idx = indices[cut_idx.min(indices.len() - 1)];
        out.push(("prefix", src[..byte_idx].to_string()));
        out.push(("suffix", src[byte_idx..].to_string()));
    }
    out
}

fn default_js_ctx() -> JsExtractContext<'static> {
    JsExtractContext {
        mode: "check",
        include_enclosing_fn: true,
        route_literals: None,
        hono_files: None,
        axios_imports: None,
        http_imports: None,
    }
}

fn run_all_parsers_on_sample(label: &str, src: &str, tmp: &TempDir) {
    let lines = split_lines(src);
    let config = ProjectConfig::default();

    // Python
    let mut py_cache = FileCache::new(None);
    let py_path = tmp.write("sample.py", src);
    check_outline_invariants(
        &format!("{label}:py_full"),
        &outline_python_with_detail(&py_path, &mut py_cache, "full"),
    );
    check_outline_invariants(
        &format!("{label}:py_sig"),
        &outline_python_with_detail(&py_path, &mut py_cache, "signatures"),
    );
    let _ = extract_python_facts(
        std::slice::from_ref(&py_path),
        &tmp.0,
        &mut py_cache,
        &config,
        "check",
    );
    if let Some(module) = py_cache.parse_ast(&py_path) {
        let _ = extract_sql_from_python("sample.py", &module);
    }

    // JavaScript
    let mut js_cache = FileCache::new(None);
    let js_path = tmp.write("sample.js", src);
    let js_src = JsSource::new(src);
    check_outline_invariants(&format!("{label}:js"), &outline_js(&lines));
    let _ = extract_js_facts(
        std::slice::from_ref(&js_path),
        std::slice::from_ref(&js_path),
        &[],
        &tmp.0,
        &mut js_cache,
        &config,
        default_js_ctx(),
    );
    let _ = extract_sql_from_js("sample.js", "js", &js_src);

    // TypeScript + OXC
    let mut ts_cache = FileCache::new(None);
    let ts_path = tmp.write("sample.tsx", src);
    let _ = parse_oxc_summary(src, "sample.tsx");
    check_outline_invariants(&format!("{label}:tsx"), &outline_ts_react(&lines, ""));
    let _ = extract_ts_facts(
        std::slice::from_ref(&ts_path),
        &tmp.0,
        &mut ts_cache,
        &config,
        default_js_ctx(),
    );
    let _ = extract_sql_from_js("sample.tsx", "ts", &js_src);

    // Vue SFC
    let vue_lines = vue_script_lines(src);
    check_outline_invariants(&format!("{label}:vue"), &outline_ts_react(&vue_lines, ""));

    // Go
    let mut go_cache = FileCache::new(None);
    let go_path = tmp.write("sample.go", src);
    let go_src = GoSource::new(src);
    check_outline_invariants(&format!("{label}:go"), &outline_go_source(&go_src));
    if let Some(ast_items) = outline_go_ast(src) {
        check_outline_invariants(&format!("{label}:go_ast"), &ast_items);
    }
    let _ = extract_go_facts(std::slice::from_ref(&go_path), &tmp.0, &mut go_cache);
    let _ = extract_sql_from_go("sample.go", &go_src);

    // Rust
    let mut rs_cache = FileCache::new(None);
    let rs_path = tmp.write("sample.rs", src);
    let rs_src = RustSource::new(src);
    check_outline_invariants(&format!("{label}:rs"), &outline_rust_source(&rs_src));
    if let Some(ast_items) = outline_rust_ast(src) {
        check_outline_invariants(&format!("{label}:rs_ast"), &ast_items);
    }
    let _ = extract_rust_facts(std::slice::from_ref(&rs_path), &tmp.0, &mut rs_cache);
    let _ = extract_sql_from_rust("sample.rs", &rs_src);

    // Java & Kotlin
    let mut jvm_cache = FileCache::new(None);
    let java_path = tmp.write("Sample.java", src);
    let kt_path = tmp.write("Sample.kt", src);
    check_outline_invariants(&format!("{label}:java"), &outline_java(&lines, None));
    if let Some(ast_items) = outline_java_ast(src, &lines, None) {
        check_outline_invariants(&format!("{label}:java_ast"), &ast_items);
    }
    let _ = extract_java_facts(
        &[java_path, kt_path],
        &[],
        &tmp.0,
        &mut jvm_cache,
        &config,
        &[],
        true,
    );
    let _ = extract_sql_from_jvm("Sample.java", "java", src);
    let _ = extract_sql_from_jvm("Sample.kt", "kotlin", src);

    // HTML / Templ
    let mut html_cache = FileCache::new(None);
    let html_path = tmp.write("sample.html", src);
    check_outline_invariants(
        &format!("{label}:html"),
        &outline_html(&lines, false, "full"),
    );
    check_outline_invariants(
        &format!("{label}:templ"),
        &outline_html(&lines, true, "full"),
    );
    let _ = extract_html_facts(
        std::slice::from_ref(&html_path),
        &tmp.0,
        &mut html_cache,
        &config,
        "check",
    );

    // CSS
    check_outline_invariants(&format!("{label}:css"), &outline_css(&lines, "full"));

    // SQL
    check_outline_invariants(&format!("{label}:sql"), &outline_sql(&lines));
    let _ = extract_sql_from_sql_file("sample.sql", &lines);

    // Robot
    check_outline_invariants(&format!("{label}:robot"), &outline_robot(&lines, "full"));

    // Env / Shell
    let mut env_cache = FileCache::new(None);
    let env_path = tmp.write(".env", src);
    let sh_path = tmp.write("run.sh", src);
    let _ = extract_env_shell_facts(
        std::slice::from_ref(&env_path),
        std::slice::from_ref(&sh_path),
        &tmp.0,
        &mut env_cache,
    );
}

#[test]
fn adversarial_inputs_never_panic() {
    let tmp = TempDir::new("adversarial");
    for (name, sample) in adversarial_corpus() {
        run_all_parsers_on_sample(name, &sample, &tmp);
    }
}

#[test]
fn deterministic_fuzz_snippets_never_panic() {
    let tmp = TempDir::new("fuzz");
    let cases = [
        fuzz_snippets(
            "py",
            &[
                "def",
                "async def",
                "class",
                "@app.get",
                "type",
                "import",
                "return",
                "os.getenv",
            ],
            60,
            0x101,
        ),
        fuzz_snippets(
            "js",
            &[
                "function",
                "const",
                "export",
                "import",
                "fetch(",
                "axios.get(",
                "app.get(",
                "=>",
            ],
            60,
            0x202,
        ),
        fuzz_snippets(
            "go",
            &[
                "package main",
                "func",
                "type",
                "struct",
                "http.HandleFunc(",
                "r.GET(",
                "os.Getenv(",
            ],
            60,
            0x303,
        ),
        fuzz_snippets(
            "rs",
            &[
                "fn",
                "pub async fn",
                "struct",
                "impl",
                "r#\"",
                "\".route(\"",
                "Router::new()",
                "std::env::var",
            ],
            60,
            0x404,
        ),
        fuzz_snippets(
            "jvm",
            &[
                "@RestController",
                "@GetMapping",
                "@RequestMapping",
                "fun",
                "class",
                "public",
                "WebClient",
            ],
            60,
            0x505,
        ),
        fuzz_snippets(
            "web",
            &[
                "<script>",
                "</script>",
                "<template>",
                "<div id=\"x\">",
                "onclick=",
                "CREATE TABLE",
                "SELECT",
                "*** Keywords ***",
            ],
            60,
            0x606,
        ),
    ];
    for group in cases {
        for (name, sample) in group {
            run_all_parsers_on_sample(&name, &sample, &tmp);
        }
    }
}

#[test]
fn lang_version_fixture_truncations_never_panic() {
    let fixtures_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("lang_versions");
    let mut files = Vec::new();
    collect_fixture_files(&fixtures_root, &mut files);
    assert!(!files.is_empty(), "expected lang_versions fixtures");

    let tmp = TempDir::new("trunc");
    for file in files {
        let Ok(src) = fs::read_to_string(&file) else {
            continue;
        };
        let fname = file.file_name().unwrap_or_default().to_string_lossy();
        for (idx, (kind, slice)) in utf8_truncations(&src).into_iter().enumerate() {
            run_all_parsers_on_sample(&format!("{fname}_{kind}_{idx}"), &slice, &tmp);
        }
    }
}

#[test]
fn engine_outline_kotlin_and_vue_adversarial_never_panic() {
    let tmp = TempDir::new("engine_outline");
    for (rel, content) in [
        (
            "Bad.kt",
            "@GetMapping(\"/api/สวัสดี\")\nimport foo.bar\nfun x() = \"\"\"unclosed",
        ),
        (
            "Bad.vue",
            "<template><div id=\"a\"></div></template>\n<script setup lang=\"ts\">\nfetch(`/api/${id\n",
        ),
        (
            "bad.sql",
            "/* unclosed\nCREATE TABLE \"สวัสดี\" (id INT PRIMARY KEY);\n",
        ),
        ("bad.env", "API_KEY=\"unclosed\n\0EMPTY=\n"),
    ] {
        tmp.write(rel, content);
        let mut engine = CodeMapEngine::new(tmp.0.clone(), None, None);
        let out = engine.outline(rel);
        assert!(out.is_object(), "expected object outline for {rel}");
    }
}
