use tsrs_ast::{self as ast, Kind, Node, Symbol};
use tsrs_core::P;

use super::blocking::declared_in_module;
use super::{Extractor, declared_in_libs, member_or_ident, owner_name, static_member_names, string_literal};
use crate::facts::{ClockCall, ClockRead};

const WIDE_MARGIN_MS: f64 = 10_000.0;

impl Extractor<'_> {
    /// In a test file: a call that reads the clock or waits, a call of `useFakeTimers`, or a test case.
    pub(super) fn test_call(&mut self, call: P<Node>) {
        let Some(callee) = call.expression().map(ast::skip_parentheses) else {
            return;
        };
        let Some(name) = member_or_ident(callee).filter(|name| name.kind() == Kind::Identifier) else {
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
        if !self.has_aliased_import && !matches!(name.text(), "now" | "hrtime" | "setTimeout" | "setInterval") {
            return;
        }
        let Some(symbol) = self.resolve(name).filter(|&symbol| declared_in_libs(symbol)) else {
            return;
        };
        let call_name = match symbol.name() {
            "now" if owner_name(symbol) == Some("DateConstructor") && !benign_date_now(call) => ClockCall::DateNow,
            "hrtime" => ClockCall::Hrtime,
            "setTimeout" if waits(call, Timer::Timeout, symbol) => ClockCall::SetTimeout,
            "setInterval" if waits(call, Timer::Interval, symbol) => ClockCall::SetInterval,
            _ => return,
        };
        self.facts.clock_reads.push(ClockRead { call: call_name, at: self.loc(call) });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Timer {
    Timeout,
    Interval,
}

/// Whether a `setTimeout` or `setInterval` call waits for real time: it has a delay other than `0`, and it is not
/// a guard that fails a hanging test or a timeout raced against the real work.
fn waits(call: P<Node>, timer: Timer, symbol: P<Symbol>) -> bool {
    // `setTimeout(ms)` from `timers/promises` takes the delay first.
    let promised = declared_in_module(symbol, "timers/promises");
    let Some(delay) = call.arguments().get(usize::from(!promised)).map(|&delay| ast::skip_parentheses(delay)) else {
        return false;
    };
    // The scanner gives numeric literals their canonical text, so `0.0`, `0x0` and `0_0` read `0` here too.
    if delay.kind() == Kind::NumericLiteral && delay.text() == "0" {
        return false;
    }
    if timer == Timer::Interval {
        return true;
    }
    if !promised && call.arguments().first().is_some_and(|&callback| is_hang_guard_callback(callback)) {
        return false;
    }
    !(const_number(delay).is_some_and(|ms| ms >= 1_000.0) && inside_promise_race(call))
}

fn spies_on_date_now(call: P<Node>) -> bool {
    let [object, method, ..] = call.arguments() else {
        return false;
    };
    let object = ast::skip_parentheses(*object);
    object.kind() == Kind::Identifier && object.text() == "Date" && string_literal(*method) == Some("now")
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
                if !narrow_offset && callee.is_some_and(is_string_call) {
                    return true;
                }
                if !narrow_offset && callee.is_some_and(is_math_rounding_call) {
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

fn is_string_call(callee: P<Node>) -> bool {
    callee.kind() == Kind::Identifier && callee.text() == "String"
}

fn is_math_rounding_call(callee: P<Node>) -> bool {
    matches!(static_member_names(callee), Some(("Math", "floor" | "round" | "trunc")))
}

fn const_number(node: P<Node>) -> Option<f64> {
    const_number_capped(node, 0)
}

fn const_number_capped(node: P<Node>, depth: u32) -> Option<f64> {
    const MAX_DEPTH: u32 = 32;
    if depth > MAX_DEPTH {
        return None;
    }
    let node = ast::skip_parentheses(node);
    match node.kind() {
        Kind::NumericLiteral => node.text().parse().ok(),
        Kind::PrefixUnaryExpression => {
            let data = node.as_prefix_unary_expression();
            let value = const_number_capped(data.operand, depth + 1)?;
            match data.operator {
                Kind::MinusToken => Some(-value),
                Kind::PlusToken => Some(value),
                _ => None,
            }
        }
        Kind::BinaryExpression => {
            let data = node.as_binary_expression();
            let left = const_number_capped(data.left, depth + 1)?;
            let right = const_number_capped(data.right.get(), depth + 1)?;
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
    let fails = match node.kind() {
        Kind::ThrowStatement => true,
        Kind::CallExpression => {
            node.expression().map(ast::skip_parentheses).is_some_and(|callee| match callee.kind() {
                Kind::Identifier => callee.text() == "reject",
                Kind::PropertyAccessExpression => {
                    callee.name().is_some_and(|name| matches!(name.text(), "abort" | "kill" | "destroy"))
                }
                _ => false,
            })
        }
        _ => false,
    };
    fails || node.for_each_child(&mut |child| is_hang_guard_callback(child))
}

fn inside_promise_race(node: P<Node>) -> bool {
    std::iter::successors(node.parent(), |node| node.parent()).any(|ancestor| {
        ancestor.kind() == Kind::CallExpression
            && ancestor.expression().and_then(static_member_names) == Some(("Promise", "race"))
    })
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::{FileOverride, Options, analyze_overlay};

    #[test]
    fn promised_set_timeout_takes_the_delay_first() {
        let dir = crate::tests::TempDir::new("promised-timeout");
        let overlay = BTreeMap::from([
            ("tsconfig.json".to_owned(), FileOverride::Replace(r#"{ "include": ["src"] }"#.to_owned())),
            (
                "src/timers.d.ts".to_owned(),
                FileOverride::Replace(
                    r#"declare module "node:timers/promises" { export function setTimeout(ms: number): Promise<void>; }"#
                        .to_owned(),
                ),
            ),
            (
                "src/a.test.ts".to_owned(),
                FileOverride::Replace(
                    "import { setTimeout } from 'node:timers/promises';\nexport async function settle() { await setTimeout(50); }\n"
                        .to_owned(),
                ),
            ),
        ]);
        let facts = analyze_overlay(dir.path(), &Options { checkers: Some(1) }, &overlay).unwrap();
        let file = facts.files.iter().find(|file| file.path == "src/a.test.ts").unwrap();
        let calls: Vec<_> = file.clock_reads.iter().map(|read| read.call.label()).collect();
        assert_eq!(calls, ["setTimeout"]);
    }

    #[test]
    fn numeric_literals_count_in_any_spelling() {
        let dir = crate::tests::TempDir::new("numeric-spellings");
        let source = "export function tick(f: () => void) {\n\
                      setTimeout(f, 0.0); setTimeout(f, 0x0); setTimeout(f, 0e0); setTimeout(f, 0_0);\n\
                      setInterval(f, 0b0); setTimeout(f, 0.5); setInterval(f, 10);\n\
                      return [Date.now() + 10_000, Date.now() + 1_0];\n}\n";
        let overlay = BTreeMap::from([
            ("tsconfig.json".to_owned(), FileOverride::Replace(r#"{ "include": ["src"] }"#.to_owned())),
            ("src/a.test.ts".to_owned(), FileOverride::Replace(source.to_owned())),
        ]);
        let facts = analyze_overlay(dir.path(), &Options { checkers: Some(1) }, &overlay).unwrap();
        let file = facts.files.iter().find(|file| file.path == "src/a.test.ts").unwrap();
        let calls: Vec<_> = file.clock_reads.iter().map(|read| (read.call.label(), read.at.column)).collect();
        assert_eq!(calls, [("setTimeout", 22), ("setInterval", 42), ("Date.now", 30)]);
    }
}
