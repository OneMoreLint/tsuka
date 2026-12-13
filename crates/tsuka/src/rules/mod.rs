mod field_leak;
mod invariant_argument;
mod module_cycle;
mod overwide_contract;
mod pass_through;
mod semantic_clone;
mod single_impl_abstraction;
mod speculative_generic;
mod time_in_test;
mod undistinguished_error;
mod unused_contract_member;
mod write_only_state;

use tsuka_semantic::facts::Location;

use crate::Finding;
use crate::index::Index;

type Check = fn(&Index) -> Vec<Finding>;

/// The rules that check test files. The others only learn from them.
pub const TEST_RULES: &[&str] = &[time_in_test::RULE];

/// Every rule by name, in the order they run.
pub const RULES: &[(&str, Check)] = &[
    (field_leak::RULE, field_leak::check),
    (invariant_argument::RULE, invariant_argument::check),
    (module_cycle::RULE, module_cycle::check),
    (overwide_contract::RULE, overwide_contract::check),
    (pass_through::RULE, pass_through::check),
    (semantic_clone::RULE, semantic_clone::check),
    (single_impl_abstraction::RULE, single_impl_abstraction::check),
    (speculative_generic::RULE, speculative_generic::check),
    (time_in_test::RULE, time_in_test::check),
    (undistinguished_error::RULE, undistinguished_error::check),
    (unused_contract_member::RULE, unused_contract_member::check),
    (write_only_state::RULE, write_only_state::check),
];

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
