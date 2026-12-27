use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::checkers::{check_docs, doc_file_path};
use crate::constants::{HTML_EXTS, JS_TS_EXTS, JSP_EXTS, has_ext};
use crate::discovery::{classify_file, rel_path};
use crate::engine::{CodeMapEngine, FactMode, filter_discovered_files};
use crate::frameworks::common::{RouteMatcher, normalize_api_path, route_match_key};
use crate::hotspots::{ChangedFile, git_previous_text};
use crate::models::{ApiCall, DiscoveredFiles, LayerFacts, Location};
use crate::parsers::css::extract_css_id_selectors;
use crate::parsers::html_templates::extract_html_style_lines;
use crate::parsers::javascript::ApiRequestPatterns;
use crate::parsers::js_source::JsSource;
use crate::parsers::py_ast::{call_name, const_str, walk_calls};
use crate::parsers::vue_sfc::vue_script_lines;

pub(crate) struct DiffScope {
    git_ref: String,
    pub(crate) entries: Vec<ChangedFile>,
}

fn join_rel(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in rel.split('/') {
        if !part.is_empty() && part != "." {
            path.push(part);
        }
    }
    path
}

impl DiffScope {
    pub(crate) fn new(git_ref: String, mut entries: Vec<ChangedFile>) -> Self {
        let local = |file: &str| {
            !file.is_empty()
                && Path::new(file)
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
        };
        entries.retain(|entry| local(&entry.file));
        for entry in &mut entries {
            if entry.old_file.as_deref().is_some_and(|file| !local(file)) {
                entry.old_file = None;
            }
        }
        Self { git_ref, entries }
    }

    pub(crate) fn narrow(&self, root: &Path, target: &Path) -> Self {
        let entries = self
            .entries
            .iter()
            .filter(|entry| {
                std::iter::once(entry.file.as_str())
                    .chain(entry.old_file.as_deref())
                    .any(|file| root.join(file).starts_with(target))
            })
            .cloned()
            .collect();
        Self {
            git_ref: self.git_ref.clone(),
            entries,
        }
    }

    fn changed(&self) -> HashSet<&str> {
        self.entries
            .iter()
            .flat_map(|entry| {
                std::iter::once(entry.file.as_str())
                    .chain(entry.old_file.as_deref().filter(|_| entry.status == "R"))
            })
            .collect()
    }

    fn previous(
        &self,
        engine: &CodeMapEngine,
        discovered: &DiscoveredFiles,
    ) -> (LayerFacts, HashMap<String, String>) {
        let mut texts = HashMap::new();
        for entry in &self.entries {
            if matches!(entry.status.as_str(), "A" | "C") {
                continue;
            }
            let rel = entry.old_file.as_deref().unwrap_or(&entry.file);
            if let Some(text) = git_previous_text(
                &engine.root,
                &self.git_ref,
                rel,
                engine.config.max_file_bytes,
            ) {
                texts.insert(join_rel(&engine.root, rel).to_string_lossy().into_owned(), text);
            }
        }
        if texts.is_empty() {
            return (LayerFacts::default(), texts);
        }

        // Preserve unchanged context such as the file that mounts a changed router.
        let added: HashSet<_> = self
            .entries
            .iter()
            .filter(|entry| matches!(entry.status.as_str(), "A" | "C" | "R"))
            .map(|entry| join_rel(&engine.root, &entry.file).to_string_lossy().into_owned())
            .filter(|path| !texts.contains_key(path))
            .collect();
        let mut historic =
            filter_discovered_files(discovered.clone(), |fp| !added.contains(fp), |_| true);
        let known: HashSet<_> = historic.all_files.iter().cloned().collect();
        for fp in texts.keys().filter(|fp| !known.contains(*fp)) {
            classify_file(&mut historic, fp, &rel_path(fp, &engine.root), false);
        }
        let mut previous =
            CodeMapEngine::new(engine.root.clone(), Some(engine.config.clone()), None);
        previous.cache = engine.cache.fork_with_overrides(texts.clone(), &added);
        (previous.collect_facts(&historic, FactMode::Check, None), texts)
    }
}

type Locations = HashMap<String, Vec<Location>>;

fn changed_names(locations: &Locations, changed: &HashSet<&str>) -> HashSet<String> {
    locations
        .iter()
        .filter(|(_, locs)| locs.iter().any(|loc| changed.contains(loc.file.as_str())))
        .map(|(name, _)| name.clone())
        .collect()
}

fn related_locations<'a>(
    locations: &'a Locations,
    names: &'a HashSet<String>,
) -> impl Iterator<Item = String> + 'a {
    names
        .iter()
        .filter_map(|name| locations.get(name))
        .flatten()
        .map(|loc| loc.file.clone())
}

fn changed_routes(live: &LayerFacts, old: &LayerFacts, changed: &HashSet<&str>) -> RouteMatcher {
    RouteMatcher::new(
        live.routes
            .iter()
            .chain(&old.routes)
            .filter(|route| !route.mount_unresolved && changed.contains(route.file.as_str()))
            .map(|r| {
                (
                    route_match_key(&r.path, &r.norm),
                    HashSet::from(["ANY".into()]),
                )
            })
            .collect(),
    )
}

fn selector_ids(fp: &str, cache: &mut FileCache) -> HashSet<String> {
    if fp.ends_with(".css") {
        let lines = cache.shared_lines(fp);
        extract_css_id_selectors(&lines)
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    } else if has_ext(fp, HTML_EXTS) || has_ext(fp, JSP_EXTS) || fp.ends_with(".vue") {
        let lines = extract_html_style_lines(cache.text_ref(fp));
        extract_css_id_selectors(&lines)
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    } else {
        HashSet::new()
    }
}

const PUBLISH: &[&str] = &["emit", "publish", "CustomEvent"];
const SUBSCRIBE: &[&str] = &["on", "once", "subscribe", "addEventListener"];

#[derive(Default)]
struct Topics {
    publishes: HashSet<String>,
    subscribes: HashSet<String>,
}

impl Topics {
    fn add(&mut self, name: &str, value: &str) {
        if value.is_empty() {
            return;
        }
        if PUBLISH.contains(&name) {
            self.publishes.insert(value.to_owned());
        } else if SUBSCRIBE.contains(&name) {
            self.subscribes.insert(value.to_owned());
        }
    }

    fn extend(&mut self, other: Self) {
        self.publishes.extend(other.publishes);
        self.subscribes.extend(other.subscribes);
    }
}

fn topics(fp: &str, cache: &mut FileCache, signal: &Regex) -> Topics {
    let mut topics = Topics::default();
    if !(fp.ends_with(".py") || fp.ends_with(".vue") || has_ext(fp, JS_TS_EXTS))
        || !signal.is_match(cache.text_ref(fp))
    {
        return topics;
    }
    if fp.ends_with(".py") {
        if let Some(module) = cache.parse_ast(fp) {
            let mut calls = Vec::new();
            walk_calls(&module.suite, &mut calls);
            for call in calls {
                if let Some(topic) = call.args.first().and_then(const_str) {
                    topics.add(call_name(&call.func), topic);
                }
            }
        }
    } else {
        let js = if fp.ends_with(".vue") {
            JsSource::new(&vue_script_lines(cache.text_ref(fp)).join("\n")).into()
        } else {
            cache.shared_js(fp)
        };
        for (index, token) in js.tokens.iter().enumerate() {
            let name = token.text.as_str();
            if !(PUBLISH.contains(&name) || SUBSCRIBE.contains(&name)) {
                continue;
            }
            let mut start = index + 1;
            if let [question, dot, ..] = &js.tokens[start..]
                && question.text == "?" && dot.text == "."
                && question.line == dot.line && question.column + 1 == dot.column
            {
                start += 2;
            }
            if let Ok(open) = usize::try_from(js.call_opening(start))
                && let Some(arg) = js.parts(open).first()
                && let Some(value) = js
                    .literal(*arg, false)
                    .and_then(|token| token.literal_ref(false))
            {
                topics.add(name, value);
            }
        }
    }
    topics
}

fn literal_requests<'a>(
    root: &Path,
    cache: &mut FileCache,
    patterns: &ApiRequestPatterns,
    files: impl IntoIterator<Item = &'a String>,
) -> Vec<ApiCall> {
    let mut calls = Vec::new();
    for fp in files {
        let lines = if fp.ends_with(".vue") {
            vue_script_lines(cache.text_ref(fp))
        } else if has_ext(fp, JS_TS_EXTS) {
            cache.read_lines(fp)
        } else {
            continue;
        };
        calls.extend(
            patterns
                .outline_requests(&lines, &rel_path(fp, root), fp, cache, None)
                .into_iter()
                .filter(|call| call.via == "call" && call.method.is_some()),
        );
    }
    calls
}

pub(crate) fn outline_counterparts(
    engine: &mut CodeMapEngine,
    scope: &DiffScope,
    discovered: &DiscoveredFiles,
    live: &LayerFacts,
) -> BTreeSet<String> {
    let changed = scope.changed();
    let (old, texts) = scope.previous(engine, discovered);
    let former_paths: Vec<_> = texts.keys().cloned().collect();
    let mut previous_cache = FileCache::with_source_text(texts);
    let changed_routes = changed_routes(live, &old, &changed);
    let mut route_files: HashMap<String, HashSet<String>> = HashMap::new();
    for route in &live.routes {
        if !route.mount_unresolved {
            route_files
                .entry(route_match_key(&route.path, &route.norm))
                .or_default()
                .insert(route.file.clone());
        }
    }
    let live_routes = RouteMatcher::new(route_files);
    let mut extra_live = Vec::new();
    let mut extra_old = Vec::new();
    if live.routes.iter().chain(&old.routes).any(|r| {
        !r.mount_unresolved
            && !engine
                .config
                .api_prefixes
                .iter()
                .any(|prefix| r.path.starts_with(prefix))
    }) {
        let patterns = ApiRequestPatterns::for_outline(&[]);
        let js_files = discovered
            .js_non_vendor_files
            .iter()
            .chain(&discovered.ts_files)
            .chain(&discovered.html_files);
        extra_live = literal_requests(&engine.root, &mut engine.cache, &patterns, js_files);
        extra_old = literal_requests(&engine.root, &mut previous_cache, &patterns, &former_paths);
    }
    let valid = |call: &&ApiCall| !call.norm.is_empty() && call.via != "path_ref";
    let mut related: HashSet<_> = live
        .api_calls
        .iter()
        .chain(&extra_live)
        .filter(valid)
        .filter(|call| changed_routes.match_path(&call.norm).is_some())
        .map(|call| call.file.clone())
        .collect();
    for call in live
        .api_calls
        .iter()
        .chain(&extra_live)
        .chain(&old.api_calls)
        .chain(&extra_old)
        .filter(valid)
    {
        if changed.contains(call.file.as_str()) {
            related.extend(live_routes.match_path(&call.norm).into_iter().flatten());
        }
    }

    let mut dom = HashSet::new();
    for facts in [live, &old] {
        dom.extend(changed_names(&facts.dom_defs, &changed));
        dom.extend(changed_names(&facts.dom_refs, &changed));
    }
    let selector_files: Vec<_> = discovered
        .css_files
        .iter()
        .chain(&discovered.html_files)
        .chain(&discovered.jsp_files)
        .map(|fp| (fp, rel_path(fp, &engine.root)))
        .collect();
    for (fp, rel) in &selector_files {
        if changed.contains(rel.as_str()) {
            dom.extend(selector_ids(fp, &mut engine.cache));
        }
    }
    for fp in &former_paths {
        dom.extend(selector_ids(fp, &mut previous_cache));
    }
    related.extend(related_locations(&live.dom_defs, &dom));
    related.extend(related_locations(&live.dom_refs, &dom));
    if !dom.is_empty() {
        for (fp, rel) in &selector_files {
            if changed.contains(rel.as_str()) || related.contains(rel) {
                continue;
            }
            if !engine.cache.text_ref(fp).contains('#') {
                continue;
            }
            let ids = selector_ids(fp, &mut engine.cache);
            if !ids.is_disjoint(&dom) {
                related.insert(rel.clone());
            }
        }
    }

    let mut handlers = changed_names(&live.event_refs, &changed);
    handlers.extend(changed_names(&old.event_refs, &changed));
    let mut events = changed_names(&live.handler_defs, &changed);
    events.extend(changed_names(&old.handler_defs, &changed));
    related.extend(related_locations(&live.handler_defs, &handlers));
    related.extend(related_locations(&live.event_refs, &events));

    static SIGNAL_RE: OnceLock<Regex> = OnceLock::new();
    let signal = SIGNAL_RE.get_or_init(|| {
        Regex::new(r"\b(?:emit|publish|CustomEvent|on|once|subscribe|addEventListener)\b").unwrap()
    });
    let mut changed_topics = Topics::default();
    for fp in &discovered.all_files {
        if changed.contains(rel_path(fp, &engine.root).as_str()) {
            changed_topics.extend(topics(fp, &mut engine.cache, signal));
        }
    }
    for fp in &former_paths {
        changed_topics.extend(topics(fp, &mut previous_cache, signal));
    }
    if !changed_topics.publishes.is_empty() || !changed_topics.subscribes.is_empty() {
        let mut topic_py = Vec::new();
        let mut topic_js = Vec::new();
        for fp in &discovered.all_files {
            let rel = rel_path(fp, &engine.root);
            if changed.contains(rel.as_str()) || related.contains(&rel) {
                continue;
            }
            if fp.ends_with(".py") {
                if signal.is_match(engine.cache.text_ref(fp)) {
                    topic_py.push(fp.clone());
                }
            } else if has_ext(fp, JS_TS_EXTS) && !fp.ends_with(".vue") && signal.is_match(engine.cache.text_ref(fp)) {
                topic_js.push(fp.clone());
            }
        }
        engine.cache.prepare_py_ast(&topic_py);
        engine.cache.prepare_js(&topic_js);
    }
    discovered
        .all_files
        .iter()
        .map(|fp| (fp, rel_path(fp, &engine.root)))
        .filter(|(_, rel)| !changed.contains(rel.as_str()))
        .filter(|(fp, rel)| {
            if related.contains(rel) {
                return true;
            }
            if changed_topics.publishes.is_empty() && changed_topics.subscribes.is_empty() {
                return false;
            }
            let found = topics(fp, &mut engine.cache, signal);
            !found.publishes.is_disjoint(&changed_topics.subscribes)
                || !found.subscribes.is_disjoint(&changed_topics.publishes)
        })
        .map(|(_, rel)| rel)
        .collect()
}

fn retain_items(result: &mut Value, key: &str, predicate: impl FnMut(&Value) -> bool) {
    if let Some(items) = result.get_mut(key).and_then(Value::as_array_mut) {
        items.retain(predicate);
    }
}

pub(crate) fn scope_check(
    engine: &mut CodeMapEngine,
    scope: &DiffScope,
    discovered: &DiscoveredFiles,
    live: &LayerFacts,
    result: &mut Value,
) {
    let changed = scope.changed();
    let (old, texts) = scope.previous(engine, discovered);
    let routes = changed_routes(live, &old, &changed);
    let names = |old_locs, live_locs| {
        let mut found = changed_names(live_locs, &changed);
        found.extend(changed_names(old_locs, &changed));
        found
    };
    let dom = names(&old.dom_defs, &live.dom_defs);
    let events = names(&old.event_refs, &live.event_refs);
    let handlers = names(&old.handler_defs, &live.handler_defs);
    let mut env = names(&old.env_reads, &live.env_reads);
    env.extend(names(&old.env_decls, &live.env_decls));
    let in_changed = |item: &Value| {
        item["file"]
            .as_str()
            .is_some_and(|file| changed.contains(file))
    };

    for key in [
        "unmapped_fetches",
        "method_mismatches",
        "cross_port_fetches",
        "unresolved_api_origins",
        "unresolved_api_wrappers",
        "proxied_fetches",
        "external_api_requests",
    ] {
        retain_items(result, key, |item| {
            in_changed(item)
                || item["norm"]
                    .as_str()
                    .is_some_and(|norm| routes.match_path(norm).is_some())
        });
    }
    for (key, affected) in [
        ("missing_onclick_handlers", Some(&handlers)),
        ("missing_dom_ids", Some(&dom)),
        ("unused_window_handlers", Some(&events)),
        ("suspected_setting_typos", None),
        ("duplicate_helpers", None),
    ] {
        if let Some(groups) = result.get_mut(key).and_then(Value::as_object_mut) {
            groups.retain(|name, group| {
                let Some(locs) = group.as_array_mut() else {
                    return false;
                };
                if !affected.is_some_and(|names| names.contains(name.as_str())) {
                    locs.retain(|loc| {
                        in_changed(loc)
                            || (key == "duplicate_helpers"
                                && loc["canonical"].as_str().is_some_and(|files| {
                                    files.split(", ").any(|file| changed.contains(file))
                                }))
                            || (key == "missing_dom_ids"
                                && loc["file"]
                                    .as_str()
                                    .zip(loc["line"].as_u64())
                                    .and_then(|(file, line)| {
                                        live.dom_fallback_groups
                                            .get(&(file.to_owned(), line as usize))
                                    })
                                    .is_some_and(|ids| ids.iter().any(|id| dom.contains(id))))
                    });
                }
                !locs.is_empty()
            });
        }
    }
    retain_items(result, "duplicate_routes", |item| {
        item["locations"]
            .as_array()
            .is_some_and(|locs| locs.iter().any(in_changed))
    });
    for key in ["unresolved_routes", "diagnostics", "hotspots"] {
        retain_items(result, key, in_changed);
    }
    for key in ["unused_env_example", "undeclared_env_reads"] {
        retain_items(result, key, |name| {
            name.as_str().is_some_and(|name| env.contains(name))
        });
    }

    static WORD_RE: OnceLock<Regex> = OnceLock::new();
    let word = WORD_RE.get_or_init(|| Regex::new(r"[A-Za-z_$][\w$-]*").unwrap());
    let discovered_paths: HashSet<_> = discovered.all_files.iter().map(String::as_str).collect();
    let setting_paths: HashSet<_> = engine
        .config
        .settings
        .sources
        .iter()
        .map(|path| join_rel(&engine.root, path))
        .collect();
    let mut words = HashSet::new();
    let mut settings = HashSet::new();
    for rel in &changed {
        let path = join_rel(&engine.root, rel);
        let fp = path.to_string_lossy();
        let historical = texts.get(fp.as_ref()).map_or("", String::as_str);
        let current = if discovered_paths.contains(fp.as_ref()) {
            engine.cache.text_ref(&fp)
        } else {
            ""
        };
        let names = || {
            word.find_iter(historical)
                .chain(word.find_iter(current))
                .map(|m| m.as_str().to_owned())
        };
        if !rel.ends_with(".md") {
            words.extend(names());
            words.extend(
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(str::to_owned),
            );
        }
        if setting_paths.contains(&path) {
            settings.extend(names());
        }
    }
    for key in ["unknown_setting_reads", "unused_settings"] {
        retain_items(result, key, |item| {
            item.as_str().is_some_and(|name| {
                settings.contains(name)
                    || [live, &old].iter().any(|facts| {
                        facts
                            .config_reads
                            .get(name)
                            .is_some_and(|locs| locs.iter().any(|loc| changed.contains(loc.file.as_str())))
                    })
            })
        });
    }
    if changed.is_empty() {
        return;
    }

    let mut doc_files = engine.config.docs.files.clone();
    let mut changed_docs: Vec<_> = changed
        .iter()
        .filter(|rel| rel.ends_with(".md") && join_rel(&engine.root, rel).is_file())
        .map(|rel| (*rel).to_owned())
        .collect();
    changed_docs.sort();
    doc_files.extend(changed_docs);
    let mut docs = check_docs(
        &engine.root,
        &mut engine.cache,
        discovered,
        live,
        &engine.config,
        Some(&doc_files),
    );
    let mut paths = HashSet::new();
    for rel in &changed {
        let path = Path::new(rel);
        paths.extend(path.ancestors().filter_map(Path::to_str));
        paths.extend(path.file_name().and_then(|name| name.to_str()));
    }
    retain_items(&mut docs, "missing", |item| {
        if in_changed(item) {
            return true;
        }
        let Some(missing) = item["missing"].as_str() else {
            return false;
        };
        match item["kind"].as_str() {
            Some("route") => routes.match_path(&normalize_api_path(missing)).is_some(),
            Some("dom_id") => dom.contains(missing),
            Some("path") => {
                let normalized = doc_file_path(missing);
                let normalized = normalized.trim_end_matches('/');
                paths.contains(normalized.strip_prefix("./").unwrap_or(normalized))
            }
            _ => words.contains(missing),
        }
    });
    result["doc_issues"] = docs["missing"].take();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_rel_builds_native_path_from_posix_rel() {
        let root = Path::new("repo");
        let joined = join_rel(root, "src/sub/app.py");
        assert_eq!(joined, root.join("src").join("sub").join("app.py"));
        assert_eq!(join_rel(root, "./src/app.py"), root.join("src").join("app.py"));
    }
}
