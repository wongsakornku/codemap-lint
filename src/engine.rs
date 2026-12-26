use aho_corasick::AhoCorasick;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};

use crate::cache::FileCache;
use crate::checkers::{check_config_and_env, check_docs as run_check_docs, check_wiring};
use crate::compatibility::{
    check_manifest_versions, enrich_py001_diagnostics, silent_miss_route_diagnostics,
};
use crate::config::load_config;
use crate::diff_scope::{DiffScope, outline_counterparts, scope_check};
use crate::constants::{has_ext, DEFAULT_OUTPUT_LIMIT, HTML_EXTS, JS_EXTS, JS_TS_EXTS, JSP_EXTS, JVM_EXTS, MIN_QUERY_LEN, ROBOT_EXTS, TS_EXTS, VERSION};
use crate::discovery::{discover_files_with_source_root, find_nested_git_repos, is_robot_artifact, rel_path};
use crate::frameworks::common::{match_route_methods, normalize_api_path, route_match_key, RouteMatcher};
use crate::frameworks::django::DjangoAdapter;
use crate::frameworks::fastapi::FastAPIAdapter;
use crate::frameworks::flask::FlaskAdapter;
use crate::frameworks::go_web::GoWebAdapter;
use crate::frameworks::mcp::McpAdapter;
use crate::frameworks::nextjs::{nextjs_route_path, NextJSAdapter};
use crate::frameworks::node_web::{maybe_imports_framework, maybe_raw_http_server, outline_node_routes_with_literals, NodeWebAdapter};
use crate::frameworks::rust_web::RustWebAdapter;
use crate::frameworks::spring::SpringBootAdapter;
use crate::frameworks::sveltekit::SvelteKitAdapter;
use crate::frameworks::tanstack::TanStackStartAdapter;
use crate::frameworks::trpc::TrpcAdapter;
use crate::frameworks::vite::ViteAdapter;
use crate::graph::{build_call_graph, shortest_path, walk_chain_in_direction};
use crate::hotspots::{git_change_counts, git_diff_files, GitDiffOutcome};
use crate::models::{DiscoveredFiles, LayerFacts, OutlineItem, ProjectConfig, RouteDef};
use crate::parsers::common::{cap_outline_text, collapse_ws, exact_text_pattern, SymbolQuery};
use crate::parsers::css::{extract_css_id_selectors, outline_css_views};
use crate::parsers::env_shell::extract_env_shell_facts;
use crate::parsers::go_lang::{extract_go_facts, find_go_symbols, outline_go_source};
use crate::parsers::html_templates::{extract_html_facts, extract_html_style_lines, outline_html_views};
use crate::parsers::java_spring::{extract_java_facts, find_java_symbols, index_kotlin_string_constants, jvm_dotted_call_pattern, kotlin_mapping_imports, maven_entries, outline_java, spring_yaml_key_lines};
use crate::parsers::javascript::{extract_js_facts, find_js_symbols, imported_axios_clients, imported_http_wrappers, outline_js, outline_js_hooks, ApiRequestPatterns, JsExtractContext};
use crate::parsers::python::{extract_python_facts, extract_static_setting_keys, find_python_symbols, outline_python_items};
use crate::parsers::robot::{extract_robot_facts, find_robot_symbols, is_local_robot_request, outline_robot, robot_name};
use crate::parsers::rust_lang::{extract_rust_facts, find_rust_symbols, outline_rust_source};
use crate::parsers::sql::{
    extract_sql_from_go, extract_sql_from_js, extract_sql_from_jvm, extract_sql_from_python,
    extract_sql_from_rust, extract_sql_from_sql_file, has_sql_signal, outline_sql, SqlSnippet,
};
use crate::parsers::typescript::{extract_ts_facts, outline_ts_react};
use crate::parsers::vue_sfc::vue_script_lines;

pub struct CodeMapEngine {
    pub root: PathBuf,
    pub config: ProjectConfig,
    pub cache: FileCache,
}

impl CodeMapEngine {
    pub fn new(root: PathBuf, config: Option<ProjectConfig>, parse_cache: Option<PathBuf>) -> Self {
        let root = root.canonicalize().unwrap_or(root);
        let config = config.unwrap_or_else(|| load_config(&root, None, None).unwrap_or_default());
        Self { root, config, cache: FileCache::new(parse_cache) }
    }

    fn discover(&mut self) -> DiscoveredFiles {
        let _p = crate::profile::scope("discover");
        if let Some(pc) = self.cache.parse_cache_path() {
            let resolved_pc = resolve_path_best_effort(pc);
            if resolved_pc != self.root
                && let Ok(rel) = resolved_pc.strip_prefix(&self.root) {
                    let rel_posix = rel.to_string_lossy().replace('\\', "/");
                    if !rel_posix.is_empty() && rel_posix != "." {
                        let mut cfg = self.config.clone();
                        cfg.exclude.push(rel_posix);
                        return discover_files_with_source_root(&self.root, &cfg, self.cache.source_root());
                    }
                }
        }
        discover_files_with_source_root(&self.root, &self.config, self.cache.source_root())
    }

    pub(crate) fn collect_facts(&mut self, discovered: &DiscoveredFiles, mode: &str, needles: Option<&HashSet<String>>) -> LayerFacts {
        let _p = crate::profile::scope("collect_facts");
        let mut facts = LayerFacts::default();
        let mut route_literals: HashMap<String, crate::frameworks::node_web::LiteralPositions> = HashMap::new();
        let mut hono_files: HashSet<String> = HashSet::new();
        let adapters_py = !discovered.py_files.is_empty();
        let adapters_js = !discovered.js_non_vendor_files.is_empty() || !discovered.ts_files.is_empty();
        if adapters_py {
            let _p = crate::profile::scope("facts.adapters_py");
            facts.merge(FastAPIAdapter.extract_facts(discovered, &self.root, &mut self.cache, &self.config));
            facts.merge(FlaskAdapter.extract_facts(discovered, &self.root, &mut self.cache, &self.config));
            facts.merge(DjangoAdapter.extract_facts(discovered, &self.root, &mut self.cache, &self.config));
        }
        if adapters_js {
            let _p = crate::profile::scope("facts.adapters_js");
            facts.merge(NextJSAdapter.extract_facts_with(discovered, &self.root, &mut self.cache, &self.config, Some(&mut route_literals)));
            facts.merge(NodeWebAdapter.extract_facts_with(discovered, &self.root, &mut self.cache, &self.config, Some(&mut route_literals), Some(&mut hono_files)));
            facts.merge(ViteAdapter.extract_facts_with(discovered, &self.root, &mut self.cache, &self.config, Some(&mut route_literals)));
            facts.merge(TanStackStartAdapter.extract_facts_with(discovered, &self.root, &mut self.cache, &self.config, Some(&mut route_literals)));
            facts.merge(SvelteKitAdapter.extract_facts(discovered, &self.root, &mut self.cache, &self.config));
            facts.merge(TrpcAdapter.extract_facts(discovered, &self.root, &mut self.cache, &self.config));
        }
        if adapters_py || adapters_js {
            let _p = crate::profile::scope("facts.adapter_mcp");
            facts.merge(McpAdapter.extract_facts(discovered, &self.root, &mut self.cache, &self.config));
        }
        if !discovered.java_files.is_empty() || !discovered.spring_config_files.is_empty() {
            let _p = crate::profile::scope("facts.adapter_spring");
            facts.merge(SpringBootAdapter.extract_facts(discovered, &self.root, &mut self.cache, &self.config));
        }
        if !discovered.go_files.is_empty() {
            let _p = crate::profile::scope("facts.adapter_go");
            facts.merge(GoWebAdapter.extract_facts_with(discovered, &self.root, &mut self.cache, &self.config, mode == "trace" || mode == "diff"));
        }
        if !discovered.rust_files.is_empty() {
            let _p = crate::profile::scope("facts.adapter_rust");
            facts.merge(RustWebAdapter.extract_facts(discovered, &self.root, &mut self.cache, &self.config));
        }

        let html_and_jsp: Vec<String> = discovered.html_files.iter().chain(discovered.jsp_files.iter()).cloned().collect();
        let (axios_imports, http_imports) = if !discovered.ts_files.is_empty() || !discovered.js_non_vendor_files.is_empty() {
            let _p = crate::profile::scope("facts.js_imports");
            let files: Vec<String> = discovered.ts_files.iter().chain(discovered.js_non_vendor_files.iter()).cloned().collect();
            let ax = imported_axios_clients(&files, &self.root, &mut self.cache);
            let hw = imported_http_wrappers(&files, &self.root, &mut self.cache, &self.config.http_wrappers);
            (ax, hw)
        } else {
            (HashMap::new(), HashMap::new())
        };
        if mode == "docs" {
            if !discovered.js_files.is_empty() {
                let _p = crate::profile::scope("facts.js");
                facts.merge(extract_js_facts(&discovered.js_files, &discovered.js_non_vendor_files, &html_and_jsp, &self.root, &mut self.cache, &self.config, JsExtractContext { mode: "docs", ..Default::default() }));
            }
            if !html_and_jsp.is_empty() {
                let _p = crate::profile::scope("facts.html");
                facts.merge(extract_html_facts(&html_and_jsp, &self.root, &mut self.cache, &self.config, "docs"));
            }
        } else if mode != "routes" {
            let mut py_files = discovered.py_files.clone();
            let mut js_files = discovered.js_files.clone();
            let mut js_non_vendor = discovered.js_non_vendor_files.clone();
            let mut ts_files = discovered.ts_files.clone();
            let mut go_files = discovered.go_files.clone();
            let mut rust_files = discovered.rust_files.clone();
            let mut env_files = discovered.env_files.clone();
            let mut shell_files = discovered.shell_files.clone();
            let mut html_targets = html_and_jsp.clone();
            if mode == "find"
                && let Some(needles) = needles {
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
                        has_env || if let Some(ref ac) = ac {
                            ac.is_match(txt)
                        } else {
                            let low = self.cache.lowercase_text(fp);
                            needles.iter().any(|n| low.contains(n))
                        }
                    });
                    js_files.retain(|fp| {
                        let rel = rel_path(fp, &self.root);
                        axios_imports.contains_key(&rel) || http_imports.contains_key(&rel) || has_needle(&mut self.cache, fp)
                    });
                    let js_set: HashSet<_> = js_files.iter().cloned().collect();
                    js_non_vendor.retain(|fp| js_set.contains(fp));
                    ts_files.retain(|fp| {
                        let rel = rel_path(fp, &self.root);
                        axios_imports.contains_key(&rel) || http_imports.contains_key(&rel) || has_needle(&mut self.cache, fp)
                    });
                    go_files.retain(|fp| has_needle(&mut self.cache, fp));
                    // A Go env key can appear at the call site in a different file from its reader.
                    let go_dirs: HashSet<_> = go_files.iter().filter_map(|fp| Path::new(fp).parent()).collect();
                    let go_matches: HashSet<_> = go_files.iter().collect();
                    let readers: Vec<_> = discovered.go_files.iter().filter(|fp| {
                        if go_matches.contains(fp) || !Path::new(fp).parent().is_some_and(|dir| go_dirs.contains(dir)) {
                            return false;
                        }
                        let source = self.cache.text_ref(fp);
                        source.contains("Getenv") || source.contains("LookupEnv")
                    }).cloned().collect();
                    go_files.extend(readers);
                    rust_files.retain(|fp| has_needle(&mut self.cache, fp));
                    env_files.retain(|fp| has_needle(&mut self.cache, fp));
                    shell_files.retain(|fp| has_needle(&mut self.cache, fp));
                    html_targets.retain(|fp| has_needle(&mut self.cache, fp));
                }
            let parser_mode = if mode == "diff" { "check" } else { mode };
            if !py_files.is_empty() || !self.config.settings.sources.is_empty() {
                let _p = crate::profile::scope("facts.python");
                let py_facts = self.cache.cached_py_facts(
                    &py_files,
                    &self.root,
                    &self.config,
                    parser_mode,
                    |cache| extract_python_facts(&py_files, &self.root, cache, &self.config, parser_mode),
                );
                facts.merge(py_facts);
            }
            let js_ctx = JsExtractContext {
                mode: parser_mode,
                include_enclosing_fn: false,
                route_literals: Some(&route_literals),
                hono_files: Some(&hono_files),
                axios_imports: Some(&axios_imports),
                http_imports: Some(&http_imports),
            };
            if !js_files.is_empty() || (parser_mode == "check" && !html_targets.is_empty()) {
                let _p = crate::profile::scope("facts.js");
                facts.merge(extract_js_facts(&js_files, &js_non_vendor, &html_targets, &self.root, &mut self.cache, &self.config, js_ctx));
            }
            if !ts_files.is_empty() {
                let _p = crate::profile::scope("facts.ts");
                facts.merge(extract_ts_facts(&ts_files, &self.root, &mut self.cache, &self.config, js_ctx));
            }
            if !go_files.is_empty() {
                let _p = crate::profile::scope("facts.go");
                facts.merge(extract_go_facts(&go_files, &self.root, &mut self.cache));
            }
            if !rust_files.is_empty() {
                let _p = crate::profile::scope("facts.rust");
                facts.merge(extract_rust_facts(&rust_files, &self.root, &mut self.cache));
            }
            if !discovered.robot_files.is_empty() && matches!(mode, "check" | "diff" | "find" | "trace") {
                let _p = crate::profile::scope("facts.robot");
                facts.merge(extract_robot_facts(discovered, &self.root, &mut self.cache));
            }
            if mode == "find" {
                for fp in &discovered.all_files {
                    if fp.ends_with("pom.xml") {
                        let xml = self.cache.read_text(fp);
                        facts.maven.extend(maven_entries(&xml, &rel_path(fp, &self.root)));
                    }
                }
            }
            if !discovered.java_files.is_empty() || !discovered.spring_config_files.is_empty() {
                let _p = crate::profile::scope("facts.java");
                facts.merge(extract_java_facts(&discovered.java_files, &discovered.spring_config_files, &self.root, &mut self.cache, &self.config, &discovered.other_files, mode == "find"));
            }
            if !html_targets.is_empty() {
                let _p = crate::profile::scope("facts.html");
                facts.merge(extract_html_facts(&html_targets, &self.root, &mut self.cache, &self.config, parser_mode));
            }
            if !env_files.is_empty() || !shell_files.is_empty() {
                let _p = crate::profile::scope("facts.env_shell");
                facts.merge(extract_env_shell_facts(&env_files, &shell_files, &self.root, &mut self.cache));
            }
        }

        if !facts.routes.is_empty() {
            let mut seen = HashSet::new();
            facts.routes.retain(|r| seen.insert((r.method.clone(), r.path.clone(), r.file.clone(), r.line, r.service.clone(), r.order)));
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
        enrich_py001_diagnostics(discovered, &self.root, &mut self.cache, &mut facts.diagnostics);
        if matches!(mode, "check" | "diff" | "routes" | "trace") {
            let py_fw = adapters_py
                && (FastAPIAdapter.detect(discovered, &mut self.cache)
                    || FlaskAdapter.detect(discovered, &mut self.cache));
            for diag in silent_miss_route_diagnostics(discovered, &self.root, &mut self.cache, &facts, py_fw) {
                if !facts.diagnostics.contains(&diag) {
                    facts.diagnostics.push(diag);
                }
            }
        }
        facts
    }

    pub fn outline(&mut self, filepath: &str) -> Value {
        self.outline_with_detail(filepath, "structure", DEFAULT_OUTPUT_LIMIT)
    }

    pub fn outline_with_detail(&mut self, filepath: &str, detail: &str, limit: usize) -> Value {
        self.outline_views(filepath, &[(detail, false)], limit, None).pop().unwrap()
    }

    pub(crate) fn outline_views(
        &mut self, filepath: &str, views: &[(&str, bool)], limit: usize, scope: Option<&DiffScope>,
    ) -> Vec<Value> {
        let _p = crate::profile::scope("engine.outline");
        let hook_patterns = views.iter().any(|&(_, compact)| compact).then(OnceCell::new);
        if let Some(scope) = scope {
            return self.outline_changes(filepath, scope, views, limit, hook_patterns.as_ref());
        }
        self.outline_impl(filepath, views, limit, hook_patterns.as_ref())
    }

    fn outline_changes(
        &mut self, filepath: &str, scope: &DiffScope, views: &[(&str, bool)], limit: usize,
        hook_patterns: Option<&OnceCell<ApiRequestPatterns>>,
    ) -> Vec<Value> {
        let target = self.root.join(filepath);
        let target = target.canonicalize().unwrap_or_else(|_| {
            let mut normalized = PathBuf::new();
            for part in target.components() {
                if part == Component::ParentDir {
                    normalized.pop();
                } else if part != Component::CurDir {
                    normalized.push(part);
                }
            }
            normalized
        });
        if !target.starts_with(&self.root) {
            return vec![json!({"file": target, "error": "outside project root", "items": []}); views.len()];
        }
        let scope = scope.narrow(&self.root, &target);
        let changed: BTreeSet<_> = scope.entries.iter().map(|entry| entry.file.as_str()).collect();
        if changed.is_empty() && !target.exists() {
            return vec![json!({"file": rel_path(&target.to_string_lossy(), &self.root), "error": "not found", "items": []}); views.len()];
        }
        self.cache.clear();
        let mut discovered = None;
        let mut web_hooks = HashMap::new();
        let mut project_routes = HashMap::new();
        let mut related = BTreeSet::new();
        if !changed.is_empty() {
            let files = self.discover();
            let facts = self.collect_facts(&files, "check", None);
            project_routes = outline_routes_by_file(&facts.routes);
            if hook_patterns.is_some() {
                web_hooks = outline_web_hook_rows(&facts);
            }
            related = outline_counterparts(self, &scope, &files, &facts);
            discovered = Some(files);
        }
        let shown = if limit == 0 { related.len() } else { related.len().min(limit) };
        let mut outlined = vec![Vec::new(); views.len()];
        for file in changed.iter().copied().chain(related.iter().take(shown).map(String::as_str)) {
            let path = self.root.join(file);
            let extensions = [JS_TS_EXTS, HTML_EXTS, JSP_EXTS, JVM_EXTS, ROBOT_EXTS,
                              &[".py", ".go", ".rs", ".sql", ".css", ".vue"]];
            let entries = if !path.is_symlink() && path.is_file() && crate::discovery::canonical_within_root(&path, &self.root).is_some()
                && extensions.into_iter().any(|exts| has_ext(file, exts))
                && !is_robot_artifact(&path)
                && (self.config.max_file_bytes == 0
                    || path.metadata().is_ok_and(|meta| meta.len() <= self.config.max_file_bytes))
            {
                let routes = project_routes.get(file).map_or(&[][..], Vec::as_slice);
                self.outline_file(&path, views, discovered.as_ref(), hook_patterns, &web_hooks, routes)
            } else {
                let mut entry = json!({"file": file, "items": [], "total_lines": 0});
                if !path.exists() {
                    entry["deleted"] = json!(true);
                }
                vec![entry; views.len()]
            };
            for (files, entry) in outlined.iter_mut().zip(entries) {
                files.push(entry);
            }
        }
        let directory = if target == self.root { ".".into() } else { rel_path(&target.to_string_lossy(), &self.root) };
        views.iter().zip(outlined).map(|(&(detail, _), files)| {
            let mut result = json!({
                "directory": directory, "detail": detail, "files_scanned": files.len(),
                "total_files": changed.len() + related.len(), "files": files,
            });
            if related.len() > shown {
                result["truncated"] = json!(related.len() - shown);
            }
            result
        }).collect()
    }

    fn outline_impl(
        &mut self, filepath: &str, views: &[(&str, bool)], limit: usize,
        hook_patterns: Option<&OnceCell<ApiRequestPatterns>>,
    ) -> Vec<Value> {
        self.cache.clear();
        let abs = if Path::new(filepath).is_absolute() { PathBuf::from(filepath) } else { self.root.join(filepath) };
        if abs.is_file() {
            if is_robot_artifact(&abs) {
                return vec![json!({
                    "file": rel_path(&abs.to_string_lossy(), &self.root),
                    "total_lines": 0,
                    "items": [],
                    "skipped": "generated_robot_output",
                }); views.len()];
            }
            let paths = [abs.to_string_lossy().into_owned()];
            let web_hooks = if hook_patterns.is_some() {
                self.outline_web_hooks(&paths, None)
            } else {
                HashMap::new()
            };
            let project_routes = self.outline_project_routes(&paths, None);
            let rel = rel_path(&paths[0], &self.root);
            let routes = project_routes.get(&rel).map_or(&[][..], Vec::as_slice);
            return self.outline_file(&abs, views, None, hook_patterns, &web_hooks, routes);
        }
        if abs.is_dir() {
            let abs_dir = abs.canonicalize().unwrap_or(abs);
            let discovered = self.discover();
            let mut seen = HashSet::new();
            let mut candidates = Vec::new();
            let app_iter = discovered
                .py_files
                .iter()
                .chain(discovered.js_non_vendor_files.iter())
                .chain(discovered.ts_files.iter())
                .chain(discovered.go_files.iter())
                .chain(discovered.rust_files.iter())
                .chain(discovered.java_files.iter())
                .chain(discovered.html_files.iter())
                .chain(discovered.jsp_files.iter())
                .chain(discovered.robot_files.iter())
                .chain(discovered.other_files.iter().filter(|fp| fp.ends_with(".sql")));
            for fp in app_iter {
                if seen.insert(fp.clone()) {
                    let p = Path::new(fp);
                    let resolved = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
                    if resolved.starts_with(&abs_dir) {
                        candidates.push(fp.clone());
                    }
                }
            }
            if candidates.is_empty() {
                for fp in discovered
                    .py_test_files
                    .iter()
                    .chain(discovered.ts_test_files.iter())
                    .chain(discovered.java_test_files.iter())
                    .chain(discovered.go_test_files.iter())
                    .chain(discovered.rust_test_files.iter())
                {
                    if seen.insert(fp.clone()) {
                        let p = Path::new(fp);
                        let resolved = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
                        if resolved.starts_with(&abs_dir) {
                            candidates.push(fp.clone());
                        }
                    }
                }
            }
            candidates.sort_by_key(|fp| rel_path(fp, &self.root));
            let web_hooks = if hook_patterns.is_some() {
                self.outline_web_hooks(&candidates, Some(&discovered))
            } else {
                HashMap::new()
            };
            let files_scanned = candidates.len();
            let project_routes = self.outline_project_routes(&candidates, Some(&discovered));
            let mut outlined = vec![Vec::new(); views.len()];
            for fp in &candidates {
                let rel = rel_path(fp, &self.root);
                let routes = project_routes.get(&rel).map_or(&[][..], Vec::as_slice);
                let entries = self.outline_file(Path::new(fp), views, Some(&discovered), hook_patterns, &web_hooks, routes);
                for (files, entry) in outlined.iter_mut().zip(entries) {
                    if ["items", "hooks"].iter().any(|key| entry[*key].as_array().is_some_and(|a| !a.is_empty())) {
                        files.push(entry);
                    }
                }
            }
            let rel_dir = if abs_dir == self.root {
                ".".to_string()
            } else {
                rel_path(&abs_dir.to_string_lossy(), &self.root)
            };
            return views.iter().zip(outlined).map(|(&(detail, _), mut files)| {
                let total_files = files.len();
                if limit > 0 {
                    files.truncate(limit);
                }
                let shown = files.len();
                let mut result = json!({
                    "directory": rel_dir, "detail": detail, "files_scanned": files_scanned,
                    "total_files": total_files, "files": files,
                });
                if shown < total_files {
                    result["truncated"] = json!(total_files - shown);
                }
                result
            }).collect();
        }
        vec![json!({"file": filepath, "error": "not found", "items": []}); views.len()]
    }

    fn outline_web_hooks(
        &mut self, paths: &[String], discovered: Option<&DiscoveredFiles>,
    ) -> HashMap<String, BTreeSet<String>> {
        let mut facts = LayerFacts::default();
        if paths.iter().any(|path| path.ends_with(".go")) {
            let owned;
            let files = match discovered {
                Some(files) => files,
                None => {
                    owned = self.discover();
                    &owned
                }
            };
            facts = GoWebAdapter.extract_facts(files, &self.root, &mut self.cache, &self.config);
        }
        let templates: Vec<_> = paths.iter().filter(|path| path.ends_with(".templ")).cloned().collect();
        if !templates.is_empty() {
            facts.merge(extract_html_facts(&templates, &self.root, &mut self.cache, &self.config, "find"));
        }
        outline_web_hook_rows(&facts)
    }

    fn outline_project_routes(
        &mut self, paths: &[String], discovered: Option<&DiscoveredFiles>,
    ) -> HashMap<String, Vec<RouteDef>> {
        let fastapi = paths.iter().any(|path| path.ends_with(".py") && self.cache.read_text(path).contains("APIRouter"));
        let flask = paths.iter().any(|path| {
            if !path.ends_with(".py") {
                return false;
            }
            let txt = self.cache.read_text(path);
            txt.contains('@')
                && (!txt.contains("APIRouter") || txt.contains("Blueprint") || txt.contains("Flask"))
                && [".route", ".get", ".post", ".put", ".delete", ".patch"]
                    .iter()
                    .any(|verb| txt.contains(verb))
        });
        let node = paths.iter().any(|path| has_ext(path, JS_TS_EXTS));
        let trpc = paths.iter().any(|path| {
            if !has_ext(path, JS_TS_EXTS) {
                return false;
            }
            let txt = self.cache.read_text(path);
            txt.contains("router(")
                || txt.contains("router<")
                || txt.contains("createTRPCRouter(")
                || txt.contains("createTRPCRouter<")
                || txt.contains("TRPCRouterRecord")
                || txt.contains("Procedure")
        });
        let mcp = paths.iter().any(|path| {
            if !(path.ends_with(".py") || has_ext(path, JS_TS_EXTS)) {
                return false;
            }
            let txt = self.cache.read_text(path);
            (txt.contains("FastMCP")
                || txt.contains("fastmcp")
                || txt.contains("McpServer")
                || txt.contains("from mcp")
                || txt.contains("import mcp")
                || txt.contains("@modelcontextprotocol/"))
                && [".tool", ".registerTool", ".addTool", ".resource", ".registerResource", ".addResource"]
                    .iter()
                    .any(|kw| txt.contains(kw))
        });
        let sveltekit = paths.iter().any(|path| {
            let name = path.rsplit('/').next().unwrap_or(path);
            name.starts_with("+server.")
        });
        if !fastapi && !flask && !node && !trpc && !mcp && !sveltekit {
            return HashMap::new();
        }
        let owned;
        let files = match discovered {
            Some(files) => files,
            None => {
                owned = self.discover();
                &owned
            }
        };
        let mut routes = Vec::new();
        if fastapi {
            routes.extend(FastAPIAdapter.extract_facts(files, &self.root, &mut self.cache, &self.config).routes);
        }
        if flask {
            routes.extend(FlaskAdapter.extract_facts(files, &self.root, &mut self.cache, &self.config).routes);
        }
        if node {
            routes.extend(NodeWebAdapter.extract_facts(files, &self.root, &mut self.cache, &self.config).routes);
        }
        if trpc {
            routes.extend(TrpcAdapter.extract_facts(files, &self.root, &mut self.cache, &self.config).routes);
        }
        if mcp {
            routes.extend(McpAdapter.extract_facts(files, &self.root, &mut self.cache, &self.config).routes);
        }
        if sveltekit {
            routes.extend(SvelteKitAdapter.extract_facts(files, &self.root, &mut self.cache, &self.config).routes);
        }
        outline_routes_by_file(&routes)
    }

    fn outline_file(
        &mut self, abs: &Path, views: &[(&str, bool)], discovered: Option<&DiscoveredFiles>,
        hook_patterns: Option<&OnceCell<ApiRequestPatterns>>, web_hooks: &HashMap<String, BTreeSet<String>>, routes: &[RouteDef],
    ) -> Vec<Value> {
        let abs_s = abs.to_string_lossy().to_string();
        let rel = rel_path(&abs_s, &self.root);
        let lines = self.cache.shared_lines(&abs_s);
        let is_python = rel.ends_with(".py");
        let is_css = rel.ends_with(".css");
        let is_html = has_ext(&rel, HTML_EXTS) || has_ext(&rel, JSP_EXTS);
        let is_robot = has_ext(&rel, ROBOT_EXTS);
        let mut parser_fallback = false;
        let mut route_literals = crate::parsers::js_source::LiteralPositions::new();
        let vue_lines = rel.ends_with(".vue").then(|| vue_script_lines(self.cache.text_ref(&abs_s)));
        let items_by_view = if is_css || is_html || is_robot {
            let details: Vec<_> = views.iter().map(|&(detail, _)| detail).collect();
            if is_css {
                outline_css_views(&lines, &details)
            } else if is_robot {
                details.iter().map(|&detail| outline_robot(&lines, detail)).collect()
            } else {
                outline_html_views(&lines, rel.ends_with(".templ"), &details)
            }
        } else {
            let items = if is_python {
                let compact_requested = hook_patterns.is_some();
                outline_python_items(&abs_s, &mut self.cache, views[0].0, compact_requested, compact_requested, routes)
            } else if let Some(lines) = &vue_lines {
                outline_ts_react(lines, "")
            } else if has_ext(&rel, TS_EXTS) {
                let rpath = nextjs_route_path(&rel, &self.config.api_prefixes).unwrap_or_default();
                let mut items = outline_ts_react(&lines, &rpath);
                if rpath.is_empty() {
                    let src = self.cache.read_text(&abs_s);
                    if !routes.is_empty() || maybe_imports_framework(&src) || maybe_raw_http_server(&src) {
                        let js = self.cache.shared_js(&abs_s);
                        items.extend(outline_node_routes_with_literals(&rel, &src, &js, &mut route_literals, routes));
                        items.sort_by_key(|i| i.start_line);
                    }
                }
                items
            } else if has_ext(&rel, JVM_EXTS) {
                let imports = if rel.ends_with(".kt") && lines.iter().any(|l| l.contains("Mapping")) && lines.iter().any(|l| l.trim_start().starts_with("import ")) {
                    let owned_disc;
                    let disc = match discovered {
                        Some(d) => d,
                        None => {
                            owned_disc = self.discover();
                            &owned_disc
                        }
                    };
                    let constants = index_kotlin_string_constants(&disc.java_files, &mut self.cache);
                    Some(kotlin_mapping_imports(&lines, &constants))
                } else {
                    None
                };
                outline_java(&lines, imports.as_ref())
            } else if rel.ends_with(".go") {
                let go = self.cache.shared_go(&abs_s);
                outline_go_source(&go)
            } else if rel.ends_with(".rs") {
                let rs = self.cache.shared_rust(&abs_s);
                outline_rust_source(&rs)
            } else if rel.ends_with(".robot") || rel.ends_with(".resource") {
                outline_robot(&lines, views[0].0)
            } else if rel.ends_with(".sql") {
                outline_sql(&lines)
            } else {
                let rpath = nextjs_route_path(&rel, &self.config.api_prefixes).unwrap_or_default();
                if !rpath.is_empty() {
                    outline_ts_react(&lines, &rpath)
                } else {
                    let mut items = outline_js(&lines);
                    let src = self.cache.read_text(&abs_s);
                    if !routes.is_empty() || maybe_imports_framework(&src) || maybe_raw_http_server(&src) {
                        let js = self.cache.shared_js(&abs_s);
                        items.extend(outline_node_routes_with_literals(&rel, &src, &js, &mut route_literals, routes));
                        items.sort_by_key(|i| i.start_line);
                    }
                    parser_fallback = rpath.is_empty() && !has_ext(&rel, JS_EXTS);
                    items
                }
            };
            std::iter::repeat_n(items, views.len()).collect()
        };
        views.iter().zip(items_by_view).map(|(&(detail, compact), mut items)| {
            if !is_css && !is_robot {
                items = apply_outline_detail(items, &lines, detail, is_python, compact);
                if is_python && detail == "structure" && hook_patterns.is_some() {
                    for item in &mut items {
                        item.signature.clear();
                        item.emits.clear();
                    }
                }
            }
            let mut out = json!({
                "file": rel,
                "total_lines": lines.len(),
                "items": items.iter().map(|i| i.to_value()).collect::<Vec<_>>(),
            });
            if parser_fallback {
                out["parser_fallback"] = json!("javascript");
            }
            if compact && (vue_lines.is_some() || has_ext(&rel, JS_TS_EXTS)) {
                let patterns = hook_patterns.unwrap().get_or_init(|| ApiRequestPatterns::for_outline(&self.config.api_prefixes));
                out["hooks"] = json!(outline_js_hooks(
                    vue_lines.as_deref().unwrap_or(&lines), &rel, &abs_s, &mut self.cache,
                    patterns, &route_literals,
                ));
            }
            if compact && let Some(rows) = web_hooks.get(&rel) {
                out["hooks"] = json!(rows);
            }
            out
        }).collect()
    }

    pub fn extract_sql(&mut self, filter: Option<&str>, limit: usize, case_sensitive: bool) -> Value {
        let _p = crate::profile::scope("engine.extract_sql");
        self.cache.clear();
        let discovered = self.discover();
        let mut snippets: Vec<SqlSnippet> = Vec::new();

        for fp in &discovered.other_files {
            if fp.ends_with(".sql") {
                let rel = rel_path(fp, &self.root);
                let lines = self.cache.shared_lines(fp);
                snippets.extend(extract_sql_from_sql_file(&rel, &lines));
            }
        }
        let go_sql_files: Vec<String> = discovered
            .go_files
            .iter()
            .filter(|fp| has_sql_signal(self.cache.text_ref(fp)))
            .cloned()
            .collect();
        self.cache.prepare_go(&go_sql_files);
        for fp in &go_sql_files {
            let rel = rel_path(fp, &self.root);
            let go = self.cache.shared_go(fp);
            snippets.extend(extract_sql_from_go(&rel, &go));
        }
        let rust_sql_files: Vec<String> = discovered
            .rust_files
            .iter()
            .filter(|fp| has_sql_signal(self.cache.text_ref(fp)))
            .cloned()
            .collect();
        self.cache.prepare_rust(&rust_sql_files);
        for fp in &rust_sql_files {
            let rel = rel_path(fp, &self.root);
            let rs = self.cache.shared_rust(fp);
            snippets.extend(extract_sql_from_rust(&rel, &rs));
        }
        let ts_sql_files: Vec<String> = discovered
            .ts_files
            .iter()
            .filter(|fp| has_sql_signal(self.cache.text_ref(fp)))
            .cloned()
            .collect();
        self.cache.prepare_js(&ts_sql_files);
        for fp in &ts_sql_files {
            let rel = rel_path(fp, &self.root);
            let js = self.cache.shared_js(fp);
            snippets.extend(extract_sql_from_js(&rel, "ts", &js));
        }
        let js_sql_files: Vec<String> = discovered
            .js_non_vendor_files
            .iter()
            .filter(|fp| has_sql_signal(self.cache.text_ref(fp)))
            .cloned()
            .collect();
        self.cache.prepare_js(&js_sql_files);
        for fp in &js_sql_files {
            let rel = rel_path(fp, &self.root);
            let js = self.cache.shared_js(fp);
            snippets.extend(extract_sql_from_js(&rel, "js", &js));
        }
        let py_sql_files: Vec<String> = discovered
            .py_files
            .iter()
            .filter(|fp| has_sql_signal(self.cache.text_ref(fp)))
            .cloned()
            .collect();
        self.cache.prepare_py_ast(&py_sql_files);
        for fp in &py_sql_files {
            if let Some(module) = self.cache.parse_ast(fp) {
                let rel = rel_path(fp, &self.root);
                snippets.extend(extract_sql_from_python(&rel, &module));
            }
        }
        for fp in &discovered.java_files {
            if !has_sql_signal(self.cache.text_ref(fp)) {
                continue;
            }
            let rel = rel_path(fp, &self.root);
            let lang = if fp.ends_with(".kt") { "kotlin" } else { "java" };
            snippets.extend(extract_sql_from_jvm(&rel, lang, self.cache.text_ref(fp)));
        }

        let needle = filter.filter(|f| !f.is_empty()).map(|f| {
            if case_sensitive { f.to_string() } else { f.to_lowercase() }
        });
        if let Some(ref q) = needle {
            snippets.retain(|s| {
                let matches = |field: &str| {
                    if case_sensitive {
                        field.contains(q.as_str())
                    } else {
                        field.to_lowercase().contains(q.as_str())
                    }
                };
                matches(&s.sql) || matches(&s.file) || matches(&s.kind) || matches(&s.lang)
            });
        }

        snippets.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then(a.line.cmp(&b.line))
                .then(a.end_line.cmp(&b.end_line))
        });

        let total = snippets.len();
        let dynamic_sql = snippets.iter().filter(|s| s.dynamic).count();
        let mut by_lang: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        let mut by_kind: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for s in &snippets {
            *by_lang.entry(s.lang.clone()).or_insert(0) += 1;
            *by_kind.entry(s.kind.clone()).or_insert(0) += 1;
        }

        let truncated = if limit > 0 && snippets.len() > limit {
            let extra = snippets.len() - limit;
            snippets.truncate(limit);
            extra
        } else {
            0
        };

        let mut out = json!({
            "total": total,
            "by_lang": by_lang,
            "by_kind": by_kind,
            "items": snippets.iter().map(SqlSnippet::to_value).collect::<Vec<_>>(),
        });
        if let Some(f) = filter.filter(|f| !f.is_empty()) {
            out["filter"] = json!(f);
        }
        if truncated > 0 {
            out["truncated"] = json!(truncated);
        }
        let scan_cov = build_scan_coverage(
            discovered.all_files.len(),
            discovered.skipped_oversized.len(),
            self.cache.diagnostics.len(),
            0,
            0,
            0,
            dynamic_sql,
            "",
        );
        if scan_cov["status"] != "complete" {
            out["scan_coverage"] = scan_cov;
        }
        out
    }

    pub fn check(&mut self, min_confidence: &str, hotspots: bool) -> Value {
        self.check_with_scan_count(min_confidence, hotspots).0
    }

    pub(crate) fn check_with_scan_count(&mut self, min_confidence: &str, hotspots: bool) -> (Value, usize) {
        self.check_impl(min_confidence, hotspots, None)
    }

    pub(crate) fn check_impl(
        &mut self, min_confidence: &str, hotspots: bool, scope: Option<&DiffScope>,
    ) -> (Value, usize) {
        let _p = crate::profile::scope("engine.check");
        self.cache.clear();
        let nested = find_nested_git_repos(&self.root);
        if !nested.is_empty() {
            return (json!({
                "coverage": {"route_paths": 0, "checked_requests": 0, "matched_paths": 0, "unresolved_origins": 0},
                "unresolved_routes": [], "duplicate_routes": [], "unmapped_fetches": [], "method_mismatches": [],
                "cross_port_fetches": [], "unresolved_api_origins": [], "unresolved_api_wrappers": [],
                "proxied_fetches": [], "external_api_requests": [], "missing_onclick_handlers": {},
                "missing_dom_ids": {}, "unused_window_handlers": {}, "unknown_setting_reads": [],
                "unused_settings": [], "unused_env_example": [], "undeclared_env_reads": [],
                "suspected_setting_typos": {}, "duplicate_helpers": {}, "nested_git_repos": nested,
                "skipped": "nested_git_repos", "diagnostics": [],
                "scan_coverage": build_scan_coverage(0, 0, 0, 0, 0, 0, 0, "nested_git_repos")
            }), 0);
        }
        let discovered = self.discover();
        let files_scanned = discovered.all_files.len();
        let facts = self.collect_facts(&discovered, "check", None);
        let wiring = {
            let _p = crate::profile::scope("check.wiring");
            check_wiring(&facts, &self.config, min_confidence)
        };
        let cfg_env = {
            let _p = crate::profile::scope("check.config_env");
            check_config_and_env(&facts, &discovered, &mut self.cache, &self.config)
        };
        let unresolved_routes = wiring.get("unresolved_routes").and_then(|v| v.as_array()).map_or(0, Vec::len);
        let unresolved_origins = wiring.get("unresolved_api_origins").and_then(|v| v.as_array()).map_or(0, Vec::len);
        let unresolved_wrappers = wiring.get("unresolved_api_wrappers").and_then(|v| v.as_array()).map_or(0, Vec::len);
        let mut out = wiring;
        if let (Some(dst), Some(src)) = (out.as_object_mut(), cfg_env.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
            dst.insert("nested_git_repos".into(), json!(nested));
            dst.insert("diagnostics".into(), json!(facts.diagnostics.iter().map(|d| d.to_value()).collect::<Vec<_>>()));
        }
        if hotspots {
            let counts = git_change_counts(&self.root, 90);
            let mut items: Vec<_> = counts.into_iter().collect();
            items.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            items.truncate(20);
            out["hotspots"] = json!(items.into_iter().map(|(file, commits)| json!({"file": file, "commits": commits})).collect::<Vec<_>>());
        }
        let scan_cov = build_scan_coverage(
            files_scanned,
            discovered.skipped_oversized.len(),
            facts.diagnostics.len(),
            unresolved_routes,
            unresolved_origins,
            unresolved_wrappers,
            0,
            "",
        );
        if scan_cov["status"] != "complete" {
            out["scan_coverage"] = scan_cov;
        }
        if let Some(scope) = scope {
            let _p = crate::profile::scope("check.scope");
            scope_check(self, scope, &discovered, &facts, &mut out);
        }
        (out, files_scanned)
    }

    pub fn diff(&mut self, git_ref: &str, min_confidence: &str, limit: usize) -> Value {
        let _p = crate::profile::scope("engine.diff");
        let (target_ref, changed_files) = {
            let _p = crate::profile::scope("diff.git_diff");
            match git_diff_files(&self.root, git_ref) {
                GitDiffOutcome::Ok { git_ref, files } => (git_ref, files),
                GitDiffOutcome::Err { git_ref, error, reason } => {
                    return json!({
                        "ref": git_ref,
                        "error": error,
                        "scan_coverage": build_scan_coverage(0, 0, 0, 0, 0, 0, 0, &reason),
                    });
                }
            }
        };

        let mut changed_set: HashSet<String> = HashSet::new();
        for entry in &changed_files {
            changed_set.insert(entry.file.clone());
            if let Some(old) = &entry.old_file {
                changed_set.insert(old.clone());
            }
        }

        self.cache.clear();
        let discovered = self.discover();
        let facts = self.collect_facts(&discovered, "diff", None);
        let wiring = {
            let _p = crate::profile::scope("diff.wiring");
            check_wiring(&facts, &self.config, min_confidence)
        };
        let graph = {
            let _p = crate::profile::scope("diff.call_graph");
            build_call_graph(&facts, &discovered, &self.root, &mut self.cache)
        };

        // 1. Routes defined in changed files
        let mut routes_in_changed_defs: Vec<&RouteDef> = facts
            .routes
            .iter()
            .filter(|r| changed_set.contains(&r.file))
            .collect();
        routes_in_changed_defs.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then(a.line.cmp(&b.line))
                .then(a.method.cmp(&b.method))
                .then(a.path.cmp(&b.path))
        });

        let mut routes_in_changed = Vec::new();
        let mut changed_routes_by_key: HashMap<String, Vec<&RouteDef>> = HashMap::new();
        for r in &routes_in_changed_defs {
            let mut item = json!({
                "method": r.method,
                "path": r.path,
                "file": r.file,
                "line": r.line,
            });
            if !r.handler.is_empty() {
                item["handler"] = json!(r.handler);
            }
            routes_in_changed.push(item);
            if !r.mount_unresolved {
                let key = route_match_key(&r.path, &r.norm);
                changed_routes_by_key.entry(key).or_default().push(r);
            }
        }

        // 2. Callers impacted by changed routes
        let changed_route_key_matcher = (!changed_routes_by_key.is_empty()).then(|| {
            let keys: HashMap<String, HashSet<String>> = changed_routes_by_key
                .keys()
                .map(|k| (k.clone(), HashSet::from([k.clone()])))
                .collect();
            RouteMatcher::new(keys)
        });
        let mut impacted_callers: Vec<Value> = Vec::new();
        let mut api_dependents_by_changed_file: HashMap<String, BTreeSet<String>> = HashMap::new();
        if let Some(matcher) = &changed_route_key_matcher {
            for call in &facts.api_calls {
                if call.norm.is_empty() || call.via == "path_ref" {
                    continue;
                }
                let Some(matched_keys) = matcher.match_path(&call.norm) else {
                    continue;
                };
                if matched_keys.is_empty() {
                    continue;
                }
                let call_method = call.method.as_deref().unwrap_or("").to_ascii_uppercase();
                let mut matching_routes: Vec<&RouteDef> = Vec::new();
                for key in &matched_keys {
                    if let Some(routes) = changed_routes_by_key.get(key) {
                        for r in routes {
                            let r_methods = route_methods_set(&r.method);
                            if call_method.is_empty() || r_methods.contains("ANY") || r_methods.contains(&call_method) {
                                matching_routes.push(r);
                            }
                        }
                    }
                }
                if matching_routes.is_empty() {
                    continue;
                }
                let in_changed = changed_set.contains(&call.file);
                let mut entry = json!({
                    "method": call.method.as_deref().unwrap_or(""),
                    "path": call.norm,
                    "raw": call.raw,
                    "file": call.file,
                    "line": call.line,
                    "in_changed_file": in_changed,
                });
                if !call.enclosing_fn.is_empty() {
                    entry["fn"] = json!(call.enclosing_fn);
                }
                impacted_callers.push(entry);
                if !in_changed {
                    for r in matching_routes {
                        api_dependents_by_changed_file
                            .entry(r.file.clone())
                            .or_default()
                            .insert(call.file.clone());
                    }
                }
            }
        }
        impacted_callers.sort_by(|a, b| {
            let a_in = a["in_changed_file"].as_bool().unwrap_or(false) as u8;
            let b_in = b["in_changed_file"].as_bool().unwrap_or(false) as u8;
            a_in.cmp(&b_in)
                .then(a["file"].as_str().cmp(&b["file"].as_str()))
                .then(a["line"].as_u64().cmp(&b["line"].as_u64()))
                .then(a["path"].as_str().cmp(&b["path"].as_str()))
        });

        // 3. API calls made inside changed files
        let mut all_routes_by_key: HashMap<String, Vec<&RouteDef>> = HashMap::new();
        let mut all_route_keys: HashMap<String, HashSet<String>> = HashMap::new();
        for r in &facts.routes {
            if !r.mount_unresolved {
                let key = route_match_key(&r.path, &r.norm);
                all_routes_by_key.entry(key.clone()).or_default().push(r);
                all_route_keys.insert(key.clone(), HashSet::from([key]));
            }
        }
        let all_route_matcher = (!all_route_keys.is_empty()).then(|| RouteMatcher::new(all_route_keys));

        let mut own_calls_sorted: Vec<_> = facts
            .api_calls
            .iter()
            .filter(|c| changed_set.contains(&c.file) && c.via != "path_ref" && (!c.norm.is_empty() || !c.unresolved_arguments.is_empty()))
            .collect();
        own_calls_sorted.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then(a.line.cmp(&b.line))
                .then(a.norm.cmp(&b.norm))
                .then(a.wrapper.cmp(&b.wrapper))
        });

        let mut calls_in_changed: Vec<Value> = Vec::new();
        for call in own_calls_sorted {
            let mut targets = Vec::new();
            let status = if !call.unresolved_arguments.is_empty() {
                "unresolved_wrapper"
            } else if call.origin_dynamic {
                "unresolved_origin"
            } else if let Some(matcher) = &all_route_matcher {
                let mut matched_keys: Vec<String> = matcher.match_path(&call.norm).unwrap_or_default().into_iter().collect();
                matched_keys.sort();
                let call_method = call.method.as_deref().unwrap_or("").to_ascii_uppercase();
                'outer: for key in matched_keys {
                    if let Some(routes) = all_routes_by_key.get(&key) {
                        for r in routes {
                            let r_methods = route_methods_set(&r.method);
                            if call_method.is_empty() || r_methods.contains("ANY") || r_methods.contains(&call_method) {
                                let mut t_entry = json!({
                                    "method": r.method,
                                    "path": r.path,
                                    "file": r.file,
                                    "line": r.line,
                                });
                                if !r.handler.is_empty() {
                                    t_entry["handler"] = json!(r.handler);
                                }
                                targets.push(t_entry);
                                if targets.len() >= 5 {
                                    break 'outer;
                                }
                            }
                        }
                    }
                }
                if targets.is_empty() { "unmapped" } else { "matched" }
            } else {
                "unmapped"
            };
            let mut call_entry = json!({
                "method": call.method.as_deref().unwrap_or(""),
                "path": call.norm,
                "raw": call.raw,
                "file": call.file,
                "line": call.line,
                "status": status,
                "targets": targets,
            });
            if !call.wrapper.is_empty() {
                call_entry["wrapper"] = json!(call.wrapper);
            }
            if !call.unresolved_arguments.is_empty() {
                call_entry["unresolved_arguments"] = json!(call.unresolved_arguments);
            }
            calls_in_changed.push(call_entry);
        }

        // 4. Call-graph upstream impact (depth 2) per changed file
        let mut nodes_by_file: HashMap<String, Vec<String>> = HashMap::new();
        for (nid, node) in &graph.nodes {
            if changed_set.contains(&node.file) {
                nodes_by_file.entry(node.file.clone()).or_default().push(nid.clone());
            }
        }
        let mut sorted_changed_rels: Vec<String> = changed_set.iter().cloned().collect();
        sorted_changed_rels.sort();
        let mut call_graph_impact: Vec<(usize, String, Value)> = Vec::new();
        for rel in sorted_changed_rels {
            let mut ext_deps: BTreeSet<String> = api_dependents_by_changed_file.remove(&rel).unwrap_or_default();
            let mut callers: Vec<(usize, String, usize, String, Value)> = Vec::new();
            let mut seen_callers: HashSet<(String, String, usize, String, usize)> = HashSet::new();
            let seed_ids = nodes_by_file.get(&rel).cloned().unwrap_or_default();
            let mut visited: HashSet<String> = seed_ids.iter().cloned().collect();
            let mut queue: VecDeque<(String, usize)> = seed_ids.into_iter().map(|id| (id, 0)).collect();
            while let Some((cur_id, depth)) = queue.pop_front() {
                if depth >= 2 {
                    continue;
                }
                let target_label = graph.nodes.get(&cur_id).map(|n| n.label.clone()).unwrap_or_else(|| cur_id.clone());
                if let Some(edges) = graph.incoming.get(&cur_id) {
                    for edge in edges {
                        let Some(src_node) = graph.nodes.get(&edge.source) else {
                            continue;
                        };
                        let next_depth = depth + 1;
                        if !src_node.file.is_empty() && !changed_set.contains(&src_node.file) {
                            ext_deps.insert(src_node.file.clone());
                            let line = if edge.line > 0 { edge.line } else { src_node.line };
                            let sig = (src_node.label.clone(), src_node.file.clone(), line, edge.kind.clone(), next_depth);
                            if seen_callers.insert(sig) {
                                callers.push((
                                    next_depth,
                                    src_node.file.clone(),
                                    line,
                                    src_node.label.clone(),
                                    json!({
                                        "caller": src_node.label,
                                        "file": src_node.file,
                                        "line": line,
                                        "edge": edge.kind,
                                        "target": target_label,
                                        "depth": next_depth,
                                    }),
                                ));
                            }
                        }
                        if visited.insert(edge.source.clone()) {
                            queue.push_back((edge.source.clone(), next_depth));
                        }
                    }
                }
            }
            if !ext_deps.is_empty() || !callers.is_empty() {
                callers.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)).then(a.3.cmp(&b.3)));
                let ext_list: Vec<String> = ext_deps.into_iter().collect();
                let ext_len = ext_list.len();
                let caller_vals: Vec<Value> = callers.into_iter().map(|c| c.4).collect();
                call_graph_impact.push((
                    ext_len,
                    rel.clone(),
                    json!({
                        "file": rel,
                        "external_dependents": ext_list,
                        "hub": ext_len >= 3,
                        "callers": caller_vals,
                    }),
                ));
            }
        }
        call_graph_impact.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let call_graph_vals: Vec<Value> = call_graph_impact.into_iter().map(|x| x.2).collect();

        // 5. SQL snippets in changed files that still exist on disk
        let mut sql_items: Vec<SqlSnippet> = Vec::new();
        {
            let _p = crate::profile::scope("diff.sql");
            for fp in &discovered.other_files {
                let rel = rel_path(fp, &self.root);
                if fp.ends_with(".sql") && changed_set.contains(&rel) && Path::new(fp).is_file() {
                    let lines = self.cache.read_lines(fp);
                    sql_items.extend(extract_sql_from_sql_file(&rel, &lines));
                }
            }
            let changed_go: Vec<String> = discovered
                .go_files
                .iter()
                .filter(|fp| changed_set.contains(&rel_path(fp, &self.root)) && Path::new(fp).is_file())
                .filter(|fp| has_sql_signal(self.cache.text_ref(fp)))
                .cloned()
                .collect();
            if !changed_go.is_empty() {
                self.cache.prepare_go(&changed_go);
                for fp in &changed_go {
                    let rel = rel_path(fp, &self.root);
                    let go = self.cache.shared_go(fp);
                    sql_items.extend(extract_sql_from_go(&rel, &go));
                }
            }
            for fp in &discovered.rust_files {
                let rel = rel_path(fp, &self.root);
                if changed_set.contains(&rel) && Path::new(fp).is_file() && has_sql_signal(self.cache.text_ref(fp)) {
                    let rs = self.cache.shared_rust(fp);
                    sql_items.extend(extract_sql_from_rust(&rel, &rs));
                }
            }
            for fp in &discovered.ts_files {
                let rel = rel_path(fp, &self.root);
                if changed_set.contains(&rel) && Path::new(fp).is_file() && has_sql_signal(self.cache.text_ref(fp)) {
                    let js = self.cache.shared_js(fp);
                    sql_items.extend(extract_sql_from_js(&rel, "ts", &js));
                }
            }
            for fp in &discovered.js_non_vendor_files {
                let rel = rel_path(fp, &self.root);
                if changed_set.contains(&rel) && Path::new(fp).is_file() && has_sql_signal(self.cache.text_ref(fp)) {
                    let js = self.cache.shared_js(fp);
                    sql_items.extend(extract_sql_from_js(&rel, "js", &js));
                }
            }
            for fp in &discovered.py_files {
                let rel = rel_path(fp, &self.root);
                if changed_set.contains(&rel) && Path::new(fp).is_file() && has_sql_signal(self.cache.text_ref(fp))
                    && let Some(module) = self.cache.parse_ast(fp) {
                        sql_items.extend(extract_sql_from_python(&rel, &module));
                    }
            }
            for fp in &discovered.java_files {
                let rel = rel_path(fp, &self.root);
                if changed_set.contains(&rel) && Path::new(fp).is_file() && has_sql_signal(self.cache.text_ref(fp)) {
                    let lang = if fp.ends_with(".kt") { "kotlin" } else { "java" };
                    sql_items.extend(extract_sql_from_jvm(&rel, lang, self.cache.text_ref(fp)));
                }
            }
        }
        sql_items.sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)).then(a.end_line.cmp(&b.end_line)));
        let dynamic_sql_count = sql_items.iter().filter(|s| s.dynamic).count();

        // 6. Scoped wiring errors
        let mut wiring_errors = Map::new();
        let mut error_count = 0usize;
        if let Some(arr) = wiring.get("unmapped_fetches").and_then(|v| v.as_array()).filter(|a| !a.is_empty()) {
            wiring_errors.insert("unmapped_fetches".into(), json!(arr));
            error_count += arr.len();
        }
        if let Some(arr) = wiring.get("method_mismatches").and_then(|v| v.as_array()).filter(|a| !a.is_empty()) {
            wiring_errors.insert("method_mismatches".into(), json!(arr));
            error_count += arr.len();
        }
        if let Some(arr) = wiring.get("cross_port_fetches").and_then(|v| v.as_array()) {
            let filtered: Vec<Value> = arr
                .iter()
                .filter(|f| f.get("file").and_then(|v| v.as_str()).is_some_and(|p| changed_set.contains(p)))
                .cloned()
                .collect();
            if !filtered.is_empty() {
                error_count += filtered.len();
                wiring_errors.insert("cross_port_fetches".into(), json!(filtered));
            }
        }
        for key in ["missing_onclick_handlers", "missing_dom_ids"] {
            if let Some(obj) = wiring.get(key).and_then(|v| v.as_object()) {
                let filtered: Map<String, Value> = obj
                    .iter()
                    .filter(|(_, locs)| {
                        locs.as_array().is_some_and(|arr| {
                            arr.iter().any(|loc| {
                                loc.get("file").and_then(|v| v.as_str()).is_some_and(|p| changed_set.contains(p))
                            })
                        })
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if !filtered.is_empty() {
                    error_count += filtered.len();
                    wiring_errors.insert(key.into(), Value::Object(filtered));
                }
            }
        }

        // 7. Apply limits
        let mut truncated = Map::new();
        if limit > 0 {
            if impacted_callers.len() > limit {
                truncated.insert("impacted_callers".into(), json!(impacted_callers.len() - limit));
                impacted_callers.truncate(limit);
            }
            if calls_in_changed.len() > limit {
                truncated.insert("calls_in_changed".into(), json!(calls_in_changed.len() - limit));
                calls_in_changed.truncate(limit);
            }
            if sql_items.len() > limit {
                truncated.insert("sql_in_changed".into(), json!(sql_items.len() - limit));
                sql_items.truncate(limit);
            }
        }

        let unresolved_routes = wiring.get("unresolved_routes").and_then(|v| v.as_array()).map_or(0, Vec::len);
        let unresolved_origins = wiring.get("unresolved_api_origins").and_then(|v| v.as_array()).map_or(0, Vec::len);
        let unresolved_wrappers = wiring.get("unresolved_api_wrappers").and_then(|v| v.as_array()).map_or(0, Vec::len);
        let scan_cov = build_scan_coverage(
            discovered.all_files.len(),
            discovered.skipped_oversized.len(),
            facts.diagnostics.len(),
            unresolved_routes,
            unresolved_origins,
            unresolved_wrappers,
            dynamic_sql_count,
            "",
        );

        let changed_vals: Vec<Value> = changed_files
            .into_iter()
            .map(|e| {
                let mut obj = json!({"file": e.file, "status": e.status});
                if let Some(old) = e.old_file {
                    obj["old_file"] = json!(old);
                }
                obj
            })
            .collect();

        let mut result = json!({
            "ref": target_ref,
            "changed_files": changed_vals,
            "routes_in_changed": routes_in_changed,
            "impacted_callers": impacted_callers,
            "calls_in_changed": calls_in_changed,
            "call_graph_impact": call_graph_vals,
            "sql_in_changed": sql_items.iter().map(SqlSnippet::to_value).collect::<Vec<_>>(),
            "wiring_errors": wiring_errors,
            "wiring_error_count": error_count,
            "scan_coverage": scan_cov,
        });
        if !truncated.is_empty() {
            result["truncated"] = Value::Object(truncated);
        }
        result
    }

    pub fn pr_summary(&mut self, git_ref: &str, min_confidence: &str, limit: usize) -> Value {
        let mut result = self.diff(git_ref, min_confidence, limit);
        if result.get("error").is_some() {
            return result;
        }
        const MUTATING: &[&str] = &["POST", "PUT", "PATCH", "DELETE"];
        const AUTH_HINTS: &[&str] = &[
            "auth",
            "login_required",
            "permission",
            "jwt",
            "depends(",
            "preauthorize",
            "secured",
            "rolesallowed",
            "middleware",
            "bearer",
            "verify_token",
            "current_user",
            "require_auth",
            "authenticate",
            "guard",
            "csrf",
        ];
        let mut warnings = Vec::new();
        if let Some(routes) = result.get("routes_in_changed").and_then(Value::as_array) {
            for r in routes {
                let method = r.get("method").and_then(Value::as_str).unwrap_or("");
                let is_mutating = method
                    .split(',')
                    .any(|m| MUTATING.contains(&m.trim().to_ascii_uppercase().as_str()));
                if !is_mutating {
                    continue;
                }
                let file = r.get("file").and_then(Value::as_str).unwrap_or("");
                let line = r.get("line").and_then(Value::as_u64).unwrap_or(0) as usize;
                let path = r.get("path").and_then(Value::as_str).unwrap_or("");
                let handler = r.get("handler").and_then(Value::as_str).unwrap_or("");
                let abs = self.root.join(file);
                if !abs.is_file() {
                    continue;
                }
                let lines = self.cache.read_lines(&abs.to_string_lossy());
                let top_end = lines.len().min(40);
                let win_start = line.saturating_sub(16);
                let win_end = (line + 15).min(lines.len());
                let has_auth_hint = lines[..top_end]
                    .iter()
                    .chain(lines[win_start..win_end].iter())
                    .any(|l| {
                        let lower = l.to_ascii_lowercase();
                        AUTH_HINTS.iter().any(|h| lower.contains(h))
                    });
                if !has_auth_hint {
                    let mut entry = json!({
                        "method": method,
                        "path": path,
                        "file": file,
                        "line": line,
                        "reason": "mutating route without detected auth/middleware hint",
                    });
                    if !handler.is_empty() {
                        entry["handler"] = json!(handler);
                    }
                    warnings.push(entry);
                }
            }
        }
        if !warnings.is_empty() {
            result["unprotected_route_warnings"] = json!(warnings);
        }
        result
    }

    pub fn doctor(&mut self) -> Value {
        self.cache.clear();
        let discovered = self.discover();
        let mut detected = Vec::new();
        if FastAPIAdapter.detect(&discovered, &mut self.cache) { detected.push("fastapi"); }
        if FlaskAdapter.detect(&discovered, &mut self.cache) { detected.push("flask"); }
        if DjangoAdapter.detect(&discovered, &mut self.cache) { detected.push("django"); }
        if NextJSAdapter.detect(&discovered, &mut self.cache) { detected.push("nextjs"); }
        if NodeWebAdapter.detect(&discovered, &mut self.cache) { detected.push("node_web"); }
        if ViteAdapter.detect(&discovered, &mut self.cache) { detected.push("vite"); }
        if TanStackStartAdapter.detect(&discovered, &mut self.cache) { detected.push("tanstack"); }
        if SvelteKitAdapter.detect(&discovered, &self.root) { detected.push("sveltekit"); }
        if TrpcAdapter.detect(&discovered, &mut self.cache) { detected.push("trpc"); }
        if McpAdapter.detect(&discovered, &mut self.cache) { detected.push("mcp"); }
        if SpringBootAdapter.detect(&discovered, &mut self.cache) { detected.push("spring"); }
        if GoWebAdapter.detect(&discovered, &mut self.cache) { detected.push("go_web"); }
        if RustWebAdapter.detect(&discovered, &mut self.cache) { detected.push("rust_web"); }
        let (version_hints, version_diags) = check_manifest_versions(&discovered, &self.root, &mut self.cache);
        let mut diagnostics: Vec<Value> = self.cache.diagnostics.iter().map(|d| {
            let mut rel_diag = d.clone();
            if !rel_diag.file.is_empty() && Path::new(&rel_diag.file).is_absolute() {
                rel_diag.file = rel_path(&rel_diag.file, &self.root);
            }
            rel_diag.to_value()
        }).collect();
        for d in version_diags {
            diagnostics.push(d.to_value());
        }
        let diagnostics_count = diagnostics.len();
        json!({
            "version": VERSION,
            "runtime": "rust",
            "root": self.root.to_string_lossy(),
            "config": {
                "source": self.config.source.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| "defaults".into()),
                "output_limit": self.config.output_limit,
                "max_file_bytes": self.config.max_file_bytes,
            },
            "files": {
                "total": discovered.all_files.len(),
                "python": discovered.py_files.len(),
                "py_tests": discovered.py_test_files.len(),
                "js": discovered.js_files.len(),
                "ts": discovered.ts_files.len(),
                "ts_tests": discovered.ts_test_files.len(),
                "go": discovered.go_files.len(),
                "rust": discovered.rust_files.len(),
                "robot": discovered.robot_files.len(),
                "java_kotlin": discovered.java_files.len(),
                "html": discovered.html_files.len(),
                "jsp": discovered.jsp_files.len(),
                "spring_config": discovered.spring_config_files.len(),
                "env": discovered.env_files.len(),
                "shell": discovered.shell_files.len(),
                "docs": discovered.doc_files.len(),
            },
            "skipped_oversized": discovered.skipped_oversized,
            "detected_frameworks": detected,
            "plugins": {"framework_adapters": [], "contract_checkers": []},
            "parse_cache": {
                "enabled": self.cache.parse_cache_path().is_some(),
                "path": self.cache.parse_cache_path().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
                "entries": self.cache.parse_cache_path().filter(|p| p.is_dir()).map(|p| {
                    std::fs::read_dir(p)
                        .ok()
                        .into_iter()
                        .flatten()
                        .flatten()
                        .filter(|e| {
                            let name = e.file_name().to_string_lossy().to_string();
                            (name.starts_with("js-") || name.starts_with("py-") || name.starts_with("rust-")) && name.ends_with(".json")
                        })
                        .count()
                }).unwrap_or(0)
            },
            "version_hints": version_hints,
            "diagnostics": diagnostics,
            "scan_coverage": build_scan_coverage(
                discovered.all_files.len(),
                discovered.skipped_oversized.len(),
                diagnostics_count,
                0,
                0,
                0,
                0,
                "",
            ),
        })
    }

    pub fn check_docs(&mut self, doc_files: Option<&[String]>) -> Value {
        self.cache.clear();
        let discovered = self.discover();
        let facts = self.collect_facts(&discovered, "docs", None);
        run_check_docs(&self.root, &mut self.cache, &discovered, &facts, &self.config, doc_files)
    }

    pub fn trace(&mut self, start: &str, to: &str, max_depth: usize) -> Value {
        self.trace_with_direction(start, to, max_depth, "downstream")
    }

    pub(crate) fn trace_with_direction(&mut self, start: &str, to: &str, max_depth: usize, direction: &str) -> Value {
        let _p = crate::profile::scope("engine.trace");
        self.cache.clear();
        let discovered = self.discover();
        let facts = self.collect_facts(&discovered, "trace", None);
        let graph = {
            let _p = crate::profile::scope("trace.call_graph");
            build_call_graph(&facts, &discovered, &self.root, &mut self.cache)
        };
        let starts = graph.resolve(start);
        let scan_cov = build_scan_coverage(
            discovered.all_files.len(),
            discovered.skipped_oversized.len(),
            facts.diagnostics.len(),
            facts.unresolved_routes.len(),
            0,
            0,
            0,
            "",
        );
        if starts.is_empty() {
            let mut out = json!({"start": start, "error": format!("target not found in call graph: {start}")});
            if !to.is_empty() { out["to"] = json!(to); }
            if scan_cov["status"] != "complete" { out["scan_coverage"] = scan_cov; }
            return out;
        }
        if !to.is_empty() {
            let ends = graph.resolve(to);
            if ends.is_empty() {
                let mut err_out = json!({"start": start, "to": to, "error": format!("target not found in call graph: {to}")});
                if scan_cov["status"] != "complete" { err_out["scan_coverage"] = scan_cov; }
                return err_out;
            }
            let mut best: Option<Vec<Value>> = None;
            for s in &starts {
                for e in &ends {
                    if let Some(cand) = shortest_path(&graph, s, e, max_depth.max(1))
                        && best.as_ref().is_none_or(|b| cand.len() < b.len()) {
                            best = Some(cand);
                        }
                }
            }
            let mut path_out = json!({"start": start, "to": to, "found": best.is_some(), "path": best.unwrap_or_default()});
            if scan_cov["status"] != "complete" { path_out["scan_coverage"] = scan_cov; }
            return path_out;
        }
        let mut result = json!({
            "start": start,
            "direction": direction,
            "max_depth": max_depth,
            "chains": starts.iter().map(|id| walk_chain_in_direction(&graph, id, max_depth, direction == "upstream")).collect::<Vec<_>>(),
        });
        if direction == "both" {
            result["upstream_chains"] = json!(starts.iter()
                .map(|id| walk_chain_in_direction(&graph, id, max_depth, true))
                .collect::<Vec<_>>());
        }
        if scan_cov["status"] != "complete" {
            result["scan_coverage"] = scan_cov;
        }
        result
    }

    pub fn find_many(&mut self, queries: &[String], limit: usize, exact: bool, case_sensitive: bool, kinds: Option<&[String]>) -> Vec<Value> {
        self.find_many_with_paths(queries, limit, exact, case_sensitive, kinds, &[])
    }

    pub fn find_many_with_paths(&mut self, queries: &[String], limit: usize, exact: bool, case_sensitive: bool, kinds: Option<&[String]>, paths: &[String]) -> Vec<Value> {
        let _p = crate::profile::scope("engine.find_many");
        self.cache.clear();
        let has_valid = queries.iter().any(|q| q.trim().len() >= MIN_QUERY_LEN);
        let mut discovered = None;
        let mut facts = None;
        if has_valid {
            let mut disc = self.discover();
            let path_filters = normalize_path_filters(paths, &self.root);
            if !path_filters.is_empty() {
                disc = filter_discovered_by_paths(disc, &self.root, &path_filters);
            }
            let mut needles = HashSet::new();
            let mut has_slash = false;
            static DOTTED_PAT: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
                Regex::new(r"^[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*\.([A-Za-z_]\w*)$").unwrap()
            });
            let dotted_pat = &*DOTTED_PAT;
            for raw in queries {
                let qs = raw.trim();
                if qs.len() < MIN_QUERY_LEN { continue; }
                if qs.contains('/') { has_slash = true; }
                let ql = qs.to_lowercase();
                needles.insert(ql.clone());
                if ql.starts_with('#') && ql.len() > 1 { needles.insert(ql[1..].to_string()); }
                if let Some(caps) = dotted_pat.captures(qs)
                    && caps[1].len() >= MIN_QUERY_LEN { needles.insert(caps[1].to_lowercase()); }
            }
            let routes_only = kinds.is_some_and(|k| k.len() == 1 && k[0] == "route") && queries.iter().all(|q| q.starts_with('/'));
            let f = self.collect_facts(&disc, if routes_only { "routes" } else { "find" }, if has_slash { None } else { Some(&needles) });
            discovered = Some(disc);
            facts = Some(f);
        }
        let scan_cov = match (discovered.as_ref(), facts.as_ref()) {
            (Some(disc), Some(f)) => {
                let cov = build_scan_coverage(
                    disc.all_files.len(),
                    disc.skipped_oversized.len(),
                    f.diagnostics.len(),
                    f.unresolved_routes.len(),
                    0,
                    0,
                    0,
                    "",
                );
                (cov["status"] != "complete").then_some(cov)
            }
            _ => None,
        };
        queries.iter().map(|q| {
            if q.trim().len() < MIN_QUERY_LEN {
                json!({"query": q, "error": format!("query too short (min {MIN_QUERY_LEN} chars): every file would match")})
            } else {
                let mut item = self.find_inner(SymbolQuery { query: q, limit, exact, case_sensitive }, kinds, discovered.as_ref(), facts.as_ref());
                if let Some(ref cov) = scan_cov
                    && item.get("error").is_none() {
                        item["scan_coverage"] = cov.clone();
                    }
                item
            }
        }).collect()
    }

    fn find_inner(&mut self, search: SymbolQuery<'_>, kinds: Option<&[String]>, discovered: Option<&DiscoveredFiles>, facts: Option<&LayerFacts>) -> Value {
        let SymbolQuery { query, limit, exact, case_sensitive } = search;
        let q = query.to_lowercase();
        let needle = if case_sensitive { query.to_string() } else { q.clone() };
        let text_pat = if exact { Some(exact_text_pattern(query, case_sensitive)) } else { None };
        let discovered = discovered.cloned().unwrap_or_else(|| self.discover());
        let owned_facts;
        let facts = if let Some(f) = facts { f } else { owned_facts = self.collect_facts(&discovered, "find", None); &owned_facts };
        let rank_cand = |cand: &str| -> u8 {
            if cand == query { 0 }
            else if cand.to_lowercase() == q { 1 }
            else { 2 }
        };
        let match_name = |cand: &str| {
            if case_sensitive { if exact { cand == query } else { cand.contains(query) } }
            else { let cl = cand.to_lowercase(); if exact { cl == q } else { cl.contains(&q) } }
        };
        let mut path_matches = HashSet::new();
        let mut matched_templates = HashSet::new();
        let mut path_query = None;
        if query.starts_with('/') {
            let pq = normalize_api_path(&needle);
            path_matches.insert(pq.clone());
            if !pq.contains("{}") {
                let mut templates: HashMap<String, HashSet<String>> = HashMap::new();
                for route in &facts.routes {
                    let key = route_match_key(&route.path, &route.norm);
                    let k = if case_sensitive { key } else { key.to_lowercase() };
                    templates.entry(k).or_default().insert(if case_sensitive { route.norm.clone() } else { route.norm.to_lowercase() });
                }
                let methods: HashMap<_, _> = templates.keys().map(|k| (k.clone(), HashSet::from([k.clone()]))).collect();
                matched_templates = match_route_methods(&pq, methods).unwrap_or_default();
                for key in &matched_templates {
                    if let Some(vals) = templates.get(key) {
                        path_matches.extend(vals.iter().cloned());
                    }
                }
            }
            path_query = Some(pq);
        }
        let mut routes = Vec::new();
        for route in &facts.routes {
            let path = if case_sensitive { route.path.clone() } else { route.path.to_lowercase() };
            let norm = if case_sensitive { route.norm.clone() } else { route.norm.to_lowercase() };
            let match_kind = if path == needle { "literal" }
                else if path_query.as_ref().is_some_and(|pq| &norm == pq) { "normalized" }
                else if !matched_templates.is_empty() && matched_templates.contains(&route_match_key(&route.path, &norm)) { "template" }
                else if match_name(&route.path) || match_name(&route.norm) { "text" }
                else { continue };
            let mut v = route.to_value();
            v["match"] = json!(match_kind);
            routes.push(v);
        }
        if query.starts_with('/') && kinds.is_some_and(|k| k.len() == 1 && k[0] == "route") {
            return json!({"query": query, "routes": routes, "truncated": {}});
        }
        let cs_finder = case_sensitive.then(|| memchr::memmem::Finder::new(needle.as_bytes()));
        let ci_ac = (!case_sensitive && needle.is_ascii()).then(|| {
            aho_corasick::AhoCorasick::builder()
                .ascii_case_insensitive(true)
                .build([needle.as_str()])
                .unwrap()
        });
        let text_contains_needle = |text: &str| -> bool {
            if let Some(ref finder) = cs_finder {
                finder.find(text.as_bytes()).is_some()
            } else if let Some(ref ac) = ci_ac {
                ac.is_match(text)
            } else {
                text.to_lowercase().contains(&needle)
            }
        };
        let (py_files, web_files, css_files, java_files, go_files, rust_files) = {
            let _p = crate::profile::scope("find.prefilter");
            let contains = |cache: &mut FileCache, fp: &str| {
                if cs_finder.is_some() || ci_ac.is_some() {
                    text_contains_needle(cache.text_ref(fp))
                } else {
                    cache.lowercase_text(fp).contains(&needle)
                }
            };
            let py_files: Vec<_> = discovered.py_files.iter().filter(|fp| contains(&mut self.cache, fp)).cloned().collect();
            let web_files: Vec<_> = discovered.html_files.iter().chain(discovered.js_non_vendor_files.iter()).chain(discovered.ts_files.iter()).chain(discovered.jsp_files.iter()).filter(|fp| contains(&mut self.cache, fp)).cloned().collect();
            let css_files: Vec<_> = discovered.css_files.iter().filter(|fp| contains(&mut self.cache, fp)).cloned().collect();
            static DOTTED_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
                Regex::new(r"^[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*\.[A-Za-z_]\w*$").unwrap()
            });
            let dotted = DOTTED_RE.is_match(query);
            let jvm_call = if dotted { jvm_dotted_call_pattern(query, case_sensitive) } else { None };
            let jvm_candidate = |cache: &mut FileCache, fp: &str| {
                let contains_needle = if cs_finder.is_some() || ci_ac.is_some() {
                    text_contains_needle(cache.text_ref(fp))
                } else {
                    cache.lowercase_text(fp).contains(&needle)
                };
                contains_needle || jvm_call.as_ref().is_some_and(|pat| pat.is_match(cache.text_ref(fp)))
            };
            let mut java_files: Vec<_> = discovered.java_files.iter().filter(|fp| jvm_candidate(&mut self.cache, fp)).cloned().collect();
            for fp in &discovered.java_test_files {
                let (hit, has_step_verifier) = {
                    let src = self.cache.text_ref(fp);
                    let contains_needle = if cs_finder.is_some() || ci_ac.is_some() {
                        text_contains_needle(src)
                    } else {
                        self.cache.lowercase_text(fp).contains(&needle)
                    };
                    let src = self.cache.text_ref(fp);
                    (
                        contains_needle || jvm_call.as_ref().is_some_and(|pat| pat.is_match(src)),
                        src.contains("StepVerifier"),
                    )
                };
                if !hit {
                    continue;
                }
                let stem = Path::new(fp).file_stem().and_then(|s| s.to_str()).unwrap_or("");
                let stem_hit = if case_sensitive { stem == query } else { stem.to_lowercase() == q };
                let backtick_hit = if case_sensitive {
                    self.cache.text_ref(fp).contains(&format!("`{needle}`"))
                } else {
                    self.cache.lowercase_text(fp).contains(&format!("`{needle}`"))
                };
                if dotted || stem_hit || has_step_verifier || backtick_hit {
                    java_files.push(fp.clone());
                }
            }
            let go_files: Vec<_> = discovered.go_files.iter().filter(|fp| contains(&mut self.cache, fp)).cloned().collect();
            let rust_files: Vec<_> = discovered.rust_files.iter().filter(|fp| contains(&mut self.cache, fp)).cloned().collect();
            (py_files, web_files, css_files, java_files, go_files, rust_files)
        };
        let mut fetches = Vec::new();
        let mut owned_fetches = Vec::new();
        let trace_routes = path_query.is_some() && kinds.is_none_or(|k| k.iter().any(|x| x == "route") && k.iter().any(|x| x == "caller"));
        let mut routes_by_key: HashMap<String, Vec<_>> = HashMap::new();
        if trace_routes {
            for route in &facts.routes {
                if !route.mount_unresolved {
                    routes_by_key.entry(route_match_key(&route.path, &route.norm)).or_default().push(route);
                }
            }
        }
        let route_key_matcher = if trace_routes {
            Some(crate::frameworks::common::RouteMatcher::new(routes_by_key.keys().map(|k| (k.clone(), HashSet::from([k.clone()]))).collect()))
        } else {
            None
        };
        for f in &facts.api_calls {
            let mut call = f.clone();
            if call.enclosing_fn.is_empty() && has_ext(&call.file, JS_TS_EXTS) {
                let fp = self.root.join(&call.file).to_string_lossy().to_string();
                call.enclosing_fn = crate::parsers::javascript::js_fn_at(&fp, call.line, &mut self.cache);
            }
            if (!f.norm.is_empty() || f.via == "robot") && (match_name(&f.raw) || match_name(&f.norm) || path_matches.contains(&(if case_sensitive { f.norm.clone() } else { f.norm.to_lowercase() }))) {
                let mut value = call.to_value();
                if trace_routes && f.via != "ref" && f.via != "path_ref" {
                    let status_obj = if f.origin_dynamic {
                        json!({"status": "unresolved_origin"})
                    } else {
                        let has_explicit_origin = !f.is_relative || !f.host.is_empty() || f.raw.starts_with("//");
                        if has_explicit_origin && !(f.via == "robot" && is_local_robot_request(f)) {
                            json!({"status": "explicit_origin"})
                        } else if f.method.is_none() || !f.unresolved_arguments.is_empty() {
                            json!({"status": "unresolved_request"})
                        } else if let Some(matcher) = &route_key_matcher {
                            let keys = matcher.match_path(&f.norm).unwrap_or_default();
                            let mut candidates = Vec::new();
                            let mut key_list: Vec<_> = keys.into_iter().collect();
                            key_list.sort();
                            for key in key_list {
                                for route in routes_by_key.get(&key).into_iter().flatten() {
                                    if route.method.split(',').any(|m| {
                                        let m = m.trim().to_ascii_uppercase();
                                        f.method.as_ref().is_some_and(|fm| m == fm.to_ascii_uppercase() || m == "ANY")
                                    }) {
                                        let mut cand = route.to_value();
                                        cand["match"] = json!(if f.norm == key { "normalized" } else { "template" });
                                        candidates.push(cand);
                                    }
                                }
                            }
                            let status = if candidates.len() > 1 { "ambiguous" } else if candidates.is_empty() { "no_match" } else { "matched" };
                            json!({"status": status, "candidates": candidates})
                        } else {
                            json!({"status": "no_match"})
                        }
                    };
                    value["route_trace"] = status_obj;
                }
                fetches.push(value);
            } else if f.via == "robot" {
                let owner_matches = match_name(&f.enclosing_fn)
                    || (!case_sensitive && !f.enclosing_fn.is_empty() && robot_name(&f.enclosing_fn, false) == robot_name(query, false));
                if (!f.wrapper.is_empty() && match_name(&f.wrapper)) || owner_matches {
                    owned_fetches.push(call.to_value());
                }
            } else if f.via == "call" {
                let fn_matches = (!f.wrapper.is_empty() && match_name(&f.wrapper))
                    || (if case_sensitive { call.enclosing_fn.clone() } else { call.enclosing_fn.to_lowercase() }) == needle;
                if fn_matches {
                    owned_fetches.push(call.to_value());
                }
            }
        }
        fetches.sort_by(|a, b| {
            let ra = rank_cand(a["raw"].as_str().unwrap_or("")).min(rank_cand(a["norm"].as_str().unwrap_or("")));
            let rb = rank_cand(b["raw"].as_str().unwrap_or("")).min(rank_cand(b["norm"].as_str().unwrap_or("")));
            ra.cmp(&rb)
                .then(a["file"].as_str().cmp(&b["file"].as_str()))
                .then(a["line"].as_u64().cmp(&b["line"].as_u64()))
        });
        owned_fetches.sort_by(|a, b| a["file"].as_str().cmp(&b["file"].as_str()).then(a["line"].as_u64().cmp(&b["line"].as_u64())));
        let owned_fetches_total = owned_fetches.len();
        if limit > 0 { owned_fetches.truncate(limit); }
        fetches.extend(owned_fetches);

        let mut onclicks = Map::new();
        let mut onclick_keys: Vec<String> = facts.event_refs.keys().filter(|fn_name| match_name(fn_name)).cloned().collect();
        onclick_keys.sort_by(|a, b| rank_cand(a).cmp(&rank_cand(b)).then(a.cmp(b)));
        for fn_name in &onclick_keys {
            if let Some(locs) = facts.event_refs.get(fn_name) {
                onclicks.insert(fn_name.clone(), json!(locs.iter().map(|l| l.to_value()).collect::<Vec<_>>()));
            }
        }

        let mut dom_ids = Map::new();
        let mut seen_dom: HashSet<(String, String, usize)> = HashSet::new();
        let mut all_dom_keys: HashSet<String> = facts.dom_defs.keys().cloned().collect();
        all_dom_keys.extend(facts.dom_refs.keys().cloned());
        let mut dom_keys: Vec<String> = all_dom_keys
            .into_iter()
            .filter(|el_id| {
                let probe = if query.starts_with('#') { format!("#{el_id}") } else { el_id.clone() };
                match_name(&probe)
            })
            .collect();
        dom_keys.sort_by(|a, b| rank_cand(a).cmp(&rank_cand(b)).then(a.cmp(b)));
        for el_id in &dom_keys {
            let mut items = Vec::new();
            for source_map in [&facts.dom_defs, &facts.dom_refs] {
                if let Some(locs) = source_map.get(el_id) {
                    for loc in locs {
                        if seen_dom.insert((el_id.clone(), loc.file.clone(), loc.line)) {
                            items.push(loc.to_value());
                        }
                    }
                }
            }
            if !items.is_empty() {
                dom_ids.insert(el_id.clone(), json!(items));
            }
        }
        let mut dom_added = false;
        if !css_files.is_empty() {
            for fp in &css_files {
                let rel = rel_path(fp, &self.root);
                let lines = self.cache.read_lines(fp);
                for (el_id, lineno) in extract_css_id_selectors(&lines) {
                    let probe = if query.starts_with('#') { format!("#{el_id}") } else { el_id.clone() };
                    if !match_name(&probe) {
                        continue;
                    }
                    if seen_dom.insert((el_id.clone(), rel.clone(), lineno)) {
                        if !dom_ids.contains_key(&el_id) {
                            dom_added = true;
                        }
                        dom_ids
                            .entry(el_id)
                            .or_insert_with(|| json!([]))
                            .as_array_mut()
                            .unwrap()
                            .push(json!({"file": rel, "line": lineno}));
                    }
                }
            }
        }
        let html_style_files: Vec<String> = web_files
            .iter()
            .filter(|fp| {
                (has_ext(fp, HTML_EXTS) || has_ext(fp, JSP_EXTS) || fp.ends_with(".vue"))
                    && self.cache.lowercase_text(fp).contains("<style")
            })
            .cloned()
            .collect();
        for fp in &html_style_files {
            let style_lines = extract_html_style_lines(&self.cache.read_text(fp));
            if style_lines.is_empty() {
                continue;
            }
            let rel = rel_path(fp, &self.root);
            for (el_id, lineno) in extract_css_id_selectors(&style_lines) {
                let probe = if query.starts_with('#') { format!("#{el_id}") } else { el_id.clone() };
                if !match_name(&probe) {
                    continue;
                }
                if seen_dom.insert((el_id.clone(), rel.clone(), lineno)) {
                    if !dom_ids.contains_key(&el_id) {
                        dom_added = true;
                    }
                    dom_ids
                        .entry(el_id)
                        .or_insert_with(|| json!([]))
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"file": rel, "line": lineno}));
                }
            }
        }
        if dom_added {
            let mut entries: Vec<(String, Value)> = dom_ids.into_iter().collect();
            entries.sort_by(|a, b| rank_cand(&a.0).cmp(&rank_cand(&b.0)).then(a.0.cmp(&b.0)));
            dom_ids = entries.into_iter().collect();
        }

        let includes: Vec<Value> = facts
            .template_includes
            .iter()
            .filter(|inc| inc.get("name").and_then(|v| v.as_str()).is_some_and(match_name))
            .cloned()
            .collect();

        let mut py_path_refs = Vec::new();
        if query.starts_with('/') {
            let route_locs: HashSet<(String, usize)> = routes
                .iter()
                .filter_map(|r| {
                    Some((r.get("file")?.as_str()?.to_string(), r.get("line")?.as_u64()? as usize))
                })
                .collect();
            for fp in &py_files {
                let rel = rel_path(fp, &self.root);
                let lines = self.cache.shared_lines(fp);
                for (idx, line) in lines.iter().enumerate() {
                    let lineno = idx + 1;
                    let line_hit = if let Some(pat) = &text_pat {
                        pat.is_match(line)
                    } else {
                        text_contains_needle(line)
                    };
                    if line_hit && !route_locs.contains(&(rel.clone(), lineno)) {
                        py_path_refs.push(json!({"file": rel, "line": lineno}));
                    }
                }
            }
        }
        let py_path_total = py_path_refs.len();
        let mut py_path_capped = py_path_refs;
        if limit > 0 { py_path_capped.truncate(limit); }

        let mut settings_uses = Map::new();
        let mut settings_decl = Map::new();
        let mut settings_web = Map::new();
        let mut known_settings = facts.config_defs.clone();
        if !self.config.settings.sources.is_empty() {
            known_settings.extend(extract_static_setting_keys(&self.root, &mut self.cache, &self.config).0);
        }
        let mut matched_keys: Vec<String> = known_settings.iter().filter(|k| match_name(k)).cloned().collect();
        matched_keys.sort_by(|a, b| rank_cand(a).cmp(&rank_cand(b)).then(a.cmp(b)));
        if !matched_keys.is_empty() {
            let mut spring_properties = Vec::new();
            for fp in &discovered.spring_config_files {
                if fp.ends_with(".properties") {
                    spring_properties.push(fp.clone());
                    continue;
                }
                let rel = rel_path(fp, &self.root);
                let key_lines = spring_yaml_key_lines(&self.cache.read_lines(fp));
                for key in &matched_keys {
                    if let Some(lines) = key_lines.get(key) {
                        let entry = settings_decl.entry(key.clone()).or_insert_with(|| json!([]));
                        if let Some(arr) = entry.as_array_mut() {
                            arr.extend(lines.iter().map(|line| json!({"file": rel, "line": line})));
                        }
                    }
                }
            }
            let mut key_read_locs: HashMap<&str, HashSet<(String, usize)>> = HashMap::new();
            for key in &matched_keys {
                if let Some(reads) = facts.config_reads.get(key) {
                    settings_uses.insert(key.clone(), json!(reads));
                    let locs = key_read_locs.entry(key.as_str()).or_default();
                    for u in reads {
                        if let (Some(f), Some(l)) = (u.get("file").and_then(|v| v.as_str()), u.get("line").and_then(|v| v.as_u64())) {
                            locs.insert((f.to_string(), l as usize));
                        }
                    }
                }
            }
            let ac = AhoCorasick::new(&matched_keys).ok();
            if let Some(ref ac) = ac {
                if !py_files.is_empty() {
                    let mut hit_keys: Vec<usize> = Vec::new();
                    for fp in &py_files {
                        let rel = rel_path(fp, &self.root);
                        let lines = self.cache.shared_lines(fp);
                        for (idx, line) in lines.iter().enumerate() {
                            if !ac.is_match(line) {
                                continue;
                            }
                            let lineno = idx + 1;
                            let trimmed = line.trim_start();
                            hit_keys.clear();
                            for mat in ac.find_overlapping_iter(line) {
                                let pid = mat.pattern().as_usize();
                                if hit_keys.contains(&pid) {
                                    continue;
                                }
                                let start = mat.start();
                                let end = mat.end();
                                let quoted = start > 0
                                    && matches!(line.as_bytes()[start - 1], b'"' | b'\'')
                                    && line.as_bytes().get(end).is_some_and(|&b| b == b'"' || b == b'\'');
                                let colon_decl = trimmed
                                    .strip_prefix(matched_keys[pid].as_str())
                                    .is_some_and(|rest| {
                                        let r = rest.trim_start();
                                        r.strip_prefix(':').is_some_and(|after| !after.trim_start().is_empty())
                                    });
                                if quoted || colon_decl {
                                    let key = &matched_keys[pid];
                                    let already_read = key_read_locs
                                        .get(key.as_str())
                                        .is_some_and(|s| s.contains(&(rel.clone(), lineno)));
                                    if !already_read {
                                        let entry = settings_decl.entry(key.clone()).or_insert_with(|| json!([]));
                                        if let Some(arr) = entry.as_array_mut() {
                                            arr.push(json!({"file": rel, "line": lineno}));
                                        }
                                    }
                                    hit_keys.push(pid);
                                }
                            }
                        }
                    }
                }
                if !spring_properties.is_empty() {
                    let mut hit_keys: Vec<usize> = Vec::new();
                    for fp in &spring_properties {
                        let rel = rel_path(fp, &self.root);
                        let lines = self.cache.shared_lines(fp);
                        for (idx, line) in lines.iter().enumerate() {
                            let trimmed = line.trim_start();
                            if trimmed.is_empty() || !ac.is_match(trimmed) {
                                continue;
                            }
                            let lineno = idx + 1;
                            hit_keys.clear();
                            for mat in ac.find_overlapping_iter(trimmed) {
                                if mat.start() != 0 {
                                    break;
                                }
                                let pid = mat.pattern().as_usize();
                                if hit_keys.contains(&pid) {
                                    continue;
                                }
                                let rest = trimmed[mat.end()..].trim_start();
                                if rest.starts_with('=') || rest.starts_with(':') {
                                    let key = &matched_keys[pid];
                                    let entry = settings_decl.entry(key.clone()).or_insert_with(|| json!([]));
                                    if let Some(arr) = entry.as_array_mut() {
                                        arr.push(json!({"file": rel, "line": lineno}));
                                    }
                                    hit_keys.push(pid);
                                }
                            }
                        }
                    }
                }
                if !web_files.is_empty() {
                    let mut hit_keys: Vec<usize> = Vec::new();
                    for fp in &web_files {
                        let rel = rel_path(fp, &self.root);
                        let lines = self.cache.shared_lines(fp);
                        for (idx, line) in lines.iter().enumerate() {
                            if !ac.is_match(line) {
                                continue;
                            }
                            let lineno = idx + 1;
                            hit_keys.clear();
                            for mat in ac.find_overlapping_iter(line) {
                                let pid = mat.pattern().as_usize();
                                if hit_keys.contains(&pid) {
                                    continue;
                                }
                                let start = mat.start();
                                let end = mat.end();
                                let prev_ok = line[..start].chars().next_back().is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '-');
                                let next_ok = line[end..].chars().next().is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '-');
                                if prev_ok && next_ok {
                                    let key = &matched_keys[pid];
                                    let entry = settings_web.entry(key.clone()).or_insert_with(|| json!([]));
                                    if let Some(arr) = entry.as_array_mut() {
                                        arr.push(json!({"file": rel, "line": lineno}));
                                    }
                                    hit_keys.push(pid);
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut covered: HashSet<(String, usize)> = py_path_capped
            .iter()
            .filter_map(|x| Some((x.get("file")?.as_str()?.to_string(), x.get("line")?.as_u64()? as usize)))
            .collect();
        let mut js_exclude: HashSet<String> = matched_keys.iter().cloned().collect();
        js_exclude.extend(dom_keys.iter().cloned());
        js_exclude.extend(onclick_keys.iter().cloned());
        let py_exclude: HashSet<String> = matched_keys.iter().cloned().collect();

        let js_res = if web_files.is_empty() {
            json!({"definitions": [], "calls": [], "str_refs": [], "props": [], "obj_keys": [], "truncated": {}})
        } else {
            let _p = crate::profile::scope("find.js_symbols");
            find_js_symbols(search, &web_files, &self.root, &mut self.cache, &js_exclude, &mut covered, &self.config.api_prefixes)
        };
        let py_res = if py_files.is_empty() {
            json!({"definitions": [], "calls": [], "attrs": [], "const_refs": [], "dict_keys": [], "args": [], "strings": [], "imports": [], "sql_refs": [], "truncated": {}})
        } else {
            let _p = crate::profile::scope("find.py_symbols");
            find_python_symbols(search, &py_files, &self.root, &mut self.cache, &py_exclude, &mut covered)
        };
        let java_res = if java_files.is_empty() {
            json!({"definitions": [], "calls": [], "imports": [], "contexts": [], "truncated": {}})
        } else {
            let _p = crate::profile::scope("find.java_symbols");
            find_java_symbols(search, &java_files, &self.root, &mut self.cache, &mut covered)
        };
        let go_res = if go_files.is_empty() {
            json!({"definitions": [], "calls": [], "imports": [], "truncated": {}})
        } else {
            let _p = crate::profile::scope("find.go_symbols");
            find_go_symbols(search, &go_files, &self.root, &mut self.cache, &mut covered)
        };
        let rust_res = if rust_files.is_empty() {
            json!({"definitions": [], "calls": [], "imports": [], "truncated": {}})
        } else {
            let _p = crate::profile::scope("find.rust_symbols");
            find_rust_symbols(query, &rust_files, &self.root, &mut self.cache, limit, exact, case_sensitive, &mut covered)
        };
        let mut robot_res = if !discovered.robot_files.is_empty() && kinds.is_none_or(|k| k.iter().any(|x| x == "definition" || x == "caller")) {
            find_robot_symbols(query, &discovered, &self.root, &mut self.cache, limit, exact, case_sensitive)
        } else {
            json!({})
        };
        let sub_lim = crate::parsers::common::sub_limit(limit, 15);
        let need_text_layers = kinds.is_none_or(|k| k.iter().any(|x| x == "text"));
        let mut tests = Vec::new();
        let mut tests_total = 0usize;
        let mut other = Vec::new();
        if need_text_layers {
            let _p = crate::profile::scope("find.text_scan");
            let contains = |cache: &mut FileCache, fp: &str| {
                if cs_finder.is_some() || ci_ac.is_some() {
                    text_contains_needle(cache.text_ref(fp))
                } else {
                    cache.lowercase_text(fp).contains(&needle)
                }
            };
            let java_has_receiver = java_res
                .get("calls")
                .and_then(|v| v.as_array())
                .is_some_and(|calls| calls.iter().any(|c| c.get("receiver").is_some()));
            let test_files: Vec<String> = if java_has_receiver {
                discovered.py_test_files.iter().chain(&discovered.ts_test_files).chain(&discovered.go_test_files).chain(&discovered.rust_test_files).cloned().collect()
            } else {
                discovered.all_test_files()
            };
            for fp in test_files {
                if !contains(&mut self.cache, &fp) { continue; }
                let rel = rel_path(&fp, &self.root);
                let mut first = 0;
                let mut hits = 0;
                let lines = self.cache.shared_lines(&fp);
                for (idx, line) in lines.iter().enumerate() {
                    let matched = if let Some(pat) = &text_pat { pat.is_match(line) } else { text_contains_needle(line) };
                    if matched { hits += 1; if first == 0 { first = idx + 1; } }
                }
                if hits > 0 { tests.push(json!({"file": rel, "line": first, "hits": hits})); }
            }
            tests.sort_by(|a, b| b["hits"].as_u64().cmp(&a["hits"].as_u64()).then(a["file"].as_str().cmp(&b["file"].as_str())));
            tests_total = tests.len();
            if sub_lim > 0 { tests.truncate(sub_lim); }
            'other_scan: for fp in &discovered.other_files {
                if !contains(&mut self.cache, fp) { continue; }
                let rel = rel_path(fp, &self.root);
                let lines = self.cache.shared_lines(fp);
                for (idx, line) in lines.iter().enumerate() {
                    let matched = if let Some(pat) = &text_pat { pat.is_match(line) } else { text_contains_needle(line) };
                    if matched {
                        other.push(json!({"file": rel, "line": idx + 1, "text": line.trim().chars().take(140).collect::<String>()}));
                        if sub_lim > 0 && other.len() >= sub_lim { break 'other_scan; }
                    }
                }
            }
        }
        let mut outbound: Vec<Value> = facts.webclient.iter().filter(|call| {
            ["template", "uri", "base_url", "base_ref"].iter().any(|key| match_name(call.get(*key).and_then(|v| v.as_str()).unwrap_or("")))
        }).cloned().collect();
        let mut maven: Vec<Value> = facts.maven.iter().filter(|entry| {
            match_name(entry.get("name").and_then(|v| v.as_str()).unwrap_or(""))
                || entry.get("source_roots").and_then(|v| v.as_object()).is_some_and(|roots| {
                    roots.values().any(|paths| paths.as_array().is_some_and(|arr| arr.iter().any(|src| match_name(src.as_str().unwrap_or("")))))
                })
        }).cloned().collect();
        let mut env_hits = Map::new();
        let mut env_keys_set: HashSet<String> = facts.env_reads.keys().cloned().collect();
        env_keys_set.extend(facts.env_decls.keys().cloned());
        env_keys_set.extend(facts.env_sh.keys().cloned());
        let mut env_keys: Vec<String> = env_keys_set.into_iter().filter(|k| match_name(k)).collect();
        env_keys.sort_by(|a, b| rank_cand(a).cmp(&rank_cand(b)).then(a.cmp(b)));
        for k in env_keys {
            env_hits.insert(k.clone(), json!({
                "reads": facts.env_reads.get(&k).map(|l| l.iter().map(|x| x.to_value()).collect::<Vec<_>>()).unwrap_or_default(),
                "example": facts.env_decls.get(&k).map(|l| l.iter().map(|x| x.to_value()).collect::<Vec<_>>()).unwrap_or_default(),
                "sh": facts.env_sh.get(&k).map(|l| l.iter().map(|x| x.to_value()).collect::<Vec<_>>()).unwrap_or_default(),
            }));
        }
        let mut truncated = Map::new();
        if py_path_total > py_path_capped.len() {
            truncated.insert("py_path_refs".into(), json!(py_path_total - py_path_capped.len()));
        }
        if limit > 0 {
            if owned_fetches_total > limit {
                truncated.insert("fetches".into(), json!(owned_fetches_total - limit));
            }
            if outbound.len() > limit {
                truncated.insert("webclient".into(), json!(outbound.len() - limit));
                outbound.truncate(limit);
            }
            if maven.len() > limit {
                truncated.insert("maven".into(), json!(maven.len() - limit));
                maven.truncate(limit);
            }
        }
        for section in [&js_res, &py_res, &java_res, &go_res, &rust_res, &robot_res] {
            if let Some(part) = section.get("truncated").and_then(|v| v.as_object()) {
                for (k, v) in part {
                    truncated.insert(k.clone(), v.clone());
                }
            }
        }
        if let Some(obj) = robot_res.as_object_mut() {
            obj.remove("truncated");
        }
        let mut res = json!({
            "query": query,
            "py_path_refs": py_path_capped,
            "settings_uses": settings_uses,
            "settings_decl": settings_decl,
            "settings_web": settings_web,
            "routes": routes,
            "maven": maven,
            "webclient": outbound,
            "fetches": fetches,
            "onclicks": onclicks,
            "dom_ids": dom_ids,
            "includes": includes,
            "js": js_res,
            "python": py_res,
            "java": java_res,
            "go": go_res,
            "rust": rust_res,
            "tests": tests,
            "env": env_hits,
            "other": other,
            "truncated": truncated,
        });
        if robot_res.as_object().is_some_and(|m| !m.is_empty()) {
            res["robot"] = robot_res;
        }
        if tests_total > 0 { res["tests_total"] = json!(tests_total); }
        static IDENT_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
            Regex::new(r"^[A-Za-z0-9_./:#$-]+$").unwrap()
        });
        let ident = &*IDENT_RE;
        let has_structured = has_find_structured(&res);
        if need_text_layers && (!ident.is_match(query) || !has_structured) {
            let _p = crate::profile::scope("find.text_scan");
            let mut text = Vec::new();
            'text_scan: for fp in py_files.iter().chain(web_files.iter()).chain(css_files.iter()).chain(java_files.iter()).chain(go_files.iter()).chain(rust_files.iter()) {
                let rel = rel_path(fp, &self.root);
                for (idx, line) in self.cache.shared_lines(fp).iter().enumerate() {
                    let matched = if let Some(pat) = &text_pat { pat.is_match(line) } else { text_contains_needle(line) };
                    if matched {
                        text.push(json!({"file": rel, "line": idx + 1, "text": line.trim().chars().take(140).collect::<String>()}));
                        if limit > 0 && text.len() >= limit { break 'text_scan; }
                    }
                }
            }
            res["text"] = json!(text);
        } else {
            res["text"] = json!([]);
        }
        // Remove python.strings lines already explained by another section
        if res["python"].get("strings").and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty()) {
            let mut other_locs = HashSet::new();
            if let Some(obj) = res.as_object() {
                for (k, v) in obj {
                    if k != "python" { collect_locs(v, &mut other_locs); }
                }
            }
            if let Some(py_obj) = res["python"].as_object() {
                for (k, v) in py_obj {
                    if k != "strings" { collect_locs(v, &mut other_locs); }
                }
            }
            if let Some(strs) = res["python"]["strings"].as_array_mut() {
                strs.retain(|x| {
                    let file = x.get("file").and_then(|v| v.as_str()).unwrap_or("");
                    let line = x.get("line").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    !other_locs.contains(&(file.to_string(), line))
                });
            }
        }
        static DOTTED_TAIL_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
            Regex::new(r"^[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*\.([A-Za-z_]\w*)$").unwrap()
        });
        let dotted = &*DOTTED_TAIL_RE;
        let file_exts = ["py", "js", "mjs", "ts", "tsx", "html", "htm", "css", "md", "json", "sh", "sql", "txt", "toml", "db", "env", "go", "gohtml", "tmpl", "templ", "vue", "rs"];
        if let Some(caps) = dotted.captures(query) {
            let tail = caps[1].to_string();
            let structured = has_find_structured(&res);
            if tail.len() >= MIN_QUERY_LEN && !structured && !file_exts.contains(&tail.to_lowercase().as_str()) {
                let mut sub = self.find_inner(SymbolQuery { query: &tail, limit, exact, case_sensitive }, kinds, Some(&discovered), Some(facts));
                sub["query"] = json!(query);
                let prefix = query.rsplit_once('.').map(|(a, _)| a).unwrap_or(query);
                sub["note"] = json!(format!("no symbol named '{query}': showing '{tail}' (filter by '{prefix}' yourself)"));
                return sub;
            }
        }
        res["unclassified"] = json!([]);
        if need_text_layers && res.get("text").and_then(|v| v.as_array()).is_none_or(|a| a.is_empty()) {
            collect_locs(&res, &mut covered);
            let mut unc = Vec::new();
            let mut unc_total = 0usize;
            for fp in py_files.iter().chain(web_files.iter()).chain(css_files.iter()).chain(java_files.iter()).chain(go_files.iter()).chain(rust_files.iter()) {
                let rel = rel_path(fp, &self.root);
                for (idx, line) in self.cache.read_lines(fp).into_iter().enumerate() {
                    if covered.contains(&(rel.clone(), idx + 1)) { continue; }
                    let matched = if let Some(pat) = &text_pat { pat.is_match(&line) } else if case_sensitive { line.contains(&needle) } else { line.to_lowercase().contains(&needle) };
                    if matched {
                        unc_total += 1;
                        if limit == 0 || unc.len() < sub_lim {
                            unc.push(json!({"file": rel, "line": idx + 1, "text": line.trim().chars().take(140).collect::<String>()}));
                        }
                    }
                }
            }
            if unc_total > 0 {
                res["unclassified"] = json!(unc);
                res["unclassified_total"] = json!(unc_total);
            }
        }
        res
    }
}

fn outline_routes_by_file(routes: &[RouteDef]) -> HashMap<String, Vec<RouteDef>> {
    let mut by_file: HashMap<String, Vec<RouteDef>> = HashMap::new();
    for route in routes {
        if route.file.ends_with(".py") || has_ext(&route.file, JS_TS_EXTS) {
            by_file.entry(route.file.clone()).or_default().push(route.clone());
        }
    }
    for entries in by_file.values_mut() {
        entries.sort_by(|a, b| (a.line, &a.method, &a.path).cmp(&(b.line, &b.method, &b.path)));
        entries.dedup_by(|a, b| (a.line, &a.method, &a.path) == (b.line, &b.method, &b.path));
    }
    by_file
}

fn outline_web_hook_rows(facts: &LayerFacts) -> HashMap<String, BTreeSet<String>> {
    let mut hooks: HashMap<String, BTreeSet<String>> = HashMap::new();
    for route in &facts.routes {
        if route.file.ends_with(".go") {
            let suffix = if route.mount_unresolved { " [unresolved mount]" } else { "" };
            hooks.entry(route.file.clone()).or_default()
                .insert(format!("{} {}{suffix}", route.method, route.path));
        }
    }
    for call in &facts.api_calls {
        if call.file.ends_with(".templ") && call.via.starts_with("hx-") && let Some(method) = &call.method {
            hooks.entry(call.file.clone()).or_default()
                .insert(format!("{} -> {method} {}", call.via, call.raw));
        }
    }
    hooks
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
                && last != ".." {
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
    prefixes.is_empty() || prefixes.iter().any(|pref| rel == pref || rel.starts_with(&format!("{pref}/")))
}

fn filter_discovered_by_paths(discovered: DiscoveredFiles, root: &Path, prefixes: &[String]) -> DiscoveredFiles {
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
    discovered: DiscoveredFiles, include_file: impl Fn(&str) -> bool, include_oversized: impl Fn(&str) -> bool,
) -> DiscoveredFiles {
    let keep = |items: Vec<String>| -> Vec<String> { items.into_iter().filter(|fp| include_file(fp)).collect() };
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
    }
}

fn has_find_structured(res: &Value) -> bool {
    let any_top = [
        "py_path_refs",
        "settings_uses",
        "settings_decl",
        "settings_web",
        "routes",
        "maven",
        "webclient",
        "fetches",
        "onclicks",
        "dom_ids",
        "env",
        "includes",
    ]
    .iter()
    .any(|k| match res.get(*k) {
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        _ => false,
    });
    if any_top { return true; }
    js_res_has(&res["js"]) || js_res_has(&res["python"]) || js_res_has(&res["java"]) || js_res_has(&res["go"]) || js_res_has(&res["rust"]) || js_res_has(&res["robot"])
}

fn collect_locs(obj: &Value, out: &mut HashSet<(String, usize)>) {
    match obj {
        Value::Object(map) => {
            if let (Some(file), Some(line)) = (map.get("file").and_then(|v| v.as_str()), map.get("line").and_then(|v| v.as_u64())) {
                out.insert((file.to_string(), line as usize));
            }
            for v in map.values() { collect_locs(v, out); }
        }
        Value::Array(items) => { for v in items { collect_locs(v, out); } }
        _ => {}
    }
}

fn js_res_has(v: &Value) -> bool {
    v.as_object().is_some_and(|o| o.iter().any(|(k, val)| k != "truncated" && val.as_array().is_some_and(|a| !a.is_empty())))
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
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(path)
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

fn find_balanced_paren_end(snippet: &str, open_pos: usize) -> Option<usize> {
    let bytes = snippet.as_bytes();
    let mut depth = 0usize;
    let mut in_quote: Option<u8> = None;
    let mut i = open_pos;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
        } else {
            match b {
                b'\'' | b'"' | b'`' => in_quote = Some(b),
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn extract_decl_signature(lines: &[String], start_line: usize) -> String {
    let idx = start_line.saturating_sub(1);
    if idx >= lines.len() {
        return String::new();
    }
    let end = (idx + 3).min(lines.len());
    let snippet = lines[idx..end]
        .iter()
        .map(|l| l.trim())
        .collect::<Vec<_>>()
        .join(" ");
    let mut search_from = 0usize;
    if let Some(rest) = snippet.strip_prefix("func") {
        let trimmed = rest.trim_start();
        if trimmed.starts_with('(') {
            let recv_open = snippet.len() - trimmed.len();
            if let Some(recv_close) = find_balanced_paren_end(&snippet, recv_open) {
                search_from = recv_close + 1;
            }
        }
    }
    let Some(rel_open) = snippet[search_from..].find('(') else {
        return String::new();
    };
    let open_pos = search_from + rel_open;
    if let Some(rel_brace) = snippet[search_from..].find('{')
        && search_from + rel_brace < open_pos {
            return String::new();
        }
    let Some(close_pos) = find_balanced_paren_end(&snippet, open_pos) else {
        return String::new();
    };
    let mut sig = snippet[open_pos..=close_pos].to_string();
    let mut tail = &snippet[close_pos + 1..];
    for sep in ["{", "=>", ";"] {
        if let Some(pos) = tail.find(sep) {
            tail = &tail[..pos];
        }
    }
    let tail = tail.trim();
    if !tail.is_empty() && !tail.starts_with('=') {
        let ret = collapse_ws(tail);
        if ret.chars().count() <= 60 {
            sig.push(' ');
            sig.push_str(&ret);
        }
    }
    cap_outline_text(&collapse_ws(&sig), 140)
}

fn is_directive_doc(text: &str) -> bool {
    static DIRECTIVE_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?i)^(?:eslint-disable|@param\b|@returns?\b|@throws?\b|@type\b|@deprecated\b|nolint\b|TODO\b|FIXME\b|XXX\b|type:\s|noqa\b)").unwrap()
    });
    DIRECTIVE_RE.is_match(text)
}

fn clean_doc_line(raw: &str) -> String {
    let mut text = raw.trim();
    if let Some(rest) = text.strip_prefix("/**") {
        text = rest.trim();
    } else if let Some(rest) = text.strip_prefix("/*") {
        text = rest.trim();
    }
    if let Some(rest) = text.strip_suffix("*/") {
        text = rest.trim();
    }
    let text = text.trim_start_matches(['*', '/', ' ']).trim();
    if text.is_empty() || is_directive_doc(text) {
        String::new()
    } else {
        text.to_string()
    }
}

fn extract_cstyle_doc(lines: &[String], start_line: usize) -> String {
    if start_line < 2 {
        return String::new();
    }
    let mut idx = (start_line - 2) as isize;
    while idx >= 0 {
        let stripped = lines[idx as usize].trim();
        if stripped.is_empty() {
            return String::new();
        }
        if stripped.starts_with('@') || stripped.starts_with("#[") {
            idx -= 1;
            continue;
        }
        break;
    }
    if idx < 0 {
        return String::new();
    }
    let stripped = lines[idx as usize].trim();
    if stripped.ends_with("*/") {
        let mut block = Vec::new();
        let mut j = idx;
        while j >= 0 {
            let line = lines[j as usize].trim();
            block.push(line);
            if line.contains("/*") {
                break;
            }
            j -= 1;
        }
        block.reverse();
        if block.first().is_some_and(|l| l.starts_with("/**") || l.starts_with("/*")) {
            for raw in block {
                let cleaned = clean_doc_line(raw);
                if !cleaned.is_empty() {
                    return cap_outline_text(&cleaned, 140);
                }
            }
        }
        return String::new();
    }
    if stripped.starts_with("//") {
        let mut comment_lines = Vec::new();
        let mut j = idx;
        while j >= 0 && lines[j as usize].trim().starts_with("//") {
            comment_lines.push(lines[j as usize].trim());
            j -= 1;
        }
        comment_lines.reverse();
        for raw in comment_lines {
            let cleaned = clean_doc_line(raw);
            if !cleaned.is_empty() {
                return cap_outline_text(&cleaned, 140);
            }
        }
    }
    String::new()
}

fn apply_outline_detail(items: Vec<OutlineItem>, lines: &[String], detail: &str, is_python: bool, compact: bool) -> Vec<OutlineItem> {
    if detail == "structure" {
        return items;
    }
    let mut out = Vec::with_capacity(items.len());
    for mut it in items {
        if compact && it.kind == "const" {
            continue;
        }
        if !compact && detail == "signatures"
            && !matches!(
                it.kind.as_str(),
                "class" | "interface" | "struct" | "type" | "enum" | "fn" | "method" | "route" | "component" | "table" | "view" | "function" | "protocol" | "trait"
            )
        {
            continue;
        }
        if !is_python {
            if it.signature.is_empty() && matches!(it.kind.as_str(), "fn" | "method" | "function") {
                it.signature = extract_decl_signature(lines, it.start_line);
            }
            if detail == "docs" && it.doc.is_empty() {
                it.doc = extract_cstyle_doc(lines, it.start_line);
            }
        }
        out.push(it);
    }
    out
}
