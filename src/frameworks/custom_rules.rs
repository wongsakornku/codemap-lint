use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::common::{join_route_path, normalize_api_path, route_service_for};
use crate::models::{ConfidenceLevel, DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef, RouteRule};
use crate::frameworks::js_route_rules;

struct CompiledRule {
    rule: RouteRule,
    regex: Regex,
}

fn compile_rules(rules: &[RouteRule]) -> Vec<CompiledRule> {
    rules
        .iter()
        .filter_map(|rule| {
            let regex = Regex::new(&rule.pattern).ok()?;
            Some(CompiledRule { rule: rule.clone(), regex })
        })
        .collect()
}

fn file_matches_rule(fp: &str, rule: &RouteRule) -> bool {
    rule.extensions.iter().any(|ext| fp.ends_with(ext))
}

pub(crate) fn candidate_files(files: &DiscoveredFiles) -> impl Iterator<Item = &String> {
    files
        .py_files
        .iter()
        .chain(&files.js_non_vendor_files)
        .chain(&files.ts_files)
        .chain(&files.java_files)
        .chain(&files.go_files)
        .chain(&files.rust_files)
        .chain(&files.html_files)
        .chain(&files.jsp_files)
        .chain(&files.robot_files)
        .chain(&files.css_files)
        .chain(&files.other_files)
}

fn quoted_methods_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"["']([A-Za-z]+)["']"#).unwrap())
}

fn scan_file_with_rules(
    text: &str,
    rel: &str,
    svc: &str,
    rules: &[&CompiledRule],
    out: &mut Vec<RouteDef>,
) {
    if rules.is_empty() {
        return;
    }
    let newlines: Vec<usize> = text.match_indices('\n').map(|(i, _)| i).collect();
    for compiled in rules {
        if !compiled.rule.hint.is_empty() && !text.contains(&compiled.rule.hint) {
            continue;
        }
        for caps in compiled.regex.captures_iter(text) {
            let Some(path_m) = caps.name("path") else {
                continue;
            };
            let raw_path = path_m.as_str();
            let full_path = if compiled.rule.prefix.is_empty() {
                raw_path.to_string()
            } else {
                join_route_path(&compiled.rule.prefix, raw_path)
            };
            let methods: Vec<String> = if let Some(list_m) = caps.name("methods") {
                let parsed: Vec<String> = quoted_methods_re()
                    .captures_iter(list_m.as_str())
                    .map(|c| {
                        let m = c[1].to_ascii_uppercase();
                        if m == "ALL" { "ANY".to_string() } else { m }
                    })
                    .collect();
                if parsed.is_empty() { vec!["ANY".to_string()] } else { parsed }
            } else {
                let method = caps
                    .name("method")
                    .map(|m| m.as_str().to_ascii_uppercase())
                    .or_else(|| {
                        (!compiled.rule.method.is_empty())
                            .then(|| compiled.rule.method.to_ascii_uppercase())
                    })
                    .unwrap_or_else(|| "ANY".to_string());
                vec![if method == "ALL" { "ANY".to_string() } else { method }]
            };
            let lineno = newlines.partition_point(|&v| v < path_m.start()) + 1;
            let norm = normalize_api_path(&full_path);
            for method in methods {
                let mut route = RouteDef::new(&method, &full_path, &norm, rel, lineno);
                route.service = svc.to_string();
                route.confidence = ConfidenceLevel::Medium;
                out.push(route);
            }
        }
    }
}

pub struct CustomRulesAdapter;

impl CustomRulesAdapter {
    pub fn name(&self) -> &'static str {
        "custom_rules"
    }

    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        self.detect_with_rules(files, cache, &[])
    }

    pub fn outline_relevant(&self, paths: &[String], cache: &mut FileCache) -> bool {
        self.outline_relevant_with_rules(paths, cache, &[])
    }

    pub(crate) fn detect_with_rules(
        &self, files: &DiscoveredFiles, cache: &mut FileCache, rules: &[RouteRule],
    ) -> bool {
        has_route_match(candidate_files(files), cache, rules)
    }

    pub(crate) fn outline_relevant_with_rules(
        &self, paths: &[String], cache: &mut FileCache, rules: &[RouteRule],
    ) -> bool {
        has_route_match(paths.iter(), cache, rules)
    }

    pub fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        let mut facts = LayerFacts::default();
        let user_compiled = compile_rules(&config.route_rules);
        for fp in candidate_files(files) {
            let language = js_route_rules::language(fp);
            let matching: Vec<&CompiledRule> = user_compiled
                .iter()
                .filter(|c| file_matches_rule(fp, &c.rule))
                .collect();
            if language.is_none() && matching.is_empty() {
                continue;
            }
            let text = cache.text_ref(fp);
            let rel = rel_path(fp, root);
            let svc = route_service_for(&rel, config);
            if let Some(lang) = language {
                js_route_rules::scan(lang, text, &rel, &svc, &mut facts.routes);
            }
            scan_file_with_rules(text, &rel, &svc, &matching, &mut facts.routes);
        }
        facts
    }
}

fn has_route_match<'a>(
    mut paths: impl Iterator<Item = &'a String>,
    cache: &mut FileCache,
    rules: &[RouteRule],
) -> bool {
    let configured = compile_rules(rules);
    paths.any(|fp| {
        let language = js_route_rules::language(fp);
        let relevant: Vec<_> = configured
            .iter()
            .filter(|rule| file_matches_rule(fp, &rule.rule))
            .collect();
        if language.is_none() && relevant.is_empty() {
            return false;
        }
        let mut routes = Vec::new();
        let text = cache.text_ref(fp);
        if let Some(lang) = language {
            js_route_rules::scan(lang, text, "", "", &mut routes);
        }
        if routes.is_empty() {
            scan_file_with_rules(text, "", "", &relevant, &mut routes);
        }
        !routes.is_empty()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gorilla_mux_multi_method() {
        let custom = compile_rules(
            &[RouteRule {
                name: "multi-method".to_string(),
                extensions: vec![".go".to_string()],
                pattern: r#"(?m)\.HandleFunc\s*\(\s*["`](?P<path>/[^"`]*)["`][^)\n]*\)(?:\s*\.Methods\s*\((?P<methods>[^)]*)\))?"#.to_string(),
                method: String::new(),
                prefix: String::new(),
                hint: "mux".to_string(),
            }],
        );
        let go_rules: Vec<&CompiledRule> = custom.iter().collect();
        let mut routes = Vec::new();
        scan_file_with_rules(
            "import \"github.com/gorilla/mux\"\nr.HandleFunc(\"/users\", h).Methods(\"GET\", \"POST\")\n",
            "main.go",
            "",
            &go_rules,
            &mut routes,
        );
        let methods: Vec<&str> = routes.iter().map(|r| r.method.as_str()).collect();
        assert_eq!(methods, vec!["GET", "POST"]);
    }
}
