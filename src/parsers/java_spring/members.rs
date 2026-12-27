use super::*;

pub(super) fn class_strings(lines: &[String], start: usize, is_kotlin: bool) -> HashMap<String, String> {
    let mut fields = HashMap::new();
    let mut depth = 0i32;
    let mut mask_state = JvmMaskState {
        is_kotlin,
        ..JvmMaskState::default()
    };
    for line in lines.iter().skip(start) {
        let (code, brackets, next) = mask_jvm_comments_and_strings_state(line, mask_state);
        mask_state = next;
        if depth == 1
            && let Some(field) = string_field_re().captures(&code) {
                fields.insert(field[1].to_string(), field[2].to_string());
            }
        depth += brackets.chars().filter(|c| *c == '{').count() as i32;
        depth -= brackets.chars().filter(|c| *c == '}').count() as i32;
        if depth <= 0 && brackets.contains('}') {
            break;
        }
    }
    fields
}

pub(crate) fn resolve_mapping(ann: &str, fields: &HashMap<String, String>) -> String {
    if fields.is_empty() || !spring_method_map_re().is_match(ann) {
        return ann.to_string();
    }
    mapping_token_re()
        .replace_all(ann, |caps: &regex::Captures| {
            let tok = caps.get(0).unwrap().as_str();
            fields.get(tok).cloned().unwrap_or_else(|| tok.to_string())
        })
        .into_owned()
}

pub fn extract_spring_mapping_specs(ann_text: &str, default_method: Option<&str>) -> Vec<(String, SpringPath)> {
    let mut out = Vec::new();
    for m in spring_method_map_re().captures_iter(ann_text) {
        let kind = m.get(1).or_else(|| m.get(2)).unwrap().as_str().to_uppercase();
        let args = m.get(3).map(|g| g.as_str()).unwrap_or("").trim();
        let methods = if kind == "REQUEST" || kind == "HTTP" {
            let found: Vec<String> = req_method_re().captures_iter(args).map(|c| c[1].to_string()).collect();
            if !found.is_empty() {
                found
            } else if kind == "HTTP" {
                let by_str: Vec<String> = http_exchange_method_re()
                    .captures_iter(args)
                    .map(|c| c[1].to_string())
                    .collect();
                if !by_str.is_empty() {
                    by_str
                } else if let Some(d) = default_method {
                    vec![d.to_string()]
                } else {
                    vec!["ANY".into()]
                }
            } else if let Some(d) = default_method {
                vec![d.to_string()]
            } else {
                vec!["ANY".into()]
            }
        } else {
            vec![kind]
        };
        let named = path_arg_re().find(args);
        let value = if let Some(n) = named { &args[n.end()..] } else { args };
        let paths = if value.is_empty() || (named.is_none() && word_eq_re().is_match(value)) {
            vec![SpringPath::Literal(String::new())]
        } else {
            let mut value = named_attr_split_re().splitn(value, 2).next().unwrap_or(value).trim().to_string();
            if let Some(inner) = value
                .strip_prefix('{')
                .and_then(|s| s.strip_suffix('}'))
                .or_else(|| value.strip_prefix('[').and_then(|s| s.strip_suffix(']')))
            {
                value = inner.to_string();
            }
            let mut paths = Vec::new();
            for token in path_token_re().find_iter(&value) {
                let tok = token.as_str().trim();
                if let Some(lit) = quoted_str_re().captures(tok) {
                    paths.push(SpringPath::Literal(lit[1].to_string()));
                } else {
                    paths.push(SpringPath::Unresolved(tok.to_string()));
                }
            }
            paths
        };
        for path in paths {
            for verb in &methods {
                out.push((verb.clone(), path.clone()));
            }
        }
    }
    out
}

pub fn kotlin_string_constants(lines: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut package = String::new();
    let mut owner = String::new();
    let mut depth = 0i32;
    let (code, masks) = jvm_source_lines_lang(lines, true);
    let nonempty: Vec<usize> = code.iter().enumerate().filter(|(_, l)| !l.trim().is_empty()).map(|(i, _)| i).collect();
    for (index, &i) in nonempty.iter().enumerate() {
        let line = &code[i];
        let mask = &masks[i];
        if depth == 0 {
            owner.clear();
            if let Some(m) = kotlin_package_re().captures(line) {
                package = format!("{}.", &m[1]);
            } else if let Some(m) = kotlin_object_re().captures(mask) {
                owner = format!("{}.", &m[1]);
            }
        }
        if (depth == 0 || (depth == 1 && !owner.is_empty()))
            && let Some(m) = kotlin_const_re().captures(line) {
                let next_ok = index + 1 == nonempty.len() || !code[nonempty[index + 1]].trim_start().starts_with('+');
                if next_ok {
                    out.push((format!("{package}{owner}{}", &m[1]), m[2].to_string()));
                }
            }
        depth += mask.chars().filter(|c| *c == '{').count() as i32;
        depth -= mask.chars().filter(|c| *c == '}').count() as i32;
    }
    out
}

pub fn index_kotlin_string_constants(files: &[String], cache: &mut FileCache) -> HashMap<String, Vec<String>> {
    let mut constants: HashMap<String, Vec<String>> = HashMap::new();
    for fp in files {
        if fp.ends_with(".kt") && const_val_re().is_match(&cache.read_text(fp)) {
            for (name, value) in kotlin_string_constants(&cache.read_lines(fp)) {
                constants.entry(name).or_default().push(value);
            }
        }
    }
    constants
}

pub fn kotlin_mapping_imports(lines: &[String], constants: &HashMap<String, Vec<String>>) -> HashMap<String, String> {
    let mut fields = HashMap::new();
    for line in jvm_source_lines_lang(lines, true).0 {
        if let Some(m) = kotlin_import_re().captures(&line) {
            let target = m[1].to_string();
            let alias = m.get(2).map(|g| g.as_str().to_string());
            let short = alias.unwrap_or_else(|| target.rsplit('.').next().unwrap_or(&target).to_string());
            if let Some(values) = constants.get(&target)
                && values.len() == 1 {
                    fields.insert(short.clone(), values[0].clone());
                }
            let prefix = format!("{target}.");
            for (name, values) in constants {
                if values.len() == 1 && name.starts_with(&prefix) {
                    fields.insert(format!("{short}{}", &name[target.len()..]), values[0].clone());
                }
            }
        }
    }
    fields
}

pub(super) fn java_block_end(lines: &[String], start_idx: usize, is_kotlin: bool) -> usize {
    let mut brace_depth = 0i32;
    let mut paren_depth = 0i32;
    let mut seen_open = false;
    let mut state = JvmMaskState {
        is_kotlin,
        ..JvmMaskState::default()
    };
    for idx in start_idx..lines.len() {
        let (_, cleaned, next) = mask_jvm_comments_and_strings_state(&lines[idx], state);
        state = next;
        for ch in cleaned.chars() {
            if ch == '(' {
                paren_depth += 1;
            } else if ch == ')' {
                paren_depth = (paren_depth - 1).max(0);
            } else if ch == '{' {
                brace_depth += 1;
                seen_open = true;
            } else if ch == '}' {
                brace_depth -= 1;
                if seen_open && brace_depth <= 0 {
                    return idx + 1;
                }
            } else if ch == ';' && !seen_open && paren_depth <= 0 {
                return idx + 1;
            }
        }
        if !seen_open && paren_depth <= 0 && idx == start_idx && cleaned.contains('=') && !cleaned.contains('{')
            && !lines[idx].trim_end().ends_with('=') {
                return idx + 1;
            }
        if !seen_open && paren_depth <= 0 && cleaned.trim_end().ends_with(')') && !cleaned.contains('{') {
            let mut nxt = String::new();
            for line in lines.iter().take(lines.len().min(idx + 4)).skip(idx + 1) {
                let s = line.trim();
                if !s.is_empty() && !s.starts_with("//") {
                    nxt = s.to_string();
                    break;
                }
            }
            if !nxt.starts_with('{') && !nxt.starts_with(':') && !nxt.starts_with('=') && !nxt.starts_with('.') {
                return idx + 1;
            }
        }
    }
    start_idx + 1
}

fn match_jvm_class(line: &str) -> Option<(String, String, String)> {
    if let Some(c) = java_class_re().captures(line) {
        return Some((c[1].to_string(), c[2].to_string(), c.get(0).unwrap().as_str().to_string()));
    }
    kotlin_class_re()
        .captures(line)
        .map(|c| (c[1].to_string(), c[2].to_string(), c.get(0).unwrap().as_str().to_string()))
}

pub fn iter_java_members(lines: &[String], include_end: bool, mapping_imports: Option<&HashMap<String, String>>) -> Vec<JavaMember> {
    iter_java_members_lang(lines, include_end, mapping_imports, false)
}

pub fn iter_java_members_lang(
    lines: &[String],
    include_end: bool,
    mapping_imports: Option<&HashMap<String, String>>,
    is_kotlin: bool,
) -> Vec<JavaMember> {
    let mut out = Vec::new();
    let mut pending_anns: Vec<(usize, String)> = Vec::new();
    let mut in_ann_parens = 0i32;
    let mut brace_depth = 0i32;
    type ClassFrame = (i32, String, Vec<SpringPath>, HashMap<String, String>);
    let mut class_stack: Vec<ClassFrame> = Vec::new();
    let has_fields = lines.iter().any(|l| l.contains("Mapping") || l.contains("Exchange")) && lines.iter().any(|l| string_field_re().is_match(l));
    let mut pending_class: Option<ClassFrame> = None;
    let mut mask_state = JvmMaskState {
        is_kotlin,
        ..JvmMaskState::default()
    };

    let advance = |delta: i32, brace_depth: &mut i32, pending_class: &mut Option<ClassFrame>, class_stack: &mut Vec<ClassFrame>| {
        let prev = *brace_depth;
        *brace_depth += delta;
        if let Some(pc) = pending_class.clone()
            && *brace_depth > prev && prev == pc.0 {
                class_stack.push((*brace_depth, pc.1, pc.2, pc.3));
                *pending_class = None;
            }
    };

    for (idx, raw) in lines.iter().enumerate() {
        let lineno = idx + 1;
        let was_in_text_block = mask_state.in_text_block;
        let (mut code_line, mut bracket_line, next_state) = mask_jvm_comments_and_strings_state(raw, mask_state);
        mask_state = next_state;
        if was_in_text_block {
            if mask_state.in_text_block {
                continue;
            }
            if in_ann_parens == 0 {
                let delta = bracket_line.chars().filter(|c| *c == '{').count() as i32
                    - bracket_line.chars().filter(|c| *c == '}').count() as i32;
                advance(delta, &mut brace_depth, &mut pending_class, &mut class_stack);
                if bracket_line.contains(';') {
                    pending_anns.clear();
                }
                continue;
            }
        }
        let mut stripped = code_line.trim().to_string();
        if stripped.is_empty() {
            continue;
        }
        while class_stack.last().is_some_and(|c| brace_depth < c.0) {
            class_stack.pop();
        }
        if in_ann_parens > 0 && !pending_anns.is_empty() {
            let (prev_ln, prev_txt) = pending_anns.last().cloned().unwrap();
            let (end, depth) = paren_end(&bracket_line, 0, in_ann_parens);
            in_ann_parens = depth;
            pending_anns.last_mut().unwrap().1 = format!("{prev_txt} {}", code_line[..end.min(code_line.len())].trim());
            let _ = prev_ln;
            code_line = code_line.get(end..).unwrap_or("").to_string();
            bracket_line = bracket_line.get(end..).unwrap_or("").to_string();
            stripped = code_line.trim().to_string();
            if stripped.is_empty() {
                continue;
            }
        }
        if stripped.starts_with('@') {
            let (peeled, rem_code, rem_bracket, open_parens) = peel_leading_annotations(&code_line, &bracket_line);
            for p_ann in peeled {
                pending_anns.push((lineno, p_ann));
            }
            if open_parens > 0 {
                in_ann_parens = open_parens;
                continue;
            }
            if rem_code.trim().is_empty() {
                continue;
            }
            code_line = rem_code;
            bracket_line = rem_bracket;
            stripped = code_line.trim().to_string();
        }
        let delta = bracket_line.chars().filter(|c| *c == '{').count() as i32 - bracket_line.chars().filter(|c| *c == '}').count() as i32;
        let has_open_brace = bracket_line.contains('{');
        let has_semi = bracket_line.contains(';');

        if let Some((mut kind, name, matched)) = match_jvm_class(&code_line) {
            if kind == "class" && data_class_re().is_match(&matched) {
                kind = "data class".into();
            }
            let end = if include_end { java_block_end(lines, idx, is_kotlin) } else { lineno };
            let mut fields = if has_fields { class_strings(lines, idx, is_kotlin) } else { HashMap::new() };
            let extras: Vec<(String, String)> = fields.iter().map(|(f, v)| (format!("{name}.{f}"), v.clone())).collect();
            fields.extend(extras);
            if let Some(imports) = mapping_imports {
                let mut merged = imports.clone();
                merged.extend(fields);
                fields = merged;
            }
            let ann_blob = pending_anns.iter().map(|(_, txt)| resolve_mapping(txt, &fields)).collect::<Vec<_>>().join(" ");
            let class_specs = extract_spring_mapping_specs(&ann_blob, None);
            let mut class_prefixes = unique_paths(class_specs.into_iter().map(|(_, p)| p));
            if class_prefixes.is_empty() {
                class_prefixes.push(SpringPath::Literal(String::new()));
            }
            out.push(JavaMember {
                lineno,
                kind,
                name: name.clone(),
                class_prefixes: class_prefixes.clone(),
                end_line: end,
                ann_entries: pending_anns.clone(),
            });
            pending_anns.clear();
            pending_class = None;
            let outer = brace_depth;
            advance(delta, &mut brace_depth, &mut pending_class, &mut class_stack);
            if brace_depth > outer {
                class_stack.push((outer + 1, name, class_prefixes, fields));
            } else if !has_open_brace && !has_semi {
                pending_class = Some((outer, name, class_prefixes, fields));
            }
            continue;
        }

        if !pending_anns.is_empty() && !class_stack.is_empty() {
            let fields = class_stack.last().unwrap().3.clone();
            pending_anns = pending_anns.into_iter().map(|(ln, txt)| (ln, resolve_mapping(&txt, &fields))).collect();
        }

        if let Some(kfm) = kotlin_fun_re().captures(&code_line)
            && (brace_depth == 0 || class_stack.last().is_some_and(|c| brace_depth == c.0)) {
                if pending_class.as_ref().is_some_and(|pc| brace_depth == pc.0) {
                    pending_class = None;
                }
                let mname = kfm[1].trim_matches('`').to_string();
                let end = if include_end { java_block_end(lines, idx, is_kotlin) } else { lineno };
                if let Some(cls) = class_stack.last().filter(|c| brace_depth == c.0) {
                    out.push(JavaMember {
                        lineno,
                        kind: "method".into(),
                        name: format!("{}.{}", cls.1, mname),
                        class_prefixes: cls.2.clone(),
                        end_line: end,
                        ann_entries: pending_anns.clone(),
                    });
                } else {
                    out.push(JavaMember {
                        lineno,
                        kind: "fn".into(),
                        name: mname,
                        class_prefixes: vec![SpringPath::Literal(String::new())],
                        end_line: end,
                        ann_entries: pending_anns.clone(),
                    });
                }
                pending_anns.clear();
                advance(delta, &mut brace_depth, &mut pending_class, &mut class_stack);
                continue;
            }

        let in_class_body = class_stack.last().is_some_and(|c| brace_depth == c.0);
        if in_class_body && !code_line.split('(').next().unwrap_or("").contains('=')
            && let Some(mm) = java_method_re().captures(&code_line) {
                let mname = mm[1].to_string();
                let cls = class_stack.last().unwrap();
                let before = &code_line[..mm.get(1).unwrap().start()];
                if !JAVA_CONTROL.contains(&mname.as_str()) && (mname == cls.1 || !before.trim().is_empty()) {
                    let end = if include_end { java_block_end(lines, idx, is_kotlin) } else { lineno };
                    out.push(JavaMember {
                        lineno,
                        kind: "method".into(),
                        name: format!("{}.{}", cls.1, mname),
                        class_prefixes: cls.2.clone(),
                        end_line: end,
                        ann_entries: pending_anns.clone(),
                    });
                    pending_anns.clear();
                    advance(delta, &mut brace_depth, &mut pending_class, &mut class_stack);
                    continue;
                }
            }

        pending_anns.clear();
        advance(delta, &mut brace_depth, &mut pending_class, &mut class_stack);
        let _ = stripped;
    }
    out
}

pub(super) fn operators(lines: &[String], masked: &[String], start: usize, end: usize) -> Vec<Value> {
    let mut ops: Vec<Map<String, Value>> = Vec::new();
    let mut pending: Vec<Option<usize>> = Vec::new();
    for line in start..=end {
        if line == 0 || line > masked.len() {
            continue;
        }
        let brackets = &masked[line - 1];
        let mut matches = HashMap::new();
        for m in operator_re().captures_iter(brackets) {
            let whole = m.get(0).unwrap();
            matches.insert(whole.end() - 1, m[1].to_string());
        }
        if matches.is_empty() && pending.is_empty() {
            continue;
        }
        for token in bracket_tok_re().find_iter(brackets) {
            let ch = token.as_str();
            if ch == "(" || ch == "{" {
                let mut op_idx = None;
                if let Some(name) = matches.get(&token.start()) {
                    let mut op = Map::new();
                    op.insert("name".into(), json!(name));
                    op.insert("line".into(), json!(line));
                    op.insert("text".into(), json!(lines[line - 1].trim()));
                    ops.push(op);
                    op_idx = Some(ops.len() - 1);
                }
                pending.push(op_idx);
            } else if let Some(slot) = pending.pop()
                && let Some(i) = slot {
                    let op_line = ops[i].get("line").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    if line > op_line {
                        ops[i].insert("end".into(), json!(line));
                    }
                }
        }
    }
    ops.into_iter().map(Value::Object).collect()
}
