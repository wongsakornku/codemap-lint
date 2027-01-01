use super::*;

impl CodeMapEngine {
    pub fn outline(&mut self, filepath: &str) -> Value {
        self.outline_with_detail(filepath, "structure", DEFAULT_OUTPUT_LIMIT)
    }

    pub fn outline_with_detail(&mut self, filepath: &str, detail: &str, limit: usize) -> Value {
        self.outline_views(filepath, &[(detail, false)], limit, None)
            .pop()
            .unwrap()
    }

    pub(crate) fn outline_views(
        &mut self,
        filepath: &str,
        views: &[(&str, bool)],
        limit: usize,
        scope: Option<&DiffScope>,
    ) -> Vec<Value> {
        let _p = crate::profile::scope("engine.outline");
        let hook_patterns = views
            .iter()
            .any(|&(_, compact)| compact)
            .then(OnceCell::new);
        if let Some(scope) = scope {
            return self.outline_changes(filepath, scope, views, limit, hook_patterns.as_ref());
        }
        self.outline_impl(filepath, views, limit, hook_patterns.as_ref())
    }

    fn outline_changes(
        &mut self,
        filepath: &str,
        scope: &DiffScope,
        views: &[(&str, bool)],
        limit: usize,
        hook_patterns: Option<&OnceCell<ApiRequestPatterns>>,
    ) -> Vec<Value> {
        let target = self.root.join(filepath);
        let target = target.canonicalize().unwrap_or_else(|_| {
            let mut normalized = PathBuf::new();
            for part in target.components() {
                if part == Component::ParentDir {
                    normalized.pop();
                } else if part != Component::CurDir {
                    normalized.push(part);
                }
            }
            normalized
        });
        if !target.starts_with(&self.root) {
            return vec![
                json!({"file": target, "error": "outside project root", "items": []});
                views.len()
            ];
        }
        let scope = scope.narrow(&self.root, &target);
        let changed: BTreeSet<_> = scope
            .entries
            .iter()
            .map(|entry| entry.file.as_str())
            .collect();
        if changed.is_empty() && !target.exists() {
            return vec![
                json!({"file": rel_path(&target.to_string_lossy(), &self.root), "error": "not found", "items": []});
                views.len()
            ];
        }
        self.cache.clear();
        let mut discovered = None;
        let mut web_hooks = HashMap::new();
        let mut project_routes = HashMap::new();
        let mut related = BTreeSet::new();
        if !changed.is_empty() {
            let files = self.discover();
            if let Some(mut err) = Self::refuse_discovered(&files) {
                err["file"] = json!(filepath);
                err["items"] = json!([]);
                return vec![err; views.len()];
            }
            let facts = self.collect_facts(&files, FactMode::Check, None);
            project_routes = outline_routes_by_file(&facts.routes);
            if hook_patterns.is_some() {
                web_hooks = outline_web_hook_rows(&facts);
            }
            related = outline_counterparts(self, &scope, &files, &facts);
            discovered = Some(files);
        }
        let shown = if limit == 0 {
            related.len()
        } else {
            related.len().min(limit)
        };
        let mut outlined = vec![Vec::new(); views.len()];
        for file in changed
            .iter()
            .copied()
            .chain(related.iter().take(shown).map(String::as_str))
        {
            let path = self.root.join(file);
            let extensions = [
                JS_TS_EXTS,
                HTML_EXTS,
                JSP_EXTS,
                JVM_EXTS,
                ROBOT_EXTS,
                &[".py", ".go", ".rs", ".sql", ".css", ".vue"],
            ];
            let entries = if !path.is_symlink()
                && path.is_file()
                && crate::discovery::canonical_within_root(&path, &self.root).is_some()
                && (extensions.into_iter().any(|exts| has_ext(file, exts))
                    || project_routes.contains_key(file))
                && !is_robot_artifact(&path)
                && path.metadata().is_ok_and(|meta| {
                    let max_bytes = if self.config.max_file_bytes == 0 {
                        crate::constants::DEFAULT_MAX_FILE_BYTES
                    } else {
                        self.config.max_file_bytes
                    };
                    meta.len() <= max_bytes
                })
            {
                let routes = project_routes.get(file).map_or(&[][..], Vec::as_slice);
                self.outline_file(
                    &path,
                    views,
                    discovered.as_ref(),
                    hook_patterns,
                    &web_hooks,
                    routes,
                    None,
                )
            } else {
                let mut entry = json!({"file": file, "items": [], "total_lines": 0});
                if !path.exists() {
                    entry["deleted"] = json!(true);
                }
                vec![entry; views.len()]
            };
            for (files, entry) in outlined.iter_mut().zip(entries) {
                files.push(entry);
            }
        }
        let directory = if target == self.root {
            ".".into()
        } else {
            rel_path(&target.to_string_lossy(), &self.root)
        };
        views
            .iter()
            .zip(outlined)
            .map(|(&(detail, _), files)| {
                let mut result = json!({
                    "directory": directory, "detail": detail, "files_scanned": files.len(),
                    "total_files": changed.len() + related.len(), "files": files,
                });
                if related.len() > shown {
                    result["truncated"] = json!(related.len() - shown);
                }
                result
            })
            .collect()
    }

    fn outline_impl(
        &mut self,
        filepath: &str,
        views: &[(&str, bool)],
        limit: usize,
        hook_patterns: Option<&OnceCell<ApiRequestPatterns>>,
    ) -> Vec<Value> {
        self.cache.clear();
        let abs = if Path::new(filepath).is_absolute() {
            PathBuf::from(filepath)
        } else {
            self.root.join(filepath)
        };
        if abs.is_file() {
            if is_robot_artifact(&abs) {
                return vec![
                    json!({
                        "file": rel_path(&abs.to_string_lossy(), &self.root),
                        "total_lines": 0,
                        "items": [],
                        "skipped": "generated_robot_output",
                    });
                    views.len()
                ];
            }
            let paths = [abs.to_string_lossy().into_owned()];
            let web_hooks = if hook_patterns.is_some() {
                self.outline_web_hooks(&paths)
            } else {
                HashMap::new()
            };
            let project_routes = self.outline_project_routes(&paths, None);
            let rel = rel_path(&paths[0], &self.root);
            let routes = project_routes.get(&rel).map_or(&[][..], Vec::as_slice);
            return self.outline_file(&abs, views, None, hook_patterns, &web_hooks, routes, None);
        }
        if abs.is_dir() {
            let abs_dir = abs.canonicalize().unwrap_or(abs);
            let discovered = self.discover();
            if let Some(mut err) = Self::refuse_discovered(&discovered) {
                err["file"] = json!(filepath);
                err["items"] = json!([]);
                return vec![err; views.len()];
            }
            let mut seen = HashSet::new();
            let mut candidates = Vec::new();
            let app_iter = discovered
                .py_files
                .iter()
                .chain(discovered.js_non_vendor_files.iter())
                .chain(discovered.ts_files.iter())
                .chain(discovered.go_files.iter())
                .chain(discovered.rust_files.iter())
                .chain(discovered.java_files.iter())
                .chain(discovered.html_files.iter())
                .chain(discovered.jsp_files.iter())
                .chain(discovered.robot_files.iter())
                .chain(
                    discovered
                        .other_files
                        .iter()
                        .filter(|fp| fp.ends_with(".sql")),
                );
            let configured_files = crate::frameworks::custom_rules::candidate_files(&discovered)
                .filter(|fp| {
                    self.config
                        .route_rules
                        .iter()
                        .any(|rule| rule.extensions.iter().any(|ext| fp.ends_with(ext)))
                });
            for fp in app_iter.chain(configured_files) {
                if seen.insert(fp.clone()) {
                    let p = Path::new(fp);
                    let resolved = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
                    if resolved.starts_with(&abs_dir) {
                        candidates.push(fp.clone());
                    }
                }
            }
            if candidates.is_empty() {
                for fp in discovered
                    .py_test_files
                    .iter()
                    .chain(discovered.ts_test_files.iter())
                    .chain(discovered.java_test_files.iter())
                    .chain(discovered.go_test_files.iter())
                    .chain(discovered.rust_test_files.iter())
                {
                    if seen.insert(fp.clone()) {
                        let p = Path::new(fp);
                        let resolved = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
                        if resolved.starts_with(&abs_dir) {
                            candidates.push(fp.clone());
                        }
                    }
                }
            }
            candidates.sort_by_key(|fp| rel_path(fp, &self.root));
            let web_hooks = if hook_patterns.is_some() {
                self.outline_web_hooks(&candidates)
            } else {
                HashMap::new()
            };
            let files_scanned = candidates.len();
            let project_routes = self.outline_project_routes(&candidates, Some(&discovered));
            let precomputed_ast: Option<HashMap<String, Option<Vec<OutlineItem>>>> =
                if candidates.len() > 1 {
                    let ast_files: Vec<String> = candidates
                        .iter()
                        .filter(|fp| {
                            matches!(
                                LanguageId::from_path(fp),
                                Some(LanguageId::Go | LanguageId::Rust)
                            )
                        })
                        .cloned()
                        .collect();
                    if ast_files.is_empty() {
                        None
                    } else {
                        use rayon::prelude::*;
                        self.cache.prepare_texts(&ast_files);
                        let pairs: Vec<(String, String)> = ast_files
                            .iter()
                            .map(|fp| (fp.clone(), self.cache.read_text(fp)))
                            .collect();
                        Some(
                            pairs
                                .into_par_iter()
                                .map(|(fp, text)| {
                                    let parsed = match LanguageId::from_path(&fp) {
                                        Some(LanguageId::Go) => {
                                            crate::parsers::ts_ast::outline_go_ast(&text)
                                        }
                                        Some(LanguageId::Rust) => outline_rust_ast(&text),
                                        _ => None,
                                    };
                                    (fp, parsed)
                                })
                                .collect(),
                        )
                    }
                } else {
                    None
                };
            let mut outlined = vec![Vec::new(); views.len()];
            for fp in &candidates {
                let rel = rel_path(fp, &self.root);
                let routes = project_routes.get(&rel).map_or(&[][..], Vec::as_slice);
                let entries = self.outline_file(
                    Path::new(fp),
                    views,
                    Some(&discovered),
                    hook_patterns,
                    &web_hooks,
                    routes,
                    precomputed_ast.as_ref(),
                );
                for (files, entry) in outlined.iter_mut().zip(entries) {
                    if ["items", "hooks"]
                        .iter()
                        .any(|key| entry[*key].as_array().is_some_and(|a| !a.is_empty()))
                    {
                        files.push(entry);
                    }
                }
            }
            let rel_dir = if abs_dir == self.root {
                ".".to_string()
            } else {
                rel_path(&abs_dir.to_string_lossy(), &self.root)
            };
            return views
                .iter()
                .zip(outlined)
                .map(|(&(detail, _), mut files)| {
                    let total_files = files.len();
                    if limit > 0 {
                        files.truncate(limit);
                    }
                    let shown = files.len();
                    let mut result = json!({
                        "directory": rel_dir, "detail": detail, "files_scanned": files_scanned,
                        "total_files": total_files, "files": files,
                    });
                    if shown < total_files {
                        result["truncated"] = json!(total_files - shown);
                    }
                    result
                })
                .collect();
        }
        vec![json!({"file": filepath, "error": "not found", "items": []}); views.len()]
    }

    fn outline_web_hooks(&mut self, paths: &[String]) -> HashMap<String, BTreeSet<String>> {
        let mut facts = LayerFacts::default();
        let templates: Vec<_> = paths
            .iter()
            .filter(|path| path.ends_with(".templ"))
            .cloned()
            .collect();
        if !templates.is_empty() {
            facts.merge(extract_html_facts(
                &templates,
                &self.root,
                &mut self.cache,
                &self.config,
                "find",
            ));
        }
        outline_web_hook_rows(&facts)
    }

    fn outline_project_routes(
        &mut self,
        paths: &[String],
        discovered: Option<&DiscoveredFiles>,
    ) -> HashMap<String, Vec<RouteDef>> {
        let relevant: Vec<&dyn crate::frameworks::FrameworkAdapter> =
            crate::frameworks::ALL_ADAPTERS
                .iter()
                .copied()
                .filter(|adapter| {
                    adapter.outline_relevant_with_config(paths, &mut self.cache, &self.config)
                })
                .collect();
        if relevant.is_empty() {
            return HashMap::new();
        }
        let owned;
        let files = match discovered {
            Some(files) => files,
            None => {
                owned = self.discover();
                if Self::refuse_discovered(&owned).is_some() {
                    return HashMap::new();
                }
                &owned
            }
        };
        let mut routes = Vec::new();
        for adapter in relevant {
            routes.extend(
                adapter
                    .extract_facts(files, &self.root, &mut self.cache, &self.config)
                    .routes,
            );
        }
        outline_routes_by_file(&routes)
    }

    #[allow(clippy::too_many_arguments)]
    fn outline_file(
        &mut self,
        abs: &Path,
        views: &[(&str, bool)],
        discovered: Option<&DiscoveredFiles>,
        hook_patterns: Option<&OnceCell<ApiRequestPatterns>>,
        web_hooks: &HashMap<String, BTreeSet<String>>,
        routes: &[RouteDef],
        precomputed_ast: Option<&HashMap<String, Option<Vec<OutlineItem>>>>,
    ) -> Vec<Value> {
        let abs_s = abs.to_string_lossy().to_string();
        let rel = rel_path(&abs_s, &self.root);
        let lines = self.cache.shared_lines(&abs_s);
        let lang = LanguageId::from_path(&rel);
        let is_python = lang == Some(LanguageId::Python);
        let is_css = lang == Some(LanguageId::Css);
        let is_robot = lang == Some(LanguageId::Robot);
        let mut parser_fallback = false;
        let mut route_literals = crate::parsers::js_source::LiteralPositions::new();
        let vue_lines =
            (lang == Some(LanguageId::Vue)).then(|| vue_script_lines(self.cache.text_ref(&abs_s)));
        let items_by_view = match lang {
            Some(LanguageId::Css) => {
                let details: Vec<_> = views.iter().map(|&(detail, _)| detail).collect();
                outline_css_views(&lines, &details)
            }
            Some(LanguageId::Robot) => views
                .iter()
                .map(|&(detail, _)| outline_robot(&lines, detail))
                .collect(),
            Some(LanguageId::Html) => {
                let details: Vec<_> = views.iter().map(|&(detail, _)| detail).collect();
                outline_html_views(&lines, rel.ends_with(".templ"), &details)
            }
            other_lang => {
                let items = match other_lang {
                    Some(LanguageId::Python) => {
                        let compact_requested = hook_patterns.is_some();
                        outline_python_items(
                            &abs_s,
                            &mut self.cache,
                            views[0].0,
                            compact_requested,
                            compact_requested,
                            routes,
                        )
                    }
                    Some(LanguageId::Vue) => {
                        outline_ts_react(vue_lines.as_deref().unwrap_or(&[]), "")
                    }
                    Some(LanguageId::TypeScript) => {
                        let rpath =
                            nextjs_route_path(&rel, &self.config.api_prefixes).unwrap_or_default();
                        let mut items = outline_ts_react_for_path(&lines, &rpath, &rel);
                        if rpath.is_empty() {
                            let src = self.cache.read_text(&abs_s);
                            if !routes.is_empty()
                                || maybe_imports_framework(&src)
                                || maybe_raw_http_server(&src)
                            {
                                let js = self.cache.shared_js(&abs_s);
                                items.extend(outline_node_routes_with_literals(
                                    &rel,
                                    &src,
                                    &js,
                                    &mut route_literals,
                                    routes,
                                ));
                                items.sort_by_key(|i| i.start_line);
                            }
                        }
                        items
                    }
                    Some(LanguageId::Jvm) => {
                        let imports = if rel.ends_with(".kt")
                            && lines
                                .iter()
                                .any(|l| l.contains("Mapping") || l.contains("Exchange"))
                            && lines.iter().any(|l| l.trim_start().starts_with("import "))
                        {
                            let owned_disc;
                            let disc = match discovered {
                                Some(d) => d,
                                None => {
                                    owned_disc = self.discover();
                                    &owned_disc
                                }
                            };
                            if Self::refuse_discovered(disc).is_some() {
                                None
                            } else {
                                let constants = index_kotlin_string_constants(
                                    &disc.java_files,
                                    &mut self.cache,
                                );
                                Some(kotlin_mapping_imports(&lines, &constants))
                            }
                        } else {
                            None
                        };
                        outline_java_lang(&lines, imports.as_ref(), rel.ends_with(".kt"))
                    }
                    Some(LanguageId::Go) => {
                        let ast_items = match precomputed_ast.and_then(|m| m.get(&abs_s)) {
                            Some(cached) => cached.clone(),
                            None => {
                                crate::parsers::ts_ast::outline_go_ast(self.cache.text_ref(&abs_s))
                            }
                        };
                        if let Some(items) = ast_items {
                            items
                        } else {
                            let go = self.cache.shared_go(&abs_s);
                            outline_go_source(&go)
                        }
                    }
                    Some(LanguageId::Rust) => {
                        let ast_items = match precomputed_ast.and_then(|m| m.get(&abs_s)) {
                            Some(cached) => cached.clone(),
                            None => outline_rust_ast(self.cache.text_ref(&abs_s)),
                        };
                        if let Some(items) = ast_items {
                            items
                        } else {
                            let rs = self.cache.shared_rust(&abs_s);
                            outline_rust_source(&rs)
                        }
                    }
                    Some(LanguageId::Sql) => outline_sql(&lines),
                    Some(LanguageId::JavaScript | LanguageId::EnvShell) | None => {
                        let rpath =
                            nextjs_route_path(&rel, &self.config.api_prefixes).unwrap_or_default();
                        if !rpath.is_empty() {
                            outline_ts_react_for_path(&lines, &rpath, &rel)
                        } else {
                            let mut items = outline_js(&lines);
                            let src = self.cache.read_text(&abs_s);
                            if !routes.is_empty()
                                || maybe_imports_framework(&src)
                                || maybe_raw_http_server(&src)
                            {
                                let js = self.cache.shared_js(&abs_s);
                                items.extend(outline_node_routes_with_literals(
                                    &rel,
                                    &src,
                                    &js,
                                    &mut route_literals,
                                    routes,
                                ));
                                items.sort_by_key(|i| i.start_line);
                            }
                            parser_fallback = rpath.is_empty() && !has_ext(&rel, JS_EXTS);
                            items
                        }
                    }
                    Some(LanguageId::Css | LanguageId::Html | LanguageId::Robot) => unreachable!(),
                };
                std::iter::repeat_n(items, views.len()).collect()
            }
        };
        views
            .iter()
            .zip(items_by_view)
            .map(|(&(detail, compact), mut items)| {
                let is_go = rel.ends_with(".go");
                let is_js = has_ext(&rel, JS_TS_EXTS);
                if !(is_js || compact && is_go) {
                    for route in routes {
                        let label = format!("{} {}", route.method, route.path);
                        if (is_python && route.handler_line > 0)
                            || (has_ext(&rel, JVM_EXTS)
                                && items
                                    .iter()
                                    .any(|item| item.extra.split(", ").any(|badge| badge == label)))
                        {
                            continue;
                        }
                        items.push(OutlineItem::new(
                            "route",
                            label,
                            route.line,
                            route.handler_end_line.max(route.line),
                        ));
                    }
                    items.sort_by_key(|item| item.start_line);
                }
                if !is_css && !is_robot {
                    items = apply_outline_detail(items, &lines, detail, is_python, compact);
                    if is_python && detail == "structure" && hook_patterns.is_some() {
                        for item in &mut items {
                            item.signature.clear();
                            item.emits.clear();
                        }
                    }
                }
                let mut out = json!({
                    "file": rel,
                    "total_lines": lines.len(),
                    "items": items.iter().map(|i| i.to_value()).collect::<Vec<_>>(),
                });
                if parser_fallback {
                    out["parser_fallback"] = json!("javascript");
                }
                if compact && (vue_lines.is_some() || has_ext(&rel, JS_TS_EXTS)) {
                    let patterns = hook_patterns
                        .unwrap()
                        .get_or_init(|| ApiRequestPatterns::for_outline(&self.config.api_prefixes));
                    out["hooks"] = json!(outline_js_hooks(
                        vue_lines.as_deref().unwrap_or(&lines),
                        &rel,
                        &abs_s,
                        &mut self.cache,
                        patterns,
                        &route_literals,
                    ));
                }
                if compact && let Some(rows) = web_hooks.get(&rel) {
                    out["hooks"] = json!(rows);
                }
                if compact && is_go {
                    let rows: BTreeSet<_> = routes
                        .iter()
                        .map(|route| {
                            let suffix = if route.mount_unresolved {
                                " [unresolved mount]"
                            } else {
                                ""
                            };
                            format!("{} {}{suffix}", route.method, route.path)
                        })
                        .collect();
                    out["hooks"] = json!(rows);
                }
                out
            })
            .collect()
    }
}

fn outline_routes_by_file(routes: &[RouteDef]) -> HashMap<String, Vec<RouteDef>> {
    let mut by_file: HashMap<String, Vec<RouteDef>> = HashMap::new();
    for route in routes {
        by_file
            .entry(route.file.clone())
            .or_default()
            .push(route.clone());
    }
    for entries in by_file.values_mut() {
        entries.sort_by(|a, b| (a.line, &a.method, &a.path).cmp(&(b.line, &b.method, &b.path)));
        entries.dedup_by(|a, b| (a.line, &a.method, &a.path) == (b.line, &b.method, &b.path));
    }
    by_file
}

fn outline_web_hook_rows(facts: &LayerFacts) -> HashMap<String, BTreeSet<String>> {
    let mut hooks: HashMap<String, BTreeSet<String>> = HashMap::new();
    for call in &facts.api_calls {
        if call.file.ends_with(".templ")
            && call.via.starts_with("hx-")
            && let Some(method) = &call.method
        {
            hooks
                .entry(call.file.clone())
                .or_default()
                .insert(format!("{} -> {method} {}", call.via, call.raw));
        }
    }
    hooks
}

fn find_balanced_paren_end(snippet: &str, open_pos: usize) -> Option<usize> {
    let bytes = snippet.as_bytes();
    let mut depth = 0usize;
    let mut in_quote: Option<u8> = None;
    let mut i = open_pos;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
        } else {
            match b {
                b'\'' | b'"' | b'`' => in_quote = Some(b),
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn extract_decl_signature(lines: &[String], start_line: usize) -> String {
    let idx = start_line.saturating_sub(1);
    if idx >= lines.len() {
        return String::new();
    }
    let end = (idx + 3).min(lines.len());
    let snippet = lines[idx..end]
        .iter()
        .map(|l| l.trim())
        .collect::<Vec<_>>()
        .join(" ");
    let mut search_from = 0usize;
    if let Some(rest) = snippet.strip_prefix("func") {
        let trimmed = rest.trim_start();
        if trimmed.starts_with('(') {
            let recv_open = snippet.len() - trimmed.len();
            if let Some(recv_close) = find_balanced_paren_end(&snippet, recv_open) {
                search_from = recv_close + 1;
            }
        }
    }
    let Some(rel_open) = snippet[search_from..].find('(') else {
        return String::new();
    };
    let open_pos = search_from + rel_open;
    if let Some(rel_brace) = snippet[search_from..].find('{')
        && search_from + rel_brace < open_pos
    {
        return String::new();
    }
    let Some(close_pos) = find_balanced_paren_end(&snippet, open_pos) else {
        return String::new();
    };
    let mut sig = snippet[open_pos..=close_pos].to_string();
    let mut tail = &snippet[close_pos + 1..];
    for sep in ["{", "=>", ";"] {
        if let Some(pos) = tail.find(sep) {
            tail = &tail[..pos];
        }
    }
    let tail = tail.trim();
    if !tail.is_empty() && !tail.starts_with('=') {
        let ret = collapse_ws(tail);
        if ret.chars().count() <= 60 {
            sig.push(' ');
            sig.push_str(&ret);
        }
    }
    cap_outline_text(&collapse_ws(&sig), 140)
}

fn is_directive_doc(text: &str) -> bool {
    static DIRECTIVE_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?i)^(?:eslint-disable|@param\b|@returns?\b|@throws?\b|@type\b|@deprecated\b|nolint\b|TODO\b|FIXME\b|XXX\b|type:\s|noqa\b)").unwrap()
    });
    DIRECTIVE_RE.is_match(text)
}

fn clean_doc_line(raw: &str) -> String {
    let mut text = raw.trim();
    if let Some(rest) = text.strip_prefix("/**") {
        text = rest.trim();
    } else if let Some(rest) = text.strip_prefix("/*") {
        text = rest.trim();
    }
    if let Some(rest) = text.strip_suffix("*/") {
        text = rest.trim();
    }
    let text = text.trim_start_matches(['*', '/', ' ']).trim();
    if text.is_empty() || is_directive_doc(text) {
        String::new()
    } else {
        text.to_string()
    }
}

fn extract_cstyle_doc(lines: &[String], start_line: usize) -> String {
    if start_line < 2 || start_line - 2 >= lines.len() {
        return String::new();
    }
    let mut idx = (start_line - 2) as isize;
    while idx >= 0 {
        let stripped = lines[idx as usize].trim();
        if stripped.is_empty() {
            return String::new();
        }
        if stripped.starts_with('@') || stripped.starts_with("#[") {
            idx -= 1;
            continue;
        }
        break;
    }
    if idx < 0 {
        return String::new();
    }
    let stripped = lines[idx as usize].trim();
    if stripped.ends_with("*/") {
        let mut block = Vec::new();
        let mut j = idx;
        while j >= 0 {
            let line = lines[j as usize].trim();
            block.push(line);
            if line.contains("/*") {
                break;
            }
            j -= 1;
        }
        block.reverse();
        if block
            .first()
            .is_some_and(|l| l.starts_with("/**") || l.starts_with("/*"))
        {
            for raw in block {
                let cleaned = clean_doc_line(raw);
                if !cleaned.is_empty() {
                    return cap_outline_text(&cleaned, 140);
                }
            }
        }
        return String::new();
    }
    if stripped.starts_with("//") {
        let mut comment_lines = Vec::new();
        let mut j = idx;
        while j >= 0 && lines[j as usize].trim().starts_with("//") {
            comment_lines.push(lines[j as usize].trim());
            j -= 1;
        }
        comment_lines.reverse();
        for raw in comment_lines {
            let cleaned = clean_doc_line(raw);
            if !cleaned.is_empty() {
                return cap_outline_text(&cleaned, 140);
            }
        }
    }
    String::new()
}

fn apply_outline_detail(
    items: Vec<OutlineItem>,
    lines: &[String],
    detail: &str,
    is_python: bool,
    compact: bool,
) -> Vec<OutlineItem> {
    if detail == "structure" {
        return items;
    }
    let mut out = Vec::with_capacity(items.len());
    for mut it in items {
        if compact && it.kind == "const" {
            continue;
        }
        if !compact
            && detail == "signatures"
            && !matches!(
                it.kind.as_str(),
                "class"
                    | "interface"
                    | "struct"
                    | "type"
                    | "enum"
                    | "fn"
                    | "method"
                    | "route"
                    | "component"
                    | "table"
                    | "view"
                    | "function"
                    | "protocol"
                    | "trait"
            )
        {
            continue;
        }
        if !is_python {
            if it.signature.is_empty() && matches!(it.kind.as_str(), "fn" | "method" | "function") {
                it.signature = extract_decl_signature(lines, it.start_line);
            }
            if detail == "docs" && it.doc.is_empty() {
                it.doc = extract_cstyle_doc(lines, it.start_line);
            }
        }
        out.push(it);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_cstyle_doc_past_eof_returns_empty() {
        let lines = vec!["// doc".to_string(), "fn a() {}".to_string()];
        assert_eq!(extract_cstyle_doc(&lines, 10), "");
        assert_eq!(extract_cstyle_doc(&lines, 2), "doc");
    }
}
