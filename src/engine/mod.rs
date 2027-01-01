mod check;
mod find;
mod outline;

use aho_corasick::AhoCorasick;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};

use crate::cache::FileCache;
use crate::checkers::{check_config_and_env, check_docs as run_check_docs, check_wiring};
use crate::compatibility::{
    check_manifest_versions, enrich_py001_diagnostics, silent_miss_route_diagnostics,
};
use crate::config::load_config;
use crate::constants::{
    DEFAULT_OUTPUT_LIMIT, HTML_EXTS, JS_EXTS, JS_TS_EXTS, JSP_EXTS, JVM_EXTS, MIN_QUERY_LEN,
    ROBOT_EXTS, VERSION, has_ext,
};
use crate::diff_scope::{DiffScope, outline_counterparts, scope_check};
use crate::discovery::{
    discover_files_with_source_root, find_nested_git_repos, is_robot_artifact, rel_path,
};
use crate::frameworks::common::{
    RouteMatcher, match_route_methods, normalize_api_path, route_match_key,
};
use crate::frameworks::django::DjangoAdapter;
use crate::frameworks::fastapi::FastAPIAdapter;
use crate::frameworks::flask::FlaskAdapter;
use crate::frameworks::go_web::GoWebAdapter;
use crate::frameworks::mcp::McpAdapter;
use crate::frameworks::nextjs::{NextJSAdapter, nextjs_route_path};
use crate::frameworks::node_web::{
    NodeWebAdapter, maybe_imports_framework, maybe_raw_http_server,
    outline_node_routes_with_literals,
};
use crate::frameworks::rust_web::RustWebAdapter;
use crate::frameworks::spring::SpringBootAdapter;
use crate::frameworks::sveltekit::SvelteKitAdapter;
use crate::frameworks::tanstack::TanStackStartAdapter;
use crate::frameworks::trpc::TrpcAdapter;
use crate::frameworks::vite::ViteAdapter;
use crate::graph::{build_call_graph, shortest_path, walk_chain_in_direction};
use crate::hotspots::{GitDiffOutcome, git_change_counts, git_diff_files};
use crate::languages::LanguageId;
use crate::models::{DiscoveredFiles, LayerFacts, OutlineItem, ProjectConfig, RouteDef};
use crate::parsers::common::{SymbolQuery, cap_outline_text, collapse_ws, exact_text_pattern};
use crate::parsers::css::{extract_css_id_selectors, outline_css_views};
use crate::parsers::env_shell::extract_env_shell_facts;
use crate::parsers::go_lang::{extract_go_facts, find_go_symbols, outline_go_source};
use crate::parsers::html_templates::{
    extract_html_facts, extract_html_style_lines, outline_html_views,
};
use crate::parsers::java_spring::{
    extract_java_facts, find_java_symbols, index_kotlin_string_constants, jvm_dotted_call_pattern,
    kotlin_mapping_imports, maven_entries, outline_java_lang, spring_yaml_key_lines,
};
use crate::parsers::javascript::{
    ApiRequestPatterns, JsExtractContext, extract_js_facts, find_js_symbols,
    imported_axios_clients, imported_http_wrappers, outline_js, outline_js_hooks,
};
use crate::parsers::python::{
    extract_python_facts, extract_static_setting_keys, find_python_symbols, outline_python_items,
};
use crate::parsers::robot::{
    extract_robot_facts, find_robot_symbols, is_local_robot_request, outline_robot, robot_name,
};
use crate::parsers::rust_lang::{
    extract_rust_facts, find_rust_symbols, outline_rust_ast, outline_rust_source,
};
use crate::parsers::sql::{SqlSnippet, has_sql_signal, outline_sql};
use crate::parsers::typescript::{extract_ts_facts, outline_ts_react, outline_ts_react_for_path};
use crate::parsers::vue_sfc::vue_script_lines;

pub struct CodeMapEngine {
    pub root: PathBuf,
    pub config: ProjectConfig,
    pub cache: FileCache,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum FactMode {
    Check,
    Diff,
    Docs,
    Routes,
    Find,
    Trace,
}

impl FactMode {
    fn parser_mode(self) -> &'static str {
        match self {
            FactMode::Check | FactMode::Diff => "check",
            FactMode::Docs => "docs",
            FactMode::Routes => "routes",
            FactMode::Find => "find",
            FactMode::Trace => "trace",
        }
    }
}

impl CodeMapEngine {
    pub fn new(root: PathBuf, config: Option<ProjectConfig>, parse_cache: Option<PathBuf>) -> Self {
        let root = root.canonicalize().unwrap_or(root);
        let config = config.unwrap_or_else(|| load_config(&root, None, None).unwrap_or_default());
        Self {
            root,
            config,
            cache: FileCache::new(parse_cache),
        }
    }

    fn discover(&mut self) -> DiscoveredFiles {
        let _p = crate::profile::scope("discover");
        if let Some(pc) = self.cache.parse_cache_path() {
            let resolved_pc = resolve_path_best_effort(pc);
            if resolved_pc != self.root
                && let Ok(rel) = resolved_pc.strip_prefix(&self.root)
            {
                let rel_posix = rel.to_string_lossy().replace('\\', "/");
                if !rel_posix.is_empty() && rel_posix != "." {
                    let mut cfg = self.config.clone();
                    cfg.exclude.push(rel_posix);
                    return discover_files_with_source_root(
                        &self.root,
                        &cfg,
                        self.cache.source_root(),
                    );
                }
            }
        }
        discover_files_with_source_root(&self.root, &self.config, self.cache.source_root())
    }

    pub(crate) fn refuse_discovered(discovered: &DiscoveredFiles) -> Option<Value> {
        discovered.aborted_reason.as_ref().map(|reason| {
            json!({
                "error": reason,
                "skipped": "scan_blocked",
            })
        })
    }

    pub(crate) fn collect_facts(
        &mut self,
        discovered: &DiscoveredFiles,
        mode: FactMode,
        needles: Option<&HashSet<String>>,
    ) -> LayerFacts {
        let _p = crate::profile::scope("collect_facts");
        let mut facts = LayerFacts::default();
        let mut route_literals: HashMap<String, crate::frameworks::node_web::LiteralPositions> =
            HashMap::new();
        let mut hono_files: HashSet<String> = HashSet::new();
        let adapters_py = !discovered.py_files.is_empty();
        let adapters_js =
            !discovered.js_non_vendor_files.is_empty() || !discovered.ts_files.is_empty();
        for &lang in LanguageId::ALL {
            match lang {
                LanguageId::Python => {
                    if adapters_py {
                        let _p = crate::profile::scope("facts.adapters_py");
                        let py_adapters = self.cache.cached_py_facts(
                            &discovered.py_files,
                            &self.root,
                            &self.config,
                            "adapters_py",
                            |cache| {
                                let mut out = LayerFacts::default();
                                out.merge(FastAPIAdapter.extract_facts(
                                    discovered,
                                    &self.root,
                                    cache,
                                    &self.config,
                                ));
                                out.merge(FlaskAdapter.extract_facts(
                                    discovered,
                                    &self.root,
                                    cache,
                                    &self.config,
                                ));
                                out.merge(DjangoAdapter.extract_facts(
                                    discovered,
                                    &self.root,
                                    cache,
                                    &self.config,
                                ));
                                out
                            },
                        );
                        facts.merge(py_adapters);
                    }
                }
                LanguageId::JavaScript => {
                    if adapters_js {
                        let _p = crate::profile::scope("facts.adapters_js");
                        facts.merge(NextJSAdapter.extract_facts_with(
                            discovered,
                            &self.root,
                            &mut self.cache,
                            &self.config,
                            Some(&mut route_literals),
                        ));
                        facts.merge(NodeWebAdapter.extract_facts_with(
                            discovered,
                            &self.root,
                            &mut self.cache,
                            &self.config,
                            Some(&mut route_literals),
                            Some(&mut hono_files),
                        ));
                        facts.merge(ViteAdapter.extract_facts_with(
                            discovered,
                            &self.root,
                            &mut self.cache,
                            &self.config,
                            Some(&mut route_literals),
                        ));
                        facts.merge(TanStackStartAdapter.extract_facts_with(
                            discovered,
                            &self.root,
                            &mut self.cache,
                            &self.config,
                            Some(&mut route_literals),
                        ));
                        facts.merge(SvelteKitAdapter.extract_facts(
                            discovered,
                            &self.root,
                            &mut self.cache,
                            &self.config,
                        ));
                        facts.merge(TrpcAdapter.extract_facts(
                            discovered,
                            &self.root,
                            &mut self.cache,
                            &self.config,
                        ));
                    }
                }
                LanguageId::TypeScript | LanguageId::Vue => {}
                LanguageId::Go => {
                    if !discovered.go_files.is_empty() {
                        let _p = crate::profile::scope("facts.adapter_go");
                        facts.merge(GoWebAdapter.extract_facts_with(
                            discovered,
                            &self.root,
                            &mut self.cache,
                            &self.config,
                            matches!(mode, FactMode::Trace | FactMode::Diff),
                        ));
                    }
                }
                LanguageId::Rust => {
                    if !discovered.rust_files.is_empty() {
                        let _p = crate::profile::scope("facts.adapter_rust");
                        facts.merge(RustWebAdapter.extract_facts(
                            discovered,
                            &self.root,
                            &mut self.cache,
                            &self.config,
                        ));
                    }
                }
                LanguageId::Jvm => {
                    if !discovered.java_files.is_empty()
                        || !discovered.spring_config_files.is_empty()
                    {
                        let _p = crate::profile::scope("facts.adapter_spring");
                        facts.merge(SpringBootAdapter.extract_facts(
                            discovered,
                            &self.root,
                            &mut self.cache,
                            &self.config,
                        ));
                    }
                }
                LanguageId::Html
                | LanguageId::Css
                | LanguageId::Sql
                | LanguageId::Robot
                | LanguageId::EnvShell => {}
            }
        }
        if adapters_py || adapters_js {
            let _p = crate::profile::scope("facts.adapter_mcp");
            facts.merge(McpAdapter.extract_facts(
                discovered,
                &self.root,
                &mut self.cache,
                &self.config,
            ));
        }
        {
            let _p = crate::profile::scope("facts.adapter_custom_rules");
            facts.merge(
                crate::frameworks::custom_rules::CustomRulesAdapter.extract_facts(
                    discovered,
                    &self.root,
                    &mut self.cache,
                    &self.config,
                ),
            );
        }

        let html_and_jsp: Vec<String> = discovered
            .html_files
            .iter()
            .chain(discovered.jsp_files.iter())
            .cloned()
            .collect();
        let (axios_imports, http_imports) =
            if !discovered.ts_files.is_empty() || !discovered.js_non_vendor_files.is_empty() {
                let _p = crate::profile::scope("facts.js_imports");
                let files: Vec<String> = discovered
                    .ts_files
                    .iter()
                    .chain(discovered.js_non_vendor_files.iter())
                    .cloned()
                    .collect();
                let ax = imported_axios_clients(&files, &self.root, &mut self.cache);
                let hw = imported_http_wrappers(
                    &files,
                    &self.root,
                    &mut self.cache,
                    &self.config.http_wrappers,
                );
                (ax, hw)
            } else {
                (HashMap::new(), HashMap::new())
            };
        if mode == FactMode::Docs {
            if !discovered.js_files.is_empty() {
                let _p = crate::profile::scope("facts.js");
                facts.merge(extract_js_facts(
                    &discovered.js_files,
                    &discovered.js_non_vendor_files,
                    &html_and_jsp,
                    &self.root,
                    &mut self.cache,
                    &self.config,
                    JsExtractContext {
                        mode: mode.parser_mode(),
                        ..Default::default()
                    },
                ));
            }
            if !html_and_jsp.is_empty() {
                let _p = crate::profile::scope("facts.html");
                facts.merge(extract_html_facts(
                    &html_and_jsp,
                    &self.root,
                    &mut self.cache,
                    &self.config,
                    mode.parser_mode(),
                ));
            }
        } else if mode != FactMode::Routes {
            let mut py_files = discovered.py_files.clone();
            let mut js_files = discovered.js_files.clone();
            let mut js_non_vendor = discovered.js_non_vendor_files.clone();
            let mut ts_files = discovered.ts_files.clone();
            let mut go_files = discovered.go_files.clone();
            let mut rust_files = discovered.rust_files.clone();
            let mut env_files = discovered.env_files.clone();
            let mut shell_files = discovered.shell_files.clone();
            let mut html_targets = html_and_jsp.clone();
            if mode == FactMode::Find
                && let Some(needles) = needles
            {
                let _p = crate::profile::scope("facts.find_prefilter");
                let all_ascii = needles.iter().all(|n| n.is_ascii());
                let ac = (all_ascii && !needles.is_empty()).then(|| {
                    let pats: Vec<&str> = needles.iter().map(String::as_str).collect();
                    aho_corasick::AhoCorasick::builder()
                        .ascii_case_insensitive(true)
                        .build(pats)
                        .unwrap()
                });
                let has_needle = |cache: &mut FileCache, fp: &str| {
                    if let Some(ref ac) = ac {
                        ac.is_match(cache.text_ref(fp))
                    } else {
                        let txt = cache.lowercase_text(fp);
                        needles.iter().any(|n| txt.contains(n))
                    }
                };
                py_files.retain(|fp| {
                    let txt = self.cache.text_ref(fp);
                    let has_env = txt.contains("environ") || txt.contains("getenv");
                    has_env
                        || if let Some(ref ac) = ac {
                            ac.is_match(txt)
                        } else {
                            let low = self.cache.lowercase_text(fp);
                            needles.iter().any(|n| low.contains(n))
                        }
                });
                js_files.retain(|fp| {
                    let rel = rel_path(fp, &self.root);
                    axios_imports.contains_key(&rel)
                        || http_imports.contains_key(&rel)
                        || has_needle(&mut self.cache, fp)
                });
                let js_set: HashSet<_> = js_files.iter().cloned().collect();
                js_non_vendor.retain(|fp| js_set.contains(fp));
                ts_files.retain(|fp| {
                    let rel = rel_path(fp, &self.root);
                    axios_imports.contains_key(&rel)
                        || http_imports.contains_key(&rel)
                        || has_needle(&mut self.cache, fp)
                });
                go_files.retain(|fp| has_needle(&mut self.cache, fp));
                // A Go env key can appear at the call site in a different file from its reader.
                let go_dirs: HashSet<_> = go_files
                    .iter()
                    .filter_map(|fp| Path::new(fp).parent())
                    .collect();
                let go_matches: HashSet<_> = go_files.iter().collect();
                let readers: Vec<_> = discovered
                    .go_files
                    .iter()
                    .filter(|fp| {
                        if go_matches.contains(fp)
                            || !Path::new(fp)
                                .parent()
                                .is_some_and(|dir| go_dirs.contains(dir))
                        {
                            return false;
                        }
                        let source = self.cache.text_ref(fp);
                        source.contains("Getenv") || source.contains("LookupEnv")
                    })
                    .cloned()
                    .collect();
                go_files.extend(readers);
                rust_files.retain(|fp| has_needle(&mut self.cache, fp));
                env_files.retain(|fp| has_needle(&mut self.cache, fp));
                shell_files.retain(|fp| has_needle(&mut self.cache, fp));
                html_targets.retain(|fp| has_needle(&mut self.cache, fp));
            }
            let parser_mode = mode.parser_mode();
            let js_ctx = JsExtractContext {
                mode: parser_mode,
                include_enclosing_fn: false,
                route_literals: Some(&route_literals),
                hono_files: Some(&hono_files),
                axios_imports: Some(&axios_imports),
                http_imports: Some(&http_imports),
            };
            for &lang in LanguageId::ALL {
                match lang {
                    LanguageId::Python => {
                        if !py_files.is_empty() || !self.config.settings.sources.is_empty() {
                            let _p = crate::profile::scope("facts.python");
                            let py_facts = self.cache.cached_py_facts(
                                &py_files,
                                &self.root,
                                &self.config,
                                parser_mode,
                                |cache| {
                                    extract_python_facts(
                                        &py_files,
                                        &self.root,
                                        cache,
                                        &self.config,
                                        parser_mode,
                                    )
                                },
                            );
                            facts.merge(py_facts);
                        }
                    }
                    LanguageId::JavaScript => {
                        if !js_files.is_empty()
                            || (parser_mode == "check" && !html_targets.is_empty())
                        {
                            let _p = crate::profile::scope("facts.js");
                            facts.merge(extract_js_facts(
                                &js_files,
                                &js_non_vendor,
                                &html_targets,
                                &self.root,
                                &mut self.cache,
                                &self.config,
                                js_ctx,
                            ));
                        }
                    }
                    LanguageId::TypeScript => {
                        if !ts_files.is_empty() {
                            let _p = crate::profile::scope("facts.ts");
                            facts.merge(extract_ts_facts(
                                &ts_files,
                                &self.root,
                                &mut self.cache,
                                &self.config,
                                js_ctx,
                            ));
                        }
                    }
                    LanguageId::Vue => {}
                    LanguageId::Go => {
                        if !go_files.is_empty() {
                            let _p = crate::profile::scope("facts.go");
                            facts.merge(extract_go_facts(&go_files, &self.root, &mut self.cache));
                        }
                    }
                    LanguageId::Rust => {
                        if !rust_files.is_empty() {
                            let _p = crate::profile::scope("facts.rust");
                            facts.merge(extract_rust_facts(
                                &rust_files,
                                &self.root,
                                &mut self.cache,
                            ));
                        }
                    }
                    LanguageId::Jvm => {
                        if mode == FactMode::Find {
                            for fp in &discovered.all_files {
                                if fp.ends_with("pom.xml") {
                                    let xml = self.cache.read_text(fp);
                                    facts
                                        .maven
                                        .extend(maven_entries(&xml, &rel_path(fp, &self.root)));
                                }
                            }
                        }
                        if !discovered.java_files.is_empty()
                            || !discovered.spring_config_files.is_empty()
                        {
                            let _p = crate::profile::scope("facts.java");
                            facts.merge(extract_java_facts(
                                &discovered.java_files,
                                &discovered.spring_config_files,
                                &self.root,
                                &mut self.cache,
                                &self.config,
                                &discovered.other_files,
                                mode == FactMode::Find,
                            ));
                        }
                    }
                    LanguageId::Html => {
                        if !html_targets.is_empty() {
                            let _p = crate::profile::scope("facts.html");
                            facts.merge(extract_html_facts(
                                &html_targets,
                                &self.root,
                                &mut self.cache,
                                &self.config,
                                parser_mode,
                            ));
                        }
                    }
                    LanguageId::Css | LanguageId::Sql => {}
                    LanguageId::Robot => {
                        if !discovered.robot_files.is_empty()
                            && matches!(
                                mode,
                                FactMode::Check | FactMode::Diff | FactMode::Find | FactMode::Trace
                            )
                        {
                            let _p = crate::profile::scope("facts.robot");
                            facts.merge(extract_robot_facts(
                                discovered,
                                &self.root,
                                &mut self.cache,
                            ));
                        }
                    }
                    LanguageId::EnvShell => {
                        if !env_files.is_empty() || !shell_files.is_empty() {
                            let _p = crate::profile::scope("facts.env_shell");
                            facts.merge(extract_env_shell_facts(
                                &env_files,
                                &shell_files,
                                &self.root,
                                &mut self.cache,
                            ));
                        }
                    }
                }
            }
        }

        if !facts.routes.is_empty() {
            let mut seen = HashSet::new();
            facts.routes.retain(|r| {
                seen.insert((
                    r.method.clone(),
                    r.path.clone(),
                    r.file.clone(),
                    r.line,
                    r.service.clone(),
                    r.order,
                ))
            });
        }
        for diag in self.cache.diagnostics.clone() {
            let mut rel_diag = diag;
            if !rel_diag.file.is_empty() && Path::new(&rel_diag.file).is_absolute() {
                rel_diag.file = rel_path(&rel_diag.file, &self.root);
            }
            if !facts.diagnostics.contains(&rel_diag) {
                facts.diagnostics.push(rel_diag);
            }
        }
        enrich_py001_diagnostics(
            discovered,
            &self.root,
            &mut self.cache,
            &mut facts.diagnostics,
        );
        if matches!(
            mode,
            FactMode::Check | FactMode::Diff | FactMode::Routes | FactMode::Trace
        ) {
            let py_fw = adapters_py
                && (FastAPIAdapter.detect(discovered, &mut self.cache)
                    || FlaskAdapter.detect(discovered, &mut self.cache));
            for diag in silent_miss_route_diagnostics(
                discovered,
                &self.root,
                &mut self.cache,
                &facts,
                py_fw,
            ) {
                if !facts.diagnostics.contains(&diag) {
                    facts.diagnostics.push(diag);
                }
            }
        }
        facts
    }
}

fn posix_normpath(path: &str) -> String {
    let is_abs = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for comp in path.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp == ".." {
            if let Some(&last) = parts.last()
                && last != ".."
            {
                parts.pop();
                continue;
            }
            if !is_abs {
                parts.push("..");
            }
        } else {
            parts.push(comp);
        }
    }
    if is_abs {
        format!("/{}", parts.join("/"))
    } else if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

fn normalize_path_filters(paths: &[String], root: &Path) -> Vec<String> {
    if paths.is_empty() {
        return Vec::new();
    }
    let root_resolved = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in paths {
        let entry = raw.trim();
        if entry.is_empty() {
            continue;
        }
        let p = Path::new(entry);
        let rel = if p.is_absolute() {
            let resolved = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
            rel_path(&resolved.to_string_lossy(), &root_resolved)
        } else {
            entry.replace('\\', "/")
        };
        let mut norm = posix_normpath(&rel);
        while let Some(stripped) = norm.strip_prefix("./") {
            norm = stripped.to_string();
        }
        let norm = norm.trim_end_matches('/').to_string();
        if norm.is_empty() || norm == "." {
            return Vec::new();
        }
        if seen.insert(norm.clone()) {
            out.push(norm);
        }
    }
    out
}

fn matches_path_filters(rel: &str, prefixes: &[String]) -> bool {
    prefixes.is_empty()
        || prefixes
            .iter()
            .any(|pref| rel == pref || rel.starts_with(&format!("{pref}/")))
}

fn filter_discovered_by_paths(
    discovered: DiscoveredFiles,
    root: &Path,
    prefixes: &[String],
) -> DiscoveredFiles {
    if prefixes.is_empty() {
        return discovered;
    }
    filter_discovered_files(
        discovered,
        |fp| matches_path_filters(&rel_path(fp, root), prefixes),
        |rel| matches_path_filters(rel, prefixes),
    )
}

pub(crate) fn filter_discovered_files(
    discovered: DiscoveredFiles,
    include_file: impl Fn(&str) -> bool,
    include_oversized: impl Fn(&str) -> bool,
) -> DiscoveredFiles {
    let keep = |items: Vec<String>| -> Vec<String> {
        items.into_iter().filter(|fp| include_file(fp)).collect()
    };
    DiscoveredFiles {
        py_files: keep(discovered.py_files),
        py_test_files: keep(discovered.py_test_files),
        html_files: keep(discovered.html_files),
        js_files: keep(discovered.js_files),
        js_non_vendor_files: keep(discovered.js_non_vendor_files),
        ts_files: keep(discovered.ts_files),
        ts_test_files: keep(discovered.ts_test_files),
        java_files: keep(discovered.java_files),
        java_test_files: keep(discovered.java_test_files),
        go_files: keep(discovered.go_files),
        go_test_files: keep(discovered.go_test_files),
        rust_files: keep(discovered.rust_files),
        rust_test_files: keep(discovered.rust_test_files),
        robot_files: keep(discovered.robot_files),
        jsp_files: keep(discovered.jsp_files),
        spring_config_files: keep(discovered.spring_config_files),
        css_files: keep(discovered.css_files),
        env_files: keep(discovered.env_files),
        shell_files: keep(discovered.shell_files),
        doc_files: keep(discovered.doc_files),
        other_files: keep(discovered.other_files),
        all_files: keep(discovered.all_files),
        skipped_oversized: discovered
            .skipped_oversized
            .into_iter()
            .filter(|rel| include_oversized(rel))
            .collect(),
        aborted_reason: discovered.aborted_reason,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_scan_coverage(
    files_scanned: usize,
    skipped_oversized: usize,
    diagnostics_count: usize,
    unresolved_routes: usize,
    unresolved_origins: usize,
    unresolved_wrappers: usize,
    dynamic_sql: usize,
    unavailable_reason: &str,
) -> Value {
    if !unavailable_reason.is_empty() {
        return json!({"status": "unavailable", "reason": unavailable_reason});
    }
    let mut gaps = Vec::new();
    if skipped_oversized > 0 {
        gaps.push(json!({
            "code": "skipped_oversized",
            "count": skipped_oversized,
            "detail": format!("{skipped_oversized} file(s) exceeded max_file_bytes"),
        }));
    }
    if diagnostics_count > 0 {
        gaps.push(json!({
            "code": "diagnostics",
            "count": diagnostics_count,
            "detail": format!("{diagnostics_count} parse/adapter diagnostic(s)"),
        }));
    }
    if unresolved_routes > 0 {
        gaps.push(json!({
            "code": "unresolved_routes",
            "count": unresolved_routes,
            "detail": format!("{unresolved_routes} route mount/path unresolved"),
        }));
    }
    if unresolved_origins > 0 {
        gaps.push(json!({
            "code": "unresolved_origins",
            "count": unresolved_origins,
            "detail": format!("{unresolved_origins} request origin unresolved"),
        }));
    }
    if unresolved_wrappers > 0 {
        gaps.push(json!({
            "code": "unresolved_wrappers",
            "count": unresolved_wrappers,
            "detail": format!("{unresolved_wrappers} wrapper call(s) have unresolved arguments"),
        }));
    }
    if dynamic_sql > 0 {
        gaps.push(json!({
            "code": "dynamic_sql",
            "count": dynamic_sql,
            "detail": format!("{dynamic_sql} dynamic SQL statement(s)"),
        }));
    }
    if !gaps.is_empty() {
        json!({"status": "partial", "files_scanned": files_scanned, "gaps": gaps})
    } else {
        json!({"status": "complete", "files_scanned": files_scanned})
    }
}

fn route_methods_set(method: &str) -> HashSet<String> {
    method
        .split(',')
        .map(|m| m.trim().to_ascii_uppercase())
        .filter(|m| !m.is_empty())
        .collect()
}

fn resolve_path_best_effort(path: &Path) -> PathBuf {
    if let Ok(c) = path.canonicalize() {
        return c;
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut suffix = Vec::new();
    let mut cur = abs.as_path();
    while !cur.exists() {
        if let Some(name) = cur.file_name() {
            suffix.push(name.to_os_string());
        }
        match cur.parent() {
            Some(p) if p != cur => cur = p,
            _ => return abs,
        }
    }
    let mut base = cur.canonicalize().unwrap_or_else(|_| cur.to_path_buf());
    for part in suffix.into_iter().rev() {
        base.push(part);
    }
    base
}
