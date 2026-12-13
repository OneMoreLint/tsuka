use tsuka_semantic::facts::{Location, MemberKind, RefKind, SymbolKey};

use super::{key, list_locations};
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
                || field.is_private
                || field.decorated
                || field.inherited
                || index.read_structurally(&field.key.name)
            {
                continue;
            }
            if let Some(writes) = only_writes(index, &field.key) {
                let name = format!("{}.{}", class.key.name, field.key.name);
                findings.push(report(key(&field.key.file, &name), &name, &field.at, writes, &class.key.name));
            }
        }
    }
    for file in &index.facts.files {
        for variable in &file.mutable_exports {
            if !index.is_public(&variable.key)
                && let Some(writes) = only_writes(index, &variable.key)
            {
                let name = &variable.key.name;
                findings.push(report(key(&variable.key.file, name), name, &variable.at, writes, name));
            }
        }
    }
    findings
}

/// Where the state is written, if nothing reads it. Writes through a mapped type, such as `Partial<T>`, do not
/// count: they fill in some other object.
fn only_writes<'a>(index: &Index<'a>, key: &SymbolKey) -> Option<Vec<&'a Location>> {
    let refs = index.refs_of(key);
    if refs.is_empty() || refs.iter().any(|reference| reference.kind != RefKind::Write) {
        return None;
    }
    let writes: Vec<&Location> =
        refs.iter().filter(|reference| !reference.mapped_receiver).map(|reference| &reference.at).collect();
    (!writes.is_empty()).then_some(writes)
}

/// `exported` is what an entry point would have to export for the state to be read outside the project.
fn report(key: String, name: &str, at: &Location, writes: Vec<&Location>, exported: &str) -> Finding {
    Finding {
        rule: RULE,
        key,
        at: at.clone(),
        message: format!("`{name}` is written but never read"),
        evidence: vec![
            format!("written at {}", list_locations(writes)),
            format!(
                "no code, tests included, reads it by name or reads the whole object; `{exported}` is not reachable \
                 from an entry point"
            ),
        ],
        fix: format!("remove `{name}` and the assignments to it"),
        legit_if: format!(
            "code outside the project reads it, then export `{exported}` from an entry point; or a serializer or \
             framework reads it without naming it"
        ),
    }
}
