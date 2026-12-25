use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::discovery::fnmatch_path;
use crate::models::ProjectConfig;

fn colon_param() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"/:[A-Za-z_][\w-]*\??").unwrap())
}
fn star_param() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"/\*(?:[A-Za-z_][\w-]*)?").unwrap())
}
fn go_template() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{.*?\}\}").unwrap())
}
fn qs_interp() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\$\{[a-zA-Z0-9_]*qs[^}]*\}$").unwrap())
}
fn js_template() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\$\{[^}]+\}").unwrap())
}
fn brace_param() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{[^}]+\}").unwrap())
}
fn bracket_param() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[(?:\[?\.\.\.)?[^\]]+\]\]?").unwrap())
}
fn angle_param() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<[^>]+>").unwrap())
}
fn catch_all() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"/(\[\[\.\.\.[^/]+\]\]|\[\.\.\.[^/]+\]|\*[\w-]*|\{[^/]+:path\}|\{[^/]+\.\.\.\}|<path:[^/]+>)/*$").unwrap()
    })
}

pub fn normalize_api_path(path: &str) -> String {
    let mut p = path.trim().to_string();
    if p.contains(':') {
        p = colon_param().replace_all(&p, |caps: &regex::Captures| {
            let s = caps.get(0).unwrap().as_str();
            if s.ends_with('?') { "/{}?".to_string() } else { "/{}".to_string() }
        }).into_owned();
    }
    if p.contains("{{") {
        p = go_template().replace_all(&p, "{}").into_owned();
    }
    p = p.split('?').next().unwrap_or("").split('#').next().unwrap_or("").trim_end().to_string();
    if p.contains('*') {
        p = star_param().replace_all(&p, "/{}").into_owned();
    }
    if p.contains("${") {
        p = qs_interp().replace_all(&p, "").into_owned();
        p = js_template().replace_all(&p, "{}").into_owned();
    }
    if p.contains('{') {
        p = brace_param().replace_all(&p, "{}").into_owned();
    }
    if p.contains('[') {
        p = bracket_param().replace_all(&p, "{}").into_owned();
    }
    if p.contains('<') {
        p = angle_param().replace_all(&p, "{}").into_owned();
    }
    let trimmed = p.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".into()
    } else {
        trimmed.to_string()
    }
}

pub fn route_match_key(path: &str, norm: &str) -> String {
    let Some(m) = catch_all().captures(path) else {
        return norm.to_string();
    };
    let captured = m.get(1).map(|g| g.as_str()).unwrap_or("");
    let optional = captured.starts_with("[[") || captured == "*";
    let prefix = norm.rsplit_once('/').map(|(a, _)| a).unwrap_or("");
    format!("{prefix}/{}", if optional { "{**}" } else { "{*}" })
}

#[derive(Clone, Debug, Default)]
struct TrieNode {
    children: HashMap<String, TrieNode>,
    leaf: Option<HashSet<String>>,
}

pub struct RouteMatcher {
    exact: HashMap<String, HashSet<String>>,
    param_tries: HashMap<usize, TrieNode>,
    static_tries: HashMap<usize, TrieNode>,
    catch_alls: Vec<(Vec<String>, usize, HashSet<String>)>,
}

impl RouteMatcher {
    pub fn new(route_methods: HashMap<String, HashSet<String>>) -> Self {
        let mut param_tries = HashMap::new();
        let mut static_tries = HashMap::new();
        let mut catch_alls = Vec::new();
        for (rn, ms) in &route_methods {
            let mut rs: Vec<String> = rn.split('/').map(|s| s.to_string()).collect();
            if matches!(rs.last().map(|s| s.as_str()), Some("{*}") | Some("{**}")) {
                let last = rs.last().cloned().unwrap();
                let minimum = rs.len() - if last == "{**}" { 1 } else { 0 };
                rs.pop();
                catch_alls.push((rs, minimum, ms.clone()));
            } else if rn.contains("{}") {
                insert_trie(&mut param_tries, &rs, ms);
            } else {
                insert_trie(&mut static_tries, &rs, ms);
            }
        }
        Self {
            exact: route_methods,
            param_tries,
            static_tries,
            catch_alls,
        }
    }

    pub fn match_path(&self, norm: &str) -> Option<HashSet<String>> {
        let mut found = self.exact.get(norm).cloned();
        let exact_found = found.is_some();
        let norm_has_param = norm.contains("{}");
        if self.param_tries.is_empty() && self.catch_alls.is_empty() && (exact_found || !norm_has_param) {
            return found;
        }
        let segs: Vec<&str> = norm.split('/').collect();
        let n_segs = segs.len();
        if let Some(trie) = self.param_tries.get(&n_segs) {
            found = walk_route_covers_call(trie, &segs, 0, found);
            if norm_has_param {
                found = walk_call_covers_route(trie, &segs, 0, found);
            }
        }
        if norm_has_param && !exact_found
            && let Some(trie) = self.static_tries.get(&n_segs) {
                found = walk_call_covers_route(trie, &segs, 0, found);
            }
        for (rs, minimum, ms) in &self.catch_alls {
            if n_segs < *minimum {
                continue;
            }
            let prefix_ok = segs.iter().zip(rs.iter()).all(|(a, b)| a == b || b == "{}")
                || (norm_has_param && segs.iter().zip(rs.iter()).all(|(a, b)| a == b || *a == "{}"));
            if prefix_ok {
                let mut set = found.unwrap_or_default();
                set.extend(ms.iter().cloned());
                found = Some(set);
            }
        }
        found
    }
}

fn insert_trie(tries: &mut HashMap<usize, TrieNode>, segs: &[String], ms: &HashSet<String>) {
    let node = tries.entry(segs.len()).or_default();
    let mut cur = node;
    for seg in segs {
        cur = cur.children.entry(seg.clone()).or_default();
    }
    match &mut cur.leaf {
        Some(existing) => existing.extend(ms.iter().cloned()),
        None => cur.leaf = Some(ms.clone()),
    }
}

fn walk_route_covers_call(node: &TrieNode, segs: &[&str], idx: usize, found: Option<HashSet<String>>) -> Option<HashSet<String>> {
    if idx == segs.len() {
        return match &node.leaf {
            Some(leaf) => {
                let mut set = found.unwrap_or_default();
                set.extend(leaf.iter().cloned());
                Some(set)
            }
            None => found,
        };
    }
    let mut found = found;
    let seg = segs[idx];
    if let Some(child) = node.children.get(seg) {
        found = walk_route_covers_call(child, segs, idx + 1, found);
    }
    if seg != "{}"
        && let Some(child) = node.children.get("{}") {
            found = walk_route_covers_call(child, segs, idx + 1, found);
        }
    found
}

fn walk_call_covers_route(node: &TrieNode, segs: &[&str], idx: usize, found: Option<HashSet<String>>) -> Option<HashSet<String>> {
    if idx == segs.len() {
        return match &node.leaf {
            Some(leaf) => {
                let mut set = found.unwrap_or_default();
                set.extend(leaf.iter().cloned());
                Some(set)
            }
            None => found,
        };
    }
    let mut found = found;
    let seg = segs[idx];
    if seg == "{}" {
        for child in node.children.values() {
            found = walk_call_covers_route(child, segs, idx + 1, found);
        }
    } else if let Some(child) = node.children.get(seg) {
        found = walk_call_covers_route(child, segs, idx + 1, found);
    }
    found
}

pub fn match_route_methods(norm: &str, route_methods: HashMap<String, HashSet<String>>) -> Option<HashSet<String>> {
    RouteMatcher::new(route_methods).match_path(norm)
}

pub fn join_url_prefix(p1: &str, p2: &str) -> String {
    let a = p1.trim_end_matches('/');
    let mut b = p2.trim_end_matches('/').to_string();
    if !a.is_empty() && !b.is_empty() {
        if !b.starts_with('/') {
            b = format!("/{b}");
        }
        format!("{a}{b}")
    } else if !a.is_empty() {
        a.to_string()
    } else {
        b
    }
}

pub fn join_route_path(prefix: &str, path: &str) -> String {
    if prefix.is_empty() {
        return path.to_string();
    }
    let p = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    format!("{}{p}", prefix.trim_end_matches('/'))
}

pub fn build_module_map(py_files: &[String], root: &std::path::Path) -> HashMap<String, String> {
    let mut module_to_rel = HashMap::new();
    for fp in py_files {
        let rel = crate::discovery::rel_path(fp, root);
        let mut module = rel.trim_end_matches(".py").replace('/', ".");
        if module.ends_with(".__init__") {
            module.truncate(module.len() - ".__init__".len());
        }
        module_to_rel.insert(module, rel.clone());
        let stem = rel.rsplit('/').next().unwrap_or(&rel).trim_end_matches(".py").to_string();
        module_to_rel.entry(stem).or_insert(rel);
    }
    module_to_rel
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn posix_dirname(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

pub fn route_service_for(rel: &str, config: &ProjectConfig) -> String {
    for service in &config.services {
        if service.route_files.iter().any(|pat| fnmatch_path(rel, pat) || rel == pat) {
            return service.name.clone();
        }
    }
    String::new()
}
