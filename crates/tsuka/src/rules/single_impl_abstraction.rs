use std::collections::{BTreeMap, BTreeSet};

use tsuka_semantic::facts::{Class, Import, Location, RefKind, SymbolKey};

use super::list_locations;
use crate::Finding;
use crate::graph;
use crate::index::Index;

pub(super) const RULE: &str = "single-impl-abstraction";

pub fn check(index: &Index) -> Vec<Finding> {
    let modules = Modules::new(index);
    let extended: BTreeSet<&SymbolKey> = index.interfaces.values().flat_map(|interface| &interface.extends).collect();
    let mut implementers: BTreeMap<&SymbolKey, Vec<&Class>> = BTreeMap::new();
    for &class in index.classes.values() {
        if let Some(base) = &class.extends {
            implementers.entry(base).or_default().push(class);
        }
        for iface in &class.implements {
            implementers.entry(iface).or_default().push(class);
        }
    }
    let interfaces = index
        .interfaces
        .values()
        .filter(|interface| !interface.callable)
        .map(|interface| (&interface.key, &interface.at));
    let abstract_classes = index
        .classes
        .values()
        .filter(|class| class.is_abstract && !class.decorated)
        .map(|class| (&class.key, &class.at));
    interfaces
        .chain(abstract_classes)
        .filter_map(|(key, at)| {
            let [only] = implementers.get(key).map_or(&[][..], Vec::as_slice) else {
                return None;
            };
            if !is_sole_implementation(index, key, only, &extended) || modules.is_port(index, key, &only.key.file) {
                return None;
            }
            Some(report(index, key, at, only))
        })
        .collect()
}

/// Whether `only` is the sole implementation of a closed abstraction: a module-level production class, with no
/// sub-interfaces extending `abstraction` and no other `implements`/`extends` references (such as test doubles).
pub(super) fn is_sole_implementation(
    index: &Index,
    abstraction: &SymbolKey,
    only: &Class,
    extended: &BTreeSet<&SymbolKey>,
) -> bool {
    if !only.module_level || index.in_test(&only.at) || index.is_public(abstraction) || extended.contains(abstraction) {
        return false;
    }
    index
        .refs_of(abstraction)
        .iter()
        .filter(|reference| matches!(reference.kind, RefKind::Implements | RefKind::Extends))
        .count()
        == 1
}

fn report(index: &Index, abstraction: &SymbolKey, at: &Location, class: &Class) -> Finding {
    let name = &abstraction.name;
    let class_name = &class.key.name;
    let is_interface = index.interfaces.contains_key(abstraction);
    let at_class = list_locations(std::iter::once(&class.at));
    let mut evidence = vec![
        format!(
            "`{class_name}` at {at_class} is its only implementation; no other class, object literal, assertion or \
             type argument makes one, tests included"
        ),
        format!("`{name}` is not reachable from an entry point"),
    ];
    let named: Vec<_> = index
        .refs_of(abstraction)
        .iter()
        .filter(|reference| reference.kind == RefKind::Type)
        .map(|reference| &reference.at)
        .collect();
    if !named.is_empty() {
        evidence.push(format!("named as a type at {}", list_locations(named.into_iter())));
    }
    let (message, fix) = if is_interface {
        (
            format!("`{name}` has one implementation, `{class_name}`"),
            format!("name `{class_name}` where `{name}` is named, and remove `{name}`"),
        )
    } else {
        (
            format!("abstract class `{name}` has one subclass, `{class_name}`"),
            format!("move the members of `{name}` into `{class_name}` and remove `{name}`"),
        )
    };
    Finding {
        rule: RULE,
        at: at.clone(),
        message,
        evidence,
        fix,
        legit_if: format!(
            "a second implementation is planned, or code outside the project implements `{name}`; then export it \
             from an entry point"
        ),
    }
}

/// Production modules and the declarations each one uses from the others, types included.
pub(super) struct Modules<'a> {
    position: BTreeMap<&'a str, usize>,
    edges: BTreeMap<(usize, usize), BTreeSet<&'a SymbolKey>>,
}

impl<'a> Modules<'a> {
    pub(super) fn new(index: &Index<'a>) -> Self {
        let production: Vec<_> =
            index.facts.files.iter().filter(|file| !file.test && !file.support && !file.generated).collect();
        let position: BTreeMap<&str, usize> =
            production.iter().enumerate().map(|(at, file)| (file.path.as_str(), at)).collect();
        let mut edges: BTreeMap<(usize, usize), BTreeSet<&SymbolKey>> = BTreeMap::new();
        for (from, file) in production.iter().enumerate() {
            for reference in file.refs.iter().filter(|reference| reference.import != Import::None) {
                if let Some(&to) = position.get(reference.to.file.as_str()).filter(|&&to| to != from) {
                    edges.entry((from, to)).or_default().insert(&reference.to);
                }
            }
        }
        Modules { position, edges }
    }

    /// Whether the abstraction inverts a dependency: its module does not depend on the implementation's, and
    /// naming the implementation where the abstraction is named would make a module cycle.
    pub(super) fn is_port(&self, index: &Index, abstraction: &SymbolKey, implementation_file: &str) -> bool {
        let (Some(&declared), Some(&implemented)) =
            (self.position.get(abstraction.file.as_str()), self.position.get(implementation_file))
        else {
            return false;
        };
        if declared == implemented {
            return false;
        }
        // Without the abstraction, which goes away with the change.
        let mut adjacency = vec![Vec::new(); self.position.len()];
        for (&(from, to), used) in &self.edges {
            if used.len() > 1 || !used.contains(abstraction) {
                adjacency[from].push(to);
            }
        }
        if graph::shortest_path(&adjacency, declared, implemented, |_| true).is_some() {
            return false;
        }
        let from_implemented = graph::reachable_from(&adjacency, implemented);
        index
            .refs_of(abstraction)
            .iter()
            .filter(|reference| reference.kind != RefKind::Implements)
            .filter_map(|reference| self.position.get(reference.at.file.as_str()))
            .any(|&user| user != implemented && from_implemented[user])
    }
}
