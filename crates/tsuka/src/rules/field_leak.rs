use tsuka_semantic::facts::{Body, Class, Location, MemberKind, RefKind, SymbolKey};

use super::{list_locations, list_names};
use crate::Finding;
use crate::index::Index;

pub(super) const RULE: &str = "field-leak";

/// The deepest class hierarchy followed when telling a subclass apart.
const DEEPEST: usize = 32;

pub fn check(index: &Index) -> Vec<Finding> {
    let mut findings = Vec::new();
    for class in index.classes.values() {
        findings.extend(class_leaks(index, class));
    }
    for file in &index.facts.files {
        for shared in &file.shared_objects {
            if index.is_public(&shared.key) {
                continue;
            }
            let direct = index.refs_of(&shared.key).iter().filter(|reference| {
                matches!(reference.kind, RefKind::Write | RefKind::Mutate)
                    && reference.at.file != shared.key.file
                    && !index.in_test(&reference.at)
            });
            let property_writes = shared.properties.iter().flat_map(|key| index.refs_of(key)).filter(|reference| {
                matches!(reference.kind, RefKind::Write | RefKind::Mutate)
                    && reference.receiver.as_ref() == Some(&shared.key)
                    && reference.at.file != shared.key.file
                    && !index.in_test(&reference.at)
            });
            let changes: Vec<&Location> = direct.chain(property_writes).map(|reference| &reference.at).collect();
            if changes.is_empty() {
                continue;
            }
            let name = &shared.key.name;
            findings.push(Finding {
                rule: RULE,
                at: shared.at.clone(),
                message: format!("`{name}` is changed from other modules"),
                evidence: vec![
                    format!("changed at {}", list_locations(changes.into_iter())),
                    format!("`{name}` is not reachable from an entry point"),
                ],
                fix: format!(
                    "make the changes through functions that `{}` exports, or pass the object to the code that \
                     changes it",
                    shared.key.file
                ),
                legit_if: "it is a registry that other modules fill in once, at startup".into(),
            });
        }
    }
    findings
}

/// A class with methods whose fields code outside the class and its subclasses changes. A class without
/// methods is a plain record. A decorated class or field belongs to a framework, an ORM or an observable store,
/// that expects code to set it.
fn class_leaks(index: &Index, class: &Class) -> Vec<Finding> {
    let methods: Vec<&str> = class
        .members
        .iter()
        .filter(|member| member.kind == MemberKind::Method)
        .map(|member| member.key.name.as_str())
        .collect();
    if methods.is_empty() || class.decorated || index.is_public(&class.key) {
        return Vec::new();
    }
    let changes_outside = |key: &SymbolKey, kinds: &[RefKind]| -> Vec<&Location> {
        index
            .refs_of(key)
            .iter()
            .filter(|reference| {
                kinds.contains(&reference.kind)
                    && reference.at.file != class.key.file
                    && !reference.fresh
                    && !reference.mapped_receiver
                    && !index.in_test(&reference.at)
                    && !inside(index, &class.key, reference.from_class.as_ref())
            })
            .map(|reference| &reference.at)
            .collect()
    };
    let owner = &class.key.name;
    let owner_dir = parent_dir(&class.key.file);
    let mut findings = Vec::new();
    for field in &class.members {
        let refs = index.refs_of(&field.key);
        // A field that is only written is for `write-only-state`.
        if field.kind != MemberKind::Field
            || field.decorated
            || (!refs.is_empty() && refs.iter().all(|reference| reference.kind == RefKind::Write))
        {
            continue;
        }
        let used_by_owner = refs.iter().any(|reference| {
            matches!(reference.kind, RefKind::Read | RefKind::Call | RefKind::Mutate)
                && inside(index, &class.key, reference.from_class.as_ref())
        });
        if !used_by_owner {
            continue;
        }
        let name = &field.key.name;
        let friend_field = name.starts_with('_');
        let mut evidence = Vec::new();
        let mut fixes = Vec::new();
        let direct: Vec<&Location> = changes_outside(&field.key, &[RefKind::Write, RefKind::Mutate])
            .into_iter()
            .filter(|at| !(friend_field && parent_dir(&at.file) == owner_dir))
            .collect();
        if !direct.is_empty() {
            evidence.push(format!("changed at {}", list_locations(direct.into_iter())));
            fixes.push(format!("move the changes into methods of `{owner}` and make `{name}` private"));
        }
        for getter in &class.members {
            if !matches!(&getter.body, Some(Body::Returns(returned)) if returned == name) {
                continue;
            }
            let through: Vec<&Location> = changes_outside(&getter.key, &[RefKind::Mutate])
                .into_iter()
                .filter(|at| !(friend_field && parent_dir(&at.file) == owner_dir))
                .collect();
            if !through.is_empty() {
                let getter_name = &getter.key.name;
                evidence.push(format!(
                    "`{getter_name}` hands it out, and callers change it at {}",
                    list_locations(through.into_iter())
                ));
                fixes.push(format!("return a copy from `{getter_name}` and add a method to `{owner}` for the change"));
            }
        }
        if evidence.is_empty() {
            continue;
        }
        evidence.push(format!("`{owner}` has methods that may rely on it: {}", list_names(methods.iter().copied())));
        findings.push(Finding {
            rule: RULE,
            at: field.at.clone(),
            message: format!("`{owner}.{name}` is changed from outside `{owner}`"),
            evidence,
            fix: fixes.join("; "),
            legit_if: format!(
                "the methods of `{owner}` do not rely on `{name}`, or the caller owns the object at that point, for \
                 example while it builds it"
            ),
        });
    }
    findings
}

/// Whether code in `from` belongs to `owner`: the class itself or one of its subclasses.
fn inside(index: &Index, owner: &SymbolKey, from: Option<&SymbolKey>) -> bool {
    let mut current = from;
    for _ in 0..DEEPEST {
        let Some(class) = current else {
            return false;
        };
        if class == owner {
            return true;
        }
        current = index.classes.get(class).and_then(|class| class.extends.as_ref());
    }
    false
}

fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}
