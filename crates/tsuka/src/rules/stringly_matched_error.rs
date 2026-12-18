use std::collections::{BTreeMap, BTreeSet, VecDeque};

use tsuka_semantic::facts::{ErrorMessage, ErrorTextCheck, SymbolKey, TextMatchMethod, ThrownError};

use super::{Check, OVERWIDE, key, list_locations, snippet};
use crate::index::Index;
use crate::{Finding, Profile, Rule, ends_with_ignore_ascii_case, starts_with_ignore_ascii_case};

pub(super) const RULE: Rule = Rule {
    name: "stringly-matched-error",
    profile: Profile::Experimental,
    category: OVERWIDE,
    summary: "Catch branches that distinguish project errors by matching message text instead of error types or codes.",
    check: Check(check),
    checks_tests: false,
};

const MAX_CALL_DEPTH: usize = 6;

/// Production `catch` / `.catch` branches that distinguish errors thrown by project code by matching their message
/// text (`e.message.includes(...)`, `.startsWith(...)`, `===`, etc.) instead of structured error classes or codes.
fn check(index: &Index<'_>) -> Vec<Finding> {
    let mut call_graph: BTreeMap<&SymbolKey, BTreeSet<&SymbolKey>> = BTreeMap::new();
    let mut throws_by_fn: BTreeMap<&SymbolKey, Vec<&ThrownError>> = BTreeMap::new();
    for file in index.production_files() {
        for edge in &file.call_edges {
            call_graph.entry(&edge.from).or_default().insert(&edge.to);
        }
        for thrown in &file.thrown_errors {
            if let Some(from) = &thrown.from {
                throws_by_fn.entry(from).or_default().push(thrown);
            }
        }
    }
    // Follow calls to sole-implementation interface methods to their implementing class method.
    add_sole_interface_edges(index, &mut call_graph);

    let mut findings = Vec::new();
    for file in index.production_files() {
        for check in &file.error_text_checks {
            if check.needle.len() < 3 || !check.needle.chars().any(|c| c.is_ascii_alphanumeric()) {
                continue;
            }
            let matched = reachable_throws(check, &call_graph, &throws_by_fn);
            let Some(&first) = matched.first() else {
                continue;
            };
            findings.push(report(check, first, &matched));
        }
    }
    findings
}

fn add_sole_interface_edges<'a>(index: &Index<'a>, call_graph: &mut BTreeMap<&'a SymbolKey, BTreeSet<&'a SymbolKey>>) {
    for interface in index.interfaces.values() {
        let Some([only]) = index.implementers.get(&interface.key).map(Vec::as_slice) else {
            continue;
        };
        for iface_member in &interface.members {
            if let Some(impl_member) = only.members.iter().find(|m| m.key.name == iface_member.key.name) {
                call_graph.entry(&iface_member.key).or_default().insert(&impl_member.key);
            }
        }
    }
}

fn reachable_throws<'a>(
    check: &'a ErrorTextCheck,
    call_graph: &BTreeMap<&'a SymbolKey, BTreeSet<&'a SymbolKey>>,
    throws_by_fn: &BTreeMap<&'a SymbolKey, Vec<&'a ThrownError>>,
) -> Vec<&'a ThrownError> {
    let mut out: Vec<&'a ThrownError> =
        check.inline_throws.iter().filter(|thrown| matches_thrown(check, thrown)).collect();
    let mut visited: BTreeSet<&SymbolKey> = BTreeSet::new();
    let mut queue: VecDeque<(&SymbolKey, usize)> = VecDeque::new();
    for callee in &check.try_callees {
        if visited.insert(callee) {
            queue.push_back((callee, 0));
        }
    }
    while let Some((current, depth)) = queue.pop_front() {
        if let Some(throws) = throws_by_fn.get(current) {
            out.extend(throws.iter().copied().filter(|thrown| matches_thrown(check, thrown)));
        }
        if depth >= MAX_CALL_DEPTH {
            continue;
        }
        if let Some(nexts) = call_graph.get(current) {
            for &next in nexts {
                if visited.insert(next) {
                    queue.push_back((next, depth + 1));
                }
            }
        }
    }
    out
}

fn matches_part(check: &ErrorTextCheck, part: &str) -> bool {
    let needle = check.needle.as_str();
    match (check.method, check.case_insensitive) {
        (TextMatchMethod::Equals, false) => part == needle,
        (TextMatchMethod::Equals, true) => part.eq_ignore_ascii_case(needle),
        (TextMatchMethod::StartsWith, false) => part.starts_with(needle),
        (TextMatchMethod::StartsWith, true) => starts_with_ignore_ascii_case(part, needle),
        (TextMatchMethod::EndsWith, false) => part.ends_with(needle),
        (TextMatchMethod::EndsWith, true) => ends_with_ignore_ascii_case(part, needle),
        (TextMatchMethod::Includes | TextMatchMethod::RegexTest, false) => part.contains(needle),
        (TextMatchMethod::Includes | TextMatchMethod::RegexTest, true) => {
            needle.is_empty()
                || part.as_bytes().windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
        }
    }
}

fn matches_thrown(check: &ErrorTextCheck, thrown: &ThrownError) -> bool {
    match check.method {
        TextMatchMethod::Equals => match &thrown.message {
            ErrorMessage::Exact(msg) => matches_part(check, msg),
            ErrorMessage::Parts(_) => false,
        },
        TextMatchMethod::StartsWith => thrown.message.parts().first().is_some_and(|first| matches_part(check, first)),
        TextMatchMethod::EndsWith => thrown.message.parts().last().is_some_and(|last| matches_part(check, last)),
        TextMatchMethod::Includes | TextMatchMethod::RegexTest => {
            thrown.message.parts().iter().any(|part| matches_part(check, part))
        }
    }
}

fn report(check: &ErrorTextCheck, first: &ThrownError, matched: &[&ThrownError]) -> Finding {
    let producer = first.from.as_ref().map_or(first.at.file.as_str(), |k| k.name.as_str());
    let needle = snippet(&check.needle, 40);
    let needle_lower = check.needle.to_ascii_lowercase();
    let finding_key = match first.from.as_ref().or(check.holder.as_ref()) {
        Some(owner) => key(&check.at.file, format_args!("{}#{}:{needle_lower}", owner.file, owner.name)),
        None => key(&check.at.file, format_args!("{}:{needle_lower}", check.at.file)),
    };
    let fix = match first.error_class.as_ref() {
        Some(cls) => format!(
            "match on `instanceof {}` or a typed `code` field on `{}` instead of its message text",
            cls.name, cls.name
        ),
        None => format!(
            "throw a dedicated `Error` subclass (or attach a typed `code` field) from `{producer}` and check it \
             instead of matching the message text"
        ),
    };
    Finding {
        rule: &RULE,
        key: finding_key,
        at: check.at.clone(),
        message: format!(
            "distinguishes errors from `{producer}` by matching message text `\"{needle}\"` with `{}`",
            check.method.label()
        ),
        evidence: vec![
            format!("matches thrown message at {}", list_locations(matched.iter().map(|thrown| &thrown.at))),
            "error messages are prose for humans: rewording the message silently breaks this branch".to_owned(),
        ],
        fix,
        legit_if: "the error text originates outside this project and exposes no error class or code to match on"
            .to_owned(),
        autofix: Vec::new(),
    }
}
