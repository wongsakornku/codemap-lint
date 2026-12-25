use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::str::FromStr;
use std::sync::LazyLock;

use crate::cache::FileCache;
use crate::discovery::{fnmatch_path, rel_path};
use crate::frameworks::common::{route_match_key, RouteMatcher};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig};

fn web_service(file_rel: &str, config: &ProjectConfig) -> String {
    for svc in &config.services {
        for pat in &svc.web_files {
            if file_rel == pat || fnmatch_path(file_rel, pat) {
                return svc.name.clone();
            }
        }
    }
    String::new()
}

fn is_public_host(host: &str) -> bool {
    if host.is_empty() {
        return false;
    }
    if let Ok(ip) = IpAddr::from_str(host) {
        return match ip {
            IpAddr::V4(v) => !v.is_private() && !v.is_loopback() && !v.is_link_local() && !v.is_unspecified(),
            IpAddr::V6(v) => !v.is_loopback() && !v.is_unspecified(),
        };
    }
    let name = host.trim_end_matches('.').to_lowercase();
    name.contains('.') && ![".localhost", ".local", ".internal", ".test", ".invalid"].iter().any(|s| name.ends_with(s))
}

fn matches_prefix(path: &str, prefix: &str) -> bool {
    path == prefix || path.starts_with(&format!("{prefix}/"))
}

fn python_request_in_scope(path: &str, route_methods: &HashMap<String, HashSet<String>>, prefixes: &[String]) -> bool {
    if prefixes.iter().any(|pref| path == pref.trim_end_matches('/') || path.starts_with(pref)) {
        return true;
    }
    if route_methods.contains_key(path) {
        return true;
    }
    let head = format!("/{}", path.trim_matches('/').split('/').next().unwrap_or(""));
    route_methods.keys().any(|route| route == &head || route.starts_with(&format!("{head}/")) || route.starts_with(&format!("{head}{{")))
}

fn conf_rank(level: &str) -> i32 {
    match level {
        "medium" => 1,
        "high" => 2,
        _ => 0,
    }
}

pub fn check_wiring(facts: &LayerFacts, config: &ProjectConfig, min_confidence: &str) -> Value {
    let conf_threshold = conf_rank(min_confidence);
    let mut route_methods: HashMap<String, HashSet<String>> = HashMap::new();
    let mut route_services: HashMap<String, HashSet<String>> = HashMap::new();
    let mut grouped: HashMap<(String, String, String, String), Vec<((String, usize), Value)>> = HashMap::new();
    for r in &facts.routes {
        if r.mount_unresolved {
            continue;
        }
        let key = route_match_key(&r.path, &r.norm);
        let methods: Vec<String> = r.method.split(',').map(|m| m.trim().to_ascii_uppercase()).filter(|m| !m.is_empty()).collect();
        route_methods.entry(key.clone()).or_default().extend(methods.iter().cloned());
        if !r.service.is_empty() {
            route_services.entry(key.clone()).or_default().insert(r.service.clone());
        }
        for method in methods {
            let mut loc = json!({"file": r.file, "line": r.line, "path": r.path});
            if !r.handler.is_empty() {
                loc["handler"] = json!(r.handler);
            }
            let bucket = grouped.entry((r.service.clone(), method, key.clone(), r.accept.clone())).or_default();
            let loc_key = (r.file.clone(), r.line);
            if let Some(pos) = bucket.iter().position(|(k, _)| *k == loc_key) {
                bucket[pos].1 = loc;
            } else {
                bucket.push((loc_key, loc));
            }
        }
    }
    let base_dup = config.baseline.get("duplicate_routes").cloned().unwrap_or_default();
    let mut duplicate_routes = Vec::new();
    let mut grouped_keys: Vec<_> = grouped.keys().cloned().collect();
    grouped_keys.sort();
    for (service, method, key, _accept) in grouped_keys {
        let locs_list = &grouped[&(service.clone(), method.clone(), key.clone(), _accept.clone())];
        if locs_list.len() <= 1 {
            continue;
        }
        let sig = format!("{method} {key}");
        if base_dup.contains(&sig) || base_dup.contains(&key) {
            continue;
        }
        let locations: Vec<Value> = locs_list.iter().map(|(_, v)| v.clone()).collect();
        let mut entry = json!({"method": method, "path": key, "locations": locations});
        if !service.is_empty() {
            entry["service"] = json!(service);
        }
        duplicate_routes.push(entry);
    }

    let external_proxy_prefixes: Vec<String> = {
        let mut prefs: Vec<_> = facts.proxy_prefixes.iter().filter(|pref| !route_methods.keys().any(|rk| matches_prefix(rk, pref))).cloned().collect();
        prefs.sort();
        prefs
    };

    let mut unmapped_fetches = Vec::new();
    let mut method_mismatches = Vec::new();
    let mut cross_port_fetches = Vec::new();
    let mut unresolved_api_origins = Vec::new();
    let mut unresolved_api_wrappers = Vec::new();
    let mut proxied_fetches = Vec::new();
    let mut external_api_requests = Vec::new();
    let base_unmapped = config.baseline.get("unmapped_fetches").cloned().unwrap_or_default();
    let base_method = config.baseline.get("method_mismatches").cloned().unwrap_or_default();
    let base_cross = config.baseline.get("cross_port_fetches").cloned().unwrap_or_default();
    let base_proxied = config.baseline.get("proxied_fetches").cloned().unwrap_or_default();
    let route_matcher = RouteMatcher::new(route_methods.clone());
    let service_matcher = if config.services.is_empty() { None } else { Some(RouteMatcher::new(route_services)) };
    let mut checked = 0usize;
    let mut matched = 0usize;
    for f in &facts.api_calls {
        if !f.unresolved_arguments.is_empty() {
            let missing_path = f.unresolved_arguments.iter().any(|a| a == "path");
            let reason = if missing_path { "path unavailable for route matching" } else { "HTTP method unavailable for comparison" };
            let mut v = f.to_value();
            v["reason"] = json!(reason);
            unresolved_api_wrappers.push(v);
            if missing_path {
                continue;
            }
        }
        if f.via == "path_ref" || is_public_host(&f.host) {
            continue;
        }
        if f.via == "robot" && !crate::parsers::robot::is_local_robot_request(f) {
            continue;
        }
        if f.file.ends_with(".py") {
            if !python_request_in_scope(&f.norm, &route_methods, &config.api_prefixes) {
                continue;
            }
            if route_matcher.match_path(&f.norm).is_none() {
                continue;
            }
        }
        if f.via == "ref" && f.norm.chars().any(|c| c.is_whitespace()) {
            continue;
        }
        if f.origin_dynamic {
            let mut v = f.to_value();
            v["reason"] = json!("host or base URL could not be determined statically");
            unresolved_api_origins.push(v);
            continue;
        }
        checked += 1;
        let call_conf = conf_rank(f.effective_confidence());
        let allowed = route_matcher.match_path(&f.norm);
        if allowed.is_none() {
            let signature = if let Some(method) = &f.method { format!("{method} {}", f.norm) } else { f.norm.clone() };
            if f.is_relative {
                if let Some(target) = config.external_api.get(&signature) {
                    let mut v = f.to_value();
                    v["target_service"] = json!(target);
                    external_api_requests.push(v);
                    continue;
                }
            }
            if f.is_relative && external_proxy_prefixes.iter().any(|pref| matches_prefix(&f.norm, pref)) {
                if !base_proxied.contains(&f.norm) && !base_proxied.contains(&f.raw) {
                    proxied_fetches.push(f.to_value());
                }
                continue;
            }
            if call_conf >= conf_threshold && !base_unmapped.contains(&f.norm) && !base_unmapped.contains(&f.raw) {
                unmapped_fetches.push(f.to_value());
            }
            continue;
        }
        matched += 1;
        let allowed = allowed.unwrap();
        if let Some(method) = &f.method {
            if !allowed.contains("ANY") && !allowed.contains(method) {
                let sig = format!("{method} {}", f.norm);
                if call_conf >= conf_threshold && !base_method.contains(&sig) && !base_method.contains(&f.norm) {
                    let mut v = f.to_value();
                    let mut allowed_sorted: Vec<_> = allowed.iter().cloned().collect();
                    allowed_sorted.sort();
                    v["allowed"] = json!(allowed_sorted);
                    method_mismatches.push(v);
                }
            }
        }
        if let Some(matcher) = &service_matcher {
            if f.is_relative {
                if let Some(svcs) = matcher.match_path(&f.norm) {
                    if svcs.len() == 1 {
                        let target_svc = svcs.iter().next().unwrap().clone();
                        let caller_svc = web_service(&f.file, config);
                        if caller_svc != target_svc && !base_cross.contains(&f.norm) && !base_cross.contains(&f.raw) {
                            let mut v = f.to_value();
                            v["target_server"] = json!(target_svc);
                            cross_port_fetches.push(v);
                        }
                    }
                }
            }
        }
    }

    let base_events = config.baseline.get("missing_onclick_handlers").cloned().unwrap_or_default();
    let mut missing_onclick = Map::new();
    let mut event_keys: Vec<_> = facts.event_refs.keys().cloned().collect();
    event_keys.sort();
    for fn_name in event_keys {
        if !facts.handler_defs.contains_key(&fn_name) && !base_events.contains(&fn_name) {
            missing_onclick.insert(fn_name.clone(), json!(facts.event_refs[&fn_name].iter().map(|l| l.to_value()).collect::<Vec<_>>()));
        }
    }
    let base_dom = config.baseline.get("missing_dom_ids").cloned().unwrap_or_default();
    let mut known_dom: HashSet<_> = facts.dom_defs.keys().cloned().collect();
    known_dom.extend(base_dom);
    let mut missing_dom = Map::new();
    let mut dom_keys: Vec<_> = facts.dom_refs.keys().cloned().collect();
    dom_keys.sort();
    for el_id in dom_keys {
        if known_dom.contains(&el_id) {
            continue;
        }
        let unresolved: Vec<_> = facts.dom_refs[&el_id]
            .iter()
            .filter(|loc| {
                !facts
                    .dom_fallback_groups
                    .get(&(loc.file.clone(), loc.line))
                    .is_some_and(|alts| alts.iter().any(|alt| known_dom.contains(alt)))
            })
            .map(|l| l.to_value())
            .collect();
        if !unresolved.is_empty() {
            missing_dom.insert(el_id, json!(unresolved));
        }
    }
    let mut unused_window = Map::new();
    let mut win_keys: Vec<_> = facts.window_defs.keys().cloned().collect();
    win_keys.sort();
    for fn_name in win_keys {
        if !facts.window_used.contains(&fn_name) {
            unused_window.insert(fn_name.clone(), json!(facts.window_defs[&fn_name].iter().map(|l| l.to_value()).collect::<Vec<_>>()));
        }
    }

    let mut coverage = json!({
        "route_paths": route_methods.len(),
        "checked_requests": checked,
        "matched_paths": matched,
        "unresolved_origins": unresolved_api_origins.len(),
    });
    if !unresolved_api_wrappers.is_empty() {
        coverage["unresolved_wrapper_calls"] = json!(unresolved_api_wrappers.len());
    }
    json!({
        "coverage": coverage,
        "unresolved_routes": facts.unresolved_routes,
        "duplicate_routes": duplicate_routes,
        "unmapped_fetches": unmapped_fetches,
        "method_mismatches": method_mismatches,
        "cross_port_fetches": cross_port_fetches,
        "unresolved_api_origins": unresolved_api_origins,
        "unresolved_api_wrappers": unresolved_api_wrappers,
        "proxied_fetches": proxied_fetches,
        "external_api_requests": external_api_requests,
        "missing_onclick_handlers": missing_onclick,
        "missing_dom_ids": missing_dom,
        "unused_window_handlers": unused_window,
    })
}

fn one_edit(a: &str, b: &str) -> bool {
    if a == b || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    if ac.len() == bc.len() {
        let diff: Vec<usize> = (0..ac.len()).filter(|i| ac[*i] != bc[*i]).collect();
        return diff.len() == 1 || (diff.len() == 2 && diff[1] == diff[0] + 1 && ac[diff[0]] == bc[diff[1]] && ac[diff[1]] == bc[diff[0]]);
    }
    let (short, long) = if ac.len() < bc.len() { (&ac, &bc) } else { (&bc, &ac) };
    (0..long.len()).any(|i| {
        let mut cand = long.clone();
        cand.remove(i);
        cand == *short
    })
}

const BUILTIN_ENV: &[&str] = &["NODE_ENV", "NEXT_RUNTIME", "VERCEL", "VERCEL_URL", "CI", "PORT", "HOST", "PWD", "HOME", "PATH", "USER", "TZ", "DEBUG"];

pub fn check_config_and_env(facts: &LayerFacts, discovered: &DiscoveredFiles, cache: &mut FileCache, config: &ProjectConfig) -> Value {
    let mut unused_env: Vec<_> = facts.env_decls.keys().filter(|k| !facts.env_reads.contains_key(*k) && !facts.env_sh.contains_key(*k)).cloned().collect();
    unused_env.sort();
    let base_undeclared = config.baseline.get("undeclared_env_reads").cloned().unwrap_or_default();
    let mut undeclared = Vec::new();
    if !facts.env_decls.is_empty() {
        undeclared = facts.env_reads.keys().filter(|k| !facts.env_decls.contains_key(*k) && !BUILTIN_ENV.contains(&k.as_str()) && !base_undeclared.contains(*k)).cloned().collect();
        undeclared.sort();
    }
    let mut unknown_setting_reads = Vec::new();
    let mut unused_settings = Vec::new();
    let mut suspected = Map::new();
    if !facts.config_defs.is_empty() || !facts.config_strict_reads.is_empty() {
        let base_unknown = config.baseline.get("unknown_setting_reads").cloned().unwrap_or_default();
        unknown_setting_reads = facts.config_strict_reads.iter().filter(|k| !facts.config_defs.contains(*k) && !base_unknown.contains(*k)).cloned().collect();
        unknown_setting_reads.sort();
        let mut web_words = HashSet::new();
        static WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([a-z][a-z0-9_]*)\b").unwrap());
        let word_re = &*WORD_RE;
        for fp in discovered.web_files() {
            for caps in word_re.captures_iter(cache.text_ref(&fp)) {
                web_words.insert(caps[1].to_string());
            }
        }
        unused_settings = facts.config_defs.iter().filter(|k| !facts.config_used_keys.contains(*k) && !web_words.contains(*k)).cloned().collect();
        unused_settings.sort();
        let mut known: Vec<_> = facts.config_defs.iter().cloned().collect();
        known.sort();
        let mut keys: Vec<_> = facts.config_typo_candidates.keys().cloned().collect();
        keys.sort();
        for key in keys {
            if facts.config_defs.contains(&key) {
                continue;
            }
            if let Some(close) = known.iter().find(|k| one_edit(&key, k)) {
                suspected.insert(key.clone(), json!(facts.config_typo_candidates[&key].iter().map(|l| l.to_value()).collect::<Vec<_>>()));
                let _ = close;
            }
        }
    }
    let mut duplicate_helpers = Map::new();
    if !config.duplicate_helpers.python.is_empty() {
        for (name, locs) in &facts.py_top_defs {
            if let Some(canon) = config.duplicate_helpers.python.get(name) {
                let extras: Vec<_> = locs.iter().filter(|loc| loc.file != *canon).map(|loc| {
                    let mut v = loc.to_value();
                    v["canonical"] = json!(canon);
                    v
                }).collect();
                if !extras.is_empty() {
                    duplicate_helpers.insert(name.clone(), json!(extras));
                }
            }
        }
    }
    if !config.duplicate_helpers.js.is_empty() {
        for (name, locs) in &facts.js_defs {
            if let Some(allowed) = config.duplicate_helpers.js.get(name) {
                let extras: Vec<_> = locs.iter().filter(|loc| !allowed.iter().any(|a| a == &loc.file)).map(|loc| {
                    let mut v = loc.to_value();
                    v["canonical"] = json!(allowed.join(", "));
                    v
                }).collect();
                if !extras.is_empty() {
                    duplicate_helpers.insert(name.clone(), json!(extras));
                }
            }
        }
    }
    json!({
        "unknown_setting_reads": unknown_setting_reads,
        "unused_settings": unused_settings,
        "unused_env_example": unused_env,
        "undeclared_env_reads": undeclared,
        "suspected_setting_typos": suspected,
        "duplicate_helpers": duplicate_helpers,
    })
}

const DOC_PATH_EXT: &[&str] = &[
    ".py", ".js", ".mjs", ".ts", ".tsx", ".vue", ".html", ".htm", ".css", ".md", ".sh",
    ".toml", ".txt", ".json", ".yml", ".yaml", ".properties", ".go", ".gohtml", ".tmpl", ".templ",
    ".dart", ".robot",
];
const DOC_PLACEHOLDERS: &[&str] = &["id", "dom_id", "x", "fn", "key", "name", "query", "file", "path"];
const DOC_SKIP_WORDS: &[&str] = &["true", "false", "none", "null", "and", "or", "not", "all"];
const DOC_BUILTINS: &[&str] = &[
    "toISOString", "toJSON", "toString", "valueOf", "hasOwnProperty",
    "stringify", "parseInt", "parseFloat", "encodeURIComponent", "decodeURIComponent",
    "addEventListener", "removeEventListener", "querySelector", "querySelectorAll",
    "getElementById", "getElementsByClassName", "createElement", "appendChild",
    "setTimeout", "setInterval", "clearTimeout", "clearInterval",
    "JSON.stringify", "JSON.parse", "Object.keys", "Object.values", "Object.entries",
];

pub(crate) fn doc_file_path(tok: &str) -> String {
    tok.split(['#', '?', ':']).next().unwrap_or(tok).to_string()
}

fn name_known(val: &str, words: &HashSet<String>) -> bool {
    if words.contains(val) || DOC_BUILTINS.contains(&val) {
        return true;
    }
    let prefix = format!("{val}_");
    words.iter().any(|w| w.starts_with(&prefix))
}

fn disk_path_index(root: &std::path::Path, config: &ProjectConfig, source_root: Option<&std::path::Path>) -> (HashSet<String>, HashSet<String>) {
    let matcher = crate::discovery::GitIgnoreMatcher::with_source_root(root, &config.exclude, source_root);
    let mut disk_rels = HashSet::new();
    let mut basenames = HashSet::new();

    fn walk(
        dir_path: &std::path::Path,
        cur_rel: &str,
        matcher: &crate::discovery::GitIgnoreMatcher,
        disk_rels: &mut HashSet<String>,
        basenames: &mut HashSet<String>,
    ) {
        let Ok(entries) = std::fs::read_dir(dir_path) else { return };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(ft) = entry.file_type() else { continue };
            let rel = if cur_rel.is_empty() { name.clone() } else { format!("{cur_rel}/{name}") };
            if ft.is_dir() {
                if crate::discovery::DEFAULT_IGNORED_DIRS.contains(&name.as_str()) || name.ends_with(".egg-info") {
                    continue;
                }
                if rel.starts_with(".claude/worktrees/") || crate::discovery::is_worktree_rel(&rel) {
                    continue;
                }
                if matcher.is_excluded(&rel, true) {
                    continue;
                }
                walk(&entry.path(), &rel, matcher, disk_rels, basenames);
                continue;
            }
            if !ft.is_file() || matcher.is_excluded(&rel, false) {
                continue;
            }
            disk_rels.insert(rel);
            basenames.insert(name);
        }
    }

    walk(root, "", &matcher, &mut disk_rels, &mut basenames);
    (disk_rels, basenames)
}

fn is_sibling_path(val: &str, root: &std::path::Path) -> bool {
    let raw = doc_file_path(val);
    let rel = raw.trim_end_matches('/');
    let first = rel.split('/').next().unwrap_or("");
    if first.is_empty() || root.join(first).exists() {
        return false;
    }
    root.parent().is_some_and(|p| p.join(rel).exists())
}

static DOC_ABS_PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[^\w./])(/[^`\s]+)").unwrap());
static DOC_PATH_SEGMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_$][\w$-]*$").unwrap());
static DOC_DOM_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#[A-Za-z][\w-]*$").unwrap());
static DOC_UPPERCASE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z0-9/]+$").unwrap());
static DOC_DOT_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\.[\w-]+$").unwrap());
static DOC_CALL_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(.*\)$").unwrap());
static DOC_QUALIFIED_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*$").unwrap());
static DOC_CAMEL_CASE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[a-z][A-Z]").unwrap());
static DOC_PASCAL_CASE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z][a-z]+[A-Z]\w*$").unwrap());

fn line_has_external_abs_path(line: &str, root: &std::path::Path) -> bool {
    let root_text = root.to_string_lossy().to_string();
    for caps in DOC_ABS_PATH.captures_iter(line) {
        let p = std::path::Path::new(&caps[1]);
        if p.exists() {
            let resolved = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            if !resolved.to_string_lossy().starts_with(&root_text) {
                return true;
            }
        }
    }
    false
}

fn is_non_repo_slash_token(val: &str, root: &std::path::Path, words: &HashSet<String>, repo_dirs: &HashSet<String>) -> bool {
    if !val.contains('/') || val.ends_with('/') || val.starts_with('.') || DOC_PATH_EXT.iter().any(|e| val.ends_with(e)) {
        return false;
    }
    if val.rsplit('/').next().is_some_and(|last| last.contains('.')) {
        return false;
    }
    let segs: Vec<&str> = val.split('/').collect();
    if !segs.is_empty() && segs.iter().all(|s| DOC_PATH_SEGMENT.is_match(s) && words.contains(*s)) {
        return true;
    }
    let first = segs.first().copied().unwrap_or("");
    if !first.is_empty() && !repo_dirs.contains(first) && !root.join(first).is_dir() {
        return true;
    }
    false
}

fn doc_path_exists(tok: &str, root: &std::path::Path, rel_paths: &HashSet<String>, basenames: &HashSet<String>) -> bool {
    let t = doc_file_path(tok).trim_end_matches('/').to_string();
    if t.is_empty() || rel_paths.contains(&t) || root.join(&t).exists() {
        return true;
    }
    if !t.contains('/') {
        return basenames.contains(&t);
    }
    rel_paths.iter().any(|rp| rp.ends_with(&format!("/{t}")))
}

fn doc_candidates(tok: &str, root: &std::path::Path, api_prefixes: &[String]) -> Vec<(String, String)> {
    let t = tok.trim().trim_end_matches(['.', ',', ';']).to_string();
    if t.is_empty() || t.contains(' ') || t.chars().any(|c| "<>{}|*…".contains(c)) || t.starts_with('-') || t.starts_with('$') || t.starts_with("http") || t.starts_with('~') || t.contains("...") {
        return Vec::new();
    }
    for pref in api_prefixes {
        if t.starts_with(pref) {
            return if t.trim_end_matches('/') != pref.trim_end_matches('/') { vec![("route".into(), t)] } else { Vec::new() };
        }
    }
    if t.starts_with('/') {
        return Vec::new();
    }
    if t.starts_with('#') && DOC_DOM_ID.is_match(&t) {
        let id = t[1..].to_string();
        return if DOC_PLACEHOLDERS.contains(&id.as_str()) { Vec::new() } else { vec![("dom_id".into(), id)] };
    }
    if DOC_UPPERCASE.is_match(&t) {
        return Vec::new();
    }
    let file_path = doc_file_path(&t);
    if t.contains('/') || DOC_PATH_EXT.iter().any(|e| file_path.ends_with(e)) || t.starts_with('.') {
        if DOC_PATH_EXT.contains(&t.as_str()) {
            return Vec::new();
        }
        if t.ends_with('/') && crate::discovery::DEFAULT_IGNORED_DIRS.contains(&t.trim_end_matches('/')) {
            return Vec::new();
        }
        if DOC_DOT_NAME.is_match(&t) && !root.join(&t).exists() && !DOC_PATH_EXT.iter().any(|e| t.ends_with(e)) {
            return Vec::new();
        }
        return vec![("path".into(), t)];
    }
    let mut name = t;
    if name.contains('=') {
        name = name.split('=').next().unwrap_or("").trim().to_string();
    }
    name = DOC_CALL_SUFFIX.replace(&name, "").into_owned();
    if name.starts_with("mcp__") && name[5..].contains("__") {
        return Vec::new();
    }
    if !DOC_QUALIFIED_NAME.is_match(&name) {
        return Vec::new();
    }
    let parts: Vec<&str> = name.split('.').collect();
    let last = *parts.last().unwrap_or(&"");
    if last.len() < 4 || DOC_SKIP_WORDS.contains(&last.to_ascii_lowercase().as_str()) {
        return Vec::new();
    }
    if parts.len() == 1 && !(last.contains('_') || DOC_CAMEL_CASE.is_match(last) || DOC_PASCAL_CASE.is_match(last)) {
        return Vec::new();
    }
    parts.into_iter().filter(|p| p.len() >= 3 && !DOC_SKIP_WORDS.contains(&p.to_ascii_lowercase().as_str())).map(|p| ("name".into(), p.to_string())).collect()
}

pub fn check_docs(root: &std::path::Path, cache: &mut FileCache, discovered: &DiscoveredFiles, facts: &LayerFacts, config: &ProjectConfig, doc_files: Option<&[String]>) -> Value {
    static TICK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").unwrap());
    static HISTORY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:removed|deleted|retired|deprecated|known gap)\b").unwrap());
    static EXTERNAL_HEADING_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:mcp|gate)\b").unwrap());
    static HOME_FILE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"~/[^\s`]*?/([A-Za-z0-9._-]+\.[A-Za-z0-9]+)").unwrap());
    static DOTTED_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)+$").unwrap());
    static WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z_$][\w$-]*").unwrap());
    let tick = &*TICK_RE;
    let history = &*HISTORY_RE;
    let external_heading = &*EXTERNAL_HEADING_RE;
    let home_file_re = &*HOME_FILE_RE;
    let dotted_re = &*DOTTED_RE;
    let extra_hist = if config.docs.history_patterns.is_empty() {
        None
    } else {
        Regex::new(&format!("(?i){}", config.docs.history_patterns.join("|"))).ok()
    };
    let mut words = HashSet::new();
    let word_re = &*WORD_RE;
    let corpus: Vec<String> = discovered.py_files.iter()
        .chain(discovered.py_test_files.iter())
        .chain(discovered.html_files.iter())
        .chain(discovered.jsp_files.iter())
        .chain(discovered.js_files.iter())
        .chain(discovered.ts_files.iter())
        .chain(discovered.ts_test_files.iter())
        .chain(discovered.java_files.iter())
        .chain(discovered.java_test_files.iter())
        .chain(discovered.go_files.iter())
        .chain(discovered.go_test_files.iter())
        .chain(discovered.rust_files.iter())
        .chain(discovered.rust_test_files.iter())
        .chain(discovered.spring_config_files.iter())
        .chain(discovered.css_files.iter())
        .chain(discovered.other_files.iter().filter(|fp| !fp.ends_with(".md")))
        .chain(discovered.all_files.iter().filter(|fp| fp.ends_with(".dart") || fp.ends_with(".robot")))
        .cloned()
        .collect();
    for fp in &corpus {
        for m in word_re.find_iter(cache.text_ref(fp)) {
            words.insert(m.as_str().to_string());
        }
    }
    for fp in discovered.py_files.iter().chain(discovered.py_test_files.iter()).chain(discovered.js_files.iter()).chain(discovered.ts_files.iter()).chain(discovered.ts_test_files.iter()).chain(discovered.go_files.iter()).chain(discovered.go_test_files.iter()).chain(discovered.rust_files.iter()).chain(discovered.rust_test_files.iter()).chain(discovered.java_files.iter()).chain(discovered.java_test_files.iter()).chain(discovered.shell_files.iter()) {
        if let Some(stem) = std::path::Path::new(fp).file_stem().and_then(|s| s.to_str()) {
            words.insert(stem.to_string());
        }
    }
    let rel_paths: HashSet<String> = discovered.all_files.iter().map(|fp| rel_path(fp, root)).collect();
    let basenames: HashSet<String> = rel_paths.iter().map(|r| r.rsplit('/').next().unwrap_or(r).to_string()).collect();
    let repo_dirs: HashSet<String> = rel_paths
        .iter()
        .flat_map(|rp| {
            let parts: Vec<&str> = rp.split('/').collect();
            if parts.len() > 1 { parts[..parts.len() - 1].iter().map(|s| s.to_string()).collect::<Vec<_>>() } else { Vec::new() }
        })
        .collect();
    let mut route_methods: HashMap<String, HashSet<String>> = HashMap::new();
    for r in &facts.routes {
        if r.mount_unresolved { continue; }
        let key = crate::frameworks::common::route_match_key(&r.path, &r.norm);
        route_methods.entry(key).or_default().extend(r.method.split(',').map(|m| m.trim().to_ascii_uppercase()).filter(|m| !m.is_empty()));
    }
    let route_matcher = crate::frameworks::common::RouteMatcher::new(route_methods);
    let exact_ignores: HashSet<String> = config.docs.ignore_tokens.iter().filter(|t| !t.contains('*') && !t.contains('?') && !t.contains('[')).cloned().collect();
    let glob_ignores: Vec<String> = config.docs.ignore_tokens.iter().filter(|t| t.contains('*') || t.contains('?') || t.contains('[')).cloned().collect();
    let is_ignored = |value: &str| {
        exact_ignores.contains(value) || glob_ignores.iter().any(|pat| fnmatch_path(value, pat))
    };
    let patterns = if let Some(files) = doc_files {
        if files.is_empty() { config.docs.files.clone() } else { files.to_vec() }
    } else {
        config.docs.files.clone()
    };
    let mut targets = Vec::new();
    let mut missing_docs = Vec::new();
    let mut seen = HashSet::new();
    for g in &patterns {
        let mut norm = g.replace('\\', "/");
        while let Some(stripped) = norm.strip_prefix("./") {
            norm = stripped.to_string();
        }
        let matched: Vec<String> = if std::path::Path::new(g).is_absolute() {
            vec![g.clone()]
        } else if !norm.contains('*') && !norm.contains('?') && !norm.contains('[') {
            let cand = root.join(&norm);
            if cand.is_file() { vec![cand.to_string_lossy().to_string()] } else { Vec::new() }
        } else {
            discovered.doc_files.iter().filter(|fp| fnmatch_path(&rel_path(fp, root), &norm)).cloned().collect()
        };
        let mut found = false;
        for fp in matched {
            let abs = std::fs::canonicalize(&fp).unwrap_or_else(|_| std::path::PathBuf::from(&fp));
            let abs_s = abs.to_string_lossy().to_string();
            let rel_fp = rel_path(&abs_s, root);
            if cache.source_root().is_none_or(|root| abs.starts_with(root))
                && abs.is_file() && !crate::discovery::is_worktree_rel(&rel_fp) {
                found = true;
                if seen.insert(abs_s.clone()) {
                    targets.push(abs_s);
                }
            }
        }
        if doc_files.is_some() && !found {
            missing_docs.push(g.clone());
        }
    }
    let mut home_basenames = HashSet::new();
    for fp in &targets {
        for line in cache.read_lines(fp) {
            for caps in home_file_re.captures_iter(&line) {
                home_basenames.insert(caps[1].to_string());
            }
        }
    }
    let mut disk_index: Option<(HashSet<String>, HashSet<String>)> = None;
    let mut missing = Vec::new();
    let mut docs_checked = Vec::new();
    for fp in &targets {
        let rel = rel_path(fp, root);
        docs_checked.push(rel.clone());
        let mut in_fence = false;
        let mut in_gaps = false;
        let mut in_external = false;
        for (idx, line) in cache.read_lines(fp).into_iter().enumerate() {
            if line.trim_start().starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            if line.starts_with('#') && !in_fence {
                in_gaps = line.to_ascii_lowercase().contains("known gaps");
                in_external = external_heading.is_match(&line);
            }
            if in_fence || in_gaps || history.is_match(&line) || extra_hist.as_ref().is_some_and(|r| r.is_match(&line)) {
                continue;
            }
            let line_external = line.contains("~/") || line_has_external_abs_path(&line, root);
            let ticks: Vec<String> = tick.captures_iter(&line).map(|c| c[1].to_string()).collect();
            let sibling_on_line = ticks.iter().any(|t| is_sibling_path(t, root));
            for tok in ticks {
                if is_ignored(&tok) {
                    continue;
                }
                let clean_tok = tok.trim().trim_end_matches(['.', ',', ';']);
                if !clean_tok.contains('/')
                    && clean_tok.contains('.')
                    && !DOC_PATH_EXT.iter().any(|e| doc_file_path(clean_tok).ends_with(e))
                    && dotted_re.is_match(clean_tok)
                {
                    let head = clean_tok.split('.').next().unwrap_or("");
                    if !words.contains(head) && !DOC_BUILTINS.contains(&head) {
                        continue;
                    }
                }
                for (kind, val) in doc_candidates(&tok, root, &config.api_prefixes) {
                    if is_ignored(&val) || (kind == "path" && is_ignored(&doc_file_path(&val))) {
                        continue;
                    }
                    let mut ok = match kind.as_str() {
                        "name" => name_known(&val, &words) || in_external,
                        "path" => doc_path_exists(&val, root, &rel_paths, &basenames) || is_non_repo_slash_token(&val, root, &words, &repo_dirs),
                        "route" => route_matcher.match_path(&crate::frameworks::common::normalize_api_path(&val)).is_some(),
                        "dom_id" => facts.dom_defs.contains_key(&val),
                        _ => true,
                    };
                    if !ok && kind == "path" {
                        let di = disk_index.get_or_insert_with(|| disk_path_index(root, config, cache.source_root()));
                        ok = doc_path_exists(&val, root, &di.0, &di.1);
                    }
                    if !ok && kind == "path" {
                        let fp_val = doc_file_path(&val);
                        let path_name = fp_val.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                        ok = line_external || sibling_on_line || is_sibling_path(&val, root) || home_basenames.contains(path_name);
                    }
                    if !ok {
                        missing.push(json!({"file": rel, "line": idx + 1, "kind": kind, "token": tok, "missing": val}));
                    }
                }
            }
        }
    }
    let mut out = json!({"docs_checked": docs_checked, "missing": missing});
    if !missing_docs.is_empty() {
        out["missing_docs"] = json!(missing_docs);
    }
    out
}
