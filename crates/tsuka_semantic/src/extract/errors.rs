use std::collections::BTreeMap;

use tsrs_ast::{self as ast, Kind, Node};
use tsrs_core::P;

use super::{Extractor, is_equality, member_or_ident, source_text, static_member_names, string_literal};
use crate::facts::{ErrorMessage, ErrorTextCheck, SymbolKey, TextMatchMethod, ThrownError};

struct TextMatch {
    method: TextMatchMethod,
    needle: String,
    case_insensitive: bool,
}

struct CatchScope<'a> {
    catch_param: &'a SymbolKey,
    text_vars: &'a BTreeMap<SymbolKey, bool>,
    try_callees: &'a [SymbolKey],
    inline_throws: &'a [ThrownError],
}

impl Extractor<'_> {
    pub(super) fn throw_statement(&mut self, stmt: P<Node>) {
        let expr = stmt.as_throw_statement().expression();
        if let Some(thrown) = self.extract_thrown(expr, stmt) {
            self.facts.thrown_errors.push(thrown);
        }
    }

    pub(super) fn promise_reject_call(&mut self, call: P<Node>) {
        if call.expression().and_then(static_member_names) == Some(("Promise", "reject"))
            && let Some(&first) = call.arguments().first()
            && let Some(thrown) = self.extract_thrown(first, call)
        {
            self.facts.thrown_errors.push(thrown);
        }
    }

    pub(super) fn try_statement(&mut self, try_stmt: P<Node>) {
        let data = try_stmt.as_try_statement();
        let Some(catch) = data.catch_clause else {
            return;
        };
        let catch_data = catch.as_catch_clause();
        let Some(var_decl) = catch_data.variable_declaration else {
            return;
        };
        let Some(param_key) = self.decl_key(var_decl) else {
            return;
        };
        self.scan_catch_body(data.try_block, &param_key, catch_data.block);
    }

    /// Handles `someCall().catch((e) => { if (e.message.includes("...")) ... })`.
    pub(super) fn dot_catch_call(&mut self, call: P<Node>) {
        let Some(callee) = call.expression().map(ast::skip_parentheses) else {
            return;
        };
        if callee.kind() != Kind::PropertyAccessExpression || callee.name().is_none_or(|name| name.text() != "catch") {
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
        let Some(param_key) = self.decl_key(param) else {
            return;
        };
        let Some(body) = handler.body() else {
            return;
        };
        self.scan_catch_body(receiver, &param_key, body);
    }

    fn extract_thrown(&mut self, expr: P<Node>, site: P<Node>) -> Option<ThrownError> {
        let expr = ast::skip_parentheses(expr);
        let (msg_node, error_class) = match expr.kind() {
            Kind::NewExpression | Kind::CallExpression => {
                let error_class = expr
                    .expression()
                    .map(ast::skip_parentheses)
                    .and_then(|callee| self.resolve(callee))
                    .and_then(|sym| self.symbol_decl_key(sym));
                let first_arg = expr.arguments().first().copied()?;
                (first_arg, error_class)
            }
            _ => (expr, None),
        };
        let message = extract_message(msg_node)?;
        Some(ThrownError { from: self.enclosing_key().cloned(), at: self.loc(site), message, error_class })
    }

    fn collect_try_sources(
        &mut self,
        node: P<Node>,
        callees: &mut Vec<SymbolKey>,
        inline_throws: &mut Vec<ThrownError>,
    ) {
        match node.kind() {
            Kind::CallExpression => {
                if let Some(target) = node.expression().and_then(member_or_ident)
                    && let Some(sym) = self.resolve(target)
                    && let Some(key) = self.callable_or_method_key(sym)
                {
                    callees.push(key);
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

    fn scan_catch_body(&mut self, source: P<Node>, catch_param: &SymbolKey, body: P<Node>) {
        let mut try_callees = Vec::new();
        let mut inline_throws = Vec::new();
        self.collect_try_sources(source, &mut try_callees, &mut inline_throws);
        try_callees.sort();
        try_callees.dedup();
        if try_callees.is_empty() && inline_throws.is_empty() {
            return;
        }
        // Maps local variable SymbolKey -> `case_insensitive` flag if derived from catch error text.
        let mut text_vars: BTreeMap<SymbolKey, bool> = BTreeMap::new();
        self.collect_text_vars(body, catch_param, &mut text_vars);
        let scope =
            CatchScope { catch_param, text_vars: &text_vars, try_callees: &try_callees, inline_throws: &inline_throws };
        self.find_error_checks(body, &scope);
    }

    fn collect_text_vars(&mut self, node: P<Node>, catch_param: &SymbolKey, text_vars: &mut BTreeMap<SymbolKey, bool>) {
        if node.kind() == Kind::VariableDeclaration
            && let Some(init) = node.initializer()
            && let Some(ci) = self.error_text_expr(init, catch_param, text_vars, 0)
            && let Some(var_key) = self.decl_key(node)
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

    fn find_error_checks(&mut self, node: P<Node>, scope: &CatchScope<'_>) {
        let matched = match node.kind() {
            Kind::CallExpression => self.check_text_call(node, scope),
            Kind::BinaryExpression => self.check_text_equality(node, scope),
            Kind::CaseClause => self.check_text_case(node, scope),
            _ => None,
        };
        if let Some(m) = matched {
            self.facts.error_text_checks.push(ErrorTextCheck {
                at: self.loc(node),
                method: m.method,
                needle: m.needle,
                case_insensitive: m.case_insensitive,
                try_callees: scope.try_callees.to_vec(),
                inline_throws: scope.inline_throws.to_vec(),
                holder: self.enclosing_key().cloned(),
            });
        }
        if ast::is_function_like(node) || ast::is_class_like(node) {
            return;
        }
        node.for_each_child(&mut |child| {
            self.find_error_checks(child, scope);
            false
        });
    }

    fn check_text_equality(&mut self, binary: P<Node>, scope: &CatchScope<'_>) -> Option<TextMatch> {
        let data = binary.as_binary_expression();
        if !is_equality(data.operator_token.kind()) {
            return None;
        }
        let (left, right) = (data.left, data.right.get());
        let (case_insensitive, needle_node) =
            if let Some(ci) = self.error_text_expr(left, scope.catch_param, scope.text_vars, 0) {
                (ci, right)
            } else {
                let ci = self.error_text_expr(right, scope.catch_param, scope.text_vars, 0)?;
                (ci, left)
            };
        let needle = string_literal(needle_node)?.to_owned();
        Some(TextMatch { method: TextMatchMethod::Equals, needle, case_insensitive })
    }

    fn check_text_case(&mut self, clause: P<Node>, scope: &CatchScope<'_>) -> Option<TextMatch> {
        let switch = clause.parent()?.parent()?;
        let expr = switch.expression()?;
        let case_insensitive = self.error_text_expr(expr, scope.catch_param, scope.text_vars, 0)?;
        let needle = clause.expression().and_then(string_literal)?.to_owned();
        Some(TextMatch { method: TextMatchMethod::Equals, needle, case_insensitive })
    }

    fn check_text_call(&mut self, call: P<Node>, scope: &CatchScope<'_>) -> Option<TextMatch> {
        let callee = call.expression().map(ast::skip_parentheses)?;
        if callee.kind() != Kind::PropertyAccessExpression {
            return None;
        }
        let method_name = callee.name()?.text();
        let receiver = ast::skip_parentheses(callee.expression()?);
        if method_name == "test" && receiver.kind() == Kind::RegularExpressionLiteral {
            let arg = *call.arguments().first()?;
            let ci_expr = self.error_text_expr(arg, scope.catch_param, scope.text_vars, 0)?;
            let (needle, ci_regex) = plain_regex_literal(source_text(receiver))?;
            return Some(TextMatch {
                method: TextMatchMethod::RegexTest,
                needle,
                case_insensitive: ci_expr || ci_regex,
            });
        }
        let method = match method_name {
            "includes" => TextMatchMethod::Includes,
            "startsWith" => TextMatchMethod::StartsWith,
            "endsWith" => TextMatchMethod::EndsWith,
            _ => return None,
        };
        let case_insensitive = self.error_text_expr(receiver, scope.catch_param, scope.text_vars, 0)?;
        let needle = string_literal(*call.arguments().first()?)?.to_owned();
        Some(TextMatch { method, needle, case_insensitive })
    }

    /// Returns `Some(case_insensitive)` if `expr` evaluates to the caught error's message text
    /// (`e.message`, `String(e)`, `e.toString()`, `e instanceof Error ? e.message : String(e)`,
    /// optionally chained with `.toLowerCase()` / `.toUpperCase()` / `.trim()`).
    fn error_text_expr(
        &mut self,
        expr: P<Node>,
        catch_param: &SymbolKey,
        text_vars: &BTreeMap<SymbolKey, bool>,
        depth: u32,
    ) -> Option<bool> {
        const MAX_DEPTH: u32 = 32;
        if depth > MAX_DEPTH {
            return None;
        }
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
                self.is_catch_param(obj, catch_param).then_some(false)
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
                    "toLowerCase" | "toUpperCase" => {
                        self.error_text_expr(recv, catch_param, text_vars, depth + 1).map(|_| true)
                    }
                    "trim" | "trimStart" | "trimEnd" => self.error_text_expr(recv, catch_param, text_vars, depth + 1),
                    _ => None,
                }
            }
            Kind::ConditionalExpression => {
                let data = expr.as_conditional_expression();
                self.error_text_expr(data.when_true, catch_param, text_vars, depth + 1)
                    .or_else(|| self.error_text_expr(data.when_false, catch_param, text_vars, depth + 1))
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
        self.symbol_decl_key(sym)
    }
}

/// Extracts a static string message (exact literal or template/`+` chunks) from `node`.
fn extract_message(node: P<Node>) -> Option<ErrorMessage> {
    let node = ast::skip_parentheses(node);
    if let Some(exact) = string_literal(node) {
        return (!exact.is_empty()).then(|| ErrorMessage::Exact(exact.to_owned()));
    }
    let mut parts = Vec::new();
    collect_static_chunks(node, &mut parts);
    (!parts.is_empty()).then_some(ErrorMessage::Parts(parts))
}

pub(super) fn collect_static_chunks(root: P<Node>, out: &mut Vec<String>) {
    const MAX_DEPTH: u32 = 32;
    let mut work = vec![(root, 0u32)];
    while let Some((mut cur, depth)) = work.pop() {
        // Peel left-associative `+` chains iteratively so long `"a" + "b" + ...` chains stay O(1) stack.
        loop {
            cur = ast::skip_parentheses(cur);
            if cur.kind() == Kind::BinaryExpression {
                let data = cur.as_binary_expression();
                if data.operator_token.kind() == Kind::PlusToken {
                    if depth < MAX_DEPTH {
                        work.push((data.right.get(), depth + 1));
                    }
                    cur = data.left;
                    continue;
                }
            }
            break;
        }
        if let Some(lit) = string_literal(cur) {
            if !lit.is_empty() {
                out.push(lit.to_owned());
            }
            continue;
        }
        if cur.kind() == Kind::TemplateExpression {
            let data = cur.as_template_expression();
            let head = data.head.text();
            if !head.is_empty() {
                out.push(head.to_owned());
            }
            for &span in data.template_spans().nodes() {
                let chunk = span.as_template_span().literal.text();
                if !chunk.is_empty() {
                    out.push(chunk.to_owned());
                }
            }
        }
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
