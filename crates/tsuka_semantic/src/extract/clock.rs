use tsrs_ast::{self as ast, Kind, Node, Symbol};
use tsrs_core::P;

use super::{Extractor, location, string_literal};
use crate::facts::ClockRead;

const WIDE_MARGIN_MS: f64 = 10_000.0;

impl Extractor<'_> {
    /// In a test file: a call that reads the clock or waits, a call of `useFakeTimers`, or a test case.
    pub(super) fn test_call(&mut self, call: P<Node>) {
        let Some(callee) = call.expression().map(ast::skip_parentheses).filter(|_| self.facts.test) else {
            return;
        };
        let name = if callee.kind() == Kind::PropertyAccessExpression { callee.name() } else { Some(callee) };
        let Some(name) = name.filter(|name| name.kind() == Kind::Identifier) else {
            return;
        };
        match name.text() {
            "useFakeTimers" => self.facts.fake_timers = true,
            "setSystemTime" => self.facts.date_mocked = true,
            "spyOn" if spies_on_date_now(call) => self.facts.date_mocked = true,
            _ => {}
        }
        if matches!(root_name(callee), Some("it" | "test")) {
            self.facts.test_cases = true;
        }
        let Some(symbol) = self.lib_symbol(name) else {
            return;
        };
        let call_name = match symbol.name() {
            "now" => match owner_name(symbol) {
                Some("DateConstructor") if !benign_date_now(call) => "Date.now",
                _ => return,
            },
            "hrtime" => "process.hrtime",
            timer @ ("setTimeout" | "setInterval") => {
                // `setTimeout(ms)` from `timers/promises` takes the delay first.
                let promised = symbol.declarations().iter().any(|&declaration| {
                    ast::get_source_file_of_node(declaration)
                        .is_some_and(|file| file.file_name().contains("timers/promises"))
                });
                let delay = call.arguments().get(usize::from(!promised)).map(|&delay| ast::skip_parentheses(delay));
                if delay.is_none_or(|delay| delay.kind() == Kind::NumericLiteral && delay.text() == "0") {
                    return;
                }
                if timer == "setTimeout"
                    && ((!promised && call.arguments().first().is_some_and(|&cb| is_hang_guard_callback(cb)))
                        || (delay.and_then(const_number).is_some_and(|ms| ms >= 1_000.0) && inside_promise_race(call)))
                {
                    return;
                }
                timer
            }
            _ => return,
        };
        self.facts.clock_reads.push(ClockRead { call: call_name, at: location(self.root, call) });
    }

    /// The symbol `name` resolves to, if only lib or package declaration files declare it.
    fn lib_symbol(&mut self, name: P<Node>) -> Option<P<Symbol>> {
        self.resolve(name).filter(|symbol| {
            !symbol.declarations().is_empty()
                && symbol.declarations().iter().all(|&declaration| {
                    ast::get_source_file_of_node(declaration).is_some_and(|file| file.is_declaration_file())
                })
        })
    }
}

fn spies_on_date_now(call: P<Node>) -> bool {
    let args = call.arguments();
    args.len() >= 2
        && ast::skip_parentheses(args[0]).kind() == Kind::Identifier
        && ast::skip_parentheses(args[0]).text() == "Date"
        && string_literal(args[1]).as_deref() == Some("now")
}

/// `Date.now()` used to build unique string IDs, construct a `new Date(...)` fixture, populate an object-literal
/// timestamp field (`{ ts: Date.now() }`), or offset by a wide margin (`>= 10_000` ms) does not cause clock flakiness.
fn benign_date_now(call: P<Node>) -> bool {
    let mut node = call;
    let mut narrow_offset = false;
    while let Some(parent) = node.parent() {
        match parent.kind() {
            Kind::ParenthesizedExpression => {
                node = parent;
            }
            Kind::TemplateSpan => return true,
            Kind::PropertyAssignment if !narrow_offset && parent.initializer() == Some(node) => return true,
            Kind::PropertyAccessExpression
                if !narrow_offset
                    && parent.expression() == Some(node)
                    && parent.name().is_some_and(|name| name.text() == "toString") =>
            {
                return true;
            }
            Kind::CallExpression => {
                let callee = parent.expression().map(ast::skip_parentheses);
                if !narrow_offset && callee.is_some_and(|c| c.kind() == Kind::Identifier && c.text() == "String") {
                    return true;
                }
                if !narrow_offset
                    && callee.is_some_and(|c| {
                        c.kind() == Kind::PropertyAccessExpression
                            && c.expression()
                                .map(ast::skip_parentheses)
                                .is_some_and(|obj| obj.kind() == Kind::Identifier && obj.text() == "Math")
                            && c.name().is_some_and(|name| matches!(name.text(), "floor" | "round" | "trunc"))
                    })
                {
                    node = parent;
                    continue;
                }
                return false;
            }
            Kind::NewExpression => {
                return parent
                    .expression()
                    .map(ast::skip_parentheses)
                    .is_some_and(|callee| callee.kind() == Kind::Identifier && callee.text() == "Date");
            }
            Kind::BinaryExpression => {
                let data = parent.as_binary_expression();
                let other = if data.left == node { data.right.get() } else { data.left };
                let other = ast::skip_parentheses(other);
                match data.operator_token.kind() {
                    Kind::PlusToken
                        if !narrow_offset
                            && matches!(
                                other.kind(),
                                Kind::StringLiteral | Kind::NoSubstitutionTemplateLiteral | Kind::TemplateExpression
                            ) =>
                    {
                        return true;
                    }
                    Kind::SlashToken if !narrow_offset && const_number(other) == Some(1000.0) => {
                        node = parent;
                    }
                    Kind::PlusToken | Kind::MinusToken => {
                        if const_number(other).is_some_and(|value| value.abs() >= WIDE_MARGIN_MS) {
                            return true;
                        }
                        // Still walk up to see if `new Date(Date.now() + 1000)` wraps it, but do not treat a
                        // narrow-margin offset as a benign fixture property.
                        narrow_offset = true;
                        node = parent;
                    }
                    _ => return false,
                }
            }
            _ => return false,
        }
    }
    false
}

fn const_number(node: P<Node>) -> Option<f64> {
    let node = ast::skip_parentheses(node);
    match node.kind() {
        Kind::NumericLiteral => node.text().replace('_', "").parse::<f64>().ok(),
        Kind::PrefixUnaryExpression => {
            let data = node.as_prefix_unary_expression();
            let value = const_number(data.operand)?;
            match data.operator {
                Kind::MinusToken => Some(-value),
                Kind::PlusToken => Some(value),
                _ => None,
            }
        }
        Kind::BinaryExpression => {
            let data = node.as_binary_expression();
            let left = const_number(data.left)?;
            let right = const_number(data.right.get())?;
            match data.operator_token.kind() {
                Kind::AsteriskToken => Some(left * right),
                Kind::SlashToken if right != 0.0 => Some(left / right),
                Kind::PlusToken => Some(left + right),
                Kind::MinusToken => Some(left - right),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A `setTimeout` callback that rejects, throws, aborts or kills a child process is a hang timeout guard, not a
/// sleep-and-pray wait.
fn is_hang_guard_callback(node: P<Node>) -> bool {
    let mut found = false;
    fn walk(node: P<Node>, found: &mut bool) {
        if *found {
            return;
        }
        match node.kind() {
            Kind::ThrowStatement => {
                *found = true;
                return;
            }
            Kind::CallExpression => {
                if let Some(callee) = node.expression().map(ast::skip_parentheses) {
                    let hit = match callee.kind() {
                        Kind::Identifier => callee.text() == "reject",
                        Kind::PropertyAccessExpression => {
                            callee.name().is_some_and(|name| matches!(name.text(), "abort" | "kill" | "destroy"))
                        }
                        _ => false,
                    };
                    if hit {
                        *found = true;
                        return;
                    }
                }
            }
            _ => {}
        }
        node.for_each_child(&mut |child| {
            walk(child, found);
            *found
        });
    }
    walk(node, &mut found);
    found
}

fn inside_promise_race(node: P<Node>) -> bool {
    let mut cur = node.parent();
    while let Some(parent) = cur {
        if parent.kind() == Kind::CallExpression
            && let Some(callee) = parent.expression().map(ast::skip_parentheses)
            && callee.kind() == Kind::PropertyAccessExpression
            && callee.name().is_some_and(|name| name.text() == "race")
            && callee
                .expression()
                .map(ast::skip_parentheses)
                .is_some_and(|obj| obj.kind() == Kind::Identifier && obj.text() == "Promise")
        {
            return true;
        }
        cur = parent.parent();
    }
    false
}

/// The interface or class that declares a member.
fn owner_name(symbol: P<Symbol>) -> Option<&'static str> {
    let owner = symbol.declarations().first()?.parent()?;
    matches!(owner.kind(), Kind::InterfaceDeclaration | Kind::ClassDeclaration)
        .then(|| owner.name())?
        .map(|name| name.text())
}

/// `it` in `it(...)`, `it.only(...)` and `it.each(rows)(...)`.
fn root_name(callee: P<Node>) -> Option<&'static str> {
    let mut at = callee;
    loop {
        match at.kind() {
            Kind::Identifier => return Some(at.text()),
            Kind::PropertyAccessExpression | Kind::CallExpression => at = at.expression()?,
            _ => return None,
        }
    }
}
