use tsuka_semantic::facts::{Location, MemberKind, RefKind, SymbolKey};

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
                || field.is_private
                || field.decorated
                || field.inherited
                || index.read_structurally(&field.key.name)
            {
                continue;
            }
            findings.extend(write_only(
                index,
                &field.key,
                &field.at,
                || format!("`{}.{}`", class.key.name, field.key.name),
                &class.key.name,
            ));
        }
    }
    for file in &index.facts.files {
        for variable in &file.mutable_exports {
            if !index.is_public(&variable.key) {
                findings.extend(write_only(
                    index,
                    &variable.key,
                    &variable.at,
                    || format!("`{}`", variable.key.name),
                    &variable.key.name,
                ));
            }
        }
    }
    findings
}

/// `exported` is what an entry point would have to export for the state to be read outside the project.
fn write_only(
    index: &Index,
    key: &SymbolKey,
    at: &Location,
    format_name: impl FnOnce() -> String,
    exported: &str,
) -> Option<Finding> {
    let raw = index.refs_of(key);
    if raw.is_empty() || raw.iter().any(|reference| reference.kind != RefKind::Write) {
        return None;
    }
    let writes: Vec<&Location> =
        raw.iter().filter(|reference| !reference.mapped_receiver).map(|reference| &reference.at).collect();
    if writes.is_empty() {
        return None;
    }
    let name = format_name();
    Some(Finding {
        rule: RULE,
        at: at.clone(),
        message: format!("{name} is written but never read"),
        evidence: vec![
            format!("written at {}", list_locations(writes.into_iter())),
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
