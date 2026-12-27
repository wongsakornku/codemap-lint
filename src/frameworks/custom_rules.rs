use regex::Regex;
use serde::Deserialize;
use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::common::{join_route_path, normalize_api_path, route_service_for};
use crate::models::{ConfidenceLevel, DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef, RouteRule};
use crate::parsers::js_source::{JsSource, is_identifier};

const DEFAULT_RULES_TOML: &str = include_str!("default_route_rules.toml");

#[derive(Deserialize)]
struct RulePack {
    #[serde(default)]
    route_rules: Vec<RouteRule>,
}

struct CompiledRule {
    rule: RouteRule,
    regex: Regex,
    koa_module: Option<&'static str>,
}

fn default_compiled_rules() -> &'static [CompiledRule] {
    static RULES: OnceLock<Vec<CompiledRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        let pack: RulePack = toml::from_str(DEFAULT_RULES_TOML).unwrap_or(RulePack {
            route_rules: Vec::new(),
        });
        compile_rules(&pack.route_rules, true)
    })
}

fn compile_rules(rules: &[RouteRule], builtin: bool) -> Vec<CompiledRule> {
    rules
        .iter()
        .filter_map(|r| {
            let regex = Regex::new(&r.pattern).ok()?;
            let koa_module = match (builtin, r.name.as_str()) {
                (true, "koa-router") => Some("@koa/router"),
                (true, "koa-router-legacy") => Some("koa-router"),
                _ => None,
            };
            Some(CompiledRule {
                rule: r.clone(),
                regex,
                koa_module,
            })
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

fn koa_receiver_positions(js: &JsSource, module: &str) -> HashSet<(usize, usize)> {
    let constructors: HashSet<_> = js
        .bindings(false)
        .into_iter()
        .filter(|binding| binding.module == module)
        .map(|binding| binding.local)
        .collect();
    let mut receivers = HashSet::new();
    for (index, token) in js.tokens.iter().enumerate() {
        if !matches!(token.text.as_str(), "const" | "let" | "var")
            || !is_identifier(js.text(index + 1))
        {
            continue;
        }
        let mut assign = index + 2;
        if js.text(assign) == ":" {
            while js.tokens.get(assign).is_some_and(|t| t.line == token.line)
                && !matches!(js.text(assign), "=" | ";")
            {
                assign += 1;
            }
        }
        if js.text(assign) != "=" {
            continue;
        }
        let constructor = assign + 1 + usize::from(js.text(assign + 1) == "new");
        let mut after_ctor = constructor + 1;
        if js.text(after_ctor) == "<" {
            let mut depth = 1i32;
            while depth != 0 && !matches!(js.text(after_ctor + 1), "" | ";") {
                after_ctor += 1;
                depth += (js.text(after_ctor) == "<") as i32 - (js.text(after_ctor) == ">") as i32;
            }
            after_ctor += 1;
        }
        if constructors.contains(js.text(constructor))
            && (js.text(after_ctor) == "("
                || js.words_are(after_ctor, after_ctor + 3, &[".", "default", "("]))
        {
            receivers.insert(js.text(index + 1));
        }
    }
    js.tokens
        .iter()
        .enumerate()
        .filter(|(index, token)| {
            receivers.contains(token.text.as_str()) && js.text(index + 1) == "."
        })
        .map(|(_, token)| (token.line, token.column))
        .collect()
}

fn scan_file_with_rules(
    text: &str,
    rel: &str,
    svc: &str,
    rules: &[&CompiledRule],
    out: &mut Vec<RouteDef>,
) {
    let newlines: Vec<usize> = text.match_indices('\n').map(|(i, _)| i).collect();
    let mut js = None;
    for compiled in rules {
        if !compiled.rule.hint.is_empty() && !text.contains(&compiled.rule.hint) {
            continue;
        }
        let koa_positions = compiled.koa_module.map(|module| {
            koa_receiver_positions(js.get_or_insert_with(|| JsSource::new(text)), module)
        });
        if koa_positions.as_ref().is_some_and(HashSet::is_empty) {
            continue;
        }
        for caps in compiled.regex.captures_iter(text) {
            if let Some(positions) = &koa_positions {
                let Some(receiver) = caps.name("receiver") else { continue };
                let line_index = newlines.partition_point(|&offset| offset < receiver.start());
                let line_start = if line_index == 0 { 0 } else { newlines[line_index - 1] + 1 };
                if !positions.contains(&(line_index + 1, receiver.start() - line_start)) {
                    continue;
                }
            }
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
        let user_compiled = compile_rules(&config.route_rules, false);
        let defaults = default_compiled_rules();
        for fp in candidate_files(files) {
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

fn has_route_match<'a>(
    mut paths: impl Iterator<Item = &'a String>,
    cache: &mut FileCache,
    rules: &[RouteRule],
) -> bool {
    let configured = compile_rules(rules, false);
    paths.any(|fp| {
        let relevant: Vec<_> = default_compiled_rules()
            .iter()
            .chain(&configured)
            .filter(|rule| file_matches_rule(fp, &rule.rule))
            .collect();
        if relevant.is_empty() {
            return false;
        }
        let mut routes = Vec::new();
        scan_file_with_rules(cache.text_ref(fp), "", "", &relevant, &mut routes);
        !routes.is_empty()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_rules_parse_and_have_path_group() {
        let pack: RulePack = toml::from_str(DEFAULT_RULES_TOML).expect("valid default_route_rules.toml");
        assert!(!pack.route_rules.is_empty());
        for rule in &pack.route_rules {
            let re = Regex::new(&rule.pattern).unwrap_or_else(|e| panic!("{}: {e}", rule.name));
            assert!(re.capture_names().any(|n| n == Some("path")), "missing (?P<path>...) in {}", rule.name);
        }
    }

    #[test]
    fn gorilla_mux_multi_method_and_elysia_hint_case() {
        let custom = compile_rules(
            &[RouteRule {
                name: "multi-method".to_string(),
                extensions: vec![".go".to_string()],
                pattern: r#"(?m)\.HandleFunc\s*\(\s*["`](?P<path>/[^"`]*)["`][^)\n]*\)(?:\s*\.Methods\s*\((?P<methods>[^)]*)\))?"#.to_string(),
                method: String::new(),
                prefix: String::new(),
                hint: "mux".to_string(),
            }],
            false,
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

        let defaults = default_compiled_rules();
        let elysia_rules: Vec<&CompiledRule> = defaults.iter().filter(|c| c.rule.name == "elysia").collect();
        let mut phantom = Vec::new();
        scan_file_with_rules(
            "// migrate to elysia later\naxios.get('/api/users')\n",
            "client.ts",
            "",
            &elysia_rules,
            &mut phantom,
        );
        assert!(phantom.is_empty(), "{phantom:?}");
    }
}
