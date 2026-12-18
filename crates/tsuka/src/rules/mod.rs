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

use std::fmt::{self, Write as _};

use tsuka_semantic::facts::Location;

use crate::index::Index;
use crate::{Finding, Rule};

#[derive(Clone, Copy)]
pub(crate) struct Check(pub(crate) fn(&Index<'_>) -> Vec<Finding>);

impl fmt::Debug for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Check(..)")
    }
}

const HOLLOW: &str = "Hollow layers";
const OVERWIDE: &str = "Overwide interfaces";
const STATE: &str = "State & layers";

/// Every rule, in the order they run.
pub const RULES: &[Rule] = &[
    blocking_in_async::RULE,
    fake_implementation::RULE,
    field_leak::RULE,
    inert_config_field::RULE,
    invariant_argument::RULE,
    module_cycle::RULE,
    overwide_contract::RULE,
    pass_through::RULE,
    pass_through_layer::RULE,
    semantic_clone::RULE,
    single_impl_abstraction::RULE,
    speculative_generic::RULE,
    stringly_matched_error::RULE,
    time_in_test::RULE,
    undistinguished_error::RULE,
    unused_contract_member::RULE,
    write_only_state::RULE,
];

pub fn rule(name: &str) -> Option<&'static Rule> {
    RULES.iter().find(|rule| rule.name == name)
}

/// A finding's key: the file and name of the declaration it is about.
fn key(file: &str, name: impl fmt::Display) -> String {
    format!("{file}#{name}")
}

/// Source text on one line, cut to `max_len` characters so it fits in a message.
fn snippet(text: &str, max_len: usize) -> String {
    let mut line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((end, _)) = line.char_indices().nth(max_len) {
        line.truncate(end);
        line.push('…');
    }
    line
}

/// Up to three items and how many more there are.
fn list<T: fmt::Display>(items: impl ExactSizeIterator<Item = T>) -> String {
    const SHOWN: usize = 3;
    let total = items.len();
    let mut text = String::new();
    for (index, item) in items.take(SHOWN).enumerate() {
        if index > 0 {
            text.push_str(", ");
        }
        let _ = write!(text, "{item}");
    }
    if total > SHOWN {
        let _ = write!(text, ", … (+{})", total - SHOWN);
    }
    text
}

fn list_locations<'a>(locations: impl IntoIterator<Item = &'a Location, IntoIter: ExactSizeIterator>) -> String {
    list(locations.into_iter())
}

fn list_names<'a>(names: impl IntoIterator<Item = &'a str, IntoIter: ExactSizeIterator>) -> String {
    struct Backtick<'a>(&'a str);

    impl fmt::Display for Backtick<'_> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "`{}`", self.0)
        }
    }

    list(names.into_iter().map(Backtick))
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
