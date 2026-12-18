use tsuka_semantic::facts::Stub;

use super::{Check, HOLLOW, key, list_names, snippet};
use crate::index::Index;
use crate::{Finding, Profile, Rule, starts_with_ignore_ascii_case};

pub(super) const RULE: Rule = Rule {
    name: "fake-implementation",
    profile: Profile::Experimental,
    category: HOLLOW,
    summary: "Reachable production functions that return a constant or do nothing under a placeholder comment.",
    check: Check(check),
    checks_tests: false,
};

const STANDIN_PREFIXES: &[&str] =
    &["Fake", "Mock", "Stub", "Dummy", "Noop", "NoOp", "Null", "Empty", "Disabled", "InMemory", "Preview", "Test"];
const STANDIN_SUFFIXES: &[&str] = &["Fake", "Mock", "Stub", "Noop", "NoOp", "Dummy"];

const ON_PURPOSE_PHRASES: &[&str] = &[
    "no-op",
    "noop",
    "not needed",
    "nothing to do",
    "intentional",
    "deliberate",
    "on purpose",
    "by design",
    "not supported",
    "unsupported",
];

const STRONG_PLACEHOLDER_PHRASES: &[&str] = &[
    "in a real",
    "real implementation",
    "actual implementation",
    "proper implementation",
    "full implementation",
    "placeholder",
    "stubbed",
    "simulated",
    "simulate ",
    "mocked",
    "dummy",
    "hardcoded",
    "hard-coded",
    "not implemented",
    "not yet implemented",
    "to be implemented",
    "implement this",
    "implement me",
    "implement later",
    "would normally",
    "would typically",
    "would usually",
    "replace this with",
    "replace it with",
    "replace with",
    "stub",
    "stubs",
    "mock",
    "fake",
    "faked",
];

const SOFT_PLACEHOLDER_PHRASES: &[&str] = &["for now", "temporarily", "temporary"];

const PRODUCTION_MODALS: &[&str] = &["would", "should", "will", "needs", "must"];

const CLASS_PLACEHOLDER_PHRASES: &[&str] = &[
    "for now",
    "placeholder",
    "not implemented",
    "not yet implemented",
    "to be implemented",
    "in a real",
    "real implementation",
];

/// Reachable production functions and methods whose whole body is a constant or empty stub under a comment that
/// calls it a placeholder.
fn check(index: &Index<'_>) -> Vec<Finding> {
    let mut findings = Vec::new();
    for file in index.production_files() {
        for stub in &file.stubs {
            if is_standin_name(&stub.key.name)
                || stub.owner.as_ref().is_some_and(|owner| is_standin_name(&owner.class.name))
            {
                continue;
            }
            if !is_reachable_in_production(index, stub) {
                continue;
            }
            let stub_comments: Vec<(&str, String)> =
                stub.comments.iter().map(|c| (c.as_str(), c.to_ascii_lowercase())).collect();
            let class_comments: Vec<(&str, String)> = stub
                .owner
                .as_ref()
                .map_or(&[][..], |owner| owner.class_comments.as_slice())
                .iter()
                .map(|c| (c.as_str(), c.to_ascii_lowercase()))
                .collect();
            if stub_comments.iter().chain(&class_comments).any(|(_, lower)| is_on_purpose(lower)) {
                continue;
            }
            // Destructured parameters have no name, so no `_` saying they are ignored on purpose.
            let all_underscore_params = stub.param_count > 0
                && stub.unused_params.len() == stub.param_count
                && stub.unused_params.iter().all(|name| name.starts_with('_'));
            let matched_comment = stub_comments
                .iter()
                .find(|(raw, lower)| {
                    if all_underscore_params { is_strong_placeholder(raw, lower) } else { is_placeholder(raw, lower) }
                })
                .or_else(|| {
                    (stub.returns.is_some() && !all_underscore_params)
                        .then(|| class_comments.iter().find(|(raw, lower)| is_class_placeholder(raw, lower)))
                        .flatten()
                })
                .map(|&(raw, _)| raw);
            let Some(comment) = matched_comment else {
                continue;
            };
            findings.push(report(stub, comment));
        }
    }
    findings
}

fn is_reachable_in_production(index: &Index<'_>, stub: &Stub) -> bool {
    if stub.is_default_or_route_export || index.is_public(&stub.key) {
        return true;
    }
    let has_prod_ref = |key| index.refs_of(key).iter().any(|r| r.kind.by_value() && !index.in_test(&r.at));
    if has_prod_ref(&stub.key) {
        return true;
    }
    if let Some(owner) = &stub.owner
        && owner.inherited
        && (index.is_public(&owner.class)
            || has_prod_ref(&owner.class)
            || index.classes.get(&owner.class).is_some_and(|cls| cls.decorated))
    {
        return true;
    }
    false
}

fn report(stub: &Stub, comment: &str) -> Finding {
    let display_name = match &stub.owner {
        Some(owner) => format!("{}.{}", owner.class.name, stub.key.name),
        None => stub.key.name.to_string(),
    };
    let returns_desc = match &stub.returns {
        None => "does nothing".to_owned(),
        Some(returns) => format!("always returns `{}`", snippet(returns, 40)),
    };
    let (message, fix) = if stub.unused_params.is_empty() {
        (
            format!("`{display_name}` {returns_desc} under a placeholder comment"),
            format!("implement `{display_name}`, or throw an error so the placeholder fails loudly"),
        )
    } else {
        let params = list_names(stub.unused_params.iter().map(String::as_str));
        (
            format!("`{display_name}` ignores {params} and {returns_desc}"),
            format!(
                "implement `{display_name}` so it uses {params}; until then, throw an error so the placeholder fails \
                 loudly"
            ),
        )
    };
    Finding {
        rule: &RULE,
        key: key(&stub.key.file, &display_name),
        at: stub.at.clone(),
        message,
        evidence: vec![
            format!("its comment calls it a placeholder: \"{}\"", snippet(comment, 100)),
            "production code reaches it".to_owned(),
        ],
        fix,
        legit_if: "the constant or empty body is the intended behavior, such as a deliberate no-op; then reword the \
                   comment to say so instead of calling it a placeholder"
            .to_owned(),
        autofix: Vec::new(),
    }
}

fn is_standin_name(name: &str) -> bool {
    if STANDIN_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        || STANDIN_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
    {
        return true;
    }
    !starts_with_ignore_ascii_case(name, "stubborn")
        && ["noop", "no_op", "mock", "fake", "stub", "dummy"]
            .iter()
            .any(|word| starts_with_ignore_ascii_case(name, word))
}

fn contains_any(haystack: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| contains_phrase(haystack, phrase))
}

fn is_on_purpose(lower: &str) -> bool {
    contains_any(lower, ON_PURPOSE_PHRASES)
}

fn is_strong_placeholder(raw: &str, lower: &str) -> bool {
    has_todo_marker(raw, lower) || contains_any(lower, STRONG_PLACEHOLDER_PHRASES)
}

fn is_placeholder(raw: &str, lower: &str) -> bool {
    is_strong_placeholder(raw, lower)
        || contains_any(lower, SOFT_PLACEHOLDER_PHRASES)
        // "in production" alone describes deployed behavior; require modal intent like "would"/"should"/"will"/"needs".
        || (contains_phrase(lower, "in production") && contains_any(lower, PRODUCTION_MODALS))
}

fn is_class_placeholder(raw: &str, lower: &str) -> bool {
    has_todo_marker(raw, lower) || contains_any(lower, CLASS_PLACEHOLDER_PHRASES)
}

fn has_todo_marker(raw: &str, lower: &str) -> bool {
    contains_phrase(raw, "TODO")
        || contains_phrase(raw, "FIXME")
        || contains_phrase(lower, "todo:")
        || contains_phrase(lower, "fixme:")
}

fn contains_phrase(haystack: &str, phrase: &str) -> bool {
    let bytes = haystack.as_bytes();
    let skip_after = phrase.ends_with([' ', ':']);
    haystack.match_indices(phrase).any(|(start, _)| {
        let before_ok = start.checked_sub(1).and_then(|i| bytes.get(i)).is_none_or(|&b| !is_word_byte(b));
        let after_ok = skip_after || bytes.get(start + phrase.len()).is_none_or(|&b| !is_word_byte(b));
        before_ok && after_ok
    })
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}
