use tsrs_ast::{self as ast, Kind, ModifierFlags, Node};
use tsrs_core::P;

use super::{Extractor, key_of_declaration, literal, location, own_params, source_file_of, source_text};
use crate::facts::{Stub, SymbolKey};

const ROUTE_EXPORTS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

pub(super) enum StubOwner {
    Free,
    Method { class: P<Node>, key: SymbolKey, inherited: bool },
}

// korsai-ignore[impl-away-from-type]: this module adds the extractor's methods for one topic
impl Extractor<'_> {
    /// Records functions and class methods whose whole body is an empty or constant stub and that carry comments
    /// nearby (the rule decides whether any comment calls it a placeholder).
    pub(super) fn stub(&mut self, declaration: P<Node>, function: P<Node>, owner: StubOwner) {
        if !self.is_production()
            || ast::is_deprecated_declaration(declaration)
            || ast::has_syntactic_modifier(declaration, ModifierFlags::Abstract)
            || ast::has_syntactic_modifier(declaration, ModifierFlags::Ambient)
        {
            return;
        }
        let Some(body) = function.body() else {
            return;
        };
        let Some(returns) = self.constant_stub_return(body) else {
            return;
        };
        let Some(key) = key_of_declaration(self.root, declaration) else {
            return;
        };
        let comment_anchor = comment_anchor(declaration);
        let comments = collect_function_comments(comment_anchor, body);
        let (owner_class, inherited, class_comments) = match owner {
            StubOwner::Free => (None, false, Vec::new()),
            StubOwner::Method { class, key, inherited } => (Some(key), inherited, leading_comments(class)),
        };
        if comments.is_empty() && class_comments.is_empty() {
            return;
        }
        let params = own_params(function);
        let unused_params: Vec<String> = params
            .iter()
            .filter_map(|&param| {
                param.name().filter(|name| name.kind() == Kind::Identifier).map(|name| name.text().to_owned())
            })
            .collect();
        let is_default_or_route_export = ast::has_syntactic_modifier(declaration, ModifierFlags::Default)
            || (ast::has_syntactic_modifier(comment_anchor, ModifierFlags::Export)
                && ROUTE_EXPORTS.contains(&key.name.as_str()));
        self.facts.stubs.push(Stub {
            key,
            at: location(self.root, declaration.name().unwrap_or(declaration)),
            owner_class,
            inherited,
            returns,
            unused_params,
            param_count: params.len(),
            comments,
            class_comments,
            is_default_or_route_export,
        });
    }

    /// Returns `Some(summary)` when `body` is empty or returns a constant/empty container (after optional
    /// logging, `void param`, or simulated `setTimeout` sleep).
    fn constant_stub_return(&mut self, body: P<Node>) -> Option<String> {
        if body.kind() != Kind::Block {
            return self.const_value_summary(body, 0);
        }
        let mut returned: Option<String> = None;
        for &stmt in body.statements() {
            if returned.is_some() {
                return None;
            }
            match stmt.kind() {
                Kind::EmptyStatement => {}
                Kind::ExpressionStatement => {
                    let expr = stmt.expression()?;
                    if !is_ignorable_stub_statement(expr) {
                        return None;
                    }
                }
                Kind::ReturnStatement => {
                    returned = Some(match stmt.expression() {
                        Some(expr) => self.const_value_summary(expr, 0)?,
                        None => String::new(),
                    });
                }
                _ => return None,
            }
        }
        Some(returned.unwrap_or_default())
    }

    fn const_value_summary(&mut self, node: P<Node>, depth: u32) -> Option<String> {
        if depth > 4 {
            return None;
        }
        let node = ast::skip_parentheses(node);
        if let Some(lit) = literal(node) {
            return Some(lit);
        }
        match node.kind() {
            Kind::Identifier if node.text() == "undefined" => Some("undefined".to_owned()),
            Kind::Identifier | Kind::PropertyAccessExpression => {
                self.resolve(node).and_then(|sym| self.constant_key(sym)).map(|_| source_text(node).to_owned())
            }
            Kind::AsExpression | Kind::SatisfiesExpression => {
                node.expression().and_then(|expr| self.const_value_summary(expr, depth + 1))
            }
            Kind::ArrayLiteralExpression => {
                let elements = node.as_array_literal_expression().elements.nodes();
                if elements
                    .iter()
                    .all(|&el| el.kind() != Kind::SpreadElement && self.const_value_summary(el, depth + 1).is_some())
                {
                    Some(if elements.is_empty() { "[]".to_owned() } else { source_text(node).to_owned() })
                } else {
                    None
                }
            }
            Kind::ObjectLiteralExpression => {
                let props = node.as_object_literal_expression().properties.nodes();
                if props.iter().all(|&prop| {
                    prop.kind() == Kind::PropertyAssignment
                        && prop.initializer().is_some_and(|v| self.const_value_summary(v, depth + 1).is_some())
                }) {
                    Some(if props.is_empty() { "{}".to_owned() } else { source_text(node).to_owned() })
                } else {
                    None
                }
            }
            Kind::NewExpression => {
                let callee = node.expression().map(ast::skip_parentheses)?;
                if callee.kind() == Kind::Identifier
                    && matches!(callee.text(), "Map" | "Set" | "WeakMap" | "WeakSet")
                    && node.arguments().is_empty()
                {
                    Some(format!("new {}()", callee.text()))
                } else {
                    None
                }
            }
            Kind::CallExpression => {
                let callee = node.expression().map(ast::skip_parentheses)?;
                if callee.kind() == Kind::PropertyAccessExpression
                    && callee
                        .expression()
                        .map(ast::skip_parentheses)
                        .is_some_and(|obj| obj.kind() == Kind::Identifier && obj.text() == "Promise")
                    && callee.name().is_some_and(|name| name.text() == "resolve")
                {
                    match node.arguments() {
                        [] => Some("Promise.resolve()".to_owned()),
                        [only] => {
                            let inner = self.const_value_summary(*only, depth + 1)?;
                            Some(format!("Promise.resolve({inner})"))
                        }
                        _ => None,
                    }
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

/// Statements that a stub body may run before returning a constant: logging (`console.*`, `logger.*`),
/// `void param`, or a simulated `await new Promise((r) => setTimeout(r, ...))`.
fn is_ignorable_stub_statement(expr: P<Node>) -> bool {
    let expr = ast::skip_parentheses(expr);
    match expr.kind() {
        Kind::VoidExpression => {
            expr.expression().map(ast::skip_parentheses).is_some_and(|e| e.kind() == Kind::Identifier)
        }
        Kind::AwaitExpression => expr.expression().is_some_and(is_simulated_delay),
        Kind::CallExpression => is_logging_call(expr),
        _ => false,
    }
}

fn is_logging_call(call: P<Node>) -> bool {
    let Some(callee) = call.expression().map(ast::skip_parentheses) else {
        return false;
    };
    if callee.kind() != Kind::PropertyAccessExpression {
        return false;
    }
    let Some(method) = callee.name().map(|name| name.text()) else {
        return false;
    };
    if !matches!(method, "log" | "info" | "warn" | "debug" | "trace" | "error") {
        return false;
    }
    let Some(receiver) = callee.expression().map(ast::skip_parentheses) else {
        return false;
    };
    let owner = match receiver.kind() {
        Kind::Identifier => Some(receiver.text()),
        Kind::PropertyAccessExpression => receiver.name().map(|name| name.text()),
        _ => None,
    };
    owner.is_some_and(|name| {
        let lower = name.to_ascii_lowercase();
        lower == "console" || lower == "log" || lower.contains("logger")
    })
}

fn is_simulated_delay(expr: P<Node>) -> bool {
    let expr = ast::skip_parentheses(expr);
    expr.kind() == Kind::NewExpression
        && expr
            .expression()
            .map(ast::skip_parentheses)
            .is_some_and(|callee| callee.kind() == Kind::Identifier && callee.text() == "Promise")
        && source_text(expr).contains("setTimeout")
}

/// For `export const foo = () => ...`, comments live above the enclosing `VariableStatement`.
fn comment_anchor(declaration: P<Node>) -> P<Node> {
    if declaration.kind() == Kind::VariableDeclaration
        && let Some(list) = declaration.parent().filter(|p| p.kind() == Kind::VariableDeclarationList)
        && list.as_variable_declaration_list().declarations.nodes().len() == 1
        && let Some(stmt) = list.parent().filter(|p| p.kind() == Kind::VariableStatement)
    {
        return stmt;
    }
    declaration
}

fn leading_comments(node: P<Node>) -> Vec<String> {
    let file = source_file_of(node);
    let text = file.text();
    let pos = node.pos().expect_source("parsed nodes have source positions");
    tsrs_scanner::get_leading_comment_ranges(text, pos)
        .filter_map(|range| clean_comment(text.get(range.pos() as usize..range.end() as usize)?))
        .collect()
}

fn collect_function_comments(anchor: P<Node>, body: P<Node>) -> Vec<String> {
    let file = source_file_of(anchor);
    let text = file.text();
    let mut out = leading_comments(anchor);
    // Comments inside the body: scan raw comment spans between `body`'s token start and end.
    let body_start =
        tsrs_scanner::skip_trivia(text, body.pos().expect_source("parsed nodes have source positions")) as usize;
    let body_end = (body.end().expect_source("parsed nodes have source positions") as usize).min(text.len());
    if let Some(slice) = text.get(body_start..body_end) {
        extract_comments_in_slice(slice, &mut out);
    }
    // Trailing comment on the closing line of the anchor.
    for range in tsrs_scanner::get_trailing_comment_ranges(text, body_end as u32) {
        if let Some(clean) = text.get(range.pos() as usize..range.end() as usize).and_then(clean_comment) {
            out.push(clean);
        }
    }
    out
}

fn extract_comments_in_slice(slice: &str, out: &mut Vec<String>) {
    let bytes = slice.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' | b'`' => {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i = (i + 1).min(bytes.len());
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                let start = i;
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                if let Some(clean) = slice.get(start..i).and_then(clean_comment) {
                    out.push(clean);
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let start = i;
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                let end = (i + 2).min(bytes.len());
                if let Some(clean) = slice.get(start..end).and_then(clean_comment) {
                    out.push(clean);
                }
                i = end;
            }
            _ => i += 1,
        }
    }
}

fn clean_comment(raw: &str) -> Option<String> {
    let body = if let Some(rest) = raw.strip_prefix("//") {
        rest.trim().to_owned()
    } else {
        raw.trim_start_matches("/*")
            .trim_end_matches("*/")
            .lines()
            .map(|line| line.trim().trim_start_matches('*').trim())
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    (!body.is_empty() && !body.starts_with("tsuka-ignore")).then_some(body)
}
