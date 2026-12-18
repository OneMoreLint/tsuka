use std::collections::BTreeSet;

use tsrs_ast::{self as ast, Kind, ModifierFlags, Node, SourceFile};
use tsrs_core::P;

use super::{
    Extractor, KEYED_COLLECTIONS, contains_ascii_ci, directives, literal, member_or_ident, node_end, node_pos,
    own_params, single_var_statement, source_text, static_member_names, token_pos_in,
};
use crate::facts::{MethodOwner, Stub, SymbolKey};

const ROUTE_EXPORTS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

pub(super) enum StubOwner {
    Free,
    Method { class: P<Node>, key: SymbolKey, inherited: bool },
}

impl Extractor<'_> {
    /// Records functions and class methods whose whole body is an empty or constant stub and that carry comments
    /// nearby (the rule decides whether any comment calls it a placeholder).
    pub(super) fn stub(&mut self, declaration: P<Node>, function: P<Node>, owner: StubOwner) {
        if ast::is_deprecated_declaration(declaration)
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
        let Some(key) = self.decl_key(declaration) else {
            return;
        };
        let comment_anchor = single_var_statement(declaration).unwrap_or(declaration);
        let text = self.file.text();
        let comments = collect_function_comments(self.file, comment_anchor, body);
        let owner = match owner {
            StubOwner::Free => None,
            StubOwner::Method { class, key, inherited } => {
                Some(MethodOwner { class: key, inherited, class_comments: leading_comments(text, class) })
            }
        };
        let has_class_comments = owner.as_ref().is_some_and(|o| !o.class_comments.is_empty());
        if comments.is_empty() && !has_class_comments {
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
            at: self.name_loc(declaration),
            owner,
            returns,
            unused_params,
            param_count: params.len(),
            comments,
            is_default_or_route_export,
        });
    }

    /// Returns `Some(summary)` when `body` is empty (`Some(None)`) or returns a constant/empty container
    /// (`Some(Some(text))`) after optional logging, `void param`, or simulated `setTimeout` sleep.
    fn constant_stub_return(&mut self, body: P<Node>) -> Option<Option<String>> {
        if body.kind() != Kind::Block {
            return self.const_value_summary(body, 0).map(Some);
        }
        let mut returned: Option<Option<String>> = None;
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
                        Some(expr) => Some(self.const_value_summary(expr, 0)?),
                        None => None,
                    });
                }
                _ => return None,
            }
        }
        Some(returned.flatten())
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
                    && KEYED_COLLECTIONS.contains(&callee.text())
                    && node.arguments().is_empty()
                {
                    Some(format!("new {}()", callee.text()))
                } else {
                    None
                }
            }
            Kind::CallExpression => {
                if node.expression().and_then(static_member_names) == Some(("Promise", "resolve")) {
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
    let Some(owner) = callee.expression().and_then(member_or_ident).map(|name| name.text()) else {
        return false;
    };
    owner.eq_ignore_ascii_case("console") || owner.eq_ignore_ascii_case("log") || contains_ascii_ci(owner, b"logger")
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

fn leading_comments(text: &'static str, node: P<Node>) -> Vec<String> {
    tsrs_scanner::get_leading_comment_ranges(text, node_pos(node))
        .filter_map(|range| clean_comment(text.get(range.pos() as usize..range.end() as usize)?))
        .collect()
}

fn collect_function_comments(file: P<SourceFile>, anchor: P<Node>, body: P<Node>) -> Vec<String> {
    let text = file.text();
    let mut ranges = BTreeSet::new();
    for range in tsrs_scanner::get_leading_comment_ranges(text, node_pos(anchor)) {
        ranges.insert((range.pos(), range.end()));
    }
    let body_open = token_pos_in(file, body);
    let body_end = node_end(body);
    if body.kind() == Kind::Block {
        if text.as_bytes().get(body_open as usize) == Some(&b'{') {
            push_comments_in(text, body_open + 1, body_open, body_end, &mut ranges);
        }
        for &stmt in body.statements() {
            collect_node_comments_in(file, stmt, body_open, body_end, &mut ranges);
            push_comments_in(text, node_end(stmt), body_open, body_end, &mut ranges);
        }
    } else {
        collect_node_comments_in(file, body, node_pos(body), body_end, &mut ranges);
    }
    for range in tsrs_scanner::get_trailing_comment_ranges(text, body_end) {
        ranges.insert((range.pos(), range.end()));
    }
    let anchor_end = node_end(anchor);
    if anchor_end != body_end {
        for range in tsrs_scanner::get_trailing_comment_ranges(text, anchor_end) {
            ranges.insert((range.pos(), range.end()));
        }
    }
    ranges.into_iter().filter_map(|(pos, end)| text.get(pos as usize..end as usize).and_then(clean_comment)).collect()
}

fn push_comments_in(text: &'static str, pos: u32, min_pos: u32, max_end: u32, ranges: &mut BTreeSet<(u32, u32)>) {
    for range in
        tsrs_scanner::get_trailing_comment_ranges(text, pos).chain(tsrs_scanner::get_leading_comment_ranges(text, pos))
    {
        if range.pos() >= min_pos && range.end() <= max_end {
            ranges.insert((range.pos(), range.end()));
        }
    }
}

fn collect_node_comments_in(
    file: P<SourceFile>,
    node: P<Node>,
    min_pos: u32,
    max_end: u32,
    ranges: &mut BTreeSet<(u32, u32)>,
) {
    let text = file.text();
    push_comments_in(text, node_pos(node), min_pos, max_end, ranges);
    if matches!(node.kind(), Kind::ObjectLiteralExpression | Kind::ArrayLiteralExpression) {
        let open = token_pos_in(file, node);
        if matches!(text.as_bytes().get(open as usize), Some(b'{' | b'[')) {
            push_comments_in(text, open + 1, min_pos, max_end, ranges);
        }
    }
    node.for_each_child(&mut |child| {
        collect_node_comments_in(file, child, min_pos, max_end, ranges);
        false
    });
}

fn clean_comment(raw: &str) -> Option<String> {
    let body = if let Some(rest) = raw.strip_prefix("//") {
        rest.trim().to_owned()
    } else {
        let inner = raw.strip_prefix("/*").unwrap_or(raw);
        let inner = inner.strip_suffix("*/").unwrap_or(inner);
        inner
            .lines()
            .map(|line| line.trim().trim_start_matches('*').trim())
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    (!body.is_empty() && !directives::is_directive(&body)).then_some(body)
}

#[cfg(test)]
mod tests {
    use super::clean_comment;

    #[test]
    fn strips_single_block_delimiters_and_skips_directives() {
        assert_eq!(clean_comment("// TODO: wire up").as_deref(), Some("TODO: wire up"));
        assert_eq!(clean_comment("/** TODO */").as_deref(), Some("TODO"));
        assert_eq!(clean_comment("/*/* nested */").as_deref(), Some("/* nested"));
        assert_eq!(clean_comment("/**/"), None);
        assert_eq!(clean_comment("// tsuka-ignore[fake-implementation]: ok"), None);
        assert_eq!(clean_comment("// tsuka-ignored for now").as_deref(), Some("tsuka-ignored for now"));
    }
}
