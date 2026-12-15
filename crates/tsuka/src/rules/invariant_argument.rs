use std::collections::BTreeSet;

use tsuka_semantic::facts::{ArgValue, Call, Function, Param};

use super::{key, list_locations, snippet};
use crate::Finding;
use crate::fix::FixOp;
use crate::index::Index;

pub(super) const RULE: &str = "invariant-argument";

/// What a call passes for one parameter.
#[derive(PartialEq)]
enum Passed<'a> {
    Absent,
    Value(&'a ArgValue),
}

enum Invariant<'a> {
    NeverPassed,
    AlwaysSame(&'a str),
    DefaultOverridden(&'a str),
}

pub fn check(index: &Index) -> Vec<Finding> {
    let mut findings = Vec::new();
    for function in index.functions.values() {
        let Some((production, in_tests)) = split_calls(index, function) else {
            continue;
        };
        for (position, param) in function.params.iter().enumerate().take_while(|(_, param)| !param.rest) {
            let Some(kind) = classify_param(position, param, &production, &in_tests) else {
                continue;
            };
            let label = label(param, position);
            findings.push(match kind {
                Invariant::NeverPassed => never_passed(function, param, &label, &production),
                Invariant::AlwaysSame(value) => always_same(function, param, &label, value, &production),
                Invariant::DefaultOverridden(default) => {
                    default_overridden(function, param, &label, default, &production)
                }
            });
        }
    }
    findings
}

/// Positions of parameters on `function` that `invariant-argument` already reports.
pub(super) fn invariant_positions(index: &Index, function: &Function) -> BTreeSet<usize> {
    let Some((production, in_tests)) = split_calls(index, function) else {
        return BTreeSet::new();
    };
    function
        .params
        .iter()
        .enumerate()
        .take_while(|(_, param)| !param.rest)
        .filter(|&(position, param)| classify_param(position, param, &production, &in_tests).is_some())
        .map(|(position, _)| position)
        .collect()
}

fn split_calls<'a>(index: &'a Index<'a>, function: &Function) -> Option<(Vec<&'a Call>, Vec<&'a Call>)> {
    if index.is_public(&function.key) || index.used_as_value(&function.key) {
        return None;
    }
    let (in_tests, production): (Vec<&Call>, Vec<&Call>) =
        index.calls_of(&function.key).iter().partition(|call| index.in_test(&call.at));
    (production.len() >= 2).then_some((production, in_tests))
}

fn classify_param<'a>(
    position: usize,
    param: &'a Param,
    production: &[&'a Call],
    in_tests: &[&'a Call],
) -> Option<Invariant<'a>> {
    let first = passed_at(production.first()?, position)?;
    let mut uniform = true;
    let mut any_absent = first == Passed::Absent;
    for &call in production[1..].iter().chain(in_tests) {
        let value = passed_at(call, position)?;
        if value != first {
            uniform = false;
        }
        if value == Passed::Absent {
            any_absent = true;
        }
    }
    let any_maybe_undefined =
        production.iter().chain(in_tests).any(|call| call.args.get(position).is_some_and(|arg| arg.maybe_undefined));
    let empty_container_default = param.default.as_deref().is_some_and(|text| matches!(text.trim(), "{}" | "[]"));
    let ignored_placeholder = param.key.as_ref().is_some_and(|key| key.name.starts_with('_'));
    match first {
        Passed::Absent
            if uniform
                && (param.question.is_some() || param.default.is_some())
                && !param.ambient_default
                && !ignored_placeholder =>
        {
            Some(Invariant::NeverPassed)
        }
        Passed::Value(ArgValue::Literal(value) | ArgValue::Constant { written: value, .. }) if uniform => {
            Some(Invariant::AlwaysSame(value))
        }
        _ => param
            .default
            .as_deref()
            .filter(|_| !param.ambient_default && !empty_container_default && !any_maybe_undefined && !any_absent)
            .map(Invariant::DefaultOverridden),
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
    match call.args.get(position).map(|arg| &arg.value) {
        Some(ArgValue::Literal(text)) if text == "undefined" => Some(Passed::Absent),
        Some(value) => Some(Passed::Value(value)),
        None if call.spread => None,
        None => Some(Passed::Absent),
    }
}

fn always_same(function: &Function, param: &Param, label: &str, value: &str, production: &[&Call]) -> Finding {
    let value = snippet(value, 40);
    let name = &function.key.name;
    finding(
        param,
        format!("every call of `{name}` passes `{value}` as {label}"),
        production,
        format!("remove {label} and use `{value}` inside `{name}`"),
        function,
        label,
        Vec::new(),
    )
}

fn never_passed(function: &Function, param: &Param, label: &str, production: &[&Call]) -> Finding {
    let name = &function.key.name;
    let fix = match &param.default {
        Some(default) => format!("remove {label} and use its default `{}` inside `{name}`", snippet(default, 40)),
        None => format!("remove {label} and the code that handles it being `undefined`"),
    };
    finding(param, format!("no call of `{name}` passes {label}"), production, fix, function, label, Vec::new())
}

fn default_overridden(function: &Function, param: &Param, label: &str, default: &str, production: &[&Call]) -> Finding {
    let name = &function.key.name;
    let default = snippet(default, 40);
    let autofix = param.default_tail.clone().map(|tail| vec![FixOp::Replace(tail, String::new())]).unwrap_or_default();
    finding(
        param,
        format!("every call of `{name}` passes {label}, so its default `{default}` is never used"),
        production,
        format!("remove the default and make {label} required"),
        function,
        label,
        autofix,
    )
}

fn finding(
    param: &Param,
    message: String,
    production: &[&Call],
    fix: String,
    function: &Function,
    label: &str,
    autofix: Vec<FixOp>,
) -> Finding {
    let (file, function) = (&function.key.file, &function.key.name);
    Finding {
        rule: RULE,
        key: key(file, &format!("{function}({})", label.trim_matches('`'))),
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
        autofix,
    }
}
