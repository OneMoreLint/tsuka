use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use tsuka::Finding;

const VERSION: u32 = 1;

#[derive(Deserialize)]
struct Header {
    version: u32,
}

/// Accepted findings, by fingerprint. The rule and key are there for people reading the file.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    findings: Vec<Entry>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
struct Entry {
    rule: String,
    key: String,
    fingerprint: String,
}

pub(crate) fn write(path: &Path, findings: &[Finding]) -> Result<(), String> {
    let mut entries: Vec<Entry> = findings
        .iter()
        .map(|finding| Entry {
            rule: finding.rule.name.to_owned(),
            key: finding.key.clone(),
            fingerprint: finding.fingerprint(),
        })
        .collect();
    entries.sort();
    entries.dedup();
    let text =
        serde_json::to_string_pretty(&File { version: VERSION, findings: entries }).expect("baselines serialize");
    tsuka::fix::write_atomically(path, (text + "\n").as_bytes())
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

pub(crate) fn read(path: &Path) -> Result<BTreeSet<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    parse(path, &text)
}

fn parse(path: &Path, text: &str) -> Result<BTreeSet<String>, String> {
    let header: Header =
        serde_json::from_str(text).map_err(|error| format!("{} is not a tsuka baseline: {error}", path.display()))?;
    if header.version != VERSION {
        return Err(format!(
            "{} has baseline version {}; this tsuka reads version {VERSION}",
            path.display(),
            header.version
        ));
    }
    let file: File =
        serde_json::from_str(text).map_err(|error| format!("{} is not a tsuka baseline: {error}", path.display()))?;
    Ok(file.findings.into_iter().map(|entry| entry.fingerprint).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_v2_baseline_with_unknown_fields_as_version_mismatch() {
        let json = r#"{
            "version": 2,
            "metadata": { "created_by": "future-tsuka" },
            "findings": []
        }"#;
        let error = parse(Path::new("baseline.json"), json).unwrap_err();
        assert!(error.contains("baseline version 2"), "unexpected error: {error}");
        assert!(!error.contains("unknown field"), "unexpected error: {error}");
    }

    #[test]
    fn rejects_v1_baseline_with_unknown_field() {
        let json = r#"{ "version": 1, "extra": true, "findings": [] }"#;
        let error = parse(Path::new("baseline.json"), json).unwrap_err();
        assert!(error.contains("unknown field"), "unexpected error: {error}");
    }

    #[test]
    fn reads_valid_v1_baseline() {
        let json = r#"{
            "version": 1,
            "findings": [
                { "rule": "pass-through", "key": "src/a.ts#f", "fingerprint": "0123456789abcdef" }
            ]
        }"#;
        let fingerprints = parse(Path::new("baseline.json"), json).unwrap();
        assert_eq!(fingerprints, BTreeSet::from(["0123456789abcdef".to_owned()]));
    }
}
