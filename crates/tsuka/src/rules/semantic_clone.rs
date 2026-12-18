use std::collections::BTreeMap;

use tsuka_semantic::facts::BodyShape;

use super::{Check, key, list_locations};
use crate::index::Index;
use crate::{Finding, Profile, Rule};

pub(super) const RULE: Rule = Rule {
    name: "semantic-clone",
    profile: Profile::Slop,
    category: "Duplication",
    summary: "Functions and methods whose bodies match once locals are renamed.",
    check: Check(check),
    checks_tests: false,
};

/// Clones in tests and generated code are left alone: that code is not checked.
fn check(index: &Index<'_>) -> Vec<Finding> {
    let mut groups: BTreeMap<u64, Vec<&BodyShape>> = BTreeMap::new();
    for file in index.production_files() {
        for body in &file.bodies {
            groups.entry(body.hash).or_default().push(body);
        }
    }
    let mut findings = Vec::new();
    for mut copies in groups.into_values().filter(|copies| copies.len() > 1) {
        // Keep the public or exported copy, else the first.
        copies.sort_by_key(|&body| (!index.is_public(&body.key), !body.exported, &body.at));
        let Some((&keeper, rest)) = copies.split_first() else {
            continue;
        };
        let kept = &keeper.key.name;
        let at = &keeper.at;
        for &copy in rest {
            let others: Vec<_> = rest.iter().filter(|other| other.key != copy.key).map(|other| &other.at).collect();
            let mut evidence = vec![format!(
                "with locals renamed, the parameters and body match `{kept}` at {at}; both use the same declarations"
            )];
            if !others.is_empty() {
                evidence.push(format!("other copies: {}", list_locations(others)));
            }
            findings.push(Finding {
                rule: &RULE,
                key: key(&copy.key.file, &copy.key.name),
                at: copy.at.clone(),
                message: format!("`{}` repeats the logic of `{kept}` in {}", copy.key.name, at.file),
                evidence,
                fix: fix(keeper, copy),
                legit_if: "the copies are meant to change apart, for example in features owned by different teams"
                    .to_owned(),
                autofix: Vec::new(),
            });
        }
    }
    findings
}

fn fix(keeper: &BodyShape, copy: &BodyShape) -> String {
    let kept = &keeper.key.name;
    let removed = &copy.key.name;
    let file = &keeper.at.file;
    if copy.is_method || keeper.is_method {
        if removed == kept {
            "extract the shared logic into a helper function and call it from both methods".to_owned()
        } else {
            format!("extract the shared logic into a helper function and call it from `{removed}` and `{kept}`")
        }
    } else if copy.at.file == *file {
        format!("call `{kept}` instead, and remove `{removed}`")
    } else if keeper.exported {
        format!("call `{kept}` from `{file}` instead, and remove `{removed}`")
    } else {
        format!("export `{kept}` from `{file}` (or move it to a shared module) and call it instead of `{removed}`")
    }
}
