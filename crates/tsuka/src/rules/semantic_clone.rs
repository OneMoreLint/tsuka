use std::collections::BTreeMap;

use tsuka_semantic::facts::BodyShape;

use super::list_locations;
use crate::Finding;
use crate::index::Index;

pub(super) const RULE: &str = "semantic-clone";

/// Smaller bodies match by chance or are too short to be worth sharing.
const SMALLEST: u32 = 40;
/// Class and object-literal methods have slightly more boilerplate than standalone functions.
const SMALLEST_METHOD: u32 = 45;

/// Clones in tests and generated code are left alone: that code is not checked.
pub fn check(index: &Index) -> Vec<Finding> {
    let mut groups: BTreeMap<u64, Vec<&BodyShape>> = BTreeMap::new();
    for file in index.facts.files.iter().filter(|file| !file.test && !file.support && !file.generated) {
        for body in
            file.bodies.iter().filter(|body| body.size >= if body.is_method { SMALLEST_METHOD } else { SMALLEST })
        {
            groups.entry(body.hash).or_default().push(body);
        }
    }
    let mut findings = Vec::new();
    for mut copies in groups.into_values().filter(|copies| copies.len() > 1) {
        copies.sort_by(|a, b| {
            (!index.is_public(&a.key), !a.exported, &a.at).cmp(&(!index.is_public(&b.key), !b.exported, &b.at))
        });
        let keeper = copies[0];
        let kept = &keeper.key.name;
        let at = &keeper.at;
        for copy in &copies[1..] {
            let others: Vec<_> =
                copies[1..].iter().filter(|other| other.key != copy.key).map(|other| &other.at).collect();
            let mut evidence = vec![format!(
                "with locals renamed, the parameters and body match `{kept}` at {}:{}:{}; both use the same \
                 declarations",
                at.file, at.line, at.column
            )];
            if !others.is_empty() {
                evidence.push(format!("other copies: {}", list_locations(others.into_iter())));
            }
            let fix = if copy.is_method || keeper.is_method {
                if copy.key.name == *kept {
                    "extract the shared logic into a helper function and call it from both methods".to_owned()
                } else {
                    format!(
                        "extract the shared logic into a helper function and call it from `{}` and `{kept}`",
                        copy.key.name
                    )
                }
            } else if copy.at.file == at.file {
                format!("call `{kept}` instead, and remove `{}`", copy.key.name)
            } else if keeper.exported {
                format!("call `{kept}` from `{}` instead, and remove `{}`", at.file, copy.key.name)
            } else {
                format!(
                    "export `{kept}` from `{}` (or move it to a shared module) and call it instead of `{}`",
                    at.file, copy.key.name
                )
            };
            findings.push(Finding {
                rule: RULE,
                at: copy.at.clone(),
                message: format!("`{}` repeats the logic of `{kept}` in {}", copy.key.name, at.file),
                evidence,
                fix,
                legit_if: "the copies are meant to change apart, for example in features owned by different teams"
                    .into(),
            });
        }
    }
    findings
}
