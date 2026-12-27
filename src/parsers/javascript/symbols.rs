use super::*;

pub fn dom_def_pats() -> &'static [Regex] {
    static RE: OnceLock<Vec<Regex>> = OnceLock::new();
    RE.get_or_init(|| vec![
        Regex::new(r#"\bid\s*=\s*\\?["']([a-zA-Z][a-zA-Z0-9_-]*)\\?["']"#).unwrap(),
        Regex::new(r#"\.id\s*=\s*["']([a-zA-Z][a-zA-Z0-9_-]*)["']"#).unwrap(),
        Regex::new(r#"[{,]\s*id\s*:\s*["']([a-zA-Z][a-zA-Z0-9_-]*)["']"#).unwrap(),
    ])
}
pub fn dom_ref_pats() -> &'static [Regex] {
    static RE: OnceLock<Vec<Regex>> = OnceLock::new();
    RE.get_or_init(|| vec![
        Regex::new(r#"getElementById\(\s*["']([a-zA-Z][a-zA-Z0-9_-]*)["']\s*\)"#).unwrap(),
        Regex::new(r##"querySelector(?:All)?(?:\s*<(?:[^<>()\n]|<[^<>()\n]*>)+>)?\s*\(\s*["']#([a-zA-Z][a-zA-Z0-9_-]*)(?:["']\s*\)|[\s>+~.:,\[])"##).unwrap(),
        Regex::new(r##"(?:^|[^\w$])(?:\$|jQuery)\(\s*["']#([a-zA-Z][a-zA-Z0-9_-]*)(?:["']\s*\)|[\s>+~.:,\[])"##).unwrap(),
    ])
}

fn collect_dom(line: &str, rel: &str, lineno: usize, facts: &mut LayerFacts, need_refs: bool) {
    if line.contains("id") {
        for pat in dom_def_pats() {
            for caps in pat.captures_iter(line) {
                facts.dom_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel, lineno));
            }
        }
    }
    if need_refs && (line.contains("getElementById") || line.contains("querySelector") || line.contains("$(") || line.contains("jQuery(")) {
        let mut ids = Vec::new();
        for pat in dom_ref_pats() {
            for caps in pat.captures_iter(line) {
                facts.dom_refs.entry(caps[1].to_string()).or_default().push(Location::new(rel, lineno));
                ids.push(caps[1].to_string());
            }
        }
        let mut uniq = Vec::new();
        for id in &ids {
            if !uniq.contains(id) {
                uniq.push(id.clone());
            }
        }
        if uniq.len() >= 2 && (line.contains("||") || line.contains("??")) {
            facts.dom_fallback_groups.insert((rel.to_string(), lineno), uniq);
        }
    }
}

pub fn extract_js_facts(
    js_files: &[String],
    non_vendor_js: &[String],
    html_files: &[String],
    root: &Path,
    cache: &mut FileCache,
    config: &ProjectConfig,
    ctx: JsExtractContext<'_>,
) -> LayerFacts {
    let JsExtractContext {
        mode,
        include_enclosing_fn,
        route_literals,
        hono_files,
        axios_imports,
        http_imports,
    } = ctx;
    let mut facts = LayerFacts::default();
    let need_full = mode == "check";
    let need_find_or_check = mode == "check" || mode == "find" || mode == "trace";
    let env_files: HashSet<_> = if need_find_or_check { non_vendor_js.iter().cloned().collect() } else { HashSet::new() };
    let collect_js_defs = !config.duplicate_helpers.js.is_empty() && need_full;
    static WINDOW_DEF_RE: OnceLock<Regex> = OnceLock::new();
    static FN_DEF_RE: OnceLock<Regex> = OnceLock::new();
    let window_def = WINDOW_DEF_RE.get_or_init(|| Regex::new(r"window\.([a-zA-Z_][a-zA-Z0-9_]*)\s*=").unwrap());
    let fn_def = FN_DEF_RE.get_or_init(|| Regex::new(r"(?:async\s+)?function\s+([a-zA-Z_][a-zA-Z0-9_]*)\s*\(").unwrap());
    let api_patterns = ApiRequestPatterns::new(&config.api_prefixes);
    for fp in js_files {
        let rel = rel_path(fp, root);
        let lines = cache.shared_lines(fp);
        if env_files.contains(fp) {
            let hono = hono_files.is_some_and(|files| files.contains(&rel));
            let reads = extract_js_env_reads_cached(fp, &rel, hono, cache);
            for (k, locs) in reads {
                facts.env_reads.entry(k).or_default().extend(locs);
            }
        }
        let imported = axios_imports.and_then(|m| m.get(&rel));
        let wrappers = http_imports.and_then(|m| m.get(&rel));
        let has_signal = need_find_or_check
            && (imported.is_some()
                || wrappers.is_some()
                || has_js_api_signal(cache.text_ref(fp), &config.api_prefixes));
        if has_signal {
            facts.api_calls.extend(extract_api_calls_with_patterns(
                &lines,
                &rel,
                fp,
                cache,
                &api_patterns,
                ApiScanOptions {
                    is_js_file: true,
                    include_enclosing_fn,
                    route_literals: route_literals.and_then(|m| m.get(&rel)),
                    imported,
                    http_wrappers: wrappers,
                },
            ));
        }
        for (idx, line) in lines.iter().enumerate() {
            collect_dom(line, &rel, idx + 1, &mut facts, need_find_or_check);
            if need_full && (line.contains("window.") || line.contains("function")) {
                for caps in window_def.captures_iter(line) {
                    facts.handler_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel.clone(), idx + 1));
                }
                for caps in fn_def.captures_iter(line) {
                    facts.handler_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel.clone(), idx + 1));
                }
            }
            if collect_js_defs {
                let name = js_def(line);
                if !name.is_empty() {
                    facts.js_defs.entry(name).or_default().push(Location::new(rel.clone(), idx + 1));
                }
            }
        }
    }
    if !need_full {
        return facts;
    }
    static ASSIGN_PAT: OnceLock<Regex> = OnceLock::new();
    static INLINE_EV_PAT: OnceLock<Regex> = OnceLock::new();
    static HTML_WORD_PAT: OnceLock<Regex> = OnceLock::new();
    static WIN_READ_PAT: OnceLock<Regex> = OnceLock::new();
    static BARE_PAT: OnceLock<Regex> = OnceLock::new();
    static DECL_PAT: OnceLock<Regex> = OnceLock::new();
    let assign_pat = ASSIGN_PAT.get_or_init(|| Regex::new(r"\bwindow\.([A-Za-z_][A-Za-z0-9_]*)\s*=([^=]|$)").unwrap());
    for fp in non_vendor_js.iter().chain(html_files.iter()) {
        let rel = rel_path(fp, root);
        if !cache.text_ref(fp).contains("window.") {
            continue;
        }
        let lines = cache.shared_lines(fp);
        for (idx, line) in lines.iter().enumerate() {
            if line.contains("window.") {
                for caps in assign_pat.captures_iter(line) {
                    facts.window_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel.clone(), idx + 1));
                }
            }
        }
    }
    if !facts.window_defs.is_empty() {
        let html_blob = html_files.iter().map(|fp| cache.text_ref(fp).to_owned()).collect::<Vec<_>>().join("\n");
        let js_blob = non_vendor_js.iter().map(|fp| cache.text_ref(fp).to_owned()).collect::<Vec<_>>().join("\n");
        let js_no_assign = assign_pat.replace_all(&js_blob, "").into_owned();
        let inline_ev = INLINE_EV_PAT.get_or_init(|| Regex::new(r#"(?i)\bon[a-z]+\s*=\s*["'][^"']*?\b([A-Za-z_][A-Za-z0-9_]*)\("#).unwrap());
        let js_inline_calls: HashSet<String> = inline_ev.captures_iter(&js_blob).map(|c| c[1].to_string()).collect();
        let html_words: HashSet<String> = HTML_WORD_PAT.get_or_init(|| Regex::new(r"[A-Za-z_$][\w$]*").unwrap()).find_iter(&html_blob).map(|m| m.as_str().to_string()).collect();
        let window_reads: HashSet<String> = WIN_READ_PAT.get_or_init(|| Regex::new(r"\bwindow\.([A-Za-z_$][\w$]*)").unwrap()).captures_iter(&js_no_assign).map(|c| c[1].to_string()).collect();
        let mut bare_counts: HashMap<String, usize> = HashMap::new();
        for caps in BARE_PAT.get_or_init(|| Regex::new(r"(?:^|[^\w$.])([A-Za-z_$][\w$]*)").unwrap()).captures_iter(&js_no_assign) {
            *bare_counts.entry(caps[1].to_string()).or_default() += 1;
        }
        let mut decl_counts: HashMap<String, usize> = HashMap::new();
        for caps in DECL_PAT.get_or_init(|| Regex::new(r"(?:\bfunction\s*\*?\s*|\b(?:const|let|var)\s+)([A-Za-z_$][\w$]*)").unwrap()).captures_iter(&js_no_assign) {
            *decl_counts.entry(caps[1].to_string()).or_default() += 1;
        }
        for fn_name in facts.window_defs.keys().cloned().collect::<Vec<_>>() {
            if html_words.contains(&fn_name)
                || window_reads.contains(&fn_name)
                || bare_counts.get(&fn_name).copied().unwrap_or(0) > decl_counts.get(&fn_name).copied().unwrap_or(0)
                || js_inline_calls.contains(&fn_name)
            {
                facts.window_used.insert(fn_name);
            }
        }
    }
    facts
}

fn html_attr_str() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"\b(?:id|class|onclick|onchange|oninput|onsubmit|for|name|href|src|type|role|aria-[a-z-]+|data-[a-z-]+)\s*=\s*["'][^"']*["']"#).unwrap()
    })
}

pub(crate) fn outline_js_hooks(
    lines: &[String],
    rel: &str,
    fp: &str,
    cache: &mut FileCache,
    patterns: &ApiRequestPatterns,
    route_literals: &LiteralPositions,
) -> Vec<String> {
    let requests = patterns.outline_requests(lines, rel, fp, cache, Some(route_literals));
    let mut hooks = Vec::new();
    let mut linked = HashSet::new();
    if lines.iter().any(|line| line.contains("addEventListener")) {
        let js = if rel.ends_with(".vue") {
            JsSource::new(&lines.join("\n")).into()
        } else {
            cache.shared_js(fp)
        };
        for (index, token) in js.tokens.iter().enumerate() {
            if !matches!(token.text.as_str(), "getElementById" | "querySelector") {
                continue;
            }
            let Ok(opening) = usize::try_from(js.call_opening(index + 1)) else { continue };
            if js.closes.get(&opening) != Some(&(opening + 2)) {
                continue;
            }
            let Some(literal) = js.tokens[opening + 1].literal_ref(false) else { continue };
            let id = if token.text == "getElementById" {
                literal
            } else if let Some(id) = literal.strip_prefix('#') {
                id
            } else {
                continue;
            };
            if !id.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                || !id.chars().all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-'))
            {
                continue;
            }
            let mut after = opening + 3;
            if js.text(after) == "?" {
                after += 1;
            }
            if !js.words_are(after, after + 3, &[".", "addEventListener", "("]) {
                continue;
            }
            let args = js.parts(after + 2);
            let [event, (start, end), ..] = args.as_slice() else { continue };
            let Some(event) = js.literal(*event, false).and_then(|token| token.literal_ref(false)) else { continue };
            let callback_head = js.text(*start);
            if end - start == 1 && is_identifier(callback_head) {
                hooks.push(format!("#{id} -> {callback_head}()"));
                continue;
            }
            if !matches!(callback_head, "(" | "async" | "function") && js.text(start + 1) != "=>" {
                continue;
            }
            if *end <= *start || *start >= js.tokens.len() || *end > js.tokens.len() {
                continue;
            }
            let first = &js.tokens[*start];
            let last = &js.tokens[end - 1];
            let last_extra_lines = last.text.bytes().filter(|&b| b == b'\n').count();
            let last_end_line = last.line.saturating_add(last_extra_lines);
            let start_idx = first.line.saturating_sub(1);
            let end_idx = last_end_line.min(lines.len());
            if start_idx >= end_idx || start_idx >= lines.len() {
                continue;
            }
            let mut callback = lines[start_idx..end_idx].to_vec();
            let trunc_at = match last.text.rfind('\n') {
                Some(after_nl) => last.text.len() - after_nl - 1,
                None => last.column.saturating_add(last.text.len()),
            };
            if last_end_line <= lines.len()
                && let Some(last_line) = callback.last_mut()
                && trunc_at < last_line.len()
                && last_line.is_char_boundary(trunc_at)
            {
                last_line.truncate(trunc_at);
            }
            if first.column > 0
                && first.column <= callback[0].len()
                && callback[0].is_char_boundary(first.column)
            {
                callback[0].drain(..first.column);
            }
            let mut found_request = false;
            for call in extract_api_calls(
                &callback, rel, fp, cache, patterns, ApiScanOptions::default(),
            ) {
                if call.via == "call" && let Some(method) = call.method {
                    hooks.push(format!("#{id} -> {method} {}", call.raw));
                    linked.insert((first.line + call.line - 1, method, call.raw));
                    found_request = true;
                }
            }
            if !found_request {
                hooks.push(format!("#{id} -> {event}"));
            }
        }
    }
    for call in requests {
        if call.via == "call" && let Some(method) = call.method
        {
            let from_listener = (call.line, method, call.raw);
            if !linked.contains(&from_listener) {
                hooks.push(format!("-> {} {}", from_listener.1, from_listener.2));
            }
        }
    }
    hooks.into_iter().collect::<indexmap::IndexSet<_>>().into_iter().collect()
}

pub fn find_js_symbols(
    search: SymbolQuery<'_>,
    files: &[String],
    root: &Path,
    cache: &mut FileCache,
    exclude_keys: &HashSet<String>,
    covered_locs: &mut HashSet<(String, usize)>,
    api_prefixes: &[String],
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
    let mut defs = Vec::new();
    let mut str_refs = Vec::new();
    let mut props = Vec::new();
    let mut obj_keys = Vec::new();
    let mut seen_defs = HashSet::new();
    let mut seen_str = HashSet::new();
    let mut seen_prop = HashSet::new();
    static OBJ_KEYS_PY_RE: OnceLock<Regex> = OnceLock::new();
    static STR_PAT_RE: OnceLock<Regex> = OnceLock::new();
    static JS_PROP_RE: OnceLock<Regex> = OnceLock::new();
    let obj_keys_py = OBJ_KEYS_PY_RE.get_or_init(|| Regex::new(r"(?:^|[{,])\s*([A-Za-z_$][\w$]*)\s*:").unwrap());
    let str_pat = STR_PAT_RE.get_or_init(|| Regex::new(r#"["']([a-zA-Z_][a-zA-Z0-9_:-]{1,63})["']"#).unwrap());
    let js_prop = JS_PROP_RE.get_or_init(|| Regex::new(r"\.([A-Za-z_$][A-Za-z0-9_$]{1,63})\b").unwrap());
    let cs_finder = case_sensitive.then(|| memchr::memmem::Finder::new(query.as_bytes()));
    let ci_ac = (!case_sensitive && query.is_ascii()).then(|| {
        aho_corasick::AhoCorasick::builder()
            .ascii_case_insensitive(true)
            .build([query])
            .unwrap()
    });
    let line_hits = |text: &str| -> bool {
        if let Some(ref finder) = cs_finder {
            finder.find(text.as_bytes()).is_some()
        } else if let Some(ref ac) = ci_ac {
            ac.is_match(text)
        } else {
            text.to_lowercase().contains(&needle)
        }
    };
    for fp in files {
        let rel = rel_path(fp, root);
        let is_vue = fp.ends_with(".vue");
        let is_ts = is_vue || has_ext(fp, TS_EXTS);
        let is_js_like = is_ts || has_ext(fp, JS_EXTS);
        let owned_lines;
        let shared_lines;
        let lines: &[String] = if is_vue {
            owned_lines = vue_script_lines(cache.text_ref(fp));
            &owned_lines
        } else {
            shared_lines = cache.shared_lines(fp);
            &shared_lines
        };
        let mut in_block = false;
        for (idx, raw) in lines.iter().enumerate() {
            let lineno = idx + 1;
            let (code, next) = if is_js_like { strip_js_comments(raw, in_block) } else { (raw.clone(), false) };
            in_block = next;
            if !line_hits(raw) {
                continue;
            }
            if is_js_like {
                let mut keys = BTreeSet::new();
                for caps in obj_keys_py.captures_iter(&code) {
                    let end = caps.get(0).unwrap().end();
                    if code[end..].starts_with(':') {
                        continue;
                    }
                    keys.insert(caps[1].to_string());
                }
                for k in keys {
                    if match_name(&k) && !exclude_keys.contains(&k) {
                        obj_keys.push(json!({"name": k, "file": rel, "line": lineno}));
                    }
                }
            }
            let mut name = if is_ts {
                let t = ts_def(&code);
                if t.is_empty() { js_def(&code) } else { t }
            } else {
                js_def(&code)
            };
            if name.is_empty() && is_ts && code.contains('=') && code.contains('(')
                && let Some((ml, _)) = match_multiline_ts_arrow(lines, idx) {
                    name = ml;
                }
            if !name.is_empty() && match_name(&name) && seen_defs.insert((name.clone(), rel.clone(), lineno)) {
                defs.push(json!({"name": name, "file": rel, "line": lineno}));
            }
            let cleaned = js_line_str_clean(&code);
            let mut found_props = BTreeSet::new();
            for caps in js_prop.captures_iter(&cleaned) {
                let end = caps.get(0).unwrap().end();
                if cleaned[end..].trim_start().starts_with('(') {
                    continue;
                }
                found_props.insert(caps[1].to_string());
            }
            for p in found_props {
                if match_name(&p) && !exclude_keys.contains(&p) && seen_prop.insert((p.clone(), rel.clone(), lineno)) {
                    props.push(json!({"name": p, "file": rel, "line": lineno}));
                }
            }
            if !api_prefixes.iter().any(|p| code.contains(p)) {
                let cleaned_attr = html_attr_str().replace_all(&code, "");
                let mut found_str = BTreeSet::new();
                for caps in str_pat.captures_iter(&cleaned_attr) {
                    found_str.insert(caps[1].to_string());
                }
                for s in found_str {
                    if match_name(&s) && !exclude_keys.contains(&s) && seen_str.insert((s.clone(), rel.clone(), lineno)) {
                        str_refs.push(json!({"name": s, "file": rel, "line": lineno}));
                    }
                }
            }
        }
    }
    let names: HashSet<String> = defs.iter().filter_map(|d| d.get("name").and_then(|v| v.as_str()).map(|s| s.to_string())).collect();
    let mut calls = Vec::new();
    if !names.is_empty() {
        let mut sorted: Vec<_> = names.iter().cloned().collect();
        sorted.sort();
        let call_pat = Regex::new(&format!(
            r"(?:^|[^\w$])({})(?:\s*\(|\s*\??\.\s*[A-Za-z_$][\w$]*\s*\()",
            sorted.iter().map(|n| regex::escape(n)).collect::<Vec<_>>().join("|")
        ))
        .unwrap();
        let mut def_names_by_loc: HashMap<(String, usize), HashSet<String>> = HashMap::new();
        for d in &defs {
            if let (Some(name), Some(file), Some(line)) = (
                d.get("name").and_then(|v| v.as_str()),
                d.get("file").and_then(|v| v.as_str()),
                d.get("line").and_then(|v| v.as_u64()),
            ) {
                def_names_by_loc.entry((file.to_string(), line as usize)).or_default().insert(name.to_string());
            }
        }
        for fp in files {
            let rel = rel_path(fp, root);
            let is_vue = fp.ends_with(".vue");
            let is_js_like = is_vue || has_ext(fp, JS_TS_EXTS);
            let mut in_block = false;
            let owned_lines;
            let shared_lines;
            let scan_lines: &[String] = if is_vue {
                owned_lines = vue_script_lines(cache.text_ref(fp));
                &owned_lines
            } else {
                shared_lines = cache.shared_lines(fp);
                &shared_lines
            };
            for (idx, raw) in scan_lines.iter().enumerate() {
                let lineno = idx + 1;
                let (code, next) = if is_js_like { strip_js_comments(raw, in_block) } else { (raw.clone(), false) };
                in_block = next;
                if !line_hits(&code) {
                    continue;
                }
                let cleaned = js_line_str_clean(&code);
                let def_here = def_names_by_loc.get(&(rel.clone(), lineno));
                let mut found = BTreeSet::new();
                for caps in call_pat.captures_iter(&cleaned) {
                    found.insert(caps[1].to_string());
                }
                for n in found {
                    if def_here.is_some_and(|set| set.contains(&n)) {
                        continue;
                    }
                    calls.push(json!({"name": n, "file": rel, "line": lineno}));
                }
            }
        }
    }
    for bucket in [&defs, &calls, &str_refs, &props, &obj_keys] {
        for item in bucket {
            if let (Some(file), Some(line)) = (item.get("file").and_then(|v| v.as_str()), item.get("line").and_then(|v| v.as_u64())) {
                covered_locs.insert((file.to_string(), line as usize));
            }
        }
    }
    let mut trunc = serde_json::Map::new();
    json!({
        "definitions": cap_results(defs, limit, "js_defs", &mut trunc, &q, query, false),
        "calls": cap_results(calls, limit, "js_calls", &mut trunc, &q, query, false),
        "str_refs": cap_results(str_refs, limit, "js_str_refs", &mut trunc, &q, query, false),
        "props": cap_results(props, sub_limit(limit, 60), "js_props", &mut trunc, &q, query, false),
        "obj_keys": cap_results(obj_keys, limit, "js_obj_keys", &mut trunc, &q, query, false),
        "truncated": trunc,
    })
}
