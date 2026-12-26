use oxc_allocator::Allocator;
use oxc_ast::ast::{
    BindingPattern, ClassBody, ClassElement, Declaration, ExportDefaultDeclarationKind, Expression,
    ObjectPropertyKind, PropertyKey, Statement, VariableDeclarationKind,
};
use oxc_parser::Parser;
use oxc_span::{SourceType, Span};

use crate::constants::HTTP_VERBS;
use crate::models::OutlineItem;

fn line_of(newlines: &[usize], offset: u32) -> usize {
    newlines.partition_point(|&v| v < offset as usize) + 1
}

fn span_lines(newlines: &[usize], span: Span) -> (usize, usize) {
    let start = line_of(newlines, span.start);
    let end_off = span.end.saturating_sub(1).max(span.start);
    let end = line_of(newlines, end_off);
    (start, end.max(start))
}

fn classify_ts_callable(name: &str) -> &'static str {
    if name.starts_with("use") && name.chars().nth(3).is_some_and(|c| c.is_uppercase()) {
        "hook"
    } else if name.chars().next().is_some_and(|c| c.is_uppercase())
        && name.chars().any(|c| c.is_lowercase())
    {
        "component"
    } else {
        "fn"
    }
}

fn is_upper_const(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase()
        && name.len() >= 2
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn unwrap_ts_expr<'a>(mut expr: &'a Expression<'a>) -> &'a Expression<'a> {
    loop {
        match expr {
            Expression::TSAsExpression(e) => expr = &e.expression,
            Expression::TSSatisfiesExpression(e) => expr = &e.expression,
            Expression::TSTypeAssertion(e) => expr = &e.expression,
            Expression::TSNonNullExpression(e) => expr = &e.expression,
            Expression::ParenthesizedExpression(e) => expr = &e.expression,
            _ => return expr,
        }
    }
}

fn is_callable_expr(expr: &Expression<'_>) -> bool {
    let inner = unwrap_ts_expr(expr);
    if matches!(
        inner,
        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
    ) {
        return true;
    }
    if let Expression::CallExpression(call) = inner
        && let Some(first) = call.arguments.first()
        && let Some(arg_expr) = first.as_expression()
    {
        let arg_inner = unwrap_ts_expr(arg_expr);
        return matches!(
            arg_inner,
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
        );
    }
    false
}

fn property_key_name(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.to_string()),
        PropertyKey::PrivateIdentifier(id) => Some(format!("#{}", id.name)),
        PropertyKey::StringLiteral(s) => Some(s.value.to_string()),
        _ => None,
    }
}

fn push_class_body(body: &ClassBody<'_>, newlines: &[usize], items: &mut Vec<OutlineItem>) {
    for el in &body.body {
        match el {
            ClassElement::MethodDefinition(m) => {
                if let Some(name) = property_key_name(&m.key) {
                    let (start, end) = span_lines(newlines, m.span);
                    items.push(OutlineItem::new("method", name, start, end));
                }
            }
            ClassElement::AccessorProperty(a) => {
                if let Some(name) = property_key_name(&a.key) {
                    let (start, end) = span_lines(newlines, a.span);
                    items.push(OutlineItem::new("accessor", name, start, end));
                }
            }
            _ => {}
        }
    }
}

fn push_component_body(
    stmts: &[Statement<'_>],
    newlines: &[usize],
    items: &mut Vec<OutlineItem>,
) {
    for stmt in stmts {
        if let Some(decl) = stmt.as_declaration() {
            match decl {
                Declaration::FunctionDeclaration(f) => {
                    if let Some(id) = &f.id {
                        push_callable_item(id.name.to_string(), f.span, "", newlines, items);
                    }
                }
                Declaration::VariableDeclaration(var_decl) => {
                    for d in &var_decl.declarations {
                        let BindingPattern::BindingIdentifier(id) = &d.id else {
                            continue;
                        };
                        if let Some(init) = &d.init
                            && is_callable_expr(init)
                        {
                            push_callable_item(id.name.to_string(), d.span, "", newlines, items);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn push_callable_item(
    name: String,
    span: Span,
    route_path: &str,
    newlines: &[usize],
    items: &mut Vec<OutlineItem>,
) -> &'static str {
    let kind = classify_ts_callable(&name);
    let (start, end) = span_lines(newlines, span);
    let mut item = OutlineItem::new(kind, name.clone(), start, end);
    if !route_path.is_empty() && HTTP_VERBS.contains(&name.as_str()) {
        item.extra = format!("{name} {route_path}");
    }
    items.push(item);
    kind
}

fn push_decl(
    decl: &Declaration<'_>,
    route_path: &str,
    newlines: &[usize],
    items: &mut Vec<OutlineItem>,
) {
    match decl {
        Declaration::FunctionDeclaration(f) => {
            if let Some(id) = &f.id {
                let kind = push_callable_item(id.name.to_string(), f.span, route_path, newlines, items);
                if kind == "component"
                    && let Some(body) = &f.body
                {
                    push_component_body(&body.statements, newlines, items);
                }
            }
        }
        Declaration::ClassDeclaration(c) => {
            if let Some(id) = &c.id {
                let (start, end) = span_lines(newlines, c.span);
                items.push(OutlineItem::new("class", id.name.to_string(), start, end));
            }
            push_class_body(&c.body, newlines, items);
        }
        Declaration::TSInterfaceDeclaration(i) => {
            let (start, end) = span_lines(newlines, i.span);
            items.push(OutlineItem::new("interface", i.id.name.to_string(), start, end));
        }
        Declaration::TSTypeAliasDeclaration(t) => {
            let (start, end) = span_lines(newlines, t.span);
            items.push(OutlineItem::new("type", t.id.name.to_string(), start, end));
        }
        Declaration::TSEnumDeclaration(e) => {
            let (start, end) = span_lines(newlines, e.span);
            items.push(OutlineItem::new("enum", e.id.name.to_string(), start, end));
        }
        Declaration::TSNamespaceDeclaration(m) => {
            let (start, end) = span_lines(newlines, m.span);
            items.push(OutlineItem::new("namespace", m.id.name.to_string(), start, end));
        }
        Declaration::VariableDeclaration(var_decl) => {
            let is_using = matches!(
                var_decl.kind,
                VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing
            );
            for d in &var_decl.declarations {
                let BindingPattern::BindingIdentifier(id) = &d.id else {
                    continue;
                };
                let name = id.name.to_string();
                let span = d.span;
                if let Some(init) = &d.init
                    && is_callable_expr(init)
                {
                    let kind = push_callable_item(name, span, route_path, newlines, items);
                    if kind == "component" {
                        match unwrap_ts_expr(init) {
                            Expression::ArrowFunctionExpression(arrow) => {
                                if let oxc_ast::ast::ArrowFunctionBody::FunctionBody(body) =
                                    &arrow.body
                                {
                                    push_component_body(&body.statements, newlines, items);
                                }
                            }
                            Expression::FunctionExpression(f) => {
                                if let Some(body) = &f.body {
                                    push_component_body(&body.statements, newlines, items);
                                }
                            }
                            _ => {}
                        }
                    }
                } else if is_using || (var_decl.kind == VariableDeclarationKind::Const && is_upper_const(&name)) {
                    let (start, end) = span_lines(newlines, span);
                    let kind = if is_using { "using" } else { "const" };
                    items.push(OutlineItem::new(kind, name, start, end));
                }
                if let Some(init) = &d.init
                    && let Expression::ObjectExpression(object) = unwrap_ts_expr(init)
                {
                    for property in &object.properties {
                        if let ObjectPropertyKind::ObjectProperty(property) = property
                            && is_callable_expr(&property.value)
                            && let Some(name) = property_key_name(&property.key)
                        {
                            let (start, end) = span_lines(newlines, property.span);
                            items.push(OutlineItem::new("method", name, start, end));
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

/// Extract top-level TypeScript/JavaScript/JSX/TSX outline items using `oxc_parser`.
/// Returns `None` if `oxc_parser` reports parse diagnostics so callers can fall back.
pub fn outline_ts_with_oxc(lines: &[String], route_path: &str) -> Option<Vec<OutlineItem>> {
    outline_ts_with_oxc_path(lines, route_path, "file.tsx")
}

/// Extract top-level TS/JS/JSX/TSX outline items using a source type inferred from `path`.
pub fn outline_ts_with_oxc_path(
    lines: &[String],
    route_path: &str,
    path: &str,
) -> Option<Vec<OutlineItem>> {
    let source = lines.join("\n");
    let newlines: Vec<usize> = source.match_indices('\n').map(|(i, _)| i).collect();
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(path).unwrap_or_else(|_| SourceType::tsx());
    let ret = Parser::new(&allocator, &source, source_type).parse();
    if !ret.diagnostics.is_empty() {
        return None;
    }

    let mut items = Vec::new();
    for stmt in &ret.program.body {
        match stmt {
            Statement::ExportDeclaration(exp) => {
                push_decl(&exp.declaration, route_path, &newlines, &mut items);
            }
            Statement::ExportDefaultDeclaration(exp) => match &exp.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                    if let Some(id) = &f.id {
                        let kind = push_callable_item(id.name.to_string(), f.span, route_path, &newlines, &mut items);
                        if kind == "component"
                            && let Some(body) = &f.body
                        {
                            push_component_body(&body.statements, &newlines, &mut items);
                        }
                    }
                }
                ExportDefaultDeclarationKind::ClassDeclaration(c) => {
                    if let Some(id) = &c.id {
                        let (start, end) = span_lines(&newlines, c.span);
                        items.push(OutlineItem::new("class", id.name.to_string(), start, end));
                    }
                    push_class_body(&c.body, &newlines, &mut items);
                }
                ExportDefaultDeclarationKind::CallExpression(call) if !route_path.is_empty() => {
                    if let Expression::Identifier(id) = unwrap_ts_expr(&call.callee) {
                        let (start, end) = span_lines(&newlines, exp.span);
                        let mut item = OutlineItem::new("handler", id.name.to_string(), start, end);
                        item.extra = route_path.to_string();
                        items.push(item);
                    }
                }
                _ => {}
            },
            _ => {
                if let Some(decl) = stmt.as_declaration() {
                    push_decl(decl, route_path, &newlines, &mut items);
                }
            }
        }
    }

    Some(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ts_source_type_handles_generic_arrow_and_falls_back_on_error() {
        let lines = vec!["export const id = <T>(x: T): T => x;".to_string()];
        let items = outline_ts_with_oxc_path(&lines, "", "util.ts").expect("valid non-tsx .ts");
        assert!(items.iter().any(|i| i.name == "id"), "{items:?}");

        let broken = vec![
            "export function ok() { return 1; }".to_string(),
            "export function bad( { return".to_string(),
        ];
        assert!(outline_ts_with_oxc_path(&broken, "", "broken.ts").is_none());
    }
}
