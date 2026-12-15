use std::collections::BTreeMap;

use tsrs_ast::{self as ast, Kind, Node};
use tsrs_core::P;

use super::{Extractor, key_of_declaration, location, source_text, string_literal};
use crate::facts::{ErrorTextCheck, SymbolKey, TextMatchMethod, ThrownError};

impl Extractor<'_> {
    pub(super) fn throw_statement(&mut self, stmt: P<Node>) {
        if self.facts.test || self.facts.support || self.facts.generated {
            return;
        }
        let expr = stmt.as_throw_statement().expression();
        if let Some(thrown) = self.extract_thrown(expr, stmt) {
            self.facts.thrown_errors.push(thrown);
        }
    }

    pub(super) fn promise_reject_call(&mut self, call: P<Node>) {
        if self.facts.test || self.facts.support || self.facts.generated {
            return;
        }
        let Some(callee) = call.expression().map(ast::skip_parentheses) else {
            return;
        };
        if callee.kind() == Kind::PropertyAccessExpression
            && callee
                .expression()
                .map(ast::skip_parentheses)
                .is_some_and(|obj| obj.kind() == Kind::Identifier && obj.text() == "Promise")
            && callee.name().is_some_and(|name| name.text() == "reject")
            && let Some(&first) = call.arguments().first()
            && let Some(thrown) = self.extract_thrown(first, call)
        {
            self.facts.thrown_errors.push(thrown);
        }
    }

    pub(super) fn try_statement(&mut self, try_stmt: P<Node>) {
        if self.facts.test || self.facts.support || self.facts.generated {
            return;
        }
        let data = try_stmt.as_try_statement();
        let Some(catch) = data.catch_clause else {
            return;
        };
        let catch_data = catch.as_catch_clause();
        let Some(var_decl) = catch_data.variable_declaration else {
            return;
        };
        let Some(param_key) = key_of_declaration(self.root, var_decl) else {
            return;
        };
        let mut try_callees = Vec::new();
        let mut inline_throws = Vec::new();
        self.collect_try_sources(data.try_block, &mut try_callees, &mut inline_throws);
        try_callees.sort();
        try_callees.dedup();
        if try_callees.is_empty() && inline_throws.is_empty() {
            return;
        }
        self.scan_catch_body(param_key, catch_data.block, &try_callees, &inline_throws);
    }

    /// Handles `someCall().catch((e) => { if (e.message.includes("...")) ... })`.
    pub(super) fn dot_catch_call(&mut self, call: P<Node>) {
        if self.facts.test || self.facts.support || self.facts.generated {
            return;
        }
        let Some(callee) = call.expression().map(ast::skip_parentheses) else {
            return;
        };
        if callee.kind() != Kind::PropertyAccessExpression || !callee.name().is_some_and(|name| name.text() == "catch")
        {
            return;
        }
        let Some(receiver) = callee.expression() else {
            return;
        };
        let Some(&handler) = call.arguments().first() else {
            return;
        };
        let handler = ast::skip_parentheses(handler);
        if !matches!(handler.kind(), Kind::ArrowFunction | Kind::FunctionExpression) {
            return;
        }
        let Some(&param) = handler.parameters().first() else {
            return;
        };
        let Some(param_key) = key_of_declaration(self.root, param) else {
            return;
        };
        let Some(body) = handler.body() else {
            return;
        };
        let mut try_callees = Vec::new();
        let mut inline_throws = Vec::new();
        self.collect_try_sources(receiver, &mut try_callees, &mut inline_throws);
        try_callees.sort();
        try_callees.dedup();
        if try_callees.is_empty() && inline_throws.is_empty() {
            return;
        }
        self.scan_catch_body(param_key, body, &try_callees, &inline_throws);
    }

    fn extract_thrown(&mut self, expr: P<Node>, site: P<Node>) -> Option<ThrownError> {
        let expr = ast::skip_parentheses(expr);
        let (msg_node, error_class) = match expr.kind() {
            Kind::NewExpression | Kind::CallExpression => {
                let error_class = expr
                    .expression()
                    .map(ast::skip_parentheses)
                    .and_then(|callee| self.resolve(callee))
                    .and_then(|sym| sym.declarations().first().copied())
                    .and_then(|decl| key_of_declaration(self.root, decl));
                let first_arg = expr.arguments().first().copied()?;
                (first_arg, error_class)
            }
            _ => (expr, None),
        };
        let (exact_message, message_parts) = extract_message_parts(msg_node);
        if message_parts.is_empty() {
            return None;
        }
        Some(ThrownError {
            from: self.enclosing.clone(),
            at: location(self.root, site),
            exact_message,
            message_parts,
            error_class,
        })
    }

    fn collect_try_sources(
        &mut self,
        node: P<Node>,
        callees: &mut Vec<SymbolKey>,
        inline_throws: &mut Vec<ThrownError>,
    ) {
        match node.kind() {
            Kind::CallExpression => {
                if let Some(callee) = node.expression().map(ast::skip_parentheses) {
                    let target =
                        if callee.kind() == Kind::PropertyAccessExpression { callee.name() } else { Some(callee) };
                    if let Some(target) = target
                        && let Some(sym) = self.resolve(target)
                        && let Some(key) = self.callable_or_method_key(sym)
                    {
                        callees.push(key);
                    }
                }
            }
            Kind::ThrowStatement => {
                let expr = node.as_throw_statement().expression();
                if let Some(thrown) = self.extract_thrown(expr, node) {
                    inline_throws.push(thrown);
                }
            }
            _ => {}
        }
        if ast::is_function_like(node) || ast::is_class_like(node) {
            return;
        }
        node.for_each_child(&mut |child| {
            self.collect_try_sources(child, callees, inline_throws);
            false
        });
    }

    fn scan_catch_body(
        &mut self,
        catch_param: SymbolKey,
        body: P<Node>,
        try_callees: &[SymbolKey],
        inline_throws: &[ThrownError],
    ) {
        // Maps local variable SymbolKey -> `case_insensitive` flag if derived from catch error text.
        let mut text_vars: BTreeMap<SymbolKey, bool> = BTreeMap::new();
        self.collect_text_vars(body, &catch_param, &mut text_vars);
        self.find_error_checks(body, &catch_param, &text_vars, try_callees, inline_throws);
    }

    fn collect_text_vars(&mut self, node: P<Node>, catch_param: &SymbolKey, text_vars: &mut BTreeMap<SymbolKey, bool>) {
        if node.kind() == Kind::VariableDeclaration
            && let Some(init) = node.initializer()
            && let Some(ci) = self.error_text_expr(init, catch_param, text_vars)
            && let Some(var_key) = key_of_declaration(self.root, node)
        {
            text_vars.insert(var_key, ci);
        }
        if ast::is_function_like(node) || ast::is_class_like(node) {
            return;
        }
        node.for_each_child(&mut |child| {
            self.collect_text_vars(child, catch_param, text_vars);
            false
        });
    }

    fn find_error_checks(
        &mut self,
        node: P<Node>,
        catch_param: &SymbolKey,
        text_vars: &BTreeMap<SymbolKey, bool>,
        try_callees: &[SymbolKey],
        inline_throws: &[ThrownError],
    ) {
        match node.kind() {
            Kind::CallExpression => {
                if let Some((method, needle, ci)) = self.check_text_call(node, catch_param, text_vars) {
                    self.facts.error_text_checks.push(ErrorTextCheck {
                        at: location(self.root, node),
                        method,
                        needle,
                        case_insensitive: ci,
                        try_callees: try_callees.to_vec(),
                        inline_throws: inline_throws.to_vec(),
                        holder: self.enclosing.clone(),
                    });
                }
            }
            Kind::BinaryExpression => {
                let data = node.as_binary_expression();
                if matches!(
                    data.operator_token.kind(),
                    Kind::EqualsEqualsToken
                        | Kind::EqualsEqualsEqualsToken
                        | Kind::ExclamationEqualsToken
                        | Kind::ExclamationEqualsEqualsToken
                ) {
                    let (left, right) = (data.left, data.right.get());
                    let matched = if let Some(ci) = self.error_text_expr(left, catch_param, text_vars) {
                        string_literal(right).map(|needle| (needle, ci))
                    } else if let Some(ci) = self.error_text_expr(right, catch_param, text_vars) {
                        string_literal(left).map(|needle| (needle, ci))
                    } else {
                        None
                    };
                    if let Some((needle, ci)) = matched {
                        self.facts.error_text_checks.push(ErrorTextCheck {
                            at: location(self.root, node),
                            method: TextMatchMethod::Equals,
                            needle,
                            case_insensitive: ci,
                            try_callees: try_callees.to_vec(),
                            inline_throws: inline_throws.to_vec(),
                            holder: self.enclosing.clone(),
                        });
                    }
                }
            }
            Kind::CaseClause => {
                if let Some(switch) = node.parent().and_then(|block| block.parent())
                    && let Some(expr) = switch.expression()
                    && let Some(ci) = self.error_text_expr(expr, catch_param, text_vars)
                    && let Some(needle) = node.expression().and_then(string_literal)
                {
                    self.facts.error_text_checks.push(ErrorTextCheck {
                        at: location(self.root, node),
                        method: TextMatchMethod::Equals,
                        needle,
                        case_insensitive: ci,
                        try_callees: try_callees.to_vec(),
                        inline_throws: inline_throws.to_vec(),
                        holder: self.enclosing.clone(),
                    });
                }
            }
            _ => {}
        }
        if ast::is_function_like(node) || ast::is_class_like(node) {
            return;
        }
        node.for_each_child(&mut |child| {
            self.find_error_checks(child, catch_param, text_vars, try_callees, inline_throws);
            false
        });
    }

    fn check_text_call(
        &mut self,
        call: P<Node>,
        catch_param: &SymbolKey,
        text_vars: &BTreeMap<SymbolKey, bool>,
    ) -> Option<(TextMatchMethod, String, bool)> {
        let callee = call.expression().map(ast::skip_parentheses)?;
        if callee.kind() != Kind::PropertyAccessExpression {
            return None;
        }
        let method_name = callee.name()?.text();
        let receiver = ast::skip_parentheses(callee.expression()?);
        if method_name == "test" && receiver.kind() == Kind::RegularExpressionLiteral {
            let arg = *call.arguments().first()?;
            let ci_expr = self.error_text_expr(arg, catch_param, text_vars)?;
            let (needle, ci_regex) = plain_regex_literal(source_text(receiver))?;
            return Some((TextMatchMethod::RegexTest, needle, ci_expr || ci_regex));
        }
        let method = match method_name {
            "includes" => TextMatchMethod::Includes,
            "startsWith" => TextMatchMethod::StartsWith,
            "endsWith" => TextMatchMethod::EndsWith,
            _ => return None,
        };
        let ci = self.error_text_expr(receiver, catch_param, text_vars)?;
        let needle = string_literal(*call.arguments().first()?)?;
        Some((method, needle, ci))
    }

    /// Returns `Some(case_insensitive)` if `expr` evaluates to the caught error's message text
    /// (`e.message`, `String(e)`, `e.toString()`, `e instanceof Error ? e.message : String(e)`,
    /// optionally chained with `.toLowerCase()` / `.toUpperCase()` / `.trim()`).
    fn error_text_expr(
        &mut self,
        expr: P<Node>,
        catch_param: &SymbolKey,
        text_vars: &BTreeMap<SymbolKey, bool>,
    ) -> Option<bool> {
        let expr = ast::skip_parentheses(expr);
        match expr.kind() {
            Kind::Identifier => {
                let key = self.identifier_decl_key(expr)?;
                text_vars.get(&key).copied()
            }
            Kind::PropertyAccessExpression => {
                let name = expr.name()?.text();
                if name != "message" {
                    return None;
                }
                let obj = ast::skip_parentheses(expr.expression()?);
                (self.is_catch_param(obj, catch_param)).then_some(false)
            }
            Kind::CallExpression => {
                let callee = expr.expression().map(ast::skip_parentheses)?;
                if callee.kind() == Kind::Identifier && callee.text() == "String" {
                    let arg = *expr.arguments().first()?;
                    return self.is_catch_param(ast::skip_parentheses(arg), catch_param).then_some(false);
                }
                if callee.kind() != Kind::PropertyAccessExpression {
                    return None;
                }
                let method = callee.name()?.text();
                let recv = ast::skip_parentheses(callee.expression()?);
                match method {
                    "toString" => self.is_catch_param(recv, catch_param).then_some(false),
                    "toLowerCase" | "toUpperCase" => self.error_text_expr(recv, catch_param, text_vars).map(|_| true),
                    "trim" | "trimStart" | "trimEnd" => self.error_text_expr(recv, catch_param, text_vars),
                    _ => None,
                }
            }
            Kind::ConditionalExpression => {
                let data = expr.as_conditional_expression();
                self.error_text_expr(data.when_true, catch_param, text_vars)
                    .or_else(|| self.error_text_expr(data.when_false, catch_param, text_vars))
            }
            _ => None,
        }
    }

    fn is_catch_param(&mut self, node: P<Node>, catch_param: &SymbolKey) -> bool {
        let mut node = ast::skip_parentheses(node);
        while matches!(node.kind(), Kind::AsExpression | Kind::TypeAssertionExpression | Kind::NonNullExpression) {
            let Some(inner) = node.expression() else {
                return false;
            };
            node = ast::skip_parentheses(inner);
        }
        node.kind() == Kind::Identifier && self.identifier_decl_key(node).as_ref() == Some(catch_param)
    }

    fn identifier_decl_key(&mut self, ident: P<Node>) -> Option<SymbolKey> {
        let sym = self.checker.get_symbol_at_location_exported(ident)?;
        let &decl = sym.declarations().first()?;
        key_of_declaration(self.root, decl)
    }
}

/// Extracts `(exact_message, static_chunks)` from a string literal, template literal, or `+` concatenation.
fn extract_message_parts(node: P<Node>) -> (Option<String>, Vec<String>) {
    let node = ast::skip_parentheses(node);
    if let Some(exact) = string_literal(node) {
        return (Some(exact.clone()), if exact.is_empty() { Vec::new() } else { vec![exact] });
    }
    let mut parts = Vec::new();
    collect_static_chunks(node, &mut parts);
    (None, parts)
}

fn collect_static_chunks(node: P<Node>, out: &mut Vec<String>) {
    let node = ast::skip_parentheses(node);
    if let Some(lit) = string_literal(node) {
        if !lit.is_empty() {
            out.push(lit);
        }
        return;
    }
    match node.kind() {
        Kind::TemplateExpression => {
            let data = node.as_template_expression();
            let head = data.head.text();
            if !head.is_empty() {
                out.push(head.to_owned());
            }
            for &span in data.template_spans().nodes() {
                let mut literal_chunk = None;
                span.for_each_child(&mut |child| {
                    if matches!(child.kind(), Kind::TemplateMiddle | Kind::TemplateTail) {
                        literal_chunk = Some(child.text());
                    }
                    false
                });
                if let Some(chunk) = literal_chunk
                    && !chunk.is_empty()
                {
                    out.push(chunk.to_owned());
                }
            }
        }
        Kind::BinaryExpression => {
            let data = node.as_binary_expression();
            if data.operator_token.kind() == Kind::PlusToken {
                collect_static_chunks(data.left, out);
                collect_static_chunks(data.right.get(), out);
            }
        }
        _ => {}
    }
}

/// Parses a plain literal regex such as `/busy/i` or `/not found/` without regex metacharacters.
fn plain_regex_literal(raw: &str) -> Option<(String, bool)> {
    let rest = raw.strip_prefix('/')?;
    let slash = rest.rfind('/')?;
    let body = rest.get(..slash)?;
    let flags = rest.get(slash + 1..)?;
    let ci = flags.contains('i');
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            let escaped = chars.next()?;
            // Reject character classes like `\d`, `\s`, `\w`, `\b`.
            if escaped.is_ascii_alphanumeric() {
                return None;
            }
            out.push(escaped);
        } else if matches!(ch, '.' | '*' | '+' | '?' | '^' | '$' | '[' | ']' | '(' | ')' | '{' | '}' | '|') {
            return None;
        } else {
            out.push(ch);
        }
    }
    (!out.is_empty()).then_some((out, ci))
}
