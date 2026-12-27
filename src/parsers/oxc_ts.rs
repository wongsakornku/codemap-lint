use oxc_allocator::Allocator;
use oxc_ast::ast::{
    BindingPattern, ChainElement, ClassBody, ClassElement, Declaration,
    ExportDefaultDeclarationKind, Expression, ForStatementInit, ForStatementLeft, JSXAttributeItem,
    JSXAttributeValue, JSXChild, MemberExpression, ObjectPropertyKind, PropertyKey,
    Statement, TSNamespaceDeclarationBody, TSType, TSTypeName, VariableDeclarationKind,
};
use oxc_parser::Parser;
use oxc_span::{SourceType, Span};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use crate::constants::HTTP_VERBS;
use crate::models::OutlineItem;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OxcEnvHit {
    pub key: String,
    pub line: usize,
    pub is_hono: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OxcFileSummary {
    pub imports: Vec<String>,
    pub env_hits: Vec<OxcEnvHit>,
    pub fn_spans: Vec<(usize, usize, String)>,
    pub has_create_server_call: bool,
    pub has_trpc_ident: bool,
    pub has_mcp_ident: bool,
}

fn is_valid_env_key(key: &str) -> bool {
    let rest = key.trim_start_matches('_');
    let mut chars = rest.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase()
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn is_trpc_marker_ident(name: &str) -> bool {
    matches!(
        name,
        "initTRPC"
            | "createTRPCRouter"
            | "TRPCRouterRecord"
            | "publicProcedure"
            | "protectedProcedure"
    )
}

fn is_mcp_marker_ident(name: &str) -> bool {
    matches!(name, "McpServer" | "FastMCP")
}

fn unwrap_ts_and_chain<'a>(mut expr: &'a Expression<'a>) -> &'a Expression<'a> {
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

fn is_import_meta(expr: &Expression<'_>) -> bool {
    matches!(unwrap_ts_and_chain(expr), Expression::ImportMeta(_))
}

/// Returns `Some(is_hono)` when `expr` refers to `process.env`, `import.meta.env`, or `c.env`.
fn classify_env_object(expr: &Expression<'_>) -> Option<bool> {
    match unwrap_ts_and_chain(expr) {
        Expression::StaticMemberExpression(m) if m.property.name == "env" => {
            let obj = unwrap_ts_and_chain(&m.object);
            if matches!(obj, Expression::Identifier(id) if id.name == "process")
                || is_import_meta(obj)
            {
                return Some(false);
            }
            if matches!(obj, Expression::Identifier(id) if id.name == "c") {
                return Some(true);
            }
            None
        }
        Expression::ChainExpression(c) => match &c.expression {
            ChainElement::StaticMemberExpression(m) if m.property.name == "env" => {
                let obj = unwrap_ts_and_chain(&m.object);
                if matches!(obj, Expression::Identifier(id) if id.name == "process")
                    || is_import_meta(obj)
                {
                    return Some(false);
                }
                if matches!(obj, Expression::Identifier(id) if id.name == "c") {
                    return Some(true);
                }
                None
            }
            _ => None,
        },
        _ => None,
    }
}

struct SummaryWalker<'n> {
    newlines: &'n [usize],
    seen_imports: HashSet<String>,
    imports: Vec<String>,
    env_hits: Vec<OxcEnvHit>,
    fn_spans: Vec<(usize, usize, String)>,
    has_create_server_call: bool,
    has_trpc_ident: bool,
    has_mcp_ident: bool,
}

impl<'n> SummaryWalker<'n> {
    fn new(newlines: &'n [usize]) -> Self {
        Self {
            newlines,
            seen_imports: HashSet::new(),
            imports: Vec::new(),
            env_hits: Vec::new(),
            fn_spans: Vec::new(),
            has_create_server_call: false,
            has_trpc_ident: false,
            has_mcp_ident: false,
        }
    }

    fn record_import(&mut self, spec: &str) {
        if !spec.is_empty() && self.seen_imports.insert(spec.to_string()) {
            self.imports.push(spec.to_string());
        }
    }

    fn record_ident(&mut self, name: &str) {
        if name == "createServer" {
            self.has_create_server_call = true;
        }
        if is_trpc_marker_ident(name) {
            self.has_trpc_ident = true;
        }
        if is_mcp_marker_ident(name) {
            self.has_mcp_ident = true;
        }
    }

    fn record_env(&mut self, key: &str, offset: u32, is_hono: bool) {
        if is_valid_env_key(key) {
            self.env_hits.push(OxcEnvHit {
                key: key.to_string(),
                line: line_of(self.newlines, offset),
                is_hono,
            });
        }
    }

    fn record_fn_span(&mut self, name: &str, span: Span) {
        if !name.is_empty() {
            let (start, end) = span_lines(self.newlines, span);
            self.fn_spans.push((start, end, name.to_string()));
        }
    }

    fn visit_stmts(&mut self, stmts: &[Statement<'_>]) {
        for stmt in stmts {
            self.visit_stmt(stmt);
        }
    }

    fn visit_stmt(&mut self, stmt: &Statement<'_>) {
        match stmt {
            Statement::ImportDeclaration(imp) => {
                self.record_import(&imp.source.value);
                if let Some(specs) = &imp.specifiers {
                    for spec in specs {
                        match spec {
                            oxc_ast::ast::ImportDeclarationSpecifier::ImportSpecifier(s) => {
                                self.record_ident(&s.local.name);
                                self.record_ident(&s.imported.name());
                            }
                            oxc_ast::ast::ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                                self.record_ident(&s.local.name);
                            }
                            oxc_ast::ast::ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                                self.record_ident(&s.local.name);
                            }
                        }
                    }
                }
            }
            Statement::ExportNamedDeclaration(exp) => {
                for spec in &exp.specifiers {
                    self.record_ident(&spec.local.name());
                    self.record_ident(&spec.exported.name());
                }
            }
            Statement::ExportFromDeclaration(exp) => {
                self.record_import(&exp.source.value);
                for spec in &exp.specifiers {
                    self.record_ident(&spec.local.name());
                    self.record_ident(&spec.exported.name());
                }
            }
            Statement::ExportAllDeclaration(exp) => {
                self.record_import(&exp.source.value);
            }
            Statement::ExportDeclaration(exp) => {
                self.visit_decl(&exp.declaration);
            }
            Statement::ExportDefaultDeclaration(exp) => match &exp.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                    if let Some(id) = &f.id {
                        self.record_ident(&id.name);
                        self.record_fn_span(&id.name, f.span);
                    }
                    self.visit_function(f);
                }
                ExportDefaultDeclarationKind::ClassDeclaration(c) => {
                    if let Some(id) = &c.id {
                        self.record_ident(&id.name);
                    }
                    if let Some(h) = &c.heritage {
                        self.visit_expr(&h.expression);
                    }
                    self.visit_class_body(&c.body);
                }
                ExportDefaultDeclarationKind::TSInterfaceDeclaration(i) => {
                    self.record_ident(&i.id.name);
                }
                other => {
                    if let Some(expr) = other.as_expression() {
                        self.visit_expr(expr);
                    }
                }
            },
            Statement::BlockStatement(b) => self.visit_stmts(&b.body),
            Statement::ExpressionStatement(e) => self.visit_expr(&e.expression),
            Statement::ReturnStatement(r) => {
                if let Some(arg) = &r.argument {
                    self.visit_expr(arg);
                }
            }
            Statement::ThrowStatement(t) => self.visit_expr(&t.argument),
            Statement::IfStatement(i) => {
                self.visit_expr(&i.test);
                self.visit_stmt(&i.consequent);
                if let Some(alt) = &i.alternate {
                    self.visit_stmt(alt);
                }
            }
            Statement::SwitchStatement(s) => {
                self.visit_expr(&s.discriminant);
                for case in &s.cases {
                    if let Some(test) = &case.test {
                        self.visit_expr(test);
                    }
                    self.visit_stmts(&case.consequent);
                }
            }
            Statement::ForStatement(f) => {
                if let Some(init) = &f.init {
                    match init {
                        ForStatementInit::VariableDeclaration(v) => self.visit_var_decl(v),
                        _ => {
                            if let Some(expr) = init.as_expression() {
                                self.visit_expr(expr);
                            }
                        }
                    }
                }
                if let Some(test) = &f.test {
                    self.visit_expr(test);
                }
                if let Some(update) = &f.update {
                    self.visit_expr(update);
                }
                self.visit_stmt(&f.body);
            }
            Statement::ForInStatement(f) => {
                match &f.left {
                    ForStatementLeft::VariableDeclaration(v) => self.visit_var_decl(v),
                    _ => {
                        if let Some(target) = f.left.as_assignment_target() {
                            self.visit_assignment_target(target);
                        }
                    }
                }
                self.visit_expr(&f.right);
                self.visit_stmt(&f.body);
            }
            Statement::ForOfStatement(f) => {
                match &f.left {
                    ForStatementLeft::VariableDeclaration(v) => self.visit_var_decl(v),
                    _ => {
                        if let Some(target) = f.left.as_assignment_target() {
                            self.visit_assignment_target(target);
                        }
                    }
                }
                self.visit_expr(&f.right);
                self.visit_stmt(&f.body);
            }
            Statement::WhileStatement(w) => {
                self.visit_expr(&w.test);
                self.visit_stmt(&w.body);
            }
            Statement::DoWhileStatement(d) => {
                self.visit_stmt(&d.body);
                self.visit_expr(&d.test);
            }
            Statement::LabeledStatement(l) => self.visit_stmt(&l.body),
            Statement::WithStatement(w) => {
                self.visit_expr(&w.object);
                self.visit_stmt(&w.body);
            }
            Statement::TryStatement(t) => {
                self.visit_stmts(&t.block.body);
                if let Some(h) = &t.handler {
                    self.visit_stmts(&h.body.body);
                }
                if let Some(fin) = &t.finalizer {
                    self.visit_stmts(&fin.body);
                }
            }
            _ => {
                if let Some(decl) = stmt.as_declaration() {
                    self.visit_decl(decl);
                }
            }
        }
    }

    fn visit_decl(&mut self, decl: &Declaration<'_>) {
        match decl {
            Declaration::FunctionDeclaration(f) => {
                if let Some(id) = &f.id {
                    self.record_ident(&id.name);
                    self.record_fn_span(&id.name, f.span);
                }
                self.visit_function(f);
            }
            Declaration::ClassDeclaration(c) => {
                if let Some(id) = &c.id {
                    self.record_ident(&id.name);
                }
                if let Some(h) = &c.heritage {
                    self.visit_expr(&h.expression);
                }
                self.visit_class_body(&c.body);
            }
            Declaration::VariableDeclaration(v) => self.visit_var_decl(v),
            Declaration::TSNamespaceDeclaration(ns) => {
                self.record_ident(&ns.id.name);
                self.visit_ts_namespace_body(&ns.body);
            }
            Declaration::TSTypeAliasDeclaration(t) => {
                self.record_ident(&t.id.name);
                self.visit_ts_type(&t.type_annotation);
            }
            Declaration::TSInterfaceDeclaration(i) => {
                self.record_ident(&i.id.name);
                for h in &i.extends {
                    self.visit_ts_type_name(&h.type_name);
                }
            }
            Declaration::TSEnumDeclaration(e) => {
                self.record_ident(&e.id.name);
                for member in &e.body.members {
                    if let Some(init) = &member.initializer {
                        self.visit_expr(init);
                    }
                }
            }
            Declaration::TSImportEqualsDeclaration(imp) => {
                self.record_ident(&imp.id.name);
                if let oxc_ast::ast::TSModuleReference::ExternalModuleReference(ext) =
                    &imp.module_reference
                {
                    self.record_import(&ext.expression.value);
                }
            }
            _ => {}
        }
    }

    fn visit_ts_namespace_body(&mut self, body: &TSNamespaceDeclarationBody<'_>) {
        match body {
            TSNamespaceDeclarationBody::TSModuleBlock(b) => self.visit_stmts(&b.body),
            TSNamespaceDeclarationBody::TSNamespaceDeclaration(inner) => {
                self.record_ident(&inner.id.name);
                self.visit_ts_namespace_body(&inner.body);
            }
        }
    }

    fn visit_var_decl(&mut self, v: &oxc_ast::ast::VariableDeclaration<'_>) {
        for d in &v.declarations {
            if let Some(ann) = &d.type_annotation {
                self.visit_ts_type(&ann.type_annotation);
            }
            if let BindingPattern::BindingIdentifier(id) = &d.id {
                self.record_ident(&id.name);
                if let Some(init) = &d.init
                    && is_callable_expr(init)
                {
                    self.record_fn_span(&id.name, d.span);
                }
            } else if let BindingPattern::ObjectPattern(obj) = &d.id {
                let env_obj = d.init.as_ref().and_then(classify_env_object);
                for prop in &obj.properties {
                    if let Some(key) = property_key_name(&prop.key) {
                        self.record_ident(&key);
                        if let Some(is_hono) = env_obj {
                            self.record_env(&key, prop.span.start, is_hono);
                        }
                    }
                    if prop.computed
                        && let Some(e) = prop.key.as_expression()
                    {
                        self.visit_expr(e);
                    }
                    self.visit_binding_pattern(&prop.value);
                }
                if let Some(rest) = &obj.rest {
                    self.visit_binding_pattern(&rest.argument);
                }
            } else {
                self.visit_binding_pattern(&d.id);
            }
            if let Some(init) = &d.init {
                self.visit_expr(init);
            }
        }
    }

    fn visit_binding_pattern(&mut self, pat: &BindingPattern<'_>) {
        match pat {
            BindingPattern::BindingIdentifier(id) => self.record_ident(&id.name),
            BindingPattern::ObjectPattern(obj) => {
                for prop in &obj.properties {
                    if let Some(key) = property_key_name(&prop.key) {
                        self.record_ident(&key);
                    }
                    if prop.computed
                        && let Some(e) = prop.key.as_expression()
                    {
                        self.visit_expr(e);
                    }
                    self.visit_binding_pattern(&prop.value);
                }
                if let Some(rest) = &obj.rest {
                    self.visit_binding_pattern(&rest.argument);
                }
            }
            BindingPattern::ArrayPattern(arr) => {
                for el in arr.elements.iter().flatten() {
                    self.visit_binding_pattern(el);
                }
                if let Some(rest) = &arr.rest {
                    self.visit_binding_pattern(&rest.argument);
                }
            }
            BindingPattern::AssignmentPattern(a) => {
                self.visit_binding_pattern(&a.left);
                self.visit_expr(&a.right);
            }
        }
    }

    fn visit_function(&mut self, f: &oxc_ast::ast::Function<'_>) {
        for p in &f.params.items {
            if let Some(ann) = &p.type_annotation {
                self.visit_ts_type(&ann.type_annotation);
            }
            self.visit_binding_pattern(&p.pattern);
        }
        if let Some(ret) = &f.return_type {
            self.visit_ts_type(&ret.type_annotation);
        }
        if let Some(body) = &f.body {
            self.visit_stmts(&body.statements);
        }
    }

    fn visit_class_body(&mut self, body: &ClassBody<'_>) {
        for el in &body.body {
            match el {
                ClassElement::MethodDefinition(m) => {
                    if let Some(name) = property_key_name(&m.key) {
                        self.record_fn_span(&name, m.span);
                    }
                    self.visit_function(&m.value);
                }
                ClassElement::PropertyDefinition(p) => {
                    if let Some(ann) = &p.type_annotation {
                        self.visit_ts_type(&ann.type_annotation);
                    }
                    if let Some(val) = &p.value {
                        if is_callable_expr(val)
                            && let Some(name) = property_key_name(&p.key)
                        {
                            self.record_fn_span(&name, p.span);
                        }
                        self.visit_expr(val);
                    }
                }
                ClassElement::AccessorProperty(a) => {
                    if let Some(val) = &a.value {
                        self.visit_expr(val);
                    }
                }
                ClassElement::StaticBlock(b) => self.visit_stmts(&b.body),
                _ => {}
            }
        }
    }

    fn visit_member_expr(&mut self, m: &MemberExpression<'_>) {
        match m {
            MemberExpression::StaticMemberExpression(sm) => {
                if let Some(is_hono) = classify_env_object(&sm.object) {
                    self.record_env(&sm.property.name, sm.property.span.start, is_hono);
                }
                self.record_ident(&sm.property.name);
                self.visit_expr(&sm.object);
            }
            MemberExpression::ComputedMemberExpression(cm) => {
                if let Some(is_hono) = classify_env_object(&cm.object)
                    && let Expression::StringLiteral(s) = unwrap_ts_and_chain(&cm.expression)
                {
                    self.record_env(&s.value, s.span.start, is_hono);
                }
                self.visit_expr(&cm.object);
                self.visit_expr(&cm.expression);
            }
            MemberExpression::PrivateFieldExpression(pm) => {
                self.visit_expr(&pm.object);
            }
        }
    }

    fn visit_assignment_target(&mut self, target: &oxc_ast::ast::AssignmentTarget<'_>) {
        if let Some(m) = target.as_member_expression() {
            self.visit_member_expr(m);
        }
    }

    fn visit_ts_type_name(&mut self, name: &TSTypeName<'_>) {
        match name {
            TSTypeName::IdentifierReference(id) => self.record_ident(&id.name),
            TSTypeName::QualifiedName(q) => {
                self.visit_ts_type_name(&q.left);
                self.record_ident(&q.right.name);
            }
            TSTypeName::ThisExpression(_) => {}
        }
    }

    fn visit_ts_type(&mut self, ty: &TSType<'_>) {
        match ty {
            TSType::TSTypeReference(r) => {
                self.visit_ts_type_name(&r.type_name);
                if let Some(args) = &r.type_arguments {
                    for t in &args.params {
                        self.visit_ts_type(t);
                    }
                }
            }
            TSType::TSUnionType(u) => {
                for t in &u.types {
                    self.visit_ts_type(t);
                }
            }
            TSType::TSIntersectionType(i) => {
                for t in &i.types {
                    self.visit_ts_type(t);
                }
            }
            TSType::TSArrayType(a) => self.visit_ts_type(&a.element_type),
            TSType::TSParenthesizedType(p) => self.visit_ts_type(&p.type_annotation),
            _ => {}
        }
    }

    fn visit_jsx_child(&mut self, child: &JSXChild<'_>) {
        match child {
            JSXChild::Element(el) => {
                for attr in &el.opening_element.attributes {
                    if let JSXAttributeItem::Attribute(a) = attr {
                        if let Some(JSXAttributeValue::ExpressionContainer(ec)) = &a.value
                            && let Some(expr) = ec.expression.as_expression()
                        {
                            self.visit_expr(expr);
                        }
                    } else if let JSXAttributeItem::SpreadAttribute(s) = attr {
                        self.visit_expr(&s.argument);
                    }
                }
                for c in &el.children {
                    self.visit_jsx_child(c);
                }
            }
            JSXChild::Fragment(f) => {
                for c in &f.children {
                    self.visit_jsx_child(c);
                }
            }
            JSXChild::ExpressionContainer(ec) => {
                if let Some(expr) = ec.expression.as_expression() {
                    self.visit_expr(expr);
                }
            }
            JSXChild::Spread(s) => self.visit_expr(&s.expression),
            JSXChild::Text(_) => {}
        }
    }

    fn visit_expr(&mut self, expr: &Expression<'_>) {
        match expr {
            Expression::Identifier(id) => self.record_ident(&id.name),
            Expression::StaticMemberExpression(sm) => {
                if let Some(is_hono) = classify_env_object(&sm.object) {
                    self.record_env(&sm.property.name, sm.property.span.start, is_hono);
                }
                self.record_ident(&sm.property.name);
                self.visit_expr(&sm.object);
            }
            Expression::ComputedMemberExpression(cm) => {
                if let Some(is_hono) = classify_env_object(&cm.object)
                    && let Expression::StringLiteral(s) = unwrap_ts_and_chain(&cm.expression)
                {
                    self.record_env(&s.value, s.span.start, is_hono);
                }
                self.visit_expr(&cm.object);
                self.visit_expr(&cm.expression);
            }
            Expression::PrivateFieldExpression(pm) => self.visit_expr(&pm.object),
            Expression::ChainExpression(c) => match &c.expression {
                ChainElement::CallExpression(call) => self.visit_call(call),
                ChainElement::TSNonNullExpression(nn) => self.visit_expr(&nn.expression),
                ChainElement::StaticMemberExpression(sm) => {
                    if let Some(is_hono) = classify_env_object(&sm.object) {
                        self.record_env(&sm.property.name, sm.property.span.start, is_hono);
                    }
                    self.record_ident(&sm.property.name);
                    self.visit_expr(&sm.object);
                }
                ChainElement::ComputedMemberExpression(cm) => {
                    if let Some(is_hono) = classify_env_object(&cm.object)
                        && let Expression::StringLiteral(s) = unwrap_ts_and_chain(&cm.expression)
                    {
                        self.record_env(&s.value, s.span.start, is_hono);
                    }
                    self.visit_expr(&cm.object);
                    self.visit_expr(&cm.expression);
                }
                ChainElement::PrivateFieldExpression(pm) => self.visit_expr(&pm.object),
            },
            Expression::ImportExpression(imp) => {
                if let Expression::StringLiteral(s) = unwrap_ts_and_chain(&imp.source) {
                    self.record_import(&s.value);
                } else {
                    self.visit_expr(&imp.source);
                }
            }
            Expression::CallExpression(call) => self.visit_call(call),
            Expression::NewExpression(ne) => {
                self.visit_expr(&ne.callee);
                for arg in &ne.arguments {
                    if let Some(e) = arg.as_expression() {
                        self.visit_expr(e);
                    } else if let oxc_ast::ast::Argument::SpreadElement(s) = arg {
                        self.visit_expr(&s.argument);
                    }
                }
            }
            Expression::ArrowFunctionExpression(arrow) => {
                for p in &arrow.params.items {
                    if let Some(ann) = &p.type_annotation {
                        self.visit_ts_type(&ann.type_annotation);
                    }
                    self.visit_binding_pattern(&p.pattern);
                }
                if let Some(ret) = &arrow.return_type {
                    self.visit_ts_type(&ret.type_annotation);
                }
                match &arrow.body {
                    oxc_ast::ast::ArrowFunctionBody::FunctionBody(b) => {
                        self.visit_stmts(&b.statements);
                    }
                    other => {
                        if let Some(e) = other.as_expression() {
                            self.visit_expr(e);
                        }
                    }
                }
            }
            Expression::FunctionExpression(f) => {
                if let Some(id) = &f.id {
                    self.record_ident(&id.name);
                }
                self.visit_function(f);
            }
            Expression::ClassExpression(c) => {
                if let Some(id) = &c.id {
                    self.record_ident(&id.name);
                }
                if let Some(h) = &c.heritage {
                    self.visit_expr(&h.expression);
                }
                self.visit_class_body(&c.body);
            }
            Expression::ObjectExpression(obj) => {
                for prop in &obj.properties {
                    match prop {
                        ObjectPropertyKind::ObjectProperty(p) => {
                            if is_callable_expr(&p.value)
                                && let Some(name) = property_key_name(&p.key)
                            {
                                self.record_fn_span(&name, p.span);
                            }
                            if p.computed
                                && let Some(e) = p.key.as_expression()
                            {
                                self.visit_expr(e);
                            }
                            self.visit_expr(&p.value);
                        }
                        ObjectPropertyKind::SpreadProperty(s) => self.visit_expr(&s.argument),
                    }
                }
            }
            Expression::ArrayExpression(arr) => {
                for el in &arr.elements {
                    if let Some(e) = el.as_expression() {
                        self.visit_expr(e);
                    } else if let oxc_ast::ast::ArrayExpressionElement::SpreadElement(s) = el {
                        self.visit_expr(&s.argument);
                    }
                }
            }
            Expression::TemplateLiteral(tpl) => {
                for e in &tpl.expressions {
                    self.visit_expr(e);
                }
            }
            Expression::TaggedTemplateExpression(t) => {
                self.visit_expr(&t.tag);
                for e in &t.quasi.expressions {
                    self.visit_expr(e);
                }
            }
            Expression::AssignmentExpression(a) => {
                self.visit_assignment_target(&a.left);
                self.visit_expr(&a.right);
            }
            Expression::BinaryExpression(b) => {
                self.visit_expr(&b.left);
                self.visit_expr(&b.right);
            }
            Expression::LogicalExpression(l) => {
                self.visit_expr(&l.left);
                self.visit_expr(&l.right);
            }
            Expression::ConditionalExpression(c) => {
                self.visit_expr(&c.test);
                self.visit_expr(&c.consequent);
                self.visit_expr(&c.alternate);
            }
            Expression::SequenceExpression(s) => {
                for e in &s.expressions {
                    self.visit_expr(e);
                }
            }
            Expression::UnaryExpression(u) => self.visit_expr(&u.argument),
            Expression::UpdateExpression(u) => {
                if let Some(m) = u.argument.as_member_expression() {
                    self.visit_member_expr(m);
                }
            }
            Expression::AwaitExpression(a) => self.visit_expr(&a.argument),
            Expression::YieldExpression(y) => {
                if let Some(arg) = &y.argument {
                    self.visit_expr(arg);
                }
            }
            Expression::ParenthesizedExpression(p) => self.visit_expr(&p.expression),
            Expression::TSAsExpression(e) => {
                self.visit_expr(&e.expression);
                self.visit_ts_type(&e.type_annotation);
            }
            Expression::TSSatisfiesExpression(e) => {
                self.visit_expr(&e.expression);
                self.visit_ts_type(&e.type_annotation);
            }
            Expression::TSTypeAssertion(e) => {
                self.visit_expr(&e.expression);
                self.visit_ts_type(&e.type_annotation);
            }
            Expression::TSNonNullExpression(e) => self.visit_expr(&e.expression),
            Expression::JSXElement(el) => {
                for attr in &el.opening_element.attributes {
                    if let JSXAttributeItem::Attribute(a) = attr {
                        if let Some(JSXAttributeValue::ExpressionContainer(ec)) = &a.value
                            && let Some(e) = ec.expression.as_expression()
                        {
                            self.visit_expr(e);
                        }
                    } else if let JSXAttributeItem::SpreadAttribute(s) = attr {
                        self.visit_expr(&s.argument);
                    }
                }
                for c in &el.children {
                    self.visit_jsx_child(c);
                }
            }
            Expression::JSXFragment(f) => {
                for c in &f.children {
                    self.visit_jsx_child(c);
                }
            }
            _ => {}
        }
    }

    fn visit_call(&mut self, call: &oxc_ast::ast::CallExpression<'_>) {
        if let Expression::Identifier(id) = unwrap_ts_and_chain(&call.callee)
            && id.name == "require"
            && let Some(first) = call.arguments.first().and_then(|a| a.as_expression())
            && let Expression::StringLiteral(s) = unwrap_ts_and_chain(first)
        {
            self.record_import(&s.value);
        }
        self.visit_expr(&call.callee);
        for arg in &call.arguments {
            if let Some(e) = arg.as_expression() {
                self.visit_expr(e);
            } else if let oxc_ast::ast::Argument::SpreadElement(s) = arg {
                self.visit_expr(&s.argument);
            }
        }
    }
}

/// Parse a JS/TS/JSX/TSX file once via `oxc_parser` into a cacheable summary.
/// Returns `None` for `.vue` / unsupported extensions or when `oxc_parser` emits diagnostics.
pub fn parse_oxc_summary(source: &str, path: &str) -> Option<OxcFileSummary> {
    if path.ends_with(".vue") {
        return None;
    }
    let source_type = match SourceType::from_path(path) {
        Ok(st) => st,
        Err(_) => {
            let ext = path.rsplit('.').next().unwrap_or("");
            if !matches!(ext, "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts") {
                return None;
            }
            SourceType::tsx()
        }
    };
    let newlines: Vec<usize> = source.match_indices('\n').map(|(i, _)| i).collect();
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, source, source_type).parse();
    if !ret.diagnostics.is_empty() {
        return None;
    }
    let mut walker = SummaryWalker::new(&newlines);
    walker.visit_stmts(&ret.program.body);
    walker
        .env_hits
        .sort_by(|a, b| a.line.cmp(&b.line).then(a.key.cmp(&b.key)).then(a.is_hono.cmp(&b.is_hono)));
    walker.env_hits.dedup();
    walker.fn_spans.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    Some(OxcFileSummary {
        imports: walker.imports,
        env_hits: walker.env_hits,
        fn_spans: walker.fn_spans,
        has_create_server_call: walker.has_create_server_call,
        has_trpc_ident: walker.has_trpc_ident,
        has_mcp_ident: walker.has_mcp_ident,
    })
}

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

fn is_callable_wrapper_callee(callee: &Expression<'_>) -> bool {
    match unwrap_ts_expr(callee) {
        Expression::Identifier(id) => matches!(id.name.as_str(), "memo" | "forwardRef"),
        Expression::StaticMemberExpression(m) => {
            matches!(m.property.name.as_str(), "memo" | "forwardRef")
        }
        _ => false,
    }
}

fn extract_callable_body_stmts<'a>(expr: &'a Expression<'a>) -> Option<&'a [Statement<'a>]> {
    match unwrap_ts_expr(expr) {
        Expression::ArrowFunctionExpression(arrow) => {
            if let oxc_ast::ast::ArrowFunctionBody::FunctionBody(body) = &arrow.body {
                Some(&body.statements)
            } else {
                None
            }
        }
        Expression::FunctionExpression(f) => f.body.as_deref().map(|b| b.statements.as_slice()),
        Expression::CallExpression(call) if is_callable_wrapper_callee(&call.callee) => {
            let arg_expr = call.arguments.first()?.as_expression()?;
            extract_callable_body_stmts(arg_expr)
        }
        _ => None,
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
        && is_callable_wrapper_callee(&call.callee)
        && let Some(first) = call.arguments.first()
        && let Some(arg_expr) = first.as_expression()
    {
        return is_callable_expr(arg_expr);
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
    exported: bool,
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
                    if kind == "component"
                        && let Some(stmts) = extract_callable_body_stmts(init)
                    {
                        push_component_body(stmts, newlines, items);
                    }
                } else if is_using
                    || (var_decl.kind == VariableDeclarationKind::Const && (exported || is_upper_const(&name)))
                {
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
                push_decl(&exp.declaration, route_path, true, &newlines, &mut items);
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
                    push_decl(decl, route_path, false, &newlines, &mut items);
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

    #[test]
    fn wrapped_components_emit_inner_hooks_and_handlers() {
        let lines = vec![
            "export const MemoCard = memo((props: Props) => {".to_string(),
            "  const useLocal = () => 1;".to_string(),
            "  function onSave() { return useLocal(); }".to_string(),
            "  return <div />;".to_string(),
            "});".to_string(),
            "export const Input = forwardRef(function InputInner(props: Props, ref) {".to_string(),
            "  const onFocus = () => {};".to_string(),
            "  return <input ref={ref} />;".to_string(),
            "});".to_string(),
            "export const Both = React.memo(forwardRef((props: Props, ref) => {".to_string(),
            "  const onBlur = () => {};".to_string(),
            "  return <div ref={ref} />;".to_string(),
            "}));".to_string(),
        ];
        let items = outline_ts_with_oxc_path(&lines, "", "Card.tsx").expect("valid tsx");
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        for expected in ["MemoCard", "useLocal", "onSave", "Input", "onFocus", "Both", "onBlur"] {
            assert!(names.contains(&expected), "missing {expected} in {names:?}");
        }
    }

    #[test]
    fn parse_oxc_summary_collects_imports_env_spans_and_markers() {
        let src = r#"
// import express from "express";
// const fake = process.env.FAKE_COMMENT;
import { Hono } from "hono";
export { router } from "./sub";
export * from "@trpc/server";
const dyn = () => import("fastify");
const http = require("node:http");
const s = "import 'koa'; process.env.FAKE_STR";
const a = process.env.A;
const b = process.env?.["B"];
const c = import.meta.env.C;
const d = (process.env as any).D;
const { E, F: f = "1" } = process.env;
export function handle(ctx: { env: any }) {
    return ctx.env.NOT_HONO;
}
export const route = (c: any) => c.env.G;
export class Svc {
    run() {
        return http.createServer();
    }
}
export type R = TRPCRouterRecord;
const srv = new McpServer();
"#;
        let summary = parse_oxc_summary(src, "app.ts").expect("valid ts");
        for pkg in ["hono", "./sub", "@trpc/server", "fastify", "node:http"] {
            assert!(summary.imports.iter().any(|i| i == pkg), "missing {pkg} in {:?}", summary.imports);
        }
        assert!(!summary.imports.iter().any(|i| i == "express" || i == "koa"), "{:?}", summary.imports);

        let keys: Vec<(&str, bool)> = summary.env_hits.iter().map(|h| (h.key.as_str(), h.is_hono)).collect();
        for expected in [("A", false), ("B", false), ("C", false), ("D", false), ("E", false), ("F", false), ("G", true)] {
            assert!(keys.contains(&expected), "missing {expected:?} in {keys:?}");
        }
        assert!(!keys.iter().any(|(k, _)| *k == "FAKE_COMMENT" || *k == "FAKE_STR"), "{keys:?}");

        let span_names: Vec<&str> = summary.fn_spans.iter().map(|s| s.2.as_str()).collect();
        for expected in ["dyn", "handle", "route", "run"] {
            assert!(span_names.contains(&expected), "missing span {expected} in {span_names:?}");
        }
        assert!(summary.has_create_server_call);
        assert!(summary.has_trpc_ident);
        assert!(summary.has_mcp_ident);
        assert!(parse_oxc_summary("export const x = 1;", "Comp.vue").is_none());
    }

    #[test]
    fn parse_oxc_summary_rejects_lowercase_env_and_handles_members_spreads_fields() {
        let src = r#"
import * as sdk from "@modelcontextprotocol/sdk/server/mcp.js";
import * as trpc from "@trpc/server";
const { createServer: mk } = require("node:http");
const bad1 = c.env.db;
const bad2 = import.meta.env.ssr;
const bad3 = process.env.toString;
const bad4 = process.env._;
const ok = mk(...[process.env.SPREAD_KEY]);
const t = trpc.initTRPC.create();
const s = new sdk.McpServer();
class Api {
    fetchUsers = async () => fetch("/api/users");
}
export { bad1, bad2, bad3, bad4, ok, t, s, Api };
"#;
        let summary = parse_oxc_summary(src, "edge.ts").expect("valid ts");
        let keys: Vec<&str> = summary.env_hits.iter().map(|h| h.key.as_str()).collect();
        assert_eq!(keys, vec!["SPREAD_KEY"], "{keys:?}");
        assert!(summary.has_create_server_call);
        assert!(summary.has_trpc_ident);
        assert!(summary.has_mcp_ident);
        assert!(summary.fn_spans.iter().any(|s| s.2 == "fetchUsers"), "{:?}", summary.fn_spans);
    }

    #[test]
    fn exported_const_objects_are_outlined_but_local_lowercase_consts_are_not() {
        let lines = vec![
            "export const authOptions: NextAuthOptions = { providers: [] };".to_string(),
            "export const siteConfig = { name: 'codemap' };".to_string(),
            "const localObj = { a: 1 };".to_string(),
            "const MAX_RETRIES = 3;".to_string(),
        ];
        let items = outline_ts_with_oxc_path(&lines, "", "auth.ts").expect("valid ts");
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert!(names.contains(&"authOptions"), "{names:?}");
        assert!(names.contains(&"siteConfig"), "{names:?}");
        assert!(names.contains(&"MAX_RETRIES"), "{names:?}");
        assert!(!names.contains(&"localObj"), "{names:?}");
    }

    #[test]
    fn array_map_callback_is_not_classified_as_callable_fn() {
        let lines = vec![
            "export const ids = users.map((u) => u.id);".to_string(),
            "export const Card = React.memo(() => null);".to_string(),
        ];
        let items = outline_ts_with_oxc_path(&lines, "", "view.tsx").expect("valid tsx");
        let ids = items.iter().find(|i| i.name == "ids").expect("ids outlined");
        assert_eq!(ids.kind, "const");
        let card = items.iter().find(|i| i.name == "Card").expect("Card outlined");
        assert_eq!(card.kind, "component");
    }
}
