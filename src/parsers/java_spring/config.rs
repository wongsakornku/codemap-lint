use super::*;

pub fn parse_spring_properties(lines: &[String]) -> HashSet<String> {
    let mut keys = HashSet::new();
    for raw in lines {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        if let Some(caps) = props_key_re().captures(line) {
            keys.insert(caps[1].to_string());
        }
    }
    keys
}

fn strip_yaml_comment(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut in_sq = false;
    let mut in_dq = false;
    for (i, ch) in chars.iter().enumerate() {
        if *ch == '\'' && !in_dq {
            in_sq = !in_sq;
        } else if *ch == '"' && !in_sq {
            in_dq = !in_dq;
        } else if *ch == '#' && !in_sq && !in_dq && (i == 0 || chars[i - 1].is_whitespace()) {
            return chars[..i].iter().collect();
        }
    }
    line.to_string()
}

pub fn spring_yaml_key_lines(lines: &[String]) -> HashMap<String, Vec<usize>> {
    let mut keys: HashMap<String, Vec<usize>> = HashMap::new();
    let mut stack: Vec<(i32, String)> = Vec::new();
    let mut parsed: Vec<(usize, i32, String, String)> = Vec::new();
    let mut block_indent: Option<i32> = None;
    for (idx, raw) in lines.iter().enumerate() {
        let lineno = idx + 1;
        let cleaned = strip_yaml_comment(raw);
        let cleaned = cleaned.trim_end();
        let stripped = cleaned.trim();
        if stripped.is_empty() {
            continue;
        }
        if stripped == "---" || stripped == "..." {
            parsed.push((lineno, -1, String::new(), String::new()));
            block_indent = None;
            continue;
        }
        let indent = (cleaned.len() - cleaned.trim_start().len()) as i32;
        if let Some(bi) = block_indent
            && indent > bi {
                continue;
            }
        block_indent = None;
        if stripped.starts_with('-') {
            continue;
        }
        let caps = yaml_dq_key_re()
            .captures(cleaned)
            .or_else(|| yaml_sq_key_re().captures(cleaned))
            .or_else(|| yaml_bare_key_re().captures(cleaned));
        let Some(caps) = caps else { continue };
        let val = caps.get(2).map(|m| m.as_str()).unwrap_or("").trim().to_string();
        if val.starts_with('|') || val.starts_with('>') {
            block_indent = Some(indent);
        }
        parsed.push((lineno, indent, caps[1].to_string(), val));
    }
    for index in 0..parsed.len() {
        let (lineno, indent, key, val) = parsed[index].clone();
        while stack.last().is_some_and(|(i, _)| *i >= indent) {
            stack.pop();
        }
        if key.is_empty() {
            continue;
        }
        let mut parts: Vec<&str> = stack.iter().map(|(_, p)| p.as_str()).collect();
        parts.push(&key);
        let full_key = parts.join(".");
        let child_indent = parsed.get(index + 1).map(|p| p.1).unwrap_or(-1);
        let nested = val.is_empty() && child_indent > indent;
        if nested {
            stack.push((indent, key));
            continue;
        }
        keys.entry(full_key).or_default().push(lineno);
    }
    keys
}

fn relax_segment(name: &str) -> String {
    relax_camel_re().replace_all(name, "$1-$2").replace('_', "-").to_lowercase()
}

fn props_prefix(code: &str, start: usize) -> String {
    let bytes = code.as_bytes();
    let mut i = start;
    while i < bytes.len() && (bytes[i] as char).is_whitespace() {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'(' {
        return String::new();
    }
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut buf = String::new();
    for ch in code[i..].chars() {
        buf.push(ch);
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
    }
    let inside = if buf.len() >= 2 { &buf[1..buf.len() - 1] } else { "" };
    if let Some(caps) = props_named_re().captures(inside) {
        return caps[1].to_string();
    }
    props_positional_re()
        .captures(inside)
        .map(|c| c[1].to_string())
        .unwrap_or_default()
}

fn ctor_props(header: &str, kind: &str) -> Vec<(String, String)> {
    let found: Vec<(String, String)> = kt_prop_re()
        .captures_iter(header)
        .map(|c| (c[1].to_string(), c[2].to_string()))
        .collect();
    if !found.is_empty() || kind != "record" {
        return found;
    }
    let inner = if header.len() >= 2 { &header[1..header.len() - 1] } else { header };
    record_component_re()
        .captures_iter(inner)
        .filter(|c| !matches!(&c[1], "class" | "record" | "object"))
        .map(|c| (c[2].to_string(), c[1].to_string()))
        .collect()
}

fn line_fields(line: &str) -> Vec<(String, String)> {
    let found: Vec<(String, String)> = kt_prop_re()
        .captures_iter(line)
        .map(|c| (c[1].to_string(), c[2].to_string()))
        .collect();
    if !found.is_empty() {
        return found;
    }
    let Some(m) = java_field_re().captures(line) else { return Vec::new() };
    if matches!(&m[2], "class" | "record" | "object" | "interface" | "enum" | "fun") {
        return Vec::new();
    }
    vec![(m[2].to_string(), m[1].to_string())]
}

fn body_fields(code: &str, brackets: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    let code_lines: Vec<&str> = code.split('\n').collect();
    let bracket_lines: Vec<&str> = brackets.split('\n').collect();
    let mut brace = 0i32;
    let mut paren = 0i32;
    let mut index = 0;
    while index < code_lines.len() {
        let line = code_lines[index];
        let bline = bracket_lines.get(index).copied().unwrap_or("");
        if brace == 0 && paren == 0 && type_decl_re().is_match(line) {
            let base_brace = brace;
            let base_paren = paren;
            let mut seen_inner = false;
            while index < code_lines.len() {
                let nested = bracket_lines.get(index).copied().unwrap_or("");
                for ch in nested.chars() {
                    match ch {
                        '{' => brace += 1,
                        '}' => brace -= 1,
                        '(' => paren += 1,
                        ')' => paren -= 1,
                        _ => {}
                    }
                }
                if brace > base_brace || paren > base_paren {
                    seen_inner = true;
                }
                index += 1;
                if !seen_inner || (brace <= base_brace && paren <= base_paren) {
                    break;
                }
            }
            continue;
        }
        if brace == 0 && paren == 0 {
            fields.extend(line_fields(line));
        }
        for ch in bline.chars() {
            match ch {
                '{' => brace += 1,
                '}' => brace -= 1,
                '(' => paren += 1,
                ')' => paren -= 1,
                _ => {}
            }
        }
        index += 1;
    }
    fields
}

fn brace_end(brackets: &str, open_idx: usize) -> usize {
    let mut depth = 0i32;
    for (pos, ch) in brackets.char_indices() {
        if pos < open_idx {
            continue;
        }
        if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth -= 1;
            if depth == 0 {
                return pos;
            }
        }
    }
    brackets.len()
}

fn collect_config_types(code: &str, brackets: &str) -> HashMap<String, Vec<(String, String)>> {
    let mut types = HashMap::new();
    for caps in config_type_re().captures_iter(code) {
        let name = caps[2].to_string();
        if types.contains_key(&name) {
            continue;
        }
        let kind = caps[1].to_string();
        let pos = caps.get(0).unwrap().end();
        let mut cursor = pos;
        while cursor < brackets.len() && brackets[cursor..].chars().next().is_some_and(|c| c.is_whitespace()) {
            cursor += brackets[cursor..].chars().next().unwrap().len_utf8();
        }
        let mut props = Vec::new();
        let mut header_end = pos;
        if cursor < brackets.len() && brackets[cursor..].starts_with('(') {
            let (end, _) = paren_end(brackets, cursor, 0);
            header_end = end;
            props.extend(ctor_props(&code[cursor..header_end.min(code.len())], &kind));
        }
        let brace = brackets[header_end.min(brackets.len())..].find('{').map(|i| header_end + i);
        let gap = match brace {
            Some(b) if b <= code.len() => &code[header_end.min(code.len())..b],
            _ => "",
        };
        if brace.is_none() || gap_stop_re().is_match(gap) {
            types.insert(name, props);
            continue;
        }
        let brace = brace.unwrap();
        let body_end = brace_end(brackets, brace);
        let body_code = if brace < code.len() && body_end <= code.len() {
            &code[brace + 1..body_end]
        } else {
            ""
        };
        let body_br = if brace < brackets.len() && body_end <= brackets.len() {
            &brackets[brace + 1..body_end]
        } else {
            ""
        };
        props.extend(body_fields(body_code, body_br));
        types.insert(name, props);
    }
    types
}

fn field_paths(type_name: &str, types: &HashMap<String, Vec<(String, String)>>, seen: &HashSet<String>) -> Vec<Vec<String>> {
    if seen.contains(type_name) {
        return Vec::new();
    }
    let mut nested = seen.clone();
    nested.insert(type_name.to_string());
    let mut paths = Vec::new();
    for (field, typ) in types.get(type_name).into_iter().flatten() {
        if types.contains_key(typ) && !SIMPLE_CONFIG_TYPES.contains(&typ.as_str()) {
            for child in field_paths(typ, types, &nested) {
                let mut path = vec![field.clone()];
                path.extend(child);
                paths.push(path);
            }
        } else {
            paths.push(vec![field.clone()]);
        }
    }
    paths
}

fn leaf_key_forms(prefix: &str, parts: &[String]) -> HashSet<String> {
    let chains = [
        parts.to_vec(),
        parts.iter().map(|p| relax_segment(p)).collect::<Vec<_>>(),
        parts.iter().map(|p| relax_segment(p).replace('-', "_")).collect::<Vec<_>>(),
    ];
    let mut prefixes = vec![prefix.to_string()];
    let relaxed = prefix
        .split('.')
        .filter(|p| !p.is_empty())
        .map(relax_segment)
        .collect::<Vec<_>>()
        .join(".");
    let underscored = relaxed.replace('-', "_");
    for extra in [relaxed, underscored] {
        if !extra.is_empty() && !prefixes.contains(&extra) {
            prefixes.push(extra);
        }
    }
    let mut out = HashSet::new();
    for pre in prefixes {
        for chain in &chains {
            out.insert(format!("{pre}.{}", chain.join(".")));
        }
    }
    out
}

pub fn configuration_property_keys(lines: &[String]) -> HashSet<String> {
    configuration_property_keys_lang(lines, false)
}

pub(super) fn configuration_property_keys_lang(lines: &[String], is_kotlin: bool) -> HashSet<String> {
    if !lines.iter().any(|l| l.contains("ConfigurationProperties")) {
        return HashSet::new();
    }
    let (code_lines, bracket_lines) = jvm_source_lines_lang(lines, is_kotlin);
    let code = code_lines.join("\n");
    let brackets = bracket_lines.join("\n");
    let types = collect_config_types(&code, &brackets);
    let mut keys = HashSet::new();
    for m in configuration_properties_re().find_iter(&code) {
        let prefix = props_prefix(&code, m.end());
        if prefix.is_empty() || prefix.contains("${") {
            continue;
        }
        let mut tail_end = (m.end() + 800).min(code.len());
        while tail_end > m.end() && !code.is_char_boundary(tail_end) {
            tail_end -= 1;
        }
        let Some(declared) = class_name_re().captures(&code[m.end()..tail_end]) else { continue };
        for parts in field_paths(&declared[1], &types, &HashSet::new()) {
            keys.extend(leaf_key_forms(&prefix, &parts));
        }
    }
    keys
}

pub fn conditional_property_reads(lines: &[String]) -> Vec<(usize, String)> {
    conditional_property_reads_lang(lines, false)
}

pub(super) fn conditional_property_reads_lang(lines: &[String], is_kotlin: bool) -> Vec<(usize, String)> {
    let (code_lines, masks) = jvm_source_lines_lang(lines, is_kotlin);
    let code = code_lines.join("\n");
    let masked = masks.join("\n");
    let newlines: Vec<usize> = code.match_indices('\n').map(|(i, _)| i).collect();
    let mut out = Vec::new();
    for annotation in conditional_property_re().find_iter(&masked) {
        let (end, depth) = paren_end(&masked, annotation.end().saturating_sub(1), 0);
        if depth != 0 {
            continue;
        }
        let start = annotation.end();
        if start > code.len() || end == 0 || end - 1 > code.len() {
            continue;
        }
        let args = &code[start..end - 1];
        let masked_args = &masked[start.min(masked.len())..(end - 1).min(masked.len())];
        let mut names = HashSet::new();
        let mut prefix = String::new();
        let mut broke = false;
        for arg in conditional_arg_re().captures_iter(masked_args) {
            let arg_end = arg.get(0).unwrap().end();
            let value = match_conditional_value(&args[arg_end.min(args.len())..]);
            if &arg[1] == "prefix" {
                match value.as_ref().and_then(|v| v.1.clone()) {
                    Some(v) => {
                        prefix = if v.is_empty() { String::new() } else { format!("{}.", v.trim_end_matches('.')) };
                    }
                    None => {
                        broke = true;
                        break;
                    }
                }
            } else if let Some((raw, inner)) = value {
                let items: Vec<String> = if inner.is_some() {
                    vec![raw]
                } else {
                    let trimmed = raw[1..raw.len().saturating_sub(1)].trim_end().trim_end_matches(',');
                    trimmed.split(',').map(|s| s.to_string()).collect()
                };
                if items.iter().all(|item| property_key_literal_re().is_match(item.trim())) {
                    for item in items {
                        let t = item.trim();
                        names.insert(t[1..t.len() - 1].to_string());
                    }
                }
            }
        }
        if broke {
            continue;
        }
        if names.is_empty()
            && let Some((_, Some(v))) = match_conditional_value(args) {
                names.insert(v);
            }
        let lineno = newlines.partition_point(|&v| v <= annotation.start()) + 1;
        let mut sorted: Vec<_> = names.into_iter().collect();
        sorted.sort();
        for name in sorted {
            out.push((lineno, format!("{prefix}{name}")));
        }
    }
    out
}

fn match_conditional_value(s: &str) -> Option<(String, Option<String>)> {
    let caps = conditional_value_re().captures(s)?;
    let whole = caps.get(0)?;
    let rest = &s[whole.end()..];
    if !(rest.is_empty() || rest.starts_with(',')) {
        return None;
    }
    Some((caps[1].to_string(), caps.get(2).map(|m| m.as_str().to_string())))
}
