use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::constants::{
    CONFIG_FILENAME, DEFAULT_API_PREFIXES, DEFAULT_MAX_FILE_BYTES, DEFAULT_OUTPUT_LIMIT,
    JS_TS_EXTS, PYPROJECT_FILENAME, has_ext,
};
use crate::models::{
    DocsConfig, DuplicateHelpersConfig, HttpWrapper, ProjectConfig, RouteRule, ServiceConfig,
    SettingsConfig,
};
use crate::parsers::js_source::is_identifier;

const TOP_KEYS: &[&str] = &[
    "project",
    "settings",
    "services",
    "duplicate_helpers",
    "docs",
    "baseline",
    "external_api",
    "output",
    "wrappers",
    "route_rules",
];
const ROUTE_RULE_KEYS: &[&str] = &["name", "extensions", "pattern", "method", "prefix", "hint"];
const PROJECT_KEYS: &[&str] = &["exclude", "api_prefixes", "max_file_bytes"];
const SETTINGS_KEYS: &[&str] = &["sources", "strict_getters"];
const SERVICE_KEYS: &[&str] = &["name", "route_files", "web_files"];
const DUP_HELPERS_KEYS: &[&str] = &["python", "js"];
const DOCS_KEYS: &[&str] = &["files", "ignore_tokens", "history_patterns"];

pub fn default_user_config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".config")
        });
    base.join("codemap-lint").join("config.toml")
}

fn reject_unknown_keys<'a>(
    section: &'a toml::Value,
    allowed: &[&str],
    scope: &str,
) -> Result<&'a toml::map::Map<String, toml::Value>, String> {
    let table = section
        .as_table()
        .ok_or_else(|| format!("{scope} must be a table"))?;
    let mut unknown: Vec<_> = table
        .keys()
        .filter(|k| !allowed.contains(&k.as_str()))
        .cloned()
        .collect();
    unknown.sort();
    if !unknown.is_empty() {
        return Err(format!("unknown key(s) in {scope}: {}", unknown.join(", ")));
    }
    Ok(table)
}

fn str_tuple(val: Option<&toml::Value>, default: Vec<String>) -> Vec<String> {
    match val {
        Some(toml::Value::Array(items)) => items
            .iter()
            .map(|x| match x {
                toml::Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .filter(|s| !s.trim().is_empty())
            .collect(),
        _ => default,
    }
}

fn merge_config_dicts(base: toml::Value, override_v: toml::Value) -> toml::Value {
    match (base, override_v) {
        (toml::Value::Table(mut b), toml::Value::Table(o)) => {
            for (k, v) in o {
                if k == "route_rules"
                    && let (Some(toml::Value::Array(mut existing)), toml::Value::Array(mut added)) =
                        (b.get(&k).cloned(), v.clone())
                {
                    let overridden: std::collections::HashSet<&str> = added
                        .iter()
                        .filter_map(|item| item.get("name").and_then(|n| n.as_str()))
                        .collect();
                    existing.retain(|item| {
                        item.get("name")
                            .and_then(|n| n.as_str())
                            .is_none_or(|name| !overridden.contains(name))
                    });
                    existing.append(&mut added);
                    b.insert(k, toml::Value::Array(existing));
                    continue;
                }
                if let (Some(existing), true) = (b.get(&k).cloned(), v.is_table())
                    && existing.is_table()
                {
                    b.insert(k, merge_config_dicts(existing, v));
                    continue;
                }
                b.insert(k, v);
            }
            toml::Value::Table(b)
        }
        (_, override_v) => override_v,
    }
}

fn parse_config_dict(raw: &toml::Value) -> Result<ProjectConfig, String> {
    let empty = toml::Value::Table(Default::default());
    let root = reject_unknown_keys(raw, TOP_KEYS, "config root")?;
    let proj_val = root.get("project").unwrap_or(&empty);
    let proj = reject_unknown_keys(proj_val, PROJECT_KEYS, "[project]")?;
    let exclude = str_tuple(proj.get("exclude"), Vec::new());
    let api_prefixes = str_tuple(
        proj.get("api_prefixes"),
        DEFAULT_API_PREFIXES.iter().map(|s| s.to_string()).collect(),
    );
    let max_file_bytes = match proj.get("max_file_bytes") {
        Some(toml::Value::Integer(n)) if *n > 0 => *n as u64,
        _ => DEFAULT_MAX_FILE_BYTES,
    };

    let st_val = root.get("settings").unwrap_or(&empty);
    let st_raw = reject_unknown_keys(st_val, SETTINGS_KEYS, "[settings]")?;
    let settings = SettingsConfig {
        sources: str_tuple(st_raw.get("sources"), Vec::new()),
        strict_getters: str_tuple(st_raw.get("strict_getters"), Vec::new()),
    };

    let mut services = Vec::new();
    if let Some(raw_services) = root.get("services") {
        let arr = raw_services
            .as_array()
            .ok_or_else(|| "services must be an array of tables".to_string())?;
        for (idx, svc) in arr.iter().enumerate() {
            let svc_tbl = reject_unknown_keys(svc, SERVICE_KEYS, &format!("services[{idx}]"))?;
            if let Some(toml::Value::String(name)) = svc_tbl.get("name")
                && !name.is_empty()
            {
                services.push(ServiceConfig {
                    name: name.clone(),
                    route_files: str_tuple(svc_tbl.get("route_files"), Vec::new()),
                    web_files: str_tuple(svc_tbl.get("web_files"), Vec::new()),
                });
            }
        }
    }

    let dup_val = root.get("duplicate_helpers").unwrap_or(&empty);
    let dup_raw = reject_unknown_keys(dup_val, DUP_HELPERS_KEYS, "[duplicate_helpers]")?;
    let mut dup_py = HashMap::new();
    if let Some(toml::Value::Table(tbl)) = dup_raw.get("python") {
        for (k, v) in tbl {
            dup_py.insert(k.clone(), v.as_str().unwrap_or(&v.to_string()).to_string());
        }
    }
    let mut dup_js = HashMap::new();
    if let Some(toml::Value::Table(tbl)) = dup_raw.get("js") {
        for (k, v) in tbl {
            match v {
                toml::Value::String(s) => {
                    dup_js.insert(k.clone(), vec![s.clone()]);
                }
                toml::Value::Array(items) => {
                    dup_js.insert(
                        k.clone(),
                        items
                            .iter()
                            .map(|x| x.as_str().unwrap_or("").to_string())
                            .collect(),
                    );
                }
                _ => {}
            }
        }
    }

    let docs_val = root.get("docs").unwrap_or(&empty);
    let docs_raw = reject_unknown_keys(docs_val, DOCS_KEYS, "[docs]")?;
    let default_docs = DocsConfig::default();
    let docs = DocsConfig {
        files: str_tuple(docs_raw.get("files"), default_docs.files),
        ignore_tokens: str_tuple(docs_raw.get("ignore_tokens"), Vec::new()),
        history_patterns: str_tuple(docs_raw.get("history_patterns"), Vec::new()),
    };
    if !docs.history_patterns.is_empty() {
        let joined = docs.history_patterns.join("|");
        Regex::new(&format!("(?i){joined}"))
            .map_err(|e| format!("invalid docs.history_patterns regex: {e}"))?;
    }

    let mut baseline = HashMap::new();
    if let Some(raw_base) = root.get("baseline") {
        let tbl = raw_base
            .as_table()
            .ok_or_else(|| "baseline must be a table".to_string())?;
        for (k, v) in tbl {
            if let Some(arr) = v.as_array() {
                baseline.insert(
                    k.clone(),
                    arr.iter()
                        .map(|x| x.as_str().unwrap_or("").to_string())
                        .collect::<HashSet<_>>(),
                );
            }
        }
    }

    let mut external_api = HashMap::new();
    if let Some(raw_ext) = root.get("external_api") {
        let tbl = raw_ext.as_table().ok_or_else(|| {
            "external_api must be a table of request signatures and service names".to_string()
        })?;
        for (signature, target) in tbl {
            let (method, space, path) = match signature.split_once(' ') {
                Some((m, p)) => (m, true, p),
                None => (signature.as_str(), false, signature.as_str()),
            };
            let target_s = target.as_str().unwrap_or("");
            if (space
                && (method.is_empty()
                    || !method.chars().all(|c| c.is_ascii_alphabetic())
                    || method != method.to_ascii_uppercase()))
                || !path.starts_with('/')
                || path.starts_with("//")
                || path
                    .chars()
                    .any(|ch| ch.is_whitespace() || matches!(ch, '?' | '#' | '*'))
                || target_s.trim().is_empty()
            {
                return Err("external_api entries must use an exact path or 'METHOD /path' and a service name".into());
            }
            external_api.insert(signature.clone(), target_s.to_string());
        }
    }

    let output_limit = if let Some(output) = root.get("output") {
        let tbl = output
            .as_table()
            .ok_or_else(|| "output must be a table with an optional limit".to_string())?;
        if tbl.keys().any(|k| k != "limit") {
            return Err("output must be a table with an optional limit".into());
        }
        match tbl.get("limit") {
            None => DEFAULT_OUTPUT_LIMIT,
            Some(toml::Value::Integer(n)) if *n >= 0 => *n as usize,
            _ => return Err("output.limit must be a non-negative integer".into()),
        }
    } else {
        DEFAULT_OUTPUT_LIMIT
    };

    let mut http_wrappers = Vec::new();
    if let Some(wrappers) = root.get("wrappers") {
        let tbl = wrappers
            .as_table()
            .ok_or_else(|| "wrappers.http must be an array of tables".to_string())?;
        if tbl.keys().any(|k| k != "http") {
            return Err("wrappers.http must be an array of tables".into());
        }
        let http = tbl
            .get("http")
            .cloned()
            .unwrap_or(toml::Value::Array(vec![]));
        let arr = http
            .as_array()
            .ok_or_else(|| "wrappers.http must be an array of tables".to_string())?;
        let mut seen = HashSet::new();
        for rule in arr {
            let rt = rule.as_table().ok_or_else(|| {
                "each wrappers.http entry requires module, symbol, method_arg and path_arg"
                    .to_string()
            })?;
            let keys: HashSet<_> = rt.keys().cloned().collect();
            let expected: HashSet<_> = ["module", "symbol", "method_arg", "path_arg"]
                .into_iter()
                .map(str::to_string)
                .collect();
            if keys != expected {
                return Err(
                    "each wrappers.http entry requires module, symbol, method_arg and path_arg"
                        .into(),
                );
            }
            let module = rt["module"].as_str().unwrap_or("").to_string();
            let symbol = rt["symbol"].as_str().unwrap_or("").to_string();
            if !is_identifier(&symbol) {
                return Err(
                    "wrappers.http requires a project-relative module path and an exported symbol"
                        .into(),
                );
            }
            if module.starts_with('/')
                || module.contains("..")
                || module.contains('\\')
                || !has_ext(&module, JS_TS_EXTS)
            {
                return Err("wrappers.http module must be a project-relative JS or TS file".into());
            }
            let method_arg = rt["method_arg"].as_integer().unwrap_or(-1);
            let path_arg = rt["path_arg"].as_integer().unwrap_or(-1);
            if method_arg < 0 || path_arg < 0 || method_arg == path_arg {
                return Err(
                    "wrappers.http argument positions must be distinct non-negative integers"
                        .into(),
                );
            }
            let key = (module.clone(), symbol.clone());
            if !seen.insert(key) {
                return Err(format!(
                    "duplicate wrappers.http entry for {module}:{symbol}"
                ));
            }
            http_wrappers.push(HttpWrapper {
                module,
                symbol,
                method_arg: method_arg as usize,
                path_arg: path_arg as usize,
            });
        }
    }

    let mut route_rules = Vec::new();
    if let Some(raw_rules) = root.get("route_rules") {
        let arr = raw_rules
            .as_array()
            .ok_or_else(|| "route_rules must be an array of tables".to_string())?;
        for (idx, item) in arr.iter().enumerate() {
            let rt = reject_unknown_keys(item, ROUTE_RULE_KEYS, &format!("route_rules[{idx}]"))?;
            let name = rt
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| format!("route_rules[{idx}] requires a non-empty name"))?
                .to_string();
            let ext_arr = rt
                .get("extensions")
                .and_then(|v| v.as_array())
                .ok_or_else(|| {
                    format!("route_rules[{idx}] requires extensions as an array of strings")
                })?;
            let mut extensions = Vec::with_capacity(ext_arr.len());
            for ext_val in ext_arr {
                let ext = ext_val
                    .as_str()
                    .filter(|s| s.starts_with('.'))
                    .ok_or_else(|| format!("route_rules[{idx}].extensions entries must be strings starting with '.'"))?;
                extensions.push(ext.to_string());
            }
            if extensions.is_empty() {
                return Err(format!("route_rules[{idx}] requires non-empty extensions"));
            }
            let pattern = rt
                .get("pattern")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| format!("route_rules[{idx}] requires a non-empty pattern"))?
                .to_string();
            let compiled = Regex::new(&pattern)
                .map_err(|err| format!("route_rules[{idx}] has invalid regex: {err}"))?;
            if !compiled.capture_names().any(|n| n == Some("path")) {
                return Err(format!(
                    "route_rules[{idx}].pattern must define a (?P<path>...) capture group"
                ));
            }
            let opt_str = |key: &str| -> Result<String, String> {
                match rt.get(key) {
                    None => Ok(String::new()),
                    Some(v) => v
                        .as_str()
                        .map(|s| s.to_string())
                        .ok_or_else(|| format!("route_rules[{idx}].{key} must be a string")),
                }
            };
            let method = opt_str("method")?;
            let prefix = opt_str("prefix")?;
            let hint = opt_str("hint")?;
            route_rules.push(RouteRule {
                name,
                extensions,
                pattern,
                method,
                prefix,
                hint,
            });
        }
    }

    Ok(ProjectConfig {
        exclude,
        api_prefixes,
        max_file_bytes,
        settings,
        services,
        duplicate_helpers: DuplicateHelpersConfig {
            python: dup_py,
            js: dup_js,
        },
        docs,
        baseline,
        external_api,
        output_limit,
        http_wrappers,
        route_rules,
        source: None,
    })
}

fn pyproject_section(data: &toml::Value) -> Result<Option<toml::Value>, String> {
    let tool = data
        .get("tool")
        .cloned()
        .unwrap_or(toml::Value::Table(Default::default()));
    if !tool.is_table() {
        return Err("pyproject.toml tool must be a table".into());
    }
    match tool.get("codemap") {
        None => Ok(None),
        Some(section) if section.is_table() => Ok(Some(section.clone())),
        Some(_) => Err("pyproject.toml tool.codemap must be a table".into()),
    }
}

fn load_toml_file(path: &Path) -> Result<toml::Value, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    toml::from_str(&text).map_err(|e| e.to_string())
}

pub fn load_baseline_file(path: &Path) -> Result<HashMap<String, HashSet<String>>, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed to read baseline {}: {e}", path.display()))?;
    let mut out: HashMap<String, HashSet<String>> = HashMap::new();
    let is_json = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    if is_json {
        let val: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| format!("invalid baseline JSON {}: {e}", path.display()))?;
        let obj = val
            .as_object()
            .ok_or_else(|| format!("baseline JSON {} must be an object", path.display()))?;
        let tbl = obj
            .get("baseline")
            .and_then(serde_json::Value::as_object)
            .unwrap_or(obj);
        for (k, v) in tbl {
            let arr = v
                .as_array()
                .ok_or_else(|| format!("baseline entry '{k}' must be an array of strings"))?;
            let set = out.entry(k.clone()).or_default();
            for item in arr {
                let s = item
                    .as_str()
                    .ok_or_else(|| format!("baseline entry '{k}' must contain only strings"))?;
                set.insert(s.to_string());
            }
        }
    } else {
        let val: toml::Value = toml::from_str(&text)
            .map_err(|e| format!("invalid baseline TOML {}: {e}", path.display()))?;
        let root = val
            .as_table()
            .ok_or_else(|| format!("baseline TOML {} must be a table", path.display()))?;
        let tbl = match root.get("baseline") {
            Some(inner) => inner
                .as_table()
                .ok_or_else(|| "baseline section must be a table".to_string())?,
            None => root,
        };
        for (k, v) in tbl {
            let arr = v
                .as_array()
                .ok_or_else(|| format!("baseline entry '{k}' must be an array of strings"))?;
            let set = out.entry(k.clone()).or_default();
            for item in arr {
                let s = item
                    .as_str()
                    .ok_or_else(|| format!("baseline entry '{k}' must contain only strings"))?;
                set.insert(s.to_string());
            }
        }
    }
    Ok(out)
}

pub fn load_config(
    root: &Path,
    config_path: Option<&Path>,
    user_config_path: Option<&Path>,
) -> Result<ProjectConfig, String> {
    let mut user_data = toml::Value::Table(Default::default());
    let mut user_source = None;
    let u_cand = if let Some(p) = user_config_path {
        Some(p.to_path_buf())
    } else if config_path.is_none() {
        Some(default_user_config_path())
    } else {
        None
    };
    if let Some(u) = u_cand
        && u.is_file()
    {
        user_data = load_toml_file(&u)?;
        if u.file_name().and_then(|n| n.to_str()) == Some(PYPROJECT_FILENAME) {
            user_data =
                pyproject_section(&user_data)?.unwrap_or(toml::Value::Table(Default::default()));
        }
        user_source = Some(u.canonicalize().unwrap_or(u));
    }

    if let Some(path) = config_path {
        let mut data = load_toml_file(path)?;
        if path.file_name().and_then(|n| n.to_str()) == Some(PYPROJECT_FILENAME) {
            data = pyproject_section(&data)?.unwrap_or(toml::Value::Table(Default::default()));
        }
        let merged = if user_data.as_table().is_some_and(|t| !t.is_empty()) {
            merge_config_dicts(user_data, data)
        } else {
            data
        };
        let mut cfg = parse_config_dict(&merged)?;
        cfg.source = Some(path.canonicalize().unwrap_or_else(|_| path.to_path_buf()));
        return Ok(cfg);
    }

    let codemap_toml = root.join(CONFIG_FILENAME);
    if codemap_toml.is_file() {
        let data = load_toml_file(&codemap_toml)?;
        let merged = if user_data.as_table().is_some_and(|t| !t.is_empty()) {
            merge_config_dicts(user_data, data)
        } else {
            data
        };
        let mut cfg = parse_config_dict(&merged)?;
        cfg.source = Some(codemap_toml.canonicalize().unwrap_or(codemap_toml));
        return Ok(cfg);
    }

    let pyproject = root.join(PYPROJECT_FILENAME);
    if pyproject.is_file() {
        let data = load_toml_file(&pyproject)?;
        if let Some(tool_cfg) = pyproject_section(&data)? {
            let merged = if user_data.as_table().is_some_and(|t| !t.is_empty()) {
                merge_config_dicts(user_data, tool_cfg)
            } else {
                tool_cfg
            };
            let mut cfg = parse_config_dict(&merged)?;
            cfg.source = Some(pyproject.canonicalize().unwrap_or(pyproject));
            return Ok(cfg);
        }
    }

    if let Some(src) = user_source {
        let mut cfg = parse_config_dict(&user_data)?;
        cfg.source = Some(src);
        return Ok(cfg);
    }
    Ok(ProjectConfig::default())
}

#[cfg(test)]
mod tests {
    use super::merge_config_dicts;

    #[test]
    fn merge_config_dicts_concatenates_route_rules_only() {
        let user: toml::Value = toml::from_str(
            r#"
            [project]
            api_prefixes = ["/user"]
            [[route_rules]]
            name = "u1"
            extensions = [".py"]
            pattern = "(?P<path>/u)"
            [[route_rules]]
            name = "shared"
            extensions = [".py"]
            pattern = "(?P<path>/user-shared)"
            "#,
        )
        .unwrap();
        let proj: toml::Value = toml::from_str(
            r#"
            [project]
            api_prefixes = ["/proj"]
            [[route_rules]]
            name = "shared"
            extensions = [".rs"]
            pattern = "(?P<path>/proj-shared)"
            [[route_rules]]
            name = "p1"
            extensions = [".go"]
            pattern = "(?P<path>/p)"
            "#,
        )
        .unwrap();
        let merged = merge_config_dicts(user, proj);
        let rules = merged["route_rules"].as_array().unwrap();
        let names: Vec<&str> = rules.iter().map(|r| r["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["u1", "shared", "p1"]);
        assert_eq!(rules[1]["pattern"].as_str(), Some("(?P<path>/proj-shared)"));
        let prefixes = merged["project"]["api_prefixes"].as_array().unwrap();
        assert_eq!(prefixes.len(), 1);
        assert_eq!(prefixes[0].as_str(), Some("/proj"));
    }
}
