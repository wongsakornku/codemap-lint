use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use crate::constants::{DEFAULT_API_PREFIXES, DEFAULT_MAX_FILE_BYTES, DEFAULT_OUTPUT_LIMIT};

#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ConfidenceLevel {
    Low,
    Medium,
    #[default]
    High,
}

impl ConfidenceLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            ConfidenceLevel::Low => "low",
            ConfidenceLevel::Medium => "medium",
            ConfidenceLevel::High => "high",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        if s.eq_ignore_ascii_case("high") {
            ConfidenceLevel::High
        } else if s.eq_ignore_ascii_case("medium") {
            ConfidenceLevel::Medium
        } else {
            ConfidenceLevel::Low
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticSeverity {
    Info,
    Warning,
    Error,
}

impl DiagnosticSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            DiagnosticSeverity::Info => "info",
            DiagnosticSeverity::Warning => "warning",
            DiagnosticSeverity::Error => "error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: String,
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub file: String,
    pub line: usize,
    pub producer: String,
}

impl Diagnostic {
    pub fn new(code: &str, severity: DiagnosticSeverity, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            severity,
            message: message.into(),
            file: String::new(),
            line: 0,
            producer: String::new(),
        }
    }

    pub fn to_value(&self) -> Value {
        let mut out = json!({
            "code": self.code,
            "severity": self.severity.as_str(),
            "message": self.message,
        });
        if !self.file.is_empty() {
            out["file"] = json!(self.file);
        }
        if self.line > 0 {
            out["line"] = json!(self.line);
        }
        if !self.producer.is_empty() {
            out["producer"] = json!(self.producer);
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Location {
    pub file: String,
    pub line: usize,
    pub enclosing_fn: String,
}

impl Location {
    pub fn new(file: impl Into<String>, line: usize) -> Self {
        Self {
            file: file.into(),
            line,
            enclosing_fn: String::new(),
        }
    }

    pub fn to_value(&self) -> Value {
        let mut out = json!({"file": self.file, "line": self.line});
        if !self.enclosing_fn.is_empty() {
            out["fn"] = json!(self.enclosing_fn);
        }
        out
    }
}

#[derive(Clone, Debug)]
pub struct OutlineItem {
    pub kind: String,
    pub name: String,
    pub start_line: usize,
    pub end_line: usize,
    pub extra: String,
    pub suspend: bool,
    pub operators: Vec<Value>,
    pub signature: String,
    pub doc: String,
    pub emits: Vec<String>,
}

impl OutlineItem {
    pub fn new(kind: &str, name: impl Into<String>, start_line: usize, end_line: usize) -> Self {
        Self {
            kind: kind.to_string(),
            name: name.into(),
            start_line,
            end_line,
            extra: String::new(),
            suspend: false,
            operators: Vec::new(),
            signature: String::new(),
            doc: String::new(),
            emits: Vec::new(),
        }
    }

    pub fn lines(&self) -> String {
        if self.end_line > self.start_line {
            format!("{}-{}", self.start_line, self.end_line)
        } else {
            self.start_line.to_string()
        }
    }

    pub fn to_value(&self) -> Value {
        let mut out = json!({
            "kind": self.kind,
            "name": self.name,
            "lines": self.lines(),
        });
        if self.suspend {
            out["suspend"] = json!(true);
        }
        if !self.operators.is_empty() {
            out["operators"] = json!(self.operators);
        }
        if !self.extra.is_empty() {
            out["route"] = json!(self.extra);
        }
        if !self.signature.is_empty() {
            out["signature"] = json!(self.signature);
        }
        if !self.doc.is_empty() {
            out["doc"] = json!(self.doc);
        }
        if !self.emits.is_empty() {
            out["emits"] = json!(self.emits);
        }
        out
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RouteDef {
    pub method: String,
    pub path: String,
    pub norm: String,
    pub file: String,
    pub line: usize,
    pub service: String,
    pub mount_unresolved: bool,
    pub handler: String,
    pub accept: String,
    pub order: i64,
    pub handler_line: usize,
    pub handler_end_line: usize,
    pub confidence: ConfidenceLevel,
    pub go_handler: String,
}

impl RouteDef {
    pub fn new(
        method: impl Into<String>,
        path: impl Into<String>,
        norm: impl Into<String>,
        file: impl Into<String>,
        line: usize,
    ) -> Self {
        Self {
            method: method.into(),
            path: path.into(),
            norm: norm.into(),
            file: file.into(),
            line,
            service: String::new(),
            mount_unresolved: false,
            handler: String::new(),
            accept: String::new(),
            order: 0,
            handler_line: 0,
            handler_end_line: 0,
            confidence: ConfidenceLevel::High,
            go_handler: String::new(),
        }
    }

    pub fn to_value(&self) -> Value {
        let mut out = json!({
            "method": self.method,
            "path": self.path,
            "norm": self.norm,
            "file": self.file,
            "line": self.line,
        });
        if !self.service.is_empty() {
            out["service"] = json!(self.service);
        }
        if !self.accept.is_empty() {
            out["accept"] = json!(self.accept);
        }
        if self.order != 0 {
            out["order"] = json!(self.order);
        }
        if !self.handler.is_empty() {
            out["handler"] = json!(self.handler);
        }
        if self.handler_line != 0 {
            out["handler_line"] = json!(self.handler_line);
        }
        if self.mount_unresolved {
            out["mount_unresolved"] = json!(true);
        }
        if self.confidence != ConfidenceLevel::High {
            out["confidence"] = json!(self.confidence.as_str());
        }
        out
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ApiCall {
    pub raw: String,
    pub norm: String,
    pub method: Option<String>,
    pub file: String,
    pub line: usize,
    pub via: String,
    pub enclosing_fn: String,
    pub is_relative: bool,
    pub dynamic: bool,
    pub host: String,
    pub origin_dynamic: bool,
    pub wrapper: String,
    pub unresolved_arguments: Vec<String>,
    pub confidence: ConfidenceLevel,
}

impl ApiCall {
    pub fn new(
        raw: impl Into<String>,
        norm: impl Into<String>,
        file: impl Into<String>,
        line: usize,
        via: impl Into<String>,
    ) -> Self {
        Self {
            raw: raw.into(),
            norm: norm.into(),
            method: None,
            file: file.into(),
            line,
            via: via.into(),
            enclosing_fn: String::new(),
            is_relative: true,
            dynamic: false,
            host: String::new(),
            origin_dynamic: false,
            wrapper: String::new(),
            unresolved_arguments: Vec::new(),
            confidence: ConfidenceLevel::High,
        }
    }

    pub fn effective_confidence(&self) -> ConfidenceLevel {
        if matches!(
            self.confidence,
            ConfidenceLevel::Low | ConfidenceLevel::Medium
        ) {
            return self.confidence;
        }
        if self.origin_dynamic || !self.unresolved_arguments.is_empty() {
            return ConfidenceLevel::Low;
        }
        if self.dynamic
            || self.via == "ref"
            || self.via == "path_ref"
            || self.norm.contains("{}")
            || self.norm.contains("{*")
        {
            return ConfidenceLevel::Medium;
        }
        ConfidenceLevel::High
    }

    pub fn to_value(&self) -> Value {
        let mut out = json!({
            "file": self.file,
            "line": self.line,
            "raw": self.raw,
            "norm": self.norm,
            "via": self.via,
            "confidence": self.effective_confidence().as_str(),
        });
        if let Some(method) = &self.method {
            out["method"] = json!(method);
        }
        if !self.host.is_empty() {
            out["host"] = json!(self.host);
        }
        if self.origin_dynamic {
            out["origin_dynamic"] = json!(true);
        }
        if self.dynamic {
            out["dynamic"] = json!(true);
        }
        if !self.enclosing_fn.is_empty() {
            out["fn"] = json!(self.enclosing_fn);
        }
        if !self.wrapper.is_empty() {
            out["wrapper"] = json!(self.wrapper);
        }
        if !self.unresolved_arguments.is_empty() {
            out["unresolved_arguments"] = json!(self.unresolved_arguments);
        }
        out
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GoCall {
    pub source: String,
    pub target: String,
    pub site: Location,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnresolvedRoute {
    pub file: String,
    pub line: usize,
    #[serde(rename = "fn")]
    pub enclosing_fn: String,
    pub expressions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateInclude {
    pub name: String,
    pub file: String,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigRead {
    pub file: String,
    pub line: usize,
    #[serde(rename = "fn", default, skip_serializing_if = "Option::is_none")]
    pub enclosing_fn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MavenEntry {
    pub kind: String,
    pub name: String,
    pub file: String,
    pub line: usize,
    pub group: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub source_roots: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebClientCall {
    pub method: String,
    pub template: String,
    pub file: String,
    pub line: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub query_keys: Vec<String>,
    pub uri: String,
}

#[derive(Clone, Debug, Default)]
pub struct LayerFacts {
    pub routes: Vec<RouteDef>,
    pub maven: Vec<MavenEntry>,
    pub webclient: Vec<WebClientCall>,
    pub unresolved_routes: Vec<UnresolvedRoute>,
    pub proxy_prefixes: HashSet<String>,
    pub api_calls: Vec<ApiCall>,
    pub go_definitions: HashMap<String, Vec<Location>>,
    pub go_calls: Vec<GoCall>,
    pub dom_defs: HashMap<String, Vec<Location>>,
    pub dom_refs: HashMap<String, Vec<Location>>,
    pub dom_fallback_groups: HashMap<(String, usize), Vec<String>>,
    pub event_refs: HashMap<String, Vec<Location>>,
    pub handler_defs: HashMap<String, Vec<Location>>,
    pub window_defs: HashMap<String, Vec<Location>>,
    pub window_used: HashSet<String>,
    pub env_reads: HashMap<String, Vec<Location>>,
    pub env_decls: HashMap<String, Vec<Location>>,
    pub env_sh: HashMap<String, Vec<Location>>,
    pub config_defs: HashSet<String>,
    pub config_reads: HashMap<String, Vec<ConfigRead>>,
    pub config_strict_reads: HashSet<String>,
    pub config_ui: HashMap<String, Vec<Location>>,
    pub config_used_keys: HashSet<String>,
    pub config_typo_candidates: HashMap<String, Vec<Location>>,
    pub template_includes: Vec<TemplateInclude>,
    pub py_top_defs: HashMap<String, Vec<Location>>,
    pub js_defs: HashMap<String, Vec<Location>>,
    pub py_path_refs: Vec<Location>,
    pub diagnostics: Vec<Diagnostic>,
}

impl LayerFacts {
    pub fn merge(&mut self, other: LayerFacts) {
        self.routes.extend(other.routes);
        self.maven.extend(other.maven);
        self.webclient.extend(other.webclient);
        self.unresolved_routes.extend(other.unresolved_routes);
        self.proxy_prefixes.extend(other.proxy_prefixes);
        self.api_calls.extend(other.api_calls);
        self.go_calls.extend(other.go_calls);
        merge_map(&mut self.go_definitions, other.go_definitions);
        self.template_includes.extend(other.template_includes);
        self.py_path_refs.extend(other.py_path_refs);
        self.diagnostics.extend(other.diagnostics);
        self.window_used.extend(other.window_used);
        self.config_defs.extend(other.config_defs);
        self.config_strict_reads.extend(other.config_strict_reads);
        self.config_used_keys.extend(other.config_used_keys);
        self.dom_fallback_groups.extend(other.dom_fallback_groups);
        merge_map(&mut self.dom_defs, other.dom_defs);
        merge_map(&mut self.dom_refs, other.dom_refs);
        merge_map(&mut self.event_refs, other.event_refs);
        merge_map(&mut self.handler_defs, other.handler_defs);
        merge_map(&mut self.window_defs, other.window_defs);
        merge_map(&mut self.env_reads, other.env_reads);
        merge_map(&mut self.env_decls, other.env_decls);
        merge_map(&mut self.env_sh, other.env_sh);
        merge_map(&mut self.config_reads, other.config_reads);
        merge_map(&mut self.config_ui, other.config_ui);
        merge_map(
            &mut self.config_typo_candidates,
            other.config_typo_candidates,
        );
        merge_map(&mut self.py_top_defs, other.py_top_defs);
        merge_map(&mut self.js_defs, other.js_defs);
    }
}

fn merge_map<T>(target: &mut HashMap<String, Vec<T>>, other: HashMap<String, Vec<T>>) {
    for (k, v) in other {
        target.entry(k).or_default().extend(v);
    }
}

#[derive(Clone, Debug, Default)]
pub struct ServiceConfig {
    pub name: String,
    pub route_files: Vec<String>,
    pub web_files: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SettingsConfig {
    pub sources: Vec<String>,
    pub strict_getters: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DuplicateHelpersConfig {
    pub python: HashMap<String, String>,
    pub js: HashMap<String, Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct DocsConfig {
    pub files: Vec<String>,
    pub ignore_tokens: Vec<String>,
    pub history_patterns: Vec<String>,
}

impl Default for DocsConfig {
    fn default() -> Self {
        Self {
            files: vec![
                "AGENTS.md".into(),
                "CLAUDE.md".into(),
                ".cursorrules".into(),
                "docs/*.md".into(),
                ".claude/skills/**/*.md".into(),
            ],
            ignore_tokens: Vec::new(),
            history_patterns: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct HttpWrapper {
    pub module: String,
    pub symbol: String,
    pub method_arg: usize,
    pub path_arg: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RouteRule {
    pub name: String,
    pub extensions: Vec<String>,
    pub pattern: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub hint: String,
}

#[derive(Clone, Debug)]
pub struct ProjectConfig {
    pub exclude: Vec<String>,
    pub api_prefixes: Vec<String>,
    pub max_file_bytes: u64,
    pub settings: SettingsConfig,
    pub services: Vec<ServiceConfig>,
    pub duplicate_helpers: DuplicateHelpersConfig,
    pub docs: DocsConfig,
    pub baseline: HashMap<String, HashSet<String>>,
    pub external_api: HashMap<String, String>,
    pub output_limit: usize,
    pub http_wrappers: Vec<HttpWrapper>,
    pub route_rules: Vec<RouteRule>,
    pub source: Option<PathBuf>,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            exclude: Vec::new(),
            api_prefixes: DEFAULT_API_PREFIXES.iter().map(|s| s.to_string()).collect(),
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            settings: SettingsConfig::default(),
            services: Vec::new(),
            duplicate_helpers: DuplicateHelpersConfig::default(),
            docs: DocsConfig::default(),
            baseline: HashMap::new(),
            external_api: HashMap::new(),
            output_limit: DEFAULT_OUTPUT_LIMIT,
            http_wrappers: Vec::new(),
            route_rules: Vec::new(),
            source: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DiscoveredFiles {
    pub py_files: Vec<String>,
    pub py_test_files: Vec<String>,
    pub html_files: Vec<String>,
    pub js_files: Vec<String>,
    pub js_non_vendor_files: Vec<String>,
    pub ts_files: Vec<String>,
    pub ts_test_files: Vec<String>,
    pub java_files: Vec<String>,
    pub java_test_files: Vec<String>,
    pub go_files: Vec<String>,
    pub go_test_files: Vec<String>,
    pub rust_files: Vec<String>,
    pub rust_test_files: Vec<String>,
    pub robot_files: Vec<String>,
    pub jsp_files: Vec<String>,
    pub spring_config_files: Vec<String>,
    pub css_files: Vec<String>,
    pub env_files: Vec<String>,
    pub shell_files: Vec<String>,
    pub doc_files: Vec<String>,
    pub other_files: Vec<String>,
    pub all_files: Vec<String>,
    pub skipped_oversized: Vec<String>,
    pub aborted_reason: Option<String>,
}

impl DiscoveredFiles {
    pub fn web_files(&self) -> Vec<String> {
        let mut out = self.html_files.clone();
        out.extend(self.js_files.clone());
        out.extend(self.ts_files.clone());
        out.extend(self.jsp_files.clone());
        out
    }

    pub fn all_test_files(&self) -> Vec<String> {
        let mut out = self.py_test_files.clone();
        out.extend(self.ts_test_files.clone());
        out.extend(self.java_test_files.clone());
        out.extend(self.go_test_files.clone());
        out.extend(self.rust_test_files.clone());
        out
    }
}

pub fn locs_to_values(locs: &[Location]) -> Vec<Value> {
    locs.iter().map(Location::to_value).collect()
}

pub fn map_locs(map: &HashMap<String, Vec<Location>>) -> IndexMap<String, Vec<Value>> {
    let mut keys: Vec<_> = map.keys().cloned().collect();
    keys.sort();
    let mut out = IndexMap::new();
    for k in keys {
        out.insert(k.clone(), locs_to_values(&map[&k]));
    }
    out
}
