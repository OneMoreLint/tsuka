use std::collections::{BTreeMap, BTreeSet};

use tsuka_semantic::facts::{ConfigType, Location, RefKind, SymbolKey};

use super::{key, list_locations};
use crate::Finding;
use crate::index::Index;

pub(super) const RULE: &str = "inert-config-field";

/// Fields of configuration types (interfaces, object type aliases, classes, or Zod schemas) that production code
/// loads/parses but never reads in production.
pub fn check(index: &Index) -> Vec<Finding> {
    let mut types_by_key: BTreeMap<&SymbolKey, &ConfigType> = BTreeMap::new();
    for file in &index.facts.files {
        for cfg in &file.config_types {
            types_by_key.insert(&cfg.key, cfg);
        }
    }

    // Seed loaded config types from production loads, recording load locations as evidence.
    let mut load_sites: BTreeMap<&SymbolKey, Vec<&Location>> = BTreeMap::new();
    for file in index.production_files() {
        for load in &file.config_loads {
            let Some(cfg) = types_by_key.get(&load.target) else {
                continue;
            };
            if load.strong_source || cfg.config_named {
                load_sites.entry(&cfg.key).or_default().push(&load.at);
            }
        }
    }
    if load_sites.is_empty() {
        return Vec::new();
    }

    // Propagate loaded status to nested config types referenced by fields of a loaded config type.
    let mut loaded: BTreeSet<&SymbolKey> = load_sites.keys().copied().collect();
    let mut frontier: Vec<&SymbolKey> = loaded.iter().copied().collect();
    while let Some(current) = frontier.pop() {
        let Some(cfg) = types_by_key.get(current) else {
            continue;
        };
        for field in &cfg.fields {
            for nested in &field.nested {
                if types_by_key.contains_key(nested) && loaded.insert(nested) {
                    frontier.push(nested);
                }
            }
        }
    }

    let mut findings = Vec::new();
    for cfg_key in loaded {
        let Some(&cfg) = types_by_key.get(cfg_key) else {
            continue;
        };
        if index.is_public(&cfg.key) || index.read_whole(&cfg.key) || has_unsafe_keys_use(index, &cfg.key) {
            continue;
        }
        let owner = &cfg.key.name;
        for field in &cfg.fields {
            let name = &field.key.name;
            if field.deprecated || name.starts_with('_') || name.starts_with('$') {
                continue;
            }
            let refs = index.refs_of(&field.key);
            let read_in_prod =
                refs.iter().any(|r| matches!(r.kind, RefKind::Read | RefKind::Call) && !index.in_test(&r.at));
            if read_in_prod {
                continue;
            }
            let test_reads: Vec<&Location> = refs
                .iter()
                .filter(|r| matches!(r.kind, RefKind::Read | RefKind::Call) && index.in_test(&r.at))
                .map(|r| &r.at)
                .collect();
            let mut evidence = Vec::new();
            if let Some(sites) = load_sites.get(cfg_key) {
                evidence
                    .push(format!("`{owner}` is loaded in production at {}", list_locations(sites.iter().copied())));
            } else {
                evidence.push(format!("`{owner}` is nested inside a loaded production configuration type"));
            }
            if test_reads.is_empty() {
                evidence.push(format!(
                    "no production or test code reads `{owner}.{name}`, and `{owner}` is not read whole or exported \
                     from an entry point"
                ));
            } else {
                evidence.push(format!(
                    "only test code reads `{owner}.{name}`, at {}; no production code reads it",
                    list_locations(test_reads)
                ));
            }
            findings.push(Finding {
                rule: RULE,
                key: key(&cfg.key.file, &format!("{owner}.{name}")),
                at: field.at.clone(),
                message: format!("config field `{owner}.{name}` is loaded in production but never read"),
                evidence,
                fix: format!(
                    "read `{owner}.{name}` where the setting should take effect, or remove `{name}` from `{owner}` \
                     and its config docs"
                ),
                legit_if: format!(
                    "`{name}` is accepted only for backwards compatibility with older config files, or read by another \
                     process after serialization"
                ),
                autofix: Vec::new(),
            });
        }
    }
    findings
}

fn has_unsafe_keys_use(index: &Index, key: &SymbolKey) -> bool {
    index.refs_of(key).iter().any(|r| r.kind == RefKind::Keys && !r.safe_keys)
}
