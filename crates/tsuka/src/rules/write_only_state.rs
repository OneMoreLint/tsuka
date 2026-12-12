use tsuka_semantic::facts::{Access, Location, MemberKind, RefKind, SymbolKey};

use super::list_locations;
use crate::Finding;
use crate::index::Index;

pub(super) const RULE: &str = "write-only-state";

pub fn check(index: &Index) -> Vec<Finding> {
    let mut findings = Vec::new();
    for class in index.classes.values() {
        if class.decorated || index.is_public(&class.key) || index.read_whole(&class.key) {
            continue;
        }
        for field in &class.members {
            if field.kind != MemberKind::Field
                || field.access == Access::Private
                || field.decorated
                || field.inherited
                || index.read_structurally(&field.key.name)
            {
                continue;
            }
            let owner = format!("`{}.{}`", class.key.name, field.key.name);
            findings.extend(write_only(index, &field.key, &field.at, &owner, &class.key.name));
        }
    }
    for file in &index.facts.files {
        for variable in &file.mutable_exports {
            if !index.is_public(&variable.key) {
                let name = format!("`{}`", variable.key.name);
                findings.extend(write_only(index, &variable.key, &variable.at, &name, &variable.key.name));
            }
        }
    }
    findings
}

/// `exported` is what an entry point would have to export for the state to be read outside the project.
fn write_only(index: &Index, key: &SymbolKey, at: &Location, name: &str, exported: &str) -> Option<Finding> {
    let refs: Vec<_> = index
        .refs_of(key)
        .iter()
        .filter(|reference| !(reference.mapped_receiver && reference.kind == RefKind::Write))
        .collect();
    if refs.is_empty() || refs.iter().any(|reference| reference.kind != RefKind::Write) {
        return None;
    }
    Some(Finding {
        rule: RULE,
        at: at.clone(),
        message: format!("{name} is written but never read"),
        evidence: vec![
            format!("written at {}", list_locations(refs.iter().map(|reference| &reference.at))),
            format!(
                "no code, tests included, reads it by name or reads the whole object; `{exported}` is not reachable \
                 from an entry point"
            ),
        ],
        fix: format!("remove {name} and the assignments to it"),
        legit_if: format!(
            "code outside the project reads it, then export `{exported}` from an entry point; or a serializer or \
             framework reads it without naming it"
        ),
    })
}
