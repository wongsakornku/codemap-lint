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
fn replace_balanced_braces(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        if ch == '{' {
            let mut depth = 1usize;
            let mut closed = false;
            for (_, inner) in chars.by_ref() {
                if inner == '{' {
                    depth += 1;
                } else if inner == '}' {
                    depth -= 1;
                    if depth == 0 {
                        closed = true;
                        break;
                    }
                }
            }
            if closed {
                out.push_str("{}");
            } else {
                out.push_str(&input[start..]);
                break;
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn match_optional_route(route: &[String], call: &[&str], allow_partial: bool) -> bool {
    let mut reachable = vec![false; call.len() + 1];
    reachable[0] = true;
    for segment in route {
        if segment == "{*}" {
            return reachable[..call.len()].iter().any(|&matched| matched);
        }
        if segment == "{**}" {
            return reachable.iter().any(|&matched| matched);
        }
        for (index, value) in call.iter().enumerate().rev() {
            let matches = segment == value
                || segment == "{}"
                || segment == "{}?"
                || (allow_partial && *value == "{}");
            reachable[index + 1] =
                (matches && reachable[index]) || (segment == "{}?" && reachable[index + 1]);
        }
        reachable[0] &= segment == "{}?";
    }
    reachable[call.len()]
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
    const OPT_SENTINEL: &str = "\x00OPT\x00";
    let trimmed_ws = path.trim();
    if !trimmed_ws
        .bytes()
        .any(|b| matches!(b, b':' | b'*' | b'{' | b'[' | b'<' | b'$' | b'?' | b'#'))
    {
        let trimmed = trimmed_ws.trim_end_matches('/');
        return if trimmed.is_empty() {
            "/".into()
        } else {
            trimmed.to_string()
        };
    }
    let mut p = trimmed_ws.to_string();
    let mut has_opt = false;
    if p.contains(':') {
        let orig = p.clone();
        p = colon_param().replace_all(&orig, |caps: &regex::Captures| {
            let m = caps.get(0).unwrap();
            let s = m.as_str();
            let after = &orig[m.end()..];
            if s.ends_with('?') {
                if after.is_empty() || after.starts_with('/') || after.starts_with('#') {
                    has_opt = true;
                    format!("/{OPT_SENTINEL}")
                } else {
                    "/{}?".to_string()
                }
            } else {
                "/{}".to_string()
            }
        }).into_owned();
    }
    if p.contains("{{") {
        p = go_template().replace_all(&p, "{}").into_owned();
    }
    p = p.split('?').next().unwrap_or("").split('#').next().unwrap_or("").trim_end().to_string();
    if has_opt {
        p = p.replace(OPT_SENTINEL, "{}?");
    }
    if p.contains('*') {
        p = star_param().replace_all(&p, "/{}").into_owned();
    }
    if p.contains("${") {
        p = qs_interp().replace_all(&p, "").into_owned();
        p = js_template().replace_all(&p, "{}").into_owned();
    }
    if p.contains('{') {
        p = replace_balanced_braces(&p);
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MethodSet {
    bits: u16,
    #[allow(clippy::box_collection)]
    custom: Option<Box<HashSet<String>>>,
}

impl MethodSet {
    const GET: u16 = 1 << 0;
    const POST: u16 = 1 << 1;
    const PUT: u16 = 1 << 2;
    const DELETE: u16 = 1 << 3;
    const PATCH: u16 = 1 << 4;
    const HEAD: u16 = 1 << 5;
    const OPTIONS: u16 = 1 << 6;
    const TRACE: u16 = 1 << 7;
    const CONNECT: u16 = 1 << 8;
    const WS: u16 = 1 << 9;
    const ANY: u16 = 1 << 10;

    fn bit_for(method: &str) -> Option<u16> {
        match method {
            "GET" => Some(Self::GET),
            "POST" => Some(Self::POST),
            "PUT" => Some(Self::PUT),
            "DELETE" => Some(Self::DELETE),
            "PATCH" => Some(Self::PATCH),
            "HEAD" => Some(Self::HEAD),
            "OPTIONS" => Some(Self::OPTIONS),
            "TRACE" => Some(Self::TRACE),
            "CONNECT" => Some(Self::CONNECT),
            "WS" => Some(Self::WS),
            "ANY" => Some(Self::ANY),
            _ => None,
        }
    }

    pub fn insert(&mut self, method: &str) {
        if let Some(bit) = Self::bit_for(method) {
            self.bits |= bit;
        } else {
            self.custom.get_or_insert_with(Default::default).insert(method.to_string());
        }
    }

    pub fn merge(&mut self, other: &Self) {
        self.bits |= other.bits;
        if let Some(custom) = &other.custom {
            self.custom.get_or_insert_with(Default::default).extend(custom.iter().cloned());
        }
    }

    pub fn contains(&self, method: &str) -> bool {
        if let Some(bit) = Self::bit_for(method) {
            (self.bits & bit) != 0
        } else {
            self.custom.as_ref().is_some_and(|c| c.contains(method))
        }
    }

    pub fn contains_any(&self) -> bool {
        (self.bits & Self::ANY) != 0
    }

    pub fn to_sorted_vec(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (bit, name) in [
            (Self::GET, "GET"),
            (Self::POST, "POST"),
            (Self::PUT, "PUT"),
            (Self::DELETE, "DELETE"),
            (Self::PATCH, "PATCH"),
            (Self::HEAD, "HEAD"),
            (Self::OPTIONS, "OPTIONS"),
            (Self::TRACE, "TRACE"),
            (Self::CONNECT, "CONNECT"),
            (Self::WS, "WS"),
            (Self::ANY, "ANY"),
        ] {
            if (self.bits & bit) != 0 {
                out.push(name.to_string());
            }
        }
        if let Some(custom) = &self.custom {
            out.extend(custom.iter().cloned());
        }
        out.sort();
        out
    }
}

trait MatcherValue: Clone + Default {
    fn merge_from(&mut self, other: &Self);
}

impl MatcherValue for HashSet<String> {
    fn merge_from(&mut self, other: &Self) {
        self.extend(other.iter().cloned());
    }
}

impl MatcherValue for MethodSet {
    fn merge_from(&mut self, other: &Self) {
        self.merge(other);
    }
}

#[derive(Clone, Debug, Default)]
struct TrieNode<V> {
    children: HashMap<String, TrieNode<V>>,
    leaf: Option<V>,
}

struct GenericRouteMatcher<V> {
    exact: HashMap<String, V>,
    param_tries: HashMap<usize, TrieNode<V>>,
    static_tries: HashMap<usize, TrieNode<V>>,
    catch_alls: Vec<(Vec<String>, usize, V)>,
    optional_routes: Vec<(Vec<String>, V)>,
}

impl<V: MatcherValue> GenericRouteMatcher<V> {
    fn from_ref(route_values: &HashMap<String, V>) -> Self {
        let mut exact: HashMap<String, V> = HashMap::with_capacity(route_values.len());
        let mut param_tries = HashMap::new();
        let mut static_tries = HashMap::new();
        let mut catch_alls = Vec::new();
        let mut optional_routes = Vec::new();
        for (rn, ms) in route_values {
            exact.entry(rn.clone()).or_default().merge_from(ms);
            let mut rs: Vec<String> = rn.split('/').map(str::to_owned).collect();
            if rs.iter().any(|seg| seg == "{}?") {
                optional_routes.push((rs, ms.clone()));
            } else if let Some(last @ ("{*}" | "{**}")) = rs.last().map(String::as_str) {
                let minimum = rs.len() - usize::from(last == "{**}");
                rs.pop();
                catch_alls.push((rs, minimum, ms.clone()));
            } else if rn.contains("{}") {
                insert_trie(&mut param_tries, &rs, ms);
            } else {
                insert_trie(&mut static_tries, &rs, ms);
            }
        }
        Self {
            exact,
            param_tries,
            static_tries,
            catch_alls,
            optional_routes,
        }
    }

    fn match_path(&self, norm: &str, include_partial_matches: bool) -> Option<V> {
        let mut found = self.exact.get(norm).cloned();
        let norm_has_param = norm.contains("{}");
        if self.param_tries.is_empty() && self.catch_alls.is_empty() && self.optional_routes.is_empty()
            && (!norm_has_param || (!include_partial_matches && found.is_some()))
        {
            return found;
        }
        let n_segs = norm.as_bytes().iter().filter(|&&b| b == b'/').count() + 1;
        let param_trie = self.param_tries.get(&n_segs);
        let static_trie = norm_has_param.then(|| self.static_tries.get(&n_segs)).flatten();
        if param_trie.is_none() && static_trie.is_none()
            && self.catch_alls.is_empty() && self.optional_routes.is_empty()
        {
            return found;
        }
        let segs: Vec<&str> = norm.split('/').collect();
        if let Some(trie) = param_trie {
            found = walk_route_covers_call(trie, &segs, 0, found);
        }
        let optional_segs = if norm == "/" { &segs[..1] } else { &segs[..] };
        let allow_partial = norm_has_param && include_partial_matches;
        self.merge_variable_routes(&segs, optional_segs, allow_partial, &mut found);
        if norm_has_param && (allow_partial || found.is_none()) {
            if let Some(trie) = param_trie {
                found = walk_call_covers_route(trie, &segs, 0, found);
            }
            if let Some(trie) = static_trie {
                found = walk_call_covers_route(trie, &segs, 0, found);
            }
            if !allow_partial {
                self.merge_variable_routes(&segs, optional_segs, true, &mut found);
            }
        }
        found
    }

    fn merge_variable_routes(
        &self, segs: &[&str], optional_segs: &[&str], allow_partial: bool, found: &mut Option<V>,
    ) {
        for (rs, minimum, ms) in &self.catch_alls {
            if segs.len() < *minimum {
                continue;
            }
            let prefix_ok = segs
                .iter()
                .zip(rs.iter())
                .all(|(a, b)| a == b || b == "{}" || (allow_partial && *a == "{}"));
            if prefix_ok {
                found.get_or_insert_with(V::default).merge_from(ms);
            }
        }
        for (route, value) in &self.optional_routes {
            if match_optional_route(route, optional_segs, allow_partial) {
                found.get_or_insert_with(V::default).merge_from(value);
            }
        }
    }
}

pub struct RouteMatcher(GenericRouteMatcher<HashSet<String>>);

impl RouteMatcher {
    pub fn new(route_methods: HashMap<String, HashSet<String>>) -> Self {
        Self(GenericRouteMatcher::from_ref(&route_methods))
    }

    pub fn match_path(&self, norm: &str) -> Option<HashSet<String>> {
        self.0.match_path(norm, true)
    }

    pub(crate) fn match_wiring_path(&self, norm: &str) -> Option<HashSet<String>> {
        self.0.match_path(norm, false)
    }
}

pub struct MethodRouteMatcher(GenericRouteMatcher<MethodSet>);

impl MethodRouteMatcher {
    pub fn from_ref(route_methods: &HashMap<String, MethodSet>) -> Self {
        Self(GenericRouteMatcher::from_ref(route_methods))
    }

    pub fn match_path(&self, norm: &str) -> Option<MethodSet> {
        self.0.match_path(norm, false)
    }
}

fn insert_trie<V: MatcherValue>(tries: &mut HashMap<usize, TrieNode<V>>, segs: &[String], ms: &V) {
    let node = tries.entry(segs.len()).or_default();
    let mut cur = node;
    for seg in segs {
        cur = cur.children.entry(seg.clone()).or_default();
    }
    match &mut cur.leaf {
        Some(existing) => existing.merge_from(ms),
        None => cur.leaf = Some(ms.clone()),
    }
}

fn walk_route_covers_call<V: MatcherValue>(node: &TrieNode<V>, segs: &[&str], idx: usize, found: Option<V>) -> Option<V> {
    if idx == segs.len() {
        return match &node.leaf {
            Some(leaf) => {
                let mut merged = found.unwrap_or_default();
                merged.merge_from(leaf);
                Some(merged)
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
        && let Some(child) = node.children.get("{}")
    {
        found = walk_route_covers_call(child, segs, idx + 1, found);
    }
    found
}

fn walk_call_covers_route<V: MatcherValue>(node: &TrieNode<V>, segs: &[&str], idx: usize, found: Option<V>) -> Option<V> {
    if idx == segs.len() {
        return match &node.leaf {
            Some(leaf) => {
                let mut merged = found.unwrap_or_default();
                merged.merge_from(leaf);
                Some(merged)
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
        let mut module = rel.strip_suffix(".py").unwrap_or(&rel).replace('/', ".");
        if module.ends_with(".__init__") {
            module.truncate(module.len() - ".__init__".len());
        }
        module_to_rel.insert(module, rel.clone());
        let file = rel.rsplit('/').next().unwrap_or(&rel);
        let stem = file.strip_suffix(".py").unwrap_or(file).to_string();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn methods(list: &[&str]) -> HashSet<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn normalize_optional_colon_and_nested_braces() {
        assert_eq!(normalize_api_path("/users/:id?"), "/users/{}?");
        assert_eq!(normalize_api_path("/users/:id?/posts"), "/users/{}?/posts");
        assert_eq!(normalize_api_path("/users/:id?/posts?page=1"), "/users/{}?/posts");
        assert_eq!(normalize_api_path("/users/:id?foo=1"), "/users/{}");
        assert_eq!(normalize_api_path("/api/items/{id:[0-9]{4}}"), "/api/items/{}");
        assert_eq!(normalize_api_path("/api/items?page=1"), "/api/items");
    }

    #[test]
    fn route_matcher_merges_static_with_exact_param_and_optional() {
        let mut map = HashMap::new();
        map.insert("/api/{}".to_string(), methods(&["GET"]));
        map.insert("/api/items".to_string(), methods(&["POST"]));
        map.insert("/users/{}?".to_string(), methods(&["GET"]));
        map.insert("/users/{}?/posts".to_string(), methods(&["GET"]));
        map.insert("/api/{}/files/{*}".to_string(), methods(&["DELETE"]));
        let matcher = RouteMatcher::new(map);

        let merged = matcher.match_path("/api/{}").unwrap();
        assert!(merged.contains("GET") && merged.contains("POST"), "{merged:?}");
        assert!(matcher.match_path("/users").is_some());
        assert!(matcher.match_path("/users/{}").is_some());
        assert!(matcher.match_path("/users/posts").is_some());
        assert!(matcher.match_path("/users/{}/posts").is_some());
        assert!(matcher.match_path("/api/acme/{}/doc").is_some());
    }

    #[test]
    fn build_module_map_strips_single_py_suffix() {
        let root = std::path::Path::new("/repo");
        let files = vec!["/repo/foo.py.py".to_string()];
        let map = build_module_map(&files, root);
        assert!(map.contains_key("foo.py"), "{map:?}");
        assert!(!map.contains_key("foo"), "{map:?}");
    }

    #[test]
    fn method_set_and_matcher_handle_standard_any_and_custom_verbs() {
        let mut ms = MethodSet::default();
        ms.insert("GET");
        ms.insert("PROPFIND");
        assert!(ms.contains("GET"));
        assert!(ms.contains("PROPFIND"));
        assert!(!ms.contains("POST"));
        assert!(!ms.contains_any());
        assert_eq!(ms.to_sorted_vec(), vec!["GET", "PROPFIND"]);

        let mut any_ms = MethodSet::default();
        any_ms.insert("ANY");
        assert!(any_ms.contains_any());

        let mut map = HashMap::new();
        map.insert("/api/{}".to_string(), ms);
        map.insert("/api/items".to_string(), any_ms.clone());
        let mut get = MethodSet::default();
        get.insert("GET");
        map.insert("/optional/{}?".to_string(), get);
        map.insert("/optional/static".to_string(), any_ms);
        let matcher = MethodRouteMatcher::from_ref(&map);
        let merged = matcher.match_path("/api/{}").unwrap();
        assert!(merged.contains("GET") && merged.contains("PROPFIND") && !merged.contains_any());
        assert!(matcher.match_path("/api/other").unwrap().contains("PROPFIND"));
        assert!(matcher.match_path("/api/items").unwrap().contains_any());
        assert_eq!(matcher.match_path("/optional/{}").unwrap().to_sorted_vec(), ["GET"]);
    }
}
