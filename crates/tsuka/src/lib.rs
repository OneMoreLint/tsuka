mod graph;
mod index;
pub mod report;
mod rules;

use std::collections::BTreeSet;
use std::path::Path;

use serde::Serialize;
pub use tsuka_semantic::Error;
pub use tsuka_semantic::facts::Location;

use crate::index::Index;

#[derive(Debug, Serialize)]
pub struct Finding {
    pub rule: &'static str,
    pub at: Location,
    pub message: String,
    pub evidence: Vec<String>,
    pub fix: String,
    pub legit_if: String,
}

#[derive(Debug, Default)]
pub struct Options {
    /// The number of checkers; `None` lets tsrs choose.
    pub checkers: Option<usize>,
    /// Rules not to run, by name.
    pub ignore: BTreeSet<String>,
}

/// The names of all rules, in the order they run.
pub fn rule_names() -> impl Iterator<Item = &'static str> {
    rules::RULES.iter().map(|&(name, _)| name)
}

pub fn check(root: &Path, options: &Options) -> Result<Vec<Finding>, Error> {
    let facts = tsuka_semantic::analyze(root, &tsuka_semantic::Options { checkers: options.checkers })?;
    let index = Index::new(&facts);
    // Facts from tests, support files and generated code inform the rules, but only the test rules check tests,
    // and nothing checks generated or support code (stories, fixtures, mocks, benchmarks, examples).
    let excluded: BTreeSet<&str> =
        facts.files.iter().filter(|file| file.generated || file.support).map(|file| file.path.as_str()).collect();
    let mut findings: Vec<Finding> = rules::RULES
        .iter()
        .filter(|(name, _)| !options.ignore.contains(*name))
        .flat_map(|(_, check)| check(&index))
        .filter(|finding| {
            !excluded.contains(finding.at.file.as_str())
                && (!index.in_test(&finding.at) || rules::TEST_RULES.contains(&finding.rule))
        })
        .collect();
    findings.sort_by(|a, b| (&a.at, a.rule, &a.message).cmp(&(&b.at, b.rule, &b.message)));
    Ok(findings)
}
