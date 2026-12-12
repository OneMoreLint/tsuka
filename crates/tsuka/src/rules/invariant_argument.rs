use tsuka_semantic::facts::{Arg, Call, Function, Param};

use super::{list_locations, snippet};
use crate::Finding;
use crate::index::Index;

pub(super) const RULE: &str = "invariant-argument";

/// What a call passes for one parameter.
#[derive(PartialEq)]
enum Passed<'a> {
    Absent,
    Value(&'a Arg),
}

pub fn check(index: &Index) -> Vec<Finding> {
    index.functions.values().flat_map(|function| findings(index, function)).map(|(_, finding)| finding).collect()
}

/// The findings for a function's parameters, with each parameter's position.
pub(super) fn findings(index: &Index, function: &Function) -> Vec<(usize, Finding)> {
    if index.is_public(&function.key) || index.used_as_value(&function.key) {
        return Vec::new();
    }
    let (in_tests, production): (Vec<&Call>, Vec<&Call>) =
        index.calls_of(&function.key).iter().partition(|call| index.in_test(&call.at));
    if production.is_empty() {
        return Vec::new();
    }
    function
        .params
        .iter()
        .enumerate()
        .take_while(|(_, param)| !param.rest)
        .filter_map(|(position, param)| {
            check_param(function, position, param, &production, &in_tests).map(|finding| (position, finding))
        })
        .collect()
}

fn check_param(
    function: &Function,
    position: usize,
    param: &Param,
    production: &[&Call],
    in_tests: &[&Call],
) -> Option<Finding> {
    let passed: Vec<Passed> = production.iter().map(|call| passed_at(call, position)).collect::<Option<_>>()?;
    let test_passed: Vec<Passed> = in_tests.iter().map(|call| passed_at(call, position)).collect::<Option<_>>()?;
    let label = label(param, position);
    let first = &passed[0];
    let uniform = passed.iter().chain(&test_passed).all(|value| value == first);
    let any_maybe_undefined =
        production.iter().chain(in_tests).any(|call| call.maybe_undefined.get(position).copied().unwrap_or(false));
    let empty_container_default = param.default.as_deref().is_some_and(|text| matches!(text.trim(), "{}" | "[]"));
    let ignored_placeholder = param.key.as_ref().is_some_and(|key| key.name.starts_with('_'));
    match first {
        Passed::Absent
            if uniform
                && production.len() >= 2
                && (param.optional || param.default.is_some())
                && !param.ambient_default
                && !ignored_placeholder =>
        {
            Some(never_passed(function, param, &label, production))
        }
        Passed::Value(value @ (Arg::Literal(_) | Arg::Constant { .. })) if uniform && production.len() >= 2 => {
            Some(always_same(function, param, &label, value, production))
        }
        _ if param.default.is_some()
            && !param.ambient_default
            && !empty_container_default
            && !any_maybe_undefined
            && production.len() >= 2
            && passed.iter().chain(&test_passed).all(|value| *value != Passed::Absent) =>
        {
            Some(default_overridden(function, param, &label, production))
        }
        _ => None,
    }
}

/// How messages name a parameter.
pub(super) fn label(param: &Param, position: usize) -> String {
    match &param.key {
        Some(key) => format!("`{}`", key.name),
        None => format!("parameter {}", position + 1),
    }
}

/// `None` when a spread hides what the call passes at `position`. Passing `undefined` is the same as passing nothing.
fn passed_at(call: &Call, position: usize) -> Option<Passed<'_>> {
    match call.args.get(position) {
        Some(Arg::Literal(text)) if text == "undefined" => Some(Passed::Absent),
        Some(arg) => Some(Passed::Value(arg)),
        None if call.spread => None,
        None => Some(Passed::Absent),
    }
}

fn always_same(function: &Function, param: &Param, label: &str, value: &Arg, production: &[&Call]) -> Finding {
    let value = snippet(match value {
        Arg::Literal(text) => text,
        Arg::Constant { written, .. } => written,
        Arg::Other => unreachable!("only constants are compared"),
    });
    let name = &function.key.name;
    finding(
        param,
        format!("every call of `{name}` passes `{value}` as {label}"),
        production,
        format!("remove {label} and use `{value}` inside `{name}`"),
        name,
    )
}

fn never_passed(function: &Function, param: &Param, label: &str, production: &[&Call]) -> Finding {
    let name = &function.key.name;
    let fix = match &param.default {
        Some(default) => format!("remove {label} and use its default `{}` inside `{name}`", snippet(default)),
        None => format!("remove {label} and the code that handles it being `undefined`"),
    };
    finding(param, format!("no call of `{name}` passes {label}"), production, fix, name)
}

fn default_overridden(function: &Function, param: &Param, label: &str, production: &[&Call]) -> Finding {
    let name = &function.key.name;
    let default = snippet(param.default.as_deref().unwrap_or_default());
    finding(
        param,
        format!("every call of `{name}` passes {label}, so its default `{default}` is never used"),
        production,
        format!("remove the default and make {label} required"),
        name,
    )
}

fn finding(param: &Param, message: String, production: &[&Call], fix: String, function: &str) -> Finding {
    Finding {
        rule: RULE,
        at: param.at.clone(),
        message,
        evidence: vec![
            format!("production calls: {}", list_locations(production.iter().map(|call| &call.at))),
            format!(
                "tests do not vary it; `{function}` is not reachable from an entry point and is never used as a value"
            ),
        ],
        fix,
        legit_if: format!(
            "callers outside this project need other values; then export `{function}` from an entry point"
        ),
    }
}
