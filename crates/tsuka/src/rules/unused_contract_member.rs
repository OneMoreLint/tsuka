use std::collections::BTreeMap;

use tsuka_semantic::facts::{Class, Interface, Location, Member, RefKind};

use super::{list_locations, list_names, single_impl_abstraction};
use crate::Finding;
use crate::index::Index;

pub(super) const RULE: &str = "unused-contract-member";

/// Interfaces that classes implement. An interface no class implements describes data, and its unused members
/// are a matter for other linters.
pub fn check(index: &Index) -> Vec<Finding> {
    let mut findings = Vec::new();
    for interface in index.interfaces.values() {
        let key = &interface.key;
        if interface.callable
            || index.is_public(key)
            || index.read_whole(key)
            || index.refs_of(key).iter().any(|reference| reference.kind == RefKind::Keys)
        {
            continue;
        }
        let classes: Vec<&Class> =
            index.classes.values().copied().filter(|class| class.implements.contains(key)).collect();
        // The whole interface goes; its members need no finding of their own.
        if classes.is_empty()
            || (classes.len() == 1 && single_impl_abstraction::sole_implementation(index, key).is_some())
        {
            continue;
        }
        let unused: Vec<&Member> = interface
            .members
            .iter()
            .filter(|member| {
                !member.inherited
                    && index.refs_of(&member.key).is_empty()
                    && !index.read_structurally(&member.key.name)
                    && !used_on_union(index, &classes, &member.key.name)
            })
            .collect();
        if !unused.is_empty() && unused.len() == interface.members.len() {
            findings.push(unused_interface(interface, &classes));
        } else {
            findings.extend(unused.into_iter().map(|member| unused_member(index, interface, member, &classes)));
        }
    }
    findings
}

fn unused_interface(interface: &Interface, classes: &[&Class]) -> Finding {
    let name = &interface.key.name;
    let implementers = list_names(classes.iter().map(|class| class.key.name.as_str()));
    Finding {
        rule: RULE,
        at: interface.at.clone(),
        message: format!("no member of `{name}` is used through `{name}`"),
        evidence: vec![
            format!(
                "{implementers} implement `{name}`, but no code, tests included, reaches a member through it or reads \
                 one by name from a value of another type"
            ),
            format!("`{name}` is not reachable from an entry point"),
        ],
        fix: format!("remove `{name}` and its `implements` clauses; where it is named as a type, name the classes"),
        legit_if: format!(
            "code outside the project uses the classes through `{name}`; then export it from an entry point"
        ),
    }
}

fn unused_member(index: &Index, interface: &Interface, member: &Member, classes: &[&Class]) -> Finding {
    let contract = &interface.key.name;
    let name = &member.key.name;
    let implementers = list_names(classes.iter().map(|class| class.key.name.as_str()));
    let direct: Vec<&Location> = classes
        .iter()
        .flat_map(|class| &class.members)
        .filter(|implemented| &implemented.key.name == name)
        .flat_map(|implemented| index.refs_of(&implemented.key))
        .map(|reference| &reference.at)
        .collect();
    let (used, fix) = if direct.is_empty() {
        (
            format!("nothing uses `{name}` on {implementers} either"),
            format!("remove `{name}` from `{contract}` and from the classes"),
        )
    } else {
        (
            format!("code uses `{name}` on the classes directly, at {}", list_locations(direct.into_iter())),
            format!("remove `{name}` from `{contract}`; the classes keep it"),
        )
    };
    Finding {
        rule: RULE,
        at: member.at.clone(),
        message: format!("`{contract}.{name}` is never used through `{contract}`"),
        evidence: vec![
            format!(
                "{implementers} implement `{contract}`, but no code, tests included, reaches `{name}` through it or \
                 reads `{name}` by name from a value of another type"
            ),
            used,
            format!("`{contract}` is not reachable from an entry point"),
        ],
        fix,
        legit_if: format!(
            "code outside the project calls `{name}` through `{contract}`; then export `{contract}` from an entry point"
        ),
    }
}

/// When TypeScript infers a value as a union of implementing classes (`A | B`), accessing `x.member` resolves to
/// both `A.member` and `B.member` at the same location rather than `Interface.member`.
fn used_on_union(index: &Index, classes: &[&Class], name: &str) -> bool {
    let mut sites: BTreeMap<&Location, usize> = BTreeMap::new();
    for class in classes {
        for member in class.members.iter().filter(|member| member.key.name == name) {
            for reference in index.refs_of(&member.key) {
                let count = sites.entry(&reference.at).or_default();
                *count += 1;
                if *count >= 2 {
                    return true;
                }
            }
        }
    }
    false
}
