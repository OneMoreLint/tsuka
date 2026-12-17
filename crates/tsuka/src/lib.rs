pub mod fix;
mod graph;
mod index;
pub mod report;
mod rules;
mod suppress;

use std::collections::BTreeSet;
use std::path::Path;

pub use rules::{RULES, rule};
pub use tsuka_semantic::Error;
use tsuka_semantic::facts::{Location, ProgramFacts};

use crate::index::Index;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Slop,
    Architecture,
    Experimental,
}

impl Profile {
    pub const ALL: [Profile; 3] = [Profile::Slop, Profile::Architecture, Profile::Experimental];

    pub fn name(self) -> &'static str {
        match self {
            Profile::Slop => "slop",
            Profile::Architecture => "architecture",
            Profile::Experimental => "experimental",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Profile::Slop => "the rules with the highest precision on code that coding agents write",
            Profile::Architecture => "module and state structure; disputable on idiomatic code",
            Profile::Experimental => "rules still being tuned on the corpus; expect more false positives",
        }
    }

    /// Findings of the `slop` rules are errors; the others are warnings.
    pub(crate) fn severity(self) -> Severity {
        if self == Profile::Slop { Severity::Error } else { Severity::Warning }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

#[derive(Debug)]
#[non_exhaustive]
pub struct Rule {
    pub name: &'static str,
    pub profile: Profile,
    pub category: &'static str,
    pub summary: &'static str,
}

impl Rule {
    /// The comment that silences one of its findings.
    pub(crate) fn suppress(&self) -> String {
        format!("// tsuka-ignore[{}]: <reason>", self.name)
    }

    pub(crate) fn docs_url(&self) -> String {
        format!("https://github.com/PfauLabs/tsuka/blob/main/docs/rules/{}.md", self.name)
    }
}

#[derive(Debug)]
pub struct Finding {
    pub rule: &'static Rule,
    /// What the finding is about, such as `src/api.ts#fetchUser(retries)`: no line number, so the fingerprint
    /// survives edits elsewhere in the file.
    pub key: String,
    pub at: Location,
    pub message: String,
    pub evidence: Vec<String>,
    pub fix: String,
    pub legit_if: String,
    pub(crate) autofix: Vec<fix::FixOp>,
}

impl Finding {
    /// A stable hash of the rule and the key, for baselines and code scanning.
    pub fn fingerprint(&self) -> String {
        // FNV-1a: the standard library's hasher may change between Rust releases.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &byte in self.rule.name.as_bytes().iter().chain(b"\0").chain(self.key.as_bytes()) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        format!("{hash:016x}")
    }

    /// Whether `tsuka fix` carries a mechanical edit for this finding.
    pub(crate) fn fixable(&self) -> bool {
        !self.autofix.is_empty()
    }
}

/// Something tsuka tells the user that is not a finding and never changes the exit code.
#[derive(Debug)]
pub struct Note {
    pub at: Location,
    pub message: String,
    /// The comment span of an unused suppression whose named rules all ran, so `tsuka fix` can remove it.
    pub(crate) unused_directive: Option<Location>,
}

impl Note {
    /// Whether `tsuka fix` can remove the unused suppression this note reports.
    pub(crate) fn fixable(&self) -> bool {
        self.unused_directive.is_some()
    }
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub findings: Vec<Finding>,
    pub suppressed: usize,
    pub baselined: usize,
    pub notes: Vec<Note>,
}

impl Outcome {
    /// Drops the findings whose fingerprints are in `accepted` and records how many were hidden.
    pub fn hide_baselined(&mut self, accepted: &BTreeSet<String>) {
        if accepted.is_empty() {
            return;
        }
        let before = self.findings.len();
        self.findings.retain(|finding| !accepted.contains(&finding.fingerprint()));
        self.baselined = before - self.findings.len();
    }
}

#[derive(Debug)]
pub struct Options {
    /// The number of checkers; `None` lets tsrs choose.
    pub checkers: Option<usize>,
    /// The rules to run.
    pub rules: BTreeSet<&'static str>,
    /// Globs of project-relative paths whose findings and suppressions are left out.
    pub exclude_paths: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options { checkers: None, rules: RULES.iter().map(|rule| rule.name).collect(), exclude_paths: Vec::new() }
    }
}

pub fn check(root: &Path, options: &Options) -> Result<Outcome, Error> {
    let facts = tsuka_semantic::analyze(root, &tsuka_semantic::Options { checkers: options.checkers })?;
    Ok(evaluate(&facts, options))
}

pub(crate) fn evaluate(facts: &ProgramFacts, options: &Options) -> Outcome {
    let index = Index::new(facts);
    let excluded_path = |path: &str| options.exclude_paths.iter().any(|glob| glob_match(glob, path));
    // Facts from tests, support files and generated code inform the rules, but only the test rules check tests,
    // and nothing checks generated or support code (stories, fixtures, mocks, benchmarks, examples).
    let excluded: BTreeSet<&str> = facts
        .files
        .iter()
        .filter(|file| file.generated || file.support || excluded_path(&file.path))
        .map(|file| file.path.as_str())
        .collect();
    let active: Vec<rules::Check> =
        rules::CHECKS.iter().filter(|(rule, _)| options.rules.contains(rule.name)).map(|(_, check)| *check).collect();
    let mut findings: Vec<Finding> = run_rules(&active, &index)
        .into_iter()
        .filter(|finding| {
            !excluded.contains(finding.at.file.as_str())
                && (!index.in_test(&finding.at) || rules::TEST_RULES.contains(&finding.rule.name))
        })
        .collect();
    findings.sort_by(|a, b| (&a.at, a.rule.name, &a.message).cmp(&(&b.at, b.rule.name, &b.message)));
    let directives =
        facts.files.iter().filter(|file| !excluded.contains(file.path.as_str())).flat_map(|file| &file.directives);
    suppress::apply(findings, directives, &options.rules)
}

fn run_rules(active: &[rules::Check], index: &Index<'_>) -> Vec<Finding> {
    match active {
        [] => Vec::new(),
        [only] => only(index),
        [first, rest @ ..] => std::thread::scope(|scope| {
            let handles: Vec<_> = rest.iter().map(|&check| scope.spawn(move || check(index))).collect();
            let mut findings = first(index);
            for handle in handles {
                findings.extend(handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)));
            }
            findings
        }),
    }
}

/// Matches a `/`-separated path against a glob: `*` and `?` stay within one segment, `**` spans any number of them.
fn glob_match(glob: &str, path: &str) -> bool {
    fn segments(glob: &[&str], path: &[&str]) -> bool {
        match glob.split_first() {
            None => path.is_empty(),
            Some((&"**", rest)) => (0..=path.len()).any(|skip| segments(rest, &path[skip..])),
            Some((first, rest)) => path
                .split_first()
                .is_some_and(|(segment, tail)| chars(first.as_bytes(), segment.as_bytes()) && segments(rest, tail)),
        }
    }
    fn chars(glob: &[u8], text: &[u8]) -> bool {
        match glob.split_first() {
            None => text.is_empty(),
            Some((b'*', rest)) => (0..=text.len()).any(|skip| chars(rest, &text[skip..])),
            Some((b'?', rest)) => !text.is_empty() && chars(rest, &text[1..]),
            Some((byte, rest)) => text.first() == Some(byte) && chars(rest, &text[1..]),
        }
    }
    let glob: Vec<&str> = glob.trim_start_matches("./").split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    segments(&glob, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_segments() {
        assert!(glob_match("src/legacy/**", "src/legacy/a/b.ts"));
        assert!(glob_match("**/*.gen.ts", "src/api/client.gen.ts"));
        assert!(glob_match("**/*.gen.ts", "client.gen.ts"));
        assert!(!glob_match("src/*.ts", "src/a/b.ts"));
        assert!(glob_match("src/?.ts", "src/a.ts"));
    }
}
