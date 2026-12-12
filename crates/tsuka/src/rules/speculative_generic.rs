use std::collections::BTreeMap;

use tsuka_semantic::facts::{Instantiation, Location, SymbolKey};

use super::list_locations;
use crate::Finding;
use crate::index::Index;

pub(super) const RULE: &str = "speculative-generic";

/// Fewer uses do not show that a type parameter never varies.
const FEWEST_USES: usize = 3;

pub fn check(index: &Index) -> Vec<Finding> {
    let mut uses: BTreeMap<&SymbolKey, Vec<&Instantiation>> = BTreeMap::new();
    for file in &index.facts.files {
        for instantiation in &file.instantiations {
            uses.entry(&instantiation.target).or_default().push(instantiation);
        }
    }
    let functions = index.functions.values().map(|function| (&function.key, &function.at, &function.type_params));
    let classes = index.classes.values().map(|class| (&class.key, &class.at, &class.type_params));
    let interfaces = index.interfaces.values().map(|interface| (&interface.key, &interface.at, &interface.type_params));
    let mut findings = Vec::new();
    for (key, at, params) in functions.chain(classes).chain(interfaces) {
        // A generic passed around as a value is instantiated where it is called, out of sight.
        if params.is_empty() || index.is_public(key) || index.used_as_value(key) {
            continue;
        }
        let Some(uses) =
            uses.get(key).filter(|uses| uses.len() >= FEWEST_USES && uses.iter().any(|used| !index.in_test(&used.at)))
        else {
            continue;
        };
        let any_explicit = uses.iter().any(|used| used.explicit);
        for (position, param) in params.iter().enumerate() {
            // Unconstrained, non-defaulted type parameters inferred at every call site (such as `withLock<T>` or
            // `mapIterable<T, U>`) are idiomatic parametric utilities, not speculative abstractions.
            if !param.constrained && !param.has_default && !any_explicit {
                continue;
            }
            let Some(Some(first)) = uses[0].args.get(position) else {
                continue;
            };
            if uses.iter().all(|used| used.args.get(position) == uses[0].args.get(position)) {
                findings.push(report(key, at, &param.name, &first.shown, uses));
            }
        }
    }
    findings
}

fn report(key: &SymbolKey, at: &Location, param: &str, argument: &str, uses: &[&Instantiation]) -> Finding {
    let name = &key.name;
    let shown = short_type(argument);
    Finding {
        rule: RULE,
        at: at.clone(),
        message: format!("type parameter `{param}` of `{name}` is `{shown}` in every use"),
        evidence: vec![
            format!(
                "{} uses, tests included, give `{param}` the type `{shown}`: {}",
                uses.len(),
                list_locations(uses.iter().map(|used| &used.at))
            ),
            format!("`{name}` is not passed around as a value and is not reachable from an entry point"),
        ],
        fix: format!("replace `{param}` with `{shown}` in `{name}` and remove the type parameter"),
        legit_if: format!(
            "code outside the project uses `{name}` with other types; then export it from an entry point"
        ),
    }
}

fn short_type(text: &str) -> String {
    const LONGEST: usize = 60;
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}
