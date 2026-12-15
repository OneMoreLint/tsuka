use tsuka_semantic::facts::{Call, Function, Location, NullCleanupKind, Param, RefKind, Returns};

use super::invariant_argument::{self, label};
use super::{key, list_locations, snippet};
use crate::Finding;
use crate::fix::FixOp;
use crate::index::Index;

pub(super) const RULE: &str = "overwide-contract";

pub fn check(index: &Index) -> Vec<Finding> {
    let mut findings = Vec::new();
    for function in index.functions.values() {
        if index.is_public(&function.key) {
            continue;
        }
        if let Some(returns) = function.returns.as_ref().filter(|returns| !returns.nullish) {
            findings.push(return_finding(function, returns));
        }
        // A function passed around as a value may be called with anything; test-only calls do not establish a
        // production contract.
        let calls = index.calls_of(&function.key);
        if calls.iter().all(|call| index.in_test(&call.at)) || index.used_as_value(&function.key) {
            continue;
        }
        let candidates: Vec<(usize, &Param)> = function
            .params
            .iter()
            .enumerate()
            .take_while(|(_, param)| !param.rest)
            .filter(|&(position, param)| {
                param.nullable
                    && param.default.is_none()
                    && calls.iter().all(|call| call.args.get(position).is_some_and(|arg| !arg.maybe_nullish))
            })
            .collect();
        if candidates.is_empty() {
            continue;
        }
        let invariant = invariant_argument::invariant_positions(index, function);
        for (position, param) in candidates {
            if !invariant.contains(&position) {
                findings.push(param_finding(index, function, param, position, calls));
            }
        }
    }
    findings
}

fn param_finding(index: &Index, function: &Function, param: &Param, position: usize, calls: &[&Call]) -> Finding {
    let name = &function.key.name;
    let label = label(param, position);
    let checks: Vec<&Location> = param
        .key
        .iter()
        .flat_map(|key| index.refs_of(key))
        .filter(|reference| reference.kind == RefKind::NullCheck)
        .map(|reference| &reference.at)
        .collect();
    let (message, mut fix) = if param.question.is_some() {
        (format!("{label} of `{name}` is optional, but every call passes it"), format!("make {label} required"))
    } else {
        (
            format!("{label} of `{name}` admits `null` or `undefined`, but no call passes either"),
            format!("remove `null` and `undefined` from the type of {label}"),
        )
    };
    let summary = if calls.len() == 1 {
        "1 call, tests included, passes a value whose type rules out `null` and `undefined`".to_string()
    } else {
        format!("{} calls, tests included, pass a value whose type rules out `null` and `undefined`", calls.len())
    };
    let mut evidence = vec![
        format!("{summary}: {}", list_locations(calls.iter().map(|call| &call.at))),
        format!("`{name}` is not passed around as a value and is not reachable from an entry point"),
    ];
    if !checks.is_empty() {
        evidence.push(format!("these checks of {label} are then dead: {}", list_locations(checks)));
        fix.push_str(", and remove the checks");
    }
    let mut autofix = Vec::new();
    if let Some(question) = &param.question {
        autofix.push(FixOp::Replace(question.clone(), String::new()));
    }
    if let Some((loc, replacement)) = &param.non_nullish_type {
        autofix.push(FixOp::Replace(loc.clone(), replacement.clone()));
    }
    if !autofix.is_empty()
        && let Some(param_key) = &param.key
        && index.refs_of(param_key).iter().all(|r| r.kind != RefKind::Write)
    {
        for cleanup in index.null_cleanups_of(param_key) {
            autofix.push(match cleanup.kind {
                NullCleanupKind::OptionalDot => FixOp::Replace(cleanup.at.clone(), ".".to_owned()),
                NullCleanupKind::DeleteSpan => FixOp::Replace(cleanup.at.clone(), String::new()),
                NullCleanupKind::DeleteNullGuard => FixOp::DeleteCode(cleanup.at.clone()),
            });
        }
    }
    Finding {
        rule: RULE,
        key: key(&function.key.file, &format!("{name}({})", label.trim_matches('`'))),
        at: param.at.clone(),
        message,
        evidence,
        fix,
        legit_if: format!("callers outside the project leave it out; then export `{name}` from an entry point"),
        autofix,
    }
}

fn return_finding(function: &Function, returns: &Returns) -> Finding {
    let name = &function.key.name;
    let autofix = returns
        .non_nullish_type
        .clone()
        .map(|replacement| vec![FixOp::Replace(returns.at.clone(), replacement)])
        .unwrap_or_default();
    Finding {
        rule: RULE,
        key: key(&function.key.file, &format!("{name}:return")),
        at: returns.at.clone(),
        message: format!(
            "`{name}` declares `{}`, but never returns `null` or `undefined`",
            snippet(&returns.declared, 40)
        ),
        evidence: vec![
            "every `return` gives a value whose type rules out `null` and `undefined`, and the end of the body is \
             unreachable"
                .into(),
            format!("`{name}` is not reachable from an entry point"),
        ],
        fix: format!(
            "remove `null` and `undefined` from the return type of `{name}`, and the checks callers make on its result"
        ),
        legit_if: "a missing result is part of the contract and an implementation that returns one is planned".into(),
        autofix,
    }
}
