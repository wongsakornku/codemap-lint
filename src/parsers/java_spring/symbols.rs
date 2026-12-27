use super::*;

pub fn jvm_dotted_call_pattern(query: &str, case_sensitive: bool) -> Option<Regex> {
    let parts: Vec<&str> = query.split('.').collect();
    if parts.len() < 2 || !parts.iter().all(|p| is_ident(p)) {
        return None;
    }
    let separator = r"\s*\??\.\s*";
    let receiver = parts[..parts.len() - 1].iter().map(|p| regex::escape(p)).collect::<Vec<_>>().join(separator);
    let flags = if case_sensitive { "" } else { "(?i)" };
    Regex::new(&format!(
        r"{flags}({receiver}){separator}({})\s*\(",
        regex::escape(parts[parts.len() - 1])
    ))
    .ok()
}

fn dotted_find_iter<'a>(pat: &'a Regex, source: &'a str) -> impl Iterator<Item = regex::Captures<'a>> {
    pat.captures_iter(source).filter(move |caps| {
        let start = caps.get(0).map(|m| m.start()).unwrap_or(0);
        lookbehind_ok(source, start, |c| is_word_char(c) || c == '$')
    })
}

fn query_hits_operator(query: &str, q: &str, exact: bool, case_sensitive: bool) -> bool {
    let probe = if case_sensitive { query } else { q };
    if exact {
        return OPERATOR_NAMES.iter().any(|name| if case_sensitive { *name == probe } else { name.to_lowercase() == probe });
    }
    if probe.len() < 3 {
        return false;
    }
    OPERATOR_NAMES.iter().any(|name| {
        let n = if case_sensitive { (*name).to_string() } else { name.to_lowercase() };
        n.contains(probe)
    })
}

fn field_types(masked: &[String]) -> HashMap<String, HashSet<String>> {
    let mut types: HashMap<String, HashSet<String>> = HashMap::new();
    for brackets in masked {
        for field in type_kt_re().captures_iter(brackets) {
            types.entry(field[1].to_string()).or_default().insert(field[2].to_string());
        }
        for field in type_java_re().captures_iter(brackets) {
            types.entry(field[2].to_string()).or_default().insert(field[1].to_string());
        }
    }
    types
}

fn joined_call(masked: &[String], line: usize) -> String {
    let code = masked.get(line - 1).cloned().unwrap_or_default();
    if line > 1 && code.trim_start().starts_with('.') {
        let previous = masked[line - 2].trim_end();
        if previous.chars().last().is_some_and(|c| c.is_alphanumeric()) {
            return format!("{previous}{code}");
        }
    }
    code
}

pub fn find_java_symbols(
    search: SymbolQuery<'_>,
    files: &[String],
    root: &Path,
    cache: &mut FileCache,
    covered_locs: &mut HashSet<(String, usize)>,
) -> Value {
    let SymbolQuery { query, limit, exact, case_sensitive } = search;
    let q = query.to_lowercase();
    let needle = if case_sensitive { query.to_string() } else { q.clone() };
    let match_name = |cand: &str| {
        if case_sensitive {
            if exact { cand == query } else { cand.contains(query) }
        } else {
            let cl = cand.to_lowercase();
            if exact { cl == q } else { cl.contains(&q) }
        }
    };
    let name_equals = |cand: &str| if case_sensitive { cand == query } else { cand.to_lowercase() == q };
    let wants_ops = query_hits_operator(query, &q, exact, case_sensitive);
    let wants_step = match_name("StepVerifier");
    let mut defs = Vec::new();
    let mut imports = Vec::new();
    let mut contexts = Vec::new();
    let mut methods_by_file: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    let mut lines_by_file: HashMap<String, Vec<String>> = HashMap::new();
    let mut exact_methods: Vec<(String, usize, String)> = Vec::new();
    let qualified = jvm_dotted_call_pattern(query, case_sensitive);

    for fp in files {
        let rel = rel_path(fp, root);
        let lines = cache.read_lines(fp);
        let text = cache.read_text(fp);
        let has_needle = if case_sensitive {
            lines.iter().any(|l| l.contains(&needle))
        } else {
            lines.iter().any(|l| l.to_lowercase().contains(&needle))
        };
        let qualified_hit = qualified.as_ref().is_some_and(|pat| dotted_find_iter(pat, &text).next().is_some());
        if !has_needle && !qualified_hit {
            continue;
        }
        lines_by_file.insert(rel.clone(), lines.clone());
        for member in iter_java_members_lang(&lines, false, None, rel.ends_with(".kt")) {
            let short_name = member.name.rsplit('.').next().unwrap_or(&member.name);
            if match_name(short_name) || match_name(&member.name) {
                defs.push(json!({"name": member.name, "kind": member.kind, "file": rel, "line": member.lineno}));
            }
            if member.kind != "method" && member.kind != "fn" {
                continue;
            }
            methods_by_file.entry(rel.clone()).or_default().push((member.lineno, member.name.clone()));
            if name_equals(short_name) || name_equals(&member.name) {
                exact_methods.push((rel.clone(), member.lineno, member.name.clone()));
            }
        }
        for (idx, line) in lines.iter().enumerate() {
            let hay = if case_sensitive { line.clone() } else { line.to_lowercase() };
            if !hay.contains(&needle) {
                continue;
            }
            if let Some(im) = java_import_re().captures(line) {
                let imp = im[1].to_string();
                let short_imp = imp.rsplit('.').next().unwrap_or(&imp);
                let short_hit = if case_sensitive { short_imp == query } else { short_imp.to_lowercase() == q };
                if match_name(&imp) || (exact && short_hit) {
                    imports.push(json!({"name": imp, "file": rel, "line": idx + 1}));
                }
            }
        }
    }

    let mut def_names: Vec<String> = defs.iter().filter_map(|d| d["name"].as_str().map(|n| n.rsplit('.').next().unwrap_or(n).to_string())).collect();
    def_names.sort();
    def_names.dedup();
    let mut candidates: HashMap<String, HashSet<String>> = HashMap::new();
    for definition in &defs {
        if definition["kind"] == "method"
            && let Some(name) = definition["name"].as_str() {
                candidates.entry(name.rsplit('.').next().unwrap_or(name).to_string()).or_default().insert(name.to_string());
            }
    }
    let mut calls = Vec::new();
    let call_pat = if def_names.is_empty() {
        None
    } else {
        let alt = def_names.iter().map(|n| regex::escape(n)).collect::<Vec<_>>().join("|");
        Regex::new(&format!(r"(?:`?({alt})`?\s*\(|::`?({alt})`?\b)")).ok()
    };
    let mut masks: HashMap<String, Vec<String>> = HashMap::new();

    if let Some(pat) = &qualified {
        for rel in lines_by_file.keys() {
            if !masks.contains_key(rel) {
                masks.insert(rel.clone(), jvm_source_lines_lang(&lines_by_file[rel], rel.ends_with(".kt")).1);
            }
            let source = masks[rel].join("\n");
            let newlines: Vec<usize> = source.match_indices('\n').map(|(i, _)| i).collect();
            let mut seen_lines = HashSet::new();
            for site in dotted_find_iter(pat, &source) {
                let name_start = site.get(2).map(|m| m.start()).unwrap_or(0);
                let lineno = newlines.partition_point(|&v| v <= name_start) + 1;
                if !seen_lines.insert(lineno) {
                    continue;
                }
                let receiver = site[1].chars().filter(|c| !c.is_whitespace() && *c != '?').collect::<String>();
                calls.push(json!({"name": site[2].to_string(), "receiver": receiver, "file": rel, "line": lineno}));
            }
        }
    }
    let text_pat = if exact { Some(exact_text_pattern(query, case_sensitive)) } else { None };
    let def_locs: HashSet<(String, usize)> = defs.iter().filter_map(|d| Some((d["file"].as_str()?.to_string(), d["line"].as_u64()? as usize))).collect();

    if qualified.is_none()
        && let Some(call_pat) = &call_pat {
            for (rel, lines) in &lines_by_file {
                let mut mask_state = JvmMaskState {
                    is_kotlin: rel.ends_with(".kt"),
                    ..JvmMaskState::default()
                };
                for (idx, raw_line) in lines.iter().enumerate() {
                    let lineno = idx + 1;
                    let (_code, bracket_line, next) = mask_jvm_comments_and_strings_state(raw_line, mask_state);
                    mask_state = next;
                    if def_locs.contains(&(rel.clone(), lineno)) {
                        continue;
                    }
                    let hay = if case_sensitive { bracket_line.clone() } else { bracket_line.to_lowercase() };
                    if !hay.contains(&needle) {
                        continue;
                    }
                    if text_pat.as_ref().is_some_and(|p| !p.is_match(&bracket_line)) {
                        continue;
                    }
                    let mut names = HashSet::new();
                    for caps in call_pat.captures_iter(&bracket_line) {
                        if let Some(n) = caps.get(1) {
                            if !lookbehind_ok(&bracket_line, n.start(), is_word_char) {
                                continue;
                            }
                            names.insert(n.as_str().to_string());
                        } else if let Some(n) = caps.get(2) {
                            names.insert(n.as_str().to_string());
                        }
                    }
                    for cname in names {
                        if !match_name(&cname) {
                            continue;
                        }
                        let mut call = json!({"name": cname, "file": rel, "line": lineno});
                        if candidates.get(&cname).map(|s| s.len()).unwrap_or(0) > 1 {
                            let mut list: Vec<_> = candidates[&cname].iter().cloned().collect();
                            list.sort();
                            call["candidates"] = json!(list);
                        }
                        calls.push(call);
                    }
                }
            }
        }

    let mut ends_by_file: HashMap<String, HashMap<usize, usize>> = HashMap::new();
    let owner = |rel: &str, line: usize, ends_by_file: &mut HashMap<String, HashMap<usize, usize>>| -> String {
        let methods = methods_by_file.get(rel).cloned().unwrap_or_default();
        let lines = &lines_by_file[rel];
        let ends = ends_by_file.entry(rel.to_string()).or_default();
        let mut idx = methods.partition_point(|(start, _)| *start <= line) as isize - 1;
        while idx >= 0 {
            let (start, name) = &methods[idx as usize];
            let end = *ends.entry(*start).or_insert_with(|| java_block_end(lines, start - 1, rel.ends_with(".kt")));
            if *start <= line && line <= end {
                return name.clone();
            }
            idx -= 1;
        }
        String::new()
    };

    let exact_call_idx: Vec<usize> = if qualified.is_some() {
        (0..calls.len()).collect()
    } else {
        calls.iter().enumerate().filter(|(_, c)| name_equals(c["name"].as_str().unwrap_or(""))).map(|(i, _)| i).collect()
    };
    let mut types_by_file: HashMap<String, HashMap<String, HashSet<String>>> = HashMap::new();

    if !exact_call_idx.is_empty() && exact_call_idx.len() <= 40 {
        for i in exact_call_idx {
            let rel = calls[i]["file"].as_str().unwrap_or("").to_string();
            let line = calls[i]["line"].as_u64().unwrap_or(0) as usize;
            let cname = calls[i]["name"].as_str().unwrap_or("").to_string();
            if !masks.contains_key(&rel) {
                masks.insert(rel.clone(), jvm_source_lines_lang(&lines_by_file[&rel], rel.ends_with(".kt")).1);
            }
            if !types_by_file.contains_key(&rel) {
                types_by_file.insert(rel.clone(), field_types(&masks[&rel]));
            }
            let receivers = if qualified.is_some() {
                vec![calls[i]["receiver"].as_str().unwrap_or("").rsplit('.').next().unwrap_or("").to_string()]
            } else {
                let code = joined_call(&masks[&rel], line);
                receiver_call_re()
                    .captures_iter(&code)
                    .filter(|site| site[2] == cname)
                    .map(|site| site[1].to_string())
                    .collect()
            };
            for receiver in receivers {
                if let Some(possible) = types_by_file[&rel].get(&receiver)
                    && possible.len() == 1 {
                        calls[i]["receiver_type"] = json!(possible.iter().next().unwrap());
                        if let Some(obj) = calls[i].as_object_mut() {
                            obj.remove("candidates");
                        }
                        break;
                    }
            }
            let own = owner(&rel, line, &mut ends_by_file);
            if !own.is_empty() {
                calls[i]["owner"] = json!(own);
            }
        }
    }

    let mut seen_contexts = HashSet::new();
    let add_context = |rel: &str,
                       lineno: usize,
                       name: &str,
                       end: usize,
                       ops: Vec<Value>,
                       with_calls: bool,
                       masks: &mut HashMap<String, Vec<String>>,
                       types_by_file: &mut HashMap<String, HashMap<String, HashSet<String>>>,
                       lines_by_file: &HashMap<String, Vec<String>>,
                       seen_contexts: &mut HashSet<(String, usize)>,
                       contexts: &mut Vec<Value>,
                       wants_step: bool| {
        if !seen_contexts.insert((rel.to_string(), lineno)) {
            return;
        }
        if !masks.contains_key(rel) {
            masks.insert(rel.to_string(), jvm_source_lines_lang(&lines_by_file[rel], rel.ends_with(".kt")).1);
        }
        if !types_by_file.contains_key(rel) {
            types_by_file.insert(rel.to_string(), field_types(&masks[rel]));
        }
        let mut edges = Vec::new();
        if with_calls {
            let mut seen_edges = HashSet::new();
            for line in lineno..=end {
                for site in receiver_call_re().captures_iter(&joined_call(&masks[rel], line)) {
                    let receiver = site[1].to_string();
                    let method = site[2].to_string();
                    let possible = types_by_file[rel].get(&receiver).cloned().unwrap_or_default();
                    if possible.len() != 1 {
                        continue;
                    }
                    if !seen_edges.insert((line, receiver.clone(), method.clone())) {
                        continue;
                    }
                    edges.push(json!({
                        "receiver": receiver,
                        "type": possible.iter().next().unwrap(),
                        "method": method,
                        "line": line,
                    }));
                }
            }
        }
        if ops.is_empty() && edges.is_empty() && !wants_step {
            seen_contexts.remove(&(rel.to_string(), lineno));
            return;
        }
        contexts.push(json!({
            "name": name,
            "file": rel,
            "line": lineno,
            "end": end,
            "operators": ops,
            "calls": edges,
        }));
    };

    for (rel, lineno, name) in &exact_methods {
        let lines = &lines_by_file[rel];
        let end = java_block_end(lines, lineno - 1, rel.ends_with(".kt"));
        if !masks.contains_key(rel) {
            masks.insert(rel.clone(), jvm_source_lines_lang(lines, rel.ends_with(".kt")).1);
        }
        let ops = operators(lines, &masks[rel], *lineno, end);
        add_context(rel, *lineno, name, end, ops, true, &mut masks, &mut types_by_file, &lines_by_file, &mut seen_contexts, &mut contexts, wants_step);
    }

    if wants_ops || wants_step {
        for (rel, methods) in &methods_by_file {
            let lines = &lines_by_file[rel];
            for (lineno, name) in methods {
                if seen_contexts.contains(&(rel.clone(), *lineno)) {
                    continue;
                }
                let end = java_block_end(lines, lineno - 1, rel.ends_with(".kt"));
                let body = lines[lineno - 1..end.min(lines.len())].join("\n");
                let probe = if case_sensitive { body.clone() } else { body.to_lowercase() };
                let step_hit = wants_step && body.contains("StepVerifier");
                if step_hit || (wants_ops && probe.contains(&needle)) {
                    if !masks.contains_key(rel) {
                        masks.insert(rel.clone(), jvm_source_lines_lang(lines, rel.ends_with(".kt")).1);
                    }
                    let ops = operators(lines, &masks[rel], *lineno, end);
                    if step_hit || ops.iter().any(|op| match_name(op["name"].as_str().unwrap_or(""))) {
                        add_context(rel, *lineno, name, end, ops, wants_ops, &mut masks, &mut types_by_file, &lines_by_file, &mut seen_contexts, &mut contexts, wants_step);
                    }
                }
            }
        }
    }

    for ctx in &contexts {
        if let Some(ops) = ctx["operators"].as_array() {
            for op in ops {
                covered_locs.insert((ctx["file"].as_str().unwrap_or("").to_string(), op["line"].as_u64().unwrap_or(0) as usize));
            }
        }
        if let Some(edges) = ctx["calls"].as_array() {
            for edge in edges {
                covered_locs.insert((ctx["file"].as_str().unwrap_or("").to_string(), edge["line"].as_u64().unwrap_or(0) as usize));
            }
        }
    }
    for bucket in [&defs, &calls, &imports] {
        for item in bucket {
            covered_locs.insert((item["file"].as_str().unwrap_or("").to_string(), item["line"].as_u64().unwrap_or(0) as usize));
        }
    }

    let mut trunc = Map::new();
    json!({
        "contexts": cap_results(contexts, limit, "java_contexts", &mut trunc, &q, query, true),
        "definitions": cap_results(defs, limit, "java_defs", &mut trunc, &q, query, true),
        "calls": cap_results(calls, limit, "java_calls", &mut trunc, &q, query, true),
        "imports": cap_results(imports, limit, "java_imports", &mut trunc, &q, query, true),
        "truncated": trunc,
    })
}

pub fn webclient_calls(lines: &[String], rel: &str) -> Vec<WebClientCall> {
    let (code_lines, masks) = jvm_source_lines_lang(lines, rel.ends_with(".kt"));
    let code = code_lines.join("\n");
    let mask = masks.join("\n");
    let mut bases: HashMap<String, HashSet<String>> = HashMap::new();
    let mut config_keys = HashMap::new();
    for value in value_pat().captures_iter(&code) {
        let end = value.get(0).unwrap().end();
        if let Some(field) = value_field_re().captures(&code[end..]) {
            config_keys.insert(field[1].to_string(), value[1].to_string());
        }
    }
    let mut clients: HashSet<String> = webclient_java_re().captures_iter(&mask).map(|c| c[1].to_string()).collect();
    clients.extend(webclient_kt_re().captures_iter(&mask).map(|c| c[1].to_string()));
    for m in client_base_re().captures_iter(&code) {
        bases.entry(m[1].to_string()).or_default().insert(m[2].to_string());
    }
    let mut calls = Vec::new();
    for m in client_uri_re().captures_iter(&mask) {
        if !clients.contains(&m[1]) && !bases.contains_key(&m[1]) {
            continue;
        }
        let (end, depth) = paren_end(&mask, m.get(0).unwrap().end(), 1);
        if depth != 0 {
            continue;
        }
        let args = code[m.get(0).unwrap().end()..end.saturating_sub(1)].trim();
        let Some(path) = uri_path_re().captures(args) else { continue };
        let template = path[1].to_string();
        let mut base = String::new();
        let mut base_url = None;
        let mut base_ref = None;
        if bases.get(&m[1]).map(|s| s.len()).unwrap_or(0) == 1 {
            let value = bases[&m[1]].iter().next().unwrap().clone();
            if value.starts_with('"') {
                base = value[1..value.len() - 1].to_string();
                base_url = Some(base.clone());
            } else {
                base_ref = Some(config_keys.get(&value).cloned().unwrap_or(value));
            }
        }
        let mut uri = template.clone();
        let values: Vec<&str> = if args.starts_with('"') {
            args[path.get(0).unwrap().end()..].split(',').skip(1).collect()
        } else {
            Vec::new()
        };
        for arg in values {
            let Some(literal) = client_literal_re().captures(arg.trim()) else { break };
            let lit = literal.get(0).unwrap().as_str().trim_matches('"').to_string();
            uri = uri_placeholder_re().replacen(&uri, 1, &lit).into_owned();
        }
        let mut query = Vec::new();
        for param in query_param_re().captures_iter(args) {
            query.push((param[1].to_string(), param[2].trim().to_string()));
        }
        let query_keys = if !query.is_empty() {
            if query.iter().all(|(_, v)| client_literal_re().is_match(v)) {
                uri.push('?');
                uri.push_str(&query.iter().map(|(k, v)| format!("{k}={}", v.trim_matches('"'))).collect::<Vec<_>>().join("&"));
            }
            query.into_iter().map(|(k, _)| k).collect()
        } else {
            Vec::new()
        };
        if !base.is_empty() && !uri.starts_with("http://") && !uri.starts_with("https://") {
            uri = format!("{}/{}", base.trim_end_matches('/'), uri.trim_start_matches('/'));
        }
        calls.push(WebClientCall {
            method: m[2].to_uppercase(),
            template,
            file: rel.to_string(),
            line: code[..m.get(0).unwrap().start()].matches('\n').count() + 1,
            base_url,
            base_ref,
            query_keys,
            uri,
        });
    }
    calls
}

fn property_source_files(lines: &[String], source: &Path, root: &Path) -> Vec<String> {
    let mut resources = root.join("src/main/resources");
    if let Ok(rel) = source.strip_prefix(root) {
        for parent in rel.ancestors().skip(1) {
            if parent.file_name().and_then(|s| s.to_str()) == Some("main")
                && parent.parent().and_then(|p| p.file_name()).and_then(|s| s.to_str()) == Some("src")
            {
                resources = root.join(parent).join("resources");
                break;
            }
        }
    }
    let mut out = Vec::new();
    let is_kt = source.extension().and_then(|s| s.to_str()) == Some("kt");
    for member in iter_java_members_lang(lines, false, None, is_kt) {
        if member.kind == "fn" || member.kind == "method" {
            continue;
        }
        for (_, annotation) in member.ann_entries {
            let Some(m) = property_source_re().captures(&annotation) else { continue };
            let locations = m.name("locations").map(|g| g.as_str()).unwrap_or("");
            for literal in locations.trim_matches(|c| c == '{' || c == '}' || c == '[' || c == ']').split(',') {
                if let Some(location) = property_location_re().captures(literal.trim()) {
                    let path = PathBuf::from(&location[1]);
                    if !path.is_absolute() && !path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
                        out.push(resources.join(path).to_string_lossy().to_string());
                    }
                }
            }
        }
    }
    out
}

pub fn extract_java_facts(
    java_files: &[String],
    spring_config_files: &[String],
    root: &Path,
    cache: &mut FileCache,
    _config: &ProjectConfig,
    resource_files: &[String],
    include_webclient: bool,
) -> LayerFacts {
    let mut facts = LayerFacts::default();
    let add_defs = |fp: &str, cache: &mut FileCache, facts: &mut LayerFacts| {
        let lines = cache.shared_lines(fp);
        let keys: Vec<String> = if fp.ends_with(".properties") {
            parse_spring_properties(&lines).into_iter().collect()
        } else {
            spring_yaml_key_lines(&lines).into_keys().collect()
        };
        for k in keys {
            if SPRING_BUILTIN_PREFIXES.iter().any(|p| k.starts_with(p)) {
                facts.config_used_keys.insert(k.clone());
            }
            facts.config_defs.insert(k);
        }
    };
    let mut config_files: HashSet<String> = spring_config_files.iter().cloned().collect();
    for fp in spring_config_files {
        add_defs(fp, cache, &mut facts);
    }
    let mut resources: Option<HashSet<String>> = None;
    for fp in java_files {
        let rel = rel_path(fp, root);
        let (has_prop_src, has_webclient, has_cfg_props, has_cond_prop, has_val, has_env) = {
            let src = cache.text_ref(fp);
            (
                src.contains("PropertySource"),
                include_webclient && src.contains("WebClient") && src.contains(".uri"),
                src.contains("ConfigurationProperties"),
                src.contains("ConditionalOnProperty"),
                src.contains("Value("),
                src.contains("System.getenv"),
            )
        };
        if !(has_prop_src || has_webclient || has_cfg_props || has_cond_prop || has_val || has_env) {
            continue;
        }
        let lines = cache.shared_lines(fp);
        if has_prop_src {
            if resources.is_none() {
                resources = Some(resource_files.iter().cloned().collect());
            }
            for resource in property_source_files(&lines, Path::new(fp), root) {
                if resources.as_ref().is_some_and(|r| r.contains(&resource)) && !config_files.contains(&resource) {
                    config_files.insert(resource.clone());
                    add_defs(&resource, cache, &mut facts);
                }
            }
        }
        if has_webclient {
            facts.webclient.extend(webclient_calls(&lines, &rel));
        }
        let is_kotlin = rel.ends_with(".kt");
        if has_cfg_props {
            for key in configuration_property_keys_lang(&lines, is_kotlin) {
                facts.config_used_keys.insert(key);
            }
        }
        if has_cond_prop {
            for (lineno, key) in conditional_property_reads_lang(&lines, is_kotlin) {
                facts.config_used_keys.insert(key.clone());
                facts.config_reads.entry(key).or_default().push(ConfigRead {
                    file: rel.clone(),
                    line: lineno,
                    enclosing_fn: None,
                    via: Some("@ConditionalOnProperty".into()),
                });
            }
        }
        if !has_val && !has_env {
            continue;
        }
        let mut mask_state = JvmMaskState {
            is_kotlin: fp.ends_with(".kt"),
            ..JvmMaskState::default()
        };
        for (idx, raw) in lines.iter().enumerate() {
            let lineno = idx + 1;
            if !mask_state.in_block_comment
                && !mask_state.in_text_block
                && !raw.contains("/*")
                && !raw.contains("\"\"\"")
                && !raw.contains("Value(")
                && !raw.contains("System.getenv")
            {
                continue;
            }
            let (line, masked, next) = mask_jvm_comments_and_strings_state(raw, mask_state);
            mask_state = next;
            if has_val && masked.contains("Value(") {
                for m in value_pat().captures_iter(&line) {
                    let start = m.get(0).unwrap().start();
                    if masked.as_bytes().get(start) != Some(&b'@') {
                        continue;
                    }
                    let key = m[1].to_string();
                    let has_default = m.get(2).is_some();
                    let is_env_style = env_style_key_re().is_match(&key);
                    facts.config_used_keys.insert(key.clone());
                    facts.config_reads.entry(key.clone()).or_default().push(ConfigRead {
                        file: rel.clone(),
                        line: lineno,
                        enclosing_fn: None,
                        via: Some("@Value".into()),
                    });
                    if is_env_style {
                        facts.env_reads.entry(key).or_default().push(Location::new(&rel, lineno));
                    } else if !has_default {
                        facts.config_strict_reads.insert(key);
                    }
                }
            }
            if has_env && masked.contains("System.getenv") {
                for m in sys_env_pat().captures_iter(&line) {
                    let start = m.get(0).unwrap().start();
                    if masked.as_bytes().get(start) == Some(&b'S') {
                        facts.env_reads.entry(m[1].to_string()).or_default().push(Location::new(&rel, lineno));
                    }
                }
            }
        }
    }
    if config_files.is_empty() {
        facts.config_strict_reads.clear();
    }
    facts
}
