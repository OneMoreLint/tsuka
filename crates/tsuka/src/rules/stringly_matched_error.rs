use std::collections::{BTreeMap, BTreeSet, VecDeque};

use tsuka_semantic::facts::{ErrorTextCheck, SymbolKey, TextMatchMethod, ThrownError};

use super::{key, list_locations, snippet};
use crate::Finding;
use crate::index::Index;

pub(super) const RULE: &str = "stringly-matched-error";

const MAX_CALL_DEPTH: usize = 6;

/// Production `catch` / `.catch` branches that distinguish errors thrown by project code by matching their message
/// text (`e.message.includes(...)`, `.startsWith(...)`, `===`, etc.) instead of structured error classes or codes.
pub fn check(index: &Index) -> Vec<Finding> {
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
            let reachable = reachable_throws(check, &call_graph, &throws_by_fn);
            let matched: Vec<&ThrownError> =
                reachable.into_iter().filter(|thrown| matches_thrown(check, thrown)).collect();
            let Some(&first) = matched.first() else {
                continue;
            };
            findings.push(report(check, first, &matched));
        }
    }
    findings
}

fn add_sole_interface_edges<'a>(
    index: &'a Index<'a>,
    call_graph: &mut BTreeMap<&'a SymbolKey, BTreeSet<&'a SymbolKey>>,
) {
    let mut implementers: BTreeMap<&SymbolKey, Vec<&tsuka_semantic::facts::Class>> = BTreeMap::new();
    for &class in index.classes.values() {
        for entry in &class.implements {
            implementers.entry(&entry.target).or_default().push(class);
        }
    }
    for interface in index.interfaces.values() {
        let Some([only]) = implementers.get(&interface.key).map(Vec::as_slice) else {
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
    let mut out: Vec<&'a ThrownError> = check.inline_throws.iter().collect();
    let mut visited: BTreeSet<&SymbolKey> = BTreeSet::new();
    let mut queue: VecDeque<(&SymbolKey, usize)> = VecDeque::new();
    for callee in &check.try_callees {
        if visited.insert(callee) {
            queue.push_back((callee, 0));
        }
    }
    while let Some((current, depth)) = queue.pop_front() {
        if let Some(throws) = throws_by_fn.get(current) {
            out.extend(throws.iter().copied());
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

fn matches_thrown(check: &ErrorTextCheck, thrown: &ThrownError) -> bool {
    let cmp = |text: &str, needle: &str, method: TextMatchMethod| -> bool {
        match method {
            TextMatchMethod::Includes | TextMatchMethod::RegexTest => text.contains(needle),
            TextMatchMethod::StartsWith => text.starts_with(needle),
            TextMatchMethod::EndsWith => text.ends_with(needle),
            TextMatchMethod::Equals => text == needle,
        }
    };
    let check_part = |part: &str, method: TextMatchMethod| -> bool {
        if check.case_insensitive {
            cmp(&part.to_ascii_lowercase(), &check.needle.to_ascii_lowercase(), method)
        } else {
            cmp(part, &check.needle, method)
        }
    };
    match check.method {
        TextMatchMethod::Equals => {
            thrown.exact_message.as_deref().is_some_and(|m| check_part(m, TextMatchMethod::Equals))
        }
        TextMatchMethod::StartsWith => {
            thrown.message_parts.first().is_some_and(|first| check_part(first, TextMatchMethod::StartsWith))
        }
        TextMatchMethod::EndsWith => {
            thrown.message_parts.last().is_some_and(|last| check_part(last, TextMatchMethod::EndsWith))
        }
        TextMatchMethod::Includes | TextMatchMethod::RegexTest => {
            thrown.message_parts.iter().any(|part| check_part(part, check.method))
        }
    }
}

fn report(check: &ErrorTextCheck, first: &ThrownError, matched: &[&ThrownError]) -> Finding {
    let producer =
        first.from.as_ref().map(|k| format!("`{}`", k.name)).unwrap_or_else(|| format!("`{}`", first.at.file));
    let needle = snippet(&check.needle, 40);
    let key_owner = first
        .from
        .as_ref()
        .or(check.holder.as_ref())
        .map(|k| format!("{}#{}", k.file, k.name))
        .unwrap_or_else(|| check.at.file.clone());
    let finding_key = format!("{key_owner}:{}", check.needle.to_ascii_lowercase());
    let fix = match first.error_class.as_ref() {
        Some(cls) => format!(
            "match on `instanceof {}` or a typed `code` field on `{}` instead of its message text",
            cls.name, cls.name
        ),
        None => format!(
            "throw a dedicated `Error` subclass (or attach a typed `code` field) from {producer} and check it instead \
             of matching the message text"
        ),
    };
    Finding {
        rule: RULE,
        key: key(&check.at.file, &finding_key),
        at: check.at.clone(),
        message: format!(
            "distinguishes errors from {producer} by matching message text `\"{needle}\"` with `{}`",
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
