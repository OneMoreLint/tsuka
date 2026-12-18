use std::collections::{BTreeMap, BTreeSet};

use tsuka_semantic::facts::{Directive, DirectiveScope};

use crate::{Finding, Note, Outcome, rule};

/// Drops the findings that a `tsuka-ignore` comment with a reason covers. A comment without a rule, with an unknown
/// rule or without a reason is ignored with a note, and so is one that silences nothing while its rules run.
pub(crate) fn apply<'a>(
    findings: Vec<Finding>,
    directives: impl Iterator<Item = &'a Directive>,
    enabled: &BTreeSet<&str>,
) -> Outcome {
    let mut notes = Vec::new();
    let mut valid_by_file: BTreeMap<&str, Vec<(&Directive, bool)>> = BTreeMap::new();
    for directive in directives {
        match problem(directive) {
            Some(message) => notes.push(Note { at: directive.at.clone(), message, removable_directive: false }),
            None => valid_by_file.entry(directive.at.file.as_str()).or_default().push((directive, false)),
        }
    }

    let mut outcome = Outcome::default();
    for finding in findings {
        let covering = valid_by_file.get_mut(finding.at.file.as_str()).and_then(|directives| {
            directives.iter_mut().find(|(directive, _)| {
                directive.scope.covers(finding.at.line) && directive.rules.iter().any(|name| name == finding.rule.name)
            })
        });
        match covering {
            Some((_, used)) => {
                *used = true;
                outcome.suppressed += 1;
            }
            None => outcome.findings.push(finding),
        }
    }

    for (directive, _) in valid_by_file
        .values()
        .flatten()
        .filter(|(directive, used)| !used && directive.rules.iter().any(|name| enabled.contains(name.as_str())))
    {
        let all_ran = directive.rules.iter().all(|name| enabled.contains(name.as_str()));
        notes.push(Note {
            at: directive.at.clone(),
            message: format!("unused {}: nothing here is reported any more; remove it", label(directive)),
            removable_directive: all_ran,
        });
    }
    notes.sort_by(|a, b| (&a.at, &a.message).cmp(&(&b.at, &b.message)));
    outcome.notes = notes;
    outcome
}

/// Why a directive is ignored, or `None` when it is valid.
fn problem(directive: &Directive) -> Option<String> {
    let marker = if matches!(directive.scope, DirectiveScope::File) { "tsuka-ignore-file" } else { "tsuka-ignore" };
    if directive.rules.is_empty() {
        return Some(format!("{marker} names no rule and is ignored; write `{marker}[<rule>]: <reason>`"));
    }
    let unknown: Vec<String> =
        directive.rules.iter().filter(|name| rule(name).is_none()).map(|name| format!("`{name}`")).collect();
    if !unknown.is_empty() {
        Some(format!("{} names unknown rule {} and is ignored", label(directive), unknown.join(", ")))
    } else if directive.reason.is_none() {
        Some(format!("{} has no reason and is ignored; write `: <why>` after it", label(directive)))
    } else {
        None
    }
}

fn label(directive: &Directive) -> String {
    let marker = if matches!(directive.scope, DirectiveScope::File) { "tsuka-ignore-file" } else { "tsuka-ignore" };
    format!("{marker}[{}]", directive.rules.join(","))
}
