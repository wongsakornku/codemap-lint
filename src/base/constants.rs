pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CONFIG_FILENAME: &str = ".codemap.toml";
pub const PYPROJECT_FILENAME: &str = "pyproject.toml";

pub const DEFAULT_API_PREFIXES: &[&str] = &["/api/"];
pub const DEFAULT_MAX_FILE_BYTES: u64 = 512 * 1024;
pub const DEFAULT_OUTPUT_LIMIT: usize = 40;
pub const MIN_QUERY_LEN: usize = 3;
pub const DEFAULT_MAX_UNMARKED_FILES: usize = 80_000;
pub const MAX_TRACE_DEPTH: usize = 16;

pub const JS_EXTS: &[&str] = &[".js", ".mjs", ".cjs"];
pub const TS_EXTS: &[&str] = &[".ts", ".tsx", ".jsx", ".cts", ".mts"];
pub const JS_TS_EXTS: &[&str] = &[".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".cts", ".mts"];
pub const HTML_EXTS: &[&str] = &[
    ".html", ".htm", ".jinja", ".jinja2", ".gohtml", ".tmpl", ".templ",
];
pub const JSP_EXTS: &[&str] = &[".jsp", ".jspx"];
pub const JVM_EXTS: &[&str] = &[".java", ".kt"];
pub const ROBOT_EXTS: &[&str] = &[".robot", ".resource"];

pub const HTTP_VERBS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

pub const ERROR_KEYS: &[&str] = &[
    "unknown_setting_reads",
    "unmapped_fetches",
    "method_mismatches",
    "cross_port_fetches",
    "missing_onclick_handlers",
    "missing_dom_ids",
    "doc_issues",
];

pub const INFO_KEYS: &[&str] = &[
    "unresolved_routes",
    "duplicate_routes",
    "unresolved_api_origins",
    "unresolved_api_wrappers",
    "proxied_fetches",
    "external_api_requests",
    "unused_settings",
    "unused_window_handlers",
    "unused_env_example",
    "undeclared_env_reads",
    "suspected_setting_typos",
    "duplicate_helpers",
    "nested_git_repos",
];

pub fn has_ext(name: &str, exts: &[&str]) -> bool {
    exts.iter().any(|ext| name.ends_with(ext))
}
