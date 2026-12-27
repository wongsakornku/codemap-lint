use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tree_sitter::{Node, ParseOptions, Parser, Tree};

use crate::models::OutlineItem;
use crate::parsers::java_spring::{
    JavaMember, SpringPath, build_jvm_outline_items, resolve_jvm_class_prefixes, resolve_mapping,
};

const TS_PARSE_TIMEOUT: Duration = Duration::from_millis(100);

thread_local! {
    static GO_PARSER: RefCell<Option<Parser>> = RefCell::new({
        let mut p = Parser::new();
        p.set_language(&tree_sitter_go::LANGUAGE.into()).ok().map(|()| p)
    });
    static JAVA_PARSER: RefCell<Option<Parser>> = RefCell::new({
        let mut p = Parser::new();
        p.set_language(&tree_sitter_java::LANGUAGE.into()).ok().map(|()| p)
    });
}

fn parse_with_thread_local(
    source: &str,
    slot: &'static std::thread::LocalKey<RefCell<Option<Parser>>>,
) -> Option<Tree> {
    slot.with(|cell| {
        let mut guard = cell.borrow_mut();
        let parser = guard.as_mut()?;
        parser.reset();
        let deadline = Instant::now() + TS_PARSE_TIMEOUT;
        let mut steps: u32 = 0;
        let mut progress = |_state: &tree_sitter::ParseState| {
            steps = steps.wrapping_add(1);
            (steps & 0x3ff) == 0 && Instant::now() >= deadline
        };
        let options = ParseOptions::new().progress_callback(&mut progress);
        let tree = parser.parse_with_options(
            &mut |byte, _| source.as_bytes().get(byte..).unwrap_or(&[]),
            None,
            Some(options),
        )?;
        if tree.root_node().has_error() {
            return None;
        }
        Some(tree)
    })
}

fn node_text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    node.utf8_text(source.as_bytes()).unwrap_or("")
}

fn extract_go_receiver_type(node: Node<'_>, source: &str) -> String {
    match node.kind() {
        "type_identifier" => node_text(node, source).to_string(),
        "qualified_type" => node
            .child_by_field_name("name")
            .map(|n| node_text(n, source).to_string())
            .unwrap_or_default(),
        "pointer_type" | "generic_type" | "parenthesized_type" => {
            if let Some(ty) = node.child_by_field_name("type") {
                return extract_go_receiver_type(ty, source);
            }
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                let got = extract_go_receiver_type(child, source);
                if !got.is_empty() {
                    return got;
                }
            }
            String::new()
        }
        _ => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                let got = extract_go_receiver_type(child, source);
                if !got.is_empty() {
                    return got;
                }
            }
            String::new()
        }
    }
}

/// AST-backed Go outline using `tree-sitter-go`. Returns `None` on syntax errors so
/// callers can fall back to the tolerant `GoSource` scanner.
pub fn outline_go_ast(source: &str) -> Option<Vec<OutlineItem>> {
    let tree = parse_with_thread_local(source, &GO_PARSER)?;
    let root = tree.root_node();
    let mut out = Vec::new();
    let mut cursor = root.walk();

    for node in root.named_children(&mut cursor) {
        match node.kind() {
            "function_declaration" => {
                let Some(name_node) = node.child_by_field_name("name") else {
                    continue;
                };
                let name = node_text(name_node, source);
                if !name.is_empty() {
                    let start = node.start_position().row + 1;
                    let end = (node.end_position().row + 1).max(start);
                    out.push(OutlineItem::new("fn", name, start, end));
                }
            }
            "method_declaration" => {
                let Some(name_node) = node.child_by_field_name("name") else {
                    continue;
                };
                let mname = node_text(name_node, source);
                let recv = node
                    .child_by_field_name("receiver")
                    .map(|r| {
                        let mut rc = r.walk();
                        r.named_children(&mut rc)
                            .find_map(|p| {
                                p.child_by_field_name("type")
                                    .map(|ty| extract_go_receiver_type(ty, source))
                            })
                            .unwrap_or_default()
                    })
                    .unwrap_or_default();
                let full_name = if recv.is_empty() {
                    mname.to_string()
                } else {
                    format!("{recv}.{mname}")
                };
                if !mname.is_empty() {
                    let start = node.start_position().row + 1;
                    let end = (node.end_position().row + 1).max(start);
                    out.push(OutlineItem::new("method", full_name, start, end));
                }
            }
            "type_declaration" => {
                let mut raw_cursor = node.walk();
                let is_grouped = node
                    .children(&mut raw_cursor)
                    .any(|c| !c.is_named() && c.kind() == "(");
                let mut spec_cursor = node.walk();
                for spec in node.named_children(&mut spec_cursor) {
                    match spec.kind() {
                        "type_spec" => {
                            let Some(name_node) = spec.child_by_field_name("name") else {
                                continue;
                            };
                            let name = node_text(name_node, source);
                            if name.is_empty() {
                                continue;
                            }
                            let kind = match spec.child_by_field_name("type").map(|t| t.kind()) {
                                Some("struct_type") => "struct",
                                Some("interface_type") => "interface",
                                _ => "type",
                            };
                            let start = if is_grouped {
                                spec.start_position().row + 1
                            } else {
                                node.start_position().row + 1
                            };
                            let end = (spec.end_position().row + 1).max(start);
                            out.push(OutlineItem::new(kind, name, start, end));
                        }
                        "type_alias" => {
                            let Some(name_node) = spec.child_by_field_name("name") else {
                                continue;
                            };
                            let name = node_text(name_node, source);
                            if name.is_empty() {
                                continue;
                            }
                            let start = if is_grouped {
                                spec.start_position().row + 1
                            } else {
                                node.start_position().row + 1
                            };
                            let end = (spec.end_position().row + 1).max(start);
                            out.push(OutlineItem::new("type", name, start, end));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    Some(out)
}

#[derive(Clone)]
struct JvmClassCtx {
    name: String,
    prefixes: Vec<SpringPath>,
    fields: HashMap<String, String>,
}

fn collect_java_annotations(node: Node<'_>, source: &str) -> Vec<(usize, String)> {
    let mut anns = Vec::new();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if child.kind() == "modifiers" {
            let mut mc = child.walk();
            for m in child.named_children(&mut mc) {
                if matches!(m.kind(), "annotation" | "marker_annotation") {
                    anns.push((m.start_position().row + 1, node_text(m, source).to_string()));
                }
            }
        }
    }
    anns
}

fn java_decl_line(node: Node<'_>, fallback_node: Option<Node<'_>>) -> usize {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if matches!(
            child.kind(),
            "class"
                | "interface"
                | "@interface"
                | "enum"
                | "record"
                | "public"
                | "private"
                | "protected"
                | "static"
                | "final"
                | "abstract"
                | "sealed"
                | "non-sealed"
                | "strictfp"
                | "default"
                | "synchronized"
                | "native"
        ) {
            return child.start_position().row + 1;
        }
        if child.kind() == "modifiers" {
            let mut mc = child.walk();
            for m in child.children(&mut mc) {
                if !matches!(
                    m.kind(),
                    "annotation" | "marker_annotation" | "line_comment" | "block_comment"
                ) {
                    return m.start_position().row + 1;
                }
            }
        }
    }
    fallback_node
        .map(|n| n.start_position().row + 1)
        .unwrap_or_else(|| node.start_position().row + 1)
}

fn java_method_line(node: Node<'_>, name_node: Node<'_>) -> usize {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "modifiers" {
            let mut mc = child.walk();
            for m in child.children(&mut mc) {
                if !matches!(
                    m.kind(),
                    "annotation" | "marker_annotation" | "line_comment" | "block_comment"
                ) {
                    return m.start_position().row + 1;
                }
            }
        } else if !matches!(child.kind(), "line_comment" | "block_comment") {
            return child.start_position().row + 1;
        }
    }
    node.child_by_field_name("type")
        .map(|ty| ty.start_position().row + 1)
        .unwrap_or_else(|| name_node.start_position().row + 1)
}

fn walk_java_node(
    node: Node<'_>,
    source: &str,
    lines: &[String],
    mapping_imports: Option<&HashMap<String, String>>,
    stack: &mut Vec<JvmClassCtx>,
    out: &mut Vec<JavaMember>,
) {
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match child.kind() {
            "class_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "annotation_type_declaration" => {
                let kind = match child.kind() {
                    "class_declaration" => "class",
                    "interface_declaration" | "annotation_type_declaration" => "interface",
                    "enum_declaration" => "enum",
                    "record_declaration" => "record",
                    _ => "class",
                };
                let Some(name_node) = child.child_by_field_name("name") else {
                    continue;
                };
                let name = node_text(name_node, source).to_string();
                let lineno = java_decl_line(child, Some(name_node));
                let end_line = (child.end_position().row + 1).max(lineno);
                let raw_anns = collect_java_annotations(child, source);
                let start_idx = lineno.saturating_sub(1);
                let resolved = resolve_jvm_class_prefixes(
                    &raw_anns,
                    &name,
                    lines,
                    start_idx,
                    mapping_imports,
                    false,
                );
                let class_prefixes = resolved.prefixes;
                let resolved_anns = resolved.anns;
                let fields = resolved.fields;
                out.push(JavaMember {
                    lineno,
                    kind: kind.to_string(),
                    name: name.clone(),
                    class_prefixes: class_prefixes.clone(),
                    end_line,
                    ann_entries: resolved_anns,
                });
                stack.push(JvmClassCtx {
                    name,
                    prefixes: class_prefixes,
                    fields,
                });
                if let Some(body) = child.child_by_field_name("body") {
                    walk_java_node(body, source, lines, mapping_imports, stack, out);
                } else {
                    let mut bc = child.walk();
                    for b in child.named_children(&mut bc) {
                        if matches!(
                            b.kind(),
                            "class_body"
                                | "interface_body"
                                | "enum_body"
                                | "enum_body_declarations"
                                | "record_declaration_body"
                                | "annotation_type_body"
                        ) {
                            walk_java_node(b, source, lines, mapping_imports, stack, out);
                        }
                    }
                }
                stack.pop();
            }
            "enum_body_declarations" => {
                walk_java_node(child, source, lines, mapping_imports, stack, out);
            }
            "method_declaration"
            | "constructor_declaration"
            | "compact_constructor_declaration" => {
                let Some(name_node) = child.child_by_field_name("name") else {
                    continue;
                };
                let Some(cls) = stack.last() else {
                    continue;
                };
                let mname = node_text(name_node, source);
                let lineno = java_method_line(child, name_node);
                let end_line = (child.end_position().row + 1).max(lineno);
                let raw_anns = collect_java_annotations(child, source);
                let resolved_anns: Vec<(usize, String)> = raw_anns
                    .into_iter()
                    .map(|(ln, txt)| (ln, resolve_mapping(&txt, &cls.fields)))
                    .collect();
                out.push(JavaMember {
                    lineno,
                    kind: "method".to_string(),
                    name: format!("{}.{mname}", cls.name),
                    class_prefixes: cls.prefixes.clone(),
                    end_line,
                    ann_entries: resolved_anns,
                });
            }
            _ => {}
        }
    }
}

/// AST-backed Java outline using `tree-sitter-java`. Returns `None` on syntax errors so
/// callers can fall back to `iter_java_members_lang`.
pub fn outline_java_ast(
    source: &str,
    lines: &[String],
    mapping_imports: Option<&HashMap<String, String>>,
) -> Option<Vec<OutlineItem>> {
    let tree = parse_with_thread_local(source, &JAVA_PARSER)?;
    let mut members = Vec::new();
    let mut stack = Vec::new();
    walk_java_node(
        tree.root_node(),
        source,
        lines,
        mapping_imports,
        &mut stack,
        &mut members,
    );
    Some(build_jvm_outline_items(members, lines, false))
}
