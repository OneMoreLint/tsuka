use tsuka_semantic::facts::{Class, Location, MemberKind, RefKind, SharedObject, SymbolKey};

use super::{Check, STATE, key, list_locations, list_names};
use crate::index::Index;
use crate::{Finding, Profile, Rule};

pub(super) const RULE: Rule = Rule {
    name: "field-leak",
    profile: Profile::Architecture,
    category: STATE,
    summary: "Class fields and exported objects that other modules change.",
    check: Check(check),
    checks_tests: false,
};

fn check(index: &Index<'_>) -> Vec<Finding> {
    let mut findings = Vec::new();
    for class in index.classes.values() {
        findings.extend(class_leaks(index, class));
    }
    for file in &index.facts.files {
        findings.extend(file.shared_objects.iter().filter_map(|shared| shared_object_leak(index, shared)));
    }
    findings
}

/// An exported object, array or collection that other modules change, itself or through its properties.
fn shared_object_leak(index: &Index<'_>, shared: &SharedObject) -> Option<Finding> {
    if index.is_public(&shared.key) {
        return None;
    }
    let property_refs = shared
        .properties
        .iter()
        .flat_map(|key| index.refs_of(key))
        .copied()
        .filter(|reference| reference.write.as_deref().and_then(|w| w.receiver.as_ref()) == Some(&shared.key));
    let changes: Vec<&Location> = index
        .refs_of(&shared.key)
        .iter()
        .copied()
        .chain(property_refs)
        .filter(|reference| {
            matches!(reference.kind, RefKind::Write | RefKind::Mutate)
                && reference.at.file != shared.key.file
                && !index.in_test(&reference.at)
        })
        .map(|reference| &reference.at)
        .collect();
    if changes.is_empty() {
        return None;
    }
    let name = &shared.key.name;
    Some(Finding {
        rule: &RULE,
        key: key(&shared.key.file, name),
        at: shared.at.clone(),
        message: format!("`{name}` is changed from other modules"),
        evidence: vec![
            format!("changed at {}", list_locations(changes)),
            format!("`{name}` is not reachable from an entry point"),
        ],
        fix: format!(
            "make the changes through functions that `{}` exports, or pass the object to the code that changes it",
            shared.key.file
        ),
        legit_if: "it is a registry that other modules fill in once, at startup".to_owned(),
        autofix: Vec::new(),
    })
}

/// A class with methods whose fields code outside the class and its subclasses changes. A class without
/// methods is a plain record. A decorated class or field belongs to a framework, an ORM or an observable store,
/// that expects code to set it.
fn class_leaks(index: &Index<'_>, class: &Class) -> Vec<Finding> {
    if class.decorated || index.is_public(&class.key) {
        return Vec::new();
    }
    let methods: Vec<&str> = class
        .members
        .iter()
        .filter(|member| member.kind == MemberKind::Method)
        .map(|member| member.key.name.as_str())
        .collect();
    if methods.is_empty() {
        return Vec::new();
    }
    let owner = &class.key.name;
    let owner_dir = parent_dir(&class.key.file);
    let inside = |from: Option<&SymbolKey>| {
        from.is_some_and(|from| index.ancestors(from).any(|ancestor| ancestor.key == class.key))
    };
    // `friends` is the directory whose code may change the member too.
    let changes_outside = |key: &SymbolKey, kinds: &[RefKind], friends: Option<&str>| -> Vec<&Location> {
        index
            .refs_of(key)
            .iter()
            .filter(|reference| {
                kinds.contains(&reference.kind)
                    && reference.at.file != class.key.file
                    && !reference.write.as_deref().is_some_and(|w| w.fresh || w.mapped_receiver)
                    && !index.in_test(&reference.at)
                    && !inside(reference.from_class.as_ref())
                    && friends != Some(parent_dir(&reference.at.file))
            })
            .map(|reference| &reference.at)
            .collect()
    };
    let mut findings = Vec::new();
    for field in &class.members {
        if field.kind != MemberKind::Field || field.decorated {
            continue;
        }
        let refs = index.refs_of(&field.key);
        // Write-only fields are left to `write-only-state`; requiring an owner read/call/mutate skips them too.
        let used_by_owner = refs.iter().any(|reference| {
            matches!(reference.kind, RefKind::Read | RefKind::Call | RefKind::Mutate)
                && inside(reference.from_class.as_ref())
        });
        if !used_by_owner {
            continue;
        }
        let name = &field.key.name;
        // An `_underscored` field is shared with the code next to its class.
        let friends = name.starts_with('_').then_some(owner_dir);
        let mut evidence = Vec::new();
        let mut fixes = Vec::new();
        let direct = changes_outside(&field.key, &[RefKind::Write, RefKind::Mutate], friends);
        if !direct.is_empty() {
            evidence.push(format!("changed at {}", list_locations(direct)));
            fixes.push(format!("move the changes into methods of `{owner}` and make `{name}` private"));
        }
        for getter in &class.members {
            if getter.returns_field.as_deref() != Some(name) {
                continue;
            }
            let through = changes_outside(&getter.key, &[RefKind::Mutate], friends);
            if !through.is_empty() {
                let getter_name = &getter.key.name;
                evidence.push(format!(
                    "`{getter_name}` hands it out, and callers change it at {}",
                    list_locations(through)
                ));
                fixes.push(format!("return a copy from `{getter_name}` and add a method to `{owner}` for the change"));
            }
        }
        if evidence.is_empty() {
            continue;
        }
        evidence.push(format!("`{owner}` has methods that may rely on it: {}", list_names(methods.iter().copied())));
        findings.push(Finding {
            rule: &RULE,
            key: key(&field.key.file, format_args!("{owner}.{name}")),
            at: field.at.clone(),
            message: format!("`{owner}.{name}` is changed from outside `{owner}`"),
            evidence,
            fix: fixes.join("; "),
            legit_if: format!(
                "the methods of `{owner}` do not rely on `{name}`, or the caller owns the object at that point, for \
                 example while it builds it"
            ),
            autofix: Vec::new(),
        });
    }
    findings
}

fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}
