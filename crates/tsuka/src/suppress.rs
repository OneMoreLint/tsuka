use std::collections::BTreeSet;

use tsuka_semantic::facts::Directive;

use crate::{Finding, Note, Outcome, rule};

/// Drops the findings that a `tsuka-ignore` comment with a reason covers. A comment without a rule, with an unknown
/// rule or without a reason is ignored with a note, and so is one that silences nothing while its rules run.
pub(crate) fn apply<'a>(
    findings: Vec<Finding>,
    directives: impl Iterator<Item = &'a Directive>,
    enabled: &BTreeSet<&str>,
) -> Outcome {
    let mut notes = Vec::new();
    let mut valid = Vec::new();
    for directive in directives {
        match problem(directive) {
            Some(message) => notes.push(Note { at: directive.at.clone(), message, unused_directive: None }),
            None => valid.push((directive, false)),
        }
    }

    let mut outcome = Outcome::default();
    for finding in findings {
        let covering = valid.iter_mut().find(|(directive, _)| {
            let (first, last) = directive.lines;
            directive.at.file == finding.at.file
                && (first..=last).contains(&finding.at.line)
                && directive.rules.iter().any(|name| name == finding.rule.name)
        });
        match covering {
            Some((_, used)) => {
                *used = true;
                outcome.suppressed += 1;
            }
            None => outcome.findings.push(finding),
        }
    }

    for (directive, _) in valid
        .iter()
        .filter(|(directive, used)| !used && directive.rules.iter().any(|name| enabled.contains(name.as_str())))
    {
        let all_ran = directive.rules.iter().all(|name| enabled.contains(name.as_str()));
        notes.push(Note {
            at: directive.at.clone(),
            message: format!("unused {}: nothing here is reported any more; remove it", label(directive)),
            unused_directive: all_ran.then(|| directive.at.clone()),
        });
    }
    notes.sort_by(|a, b| (&a.at, &a.message).cmp(&(&b.at, &b.message)));
    outcome.notes = notes;
    outcome
}

/// Why a directive is ignored, or `None` when it is valid.
fn problem(directive: &Directive) -> Option<String> {
    let unknown: Vec<String> =
        directive.rules.iter().filter(|name| rule(name).is_none()).map(|name| format!("`{name}`")).collect();
    let marker = if directive.file_wide { "tsuka-ignore-file" } else { "tsuka-ignore" };
    if directive.rules.is_empty() {
        Some(format!("{marker} names no rule and is ignored; write `{marker}[<rule>]: <reason>`"))
    } else if !unknown.is_empty() {
        Some(format!("{} names unknown rule {} and is ignored", label(directive), unknown.join(", ")))
    } else if directive.reason.is_none() {
        Some(format!("{} has no reason and is ignored; write `: <why>` after it", label(directive)))
    } else {
        None
    }
}

fn label(directive: &Directive) -> String {
    let marker = if directive.file_wide { "tsuka-ignore-file" } else { "tsuka-ignore" };
    format!("{marker}[{}]", directive.rules.join(","))
}
