use tsuka_semantic::facts::Stub;

use super::{key, list_names, snippet};
use crate::Finding;
use crate::index::Index;

pub(super) const RULE: &str = "fake-implementation";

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

const PLACEHOLDER_PHRASES: &[&str] = &[
    "in a real",
    "in production",
    "real implementation",
    "actual implementation",
    "proper implementation",
    "full implementation",
    "for now",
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
    "temporarily",
];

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
pub fn check(index: &Index) -> Vec<Finding> {
    let mut findings = Vec::new();
    for file in index.production_files() {
        for stub in &file.stubs {
            if is_standin_name(&stub.key.name)
                || stub.owner_class.as_ref().is_some_and(|cls| is_standin_name(&cls.name))
            {
                continue;
            }
            if !is_reachable_in_production(index, stub) {
                continue;
            }
            if stub.comments.iter().chain(&stub.class_comments).any(|c| is_on_purpose(c)) {
                continue;
            }
            let all_underscore_params =
                stub.param_count > 0 && stub.unused_params.iter().all(|name| name.starts_with('_'));
            let matched_comment = stub
                .comments
                .iter()
                .find(|c| if all_underscore_params { is_strong_placeholder(c) } else { is_placeholder(c) })
                .or_else(|| {
                    (!stub.returns.is_empty() && !all_underscore_params)
                        .then(|| stub.class_comments.iter().find(|c| is_class_placeholder(c)))
                        .flatten()
                });
            let Some(comment) = matched_comment else {
                continue;
            };
            // Empty `void` bodies require at least one parameter or a comment right on the function itself
            // (already guaranteed since `class_comments` is skipped when `returns` is empty).
            if stub.returns.is_empty() && stub.param_count == 0 && !stub.comments.iter().any(|c| is_placeholder(c)) {
                continue;
            }
            findings.push(report(stub, comment));
        }
    }
    findings
}

fn is_reachable_in_production(index: &Index, stub: &Stub) -> bool {
    if stub.is_default_or_route_export || index.is_public(&stub.key) {
        return true;
    }
    let has_prod_ref = |key| index.refs_of(key).iter().any(|r| r.kind.by_value() && !index.in_test(&r.at));
    if has_prod_ref(&stub.key) {
        return true;
    }
    if let Some(cls_key) = &stub.owner_class
        && stub.inherited
        && (index.is_public(cls_key)
            || has_prod_ref(cls_key)
            || index.classes.get(cls_key).is_some_and(|cls| cls.decorated))
    {
        return true;
    }
    false
}

fn report(stub: &Stub, comment: &str) -> Finding {
    let display_name = match &stub.owner_class {
        Some(cls) => format!("{}.{}", cls.name, stub.key.name),
        None => stub.key.name.clone(),
    };
    let returns_desc = if stub.returns.is_empty() {
        "does nothing".to_owned()
    } else {
        format!("always returns `{}`", snippet(&stub.returns, 40))
    };
    let message = if stub.unused_params.is_empty() {
        format!("`{display_name}` {returns_desc} under a placeholder comment")
    } else {
        let params = list_names(stub.unused_params.iter().map(String::as_str));
        format!("`{display_name}` ignores {params} and {returns_desc}")
    };
    let fix = if stub.unused_params.is_empty() {
        format!("implement `{display_name}`, or throw an error so the placeholder fails loudly")
    } else {
        let params = list_names(stub.unused_params.iter().map(String::as_str));
        format!(
            "implement `{display_name}` so it uses {params}; until then, throw an error so the placeholder fails loudly"
        )
    };
    Finding {
        rule: RULE,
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
    let lower = name.to_ascii_lowercase();
    ["noop", "no_op", "mock", "fake", "stub", "dummy"]
        .iter()
        .any(|word| lower.starts_with(word) && !lower.starts_with("stubborn"))
}

fn is_on_purpose(comment: &str) -> bool {
    let lower = comment.to_ascii_lowercase();
    ON_PURPOSE_PHRASES.iter().any(|phrase| contains_phrase(&lower, phrase))
}

fn is_strong_placeholder(comment: &str) -> bool {
    if has_todo_marker(comment) {
        return true;
    }
    let lower = comment.to_ascii_lowercase();
    PLACEHOLDER_PHRASES
        .iter()
        .filter(|&&p| !matches!(p, "for now" | "temporarily" | "in production"))
        .any(|phrase| contains_phrase(&lower, phrase))
        || ["stub", "stubs", "mock", "fake", "faked"].iter().any(|word| contains_word(&lower, word))
}

fn is_placeholder(comment: &str) -> bool {
    if has_todo_marker(comment) {
        return true;
    }
    let lower = comment.to_ascii_lowercase();
    if PLACEHOLDER_PHRASES.iter().any(|phrase| contains_phrase(&lower, phrase)) {
        // "in production" alone describes deployed behavior; require modal intent like "would"/"should"/"will"/"needs".
        if lower.contains("in production")
            && !PLACEHOLDER_PHRASES
                .iter()
                .filter(|&&p| p != "in production")
                .any(|phrase| contains_phrase(&lower, phrase))
        {
            return ["would", "should", "will", "needs", "must"].iter().any(|modal| contains_word(&lower, modal));
        }
        return true;
    }
    ["stub", "stubs", "mock", "fake", "faked", "temporary"].iter().any(|word| contains_word(&lower, word))
}

fn is_class_placeholder(comment: &str) -> bool {
    if has_todo_marker(comment) {
        return true;
    }
    let lower = comment.to_ascii_lowercase();
    CLASS_PLACEHOLDER_PHRASES.iter().any(|phrase| contains_phrase(&lower, phrase))
}

fn has_todo_marker(comment: &str) -> bool {
    contains_word(comment, "TODO")
        || contains_word(comment, "FIXME")
        || contains_phrase(&comment.to_ascii_lowercase(), "todo:")
        || contains_phrase(&comment.to_ascii_lowercase(), "fixme:")
}

fn contains_phrase(haystack: &str, phrase: &str) -> bool {
    haystack.match_indices(phrase).any(|(start, _)| {
        let before = haystack.get(..start).and_then(|s| s.chars().next_back());
        let after = haystack.get(start + phrase.len()..).and_then(|s| s.chars().next());
        !before.is_some_and(is_word_char) && (phrase.ends_with([' ', ':']) || !after.is_some_and(is_word_char))
    })
}

fn contains_word(haystack: &str, word: &str) -> bool {
    haystack.match_indices(word).any(|(start, _)| {
        let before = haystack.get(..start).and_then(|s| s.chars().next_back());
        let after = haystack.get(start + word.len()..).and_then(|s| s.chars().next());
        !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
    })
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}
