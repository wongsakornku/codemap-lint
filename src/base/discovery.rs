use rayon::prelude::*;
use regex::{Regex, RegexSet};
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use crate::constants::{
    CONFIG_FILENAME, DEFAULT_MAX_UNMARKED_FILES, HTML_EXTS, JS_EXTS, JSP_EXTS, PYPROJECT_FILENAME,
    has_ext,
};
use crate::languages::LanguageId;
use crate::models::{DiscoveredFiles, ProjectConfig};

pub const DEFAULT_IGNORED_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    ".venv",
    "venv",
    "env",
    "node_modules",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".nox",
    "dist",
    "build",
    ".next",
    ".nuxt",
    "target",
    "htmlcov",
    ".eggs",
    "graphify-out",
    "coverage",
    ".svelte-kit",
    ".turbo",
    ".parcel-cache",
    ".cache",
    ".vite",
    ".output",
    ".astro",
    "storybook-static",
    ".worktrees",
    ".idea",
    ".gradle",
    ".terraform",
    ".angular",
    ".expo",
    ".yarn",
    ".pnpm-store",
    ".npm",
    ".bun",
    ".hypothesis",
    ".ipynb_checkpoints",
    ".docusaurus",
    "playwright-report",
    "test-results",
    "allure-results",
    "bower_components",
    "Pods",
    "DerivedData",
    ".direnv",
    ".pixi",
    ".conda",
];

const DEFAULT_IGNORED_REL_PREFIXES: &[&str] = &[".claude/worktrees/"];
const VENDOR_JS_SUFFIXES: &[&str] = &[
    ".min.js",
    ".min.mjs",
    ".min.cjs",
    ".production.js",
    ".bundle.js",
    ".chunk.js",
    ".umd.js",
];
const LOCKFILE_NAMES: &[&str] = &[
    "pnpm-lock.yaml",
    "yarn.lock",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "uv.lock",
    "poetry.lock",
    "Cargo.lock",
    "Gemfile.lock",
    "composer.lock",
    "Pipfile.lock",
    "bun.lock",
];
const GENERATED_PY_SUFFIXES: &[&str] = &["_pb2.py", "_pb2_grpc.py"];
const GENERATED_JS_TS_SUFFIXES: &[&str] = &["_pb.js", "_pb.ts"];
const IGNORED_TEMP_SUFFIXES: &[&str] = &[
    ".swp", ".swo", ".orig", ".bak", ".tmp", ".js.map", ".css.map",
];
const MINIFIED_CHECK_MIN_BYTES: u64 = 16 * 1024;
const MINIFIED_LINE_LEN: usize = 2000;
const MINIFIED_PROBE_BYTES: usize = 8192;

fn ignored_dirs() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| DEFAULT_IGNORED_DIRS.iter().copied().collect())
}

fn js_ts_test_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\.(?:test|spec)\.(?:ts|tsx|cts|mts|js|jsx|mjs|cjs)$").unwrap())
}

fn spring_cfg_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^application(?:-[\w.-]+)?\.(?:properties|ya?ml)$").unwrap())
}

fn is_spring_config(name: &str) -> bool {
    name.starts_with("application") && spring_cfg_re().is_match(name)
}

fn is_robot_html(head: &str) -> bool {
    static META_RE: OnceLock<Regex> = OnceLock::new();
    static NAME_RE: OnceLock<Regex> = OnceLock::new();
    static CONTENT_RE: OnceLock<Regex> = OnceLock::new();
    let meta_re = META_RE.get_or_init(|| Regex::new(r"(?is)<meta\b[^>]*>").unwrap());
    let name_re =
        NAME_RE.get_or_init(|| Regex::new(r#"(?i)\bname\s*=\s*["']generator["']"#).unwrap());
    let content_re = CONTENT_RE
        .get_or_init(|| Regex::new(r#"(?i)\bcontent\s*=\s*["']Robot Framework\b"#).unwrap());
    meta_re.find_iter(head).any(|m| {
        let tag = m.as_str();
        name_re.is_match(tag) && content_re.is_match(tag)
    })
}

fn robot_xml_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)<robot\b[^>]*\bgenerator=["']Robot(?: Framework)?\s"#).unwrap()
    })
}

fn sql_backup_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:backup|dump)(?:[_.-].*)?\.sql$|.*\.(?:bak|backup|dump)\.sql$|.*[_-](?:backup|dump)(?:[_-]\d{4}.*)?\.sql$",
        )
        .unwrap()
    })
}

pub fn rel_path(path: &str, root: &Path) -> String {
    let root_s = root.to_string_lossy();
    let prefix = if root_s.ends_with(std::path::MAIN_SEPARATOR) {
        root_s.to_string()
    } else {
        format!("{root_s}{}", std::path::MAIN_SEPARATOR)
    };
    if let Some(rel) = path.strip_prefix(&prefix)
        && !rel.contains("..")
        && !rel.contains("//")
    {
        return rel.replace('\\', "/");
    }
    pathdiff_rel(path, root)
}

fn pathdiff_rel(path: &str, root: &Path) -> String {
    let p = Path::new(path);
    match p.strip_prefix(root) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => {
            let abs = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            let root_abs = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
            abs.strip_prefix(&root_abs)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| path.replace('\\', "/"))
        }
    }
}

pub fn has_project_marker(path: &Path) -> bool {
    path.join(CONFIG_FILENAME).is_file()
        || path.join(PYPROJECT_FILENAME).is_file()
        || path.join(".git").exists()
}

pub fn unsafe_auto_root_reason(root: &Path) -> Option<&'static str> {
    if has_project_marker(root) {
        return None;
    }
    let resolved = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    if resolved.parent().is_none() || resolved.parent() == Some(resolved.as_path()) {
        return Some("filesystem root");
    }
    if let Some(home) = dirs_home() {
        if resolved == home {
            return Some("home directory");
        }
        if home.parent() == Some(resolved.as_path()) {
            return Some("users root directory");
        }
    }
    None
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .and_then(|p| p.canonicalize().ok().or(Some(p)))
}

pub fn find_project_root(start: &Path) -> PathBuf {
    let mut cur = start.canonicalize().unwrap_or_else(|_| start.to_path_buf());
    if cur.is_file() {
        cur = cur.parent().unwrap_or(&cur).to_path_buf();
    }
    let original = cur.clone();
    loop {
        if has_project_marker(&cur) {
            return cur;
        }
        match cur.parent() {
            Some(parent) if parent != cur => cur = parent.to_path_buf(),
            _ => return original,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScanBlock {
    UnsafeRoot(&'static str),
    NestedGit(Vec<String>),
}

impl ScanBlock {
    pub fn message(&self, root: &Path) -> String {
        match self {
            Self::UnsafeRoot(reason) => format!(
                "refusing to scan {reason} ({}) without a project marker (.git, .codemap.toml, pyproject.toml); cd into a project or pass --root <project>",
                root.display()
            ),
            Self::NestedGit(_) => "SKIPPED (multi-repo root; use --root <repo>)".into(),
        }
    }
}

pub fn scan_block_reason(root: &Path) -> Option<ScanBlock> {
    if let Some(reason) = unsafe_auto_root_reason(root) {
        return Some(ScanBlock::UnsafeRoot(reason));
    }
    let nested = find_nested_git_repos(root);
    if nested.is_empty() {
        None
    } else {
        Some(ScanBlock::NestedGit(nested))
    }
}

fn unmarked_discover_limit(root: &Path) -> Option<usize> {
    if has_project_marker(root) {
        return None;
    }
    if let Ok(raw) = std::env::var("CODEMAP_MAX_DISCOVER_FILES")
        && let Ok(limit) = raw.parse::<usize>()
        && limit > 0
    {
        return Some(limit);
    }
    Some(DEFAULT_MAX_UNMARKED_FILES)
}

struct WalkBudget {
    limit: Option<usize>,
    seen: AtomicUsize,
    dirs_seen: AtomicUsize,
    aborted: AtomicBool,
    aborted_dirs: AtomicBool,
}

impl WalkBudget {
    fn new(limit: Option<usize>) -> Self {
        Self {
            limit,
            seen: AtomicUsize::new(0),
            dirs_seen: AtomicUsize::new(0),
            aborted: AtomicBool::new(false),
            aborted_dirs: AtomicBool::new(false),
        }
    }

    fn note_file(&self) -> bool {
        if self.aborted.load(Ordering::Relaxed) {
            return false;
        }
        let Some(limit) = self.limit else {
            return true;
        };
        let seen = self.seen.fetch_add(1, Ordering::Relaxed) + 1;
        if seen > limit {
            self.aborted.store(true, Ordering::Relaxed);
            return false;
        }
        true
    }

    fn note_dir(&self) -> bool {
        if self.aborted.load(Ordering::Relaxed) {
            return false;
        }
        let Some(limit) = self.limit else {
            return true;
        };
        let seen = self.dirs_seen.fetch_add(1, Ordering::Relaxed) + 1;
        if seen > limit {
            self.aborted_dirs.store(true, Ordering::Relaxed);
            self.aborted.store(true, Ordering::Relaxed);
            return false;
        }
        true
    }

    fn aborted(&self) -> bool {
        self.aborted.load(Ordering::Relaxed)
    }

    fn aborted_label(&self) -> &'static str {
        if self.aborted_dirs.load(Ordering::Relaxed) {
            "directories"
        } else {
            "files"
        }
    }
}

pub fn find_nested_git_repos(root: &Path) -> Vec<String> {
    if has_project_marker(root) {
        return Vec::new();
    }
    let mut repos = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if ignored_dirs().contains(name.as_str()) || name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() && path.join(".git").exists() {
            repos.push(name);
        }
    }
    repos.sort();
    if repos.len() >= 2 { repos } else { Vec::new() }
}

fn read_head(path: &Path, limit: usize) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity(limit.min(8192));
    file.take(limit as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

pub fn is_worktree_rel(path_rel: &str) -> bool {
    let mut prev_dot = false;
    for part in path_rel.split(['/', '\\']) {
        if part == ".worktrees" || (prev_dot && part == "worktrees") {
            return true;
        }
        prev_dot = part.starts_with('.');
    }
    false
}

fn glob_to_regex_str(pattern: &str) -> String {
    let mut out = String::from("^");
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '*' {
            if i + 1 < chars.len() && chars[i + 1] == '*' {
                if i + 2 < chars.len() && chars[i + 2] == '/' {
                    out.push_str("(?:.+/)?");
                    i += 3;
                    continue;
                }
                out.push_str(".*");
                i += 2;
                continue;
            }
            out.push_str("[^/]*");
        } else if ch == '?' {
            out.push_str("[^/]");
        } else if ch == '[' {
            if let Some(j) = chars[i + 1..]
                .iter()
                .position(|c| *c == ']')
                .map(|p| p + i + 1)
            {
                let mut cls: String = chars[i + 1..j].iter().collect();
                if cls.starts_with('!') {
                    cls = format!("^{}", &cls[1..]);
                }
                out.push('[');
                out.push_str(&cls);
                out.push(']');
                i = j;
            } else {
                out.push_str(&regex::escape(&ch.to_string()));
            }
        } else {
            out.push_str(&regex::escape(&ch.to_string()));
        }
        i += 1;
    }
    out.push('$');
    out
}

fn glob_to_regex(pattern: &str) -> Regex {
    let pat = glob_to_regex_str(pattern);
    Regex::new(&pat).unwrap_or_else(|_| Regex::new("^$").unwrap())
}

#[derive(Clone, Copy)]
struct RuleMeta {
    negated: bool,
    dir_only: bool,
}

pub(crate) struct CompiledIgnoreLayer {
    base_prefix: String,
    rules: Vec<RuleMeta>,
    full_set: RegexSet,
    unanchored_set: Option<RegexSet>,
    unanchored_indices: Vec<usize>,
}

impl CompiledIgnoreLayer {
    fn from_lines(raw_lines: Vec<String>, base_rel: &str) -> Option<Self> {
        if raw_lines.is_empty() {
            return None;
        }
        let base_prefix = if base_rel.is_empty() {
            String::new()
        } else {
            format!("{base_rel}/")
        };
        let mut rules = Vec::with_capacity(raw_lines.len());
        let mut full_pats = Vec::with_capacity(raw_lines.len());
        let mut unanchored_pats = Vec::new();
        let mut unanchored_indices = Vec::new();
        for (idx, raw) in raw_lines.into_iter().enumerate() {
            let mut line = raw.trim_end_matches(['\r', '\n']).to_string();
            let negated = line.starts_with('!');
            if negated {
                line = line[1..].to_string();
            }
            let dir_only = line.ends_with('/');
            if dir_only {
                line.pop();
            }
            let anchored = line.starts_with('/') || line.contains('/');
            if line.starts_with('/') {
                line = line[1..].to_string();
            }
            let pat = glob_to_regex_str(&line);
            let safe_pat = if regex_syntax_ok(&pat) {
                pat
            } else {
                "^$".to_string()
            };
            if !anchored {
                unanchored_pats.push(safe_pat.clone());
                unanchored_indices.push(idx);
            }
            full_pats.push(safe_pat);
            rules.push(RuleMeta { negated, dir_only });
        }
        let full_set = RegexSet::new(&full_pats).ok()?;
        let unanchored_set = (!unanchored_pats.is_empty())
            .then(|| RegexSet::new(&unanchored_pats).ok())
            .flatten();
        Some(Self {
            base_prefix,
            rules,
            full_set,
            unanchored_set,
            unanchored_indices,
        })
    }

    fn apply(&self, path_rel: &str, is_dir: bool, ignored: &mut bool) {
        let sub = if !self.base_prefix.is_empty() {
            let Some(rest) = path_rel.strip_prefix(&self.base_prefix) else {
                return;
            };
            rest
        } else {
            path_rel
        };
        let mut best: Option<usize> = None;
        if self.full_set.is_match(sub) {
            for idx in self.full_set.matches(sub) {
                if !self.rules[idx].dir_only || is_dir {
                    best = Some(best.map_or(idx, |b| b.max(idx)));
                }
            }
        }
        if let Some(pos) = sub.rfind('/')
            && let Some(ref u_set) = self.unanchored_set
        {
            let base = &sub[pos + 1..];
            if u_set.is_match(base) {
                for u_idx in u_set.matches(base) {
                    let idx = self.unanchored_indices[u_idx];
                    if !self.rules[idx].dir_only || is_dir {
                        best = Some(best.map_or(idx, |b| b.max(idx)));
                    }
                }
            }
        }
        if let Some(idx) = best {
            *ignored = !self.rules[idx].negated;
        }
    }
}

fn git_info_exclude_path(root: &Path) -> Option<PathBuf> {
    let git_entry = root.join(".git");
    if git_entry.is_dir() {
        return Some(git_entry.join("info").join("exclude"));
    }
    if !git_entry.is_file() {
        return None;
    }
    let text = fs::read_to_string(&git_entry).ok()?;
    let mut raw_gitdir = String::new();
    for line in text.lines() {
        let stripped = line.trim();
        if stripped.is_empty() {
            continue;
        }
        if let Some(rest) = stripped.strip_prefix("gitdir:") {
            raw_gitdir = rest.trim().to_string();
        }
        break;
    }
    if raw_gitdir.is_empty() {
        return None;
    }
    let mut git_dir = PathBuf::from(&raw_gitdir);
    if !git_dir.is_absolute() {
        git_dir = root.join(git_dir);
        git_dir = git_dir.canonicalize().unwrap_or(git_dir);
    }
    let common_file = git_dir.join("commondir");
    let base_git_dir = if common_file.is_file() {
        let common_rel = fs::read_to_string(&common_file).ok()?.trim().to_string();
        if common_rel.is_empty() {
            git_dir
        } else {
            let common_path = PathBuf::from(&common_rel);
            if common_path.is_absolute() {
                common_path
            } else {
                git_dir
                    .join(common_path)
                    .canonicalize()
                    .unwrap_or_else(|_| git_dir.join(common_rel))
            }
        }
    } else {
        git_dir
    };
    Some(base_git_dir.join("info").join("exclude"))
}

struct ExcludePattern {
    path: String,
    path_slash: String,
    globstar_prefix: Option<(String, String)>,
    path_re: Regex,
    directory_re: Option<Regex>,
}

pub struct GitIgnoreMatcher {
    layers: Vec<Arc<CompiledIgnoreLayer>>,
    layers_by_dir: std::collections::HashMap<String, Option<Arc<CompiledIgnoreLayer>>>,
    parsed_excludes: Vec<ExcludePattern>,
    source_root: Option<PathBuf>,
}

impl GitIgnoreMatcher {
    pub fn new(root: &Path, extra_excludes: &[String]) -> Self {
        Self::with_source_root(root, extra_excludes, None)
    }

    pub(crate) fn with_source_root(
        root: &Path,
        extra_excludes: &[String],
        source_root: Option<&Path>,
    ) -> Self {
        let mut matcher = Self {
            layers: Vec::new(),
            layers_by_dir: std::collections::HashMap::new(),
            source_root: source_root.map(Path::to_path_buf),
            parsed_excludes: extra_excludes
                .iter()
                .map(|pat| {
                    let path = pat.trim_end_matches('/');
                    let path_re = glob_to_regex(path);
                    let directory_re = if path == pat {
                        None
                    } else {
                        Some(glob_to_regex(pat))
                    };
                    let globstar_prefix = path
                        .strip_suffix("/**")
                        .map(|p| (p.to_owned(), format!("{p}/")));
                    ExcludePattern {
                        path: path.to_owned(),
                        path_slash: format!("{path}/"),
                        globstar_prefix,
                        path_re,
                        directory_re,
                    }
                })
                .collect(),
        };
        matcher.load_dir(root, "");
        matcher
    }

    fn read_ignore_lines(path: &Path) -> Vec<String> {
        let Ok(text) = fs::read_to_string(path) else {
            return Vec::new();
        };
        text.lines()
            .filter(|raw| {
                let stripped = raw.trim();
                !stripped.is_empty() && !stripped.starts_with('#')
            })
            .map(|raw| raw.to_string())
            .collect()
    }

    pub(crate) fn read_dir_layer(
        &self,
        dir_path: &Path,
        dir_rel: &str,
    ) -> Option<Arc<CompiledIgnoreLayer>> {
        let mut raw_lines = Vec::new();
        if dir_rel.is_empty()
            && let Some(exclude_path) = git_info_exclude_path(dir_path)
        {
            raw_lines.extend(Self::read_ignore_lines(&exclude_path));
        }
        let ignore_path = dir_path.join(".gitignore");
        if self.allows_source(&ignore_path) {
            raw_lines.extend(Self::read_ignore_lines(&ignore_path));
        }
        CompiledIgnoreLayer::from_lines(raw_lines, dir_rel).map(Arc::new)
    }

    pub(crate) fn load_dir(
        &mut self,
        dir_path: &Path,
        dir_rel: &str,
    ) -> Option<Arc<CompiledIgnoreLayer>> {
        if let Some(cached) = self.layers_by_dir.get(dir_rel) {
            return cached.clone();
        }
        let layer = self.read_dir_layer(dir_path, dir_rel);
        self.layers_by_dir
            .insert(dir_rel.to_string(), layer.clone());
        if let Some(ref l) = layer {
            self.layers.push(Arc::clone(l));
        }
        layer
    }

    fn allows_source(&self, path: &Path) -> bool {
        !path.is_symlink()
            || self
                .source_root
                .as_ref()
                .is_none_or(|root| canonical_within_root(path, root).is_some())
    }

    pub(crate) fn is_ignored(
        &self,
        path_rel: &str,
        is_dir: bool,
        active_layers: Option<&[Arc<CompiledIgnoreLayer>]>,
        skip_ancestor_checks: bool,
    ) -> bool {
        if !skip_ancestor_checks {
            let parts: Vec<&str> = path_rel.split('/').collect();
            if parts
                .iter()
                .any(|p| ignored_dirs().contains(p) || p.ends_with(".egg-info"))
            {
                return true;
            }
            if DEFAULT_IGNORED_REL_PREFIXES
                .iter()
                .any(|pref| path_rel.starts_with(pref))
            {
                return true;
            }
            if is_worktree_rel(path_rel) {
                return true;
            }
        }
        if self.is_excluded(path_rel, is_dir) {
            return true;
        }
        let layers = active_layers.unwrap_or(&self.layers);
        let mut ignored = false;
        for layer in layers {
            layer.apply(path_rel, is_dir, &mut ignored);
        }
        ignored
    }

    pub fn is_excluded(&self, path_rel: &str, is_dir: bool) -> bool {
        if self.parsed_excludes.is_empty() {
            return false;
        }
        let mut directory: Option<String> = None;
        for pattern in &self.parsed_excludes {
            if pattern.path_re.is_match(path_rel) {
                return true;
            }
            if let Some(ref dir_re) = pattern.directory_re {
                let dir_s = directory.get_or_insert_with(|| format!("{path_rel}/"));
                if dir_re.is_match(dir_s) {
                    return true;
                }
            }
            if is_dir && (path_rel == pattern.path || path_rel.starts_with(&pattern.path_slash)) {
                return true;
            }
            if let Some((ref prefix, ref prefix_slash)) = pattern.globstar_prefix
                && (path_rel == prefix || path_rel.starts_with(prefix_slash))
            {
                return true;
            }
        }
        false
    }
}

fn regex_syntax_ok(pat: &str) -> bool {
    // Only validate with Regex::new when pattern contains a character class,
    // since glob_to_regex_str escapes all other regex metacharacters.
    !pat.contains('[') || Regex::new(pat).is_ok()
}

fn fnmatch(name: &str, pat: &str) -> bool {
    // Fast byte-wise glob matcher supporting *, **, **/, and ? for ASCII paths.
    if pat.contains('[') || !name.is_ascii() || !pat.is_ascii() {
        return glob_to_regex(pat).is_match(name);
    }
    fn match_bytes(n: &[u8], p: &[u8]) -> bool {
        let (mut ni, mut pi) = (0usize, 0usize);
        let mut star_pi: Option<usize> = None;
        let mut star_ni = 0usize;
        let mut star_cross_slash = false;
        while ni < n.len() {
            if pi < p.len() {
                if p[pi] == b'*' {
                    if pi + 1 < p.len() && p[pi + 1] == b'*' {
                        if pi + 2 < p.len() && p[pi + 2] == b'/' {
                            let rest = &p[pi + 3..];
                            if match_bytes(&n[ni..], rest) {
                                return true;
                            }
                            for slash in memchr::memchr_iter(b'/', &n[ni..]) {
                                if match_bytes(&n[ni + slash + 1..], rest) {
                                    return true;
                                }
                            }
                            return false;
                        }
                        while pi < p.len() && p[pi] == b'*' {
                            pi += 1;
                        }
                        star_pi = Some(pi);
                        star_ni = ni;
                        star_cross_slash = true;
                        continue;
                    }
                    star_pi = Some(pi + 1);
                    star_ni = ni;
                    star_cross_slash = false;
                    pi += 1;
                    continue;
                }
                if p[pi] == b'?' {
                    if n[ni] != b'/' {
                        ni += 1;
                        pi += 1;
                        continue;
                    }
                } else if p[pi] == n[ni] {
                    ni += 1;
                    pi += 1;
                    continue;
                }
            }
            if let Some(sp) = star_pi
                && (star_cross_slash || n[star_ni] != b'/')
            {
                star_ni += 1;
                ni = star_ni;
                pi = sp;
                continue;
            }
            return false;
        }
        while pi < p.len() {
            if p[pi] == b'*' {
                pi += 1;
            } else if pi + 2 < p.len() && p[pi] == b'*' && p[pi + 1] == b'*' && p[pi + 2] == b'/' {
                pi += 3;
            } else {
                break;
            }
        }
        pi == p.len()
    }
    match_bytes(name.as_bytes(), pat.as_bytes())
}

fn is_test_py(rel: &str) -> bool {
    let (dir, name) = match rel.rsplit_once('/') {
        Some((d, n)) => (Some(d), n),
        None => (None, rel),
    };
    if let Some(d) = dir
        && d.split('/').any(|p| p == "tests" || p == "test")
    {
        return true;
    }
    name.starts_with("test_") || name.ends_with("_test.py")
}

fn is_test_js_ts(rel: &str) -> bool {
    let (dir, name) = match rel.rsplit_once('/') {
        Some((d, n)) => (Some(d), n),
        None => (None, rel),
    };
    if let Some(d) = dir
        && d.split('/').any(|p| p == "__tests__")
    {
        return true;
    }
    js_ts_test_re().is_match(name)
}

fn is_test_java(rel: &str, fname: &str) -> bool {
    rel.starts_with("src/test/")
        || rel.contains("/src/test/")
        || fname.ends_with("Test.java")
        || fname.ends_with("Tests.java")
        || fname.ends_with("IT.java")
        || fname.ends_with("Test.kt")
        || fname.ends_with("Tests.kt")
        || fname.ends_with("Spec.kt")
        || fname.ends_with("IT.kt")
}

fn is_vendor_js(rel: &str) -> bool {
    rel.starts_with("vendor/")
        || rel.contains("/vendor/")
        || rel.starts_with("third_party/")
        || rel.contains("/third_party/")
        || rel.starts_with("third-party/")
        || rel.contains("/third-party/")
        || VENDOR_JS_SUFFIXES.iter().any(|s| rel.ends_with(s))
}

fn is_other_text(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    if LOCKFILE_NAMES.contains(&name) {
        return false;
    }
    if matches!(
        name,
        "requirements.txt" | ".gitignore" | "Dockerfile" | "Makefile"
    ) || name.starts_with(".env.")
    {
        return true;
    }
    if rel.ends_with(".sql") && sql_backup_re().is_match(name) {
        return false;
    }
    if name.ends_with(".min.json") {
        return false;
    }
    rel.ends_with(".md")
        || rel.ends_with(".sh")
        || rel.ends_with(".toml")
        || rel.ends_with(".yml")
        || rel.ends_with(".yaml")
        || rel.ends_with(".txt")
        || rel.ends_with(".properties")
        || rel.ends_with(".sql")
        || rel.ends_with(".json")
}

fn is_large_or_minified_bundle(
    abs_fp: &str,
    fname: &str,
    max_bytes: u64,
    size: Option<u64>,
) -> bool {
    let size = match size {
        Some(s) => s,
        None => fs::metadata(abs_fp).map(|m| m.len()).unwrap_or(0),
    };
    if max_bytes > 0 && size > max_bytes {
        return true;
    }
    if (has_ext(fname, JS_EXTS)
        || fname.ends_with(".html")
        || fname.ends_with(".htm")
        || fname.ends_with(".css")
        || fname.ends_with(".json"))
        && size >= MINIFIED_CHECK_MIN_BYTES
        && let Some(bytes) = read_head(Path::new(abs_fp), MINIFIED_PROBE_BYTES)
    {
        let sample = String::from_utf8_lossy(&bytes);
        if sample.len() > MINIFIED_LINE_LEN
            && sample
                .split('\n')
                .any(|line| line.len() > MINIFIED_LINE_LEN)
        {
            return true;
        }
    }
    false
}

pub(crate) fn is_robot_artifact(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
        .unwrap_or_default();
    let Some(bytes) = read_head(path, MINIFIED_PROBE_BYTES) else {
        return false;
    };
    let head = String::from_utf8_lossy(&bytes);
    match ext.as_str() {
        ".html" | ".htm" => is_robot_html(&head),
        ".xml" => robot_xml_re().is_match(&head),
        _ => false,
    }
}

fn is_robot_report(fp: &str, name: &str) -> bool {
    if name != "log.html" && name != "report.html" {
        return false;
    }
    let Some(bytes) = read_head(Path::new(fp), MINIFIED_PROBE_BYTES) else {
        return false;
    };
    let head = String::from_utf8_lossy(&bytes);
    is_robot_html(&head)
}

pub fn discover_files(root: &Path, config: &ProjectConfig) -> DiscoveredFiles {
    discover_files_with_source_root(root, config, None)
}

pub(crate) fn canonical_within_root(path: &Path, root: &Path) -> Option<PathBuf> {
    path.canonicalize()
        .ok()
        .filter(|path| path.starts_with(root))
}

fn needs_file_size(fname: &str, max_bytes: u64) -> bool {
    max_bytes > 0
        || has_ext(fname, JS_EXTS)
        || fname.ends_with(".html")
        || fname.ends_with(".htm")
        || fname.ends_with(".css")
        || fname.ends_with(".json")
}

struct DirScan {
    files: Vec<(String, String, bool)>,
    skipped_oversized: Vec<String>,
    children: Vec<DirScan>,
}

pub(crate) fn discover_files_with_source_root(
    root: &Path,
    config: &ProjectConfig,
    source_root: Option<&Path>,
) -> DiscoveredFiles {
    if let Some(block) = scan_block_reason(root) {
        return DiscoveredFiles {
            aborted_reason: Some(block.message(root)),
            ..DiscoveredFiles::default()
        };
    }
    let matcher = GitIgnoreMatcher::with_source_root(root, &config.exclude, source_root);
    let mut out = DiscoveredFiles::default();
    let max_bytes = if config.max_file_bytes == 0 {
        crate::constants::DEFAULT_MAX_FILE_BYTES
    } else {
        config.max_file_bytes
    };
    let root_layers: Vec<Arc<CompiledIgnoreLayer>> = matcher.layers.clone();
    let budget = WalkBudget::new(unmarked_discover_limit(root));
    let scan = walk_dir(root, "", &root_layers, &matcher, max_bytes, &budget);
    flatten_dir_scan(scan, &mut out);
    if budget.aborted() {
        let limit = budget.limit.unwrap_or(DEFAULT_MAX_UNMARKED_FILES);
        let label = budget.aborted_label();
        out.aborted_reason = Some(format!(
            "refusing to scan {} after {limit} {label} without a project marker (.git, .codemap.toml, pyproject.toml); pass --root <project>",
            root.display()
        ));
    }
    out
}

fn is_tracked_oversized_candidate(abs_fp: &str, name: &str, rel: &str) -> bool {
    match LanguageId::from_path(name) {
        Some(LanguageId::Python) => !GENERATED_PY_SUFFIXES.iter().any(|s| name.ends_with(s)),
        Some(LanguageId::JavaScript) => {
            !GENERATED_JS_TS_SUFFIXES.iter().any(|s| name.ends_with(s)) && !is_vendor_js(rel)
        }
        Some(LanguageId::TypeScript) => !GENERATED_JS_TS_SUFFIXES.iter().any(|s| name.ends_with(s)),
        Some(LanguageId::Vue) => true,
        Some(LanguageId::Go) => {
            !rel.starts_with("vendor/")
                && !rel.contains("/vendor/")
                && !name.ends_with("_templ.go")
                && !name.ends_with(".pb.go")
        }
        Some(LanguageId::Rust) => true,
        Some(LanguageId::Jvm) => true,
        Some(LanguageId::Html) => has_ext(name, JSP_EXTS) || !is_robot_report(abs_fp, name),
        Some(LanguageId::Css) => !name.ends_with(".min.css"),
        Some(LanguageId::Sql) => is_other_text(rel),
        Some(LanguageId::Robot) => true,
        Some(LanguageId::EnvShell) => {
            matches!(
                name,
                ".env.example" | ".env.sample" | ".env.template" | ".env.local.example"
            ) || name.ends_with(".sh")
        }
        None => {
            is_spring_config(name)
                || is_other_text(rel)
                || name.ends_with(".dart")
                || matches!(
                    name,
                    ".cursorrules" | "go.mod" | "pom.xml" | "build.gradle" | "build.gradle.kts"
                )
        }
    }
}

fn walk_dir(
    dir_path: &Path,
    cur_rel: &str,
    active_layers: &[Arc<CompiledIgnoreLayer>],
    matcher: &GitIgnoreMatcher,
    max_bytes: u64,
    budget: &WalkBudget,
) -> DirScan {
    if budget.aborted() {
        return DirScan {
            files: Vec::new(),
            skipped_oversized: Vec::new(),
            children: Vec::new(),
        };
    }
    let Ok(entries) = fs::read_dir(dir_path) else {
        return DirScan {
            files: Vec::new(),
            skipped_oversized: Vec::new(),
            children: Vec::new(),
        };
    };
    let mut entries: Vec<(std::ffi::OsString, fs::DirEntry)> =
        entries.flatten().map(|e| (e.file_name(), e)).collect();
    let has_gitignore = !cur_rel.is_empty() && entries.iter().any(|(n, _)| n == ".gitignore");
    let mut owned_layers: Option<Vec<Arc<CompiledIgnoreLayer>>> = None;
    if has_gitignore && let Some(local) = matcher.read_dir_layer(dir_path, cur_rel) {
        let mut combined = active_layers.to_vec();
        combined.push(local);
        owned_layers = Some(combined);
    }
    let layers: &[Arc<CompiledIgnoreLayer>] = owned_layers.as_deref().unwrap_or(active_layers);
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut files = Vec::new();
    let mut skipped_oversized = Vec::new();
    let mut sub_dirs = Vec::new();
    for (file_name, entry) in entries {
        let name = file_name.to_string_lossy().to_string();
        let path = entry.path();
        let ft = entry.file_type().ok();
        let is_symlink = ft.as_ref().is_some_and(|t| t.is_symlink());
        if is_symlink && !matcher.allows_source(&path) {
            continue;
        }
        let is_dir = !is_symlink && ft.as_ref().is_some_and(|t| t.is_dir());
        let rel = if cur_rel.is_empty() {
            name.clone()
        } else {
            format!("{cur_rel}/{name}")
        };
        if is_dir {
            if ignored_dirs().contains(name.as_str()) || name.ends_with(".egg-info") {
                continue;
            }
            if DEFAULT_IGNORED_REL_PREFIXES
                .iter()
                .any(|pref| rel.starts_with(pref))
                || is_worktree_rel(&rel)
            {
                continue;
            }
            if matcher.is_ignored(&rel, true, Some(layers), true) {
                continue;
            }
            if !budget.note_dir() {
                break;
            }
            sub_dirs.push((path, rel));
            continue;
        }
        let is_file = if is_symlink {
            path.is_file()
        } else {
            ft.as_ref().is_some_and(|t| t.is_file())
        };
        if !is_file || name == ".git" {
            continue;
        }
        if matcher.is_ignored(&rel, false, Some(layers), true)
            && (!is_spring_config(&name) || matcher.is_excluded(&rel, false))
        {
            continue;
        }
        if IGNORED_TEMP_SUFFIXES.iter().any(|s| name.ends_with(s)) || name.ends_with('~') {
            continue;
        }
        if !budget.note_file() {
            break;
        }
        let abs_fp = path.to_string_lossy().to_string();
        if needs_file_size(&name, max_bytes) {
            let fsize = if is_symlink {
                fs::metadata(&path).ok().map(|m| m.len())
            } else {
                entry.metadata().ok().map(|m| m.len())
            };
            if is_large_or_minified_bundle(&abs_fp, &name, max_bytes, fsize) {
                if max_bytes > 0
                    && fsize.is_some_and(|s| s > max_bytes)
                    && is_tracked_oversized_candidate(&abs_fp, &name, &rel)
                {
                    skipped_oversized.push(rel);
                }
                continue;
            }
        }
        let robot_report = has_ext(&name, HTML_EXTS) && is_robot_report(&abs_fp, &name);
        files.push((abs_fp, rel, robot_report));
    }

    let children = if budget.aborted() {
        Vec::new()
    } else if sub_dirs.len() >= 2 {
        sub_dirs
            .into_par_iter()
            .map(|(sub_path, sub_rel)| {
                walk_dir(&sub_path, &sub_rel, layers, matcher, max_bytes, budget)
            })
            .collect()
    } else {
        sub_dirs
            .into_iter()
            .map(|(sub_path, sub_rel)| {
                walk_dir(&sub_path, &sub_rel, layers, matcher, max_bytes, budget)
            })
            .collect()
    };

    DirScan {
        files,
        skipped_oversized,
        children,
    }
}

fn flatten_dir_scan(scan: DirScan, out: &mut DiscoveredFiles) {
    for (abs_fp, rel, robot_report) in scan.files {
        classify_file(out, &abs_fp, &rel, robot_report);
    }
    out.skipped_oversized.extend(scan.skipped_oversized);
    for child in scan.children {
        flatten_dir_scan(child, out);
    }
}

pub(crate) fn classify_file(
    out: &mut DiscoveredFiles,
    abs_fp: &str,
    rel: &str,
    robot_report: bool,
) {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    out.all_files.push(abs_fp.to_owned());

    match LanguageId::from_path(name) {
        Some(LanguageId::Python) => {
            if GENERATED_PY_SUFFIXES.iter().any(|s| name.ends_with(s)) {
                return;
            }
            if is_test_py(rel) {
                out.py_test_files.push(abs_fp.to_owned());
            } else {
                out.py_files.push(abs_fp.to_owned());
            }
        }
        Some(LanguageId::Vue) => {
            if !robot_report {
                out.html_files.push(abs_fp.to_owned());
            }
        }
        Some(LanguageId::Html) => {
            if has_ext(name, JSP_EXTS) {
                out.jsp_files.push(abs_fp.to_owned());
            } else if !robot_report {
                out.html_files.push(abs_fp.to_owned());
            }
        }
        Some(LanguageId::TypeScript) => {
            if GENERATED_JS_TS_SUFFIXES.iter().any(|s| name.ends_with(s)) {
                return;
            }
            if is_test_js_ts(rel) {
                out.ts_test_files.push(abs_fp.to_owned());
            } else {
                out.ts_files.push(abs_fp.to_owned());
            }
        }
        Some(LanguageId::JavaScript) => {
            if GENERATED_JS_TS_SUFFIXES.iter().any(|s| name.ends_with(s)) {
                return;
            }
            if is_test_js_ts(rel) {
                out.ts_test_files.push(abs_fp.to_owned());
            } else {
                out.js_files.push(abs_fp.to_owned());
                if !is_vendor_js(rel) {
                    out.js_non_vendor_files.push(abs_fp.to_owned());
                }
            }
        }
        Some(LanguageId::Go) => {
            if rel.starts_with("vendor/")
                || rel.contains("/vendor/")
                || name.ends_with("_templ.go")
                || name.ends_with(".pb.go")
            {
                return;
            }
            if name.ends_with("_test.go") {
                out.go_test_files.push(abs_fp.to_owned());
            } else {
                out.go_files.push(abs_fp.to_owned());
            }
        }
        Some(LanguageId::Rust) => {
            if is_test_rust(rel, name) {
                out.rust_test_files.push(abs_fp.to_owned());
            } else {
                out.rust_files.push(abs_fp.to_owned());
            }
        }
        Some(LanguageId::Robot) => {
            out.robot_files.push(abs_fp.to_owned());
        }
        Some(LanguageId::Jvm) => {
            if is_test_java(rel, name) {
                out.java_test_files.push(abs_fp.to_owned());
            } else {
                out.java_files.push(abs_fp.to_owned());
            }
        }
        Some(LanguageId::Css) => {
            if !name.ends_with(".min.css") {
                out.css_files.push(abs_fp.to_owned());
            }
        }
        Some(LanguageId::EnvShell) => {
            if matches!(
                name,
                ".env.example" | ".env.sample" | ".env.template" | ".env.local.example"
            ) {
                out.env_files.push(abs_fp.to_owned());
            } else if name.ends_with(".sh") {
                out.shell_files.push(abs_fp.to_owned());
            }
        }
        Some(LanguageId::Sql) => {}
        None => {
            if is_spring_config(name) {
                out.spring_config_files.push(abs_fp.to_owned());
            }
        }
    }

    if name.ends_with(".md") || name == ".cursorrules" {
        out.doc_files.push(abs_fp.to_owned());
    }
    if is_other_text(rel) {
        out.other_files.push(abs_fp.to_owned());
    }
}

fn is_test_rust(rel: &str, name: &str) -> bool {
    rel.starts_with("tests/")
        || rel.contains("/tests/")
        || name.ends_with("_test.rs")
        || name.ends_with("_tests.rs")
}

pub fn fnmatch_path(name: &str, pat: &str) -> bool {
    fnmatch(name, pat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minified_probe_uses_8kb_head_for_large_files() {
        let dir = std::env::temp_dir().join(format!("codemap-lint-probe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let normal = dir.join("normal.json");
        let mut normal_body = String::new();
        for i in 0..1000 {
            normal_body.push_str(&format!("  \"key_{i}\": \"value_{i}\",\n"));
        }
        fs::write(&normal, &normal_body).unwrap();
        assert!(!is_large_or_minified_bundle(
            normal.to_str().unwrap(),
            "normal.json",
            0,
            None
        ));

        let minified = dir.join("minified.json");
        let min_body = "x".repeat(20 * 1024);
        fs::write(&minified, &min_body).unwrap();
        assert!(is_large_or_minified_bundle(
            minified.to_str().unwrap(),
            "minified.json",
            0,
            None
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parallel_discovery_respects_gitignore_layers_spring_bypass_and_determinism() {
        let dir =
            std::env::temp_dir().join(format!("codemap-lint-par-disc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for sub in [
            "a",
            "b",
            "c",
            "gen",
            ".worktrees/wt1",
            ".claude/worktrees/wt2",
        ] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        fs::write(
            dir.join(".gitignore"),
            "*.log\ngen/\napplication-local.yml\napplication-secret.yml\n",
        )
        .unwrap();
        fs::write(dir.join("a/main.py"), "print('a')\n").unwrap();
        fs::write(dir.join("a/debug.log"), "ignored log\n").unwrap();
        fs::write(dir.join("a/application-local.yml"), "k: v\n").unwrap();
        fs::write(dir.join("a/application-secret.yml"), "secret: 1\n").unwrap();
        fs::write(dir.join("b/.gitignore"), "!keep.log\nignored.py\n").unwrap();
        fs::write(dir.join("b/keep.log"), "kept\n").unwrap();
        fs::write(dir.join("b/ignored.py"), "x = 1\n").unwrap();
        fs::write(dir.join("b/ok.py"), "x = 2\n").unwrap();
        fs::write(dir.join("c/big.txt"), "x".repeat(200)).unwrap();
        fs::write(dir.join("c/big.png"), vec![0u8; 200]).unwrap();
        fs::write(dir.join("c/big.mp3"), vec![0u8; 200]).unwrap();
        fs::write(dir.join("c/small.py"), "x = 3\n").unwrap();
        fs::write(dir.join("gen/generated.py"), "g = 1\n").unwrap();
        fs::write(dir.join(".worktrees/wt1/wt.py"), "w = 1\n").unwrap();
        fs::write(dir.join(".claude/worktrees/wt2/wt.py"), "w = 2\n").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("c/small.py"), dir.join("a/link_small.py"))
                .unwrap();
            std::os::unix::fs::symlink(dir.join("b"), dir.join("c/link_b")).unwrap();
        }

        let cfg = ProjectConfig {
            exclude: vec!["a/application-secret.yml".to_string()],
            max_file_bytes: 100,
            ..ProjectConfig::default()
        };

        let first = discover_files(&dir, &cfg);
        let rels =
            |files: &[String]| -> Vec<String> { files.iter().map(|p| rel_path(p, &dir)).collect() };
        let first_all = rels(&first.all_files);
        let first_py = rels(&first.py_files);
        let first_spring = rels(&first.spring_config_files);

        for _ in 0..4 {
            let run = discover_files(&dir, &cfg);
            assert_eq!(rels(&run.all_files), first_all);
            assert_eq!(rels(&run.py_files), first_py);
            assert_eq!(rels(&run.spring_config_files), first_spring);
            assert_eq!(run.skipped_oversized, first.skipped_oversized);
        }

        assert!(first_all.contains(&"b/keep.log".to_string()));
        assert!(!first_all.contains(&"a/debug.log".to_string()));
        assert!(!first_all.contains(&"gen/generated.py".to_string()));
        assert!(!first_all.contains(&"b/ignored.py".to_string()));
        assert!(!first_all.contains(&".worktrees/wt1/wt.py".to_string()));
        assert!(!first_all.contains(&".claude/worktrees/wt2/wt.py".to_string()));
        assert!(first_spring.contains(&"a/application-local.yml".to_string()));
        assert!(!first_spring.contains(&"a/application-secret.yml".to_string()));
        assert_eq!(first.skipped_oversized, vec!["c/big.txt".to_string()]);

        #[cfg(unix)]
        {
            assert!(first_py.contains(&"a/link_small.py".to_string()));
            assert!(!first_all.iter().any(|r| r.starts_with("c/link_b/")));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_tracking_matches_classified_languages_only() {
        let dir =
            std::env::temp_dir().join(format!("codemap-lint-oversized-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for sub in ["vendor", "src", "sql", "robot"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let big = "x".repeat(200);
        // Must be skipped from skipped_oversized (ignored/generated/vendor/lock/binary/backup)
        fs::write(dir.join("image.png"), vec![0u8; 200]).unwrap();
        fs::write(dir.join("theme.mp3"), vec![0u8; 200]).unwrap();
        fs::write(dir.join("package-lock.json"), &big).unwrap();
        fs::write(dir.join("data.min.json"), &big).unwrap();
        fs::write(dir.join("sql/backup_2026.sql"), &big).unwrap();
        fs::write(dir.join("src/msg_pb2.py"), &big).unwrap();
        fs::write(dir.join("src/msg_pb.ts"), &big).unwrap();
        fs::write(dir.join("vendor/lib.js"), &big).unwrap();
        fs::write(dir.join("src/app.min.js"), &big).unwrap();
        fs::write(dir.join("src/app.min.css"), &big).unwrap();
        fs::write(dir.join("src/api.pb.go"), &big).unwrap();
        fs::write(dir.join("src/view_templ.go"), &big).unwrap();
        fs::write(dir.join("src/script.bash"), &big).unwrap();
        fs::write(dir.join(".env.local"), &big).unwrap();
        fs::write(
            dir.join("robot/report.html"),
            format!(
                "<html><head><meta name=\"generator\" content=\"Robot Framework 7.0\"></head><body>{big}</body></html>"
            ),
        )
        .unwrap();

        // Must be reported in skipped_oversized (real tracked sources/configs)
        fs::write(dir.join("src/app.ts"), &big).unwrap();
        fs::write(dir.join("src/main.go"), &big).unwrap();
        fs::write(dir.join("src/main.py"), &big).unwrap();
        fs::write(dir.join("src/style.css"), &big).unwrap();
        fs::write(dir.join("sql/schema.sql"), &big).unwrap();
        fs::write(dir.join("config.json"), &big).unwrap();
        fs::write(dir.join("src/deploy.sh"), &big).unwrap();
        fs::write(dir.join(".env.example"), &big).unwrap();
        fs::write(dir.join("src/index.html"), &big).unwrap();

        let cfg = ProjectConfig {
            max_file_bytes: 100,
            ..ProjectConfig::default()
        };
        let disc = discover_files(&dir, &cfg);
        assert_eq!(
            disc.skipped_oversized,
            vec![
                ".env.example",
                "config.json",
                "sql/schema.sql",
                "src/app.ts",
                "src/deploy.sh",
                "src/index.html",
                "src/main.go",
                "src/main.py",
                "src/style.css",
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
