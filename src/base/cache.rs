use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn write_cache_file_atomic(dir: &Path, entry: &Path, stem: &str, payload: &[u8]) {
    let _ = fs::create_dir_all(dir);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("{stem}.tmp.{}.{seq}", std::process::id()));
    if fs::write(&tmp, payload).is_err() || fs::rename(&tmp, entry).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

use crate::constants::VERSION;
use crate::models::{
    ApiCall, ConfigRead, Diagnostic, DiagnosticSeverity, GoCall, LayerFacts, Location,
    ProjectConfig, RouteDef, TemplateInclude, UnresolvedRoute,
};
use crate::parsers::go_lang::GoSource;
use crate::parsers::js_source::{JsSource, Token};
use crate::parsers::oxc_ts::{OxcFileSummary, parse_oxc_summary};
use crate::parsers::py_ast::PyModule;
use crate::parsers::rust_lang::{RustSource, RustToken};

fn hash_hex(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

fn read_file_bytes(fp: &str, source_root: Option<&Path>) -> Result<Vec<u8>, std::io::Error> {
    match source_root {
        Some(root) => crate::discovery::canonical_within_root(Path::new(fp), root)
            .filter(|path| path.is_file())
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "expected a file inside the MCP project root",
                )
            })
            .and_then(fs::read),
        None => fs::read(fp),
    }
}

fn decode_utf8(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
}

fn cached_js_with_key(dir: &Path, path_key: &str, source: &str) -> JsSource {
    let entry = dir.join(format!("js-{path_key}.json"));
    static PARSER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        hash_hex(include_bytes!("../parsers/js_source.rs"))
    });
    let key = ("js-rs-3", VERSION, PARSER.as_str(), hash_hex(source.as_bytes()));
    type Entry<'a> = ((&'a str, &'a str, &'a str, String), Vec<(String, usize, usize)>, Vec<(usize, usize)>);
    let hit = {
        let _p = crate::profile::scope("parse.js_cache_read");
        if let Ok(bytes) = fs::read(&entry)
            && let Ok((stored, records, pairs)) = serde_json::from_slice::<Entry<'_>>(&bytes)
            && stored == key
            && pairs.iter().all(|&(a, b)| a < b && b < records.len())
        {
            let lines: Vec<&str> = source.split('\n').collect();
            let valid = records.iter().all(|(text, line, column)| {
                !text.is_empty()
                    && *line > 0
                    && *line <= lines.len()
                    && *column <= lines[*line - 1].len()
                    && lines[*line - 1].is_char_boundary(*column)
            });
            if valid {
                let tokens = records.into_iter().map(|(text, line, column)| Token { text, line, column }).collect();
                Some(JsSource::from_parts(tokens, pairs.into_iter().collect()))
            } else {
                None
            }
        } else {
            None
        }
    };
    if let Some(js) = hit {
        crate::profile::record("parse.js_cache_hit", 0, 0);
        return js;
    }
    let js = {
        let _p = crate::profile::scope("parse.js_parse");
        JsSource::new(source)
    };
    let _p = crate::profile::scope("parse.js_cache_write");
    let records: Vec<_> = js.tokens.iter().map(|t| (&t.text, t.line, t.column)).collect();
    let pairs: Vec<_> = js.closes.iter().collect();
    let Ok(payload) = serde_json::to_vec(&(key, records, pairs)) else { return js };
    write_cache_file_atomic(dir, &entry, &format!("js-{path_key}.json"), &payload);
    js
}

fn cached_rust_with_key(dir: &Path, path_key: &str, source: &str) -> RustSource {
    let entry = dir.join(format!("rust-{path_key}.json"));
    static PARSER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        hash_hex(include_bytes!("../parsers/rust_lang.rs"))
    });
    let key = ("rust-rs-2", VERSION, PARSER.as_str(), hash_hex(source.as_bytes()));
    type Entry<'a> = (
        (&'a str, &'a str, &'a str, String),
        Vec<(String, usize)>,
        Vec<(usize, usize)>,
    );
    let hit = {
        let _p = crate::profile::scope("parse.rust_cache_read");
        let total_lines = source.split('\n').count();
        if let Ok(bytes) = fs::read(&entry)
            && let Ok((stored, records, pairs)) = serde_json::from_slice::<Entry<'_>>(&bytes)
            && stored == key
            && records
                .iter()
                .all(|(text, line)| !text.is_empty() && *line > 0 && *line <= total_lines)
            && pairs.iter().all(|&(a, b)| a < b && b < records.len())
        {
            let tokens = records.into_iter().map(|(text, line)| RustToken { text, line }).collect();
            Some(RustSource::from_parts(tokens, pairs.into_iter().collect()))
        } else {
            None
        }
    };
    if let Some(rs) = hit {
        return rs;
    }
    let rs = {
        let _p = crate::profile::scope("parse.rust_parse");
        RustSource::new(source)
    };
    let _p = crate::profile::scope("parse.rust_cache_write");
    let records: Vec<_> = rs.tokens.iter().map(|t| (&t.text, t.line)).collect();
    let pairs: Vec<_> = rs.closes.iter().collect();
    let Ok(payload) = serde_json::to_vec(&(key, records, pairs)) else { return rs };
    write_cache_file_atomic(dir, &entry, &format!("rust-{path_key}.json"), &payload);
    rs
}

const OXC_PARSER_VERSION: &str = "oxc-summary-rs-1";

fn cached_oxc_with_key(dir: &Path, path_key: &str, source: &str, fp: &str) -> Option<OxcFileSummary> {
    let entry = dir.join(format!("oxc-{path_key}.json"));
    static PARSER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        hash_hex(include_bytes!("../parsers/oxc_ts.rs"))
    });
    let ext = fp.rsplit('.').next().unwrap_or("");
    let key = (OXC_PARSER_VERSION, VERSION, PARSER.as_str(), ext, hash_hex(source.as_bytes()));
    type Entry<'a> = ((&'a str, &'a str, &'a str, &'a str, String), Option<OxcFileSummary>);
    let hit = {
        let _p = crate::profile::scope("parse.oxc_cache_read");
        let total_lines = source.split('\n').count();
        if let Ok(bytes) = fs::read(&entry)
            && let Ok((stored, summary_opt)) = serde_json::from_slice::<Entry<'_>>(&bytes)
            && stored == key
        {
            let valid = match &summary_opt {
                None => true,
                Some(s) => {
                    s.env_hits
                        .iter()
                        .all(|h| !h.key.is_empty() && h.line > 0 && h.line <= total_lines)
                        && s.fn_spans.iter().all(|(start, end, name)| {
                            *start > 0 && *start <= *end && *end <= total_lines && !name.is_empty()
                        })
                }
            };
            valid.then_some(summary_opt)
        } else {
            None
        }
    };
    if let Some(cached) = hit {
        crate::profile::record("parse.oxc_cache_hit", 0, 0);
        return cached;
    }
    let summary = {
        let _p = crate::profile::scope("parse.oxc_parse");
        parse_oxc_summary(source, fp)
    };
    let _p = crate::profile::scope("parse.oxc_cache_write");
    if let Ok(payload) = serde_json::to_vec(&(&key, &summary)) {
        write_cache_file_atomic(dir, &entry, &format!("oxc-{path_key}.json"), &payload);
    }
    summary
}

pub struct FileCache {
    parse_cache: Option<PathBuf>,
    source_root: Option<PathBuf>,
    text: HashMap<String, String>,
    lowercase: HashMap<String, String>,
    lines: HashMap<String, Arc<[String]>>,
    js: HashMap<String, Arc<JsSource>>,
    js_spans: HashMap<String, Vec<(usize, usize, String)>>,
    oxc: HashMap<String, Option<Arc<OxcFileSummary>>>,
    ast: HashMap<String, Option<Arc<PyModule>>>,
    go: HashMap<String, Arc<GoSource>>,
    rust: HashMap<String, Arc<RustSource>>,
    canonical_keys: HashMap<String, String>,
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
            oxc: HashMap::new(),
            ast: HashMap::new(),
            go: HashMap::new(),
            rust: HashMap::new(),
            canonical_keys: HashMap::new(),
            diagnostics: Vec::new(),
        }
    }

    fn canonical_path_key(&mut self, fp: &str) -> String {
        if let Some(k) = self.canonical_keys.get(fp) {
            return k.clone();
        }
        let k = hash_hex(
            Path::new(fp)
                .canonicalize()
                .unwrap_or_else(|_| PathBuf::from(fp))
                .to_string_lossy()
                .as_bytes(),
        );
        self.canonical_keys.insert(fp.to_string(), k.clone());
        k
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
        let oxc = self
            .oxc
            .iter()
            .filter(|(k, _)| keep(k))
            .map(|(k, v)| (k.clone(), v.as_ref().map(Arc::clone)))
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
            oxc,
            ast,
            go,
            rust,
            canonical_keys: HashMap::new(),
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
        self.oxc.clear();
        self.ast.clear();
        self.go.clear();
        self.rust.clear();
        self.diagnostics.clear();
    }

    pub fn read_text(&mut self, fp: &str) -> String {
        self.text_ref(fp).to_owned()
    }

    pub(crate) fn loaded_text(&self, fp: &str) -> Option<&str> {
        self.text.get(fp).map(String::as_str)
    }

    pub(crate) fn text_ref(&mut self, fp: &str) -> &str {
        if self.text.contains_key(fp) {
            return &self.text[fp];
        }
        let prof_start = crate::profile::enabled().then(std::time::Instant::now);
        let read = read_file_bytes(fp, self.source_root());
        let mut bytes_len = 0u64;
        let text = match read {
            Ok(bytes) => {
                bytes_len = bytes.len() as u64;
                decode_utf8(bytes)
            }
            Err(exc) => {
                self.diagnostics.push(Diagnostic {
                    code: "IO001".into(),
                    severity: DiagnosticSeverity::Warning,
                    message: format!("cannot read file: {exc}"),
                    file: fp.to_string(),
                    line: 0,
                    producer: "file_cache".into(),
                });
                String::new()
            }
        };
        if let Some(t0) = prof_start {
            crate::profile::record("cache.file_read", t0.elapsed().as_nanos(), bytes_len);
        }
        self.text.entry(fp.to_owned()).or_insert(text)
    }

    pub(crate) fn prepare_texts(&mut self, files: &[String]) {
        let mut seen = HashSet::new();
        let pending: Vec<String> = files
            .iter()
            .filter(|fp| !self.text.contains_key(fp.as_str()) && seen.insert(fp.as_str()))
            .cloned()
            .collect();
        if pending.len() < 16 {
            return;
        }
        let prof_start = crate::profile::enabled().then(std::time::Instant::now);
        let source_root = self.source_root();
        type PrefetchResult = (String, Result<(String, u64), std::io::Error>);
        let results: Vec<PrefetchResult> = pending
            .par_iter()
            .map(|fp| {
                let res = read_file_bytes(fp, source_root).map(|bytes| {
                    let len = bytes.len() as u64;
                    (decode_utf8(bytes), len)
                });
                (fp.clone(), res)
            })
            .collect();
        let mut total_bytes = 0u64;
        for (fp, res) in results {
            match res {
                Ok((text, len)) => {
                    total_bytes += len;
                    self.text.insert(fp, text);
                }
                Err(exc) => {
                    self.diagnostics.push(Diagnostic {
                        code: "IO001".into(),
                        severity: DiagnosticSeverity::Warning,
                        message: format!("cannot read file: {exc}"),
                        file: fp.clone(),
                        line: 0,
                        producer: "file_cache".into(),
                    });
                    self.text.insert(fp, String::new());
                }
            }
        }
        if let Some(t0) = prof_start {
            crate::profile::record("cache.file_read", t0.elapsed().as_nanos(), total_bytes);
        }
    }

    pub(crate) fn lowercase_text(&mut self, fp: &str) -> &str {
        if !self.lowercase.contains_key(fp) {
            let text = self.text_ref(fp);
            let _p = crate::profile::scope("cache.lowercase");
            let lower = text.to_lowercase();
            self.lowercase.insert(fp.to_owned(), lower);
        }
        &self.lowercase[fp]
    }

    pub(crate) fn shared_lines(&mut self, fp: &str) -> Arc<[String]> {
        if let Some(cached) = self.lines.get(fp) {
            return Arc::clone(cached);
        }
        let text = self.text_ref(fp);
        let _p = crate::profile::scope("cache.split_lines");
        let lines: Arc<[String]> = text.lines().map(|s| s.to_string()).collect();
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
        let js = if let Some(dir) = self.parse_cache.clone() {
            self.text_ref(fp);
            let pk = self.canonical_path_key(fp);
            cached_js_with_key(&dir, &pk, &self.text[fp])
        } else {
            let text = self.text_ref(fp);
            let _p = crate::profile::scope("parse.js");
            JsSource::new(text)
        };
        let js = Arc::new(js);
        self.js.insert(fp.to_string(), Arc::clone(&js));
        js
    }

    pub(crate) fn prepare_js(&mut self, files: &[String]) {
        let mut seen = HashSet::new();
        let pending: Vec<String> = files
            .iter()
            .filter(|fp| !self.js.contains_key(fp.as_str()) && seen.insert(fp.as_str()))
            .cloned()
            .collect();
        if pending.len() < 4 {
            return;
        }
        self.prepare_texts(&pending);
        for fp in &pending {
            self.text_ref(fp);
        }
        let text = &self.text;
        if pending.iter().map(|fp| text[fp].len()).sum::<usize>() < 64 * 1024 {
            return;
        }
        let _p = crate::profile::scope("parse.js_prepare");
        if let Some(dir) = self.parse_cache.clone() {
            let path_keys: Vec<(String, String)> = pending
                .iter()
                .map(|fp| (fp.clone(), self.canonical_path_key(fp)))
                .collect();
            let text = &self.text;
            let parsed: Vec<(String, Arc<JsSource>)> = path_keys
                .par_iter()
                .map(|(fp, pk)| (fp.clone(), Arc::new(cached_js_with_key(&dir, pk, &text[fp]))))
                .collect();
            self.js.extend(parsed);
        } else {
            let parsed: Vec<(String, Arc<JsSource>)> = pending
                .par_iter()
                .map(|fp| (fp.clone(), Arc::new(JsSource::new(&text[fp]))))
                .collect();
            self.js.extend(parsed);
        }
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
            let mut hasher = blake3::Hasher::new();
            hasher.update(include_bytes!("../parsers/python.rs"));
            hasher.update(b"\0");
            hasher.update(include_bytes!("../parsers/py_ast.rs"));
            hasher.update(b"\0");
            hasher.update(include_bytes!("../frameworks/fastapi.rs"));
            hasher.update(b"\0");
            hasher.update(include_bytes!("../frameworks/common.rs"));
            hasher.update(b"\0");
            hasher.update(include_bytes!("../frameworks/flask.rs"));
            hasher.update(b"\0");
            hasher.update(include_bytes!("../frameworks/django.rs"));
            hasher.update(b"\0");
            hasher.update(include_bytes!("models.rs"));
            hasher.finalize().to_hex().to_string()
        });

        #[derive(serde::Deserialize)]
        struct CachedFacts {
            routes: Vec<RouteDef>,
            unresolved_routes: Vec<UnresolvedRoute>,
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
            config_reads: HashMap<String, Vec<ConfigRead>>,
            config_strict_reads: Vec<String>,
            config_ui: HashMap<String, Vec<Location>>,
            config_used_keys: Vec<String>,
            config_typo_candidates: HashMap<String, Vec<Location>>,
            template_includes: Vec<TemplateInclude>,
            py_top_defs: HashMap<String, Vec<Location>>,
            js_defs: HashMap<String, Vec<Location>>,
            py_path_refs: Vec<Location>,
            diagnostics: Vec<Diagnostic>,
            cache_diagnostics: Vec<Diagnostic>,
        }

        #[derive(serde::Serialize)]
        struct CachedFactsRef<'a> {
            routes: &'a [RouteDef],
            unresolved_routes: &'a [UnresolvedRoute],
            proxy_prefixes: &'a HashSet<String>,
            api_calls: &'a [ApiCall],
            go_calls: &'a [GoCall],
            dom_defs: &'a HashMap<String, Vec<Location>>,
            dom_refs: &'a HashMap<String, Vec<Location>>,
            event_refs: &'a HashMap<String, Vec<Location>>,
            handler_defs: &'a HashMap<String, Vec<Location>>,
            window_defs: &'a HashMap<String, Vec<Location>>,
            window_used: &'a HashSet<String>,
            env_reads: &'a HashMap<String, Vec<Location>>,
            env_decls: &'a HashMap<String, Vec<Location>>,
            env_sh: &'a HashMap<String, Vec<Location>>,
            config_defs: &'a HashSet<String>,
            config_reads: &'a HashMap<String, Vec<ConfigRead>>,
            config_strict_reads: &'a HashSet<String>,
            config_ui: &'a HashMap<String, Vec<Location>>,
            config_used_keys: &'a HashSet<String>,
            config_typo_candidates: &'a HashMap<String, Vec<Location>>,
            template_includes: &'a [TemplateInclude],
            py_top_defs: &'a HashMap<String, Vec<Location>>,
            js_defs: &'a HashMap<String, Vec<Location>>,
            py_path_refs: &'a [Location],
            diagnostics: &'a [Diagnostic],
            cache_diagnostics: &'a [Diagnostic],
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
        self.prepare_texts(&sorted_files);
        {
            let _p = crate::profile::scope("cache.py_facts_hash");
            for fp in &sorted_files {
                let rel = crate::discovery::rel_path(fp, root);
                let h = hash_hex(self.text_ref(fp).as_bytes());
                file_hashes.push((rel, h));
            }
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
        let root_key = hash_hex(format!("{}|{parser_mode}", root_canon.to_string_lossy()).as_bytes());
        let entry = dir.join(format!("py-facts-{root_key}.json"));
        let key = (
            "py-facts-rs-4",
            VERSION,
            PY_PARSER.as_str(),
            parser_mode,
            hash_hex(cfg_key.as_bytes()),
            file_hashes,
        );

        type CacheEntry<'a> = (
            (&'a str, &'a str, &'a str, &'a str, String, Vec<(String, String)>),
            CachedFacts,
        );
        let cached_hit = {
            let _p = crate::profile::scope("cache.py_facts_read");
            if let Ok(bytes) = fs::read(&entry)
                && let Ok((stored_key, cached)) = serde_json::from_slice::<CacheEntry<'_>>(&bytes)
                && stored_key == key
            {
                Some(cached)
            } else {
                None
            }
        };
        if let Some(cached) = cached_hit {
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
        let cache_diagnostics = &self.diagnostics[diag_start..];
        let cached = CachedFactsRef {
            routes: &facts.routes,
            unresolved_routes: &facts.unresolved_routes,
            proxy_prefixes: &facts.proxy_prefixes,
            api_calls: &facts.api_calls,
            go_calls: &facts.go_calls,
            dom_defs: &facts.dom_defs,
            dom_refs: &facts.dom_refs,
            event_refs: &facts.event_refs,
            handler_defs: &facts.handler_defs,
            window_defs: &facts.window_defs,
            window_used: &facts.window_used,
            env_reads: &facts.env_reads,
            env_decls: &facts.env_decls,
            env_sh: &facts.env_sh,
            config_defs: &facts.config_defs,
            config_reads: &facts.config_reads,
            config_strict_reads: &facts.config_strict_reads,
            config_ui: &facts.config_ui,
            config_used_keys: &facts.config_used_keys,
            config_typo_candidates: &facts.config_typo_candidates,
            template_includes: &facts.template_includes,
            py_top_defs: &facts.py_top_defs,
            js_defs: &facts.js_defs,
            py_path_refs: &facts.py_path_refs,
            diagnostics: &facts.diagnostics,
            cache_diagnostics,
        };
        {
            let _p = crate::profile::scope("cache.py_facts_write");
            if let Ok(payload) = serde_json::to_vec(&(&key, &cached)) {
                write_cache_file_atomic(&dir, &entry, &format!("py-facts-{root_key}.json"), &payload);
            }
        }
        facts
    }

    pub fn shared_oxc(&mut self, fp: &str) -> Option<Arc<OxcFileSummary>> {
        if let Some(cached) = self.oxc.get(fp) {
            return cached.as_ref().map(Arc::clone);
        }
        let summary = if let Some(dir) = self.parse_cache.clone() {
            self.text_ref(fp);
            let pk = self.canonical_path_key(fp);
            cached_oxc_with_key(&dir, &pk, &self.text[fp], fp)
        } else {
            let text = self.text_ref(fp);
            let _p = crate::profile::scope("parse.oxc");
            parse_oxc_summary(text, fp)
        };
        let arc = summary.map(Arc::new);
        self.oxc.insert(fp.to_string(), arc.as_ref().map(Arc::clone));
        arc
    }

    #[allow(dead_code)]
    pub(crate) fn prepare_oxc(&mut self, files: &[String]) {
        if files.len() < 8 {
            return;
        }
        let mut seen = HashSet::new();
        let pending: Vec<String> = files
            .iter()
            .filter(|fp| !self.oxc.contains_key(fp.as_str()) && seen.insert(fp.as_str()))
            .cloned()
            .collect();
        if pending.len() < 8 {
            return;
        }
        self.prepare_texts(&pending);
        for fp in &pending {
            self.text_ref(fp);
        }
        let _p = crate::profile::scope("parse.oxc_prepare");
        if let Some(dir) = self.parse_cache.clone() {
            let path_keys: Vec<(String, String)> = pending
                .iter()
                .map(|fp| (fp.clone(), self.canonical_path_key(fp)))
                .collect();
            let text = &self.text;
            let parsed: Vec<(String, Option<Arc<OxcFileSummary>>)> = path_keys
                .par_iter()
                .map(|(fp, pk)| {
                    (fp.clone(), cached_oxc_with_key(&dir, pk, &text[fp], fp).map(Arc::new))
                })
                .collect();
            self.oxc.extend(parsed);
        } else {
            let text = &self.text;
            let parsed: Vec<(String, Option<Arc<OxcFileSummary>>)> = pending
                .par_iter()
                .map(|fp| (fp.clone(), parse_oxc_summary(&text[fp], fp).map(Arc::new)))
                .collect();
            self.oxc.extend(parsed);
        }
    }

    pub(crate) fn shared_rust(&mut self, fp: &str) -> Arc<RustSource> {
        if let Some(cached) = self.rust.get(fp) {
            return Arc::clone(cached);
        }
        let rs = if let Some(dir) = self.parse_cache.clone() {
            self.text_ref(fp);
            let pk = self.canonical_path_key(fp);
            cached_rust_with_key(&dir, &pk, &self.text[fp])
        } else {
            let text = self.text_ref(fp);
            let _p = crate::profile::scope("parse.rust");
            RustSource::new(text)
        };
        let rs = Arc::new(rs);
        self.rust.insert(fp.to_string(), Arc::clone(&rs));
        rs
    }

    pub(crate) fn prepare_rust(&mut self, files: &[String]) {
        if files.len() < 4 {
            return;
        }
        let mut seen = HashSet::new();
        let pending: Vec<String> = files
            .iter()
            .filter(|fp| !self.rust.contains_key(fp.as_str()) && seen.insert(fp.as_str()))
            .cloned()
            .collect();
        if pending.len() < 4 {
            return;
        }
        self.prepare_texts(&pending);
        for fp in &pending {
            self.text_ref(fp);
        }
        let text = &self.text;
        if pending.iter().map(|fp| text[fp].len()).sum::<usize>() < 64 * 1024 {
            return;
        }
        let _p = crate::profile::scope("parse.rust_prepare");
        if let Some(dir) = self.parse_cache.clone() {
            let path_keys: Vec<(String, String)> = pending
                .iter()
                .map(|fp| (fp.clone(), self.canonical_path_key(fp)))
                .collect();
            let text = &self.text;
            let parsed: Vec<(String, Arc<RustSource>)> = path_keys
                .par_iter()
                .map(|(fp, pk)| (fp.clone(), Arc::new(cached_rust_with_key(&dir, pk, &text[fp]))))
                .collect();
            self.rust.extend(parsed);
        } else {
            let parsed: Vec<(String, Arc<RustSource>)> = pending
                .par_iter()
                .map(|fp| (fp.clone(), Arc::new(RustSource::new(&text[fp]))))
                .collect();
            self.rust.extend(parsed);
        }
    }

    pub(crate) fn prepare_go(&mut self, files: &[String]) {
        if files.len() < 4 {
            return;
        }
        let mut seen = HashSet::new();
        let pending: Vec<String> = files
            .iter()
            .filter(|fp| !self.go.contains_key(fp.as_str()) && seen.insert(fp.as_str()))
            .cloned()
            .collect();
        if pending.len() < 4 {
            return;
        }
        // Keep diagnostics and all downstream fact collection in discovery order.
        self.prepare_texts(&pending);
        for fp in &pending {
            self.text_ref(fp);
        }
        let text = &self.text;
        if pending.iter().map(|fp| text[fp].len()).sum::<usize>() < 64 * 1024 {
            return;
        }
        let _p = crate::profile::scope("parse.go_prepare");
        let parsed: Vec<(String, Arc<GoSource>)> = pending
            .par_iter()
            .map(|fp| (fp.clone(), Arc::new(GoSource::new(&text[fp]))))
            .collect();
        self.go.extend(parsed);
    }

    pub(crate) fn prepare_py_ast(&mut self, files: &[String]) {
        let mut seen = HashSet::new();
        let pending: Vec<String> = files
            .iter()
            .filter(|fp| !self.ast.contains_key(fp.as_str()) && seen.insert(fp.as_str()))
            .cloned()
            .collect();
        if pending.len() < 4 {
            return;
        }
        self.prepare_texts(&pending);
        for fp in &pending {
            self.text_ref(fp);
        }
        let text = &self.text;
        if pending.iter().map(|fp| text[fp].len()).sum::<usize>() < 16 * 1024 {
            return;
        }
        let _p = crate::profile::scope("parse.py_ast_prepare");
        type ParsedPyAst = (String, Result<PyModule, (usize, String)>);
        let parsed: Vec<ParsedPyAst> = pending
            .par_iter()
            .map(|fp| (fp.clone(), PyModule::parse(&text[fp], fp)))
            .collect();
        for (fp, res) in parsed {
            match res {
                Ok(module) => {
                    self.ast.insert(fp, Some(Arc::new(module)));
                }
                Err((line, msg)) => {
                    self.ast.insert(fp.clone(), None);
                    self.diagnostics.push(Diagnostic {
                        code: "PY001".into(),
                        severity: DiagnosticSeverity::Warning,
                        message: format!("syntax error: {msg}"),
                        file: fp,
                        line,
                        producer: "python_ast".into(),
                    });
                }
            }
        }
    }

    pub fn read_go(&mut self, fp: &str) -> GoSource {
        (*self.shared_go(fp)).clone()
    }

    pub(crate) fn shared_go(&mut self, fp: &str) -> Arc<GoSource> {
        if let Some(cached) = self.go.get(fp) {
            return cached.clone();
        }
        let text = self.text_ref(fp);
        let _p = crate::profile::scope("parse.go");
        let go = GoSource::new(text);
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
        let parsed = {
            let _p = crate::profile::scope("parse.py_ast");
            PyModule::parse(&self.text[fp], fp)
        };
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
                    severity: DiagnosticSeverity::Warning,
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

    #[test]
    fn shared_oxc_parse_cache_cold_warm_edited_corrupt() {
        let dir = std::env::temp_dir().join(format!("codemap-lint-oxc-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let fp = dir.join("app.ts");
        let fp_s = fp.to_string_lossy().into_owned();
        let cache_dir = dir.join(".codemap-cache");

        // Cold
        fs::write(&fp, "import { Hono } from 'hono';\nconst a = process.env.API_KEY;\n").unwrap();
        let mut c1 = FileCache::new(Some(cache_dir.clone()));
        let s1 = c1.shared_oxc(&fp_s).expect("cold parse");
        assert_eq!(s1.imports, vec!["hono"]);
        assert_eq!(s1.env_hits.len(), 1);
        assert_eq!(s1.env_hits[0].key, "API_KEY");

        // Warm
        let pk = c1.canonical_path_key(&fp_s);
        let cache_file = cache_dir.join(format!("oxc-{pk}.json"));
        assert!(cache_file.is_file(), "expected oxc cache file");
        let mut c2 = FileCache::new(Some(cache_dir.clone()));
        let s2 = c2.shared_oxc(&fp_s).expect("warm parse");
        assert_eq!(s1, s2);

        // Corrupt
        fs::write(&cache_file, b"{not valid json").unwrap();
        let mut c3 = FileCache::new(Some(cache_dir.clone()));
        let s3 = c3.shared_oxc(&fp_s).expect("corrupt recovery");
        assert_eq!(s1, s3);

        // Edited
        fs::write(&fp, "const b = process.env.OTHER;\n").unwrap();
        let mut c4 = FileCache::new(Some(cache_dir));
        let s4 = c4.shared_oxc(&fp_s).expect("edited parse");
        assert!(s4.imports.is_empty());
        assert_eq!(s4.env_hits[0].key, "OTHER");

        let _ = fs::remove_dir_all(&dir);
    }
}
