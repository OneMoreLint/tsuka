use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use tsuka::{Finding, Outcome};

const VERSION: u32 = 1;

/// Accepted findings, by fingerprint. The rule and key are there for people reading the file.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    findings: BTreeSet<Entry>,
}

#[derive(Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
struct Entry {
    rule: String,
    key: String,
    fingerprint: String,
}

pub(crate) fn write(path: &Path, findings: &[Finding]) -> Result<(), String> {
    let findings = findings
        .iter()
        .map(|finding| Entry {
            rule: finding.rule.to_owned(),
            key: finding.key.clone(),
            fingerprint: finding.fingerprint(),
        })
        .collect();
    let text = serde_json::to_string_pretty(&File { version: VERSION, findings }).expect("baselines serialize");
    std::fs::write(path, text + "\n").map_err(|error| format!("cannot write {}: {error}", path.display()))
}

pub(crate) fn read(path: &Path) -> Result<BTreeSet<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let file: File =
        serde_json::from_str(&text).map_err(|error| format!("{} is not a tsuka baseline: {error}", path.display()))?;
    if file.version != VERSION {
        return Err(format!(
            "{} has baseline version {}; this tsuka reads version {VERSION}",
            path.display(),
            file.version
        ));
    }
    Ok(file.findings.into_iter().map(|entry| entry.fingerprint).collect())
}

/// Drops the findings whose fingerprints are in `accepted`.
pub(crate) fn hide(outcome: &mut Outcome, accepted: &BTreeSet<String>) {
    let before = outcome.findings.len();
    outcome.findings.retain(|finding| !accepted.contains(&finding.fingerprint()));
    outcome.baselined = before - outcome.findings.len();
}
