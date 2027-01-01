use super::*;

impl CodeMapEngine {
    fn collect_sql_snippets(
        &mut self,
        discovered: &DiscoveredFiles,
        changed_only: Option<&HashSet<String>>,
    ) -> Vec<SqlSnippet> {
        let mut snippets: Vec<SqlSnippet> = Vec::new();
        for &lang in LanguageId::ALL {
            if !lang.supports_sql() {
                continue;
            }
            let candidates = lang.sql_files(discovered);
            let mut files = Vec::new();
            for fp in candidates {
                if let Some(changed_set) = changed_only {
                    let rel = rel_path(&fp, &self.root);
                    if !changed_set.contains(&rel) || !Path::new(&fp).is_file() {
                        continue;
                    }
                }
                if lang.requires_sql_signal() && !has_sql_signal(self.cache.text_ref(&fp)) {
                    continue;
                }
                files.push(fp);
            }
            lang.prepare_sql_files(&files, &mut self.cache);
            for fp in &files {
                let rel = rel_path(fp, &self.root);
                snippets.extend(lang.extract_sql_from_file(fp, &rel, &mut self.cache));
            }
        }
        snippets
    }

    pub fn extract_sql(
        &mut self,
        filter: Option<&str>,
        limit: usize,
        case_sensitive: bool,
    ) -> Value {
        let _p = crate::profile::scope("engine.extract_sql");
        self.cache.clear();
        let discovered = self.discover();
        if let Some(err) = Self::refuse_discovered(&discovered) {
            return err;
        }
        let mut snippets = self.collect_sql_snippets(&discovered, None);

        let needle = filter.filter(|f| !f.is_empty()).map(|f| {
            if case_sensitive {
                f.to_string()
            } else {
                f.to_lowercase()
            }
        });
        if let Some(ref q) = needle {
            snippets.retain(|s| {
                let matches = |field: &str| {
                    if case_sensitive {
                        field.contains(q.as_str())
                    } else {
                        field.to_lowercase().contains(q.as_str())
                    }
                };
                matches(&s.sql) || matches(&s.file) || matches(&s.kind) || matches(&s.lang)
            });
        }

        snippets.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then(a.line.cmp(&b.line))
                .then(a.end_line.cmp(&b.end_line))
        });

        let total = snippets.len();
        let dynamic_sql = snippets.iter().filter(|s| s.dynamic).count();
        let mut by_lang: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        let mut by_kind: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for s in &snippets {
            *by_lang.entry(s.lang.clone()).or_insert(0) += 1;
            *by_kind.entry(s.kind.clone()).or_insert(0) += 1;
        }

        let truncated = if limit > 0 && snippets.len() > limit {
            let extra = snippets.len() - limit;
            snippets.truncate(limit);
            extra
        } else {
            0
        };

        let mut out = json!({
            "total": total,
            "by_lang": by_lang,
            "by_kind": by_kind,
            "items": snippets.iter().map(SqlSnippet::to_value).collect::<Vec<_>>(),
        });
        if let Some(f) = filter.filter(|f| !f.is_empty()) {
            out["filter"] = json!(f);
        }
        if truncated > 0 {
            out["truncated"] = json!(truncated);
        }
        let scan_cov = build_scan_coverage(
            discovered.all_files.len(),
            discovered.skipped_oversized.len(),
            self.cache.diagnostics.len(),
            0,
            0,
            0,
            dynamic_sql,
            "",
        );
        if scan_cov["status"] != "complete" {
            out["scan_coverage"] = scan_cov;
        }
        out
    }

    pub fn check(&mut self, min_confidence: &str, hotspots: bool) -> Value {
        self.check_with_scan_count(min_confidence, hotspots).0
    }

    pub(crate) fn check_with_scan_count(
        &mut self,
        min_confidence: &str,
        hotspots: bool,
    ) -> (Value, usize) {
        self.check_impl(min_confidence, hotspots, None)
    }

    pub(crate) fn check_impl(
        &mut self,
        min_confidence: &str,
        hotspots: bool,
        scope: Option<&DiffScope>,
    ) -> (Value, usize) {
        let _p = crate::profile::scope("engine.check");
        self.cache.clear();
        let nested = find_nested_git_repos(&self.root);
        if !nested.is_empty() {
            return (
                json!({
                    "coverage": {"route_paths": 0, "checked_requests": 0, "matched_paths": 0, "unresolved_origins": 0},
                    "unresolved_routes": [], "duplicate_routes": [], "unmapped_fetches": [], "method_mismatches": [],
                    "cross_port_fetches": [], "unresolved_api_origins": [], "unresolved_api_wrappers": [],
                    "proxied_fetches": [], "external_api_requests": [], "missing_onclick_handlers": {},
                    "missing_dom_ids": {}, "unused_window_handlers": {}, "unknown_setting_reads": [],
                    "unused_settings": [], "unused_env_example": [], "undeclared_env_reads": [],
                    "suspected_setting_typos": {}, "duplicate_helpers": {}, "nested_git_repos": nested,
                    "skipped": "nested_git_repos", "diagnostics": [],
                    "scan_coverage": build_scan_coverage(0, 0, 0, 0, 0, 0, 0, "nested_git_repos")
                }),
                0,
            );
        }
        let discovered = self.discover();
        if let Some(err) = Self::refuse_discovered(&discovered) {
            return (err, 0);
        }
        let files_scanned = discovered.all_files.len();
        let facts = self.collect_facts(&discovered, FactMode::Check, None);
        let wiring = {
            let _p = crate::profile::scope("check.wiring");
            check_wiring(&facts, &self.config, min_confidence)
        };
        let cfg_env = {
            let _p = crate::profile::scope("check.config_env");
            check_config_and_env(&facts, &discovered, &mut self.cache, &self.config)
        };
        let unresolved_routes = wiring
            .get("unresolved_routes")
            .and_then(|v| v.as_array())
            .map_or(0, Vec::len);
        let unresolved_origins = wiring
            .get("unresolved_api_origins")
            .and_then(|v| v.as_array())
            .map_or(0, Vec::len);
        let unresolved_wrappers = wiring
            .get("unresolved_api_wrappers")
            .and_then(|v| v.as_array())
            .map_or(0, Vec::len);
        let mut out = wiring;
        if let (Some(dst), Some(src)) = (out.as_object_mut(), cfg_env.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
            dst.insert("nested_git_repos".into(), json!(nested));
            dst.insert(
                "diagnostics".into(),
                json!(
                    facts
                        .diagnostics
                        .iter()
                        .map(|d| d.to_value())
                        .collect::<Vec<_>>()
                ),
            );
        }
        if hotspots {
            let counts = git_change_counts(&self.root, 90);
            let mut items: Vec<_> = counts.into_iter().collect();
            items.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            items.truncate(20);
            out["hotspots"] = json!(
                items
                    .into_iter()
                    .map(|(file, commits)| json!({"file": file, "commits": commits}))
                    .collect::<Vec<_>>()
            );
        }
        let scan_cov = build_scan_coverage(
            files_scanned,
            discovered.skipped_oversized.len(),
            facts.diagnostics.len(),
            unresolved_routes,
            unresolved_origins,
            unresolved_wrappers,
            0,
            "",
        );
        if scan_cov["status"] != "complete" {
            out["scan_coverage"] = scan_cov;
        }
        if let Some(scope) = scope {
            let _p = crate::profile::scope("check.scope");
            scope_check(self, scope, &discovered, &facts, &mut out);
        }
        (out, files_scanned)
    }

    pub fn diff(&mut self, git_ref: &str, min_confidence: &str, limit: usize) -> Value {
        let _p = crate::profile::scope("engine.diff");
        let (target_ref, changed_files) = {
            let _p = crate::profile::scope("diff.git_diff");
            match git_diff_files(&self.root, git_ref) {
                GitDiffOutcome::Ok { git_ref, files } => (git_ref, files),
                GitDiffOutcome::Err {
                    git_ref,
                    error,
                    reason,
                } => {
                    return json!({
                        "ref": git_ref,
                        "error": error,
                        "scan_coverage": build_scan_coverage(0, 0, 0, 0, 0, 0, 0, &reason),
                    });
                }
            }
        };

        let mut changed_set: HashSet<String> = HashSet::new();
        for entry in &changed_files {
            changed_set.insert(entry.file.clone());
            if let Some(old) = &entry.old_file {
                changed_set.insert(old.clone());
            }
        }

        self.cache.clear();
        let discovered = self.discover();
        if let Some(err) = Self::refuse_discovered(&discovered) {
            return err;
        }
        let facts = self.collect_facts(&discovered, FactMode::Diff, None);
        let wiring = {
            let _p = crate::profile::scope("diff.wiring");
            check_wiring(&facts, &self.config, min_confidence)
        };
        let graph = {
            let _p = crate::profile::scope("diff.call_graph");
            build_call_graph(&facts, &discovered, &self.root, &mut self.cache)
        };

        // 1. Routes defined in changed files
        let mut routes_in_changed_defs: Vec<&RouteDef> = facts
            .routes
            .iter()
            .filter(|r| changed_set.contains(&r.file))
            .collect();
        routes_in_changed_defs.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then(a.line.cmp(&b.line))
                .then(a.method.cmp(&b.method))
                .then(a.path.cmp(&b.path))
        });

        let mut routes_in_changed = Vec::new();
        let mut changed_routes_by_key: HashMap<String, Vec<&RouteDef>> = HashMap::new();
        for r in &routes_in_changed_defs {
            let mut item = json!({
                "method": r.method,
                "path": r.path,
                "file": r.file,
                "line": r.line,
            });
            if !r.handler.is_empty() {
                item["handler"] = json!(r.handler);
            }
            routes_in_changed.push(item);
            if !r.mount_unresolved {
                let key = route_match_key(&r.path, &r.norm);
                changed_routes_by_key.entry(key).or_default().push(r);
            }
        }

        // 2. Callers impacted by changed routes
        let changed_route_key_matcher = (!changed_routes_by_key.is_empty()).then(|| {
            let keys: HashMap<String, HashSet<String>> = changed_routes_by_key
                .keys()
                .map(|k| (k.clone(), HashSet::from([k.clone()])))
                .collect();
            RouteMatcher::new(keys)
        });
        let mut impacted_callers: Vec<Value> = Vec::new();
        let mut api_dependents_by_changed_file: HashMap<String, BTreeSet<String>> = HashMap::new();
        if let Some(matcher) = &changed_route_key_matcher {
            for call in &facts.api_calls {
                if call.norm.is_empty() || call.via == "path_ref" {
                    continue;
                }
                let Some(matched_keys) = matcher.match_path(&call.norm) else {
                    continue;
                };
                if matched_keys.is_empty() {
                    continue;
                }
                let call_method = call.method.as_deref().unwrap_or("").to_ascii_uppercase();
                let mut matching_routes: Vec<&RouteDef> = Vec::new();
                for key in &matched_keys {
                    if let Some(routes) = changed_routes_by_key.get(key) {
                        for r in routes {
                            let r_methods = route_methods_set(&r.method);
                            if call_method.is_empty()
                                || r_methods.contains("ANY")
                                || r_methods.contains(&call_method)
                            {
                                matching_routes.push(r);
                            }
                        }
                    }
                }
                if matching_routes.is_empty() {
                    continue;
                }
                let in_changed = changed_set.contains(&call.file);
                let mut entry = json!({
                    "method": call.method.as_deref().unwrap_or(""),
                    "path": call.norm,
                    "raw": call.raw,
                    "file": call.file,
                    "line": call.line,
                    "in_changed_file": in_changed,
                });
                if !call.enclosing_fn.is_empty() {
                    entry["fn"] = json!(call.enclosing_fn);
                }
                impacted_callers.push(entry);
                if !in_changed {
                    for r in matching_routes {
                        api_dependents_by_changed_file
                            .entry(r.file.clone())
                            .or_default()
                            .insert(call.file.clone());
                    }
                }
            }
        }
        impacted_callers.sort_by(|a, b| {
            let a_in = a["in_changed_file"].as_bool().unwrap_or(false) as u8;
            let b_in = b["in_changed_file"].as_bool().unwrap_or(false) as u8;
            a_in.cmp(&b_in)
                .then(a["file"].as_str().cmp(&b["file"].as_str()))
                .then(a["line"].as_u64().cmp(&b["line"].as_u64()))
                .then(a["path"].as_str().cmp(&b["path"].as_str()))
        });

        // 3. API calls made inside changed files
        let mut all_routes_by_key: HashMap<String, Vec<&RouteDef>> = HashMap::new();
        let mut all_route_keys: HashMap<String, HashSet<String>> = HashMap::new();
        for r in &facts.routes {
            if !r.mount_unresolved {
                let key = route_match_key(&r.path, &r.norm);
                all_routes_by_key.entry(key.clone()).or_default().push(r);
                all_route_keys.insert(key.clone(), HashSet::from([key]));
            }
        }
        let all_route_matcher =
            (!all_route_keys.is_empty()).then(|| RouteMatcher::new(all_route_keys));

        let mut own_calls_sorted: Vec<_> = facts
            .api_calls
            .iter()
            .filter(|c| {
                changed_set.contains(&c.file)
                    && c.via != "path_ref"
                    && (!c.norm.is_empty() || !c.unresolved_arguments.is_empty())
            })
            .collect();
        own_calls_sorted.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then(a.line.cmp(&b.line))
                .then(a.norm.cmp(&b.norm))
                .then(a.wrapper.cmp(&b.wrapper))
        });

        let mut calls_in_changed: Vec<Value> = Vec::new();
        for call in own_calls_sorted {
            let mut targets = Vec::new();
            let status = if !call.unresolved_arguments.is_empty() {
                "unresolved_wrapper"
            } else if call.origin_dynamic {
                "unresolved_origin"
            } else if let Some(matcher) = &all_route_matcher {
                let mut matched_keys: Vec<String> = matcher
                    .match_path(&call.norm)
                    .unwrap_or_default()
                    .into_iter()
                    .collect();
                matched_keys.sort();
                let call_method = call.method.as_deref().unwrap_or("").to_ascii_uppercase();
                'outer: for key in matched_keys {
                    if let Some(routes) = all_routes_by_key.get(&key) {
                        for r in routes {
                            let r_methods = route_methods_set(&r.method);
                            if call_method.is_empty()
                                || r_methods.contains("ANY")
                                || r_methods.contains(&call_method)
                            {
                                let mut t_entry = json!({
                                    "method": r.method,
                                    "path": r.path,
                                    "file": r.file,
                                    "line": r.line,
                                });
                                if !r.handler.is_empty() {
                                    t_entry["handler"] = json!(r.handler);
                                }
                                targets.push(t_entry);
                                if targets.len() >= 5 {
                                    break 'outer;
                                }
                            }
                        }
                    }
                }
                if targets.is_empty() {
                    "unmapped"
                } else {
                    "matched"
                }
            } else {
                "unmapped"
            };
            let mut call_entry = json!({
                "method": call.method.as_deref().unwrap_or(""),
                "path": call.norm,
                "raw": call.raw,
                "file": call.file,
                "line": call.line,
                "status": status,
                "targets": targets,
            });
            if !call.wrapper.is_empty() {
                call_entry["wrapper"] = json!(call.wrapper);
            }
            if !call.unresolved_arguments.is_empty() {
                call_entry["unresolved_arguments"] = json!(call.unresolved_arguments);
            }
            calls_in_changed.push(call_entry);
        }

        // 4. Call-graph upstream impact (depth 2) per changed file
        let mut nodes_by_file: HashMap<String, Vec<String>> = HashMap::new();
        for (nid, node) in &graph.nodes {
            if changed_set.contains(&node.file) {
                nodes_by_file
                    .entry(node.file.clone())
                    .or_default()
                    .push(nid.clone());
            }
        }
        let mut sorted_changed_rels: Vec<String> = changed_set.iter().cloned().collect();
        sorted_changed_rels.sort();
        let mut call_graph_impact: Vec<(usize, String, Value)> = Vec::new();
        for rel in sorted_changed_rels {
            let mut ext_deps: BTreeSet<String> = api_dependents_by_changed_file
                .remove(&rel)
                .unwrap_or_default();
            let mut callers: Vec<(usize, String, usize, String, Value)> = Vec::new();
            let mut seen_callers: HashSet<(String, String, usize, String, usize)> = HashSet::new();
            let seed_ids = nodes_by_file.get(&rel).cloned().unwrap_or_default();
            let mut visited: HashSet<String> = seed_ids.iter().cloned().collect();
            let mut queue: VecDeque<(String, usize)> =
                seed_ids.into_iter().map(|id| (id, 0)).collect();
            while let Some((cur_id, depth)) = queue.pop_front() {
                if depth >= 2 {
                    continue;
                }
                let target_label = graph
                    .nodes
                    .get(&cur_id)
                    .map(|n| n.label.clone())
                    .unwrap_or_else(|| cur_id.clone());
                if let Some(edges) = graph.incoming.get(&cur_id) {
                    for edge in edges {
                        let Some(src_node) = graph.nodes.get(&edge.source) else {
                            continue;
                        };
                        let next_depth = depth + 1;
                        if !src_node.file.is_empty() && !changed_set.contains(&src_node.file) {
                            ext_deps.insert(src_node.file.clone());
                            let line = if edge.line > 0 {
                                edge.line
                            } else {
                                src_node.line
                            };
                            let sig = (
                                src_node.label.clone(),
                                src_node.file.clone(),
                                line,
                                edge.kind.clone(),
                                next_depth,
                            );
                            if seen_callers.insert(sig) {
                                callers.push((
                                    next_depth,
                                    src_node.file.clone(),
                                    line,
                                    src_node.label.clone(),
                                    json!({
                                        "caller": src_node.label,
                                        "file": src_node.file,
                                        "line": line,
                                        "edge": edge.kind,
                                        "target": target_label,
                                        "depth": next_depth,
                                    }),
                                ));
                            }
                        }
                        if visited.insert(edge.source.clone()) {
                            queue.push_back((edge.source.clone(), next_depth));
                        }
                    }
                }
            }
            if !ext_deps.is_empty() || !callers.is_empty() {
                callers.sort_by(|a, b| {
                    a.0.cmp(&b.0)
                        .then(a.1.cmp(&b.1))
                        .then(a.2.cmp(&b.2))
                        .then(a.3.cmp(&b.3))
                });
                let ext_list: Vec<String> = ext_deps.into_iter().collect();
                let ext_len = ext_list.len();
                let caller_vals: Vec<Value> = callers.into_iter().map(|c| c.4).collect();
                call_graph_impact.push((
                    ext_len,
                    rel.clone(),
                    json!({
                        "file": rel,
                        "external_dependents": ext_list,
                        "hub": ext_len >= 3,
                        "callers": caller_vals,
                    }),
                ));
            }
        }
        call_graph_impact.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let call_graph_vals: Vec<Value> = call_graph_impact.into_iter().map(|x| x.2).collect();

        // 5. SQL snippets in changed files that still exist on disk
        let mut sql_items: Vec<SqlSnippet> = {
            let _p = crate::profile::scope("diff.sql");
            self.collect_sql_snippets(&discovered, Some(&changed_set))
        };
        sql_items.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then(a.line.cmp(&b.line))
                .then(a.end_line.cmp(&b.end_line))
        });
        let dynamic_sql_count = sql_items.iter().filter(|s| s.dynamic).count();

        // 6. Scoped wiring errors
        let mut wiring_errors = Map::new();
        let mut error_count = 0usize;
        if let Some(arr) = wiring
            .get("unmapped_fetches")
            .and_then(|v| v.as_array())
            .filter(|a| !a.is_empty())
        {
            wiring_errors.insert("unmapped_fetches".into(), json!(arr));
            error_count += arr.len();
        }
        if let Some(arr) = wiring
            .get("method_mismatches")
            .and_then(|v| v.as_array())
            .filter(|a| !a.is_empty())
        {
            wiring_errors.insert("method_mismatches".into(), json!(arr));
            error_count += arr.len();
        }
        if let Some(arr) = wiring.get("cross_port_fetches").and_then(|v| v.as_array()) {
            let filtered: Vec<Value> = arr
                .iter()
                .filter(|f| {
                    f.get("file")
                        .and_then(|v| v.as_str())
                        .is_some_and(|p| changed_set.contains(p))
                })
                .cloned()
                .collect();
            if !filtered.is_empty() {
                error_count += filtered.len();
                wiring_errors.insert("cross_port_fetches".into(), json!(filtered));
            }
        }
        for key in ["missing_onclick_handlers", "missing_dom_ids"] {
            if let Some(obj) = wiring.get(key).and_then(|v| v.as_object()) {
                let filtered: Map<String, Value> = obj
                    .iter()
                    .filter(|(_, locs)| {
                        locs.as_array().is_some_and(|arr| {
                            arr.iter().any(|loc| {
                                loc.get("file")
                                    .and_then(|v| v.as_str())
                                    .is_some_and(|p| changed_set.contains(p))
                            })
                        })
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if !filtered.is_empty() {
                    error_count += filtered.len();
                    wiring_errors.insert(key.into(), Value::Object(filtered));
                }
            }
        }

        // 7. Apply limits
        let mut truncated = Map::new();
        if limit > 0 {
            if impacted_callers.len() > limit {
                truncated.insert(
                    "impacted_callers".into(),
                    json!(impacted_callers.len() - limit),
                );
                impacted_callers.truncate(limit);
            }
            if calls_in_changed.len() > limit {
                truncated.insert(
                    "calls_in_changed".into(),
                    json!(calls_in_changed.len() - limit),
                );
                calls_in_changed.truncate(limit);
            }
            if sql_items.len() > limit {
                truncated.insert("sql_in_changed".into(), json!(sql_items.len() - limit));
                sql_items.truncate(limit);
            }
        }

        let unresolved_routes = wiring
            .get("unresolved_routes")
            .and_then(|v| v.as_array())
            .map_or(0, Vec::len);
        let unresolved_origins = wiring
            .get("unresolved_api_origins")
            .and_then(|v| v.as_array())
            .map_or(0, Vec::len);
        let unresolved_wrappers = wiring
            .get("unresolved_api_wrappers")
            .and_then(|v| v.as_array())
            .map_or(0, Vec::len);
        let scan_cov = build_scan_coverage(
            discovered.all_files.len(),
            discovered.skipped_oversized.len(),
            facts.diagnostics.len(),
            unresolved_routes,
            unresolved_origins,
            unresolved_wrappers,
            dynamic_sql_count,
            "",
        );

        let changed_vals: Vec<Value> = changed_files
            .into_iter()
            .map(|e| {
                let mut obj = json!({"file": e.file, "status": e.status});
                if let Some(old) = e.old_file {
                    obj["old_file"] = json!(old);
                }
                obj
            })
            .collect();

        let mut result = json!({
            "ref": target_ref,
            "changed_files": changed_vals,
            "routes_in_changed": routes_in_changed,
            "impacted_callers": impacted_callers,
            "calls_in_changed": calls_in_changed,
            "call_graph_impact": call_graph_vals,
            "sql_in_changed": sql_items.iter().map(SqlSnippet::to_value).collect::<Vec<_>>(),
            "wiring_errors": wiring_errors,
            "wiring_error_count": error_count,
            "scan_coverage": scan_cov,
        });
        if !truncated.is_empty() {
            result["truncated"] = Value::Object(truncated);
        }
        result
    }

    pub fn pr_summary(&mut self, git_ref: &str, min_confidence: &str, limit: usize) -> Value {
        let mut result = self.diff(git_ref, min_confidence, limit);
        if result.get("error").is_some() {
            return result;
        }
        const MUTATING: &[&str] = &["POST", "PUT", "PATCH", "DELETE"];
        const AUTH_HINTS: &[&str] = &[
            "auth",
            "login_required",
            "permission",
            "jwt",
            "depends(",
            "preauthorize",
            "secured",
            "rolesallowed",
            "middleware",
            "bearer",
            "verify_token",
            "current_user",
            "require_auth",
            "authenticate",
            "guard",
            "csrf",
        ];
        let mut warnings = Vec::new();
        if let Some(routes) = result.get("routes_in_changed").and_then(Value::as_array) {
            for r in routes {
                let method = r.get("method").and_then(Value::as_str).unwrap_or("");
                let is_mutating = method
                    .split(',')
                    .any(|m| MUTATING.contains(&m.trim().to_ascii_uppercase().as_str()));
                if !is_mutating {
                    continue;
                }
                let file = r.get("file").and_then(Value::as_str).unwrap_or("");
                let line = r.get("line").and_then(Value::as_u64).unwrap_or(0) as usize;
                let path = r.get("path").and_then(Value::as_str).unwrap_or("");
                let handler = r.get("handler").and_then(Value::as_str).unwrap_or("");
                let abs = self.root.join(file);
                if !abs.is_file() {
                    continue;
                }
                let lines = self.cache.read_lines(&abs.to_string_lossy());
                let top_end = lines.len().min(40);
                let win_end = line.saturating_add(15).min(lines.len());
                let win_start = line.saturating_sub(16).min(win_end);
                let has_auth_hint = lines[..top_end]
                    .iter()
                    .chain(lines[win_start..win_end].iter())
                    .any(|l| {
                        let lower = l.to_ascii_lowercase();
                        AUTH_HINTS.iter().any(|h| lower.contains(h))
                    });
                if !has_auth_hint {
                    let mut entry = json!({
                        "method": method,
                        "path": path,
                        "file": file,
                        "line": line,
                        "reason": "mutating route without detected auth/middleware hint",
                    });
                    if !handler.is_empty() {
                        entry["handler"] = json!(handler);
                    }
                    warnings.push(entry);
                }
            }
        }
        if !warnings.is_empty() {
            result["unprotected_route_warnings"] = json!(warnings);
        }
        result
    }

    pub fn doctor(&mut self) -> Value {
        self.cache.clear();
        let discovered = self.discover();
        if let Some(err) = Self::refuse_discovered(&discovered) {
            return err;
        }
        let mut detected = Vec::new();
        for adapter in crate::frameworks::ALL_ADAPTERS {
            if adapter.detect_with_config(&discovered, &self.root, &mut self.cache, &self.config) {
                detected.push(adapter.id());
            }
        }
        let (version_hints, version_diags) =
            check_manifest_versions(&discovered, &self.root, &mut self.cache);
        let mut diagnostics: Vec<Value> = self
            .cache
            .diagnostics
            .iter()
            .map(|d| {
                let mut rel_diag = d.clone();
                if !rel_diag.file.is_empty() && Path::new(&rel_diag.file).is_absolute() {
                    rel_diag.file = rel_path(&rel_diag.file, &self.root);
                }
                rel_diag.to_value()
            })
            .collect();
        for d in version_diags {
            diagnostics.push(d.to_value());
        }
        let diagnostics_count = diagnostics.len();
        json!({
            "version": VERSION,
            "runtime": "rust",
            "root": self.root.to_string_lossy(),
            "config": {
                "source": self.config.source.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| "defaults".into()),
                "output_limit": self.config.output_limit,
                "max_file_bytes": self.config.max_file_bytes,
            },
            "files": {
                "total": discovered.all_files.len(),
                "python": discovered.py_files.len(),
                "py_tests": discovered.py_test_files.len(),
                "js": discovered.js_files.len(),
                "ts": discovered.ts_files.len(),
                "ts_tests": discovered.ts_test_files.len(),
                "go": discovered.go_files.len(),
                "rust": discovered.rust_files.len(),
                "robot": discovered.robot_files.len(),
                "java_kotlin": discovered.java_files.len(),
                "html": discovered.html_files.len(),
                "jsp": discovered.jsp_files.len(),
                "spring_config": discovered.spring_config_files.len(),
                "env": discovered.env_files.len(),
                "shell": discovered.shell_files.len(),
                "docs": discovered.doc_files.len(),
            },
            "skipped_oversized": discovered.skipped_oversized,
            "detected_frameworks": detected,
            "plugins": {"framework_adapters": [], "contract_checkers": []},
            "parse_cache": {
                "enabled": self.cache.parse_cache_path().is_some(),
                "path": self.cache.parse_cache_path().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
                "entries": self.cache.parse_cache_path().filter(|p| p.is_dir()).map(|p| {
                    std::fs::read_dir(p)
                        .ok()
                        .into_iter()
                        .flatten()
                        .flatten()
                        .filter(|e| {
                            let name = e.file_name().to_string_lossy().to_string();
                            (name.starts_with("js-") || name.starts_with("py-") || name.starts_with("rust-") || name.starts_with("oxc-")) && name.ends_with(".json")
                        })
                        .count()
                }).unwrap_or(0)
            },
            "version_hints": version_hints,
            "diagnostics": diagnostics,
            "scan_coverage": build_scan_coverage(
                discovered.all_files.len(),
                discovered.skipped_oversized.len(),
                diagnostics_count,
                0,
                0,
                0,
                0,
                "",
            ),
        })
    }

    pub fn check_docs(&mut self, doc_files: Option<&[String]>) -> Value {
        self.cache.clear();
        let discovered = self.discover();
        if let Some(err) = Self::refuse_discovered(&discovered) {
            return err;
        }
        let facts = self.collect_facts(&discovered, FactMode::Docs, None);
        run_check_docs(
            &self.root,
            &mut self.cache,
            &discovered,
            &facts,
            &self.config,
            doc_files,
        )
    }

    pub fn trace(&mut self, start: &str, to: &str, max_depth: usize) -> Value {
        self.trace_with_direction(start, to, max_depth, "downstream")
    }

    pub(crate) fn trace_with_direction(
        &mut self,
        start: &str,
        to: &str,
        max_depth: usize,
        direction: &str,
    ) -> Value {
        let _p = crate::profile::scope("engine.trace");
        self.cache.clear();
        let discovered = self.discover();
        if let Some(err) = Self::refuse_discovered(&discovered) {
            return err;
        }
        let facts = self.collect_facts(&discovered, FactMode::Trace, None);
        let graph = {
            let _p = crate::profile::scope("trace.call_graph");
            build_call_graph(&facts, &discovered, &self.root, &mut self.cache)
        };
        let starts = graph.resolve(start);
        let scan_cov = build_scan_coverage(
            discovered.all_files.len(),
            discovered.skipped_oversized.len(),
            facts.diagnostics.len(),
            facts.unresolved_routes.len(),
            0,
            0,
            0,
            "",
        );
        if starts.is_empty() {
            let mut out = json!({"start": start, "error": format!("target not found in call graph: {start}")});
            if !to.is_empty() {
                out["to"] = json!(to);
            }
            if scan_cov["status"] != "complete" {
                out["scan_coverage"] = scan_cov;
            }
            return out;
        }
        if !to.is_empty() {
            let ends = graph.resolve(to);
            if ends.is_empty() {
                let mut err_out = json!({"start": start, "to": to, "error": format!("target not found in call graph: {to}")});
                if scan_cov["status"] != "complete" {
                    err_out["scan_coverage"] = scan_cov;
                }
                return err_out;
            }
            let mut best: Option<Vec<Value>> = None;
            for s in &starts {
                for e in &ends {
                    if let Some(cand) = shortest_path(&graph, s, e, max_depth.max(1))
                        && best.as_ref().is_none_or(|b| cand.len() < b.len())
                    {
                        best = Some(cand);
                    }
                }
            }
            let mut path_out = json!({"start": start, "to": to, "found": best.is_some(), "path": best.unwrap_or_default()});
            if scan_cov["status"] != "complete" {
                path_out["scan_coverage"] = scan_cov;
            }
            return path_out;
        }
        let mut result = json!({
            "start": start,
            "direction": direction,
            "max_depth": max_depth,
            "chains": starts.iter().map(|id| walk_chain_in_direction(&graph, id, max_depth, direction == "upstream")).collect::<Vec<_>>(),
        });
        if direction == "both" {
            result["upstream_chains"] = json!(
                starts
                    .iter()
                    .map(|id| walk_chain_in_direction(&graph, id, max_depth, true))
                    .collect::<Vec<_>>()
            );
        }
        if scan_cov["status"] != "complete" {
            result["scan_coverage"] = scan_cov;
        }
        result
    }
}
