use std::collections::BTreeMap;

use tsuka_semantic::facts::{MemberKind, SymbolKey};

use super::{key, list};
use crate::Finding;
use crate::index::Index;

pub(super) const RULE: &str = "pass-through-layer";

const MIN_METHODS: usize = 3;
const FORWARDING_PERCENT: usize = 70;

/// Classes whose public instance methods are at least 70% one-call forwarders (at least 3 methods)
/// to a single project field/dependency.
pub fn check(index: &Index) -> Vec<Finding> {
    let mut findings = Vec::new();
    for file in index.production_files() {
        for class in &file.classes {
            if class.is_abstract || class.decorated {
                continue;
            }
            let eligible: Vec<_> = class
                .members
                .iter()
                .filter(|member| {
                    member.kind == MemberKind::Method
                        && !member.is_private
                        && !member.is_protected
                        && !member.is_static
                        && !member.decorated
                })
                .collect();
            if eligible.len() < MIN_METHODS {
                continue;
            }
            let mut groups: BTreeMap<(&SymbolKey, &SymbolKey), Vec<(&str, &str)>> = BTreeMap::new();
            for member in &eligible {
                if !member.inherited
                    && !member.is_override
                    && let Some(fwd) = &member.delegates_to
                    && !fwd.specializes_owner
                {
                    groups
                        .entry((&fwd.field, &fwd.target_owner))
                        .or_default()
                        .push((member.key.name.as_str(), fwd.target_method.as_str()));
                }
            }
            let Some(((_, target_owner), forwarders)) =
                groups.into_iter().max_by(|(k1, v1), (k2, v2)| v1.len().cmp(&v2.len()).then_with(|| k2.cmp(k1)))
            else {
                continue;
            };
            if forwarders.len() * 100 < eligible.len() * FORWARDING_PERCENT {
                continue;
            }
            // A public API facade hiding an internal class is an intentional boundary.
            if index.is_public(&class.key) && !index.is_public(target_owner) {
                continue;
            }
            let owner = &class.key.name;
            let target = &target_owner.name;
            let pairs = list(forwarders.iter().map(|(from, to)| format!("`{from}` → `{target}.{to}`")));
            findings.push(Finding {
                rule: RULE,
                key: key(&class.key.file, owner),
                at: class.at.clone(),
                message: format!("`{owner}` is a pass-through layer over `{target}`"),
                evidence: vec![
                    format!(
                        "{} of its {} public methods only forward to `{target}`, passing their arguments unchanged",
                        forwarders.len(),
                        eligible.len()
                    ),
                    format!("forwards {pairs}"),
                ],
                fix: format!(
                    "have callers use `{target}` directly and remove `{owner}`, or give `{owner}` real work such as \
                     validation, caching or error mapping"
                ),
                legit_if: format!(
                    "`{owner}` is an intentional architectural boundary callers must go through instead of `{target}`"
                ),
                autofix: Vec::new(),
            });
        }
    }
    findings
}
