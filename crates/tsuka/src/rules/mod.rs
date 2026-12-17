// korsai-ignore-file[wide-directory]: one independent module per rule

mod blocking_in_async;
mod fake_implementation;
mod field_leak;
mod inert_config_field;
mod invariant_argument;
mod module_cycle;
mod overwide_contract;
mod pass_through;
mod pass_through_layer;
mod semantic_clone;
mod single_impl_abstraction;
mod speculative_generic;
mod stringly_matched_error;
mod time_in_test;
mod undistinguished_error;
mod unused_contract_member;
mod write_only_state;

use tsuka_semantic::facts::Location;

use crate::index::Index;
use crate::{Finding, Profile, Rule};

pub(crate) type Check = fn(&Index) -> Vec<Finding>;

const HOLLOW: &str = "Hollow layers";
const OVERWIDE: &str = "Overwide interfaces";
const STATE: &str = "State & layers";

const BLOCKING_IN_ASYNC: Rule = Rule {
    name: "blocking-in-async",
    profile: Profile::Experimental,
    category: "Async safety",
    summary: "Async functions that call blocking Node.js APIs directly or through synchronous helpers.",
};
const FAKE_IMPLEMENTATION: Rule = Rule {
    name: "fake-implementation",
    profile: Profile::Experimental,
    category: HOLLOW,
    summary: "Reachable production functions that return a constant or do nothing under a placeholder comment.",
};
const FIELD_LEAK: Rule = Rule {
    name: "field-leak",
    profile: Profile::Architecture,
    category: STATE,
    summary: "Class fields and exported objects that other modules change.",
};
const INERT_CONFIG_FIELD: Rule = Rule {
    name: "inert-config-field",
    profile: Profile::Experimental,
    category: STATE,
    summary: "Configuration fields loaded in production that no production code ever reads.",
};
const INVARIANT_ARGUMENT: Rule = Rule {
    name: "invariant-argument",
    profile: Profile::Experimental,
    category: OVERWIDE,
    summary: "Parameters that get the same value in every call, are never passed, or always override their default.",
};
const MODULE_CYCLE: Rule = Rule {
    name: "module-cycle",
    profile: Profile::Architecture,
    category: STATE,
    summary: "Runtime import cycles between files or sibling directories.",
};
const OVERWIDE_CONTRACT: Rule = Rule {
    name: "overwide-contract",
    profile: Profile::Slop,
    category: OVERWIDE,
    summary: "Parameters that admit `null` or `undefined` no call passes, and nullable returns that never return either.",
};
const PASS_THROUGH: Rule = Rule {
    name: "pass-through",
    profile: Profile::Slop,
    category: HOLLOW,
    summary: "Functions that forward their parameters unchanged to another function.",
};
const PASS_THROUGH_LAYER: Rule = Rule {
    name: "pass-through-layer",
    profile: Profile::Experimental,
    category: HOLLOW,
    summary: "Classes where most public methods just forward unchanged to a single internal dependency.",
};
const SEMANTIC_CLONE: Rule = Rule {
    name: "semantic-clone",
    profile: Profile::Slop,
    category: "Duplication",
    summary: "Functions and methods whose bodies match once locals are renamed.",
};
const SINGLE_IMPL_ABSTRACTION: Rule = Rule {
    name: "single-impl-abstraction",
    profile: Profile::Architecture,
    category: HOLLOW,
    summary: "Internal interfaces and abstract classes with one implementation and no test double.",
};
const SPECULATIVE_GENERIC: Rule = Rule {
    name: "speculative-generic",
    profile: Profile::Experimental,
    category: OVERWIDE,
    summary: "Type parameters that every use sets to the same type.",
};
const STRINGLY_MATCHED_ERROR: Rule = Rule {
    name: "stringly-matched-error",
    profile: Profile::Experimental,
    category: OVERWIDE,
    summary: "Catch branches that distinguish project errors by matching message text instead of error types or codes.",
};
const TIME_IN_TEST: Rule = Rule {
    name: "time-in-test",
    profile: Profile::Experimental,
    category: "Tests",
    summary: "Unit tests that read the real clock or wait for real time without fake timers.",
};
const UNDISTINGUISHED_ERROR: Rule = Rule {
    name: "undistinguished-error",
    profile: Profile::Slop,
    category: OVERWIDE,
    summary: "Internal `Error` subclasses that no code tells apart from other errors.",
};
const UNUSED_CONTRACT_MEMBER: Rule = Rule {
    name: "unused-contract-member",
    profile: Profile::Experimental,
    category: OVERWIDE,
    summary: "Interface members that no code uses through the interface.",
};
const WRITE_ONLY_STATE: Rule = Rule {
    name: "write-only-state",
    profile: Profile::Experimental,
    category: STATE,
    summary: "Class fields and exported variables that code writes and nothing reads.",
};

/// Every rule, in the order they run.
pub const RULES: &[Rule] = &[
    BLOCKING_IN_ASYNC,
    FAKE_IMPLEMENTATION,
    FIELD_LEAK,
    INERT_CONFIG_FIELD,
    INVARIANT_ARGUMENT,
    MODULE_CYCLE,
    OVERWIDE_CONTRACT,
    PASS_THROUGH,
    PASS_THROUGH_LAYER,
    SEMANTIC_CLONE,
    SINGLE_IMPL_ABSTRACTION,
    SPECULATIVE_GENERIC,
    STRINGLY_MATCHED_ERROR,
    TIME_IN_TEST,
    UNDISTINGUISHED_ERROR,
    UNUSED_CONTRACT_MEMBER,
    WRITE_ONLY_STATE,
];

pub(crate) const CHECKS: &[(&Rule, Check)] = &[
    (&BLOCKING_IN_ASYNC, blocking_in_async::check),
    (&FAKE_IMPLEMENTATION, fake_implementation::check),
    (&FIELD_LEAK, field_leak::check),
    (&INERT_CONFIG_FIELD, inert_config_field::check),
    (&INVARIANT_ARGUMENT, invariant_argument::check),
    (&MODULE_CYCLE, module_cycle::check),
    (&OVERWIDE_CONTRACT, overwide_contract::check),
    (&PASS_THROUGH, pass_through::check),
    (&PASS_THROUGH_LAYER, pass_through_layer::check),
    (&SEMANTIC_CLONE, semantic_clone::check),
    (&SINGLE_IMPL_ABSTRACTION, single_impl_abstraction::check),
    (&SPECULATIVE_GENERIC, speculative_generic::check),
    (&STRINGLY_MATCHED_ERROR, stringly_matched_error::check),
    (&TIME_IN_TEST, time_in_test::check),
    (&UNDISTINGUISHED_ERROR, undistinguished_error::check),
    (&UNUSED_CONTRACT_MEMBER, unused_contract_member::check),
    (&WRITE_ONLY_STATE, write_only_state::check),
];

pub fn rule(name: &str) -> Option<&'static Rule> {
    RULES.iter().find(|rule| rule.name == name)
}

/// The rules that check test files. The others only learn from them.
pub const TEST_RULES: &[&str] = &[TIME_IN_TEST.name];

/// A finding's key: the file and name of the declaration it is about.
fn key(file: &str, name: &str) -> String {
    format!("{file}#{name}")
}

/// Source text on one line, cut to `max_len` characters so it fits in a message.
fn snippet(text: &str, max_len: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(max_len) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

/// Up to three items and how many more there are.
fn list(items: impl ExactSizeIterator<Item = String>) -> String {
    const SHOWN: usize = 3;
    let total = items.len();
    let mut text = items.take(SHOWN).collect::<Vec<_>>().join(", ");
    if total > SHOWN {
        text.push_str(&format!(", … (+{})", total - SHOWN));
    }
    text
}

fn list_locations<'a>(locations: impl IntoIterator<Item = &'a Location, IntoIter: ExactSizeIterator>) -> String {
    list(locations.into_iter().map(|at| format!("{}:{}:{}", at.file, at.line, at.column)))
}

fn list_names<'a>(names: impl IntoIterator<Item = &'a str, IntoIter: ExactSizeIterator>) -> String {
    list(names.into_iter().map(|name| format!("`{name}`")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_has_a_docs_page() {
        let docs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/rules");
        for rule in RULES {
            assert!(docs.join(format!("{}.md", rule.name)).is_file(), "docs/rules/{}.md is missing", rule.name);
        }
    }

    #[test]
    fn rules_and_checks_stay_in_lockstep() {
        let rule_names: Vec<&str> = RULES.iter().map(|rule| rule.name).collect();
        let check_names: Vec<&str> = CHECKS.iter().map(|(rule, _)| rule.name).collect();
        assert_eq!(rule_names, check_names);
    }
}
