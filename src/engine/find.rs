use super::*;

impl CodeMapEngine {
    pub fn find_many(
        &mut self,
        queries: &[String],
        limit: usize,
        exact: bool,
        case_sensitive: bool,
        kinds: Option<&[String]>,
    ) -> Vec<Value> {
        self.find_many_with_paths(queries, limit, exact, case_sensitive, kinds, &[])
    }

    pub fn find_many_with_paths(
        &mut self,
        queries: &[String],
        limit: usize,
        exact: bool,
        case_sensitive: bool,
        kinds: Option<&[String]>,
        paths: &[String],
    ) -> Vec<Value> {
        let _p = crate::profile::scope("engine.find_many");
        self.cache.clear();
        let has_valid = queries.iter().any(|q| q.trim().len() >= MIN_QUERY_LEN);
        let mut discovered = None;
        let mut facts = None;
        if has_valid {
            let mut disc = self.discover();
            if let Some(err) = Self::refuse_discovered(&disc) {
                return queries.iter().map(|_| err.clone()).collect();
            }
            let path_filters = normalize_path_filters(paths, &self.root);
            if !path_filters.is_empty() {
                disc = filter_discovered_by_paths(disc, &self.root, &path_filters);
            }
            let mut needles = HashSet::new();
            let mut has_slash = false;
            static DOTTED_PAT: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
                Regex::new(r"^[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*\.([A-Za-z_]\w*)$").unwrap()
            });
            let dotted_pat = &*DOTTED_PAT;
            for raw in queries {
                let qs = raw.trim();
                if qs.len() < MIN_QUERY_LEN {
                    continue;
                }
                if qs.contains('/') {
                    has_slash = true;
                }
                let ql = qs.to_lowercase();
                needles.insert(ql.clone());
                if ql.starts_with('#') && ql.len() > 1 {
                    needles.insert(ql[1..].to_string());
                }
                if let Some(caps) = dotted_pat.captures(qs)
                    && caps[1].len() >= MIN_QUERY_LEN
                {
                    needles.insert(caps[1].to_lowercase());
                }
            }
            let routes_only = kinds.is_some_and(|k| k.len() == 1 && k[0] == "route")
                && queries.iter().all(|q| q.starts_with('/'));
            let f = self.collect_facts(
                &disc,
                if routes_only {
                    FactMode::Routes
                } else {
                    FactMode::Find
                },
                if has_slash { None } else { Some(&needles) },
            );
            discovered = Some(disc);
            facts = Some(f);
        }
        let scan_cov = match (discovered.as_ref(), facts.as_ref()) {
            (Some(disc), Some(f)) => {
                let cov = build_scan_coverage(
                    disc.all_files.len(),
                    disc.skipped_oversized.len(),
                    f.diagnostics.len(),
                    f.unresolved_routes.len(),
                    0,
                    0,
                    0,
                    "",
                );
                (cov["status"] != "complete").then_some(cov)
            }
            _ => None,
        };
        queries.iter().map(|q| {
            if q.trim().len() < MIN_QUERY_LEN {
                json!({"query": q, "error": format!("query too short (min {MIN_QUERY_LEN} chars): every file would match")})
            } else {
                let mut item = self.find_inner(SymbolQuery { query: q, limit, exact, case_sensitive }, kinds, discovered.as_ref(), facts.as_ref());
                if let Some(ref cov) = scan_cov
                    && item.get("error").is_none() {
                        item["scan_coverage"] = cov.clone();
                    }
                item
            }
        }).collect()
    }

    fn find_inner(
        &mut self,
        search: SymbolQuery<'_>,
        kinds: Option<&[String]>,
        discovered: Option<&DiscoveredFiles>,
        facts: Option<&LayerFacts>,
    ) -> Value {
        let SymbolQuery {
            query,
            limit,
            exact,
            case_sensitive,
        } = search;
        let q = query.to_lowercase();
        let needle = if case_sensitive {
            query.to_string()
        } else {
            q.clone()
        };
        let class_selector = query.strip_prefix('.').is_some_and(|name| {
            !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
        });
        let text_pat = if class_selector {
            let flags = if case_sensitive { "" } else { "(?i)" };
            Some(Regex::new(&format!(r"{flags}{}(?:[^\w-]|$)", regex::escape(query))).unwrap())
        } else if exact {
            Some(exact_text_pattern(query, case_sensitive))
        } else {
            None
        };
        let discovered = discovered.cloned().unwrap_or_else(|| self.discover());
        if let Some(err) = Self::refuse_discovered(&discovered) {
            return err;
        }
        let owned_facts;
        let facts = if let Some(f) = facts {
            f
        } else {
            owned_facts = self.collect_facts(&discovered, FactMode::Find, None);
            &owned_facts
        };
        let rank_cand = |cand: &str| -> u8 {
            if cand == query {
                0
            } else if cand.to_lowercase() == q {
                1
            } else {
                2
            }
        };
        let match_name = |cand: &str| {
            if case_sensitive {
                if exact {
                    cand == query
                } else {
                    cand.contains(query)
                }
            } else {
                let cl = cand.to_lowercase();
                if exact { cl == q } else { cl.contains(&q) }
            }
        };
        let mut path_matches = HashSet::new();
        let mut matched_templates = HashSet::new();
        let mut path_query = None;
        if query.starts_with('/') {
            let pq = normalize_api_path(&needle);
            path_matches.insert(pq.clone());
            if !pq.contains("{}") {
                let mut templates: HashMap<String, HashSet<String>> = HashMap::new();
                for route in &facts.routes {
                    let key = route_match_key(&route.path, &route.norm);
                    let k = if case_sensitive {
                        key
                    } else {
                        key.to_lowercase()
                    };
                    templates.entry(k).or_default().insert(if case_sensitive {
                        route.norm.clone()
                    } else {
                        route.norm.to_lowercase()
                    });
                }
                let methods: HashMap<_, _> = templates
                    .keys()
                    .map(|k| (k.clone(), HashSet::from([k.clone()])))
                    .collect();
                matched_templates = match_route_methods(&pq, methods).unwrap_or_default();
                for key in &matched_templates {
                    if let Some(vals) = templates.get(key) {
                        path_matches.extend(vals.iter().cloned());
                    }
                }
            }
            path_query = Some(pq);
        }
        let mut routes = Vec::new();
        for route in &facts.routes {
            let path = if case_sensitive {
                route.path.clone()
            } else {
                route.path.to_lowercase()
            };
            let norm = if case_sensitive {
                route.norm.clone()
            } else {
                route.norm.to_lowercase()
            };
            let match_kind = if path == needle {
                "literal"
            } else if path_query.as_ref().is_some_and(|pq| &norm == pq) {
                "normalized"
            } else if !matched_templates.is_empty()
                && matched_templates.contains(&route_match_key(&route.path, &norm))
            {
                "template"
            } else if match_name(&route.path) || match_name(&route.norm) {
                "text"
            } else {
                continue;
            };
            let mut v = route.to_value();
            v["match"] = json!(match_kind);
            routes.push(v);
        }
        if query.starts_with('/') && kinds.is_some_and(|k| k.len() == 1 && k[0] == "route") {
            return json!({"query": query, "routes": routes, "truncated": {}});
        }
        let cs_finder = case_sensitive.then(|| memchr::memmem::Finder::new(needle.as_bytes()));
        let ci_ac = (!case_sensitive && needle.is_ascii()).then(|| {
            aho_corasick::AhoCorasick::builder()
                .ascii_case_insensitive(true)
                .build([needle.as_str()])
                .unwrap()
        });
        let text_contains_needle = |text: &str| -> bool {
            if let Some(ref finder) = cs_finder {
                finder.find(text.as_bytes()).is_some()
            } else if let Some(ref ac) = ci_ac {
                ac.is_match(text)
            } else {
                text.to_lowercase().contains(&needle)
            }
        };
        let (py_files, web_files, css_files, java_files, go_files, rust_files) = {
            let _p = crate::profile::scope("find.prefilter");
            let contains = |cache: &mut FileCache, fp: &str| {
                if cs_finder.is_some() || ci_ac.is_some() {
                    text_contains_needle(cache.text_ref(fp))
                } else {
                    cache.lowercase_text(fp).contains(&needle)
                }
            };
            let py_files: Vec<_> = discovered
                .py_files
                .iter()
                .filter(|fp| contains(&mut self.cache, fp))
                .cloned()
                .collect();
            let web_files: Vec<_> = discovered
                .html_files
                .iter()
                .chain(discovered.js_non_vendor_files.iter())
                .chain(discovered.ts_files.iter())
                .chain(discovered.jsp_files.iter())
                .filter(|fp| contains(&mut self.cache, fp))
                .cloned()
                .collect();
            let css_files: Vec<_> = discovered
                .css_files
                .iter()
                .filter(|fp| contains(&mut self.cache, fp))
                .cloned()
                .collect();
            static DOTTED_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
                Regex::new(r"^[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*\.[A-Za-z_]\w*$").unwrap()
            });
            let dotted = DOTTED_RE.is_match(query);
            let jvm_call = if dotted {
                jvm_dotted_call_pattern(query, case_sensitive)
            } else {
                None
            };
            let jvm_candidate = |cache: &mut FileCache, fp: &str| {
                let contains_needle = if cs_finder.is_some() || ci_ac.is_some() {
                    text_contains_needle(cache.text_ref(fp))
                } else {
                    cache.lowercase_text(fp).contains(&needle)
                };
                contains_needle
                    || jvm_call
                        .as_ref()
                        .is_some_and(|pat| pat.is_match(cache.text_ref(fp)))
            };
            let mut java_files: Vec<_> = discovered
                .java_files
                .iter()
                .filter(|fp| jvm_candidate(&mut self.cache, fp))
                .cloned()
                .collect();
            for fp in &discovered.java_test_files {
                let (hit, has_step_verifier) = {
                    let src = self.cache.text_ref(fp);
                    let contains_needle = if cs_finder.is_some() || ci_ac.is_some() {
                        text_contains_needle(src)
                    } else {
                        self.cache.lowercase_text(fp).contains(&needle)
                    };
                    let src = self.cache.text_ref(fp);
                    (
                        contains_needle || jvm_call.as_ref().is_some_and(|pat| pat.is_match(src)),
                        src.contains("StepVerifier"),
                    )
                };
                if !hit {
                    continue;
                }
                let stem = Path::new(fp)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                let stem_hit = if case_sensitive {
                    stem == query
                } else {
                    stem.to_lowercase() == q
                };
                let backtick_hit = if case_sensitive {
                    self.cache.text_ref(fp).contains(&format!("`{needle}`"))
                } else {
                    self.cache
                        .lowercase_text(fp)
                        .contains(&format!("`{needle}`"))
                };
                if dotted || stem_hit || has_step_verifier || backtick_hit {
                    java_files.push(fp.clone());
                }
            }
            let go_files: Vec<_> = discovered
                .go_files
                .iter()
                .filter(|fp| contains(&mut self.cache, fp))
                .cloned()
                .collect();
            let rust_files: Vec<_> = discovered
                .rust_files
                .iter()
                .filter(|fp| contains(&mut self.cache, fp))
                .cloned()
                .collect();
            (
                py_files, web_files, css_files, java_files, go_files, rust_files,
            )
        };
        let text_matches = |text: &str| {
            text_pat.as_ref().map_or_else(|| text_contains_needle(text), |pat| pat.is_match(text))
        };
        let mut css_selectors = Vec::new();
        let mut css_selector_locs = HashSet::new();
        let mut css_selector_total = 0;
        for fp in &css_files {
            let rel = rel_path(fp, &self.root);
            let lines = self.cache.shared_lines(fp);
            for (header, line) in crate::parsers::css::css_selector_headers(&lines) {
                if text_matches(&header) {
                    css_selector_locs.insert((rel.clone(), line));
                    css_selector_total += 1;
                    if limit == 0 || css_selectors.len() < limit {
                        css_selectors.push(json!({"name": header, "file": rel, "line": line}));
                    }
                }
            }
        }
        let mut fetches = Vec::new();
        let mut owned_fetches = Vec::new();
        let trace_routes = path_query.is_some()
            && kinds
                .is_none_or(|k| k.iter().any(|x| x == "route") && k.iter().any(|x| x == "caller"));
        let mut routes_by_key: HashMap<String, Vec<_>> = HashMap::new();
        if trace_routes {
            for route in &facts.routes {
                if !route.mount_unresolved {
                    routes_by_key
                        .entry(route_match_key(&route.path, &route.norm))
                        .or_default()
                        .push(route);
                }
            }
        }
        let route_key_matcher = if trace_routes {
            Some(crate::frameworks::common::RouteMatcher::new(
                routes_by_key
                    .keys()
                    .map(|k| (k.clone(), HashSet::from([k.clone()])))
                    .collect(),
            ))
        } else {
            None
        };
        for f in &facts.api_calls {
            let mut call = f.clone();
            if call.enclosing_fn.is_empty() && has_ext(&call.file, JS_TS_EXTS) {
                let fp = self.root.join(&call.file).to_string_lossy().to_string();
                call.enclosing_fn =
                    crate::parsers::javascript::js_fn_at(&fp, call.line, &mut self.cache);
            }
            if (!f.norm.is_empty() || f.via == "robot")
                && (match_name(&f.raw)
                    || match_name(&f.norm)
                    || path_matches.contains(
                        &(if case_sensitive {
                            f.norm.clone()
                        } else {
                            f.norm.to_lowercase()
                        }),
                    ))
            {
                let mut value = call.to_value();
                if trace_routes && f.via != "ref" && f.via != "path_ref" {
                    let status_obj = if f.origin_dynamic {
                        json!({"status": "unresolved_origin"})
                    } else {
                        let has_explicit_origin =
                            !f.is_relative || !f.host.is_empty() || f.raw.starts_with("//");
                        if has_explicit_origin && !(f.via == "robot" && is_local_robot_request(f)) {
                            json!({"status": "explicit_origin"})
                        } else if f.method.is_none() || !f.unresolved_arguments.is_empty() {
                            json!({"status": "unresolved_request"})
                        } else if let Some(matcher) = &route_key_matcher {
                            let keys = matcher.match_path(&f.norm).unwrap_or_default();
                            let mut candidates = Vec::new();
                            let mut key_list: Vec<_> = keys.into_iter().collect();
                            key_list.sort();
                            for key in key_list {
                                for route in routes_by_key.get(&key).into_iter().flatten() {
                                    if route.method.split(',').any(|m| {
                                        let m = m.trim().to_ascii_uppercase();
                                        f.method.as_ref().is_some_and(|fm| {
                                            m == fm.to_ascii_uppercase() || m == "ANY"
                                        })
                                    }) {
                                        let mut cand = route.to_value();
                                        cand["match"] = json!(if f.norm == key {
                                            "normalized"
                                        } else {
                                            "template"
                                        });
                                        candidates.push(cand);
                                    }
                                }
                            }
                            let status = if candidates.len() > 1 {
                                "ambiguous"
                            } else if candidates.is_empty() {
                                "no_match"
                            } else {
                                "matched"
                            };
                            json!({"status": status, "candidates": candidates})
                        } else {
                            json!({"status": "no_match"})
                        }
                    };
                    value["route_trace"] = status_obj;
                }
                fetches.push(value);
            } else if f.via == "robot" {
                let owner_matches = match_name(&f.enclosing_fn)
                    || (!case_sensitive
                        && !f.enclosing_fn.is_empty()
                        && robot_name(&f.enclosing_fn, false) == robot_name(query, false));
                if (!f.wrapper.is_empty() && match_name(&f.wrapper)) || owner_matches {
                    owned_fetches.push(call.to_value());
                }
            } else if f.via == "call" {
                let fn_matches = (!f.wrapper.is_empty() && match_name(&f.wrapper))
                    || (if case_sensitive {
                        call.enclosing_fn.clone()
                    } else {
                        call.enclosing_fn.to_lowercase()
                    }) == needle;
                if fn_matches {
                    owned_fetches.push(call.to_value());
                }
            }
        }
        fetches.sort_by(|a, b| {
            let ra = rank_cand(a["raw"].as_str().unwrap_or(""))
                .min(rank_cand(a["norm"].as_str().unwrap_or("")));
            let rb = rank_cand(b["raw"].as_str().unwrap_or(""))
                .min(rank_cand(b["norm"].as_str().unwrap_or("")));
            ra.cmp(&rb)
                .then(a["file"].as_str().cmp(&b["file"].as_str()))
                .then(a["line"].as_u64().cmp(&b["line"].as_u64()))
        });
        owned_fetches.sort_by(|a, b| {
            a["file"]
                .as_str()
                .cmp(&b["file"].as_str())
                .then(a["line"].as_u64().cmp(&b["line"].as_u64()))
        });
        let owned_fetches_total = owned_fetches.len();
        if limit > 0 {
            owned_fetches.truncate(limit);
        }
        fetches.extend(owned_fetches);

        let mut onclicks = Map::new();
        let mut onclick_keys: Vec<String> = facts
            .event_refs
            .keys()
            .filter(|fn_name| match_name(fn_name))
            .cloned()
            .collect();
        onclick_keys.sort_by(|a, b| rank_cand(a).cmp(&rank_cand(b)).then(a.cmp(b)));
        for fn_name in &onclick_keys {
            if let Some(locs) = facts.event_refs.get(fn_name) {
                onclicks.insert(
                    fn_name.clone(),
                    json!(locs.iter().map(|l| l.to_value()).collect::<Vec<_>>()),
                );
            }
        }

        let mut dom_ids = Map::new();
        let mut seen_dom: HashSet<(String, String, usize)> = HashSet::new();
        let mut all_dom_keys: HashSet<String> = facts.dom_defs.keys().cloned().collect();
        all_dom_keys.extend(facts.dom_refs.keys().cloned());
        let mut dom_keys: Vec<String> = all_dom_keys
            .into_iter()
            .filter(|el_id| {
                let probe = if query.starts_with('#') {
                    format!("#{el_id}")
                } else {
                    el_id.clone()
                };
                match_name(&probe)
            })
            .collect();
        dom_keys.sort_by(|a, b| rank_cand(a).cmp(&rank_cand(b)).then(a.cmp(b)));
        for el_id in &dom_keys {
            let mut items = Vec::new();
            for source_map in [&facts.dom_defs, &facts.dom_refs] {
                if let Some(locs) = source_map.get(el_id) {
                    for loc in locs {
                        if seen_dom.insert((el_id.clone(), loc.file.clone(), loc.line)) {
                            items.push(loc.to_value());
                        }
                    }
                }
            }
            if !items.is_empty() {
                dom_ids.insert(el_id.clone(), json!(items));
            }
        }
        let mut dom_added = false;
        if !css_files.is_empty() {
            for fp in &css_files {
                let rel = rel_path(fp, &self.root);
                let lines = self.cache.read_lines(fp);
                for (el_id, lineno) in extract_css_id_selectors(&lines) {
                    let probe = if query.starts_with('#') {
                        format!("#{el_id}")
                    } else {
                        el_id.clone()
                    };
                    if !match_name(&probe) {
                        continue;
                    }
                    if seen_dom.insert((el_id.clone(), rel.clone(), lineno)) {
                        if !dom_ids.contains_key(&el_id) {
                            dom_added = true;
                        }
                        dom_ids
                            .entry(el_id)
                            .or_insert_with(|| json!([]))
                            .as_array_mut()
                            .unwrap()
                            .push(json!({"file": rel, "line": lineno}));
                    }
                }
            }
        }
        let html_style_files: Vec<String> = web_files
            .iter()
            .filter(|fp| {
                (has_ext(fp, HTML_EXTS) || has_ext(fp, JSP_EXTS) || fp.ends_with(".vue"))
                    && self.cache.lowercase_text(fp).contains("<style")
            })
            .cloned()
            .collect();
        for fp in &html_style_files {
            let style_lines = extract_html_style_lines(&self.cache.read_text(fp));
            if style_lines.is_empty() {
                continue;
            }
            let rel = rel_path(fp, &self.root);
            for (el_id, lineno) in extract_css_id_selectors(&style_lines) {
                let probe = if query.starts_with('#') {
                    format!("#{el_id}")
                } else {
                    el_id.clone()
                };
                if !match_name(&probe) {
                    continue;
                }
                if seen_dom.insert((el_id.clone(), rel.clone(), lineno)) {
                    if !dom_ids.contains_key(&el_id) {
                        dom_added = true;
                    }
                    dom_ids
                        .entry(el_id)
                        .or_insert_with(|| json!([]))
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"file": rel, "line": lineno}));
                }
            }
        }
        if dom_added {
            let mut entries: Vec<(String, Value)> = dom_ids.into_iter().collect();
            entries.sort_by(|a, b| rank_cand(&a.0).cmp(&rank_cand(&b.0)).then(a.0.cmp(&b.0)));
            dom_ids = entries.into_iter().collect();
        }

        let includes: Vec<Value> = facts
            .template_includes
            .iter()
            .filter(|inc| match_name(&inc.name))
            .map(|inc| json!(inc))
            .collect();

        let mut py_path_refs = Vec::new();
        if query.starts_with('/') {
            let route_locs: HashSet<(String, usize)> = routes
                .iter()
                .filter_map(|r| {
                    Some((
                        r.get("file")?.as_str()?.to_string(),
                        r.get("line")?.as_u64()? as usize,
                    ))
                })
                .collect();
            for fp in &py_files {
                let rel = rel_path(fp, &self.root);
                let lines = self.cache.shared_lines(fp);
                for (idx, line) in lines.iter().enumerate() {
                    let lineno = idx + 1;
                    let line_hit = if let Some(pat) = &text_pat {
                        pat.is_match(line)
                    } else {
                        text_contains_needle(line)
                    };
                    if line_hit && !route_locs.contains(&(rel.clone(), lineno)) {
                        py_path_refs.push(json!({"file": rel, "line": lineno}));
                    }
                }
            }
        }
        let py_path_total = py_path_refs.len();
        let mut py_path_capped = py_path_refs;
        if limit > 0 {
            py_path_capped.truncate(limit);
        }

        let mut settings_uses = Map::new();
        let mut settings_decl = Map::new();
        let mut settings_web = Map::new();
        let mut known_settings = facts.config_defs.clone();
        if !self.config.settings.sources.is_empty() {
            known_settings
                .extend(extract_static_setting_keys(&self.root, &mut self.cache, &self.config).0);
        }
        let mut matched_keys: Vec<String> = known_settings
            .iter()
            .filter(|k| match_name(k))
            .cloned()
            .collect();
        matched_keys.sort_by(|a, b| rank_cand(a).cmp(&rank_cand(b)).then(a.cmp(b)));
        if !matched_keys.is_empty() {
            let mut spring_properties = Vec::new();
            for fp in &discovered.spring_config_files {
                if fp.ends_with(".properties") {
                    spring_properties.push(fp.clone());
                    continue;
                }
                let rel = rel_path(fp, &self.root);
                let key_lines = spring_yaml_key_lines(&self.cache.read_lines(fp));
                for key in &matched_keys {
                    if let Some(lines) = key_lines.get(key) {
                        let entry = settings_decl
                            .entry(key.clone())
                            .or_insert_with(|| json!([]));
                        if let Some(arr) = entry.as_array_mut() {
                            arr.extend(lines.iter().map(|line| json!({"file": rel, "line": line})));
                        }
                    }
                }
            }
            let mut key_read_locs: HashMap<&str, HashSet<(String, usize)>> = HashMap::new();
            for key in &matched_keys {
                if let Some(reads) = facts.config_reads.get(key) {
                    settings_uses.insert(key.clone(), json!(reads));
                    let locs = key_read_locs.entry(key.as_str()).or_default();
                    for u in reads {
                        locs.insert((u.file.clone(), u.line));
                    }
                }
            }
            let ac = AhoCorasick::new(&matched_keys).ok();
            if let Some(ref ac) = ac {
                if !py_files.is_empty() {
                    let mut hit_keys: Vec<usize> = Vec::new();
                    for fp in &py_files {
                        let rel = rel_path(fp, &self.root);
                        let lines = self.cache.shared_lines(fp);
                        for (idx, line) in lines.iter().enumerate() {
                            if !ac.is_match(line) {
                                continue;
                            }
                            let lineno = idx + 1;
                            let trimmed = line.trim_start();
                            hit_keys.clear();
                            for mat in ac.find_overlapping_iter(line) {
                                let pid = mat.pattern().as_usize();
                                if hit_keys.contains(&pid) {
                                    continue;
                                }
                                let start = mat.start();
                                let end = mat.end();
                                let quoted = start > 0
                                    && matches!(line.as_bytes()[start - 1], b'"' | b'\'')
                                    && line
                                        .as_bytes()
                                        .get(end)
                                        .is_some_and(|&b| b == b'"' || b == b'\'');
                                let colon_decl = trimmed
                                    .strip_prefix(matched_keys[pid].as_str())
                                    .is_some_and(|rest| {
                                        let r = rest.trim_start();
                                        r.strip_prefix(':')
                                            .is_some_and(|after| !after.trim_start().is_empty())
                                    });
                                if quoted || colon_decl {
                                    let key = &matched_keys[pid];
                                    let already_read = key_read_locs
                                        .get(key.as_str())
                                        .is_some_and(|s| s.contains(&(rel.clone(), lineno)));
                                    if !already_read {
                                        let entry = settings_decl
                                            .entry(key.clone())
                                            .or_insert_with(|| json!([]));
                                        if let Some(arr) = entry.as_array_mut() {
                                            arr.push(json!({"file": rel, "line": lineno}));
                                        }
                                    }
                                    hit_keys.push(pid);
                                }
                            }
                        }
                    }
                }
                if !spring_properties.is_empty() {
                    let mut hit_keys: Vec<usize> = Vec::new();
                    for fp in &spring_properties {
                        let rel = rel_path(fp, &self.root);
                        let lines = self.cache.shared_lines(fp);
                        for (idx, line) in lines.iter().enumerate() {
                            let trimmed = line.trim_start();
                            if trimmed.is_empty() || !ac.is_match(trimmed) {
                                continue;
                            }
                            let lineno = idx + 1;
                            hit_keys.clear();
                            for mat in ac.find_overlapping_iter(trimmed) {
                                if mat.start() != 0 {
                                    break;
                                }
                                let pid = mat.pattern().as_usize();
                                if hit_keys.contains(&pid) {
                                    continue;
                                }
                                let rest = trimmed[mat.end()..].trim_start();
                                if rest.starts_with('=') || rest.starts_with(':') {
                                    let key = &matched_keys[pid];
                                    let entry = settings_decl
                                        .entry(key.clone())
                                        .or_insert_with(|| json!([]));
                                    if let Some(arr) = entry.as_array_mut() {
                                        arr.push(json!({"file": rel, "line": lineno}));
                                    }
                                    hit_keys.push(pid);
                                }
                            }
                        }
                    }
                }
                if !web_files.is_empty() {
                    let mut hit_keys: Vec<usize> = Vec::new();
                    for fp in &web_files {
                        let rel = rel_path(fp, &self.root);
                        let lines = self.cache.shared_lines(fp);
                        for (idx, line) in lines.iter().enumerate() {
                            if !ac.is_match(line) {
                                continue;
                            }
                            let lineno = idx + 1;
                            hit_keys.clear();
                            for mat in ac.find_overlapping_iter(line) {
                                let pid = mat.pattern().as_usize();
                                if hit_keys.contains(&pid) {
                                    continue;
                                }
                                let start = mat.start();
                                let end = mat.end();
                                let prev_ok = line[..start]
                                    .chars()
                                    .next_back()
                                    .is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '-');
                                let next_ok = line[end..]
                                    .chars()
                                    .next()
                                    .is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '-');
                                if prev_ok && next_ok {
                                    let key = &matched_keys[pid];
                                    let entry = settings_web
                                        .entry(key.clone())
                                        .or_insert_with(|| json!([]));
                                    if let Some(arr) = entry.as_array_mut() {
                                        arr.push(json!({"file": rel, "line": lineno}));
                                    }
                                    hit_keys.push(pid);
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut covered: HashSet<(String, usize)> = py_path_capped
            .iter()
            .filter_map(|x| {
                Some((
                    x.get("file")?.as_str()?.to_string(),
                    x.get("line")?.as_u64()? as usize,
                ))
            })
            .collect();
        let mut js_exclude: HashSet<String> = matched_keys.iter().cloned().collect();
        js_exclude.extend(dom_keys.iter().cloned());
        js_exclude.extend(onclick_keys.iter().cloned());
        let py_exclude: HashSet<String> = matched_keys.iter().cloned().collect();

        let mut js_res = json!({"definitions": [], "calls": [], "str_refs": [], "props": [], "obj_keys": [], "truncated": {}});
        let mut py_res = json!({"definitions": [], "calls": [], "attrs": [], "const_refs": [], "dict_keys": [], "args": [], "strings": [], "imports": [], "sql_refs": [], "truncated": {}});
        let mut java_res =
            json!({"definitions": [], "calls": [], "imports": [], "contexts": [], "truncated": {}});
        let mut go_res = json!({"definitions": [], "calls": [], "imports": [], "truncated": {}});
        let mut rust_res = json!({"definitions": [], "calls": [], "imports": [], "truncated": {}});
        let mut robot_res = json!({});
        for &lang in LanguageId::ALL {
            match lang {
                LanguageId::JavaScript => {
                    if !web_files.is_empty() {
                        let _p = crate::profile::scope("find.js_symbols");
                        js_res = find_js_symbols(
                            search,
                            &web_files,
                            &self.root,
                            &mut self.cache,
                            &js_exclude,
                            &mut covered,
                            &self.config.api_prefixes,
                        );
                    }
                }
                LanguageId::TypeScript | LanguageId::Vue | LanguageId::Html => {}
                LanguageId::Python => {
                    if !py_files.is_empty() {
                        let _p = crate::profile::scope("find.py_symbols");
                        py_res = find_python_symbols(
                            search,
                            &py_files,
                            &self.root,
                            &mut self.cache,
                            &py_exclude,
                            &mut covered,
                        );
                    }
                }
                LanguageId::Jvm => {
                    if !java_files.is_empty() {
                        let _p = crate::profile::scope("find.java_symbols");
                        java_res = find_java_symbols(
                            search,
                            &java_files,
                            &self.root,
                            &mut self.cache,
                            &mut covered,
                        );
                    }
                }
                LanguageId::Go => {
                    if !go_files.is_empty() {
                        let _p = crate::profile::scope("find.go_symbols");
                        go_res = find_go_symbols(
                            search,
                            &go_files,
                            &self.root,
                            &mut self.cache,
                            &mut covered,
                        );
                    }
                }
                LanguageId::Rust => {
                    if !rust_files.is_empty() {
                        let _p = crate::profile::scope("find.rust_symbols");
                        rust_res = find_rust_symbols(
                            query,
                            &rust_files,
                            &self.root,
                            &mut self.cache,
                            limit,
                            exact,
                            case_sensitive,
                            &mut covered,
                        );
                    }
                }
                LanguageId::Robot => {
                    if !discovered.robot_files.is_empty()
                        && kinds
                            .is_none_or(|k| k.iter().any(|x| x == "definition" || x == "caller"))
                    {
                        robot_res = find_robot_symbols(
                            query,
                            &discovered,
                            &self.root,
                            &mut self.cache,
                            limit,
                            exact,
                            case_sensitive,
                        );
                    }
                }
                LanguageId::Css | LanguageId::Sql | LanguageId::EnvShell => {}
            }
        }
        let sub_lim = crate::parsers::common::sub_limit(limit, 15);
        let need_text_layers = kinds.is_none_or(|k| k.iter().any(|x| x == "text"));
        let mut tests = Vec::new();
        let mut tests_total = 0usize;
        let mut other = Vec::new();
        let mut other_total = 0;
        if need_text_layers {
            let _p = crate::profile::scope("find.text_scan");
            let contains = |cache: &mut FileCache, fp: &str| {
                if cs_finder.is_some() || ci_ac.is_some() {
                    text_contains_needle(cache.text_ref(fp))
                } else {
                    cache.lowercase_text(fp).contains(&needle)
                }
            };
            let java_has_receiver = java_res
                .get("calls")
                .and_then(|v| v.as_array())
                .is_some_and(|calls| calls.iter().any(|c| c.get("receiver").is_some()));
            let test_files: Vec<String> = if java_has_receiver {
                discovered
                    .py_test_files
                    .iter()
                    .chain(&discovered.ts_test_files)
                    .chain(&discovered.go_test_files)
                    .chain(&discovered.rust_test_files)
                    .cloned()
                    .collect()
            } else {
                discovered.all_test_files()
            };
            for fp in test_files {
                if !contains(&mut self.cache, &fp) {
                    continue;
                }
                let rel = rel_path(&fp, &self.root);
                let mut first = 0;
                let mut hits = 0;
                let lines = self.cache.shared_lines(&fp);
                for (idx, line) in lines.iter().enumerate() {
                    let matched = if let Some(pat) = &text_pat {
                        pat.is_match(line)
                    } else {
                        text_contains_needle(line)
                    };
                    if matched {
                        hits += 1;
                        if first == 0 {
                            first = idx + 1;
                        }
                    }
                }
                if hits > 0 {
                    tests.push(json!({"file": rel, "line": first, "hits": hits}));
                }
            }
            tests.sort_by(|a, b| {
                b["hits"]
                    .as_u64()
                    .cmp(&a["hits"].as_u64())
                    .then(a["file"].as_str().cmp(&b["file"].as_str()))
            });
            tests_total = tests.len();
            if sub_lim > 0 {
                tests.truncate(sub_lim);
            }
            for fp in &discovered.other_files {
                if !contains(&mut self.cache, fp) {
                    continue;
                }
                let rel = rel_path(fp, &self.root);
                let lines = self.cache.shared_lines(fp);
                for (idx, line) in lines.iter().enumerate() {
                    if text_matches(line) {
                        other_total += 1;
                        if sub_lim == 0 || other.len() < sub_lim {
                            other.push(json!({"file": rel, "line": idx + 1, "text": line.trim().chars().take(140).collect::<String>()}));
                        }
                    }
                }
            }
        }
        let mut outbound: Vec<Value> = facts
            .webclient
            .iter()
            .filter(|call| {
                match_name(&call.template)
                    || match_name(&call.uri)
                    || call.base_url.as_deref().is_some_and(match_name)
                    || call.base_ref.as_deref().is_some_and(match_name)
            })
            .map(|call| json!(call))
            .collect();
        let mut maven: Vec<Value> = facts
            .maven
            .iter()
            .filter(|entry| {
                match_name(&entry.name)
                    || entry
                        .source_roots
                        .values()
                        .any(|paths| paths.iter().any(|src| match_name(src)))
            })
            .map(|entry| json!(entry))
            .collect();
        let mut env_hits = Map::new();
        let mut env_keys_set: HashSet<String> = facts.env_reads.keys().cloned().collect();
        env_keys_set.extend(facts.env_decls.keys().cloned());
        env_keys_set.extend(facts.env_sh.keys().cloned());
        let mut env_keys: Vec<String> =
            env_keys_set.into_iter().filter(|k| match_name(k)).collect();
        env_keys.sort_by(|a, b| rank_cand(a).cmp(&rank_cand(b)).then(a.cmp(b)));
        for k in env_keys {
            env_hits.insert(k.clone(), json!({
                "reads": facts.env_reads.get(&k).map(|l| l.iter().map(|x| x.to_value()).collect::<Vec<_>>()).unwrap_or_default(),
                "example": facts.env_decls.get(&k).map(|l| l.iter().map(|x| x.to_value()).collect::<Vec<_>>()).unwrap_or_default(),
                "sh": facts.env_sh.get(&k).map(|l| l.iter().map(|x| x.to_value()).collect::<Vec<_>>()).unwrap_or_default(),
            }));
        }
        let mut truncated = Map::new();
        for (key, total, shown) in [
            ("css_selectors", css_selector_total, css_selectors.len()),
            ("other", other_total, other.len()),
        ] {
            if total > shown {
                truncated.insert(key.into(), json!(total - shown));
            }
        }
        if py_path_total > py_path_capped.len() {
            truncated.insert(
                "py_path_refs".into(),
                json!(py_path_total - py_path_capped.len()),
            );
        }
        if limit > 0 {
            if owned_fetches_total > limit {
                truncated.insert("fetches".into(), json!(owned_fetches_total - limit));
            }
            if outbound.len() > limit {
                truncated.insert("webclient".into(), json!(outbound.len() - limit));
                outbound.truncate(limit);
            }
            if maven.len() > limit {
                truncated.insert("maven".into(), json!(maven.len() - limit));
                maven.truncate(limit);
            }
        }
        for section in [&js_res, &py_res, &java_res, &go_res, &rust_res, &robot_res] {
            if let Some(part) = section.get("truncated").and_then(|v| v.as_object()) {
                for (k, v) in part {
                    truncated.insert(k.clone(), v.clone());
                }
            }
        }
        if let Some(obj) = robot_res.as_object_mut() {
            obj.remove("truncated");
        }
        let mut res = json!({
            "query": query,
            "py_path_refs": py_path_capped,
            "settings_uses": settings_uses,
            "settings_decl": settings_decl,
            "settings_web": settings_web,
            "routes": routes,
            "maven": maven,
            "webclient": outbound,
            "fetches": fetches,
            "onclicks": onclicks,
            "dom_ids": dom_ids,
            "includes": includes,
            "js": js_res,
            "python": py_res,
            "java": java_res,
            "go": go_res,
            "rust": rust_res,
            "tests": tests,
            "env": env_hits,
            "other": other,
            "truncated": truncated,
        });
        if !css_selectors.is_empty() {
            res["css_selectors"] = json!(css_selectors);
        }
        if robot_res.as_object().is_some_and(|m| !m.is_empty()) {
            res["robot"] = robot_res;
        }
        if tests_total > 0 {
            res["tests_total"] = json!(tests_total);
        }
        static IDENT_RE: std::sync::LazyLock<Regex> =
            std::sync::LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_./:#$-]+$").unwrap());
        let ident = &*IDENT_RE;
        let has_structured = has_find_structured(&res);
        if need_text_layers && (!ident.is_match(query) || !has_structured) {
            let _p = crate::profile::scope("find.text_scan");
            let mut text = Vec::new();
            let mut text_total = 0;
            for fp in py_files
                .iter()
                .chain(web_files.iter())
                .chain(css_files.iter())
                .chain(java_files.iter())
                .chain(go_files.iter())
                .chain(rust_files.iter())
            {
                let rel = rel_path(fp, &self.root);
                for (idx, line) in self.cache.shared_lines(fp).iter().enumerate() {
                    if !css_selector_locs.contains(&(rel.clone(), idx + 1)) && text_matches(line) {
                        text_total += 1;
                        if limit == 0 || text.len() < limit {
                            text.push(json!({"file": rel, "line": idx + 1, "text": line.trim().chars().take(140).collect::<String>()}));
                        }
                    }
                }
            }
            if text_total > text.len() {
                res["truncated"]["text"] = json!(text_total - text.len());
            }
            res["text"] = json!(text);
        } else {
            res["text"] = json!([]);
        }
        // Remove python.strings lines already explained by another section
        if res["python"]
            .get("strings")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty())
        {
            let mut other_locs = HashSet::new();
            if let Some(obj) = res.as_object() {
                for (k, v) in obj {
                    if k != "python" {
                        collect_locs(v, &mut other_locs);
                    }
                }
            }
            if let Some(py_obj) = res["python"].as_object() {
                for (k, v) in py_obj {
                    if k != "strings" {
                        collect_locs(v, &mut other_locs);
                    }
                }
            }
            if let Some(strs) = res["python"]["strings"].as_array_mut() {
                strs.retain(|x| {
                    let file = x.get("file").and_then(|v| v.as_str()).unwrap_or("");
                    let line = x.get("line").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    !other_locs.contains(&(file.to_string(), line))
                });
            }
        }
        static DOTTED_TAIL_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
            Regex::new(r"^[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*\.([A-Za-z_]\w*)$").unwrap()
        });
        let dotted = &*DOTTED_TAIL_RE;
        const NON_LANG_FILE_EXTS: &[&str] = &["md", "json", "txt", "toml", "db"];
        if let Some(caps) = dotted.captures(query) {
            let tail = caps[1].to_string();
            let tail_lower = tail.to_lowercase();
            let is_known_ext = LanguageId::from_path(&format!("x.{tail_lower}")).is_some()
                || NON_LANG_FILE_EXTS.contains(&tail_lower.as_str());
            let structured = has_find_structured(&res);
            if tail.len() >= MIN_QUERY_LEN && !structured && !is_known_ext {
                let mut sub = self.find_inner(
                    SymbolQuery {
                        query: &tail,
                        limit,
                        exact,
                        case_sensitive,
                    },
                    kinds,
                    Some(&discovered),
                    Some(facts),
                );
                sub["query"] = json!(query);
                let prefix = query.rsplit_once('.').map(|(a, _)| a).unwrap_or(query);
                sub["note"] = json!(format!(
                    "no symbol named '{query}': showing '{tail}' (filter by '{prefix}' yourself)"
                ));
                return sub;
            }
        }
        res["unclassified"] = json!([]);
        if need_text_layers
            && res
                .get("text")
                .and_then(|v| v.as_array())
                .is_none_or(|a| a.is_empty())
        {
            covered.extend(css_selector_locs);
            collect_locs(&res, &mut covered);
            let mut unc = Vec::new();
            let mut unc_total = 0usize;
            for fp in py_files
                .iter()
                .chain(web_files.iter())
                .chain(css_files.iter())
                .chain(java_files.iter())
                .chain(go_files.iter())
                .chain(rust_files.iter())
            {
                let rel = rel_path(fp, &self.root);
                for (idx, line) in self.cache.read_lines(fp).into_iter().enumerate() {
                    if covered.contains(&(rel.clone(), idx + 1)) {
                        continue;
                    }
                    if text_matches(&line) {
                        unc_total += 1;
                        if limit == 0 || unc.len() < sub_lim {
                            unc.push(json!({"file": rel, "line": idx + 1, "text": line.trim().chars().take(140).collect::<String>()}));
                        }
                    }
                }
            }
            if unc_total > 0 {
                res["unclassified"] = json!(unc);
                res["unclassified_total"] = json!(unc_total);
            }
        }
        res
    }
}

fn has_find_structured(res: &Value) -> bool {
    let any_top = [
        "py_path_refs",
        "settings_uses",
        "settings_decl",
        "settings_web",
        "routes",
        "maven",
        "webclient",
        "fetches",
        "onclicks",
        "dom_ids",
        "css_selectors",
        "env",
        "includes",
    ]
    .iter()
    .any(|k| match res.get(*k) {
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        _ => false,
    });
    if any_top {
        return true;
    }
    js_res_has(&res["js"])
        || js_res_has(&res["python"])
        || js_res_has(&res["java"])
        || js_res_has(&res["go"])
        || js_res_has(&res["rust"])
        || js_res_has(&res["robot"])
}

fn collect_locs(obj: &Value, out: &mut HashSet<(String, usize)>) {
    match obj {
        Value::Object(map) => {
            if let (Some(file), Some(line)) = (
                map.get("file").and_then(|v| v.as_str()),
                map.get("line").and_then(|v| v.as_u64()),
            ) {
                out.insert((file.to_string(), line as usize));
            }
            for v in map.values() {
                collect_locs(v, out);
            }
        }
        Value::Array(items) => {
            for v in items {
                collect_locs(v, out);
            }
        }
        _ => {}
    }
}

fn js_res_has(v: &Value) -> bool {
    v.as_object().is_some_and(|o| {
        o.iter()
            .any(|(k, val)| k != "truncated" && val.as_array().is_some_and(|a| !a.is_empty()))
    })
}
