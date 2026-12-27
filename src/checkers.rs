use rayon::prelude::*;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::str::FromStr;
use std::sync::LazyLock;

use crate::cache::FileCache;
use crate::discovery::{fnmatch_path, rel_path};
use crate::frameworks::common::{route_match_key, MethodRouteMatcher, MethodSet, RouteMatcher};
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
            IpAddr::V6(v) => {
                if let Some(v4) = v.to_ipv4_mapped() {
                    return !v4.is_private()
                        && !v4.is_loopback()
                        && !v4.is_link_local()
                        && !v4.is_unspecified();
                }
                let seg0 = v.segments()[0];
                let is_ula = (seg0 & 0xfe00) == 0xfc00;
                let is_link_local = (seg0 & 0xffc0) == 0xfe80;
                !v.is_loopback() && !v.is_unspecified() && !is_ula && !is_link_local
            }
        };
    }
    let name = host.trim_end_matches('.').to_lowercase();
    name.contains('.') && ![".localhost", ".local", ".internal", ".test", ".invalid"].iter().any(|s| name.ends_with(s))
}

fn matches_prefix(path: &str, prefix: &str) -> bool {
    path == prefix || path.starts_with(&format!("{prefix}/"))
}

fn python_request_in_scope(
    path: &str,
    route_methods: &HashMap<String, MethodSet>,
    route_heads: &HashSet<String>,
    prefixes: &[String],
) -> bool {
    if prefixes.iter().any(|pref| matches_prefix(path, pref.trim_end_matches('/'))) {
        return true;
    }
    if route_methods.contains_key(path) {
        return true;
    }
    let head = format!("/{}", path.trim_matches('/').split('/').next().unwrap_or(""));
    route_heads.contains(&head)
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
    let mut route_methods: HashMap<String, MethodSet> = HashMap::with_capacity(facts.routes.len());
    let mut route_services: HashMap<String, HashSet<String>> = HashMap::new();
    let has_services = !config.services.is_empty();
    let mut grouped: HashMap<(String, String, String, String), Vec<usize>> = HashMap::with_capacity(facts.routes.len());
    for (idx, r) in facts.routes.iter().enumerate() {
        if r.mount_unresolved {
            continue;
        }
        let key = route_match_key(&r.path, &r.norm);
        if has_services && !r.service.is_empty() {
            route_services.entry(key.clone()).or_default().insert(r.service.clone());
        }
        let ms = route_methods.entry(key.clone()).or_default();
        for raw_m in r.method.split(',') {
            let trimmed = raw_m.trim();
            if trimmed.is_empty() {
                continue;
            }
            let method = trimmed.to_ascii_uppercase();
            ms.insert(&method);
            let bucket = grouped
                .entry((r.service.clone(), method, key.clone(), r.accept.clone()))
                .or_default();
            if let Some(pos) = bucket
                .iter()
                .position(|&i| facts.routes[i].file == r.file && facts.routes[i].line == r.line)
            {
                bucket[pos] = idx;
            } else {
                bucket.push(idx);
            }
        }
    }
    let base_dup = config.baseline.get("duplicate_routes");
    type DupEntry<'a> = ((&'a str, &'a str, &'a str, &'a str), &'a Vec<usize>);
    let mut dup_entries: Vec<DupEntry<'_>> = grouped
        .iter()
        .filter(|(_, locs)| locs.len() > 1)
        .map(|(k, v)| ((k.0.as_str(), k.1.as_str(), k.2.as_str(), k.3.as_str()), v))
        .collect();
    dup_entries.sort_by_key(|(k, _)| *k);
    let mut duplicate_routes = Vec::with_capacity(dup_entries.len());
    for ((service, method, key, _accept), locs_list) in dup_entries {
        if base_dup.is_some_and(|b| b.contains(&format!("{method} {key}")) || b.contains(key)) {
            continue;
        }
        let locations: Vec<Value> = locs_list
            .iter()
            .map(|&i| {
                let r = &facts.routes[i];
                let mut loc = json!({"file": r.file, "line": r.line, "path": r.path});
                if !r.handler.is_empty() {
                    loc["handler"] = json!(r.handler);
                }
                loc
            })
            .collect();
        let mut entry = json!({"method": method, "path": key, "locations": locations});
        if !service.is_empty() {
            entry["service"] = json!(service);
        }
        duplicate_routes.push(entry);
    }

    let mut route_heads: HashSet<String> = HashSet::new();
    let mut route_prefixes: HashSet<String> = HashSet::new();
    for rk in route_methods.keys() {
        let trimmed = rk.trim_matches('/');
        if let Some(first) = trimmed.split(['/', '{']).next()
            && (!first.is_empty() || rk == "/") {
                route_heads.insert(format!("/{first}"));
            }
        route_prefixes.insert(rk.clone());
        let mut cur = rk.as_str();
        while let Some((parent, _)) = cur.rsplit_once('/') {
            if parent.is_empty() {
                break;
            }
            if !route_prefixes.insert(parent.to_string()) {
                break;
            }
            cur = parent;
        }
    }
    let external_proxy_prefixes: Vec<String> = {
        let mut prefs: Vec<_> = facts
            .proxy_prefixes
            .iter()
            .filter(|pref| !route_prefixes.contains(*pref))
            .cloned()
            .collect();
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
    let base_unmapped = config.baseline.get("unmapped_fetches");
    let base_method = config.baseline.get("method_mismatches");
    let base_cross = config.baseline.get("cross_port_fetches");
    let base_proxied = config.baseline.get("proxied_fetches");
    let route_matcher = MethodRouteMatcher::from_ref(&route_methods);
    let service_matcher = if has_services { Some(RouteMatcher::new(route_services)) } else { None };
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
            if !python_request_in_scope(&f.norm, &route_methods, &route_heads, &config.api_prefixes)
                && route_matcher.match_path(&f.norm).is_none()
            {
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
            if f.is_relative
                && let Some(target) = config.external_api.get(&signature) {
                    let mut v = f.to_value();
                    v["target_service"] = json!(target);
                    external_api_requests.push(v);
                    continue;
                }
            if f.is_relative && external_proxy_prefixes.iter().any(|pref| matches_prefix(&f.norm, pref)) {
                if !base_proxied.is_some_and(|b| b.contains(&f.norm) || b.contains(&f.raw)) {
                    proxied_fetches.push(f.to_value());
                }
                continue;
            }
            if call_conf >= conf_threshold && !base_unmapped.is_some_and(|b| b.contains(&f.norm) || b.contains(&f.raw)) {
                unmapped_fetches.push(f.to_value());
            }
            continue;
        }
        matched += 1;
        let allowed = allowed.unwrap();
        if let Some(method) = &f.method
            && !allowed.contains_any() && !allowed.contains(method) {
                let sig = format!("{method} {}", f.norm);
                if call_conf >= conf_threshold && !base_method.is_some_and(|b| b.contains(&sig) || b.contains(&f.norm)) {
                    let mut v = f.to_value();
                    v["allowed"] = json!(allowed.to_sorted_vec());
                    method_mismatches.push(v);
                }
            }
        if let Some(matcher) = &service_matcher
            && f.is_relative
                && let Some(svcs) = matcher.match_wiring_path(&f.norm)
                    && svcs.len() == 1 {
                        let target_svc = svcs.iter().next().unwrap().clone();
                        let caller_svc = web_service(&f.file, config);
                        if caller_svc != target_svc && !base_cross.is_some_and(|b| b.contains(&f.norm) || b.contains(&f.raw)) {
                            let mut v = f.to_value();
                            v["target_server"] = json!(target_svc);
                            cross_port_fetches.push(v);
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
    if a == b {
        return false;
    }
    if a.is_ascii() && b.is_ascii() {
        let ab = a.as_bytes();
        let bb = b.as_bytes();
        if ab.len().abs_diff(bb.len()) > 1 {
            return false;
        }
        if ab.len() == bb.len() {
            let mut first_diff = None;
            let mut second_diff = None;
            for i in 0..ab.len() {
                if ab[i] != bb[i] {
                    if first_diff.is_none() {
                        first_diff = Some(i);
                    } else if second_diff.is_none() {
                        second_diff = Some(i);
                    } else {
                        return false;
                    }
                }
            }
            return match (first_diff, second_diff) {
                (Some(_), None) => true,
                (Some(i), Some(j)) => j == i + 1 && ab[i] == bb[j] && ab[j] == bb[i],
                _ => false,
            };
        }
        let (short, long) = if ab.len() < bb.len() { (ab, bb) } else { (bb, ab) };
        let (mut si, mut li) = (0usize, 0usize);
        let mut skipped = false;
        while si < short.len() && li < long.len() {
            if short[si] == long[li] {
                si += 1;
                li += 1;
            } else if !skipped {
                skipped = true;
                li += 1;
            } else {
                return false;
            }
        }
        return true;
    }
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    if ac.len().abs_diff(bc.len()) > 1 {
        return false;
    }
    if ac.len() == bc.len() {
        let mut first_diff = None;
        let mut second_diff = None;
        for i in 0..ac.len() {
            if ac[i] != bc[i] {
                if first_diff.is_none() {
                    first_diff = Some(i);
                } else if second_diff.is_none() {
                    second_diff = Some(i);
                } else {
                    return false;
                }
            }
        }
        return match (first_diff, second_diff) {
            (Some(_), None) => true,
            (Some(i), Some(j)) => j == i + 1 && ac[i] == bc[j] && ac[j] == bc[i],
            _ => false,
        };
    }
    let (short, long) = if ac.len() < bc.len() { (&ac, &bc) } else { (&bc, &ac) };
    let (mut si, mut li) = (0usize, 0usize);
    let mut skipped = false;
    while si < short.len() && li < long.len() {
        if short[si] == long[li] {
            si += 1;
            li += 1;
        } else if !skipped {
            skipped = true;
            li += 1;
        } else {
            return false;
        }
    }
    true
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
        let mut known_by_len: HashMap<usize, Vec<&str>> = HashMap::new();
        for k in &known {
            known_by_len.entry(k.chars().count()).or_default().push(k.as_str());
        }
        let mut keys: Vec<_> = facts.config_typo_candidates.keys().cloned().collect();
        keys.sort();
        for key in keys {
            if facts.config_defs.contains(&key) {
                continue;
            }
            let klen = key.chars().count();
            let mut found = false;
            for cand_len in klen.saturating_sub(1)..=klen + 1 {
                if let Some(bucket) = known_by_len.get(&cand_len)
                    && bucket.iter().any(|k| one_edit(&key, k)) {
                        found = true;
                        break;
                    }
            }
            if found {
                suspected.insert(key.clone(), json!(facts.config_typo_candidates[&key].iter().map(|l| l.to_value()).collect::<Vec<_>>()));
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

fn name_known(val: &str, words: &HashSet<String>, word_prefixes: &HashSet<String>) -> bool {
    words.contains(val) || DOC_BUILTINS.contains(&val) || word_prefixes.contains(val)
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

fn line_has_external_abs_path(line: &str, root: &std::path::Path, abs_cache: &mut HashMap<String, bool>) -> bool {
    let canon_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    for caps in DOC_ABS_PATH.captures_iter(line) {
        let raw = &caps[1];
        let is_ext = if let Some(&cached) = abs_cache.get(raw) {
            cached
        } else {
            let p = std::path::Path::new(raw);
            let ext = if p.exists() {
                let resolved = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                !resolved.starts_with(&canon_root)
            } else {
                false
            };
            abs_cache.insert(raw.to_string(), ext);
            ext
        };
        if is_ext {
            return true;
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

fn build_by_basename(rel_paths: &HashSet<String>) -> HashMap<String, Vec<String>> {
    let mut index: HashMap<String, Vec<String>> = HashMap::new();
    for rp in rel_paths {
        let base = rp.rsplit('/').next().unwrap_or(rp);
        index.entry(base.to_string()).or_default().push(rp.clone());
    }
    index
}

fn doc_path_exists(
    tok: &str,
    root: &std::path::Path,
    rel_paths: &HashSet<String>,
    by_basename: &HashMap<String, Vec<String>>,
) -> bool {
    let t = doc_file_path(tok).trim_end_matches('/').to_string();
    if t.is_empty() || rel_paths.contains(&t) || root.join(&t).exists() {
        return true;
    }
    let Some((_, base)) = t.rsplit_once('/') else {
        return by_basename.contains_key(&t);
    };
    let Some(cands) = by_basename.get(base) else {
        return false;
    };
    let suffix = format!("/{t}");
    cands.iter().any(|rp| rp.ends_with(&suffix))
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
    cache.prepare_texts(&corpus);
    for fp in &corpus {
        cache.text_ref(fp);
    }
    let corpus_texts: Vec<&str> = corpus.iter().filter_map(|fp| cache.loaded_text(fp)).collect();
    let mut words: HashSet<String> = corpus_texts
        .par_iter()
        .fold(HashSet::new, |mut acc, text| {
            for m in word_re.find_iter(text) {
                acc.insert(m.as_str().to_string());
            }
            acc
        })
        .reduce(HashSet::new, |mut a, b| {
            if a.len() < b.len() {
                let mut b = b;
                b.extend(a);
                b
            } else {
                a.extend(b);
                a
            }
        });
    for fp in discovered.py_files.iter().chain(discovered.py_test_files.iter()).chain(discovered.js_files.iter()).chain(discovered.ts_files.iter()).chain(discovered.ts_test_files.iter()).chain(discovered.go_files.iter()).chain(discovered.go_test_files.iter()).chain(discovered.rust_files.iter()).chain(discovered.rust_test_files.iter()).chain(discovered.java_files.iter()).chain(discovered.java_test_files.iter()).chain(discovered.shell_files.iter()) {
        if let Some(stem) = std::path::Path::new(fp).file_stem().and_then(|s| s.to_str()) {
            words.insert(stem.to_string());
        }
    }
    let mut word_prefixes: HashSet<String> = HashSet::new();
    for w in &words {
        for (idx, b) in w.bytes().enumerate() {
            if b == b'_' && idx > 0 {
                word_prefixes.insert(w[..idx].to_string());
            }
        }
    }
    let rel_paths: HashSet<String> = discovered.all_files.iter().map(|fp| rel_path(fp, root)).collect();
    let by_basename = build_by_basename(&rel_paths);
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
    type DiskIndex = (HashSet<String>, HashMap<String, Vec<String>>);
    let mut disk_index: Option<DiskIndex> = None;
    let mut abs_path_cache: HashMap<String, bool> = HashMap::new();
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
            let line_external = line.contains("~/") || line_has_external_abs_path(&line, root, &mut abs_path_cache);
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
                        "name" => name_known(&val, &words, &word_prefixes) || in_external,
                        "path" => doc_path_exists(&val, root, &rel_paths, &by_basename) || is_non_repo_slash_token(&val, root, &words, &repo_dirs),
                        "route" => route_matcher.match_path(&crate::frameworks::common::normalize_api_path(&val)).is_some(),
                        "dom_id" => facts.dom_defs.contains_key(&val),
                        _ => true,
                    };
                    if !ok && kind == "path" {
                        let di = disk_index.get_or_insert_with(|| {
                            let (disk_rels, _) = disk_path_index(root, config, cache.source_root());
                            let idx = build_by_basename(&disk_rels);
                            (disk_rels, idx)
                        });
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
    const AGENT_DOC_MAX_BYTES: u64 = 32 * 1024;
    let mut agent_doc_issues = Vec::new();
    let check_agent_root = doc_files.is_none()
        || docs_checked.iter().any(|d| d == "AGENTS.md" || d == "CLAUDE.md");
    if check_agent_root {
        let agents_path = root.join("AGENTS.md");
        let claude_path = root.join("CLAUDE.md");
        let agents_meta = std::fs::symlink_metadata(&agents_path).ok();
        let claude_meta = std::fs::symlink_metadata(&claude_path).ok();
        for (name, path, meta) in [
            ("AGENTS.md", &agents_path, &agents_meta),
            ("CLAUDE.md", &claude_path, &claude_meta),
        ] {
            let real_meta = if meta.is_some() {
                match cache.source_root() {
                    Some(sr) => crate::discovery::canonical_within_root(path, sr)
                        .and_then(|p| std::fs::metadata(p).ok()),
                    None => std::fs::metadata(path).ok(),
                }
            } else {
                None
            };
            if let Some(real_meta) = real_meta
                && real_meta.is_file()
                && real_meta.len() > AGENT_DOC_MAX_BYTES
            {
                let len = real_meta.len();
                agent_doc_issues.push(json!({
                    "file": name,
                    "kind": "size_limit",
                    "bytes": len,
                    "limit": AGENT_DOC_MAX_BYTES,
                    "message": format!("{name} is {len} bytes (exceeds 32 KiB Codex instruction limit)")
                }));
            }
        }
        if let (Some(am), Some(cm)) = (&agents_meta, &claude_meta) {
            let resolve = |p: &std::path::Path| match cache.source_root() {
                Some(sr) => crate::discovery::canonical_within_root(p, sr),
                None => p.canonicalize().ok(),
            };
            let agents_real = resolve(&agents_path);
            let claude_real = resolve(&claude_path);
            let is_linked_symlink = (am.file_type().is_symlink() || cm.file_type().is_symlink())
                && matches!((&agents_real, &claude_real), (Some(a), Some(b)) if a == b);
            let agents_text = if is_linked_symlink {
                String::new()
            } else {
                agents_real
                    .as_deref()
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .unwrap_or_default()
            };
            let claude_text = if is_linked_symlink {
                String::new()
            } else {
                claude_real
                    .as_deref()
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .unwrap_or_default()
            };
            let has_include = claude_text.contains("@AGENTS.md") || agents_text.contains("@CLAUDE.md");
            if !is_linked_symlink && !has_include {
                agent_doc_issues.push(json!({
                    "file": "CLAUDE.md",
                    "kind": "unlinked_agent_docs",
                    "message": "Both AGENTS.md and CLAUDE.md exist without symlink or @AGENTS.md include; risk of instruction drift"
                }));
            }
        }
    }

    let mut out = json!({"docs_checked": docs_checked, "missing": missing});
    if !missing_docs.is_empty() {
        out["missing_docs"] = json!(missing_docs);
    }
    if !agent_doc_issues.is_empty() {
        out["agent_doc_issues"] = json!(agent_doc_issues);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::is_public_host;

    #[test]
    fn is_public_host_excludes_ipv6_private_and_link_local() {
        assert!(!is_public_host("fd00::1"));
        assert!(!is_public_host("fc00::1"));
        assert!(!is_public_host("fe80::1"));
        assert!(!is_public_host("::1"));
        assert!(!is_public_host("::ffff:127.0.0.1"));
        assert!(!is_public_host("::ffff:10.0.0.1"));
        assert!(is_public_host("::ffff:8.8.8.8"));
        assert!(is_public_host("2606:4700:4700::1111"));
    }

    #[cfg(unix)]
    #[test]
    fn check_docs_verifies_agent_doc_symlink_target() {
        let root = std::env::temp_dir().join(format!("codemap-lint-docs4a-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("AGENTS.md"), "# Agents\n").unwrap();
        std::fs::write(root.join("OTHER.md"), "# Other\n").unwrap();
        std::os::unix::fs::symlink(root.join("OTHER.md"), root.join("CLAUDE.md")).unwrap();

        let mut cache = crate::cache::FileCache::new(None);
        let disc = crate::models::DiscoveredFiles::default();
        let facts = crate::models::LayerFacts::default();
        let cfg = crate::models::ProjectConfig::default();

        let res_unrelated = super::check_docs(&root, &mut cache, &disc, &facts, &cfg, None);
        let issues = res_unrelated["agent_doc_issues"].as_array().expect("expected issue");
        assert!(issues.iter().any(|i| i["kind"] == "unlinked_agent_docs"), "{issues:?}");

        std::fs::remove_file(root.join("CLAUDE.md")).unwrap();
        std::os::unix::fs::symlink(root.join("AGENTS.md"), root.join("CLAUDE.md")).unwrap();
        let res_linked = super::check_docs(&root, &mut cache, &disc, &facts, &cfg, None);
        assert!(res_linked.get("agent_doc_issues").is_none(), "{res_linked:?}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
