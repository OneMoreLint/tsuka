use tsuka_semantic::facts::{Class, RefKind};

use super::list_locations;
use crate::Finding;
use crate::index::Index;

pub(super) const RULE: &str = "undistinguished-error";

/// Members every error has; declaring them tells nothing apart.
const ERROR_MEMBERS: &[&str] = &["name", "message", "stack", "cause"];

pub fn check(index: &Index) -> Vec<Finding> {
    let mut findings = Vec::new();
    for class in index.classes.values() {
        if !class.error || class.decorated || index.is_public(&class.key) || distinguished(index, class) {
            continue;
        }
        let refs = index.refs_of(&class.key);
        // Anything but `new` tells the class apart: a type, `instanceof`, a subclass, or a use as a value.
        if refs.is_empty() || refs.iter().any(|reference| reference.kind != RefKind::Call) {
            continue;
        }
        let name = &class.key.name;
        findings.push(Finding {
            rule: RULE,
            at: class.at.clone(),
            message: format!("nothing tells `{name}` apart from other errors"),
            evidence: vec![
                format!("constructed at {}", list_locations(refs.iter().map(|reference| &reference.at))),
                format!(
                    "no code, tests included, checks it with `instanceof`, compares its `name`, names it in a type \
                     or reads a member of its own; `{name}` is not reachable from an entry point"
                ),
            ],
            fix: format!(
                "throw the base error with a clear message and remove `{name}`, or handle `{name}` where it is caught"
            ),
            legit_if: format!(
                "code outside the project tells `{name}` apart, for example a client that checks `instanceof`; then \
                 export it from an entry point"
            ),
        });
    }
    findings
}

fn distinguished(index: &Index, class: &Class) -> bool {
    index.read_whole(&class.key)
        || index.name_compared(&class.key.name)
        || class.error_names.iter().any(|name| index.name_compared(name))
        || has_read_error_fields(index, class)
        || base_has_read_error_fields(index, class)
}

fn has_read_error_fields(index: &Index, class: &Class) -> bool {
    class.members.iter().filter(|member| !ERROR_MEMBERS.contains(&member.key.name.as_str())).any(|member| {
        member.inherited
            || index.read_structurally(&member.key.name)
            || index.refs_of(&member.key).iter().any(|reference| reference.kind != RefKind::Write)
    })
}

/// A subclass of a project error that itself carries read fields (e.g. `code`, `statusCode`) specializes those
/// fields via `super(...)`, so callers distinguish it through the base error's fields.
fn base_has_read_error_fields(index: &Index, class: &Class) -> bool {
    let mut current = class.extends.as_ref();
    for _ in 0..16 {
        let Some(base_key) = current else {
            return false;
        };
        let Some(base) = index.classes.get(base_key) else {
            return false;
        };
        if has_read_error_fields(index, base) {
            return true;
        }
        current = base.extends.as_ref();
    }
    false
}
