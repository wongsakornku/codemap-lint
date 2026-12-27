use crate::cache::FileCache;
use crate::constants::{HTML_EXTS, JS_EXTS, JSP_EXTS, JVM_EXTS, ROBOT_EXTS, TS_EXTS, has_ext};
use crate::models::DiscoveredFiles;
use crate::parsers::sql::{
    SqlSnippet, extract_sql_from_go, extract_sql_from_js, extract_sql_from_jvm,
    extract_sql_from_python, extract_sql_from_rust, extract_sql_from_sql_file,
};

const PY_EXTS: &[&str] = &[".py"];
const VUE_EXTS: &[&str] = &[".vue"];
const GO_EXTS: &[&str] = &[".go"];
const RUST_EXTS: &[&str] = &[".rs"];
const CSS_EXTS: &[&str] = &[".css"];
const SQL_EXTS: &[&str] = &[".sql"];
const ENV_SHELL_EXTS: &[&str] = &[".sh", ".bash", ".env"];
const HTML_TEMPLATE_EXTS: &[&str] = &[
    ".html", ".htm", ".jinja", ".jinja2", ".gohtml", ".tmpl", ".templ", ".jsp", ".jspx",
];

/// Canonical language identity used for exhaustive dispatch across engine stages.
///
/// Adding a variant here forces the compiler to flag every `match` without a wildcard
/// so new languages cannot silently skip dispatch sites.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum LanguageId {
    Python,
    JavaScript,
    TypeScript,
    Vue,
    Go,
    Rust,
    Jvm,
    Html,
    Css,
    Sql,
    Robot,
    EnvShell,
}

impl LanguageId {
    pub const ALL: &'static [LanguageId] = &[
        LanguageId::Python,
        LanguageId::JavaScript,
        LanguageId::TypeScript,
        LanguageId::Vue,
        LanguageId::Go,
        LanguageId::Rust,
        LanguageId::Jvm,
        LanguageId::Html,
        LanguageId::Css,
        LanguageId::Sql,
        LanguageId::Robot,
        LanguageId::EnvShell,
    ];

    pub fn id(self) -> &'static str {
        match self {
            LanguageId::Python => "python",
            LanguageId::JavaScript => "javascript",
            LanguageId::TypeScript => "typescript",
            LanguageId::Vue => "vue",
            LanguageId::Go => "go",
            LanguageId::Rust => "rust",
            LanguageId::Jvm => "jvm",
            LanguageId::Html => "html",
            LanguageId::Css => "css",
            LanguageId::Sql => "sql",
            LanguageId::Robot => "robot",
            LanguageId::EnvShell => "env_shell",
        }
    }

    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            LanguageId::Python => PY_EXTS,
            LanguageId::JavaScript => JS_EXTS,
            LanguageId::TypeScript => TS_EXTS,
            LanguageId::Vue => VUE_EXTS,
            LanguageId::Go => GO_EXTS,
            LanguageId::Rust => RUST_EXTS,
            LanguageId::Jvm => JVM_EXTS,
            LanguageId::Html => HTML_TEMPLATE_EXTS,
            LanguageId::Css => CSS_EXTS,
            LanguageId::Sql => SQL_EXTS,
            LanguageId::Robot => ROBOT_EXTS,
            LanguageId::EnvShell => ENV_SHELL_EXTS,
        }
    }

    pub fn from_path(path: &str) -> Option<LanguageId> {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        if has_ext(name, VUE_EXTS) {
            Some(LanguageId::Vue)
        } else if has_ext(name, PY_EXTS) {
            Some(LanguageId::Python)
        } else if has_ext(name, TS_EXTS) {
            Some(LanguageId::TypeScript)
        } else if has_ext(name, JS_EXTS) {
            Some(LanguageId::JavaScript)
        } else if has_ext(name, JVM_EXTS) {
            Some(LanguageId::Jvm)
        } else if has_ext(name, GO_EXTS) {
            Some(LanguageId::Go)
        } else if has_ext(name, RUST_EXTS) {
            Some(LanguageId::Rust)
        } else if has_ext(name, HTML_EXTS) || has_ext(name, JSP_EXTS) {
            Some(LanguageId::Html)
        } else if has_ext(name, CSS_EXTS) {
            Some(LanguageId::Css)
        } else if has_ext(name, SQL_EXTS) {
            Some(LanguageId::Sql)
        } else if has_ext(name, ROBOT_EXTS) {
            Some(LanguageId::Robot)
        } else if has_ext(name, ENV_SHELL_EXTS) || name.starts_with(".env.") {
            Some(LanguageId::EnvShell)
        } else {
            None
        }
    }

    pub fn supports_sql(self) -> bool {
        match self {
            LanguageId::Sql
            | LanguageId::Go
            | LanguageId::Rust
            | LanguageId::TypeScript
            | LanguageId::JavaScript
            | LanguageId::Python
            | LanguageId::Jvm => true,
            LanguageId::Vue
            | LanguageId::Html
            | LanguageId::Css
            | LanguageId::Robot
            | LanguageId::EnvShell => false,
        }
    }

    /// Whether files of this language must pass `has_sql_signal` before SQL extraction.
    pub fn requires_sql_signal(self) -> bool {
        match self {
            LanguageId::Sql => false,
            LanguageId::Go
            | LanguageId::Rust
            | LanguageId::TypeScript
            | LanguageId::JavaScript
            | LanguageId::Python
            | LanguageId::Jvm => true,
            LanguageId::Vue
            | LanguageId::Html
            | LanguageId::Css
            | LanguageId::Robot
            | LanguageId::EnvShell => false,
        }
    }

    pub fn sql_files(self, discovered: &DiscoveredFiles) -> Vec<String> {
        match self {
            LanguageId::Sql => discovered
                .other_files
                .iter()
                .filter(|fp| fp.ends_with(".sql"))
                .cloned()
                .collect(),
            LanguageId::Go => discovered.go_files.clone(),
            LanguageId::Rust => discovered.rust_files.clone(),
            LanguageId::TypeScript => discovered.ts_files.clone(),
            LanguageId::JavaScript => discovered.js_non_vendor_files.clone(),
            LanguageId::Python => discovered.py_files.clone(),
            LanguageId::Jvm => discovered.java_files.clone(),
            LanguageId::Vue
            | LanguageId::Html
            | LanguageId::Css
            | LanguageId::Robot
            | LanguageId::EnvShell => Vec::new(),
        }
    }

    pub fn prepare_sql_files(self, files: &[String], cache: &mut FileCache) {
        if files.is_empty() {
            return;
        }
        match self {
            LanguageId::Go => cache.prepare_go(files),
            LanguageId::Rust => cache.prepare_rust(files),
            LanguageId::TypeScript | LanguageId::JavaScript => cache.prepare_js(files),
            LanguageId::Python => cache.prepare_py_ast(files),
            LanguageId::Sql
            | LanguageId::Jvm
            | LanguageId::Vue
            | LanguageId::Html
            | LanguageId::Css
            | LanguageId::Robot
            | LanguageId::EnvShell => {}
        }
    }

    pub fn extract_sql_from_file(
        self,
        fp: &str,
        rel: &str,
        cache: &mut FileCache,
    ) -> Vec<SqlSnippet> {
        match self {
            LanguageId::Sql => {
                let lines = cache.shared_lines(fp);
                extract_sql_from_sql_file(rel, &lines)
            }
            LanguageId::Go => {
                let go = cache.shared_go(fp);
                extract_sql_from_go(rel, &go)
            }
            LanguageId::Rust => {
                let rs = cache.shared_rust(fp);
                extract_sql_from_rust(rel, &rs)
            }
            LanguageId::TypeScript => {
                let js = cache.shared_js(fp);
                extract_sql_from_js(rel, "ts", &js)
            }
            LanguageId::JavaScript => {
                let js = cache.shared_js(fp);
                extract_sql_from_js(rel, "js", &js)
            }
            LanguageId::Python => cache
                .parse_ast(fp)
                .map(|module| extract_sql_from_python(rel, &module))
                .unwrap_or_default(),
            LanguageId::Jvm => {
                let lang = if fp.ends_with(".kt") {
                    "kotlin"
                } else {
                    "java"
                };
                extract_sql_from_jvm(rel, lang, cache.text_ref(fp))
            }
            LanguageId::Vue
            | LanguageId::Html
            | LanguageId::Css
            | LanguageId::Robot
            | LanguageId::EnvShell => Vec::new(),
        }
    }
}
