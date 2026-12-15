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

use crate::Finding;
use crate::index::Index;

type Check = fn(&Index) -> Vec<Finding>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Slop,
    Architecture,
    Experimental,
}

impl Profile {
    pub const ALL: [Profile; 3] = [Profile::Slop, Profile::Architecture, Profile::Experimental];

    pub fn name(self) -> &'static str {
        match self {
            Profile::Slop => "slop",
            Profile::Architecture => "architecture",
            Profile::Experimental => "experimental",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Profile::Slop => "the rules with the highest precision on code that coding agents write",
            Profile::Architecture => "module and state structure; disputable on idiomatic code",
            Profile::Experimental => "rules still being tuned on the corpus; expect more false positives",
        }
    }

    /// Findings of the `slop` rules are errors; the others are warnings.
    pub(crate) fn severity(self) -> Severity {
        if self == Profile::Slop { Severity::Error } else { Severity::Warning }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

pub struct Rule {
    pub name: &'static str,
    pub profile: Profile,
    pub category: &'static str,
    pub summary: &'static str,
    pub(crate) check: Check,
}

impl Rule {
    /// The comment that silences one of its findings.
    pub(crate) fn suppress(&self) -> String {
        format!("// tsuka-ignore[{}]: <reason>", self.name)
    }

    pub(crate) fn docs_url(&self) -> String {
        format!("https://github.com/OneMoreLint/tsuka/blob/main/docs/rules/{}.md", self.name)
    }
}

const HOLLOW: &str = "Hollow layers";
const OVERWIDE: &str = "Overwide interfaces";
const STATE: &str = "State & layers";

/// Every rule, in the order they run.
pub const RULES: &[Rule] = &[
    Rule {
        name: blocking_in_async::RULE,
        profile: Profile::Experimental,
        category: "Async safety",
        summary: "Async functions that call blocking Node.js APIs directly or through synchronous helpers.",
        check: blocking_in_async::check,
    },
    Rule {
        name: fake_implementation::RULE,
        profile: Profile::Experimental,
        category: HOLLOW,
        summary: "Reachable production functions that return a constant or do nothing under a placeholder comment.",
        check: fake_implementation::check,
    },
    Rule {
        name: field_leak::RULE,
        profile: Profile::Architecture,
        category: STATE,
        summary: "Class fields and exported objects that other modules change.",
        check: field_leak::check,
    },
    Rule {
        name: inert_config_field::RULE,
        profile: Profile::Experimental,
        category: STATE,
        summary: "Configuration fields loaded in production that no production code ever reads.",
        check: inert_config_field::check,
    },
    Rule {
        name: invariant_argument::RULE,
        profile: Profile::Experimental,
        category: OVERWIDE,
        summary: "Parameters that get the same value in every call, are never passed, or always override their \
                  default.",
        check: invariant_argument::check,
    },
    Rule {
        name: module_cycle::RULE,
        profile: Profile::Architecture,
        category: STATE,
        summary: "Runtime import cycles between files or sibling directories.",
        check: module_cycle::check,
    },
    Rule {
        name: overwide_contract::RULE,
        profile: Profile::Slop,
        category: OVERWIDE,
        summary: "Parameters that admit `null` or `undefined` no call passes, and nullable returns that never \
                  return either.",
        check: overwide_contract::check,
    },
    Rule {
        name: pass_through::RULE,
        profile: Profile::Slop,
        category: HOLLOW,
        summary: "Functions that forward their parameters unchanged to another function.",
        check: pass_through::check,
    },
    Rule {
        name: pass_through_layer::RULE,
        profile: Profile::Experimental,
        category: HOLLOW,
        summary: "Classes where most public methods just forward unchanged to a single internal dependency.",
        check: pass_through_layer::check,
    },
    Rule {
        name: semantic_clone::RULE,
        profile: Profile::Slop,
        category: "Duplication",
        summary: "Functions and methods whose bodies match once locals are renamed.",
        check: semantic_clone::check,
    },
    Rule {
        name: single_impl_abstraction::RULE,
        profile: Profile::Architecture,
        category: HOLLOW,
        summary: "Internal interfaces and abstract classes with one implementation and no test double.",
        check: single_impl_abstraction::check,
    },
    Rule {
        name: speculative_generic::RULE,
        profile: Profile::Experimental,
        category: OVERWIDE,
        summary: "Type parameters that every use sets to the same type.",
        check: speculative_generic::check,
    },
    Rule {
        name: stringly_matched_error::RULE,
        profile: Profile::Experimental,
        category: OVERWIDE,
        summary: "Catch branches that distinguish project errors by matching message text instead of error types or \
                  codes.",
        check: stringly_matched_error::check,
    },
    Rule {
        name: time_in_test::RULE,
        profile: Profile::Experimental,
        category: "Tests",
        summary: "Unit tests that read the real clock or wait for real time without fake timers.",
        check: time_in_test::check,
    },
    Rule {
        name: undistinguished_error::RULE,
        profile: Profile::Slop,
        category: OVERWIDE,
        summary: "Internal `Error` subclasses that no code tells apart from other errors.",
        check: undistinguished_error::check,
    },
    Rule {
        name: unused_contract_member::RULE,
        profile: Profile::Experimental,
        category: OVERWIDE,
        summary: "Interface members that no code uses through the interface.",
        check: unused_contract_member::check,
    },
    Rule {
        name: write_only_state::RULE,
        profile: Profile::Experimental,
        category: STATE,
        summary: "Class fields and exported variables that code writes and nothing reads.",
        check: write_only_state::check,
    },
];

pub fn rule(name: &str) -> Option<&'static Rule> {
    RULES.iter().find(|rule| rule.name == name)
}

/// The rules that check test files. The others only learn from them.
pub const TEST_RULES: &[&str] = &[time_in_test::RULE];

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
}
