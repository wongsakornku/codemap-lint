use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::constants::VERSION;
use crate::models::{ApiCall, Diagnostic, GoCall, LayerFacts, Location, ProjectConfig, RouteDef};
use crate::parsers::go_lang::GoSource;
use crate::parsers::js_source::{JsSource, Token};
use crate::parsers::py_ast::PyModule;
use crate::parsers::rust_lang::{RustSource, RustToken};

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

pub struct FileCache {
    parse_cache: Option<PathBuf>,
    source_root: Option<PathBuf>,
    text: HashMap<String, String>,
    lowercase: HashMap<String, String>,
    lines: HashMap<String, Arc<[String]>>,
    js: HashMap<String, Arc<JsSource>>,
    js_spans: HashMap<String, Vec<(usize, usize, String)>>,
    ast: HashMap<String, Option<Arc<PyModule>>>,
    go: HashMap<String, Arc<GoSource>>,
    rust: HashMap<String, Arc<RustSource>>,
    pub diagnostics: Vec<Diagnostic>,
}

impl FileCache {
    pub fn new(parse_cache: Option<PathBuf>) -> Self {
        Self {
            parse_cache,
            source_root: None,
            text: HashMap::new(),
            lowercase: HashMap::new(),
            lines: HashMap::new(),
            js: HashMap::new(),
            js_spans: HashMap::new(),
            ast: HashMap::new(),
            go: HashMap::new(),
            rust: HashMap::new(),
            diagnostics: Vec::new(),
        }
    }

    pub fn parse_cache_path(&self) -> Option<&Path> {
        self.parse_cache.as_deref()
    }

    pub(crate) fn with_source_text(text: HashMap<String, String>) -> Self {
        Self { text, ..Self::new(None) }
    }

    pub(crate) fn fork_with_overrides(
        &self,
        overrides: HashMap<String, String>,
        exclude_paths: &HashSet<String>,
    ) -> Self {
        let keep = |fp: &str| !overrides.contains_key(fp) && !exclude_paths.contains(fp);
        let mut text: HashMap<String, String> = self
            .text
            .iter()
            .filter(|(k, _)| keep(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let lowercase = self
            .lowercase
            .iter()
            .filter(|(k, _)| keep(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let lines = self
            .lines
            .iter()
            .filter(|(k, _)| keep(k))
            .map(|(k, v)| (k.clone(), Arc::clone(v)))
            .collect();
        let js = self
            .js
            .iter()
            .filter(|(k, _)| keep(k))
            .map(|(k, v)| (k.clone(), Arc::clone(v)))
            .collect();
        let js_spans = self
            .js_spans
            .iter()
            .filter(|(k, _)| keep(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let ast = self
            .ast
            .iter()
            .filter(|(k, _)| keep(k))
            .map(|(k, v)| (k.clone(), v.as_ref().map(Arc::clone)))
            .collect();
        let go = self
            .go
            .iter()
            .filter(|(k, _)| keep(k))
            .map(|(k, v)| (k.clone(), Arc::clone(v)))
            .collect();
        let rust = self
            .rust
            .iter()
            .filter(|(k, _)| keep(k))
            .map(|(k, v)| (k.clone(), Arc::clone(v)))
            .collect();
        text.extend(overrides);
        Self {
            parse_cache: None,
            source_root: self.source_root.clone(),
            text,
            lowercase,
            lines,
            js,
            js_spans,
            ast,
            go,
            rust,
            diagnostics: Vec::new(),
        }
    }

    pub(crate) fn restrict_source_root(&mut self, root: PathBuf) {
        self.source_root = Some(root);
    }

    pub(crate) fn source_root(&self) -> Option<&Path> {
        self.source_root.as_deref()
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.lowercase.clear();
        self.lines.clear();
        self.js.clear();
        self.js_spans.clear();
        self.ast.clear();
        self.go.clear();
        self.rust.clear();
        self.diagnostics.clear();
    }

    pub fn read_text(&mut self, fp: &str) -> String {
        self.text_ref(fp).to_owned()
    }

    pub(crate) fn text_ref(&mut self, fp: &str) -> &str {
        if self.text.contains_key(fp) {
            return &self.text[fp];
        }
        let read = match self.source_root() {
            Some(root) => crate::discovery::canonical_within_root(Path::new(fp), root)
                .filter(|path| path.is_file())
                .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::PermissionDenied, "expected a file inside the MCP project root"))
                .and_then(fs::read),
            None => fs::read(fp),
        };
        let text = match read {
            Ok(bytes) => {
                String::from_utf8(bytes).unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
            }
            Err(exc) => {
                self.diagnostics.push(Diagnostic {
                    code: "IO001".into(),
                    severity: "warning".into(),
                    message: format!("cannot read file: {exc}"),
                    file: fp.to_string(),
                    line: 0,
                    producer: "file_cache".into(),
                });
                String::new()
            }
        };
        self.text.entry(fp.to_owned()).or_insert(text)
    }

    pub(crate) fn lowercase_text(&mut self, fp: &str) -> &str {
        if !self.lowercase.contains_key(fp) {
            let lower = self.text_ref(fp).to_lowercase();
            self.lowercase.insert(fp.to_owned(), lower);
        }
        &self.lowercase[fp]
    }

    pub(crate) fn shared_lines(&mut self, fp: &str) -> Arc<[String]> {
        if let Some(cached) = self.lines.get(fp) {
            return Arc::clone(cached);
        }
        let lines: Arc<[String]> = self.text_ref(fp).lines().map(|s| s.to_string()).collect();
        self.lines.insert(fp.to_string(), Arc::clone(&lines));
        lines
    }

    pub fn read_lines(&mut self, fp: &str) -> Vec<String> {
        self.shared_lines(fp).to_vec()
    }

    pub fn read_js(&mut self, fp: &str) -> JsSource {
        (*self.shared_js(fp)).clone()
    }

    pub(crate) fn shared_js(&mut self, fp: &str) -> Arc<JsSource> {
        if let Some(cached) = self.js.get(fp) {
            return cached.clone();
        }
        let js = if self.parse_cache.is_some() {
            self.text_ref(fp);
            self.cached_js(fp, &self.text[fp])
        } else {
            JsSource::new(self.text_ref(fp))
        };
        let js = Arc::new(js);
        self.js.insert(fp.to_string(), Arc::clone(&js));
        js
    }

    fn cached_js(&self, fp: &str, source: &str) -> JsSource {
        let Some(dir) = &self.parse_cache else { return JsSource::new(source) };
        let path_key = sha256_hex(Path::new(fp).canonicalize().unwrap_or_else(|_| PathBuf::from(fp)).to_string_lossy().as_bytes());
        let entry = dir.join(format!("js-{path_key}.json"));
        static PARSER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            sha256_hex(include_bytes!("parsers/js_source.rs"))
        });
        let key = ("js-rs-2", VERSION, PARSER.as_str(), sha256_hex(source.as_bytes()));
        // Decode directly into tuples to avoid a second tree of JSON values.
        type Entry<'a> = ((&'a str, &'a str, &'a str, String), Vec<(String, usize, usize)>, Vec<(usize, usize)>);
        if let Ok(bytes) = fs::read(&entry)
            && let Ok((stored, records, pairs)) = serde_json::from_slice::<Entry<'_>>(&bytes)
            && stored == key
            && records.iter().all(|(text, line, _)| !text.is_empty() && *line > 0)
            && pairs.iter().all(|&(a, b)| a < b && b < records.len())
        {
            let tokens = records.into_iter().map(|(text, line, column)| Token { text, line, column }).collect();
            return JsSource::from_parts(tokens, pairs.into_iter().collect());
        }
        let js = JsSource::new(source);
        let records: Vec<_> = js.tokens.iter().map(|t| (&t.text, t.line, t.column)).collect();
        let pairs: Vec<_> = js.closes.iter().collect();
        let Ok(payload) = serde_json::to_vec(&(key, records, pairs)) else { return js };
        let _ = fs::create_dir_all(dir);
        let tmp = dir.join(format!("js-{path_key}.json.tmp.{}", std::process::id()));
        if fs::write(&tmp, payload).is_ok() {
            let _ = fs::rename(&tmp, &entry);
        }
        js
    }

    pub(crate) fn cached_py_facts(
        &mut self,
        py_files: &[String],
        root: &Path,
        config: &ProjectConfig,
        parser_mode: &str,
        extract: impl FnOnce(&mut Self) -> LayerFacts,
    ) -> LayerFacts {
        let Some(dir) = self.parse_cache.clone() else {
            return extract(self);
        };
        static PY_PARSER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            let mut hasher = Sha256::new();
            hasher.update(include_bytes!("parsers/python.rs"));
            hasher.update(b"\0");
            hasher.update(include_bytes!("parsers/py_ast.rs"));
            hasher.update(b"\0");
            hasher.update(include_bytes!("frameworks/fastapi.rs"));
            format!("{:x}", hasher.finalize())
        });

        #[derive(serde::Serialize, serde::Deserialize)]
        struct CachedFacts {
            routes: Vec<RouteDef>,
            unresolved_routes: Vec<serde_json::Value>,
            proxy_prefixes: Vec<String>,
            api_calls: Vec<ApiCall>,
            go_calls: Vec<GoCall>,
            dom_defs: HashMap<String, Vec<Location>>,
            dom_refs: HashMap<String, Vec<Location>>,
            event_refs: HashMap<String, Vec<Location>>,
            handler_defs: HashMap<String, Vec<Location>>,
            window_defs: HashMap<String, Vec<Location>>,
            window_used: Vec<String>,
            env_reads: HashMap<String, Vec<Location>>,
            env_decls: HashMap<String, Vec<Location>>,
            env_sh: HashMap<String, Vec<Location>>,
            config_defs: Vec<String>,
            config_reads: HashMap<String, Vec<serde_json::Value>>,
            config_strict_reads: Vec<String>,
            config_ui: HashMap<String, Vec<Location>>,
            config_used_keys: Vec<String>,
            config_typo_candidates: HashMap<String, Vec<Location>>,
            template_includes: Vec<serde_json::Value>,
            py_top_defs: HashMap<String, Vec<Location>>,
            js_defs: HashMap<String, Vec<Location>>,
            py_path_refs: Vec<Location>,
            diagnostics: Vec<Diagnostic>,
            cache_diagnostics: Vec<Diagnostic>,
        }

        let mut file_hashes: Vec<(String, String)> = Vec::new();
        let mut sorted_files: Vec<String> = py_files.to_vec();
        for src in &config.settings.sources {
            let p = root.join(src);
            if p.is_file() {
                sorted_files.push(p.to_string_lossy().to_string());
            }
        }
        sorted_files.sort();
        sorted_files.dedup();
        for fp in &sorted_files {
            let rel = crate::discovery::rel_path(fp, root);
            let h = sha256_hex(self.text_ref(fp).as_bytes());
            file_hashes.push((rel, h));
        }

        let services_key: Vec<_> = config
            .services
            .iter()
            .map(|s| (&s.name, &s.route_files, &s.web_files))
            .collect();
        let dup_py_key: BTreeMap<_, _> = config.duplicate_helpers.python.iter().collect();
        let dup_js_key: BTreeMap<_, _> = config.duplicate_helpers.js.iter().collect();
        let baseline_key: BTreeMap<_, BTreeSet<_>> = config
            .baseline
            .iter()
            .map(|(k, v)| (k, v.iter().collect()))
            .collect();
        let ext_api_key: BTreeMap<_, _> = config.external_api.iter().collect();
        let cfg_key = serde_json::to_string(&(
            &config.exclude,
            &config.api_prefixes,
            config.max_file_bytes,
            &config.settings.sources,
            &config.settings.strict_getters,
            &services_key,
            &dup_py_key,
            &dup_js_key,
            &config.docs.files,
            &config.docs.ignore_tokens,
            &config.docs.history_patterns,
            &baseline_key,
            &ext_api_key,
            config.output_limit,
            &config.http_wrappers,
        ))
        .unwrap_or_default();
        let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let root_key = sha256_hex(format!("{}|{parser_mode}", root_canon.to_string_lossy()).as_bytes());
        let entry = dir.join(format!("py-facts-{root_key}.json"));
        let key = (
            "py-facts-rs-2",
            VERSION,
            PY_PARSER.as_str(),
            parser_mode,
            sha256_hex(cfg_key.as_bytes()),
            file_hashes,
        );

        type CacheEntry<'a> = (
            (&'a str, &'a str, &'a str, &'a str, String, Vec<(String, String)>),
            CachedFacts,
        );
        if let Ok(bytes) = fs::read(&entry)
            && let Ok((stored_key, cached)) = serde_json::from_slice::<CacheEntry<'_>>(&bytes)
            && stored_key == key
        {
            self.diagnostics.extend(cached.cache_diagnostics);
            return LayerFacts {
                routes: cached.routes,
                maven: Vec::new(),
                webclient: Vec::new(),
                unresolved_routes: cached.unresolved_routes,
                proxy_prefixes: cached.proxy_prefixes.into_iter().collect(),
                api_calls: cached.api_calls,
                go_definitions: HashMap::new(),
                go_calls: cached.go_calls,
                dom_defs: cached.dom_defs,
                dom_refs: cached.dom_refs,
                dom_fallback_groups: HashMap::new(),
                event_refs: cached.event_refs,
                handler_defs: cached.handler_defs,
                window_defs: cached.window_defs,
                window_used: cached.window_used.into_iter().collect(),
                env_reads: cached.env_reads,
                env_decls: cached.env_decls,
                env_sh: cached.env_sh,
                config_defs: cached.config_defs.into_iter().collect(),
                config_reads: cached.config_reads,
                config_strict_reads: cached.config_strict_reads.into_iter().collect(),
                config_ui: cached.config_ui,
                config_used_keys: cached.config_used_keys.into_iter().collect(),
                config_typo_candidates: cached.config_typo_candidates,
                template_includes: cached.template_includes,
                py_top_defs: cached.py_top_defs,
                js_defs: cached.js_defs,
                py_path_refs: cached.py_path_refs,
                diagnostics: cached.diagnostics,
            };
        }

        let diag_start = self.diagnostics.len();
        let facts = extract(self);
        let cache_diagnostics = self.diagnostics[diag_start..].to_vec();
        let cached = CachedFacts {
            routes: facts.routes.clone(),
            unresolved_routes: facts.unresolved_routes.clone(),
            proxy_prefixes: facts.proxy_prefixes.iter().cloned().collect(),
            api_calls: facts.api_calls.clone(),
            go_calls: facts.go_calls.clone(),
            dom_defs: facts.dom_defs.clone(),
            dom_refs: facts.dom_refs.clone(),
            event_refs: facts.event_refs.clone(),
            handler_defs: facts.handler_defs.clone(),
            window_defs: facts.window_defs.clone(),
            window_used: facts.window_used.iter().cloned().collect(),
            env_reads: facts.env_reads.clone(),
            env_decls: facts.env_decls.clone(),
            env_sh: facts.env_sh.clone(),
            config_defs: facts.config_defs.iter().cloned().collect(),
            config_reads: facts.config_reads.clone(),
            config_strict_reads: facts.config_strict_reads.iter().cloned().collect(),
            config_ui: facts.config_ui.clone(),
            config_used_keys: facts.config_used_keys.iter().cloned().collect(),
            config_typo_candidates: facts.config_typo_candidates.clone(),
            template_includes: facts.template_includes.clone(),
            py_top_defs: facts.py_top_defs.clone(),
            js_defs: facts.js_defs.clone(),
            py_path_refs: facts.py_path_refs.clone(),
            diagnostics: facts.diagnostics.clone(),
            cache_diagnostics,
        };
        if let Ok(payload) = serde_json::to_vec(&(&key, &cached)) {
            let _ = fs::create_dir_all(&dir);
            let tmp = dir.join(format!("py-facts-{root_key}.json.tmp.{}", std::process::id()));
            if fs::write(&tmp, payload).is_ok() {
                let _ = fs::rename(&tmp, &entry);
            }
        }
        facts
    }

    pub(crate) fn shared_rust(&mut self, fp: &str) -> Arc<RustSource> {
        if let Some(cached) = self.rust.get(fp) {
            return Arc::clone(cached);
        }
        let rs = if self.parse_cache.is_some() {
            self.text_ref(fp);
            self.cached_rust(fp, &self.text[fp])
        } else {
            RustSource::new(self.text_ref(fp))
        };
        let rs = Arc::new(rs);
        self.rust.insert(fp.to_string(), Arc::clone(&rs));
        rs
    }

    fn cached_rust(&self, fp: &str, source: &str) -> RustSource {
        let Some(dir) = &self.parse_cache else { return RustSource::new(source) };
        let path_key = sha256_hex(
            Path::new(fp)
                .canonicalize()
                .unwrap_or_else(|_| PathBuf::from(fp))
                .to_string_lossy()
                .as_bytes(),
        );
        let entry = dir.join(format!("rust-{path_key}.json"));
        static PARSER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            sha256_hex(include_bytes!("parsers/rust_lang.rs"))
        });
        let key = ("rust-rs-1", VERSION, PARSER.as_str(), sha256_hex(source.as_bytes()));
        type Entry<'a> = (
            (&'a str, &'a str, &'a str, String),
            Vec<(String, usize)>,
            Vec<(usize, usize)>,
        );
        if let Ok(bytes) = fs::read(&entry)
            && let Ok((stored, records, pairs)) = serde_json::from_slice::<Entry<'_>>(&bytes)
            && stored == key
            && records.iter().all(|(text, line)| !text.is_empty() && *line > 0)
            && pairs.iter().all(|&(a, b)| a < b && b < records.len())
        {
            let tokens = records.into_iter().map(|(text, line)| RustToken { text, line }).collect();
            return RustSource::from_parts(tokens, pairs.into_iter().collect());
        }
        let rs = RustSource::new(source);
        let records: Vec<_> = rs.tokens.iter().map(|t| (&t.text, t.line)).collect();
        let pairs: Vec<_> = rs.closes.iter().collect();
        let Ok(payload) = serde_json::to_vec(&(key, records, pairs)) else { return rs };
        let _ = fs::create_dir_all(dir);
        let tmp = dir.join(format!("rust-{path_key}.json.tmp.{}", std::process::id()));
        if fs::write(&tmp, payload).is_ok() {
            let _ = fs::rename(&tmp, &entry);
        }
        rs
    }

    pub(crate) fn prepare_rust(&mut self, files: &[String]) {
        if self.parse_cache.is_some() || files.len() < 8 {
            return;
        }
        let workers = std::thread::available_parallelism().map_or(1, usize::from).min(4);
        if workers < 2 {
            return;
        }
        for fp in files {
            self.text_ref(fp);
        }
        let text = &self.text;
        if files.iter().map(|fp| text[fp].len()).sum::<usize>() < 128 * 1024 {
            return;
        }
        let pending: Vec<_> = files.iter().filter(|fp| !self.rust.contains_key(*fp)).collect();
        std::thread::scope(|scope| {
            let mut jobs = Vec::new();
            for chunk in pending.chunks(pending.len().div_ceil(workers).max(1)) {
                let parse = move || {
                    chunk
                        .iter()
                        .map(|&fp| (fp.clone(), Arc::new(RustSource::new(&text[fp]))))
                        .collect::<Vec<_>>()
                };
                if let Ok(job) = std::thread::Builder::new().spawn_scoped(scope, parse) {
                    jobs.push(job);
                }
            }
            for job in jobs {
                self.rust.extend(job.join().expect("Rust parser thread panicked"));
            }
        });
    }

    pub(crate) fn prepare_go(&mut self, files: &[String]) {
        if files.len() < 8 {
            return;
        }
        let workers = std::thread::available_parallelism().map_or(1, usize::from).min(4);
        if workers < 2 {
            return;
        }
        // Keep diagnostics and all downstream fact collection in discovery order.
        for fp in files {
            self.text_ref(fp);
        }
        let text = &self.text;
        if files.iter().map(|fp| text[fp].len()).sum::<usize>() < 128 * 1024 {
            return;
        }
        let pending: Vec<_> = files.iter().filter(|fp| !self.go.contains_key(*fp)).collect();
        std::thread::scope(|scope| {
            let mut jobs = Vec::new();
            for chunk in pending.chunks(pending.len().div_ceil(workers).max(1)) {
                let parse = move || chunk.iter().map(|&fp| {
                    (fp.clone(), Arc::new(GoSource::new(&text[fp])))
                }).collect::<Vec<_>>();
                // Fall back to shared_go's lazy path when threads are unavailable.
                if let Ok(job) = std::thread::Builder::new().spawn_scoped(scope, parse) {
                    jobs.push(job);
                }
            }
            for job in jobs {
                self.go.extend(job.join().expect("Go parser thread panicked"));
            }
        });
    }

    pub fn read_go(&mut self, fp: &str) -> GoSource {
        (*self.shared_go(fp)).clone()
    }

    pub(crate) fn shared_go(&mut self, fp: &str) -> Arc<GoSource> {
        if let Some(cached) = self.go.get(fp) {
            return cached.clone();
        }
        let go = GoSource::new(self.text_ref(fp));
        let go = Arc::new(go);
        self.go.insert(fp.to_string(), Arc::clone(&go));
        go
    }

    pub fn get_js_spans(&self, fp: &str) -> Option<Vec<(usize, usize, String)>> {
        self.js_spans.get(fp).cloned()
    }

    pub fn set_js_spans(&mut self, fp: &str, spans: Vec<(usize, usize, String)>) {
        self.js_spans.insert(fp.to_string(), spans);
    }

    pub fn parse_ast(&mut self, fp: &str) -> Option<Arc<PyModule>> {
        if let Some(cached) = self.ast.get(fp) {
            return cached.as_ref().map(Arc::clone);
        }
        self.text_ref(fp);
        let parsed = PyModule::parse(&self.text[fp], fp);
        match parsed {
            Ok(module) => {
                let module = Arc::new(module);
                self.ast.insert(fp.to_string(), Some(Arc::clone(&module)));
                Some(module)
            }
            Err((line, msg)) => {
                self.ast.insert(fp.to_string(), None);
                self.diagnostics.push(Diagnostic {
                    code: "PY001".into(),
                    severity: "warning".into(),
                    message: format!("syntax error: {msg}"),
                    file: fp.to_string(),
                    line,
                    producer: "python_ast".into(),
                });
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fork_with_overrides_isolates_changed_and_excluded_paths() {
        let mut live = FileCache::new(None);
        live.text.insert("a.py".into(), "live_a".into());
        live.text.insert("b.py".into(), "live_b".into());
        live.text.insert("c.py".into(), "live_c".into());
        live.lowercase.insert("a.py".into(), "live_a".into());
        live.lowercase.insert("b.py".into(), "live_b".into());
        live.lowercase.insert("c.py".into(), "live_c".into());

        let mut overrides = HashMap::new();
        overrides.insert("b.py".into(), "old_b".into());
        let excluded: HashSet<String> = ["c.py".into()].into_iter().collect();
        let forked = live.fork_with_overrides(overrides, &excluded);

        assert_eq!(forked.text.get("a.py").map(String::as_str), Some("live_a"));
        assert_eq!(forked.text.get("b.py").map(String::as_str), Some("old_b"));
        assert!(!forked.text.contains_key("c.py"));
        assert!(!forked.lowercase.contains_key("b.py"));
        assert!(!forked.lowercase.contains_key("c.py"));
        assert_eq!(live.text.get("b.py").map(String::as_str), Some("live_b"));
    }
}
