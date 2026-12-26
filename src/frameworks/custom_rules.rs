use regex::Regex;
use serde::Deserialize;
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::common::{join_route_path, normalize_api_path, route_service_for};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef, RouteRule};

const DEFAULT_RULES_TOML: &str = include_str!("default_route_rules.toml");

#[derive(Deserialize)]
struct RulePack {
    #[serde(default)]
    route_rules: Vec<RouteRule>,
}

struct CompiledRule {
    rule: RouteRule,
    regex: Regex,
}

fn default_compiled_rules() -> &'static [CompiledRule] {
    static RULES: OnceLock<Vec<CompiledRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        let pack: RulePack = toml::from_str(DEFAULT_RULES_TOML).unwrap_or(RulePack {
            route_rules: Vec::new(),
        });
        compile_rules(&pack.route_rules)
    })
}

fn compile_rules(rules: &[RouteRule]) -> Vec<CompiledRule> {
    rules
        .iter()
        .filter_map(|r| {
            let regex = Regex::new(&r.pattern).ok()?;
            Some(CompiledRule {
                rule: r.clone(),
                regex,
            })
        })
        .collect()
}

fn file_matches_rule(fp: &str, rule: &RouteRule) -> bool {
    rule.extensions.iter().any(|ext| fp.ends_with(ext))
}

fn scan_file_with_rules(
    text: &str,
    rel: &str,
    svc: &str,
    rules: &[&CompiledRule],
    out: &mut Vec<RouteDef>,
) {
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
            let method = caps
                .name("method")
                .map(|m| m.as_str().to_ascii_uppercase())
                .or_else(|| {
                    (!compiled.rule.method.is_empty())
                        .then(|| compiled.rule.method.to_ascii_uppercase())
                })
                .unwrap_or_else(|| "ANY".to_string());
            let method = if method == "ALL" {
                "ANY".to_string()
            } else {
                method
            };
            let lineno = newlines.partition_point(|&v| v < path_m.start()) + 1;
            let mut route =
                RouteDef::new(&method, &full_path, normalize_api_path(&full_path), rel, lineno);
            route.service = svc.to_string();
            route.confidence = "medium".to_string();
            out.push(route);
        }
    }
}

pub struct CustomRulesAdapter;

impl CustomRulesAdapter {
    pub fn name(&self) -> &'static str {
        "custom_rules"
    }

    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        let defaults = default_compiled_rules();
        files.all_files.iter().any(|fp| {
            let relevant: Vec<&CompiledRule> = defaults
                .iter()
                .filter(|c| file_matches_rule(fp, &c.rule))
                .collect();
            if relevant.is_empty() {
                return false;
            }
            let text = cache.text_ref(fp);
            relevant
                .iter()
                .any(|c| !c.rule.hint.is_empty() && text.contains(&c.rule.hint))
        })
    }

    pub fn outline_relevant(&self, paths: &[String], cache: &mut FileCache) -> bool {
        let defaults = default_compiled_rules();
        paths.iter().any(|fp| {
            let relevant: Vec<&CompiledRule> = defaults
                .iter()
                .filter(|c| file_matches_rule(fp, &c.rule))
                .collect();
            if relevant.is_empty() {
                return false;
            }
            let text = cache.text_ref(fp);
            relevant
                .iter()
                .any(|c| !c.rule.hint.is_empty() && text.contains(&c.rule.hint))
        })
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
        let defaults = default_compiled_rules();
        for fp in &files.all_files {
            let matching: Vec<&CompiledRule> = defaults
                .iter()
                .chain(user_compiled.iter())
                .filter(|c| file_matches_rule(fp, &c.rule))
                .collect();
            if matching.is_empty() {
                continue;
            }
            let text = cache.text_ref(fp);
            let rel = rel_path(fp, root);
            let svc = route_service_for(&rel, config);
            scan_file_with_rules(text, &rel, &svc, &matching, &mut facts.routes);
        }
        facts
    }
}
