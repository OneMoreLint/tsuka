use std::collections::{BTreeMap, BTreeSet};

use tsuka_semantic::facts::{Instantiation, Location, MemberKind, SymbolKey};

use super::{Check, OVERWIDE, callable_key, callable_name, list, snippet};
use crate::index::Index;
use crate::{Finding, Profile, Rule};

pub(super) const RULE: Rule = Rule {
    name: "speculative-generic",
    profile: Profile::Experimental,
    category: OVERWIDE,
    summary: "Type parameters that every use sets to the same type.",
    check: Check(check),
    checks_tests: false,
};

/// Fewer uses do not show that a type parameter never varies.
const FEWEST_USES: usize = 3;

fn check(index: &Index<'_>) -> Vec<Finding> {
    let mut uses: BTreeMap<&SymbolKey, Vec<&Instantiation>> = BTreeMap::new();
    for file in &index.facts.files {
        for instantiation in &file.instantiations {
            uses.entry(&instantiation.target).or_default().push(instantiation);
        }
    }
    let functions = index.functions.values().map(|function| (&function.key, &function.at, &function.type_params));
    let classes = index.classes.values().map(|class| (&class.key, &class.at, &class.type_params));
    let interfaces = index.interfaces.values().map(|interface| (&interface.key, &interface.at, &interface.type_params));
    // A call through a base type names the base method, so an override's uses are out of sight.
    let extended: BTreeSet<&SymbolKey> = index.classes.values().filter_map(|class| class.extends.as_ref()).collect();
    let methods = index
        .classes
        .values()
        .filter(|class| !index.is_public(&class.key) && !extended.contains(&class.key))
        .flat_map(|class| &class.members)
        .filter(|member| member.kind == MemberKind::Method && !member.inherited)
        .map(|method| (&method.key, &method.at, &method.type_params));
    let mut findings = Vec::new();
    for (symbol, at, params) in functions.chain(classes).chain(interfaces).chain(methods) {
        // A generic passed around as a value is instantiated where it is called, out of sight.
        if params.is_empty() || index.is_public(symbol) || index.used_as_value(symbol) {
            continue;
        }
        let Some(uses) = uses
            .get(symbol)
            .filter(|uses| uses.len() >= FEWEST_USES && uses.iter().any(|used| !index.in_test(&used.at)))
        else {
            continue;
        };
        let Some((&first_use, rest)) = uses.split_first() else {
            continue;
        };
        let any_explicit = uses.iter().any(|used| used.explicit);
        for (position, param) in params.iter().enumerate() {
            // Unconstrained, non-defaulted type parameters inferred at every call site (such as `withLock<T>` or
            // `mapIterable<T, U>`) are idiomatic parametric utilities, not speculative abstractions.
            if !param.constrained && !param.has_default && !any_explicit {
                continue;
            }
            let first_arg = first_use.args.get(position);
            let Some(Some(first)) = first_arg else {
                continue;
            };
            if rest.iter().all(|used| used.args.get(position) == first_arg) {
                findings.push(report(index, symbol, at, &param.name, &first.shown, uses));
            }
        }
    }
    findings
}

fn report(
    index: &Index<'_>,
    symbol: &SymbolKey,
    at: &Location,
    param: &str,
    argument: &str,
    uses: &[&Instantiation],
) -> Finding {
    let name = callable_name(index, symbol);
    let shown = snippet(argument, 60);
    Finding {
        rule: &RULE,
        key: format!("{}<{param}>", callable_key(index, symbol)),
        at: at.clone(),
        message: format!("type parameter `{param}` of `{name}` is `{shown}` in every use"),
        evidence: vec![
            format!(
                "{} uses, tests included, give `{param}` the type `{shown}`: {}",
                uses.len(),
                list(uses.iter().map(|used| &used.at))
            ),
            format!("`{name}` is not passed around as a value and is not reachable from an entry point"),
        ],
        fix: format!("replace `{param}` with `{shown}` in `{name}` and remove the type parameter"),
        legit_if: format!(
            "code outside the project uses `{name}` with other types; then export it from an entry point"
        ),
        autofix: Vec::new(),
    }
}
