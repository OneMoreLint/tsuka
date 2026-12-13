use std::collections::BTreeSet;

use tsrs_ast::{Node, SourceFile};
use tsrs_core::P;

use super::line_and_column;
use crate::facts::{Directive, Location};
use crate::relative;

const MARKER: &str = "tsuka-ignore";

/// The `tsuka-ignore` comments of `file`, in source order.
pub(super) fn directives(root: &str, file: P<SourceFile>) -> Vec<Directive> {
    let text = file.text();
    if !text.contains(MARKER) {
        return Vec::new();
    }
    // Every comment is trivia before a node: on the line of the token before it, or on lines of its own. A comment
    // alone before a closing brace is missed, but it precedes no code to silence.
    let mut comments = BTreeSet::new();
    collect_comments(text, file.as_node(), &mut comments);
    let lines: Vec<&str> = text.lines().collect();
    comments
        .into_iter()
        .filter_map(|(pos, end)| {
            // korsai-ignore[panic-reachable-from-pub]: the scanner's comment ranges are char boundaries of `text`
            let comment = &text[pos as usize..end as usize];
            let body = match comment.strip_prefix("//") {
                Some(body) => body,
                None => comment.trim_start_matches("/*").trim_end_matches("*/").trim_start_matches('*'),
            };
            let (scope, rules, reason) = parse(body.trim())?;
            let (line, column) = line_and_column(file, pos);
            let (end_line, end_column) = line_and_column(file, end);
            let lines = match scope {
                Scope::File => (1, u32::MAX),
                Scope::Lines => {
                    let code_before = !text[..pos as usize].rsplit('\n').next().unwrap_or_default().trim().is_empty();
                    covered_lines(&lines, code_before, line, end_line)
                }
            };
            let at = Location { file: relative(root, file.file_name()), line, column, end_line, end_column };
            Some(Directive { at, file_wide: scope == Scope::File, rules, reason, lines })
        })
        .collect()
}

fn collect_comments(text: &'static str, node: P<Node>, comments: &mut BTreeSet<(u32, u32)>) {
    let pos = node.pos().expect_source("parsed nodes have source positions");
    let found =
        tsrs_scanner::get_trailing_comment_ranges(text, pos).chain(tsrs_scanner::get_leading_comment_ranges(text, pos));
    comments.extend(found.map(|range| (range.pos(), range.end())));
    node.for_each_child(&mut |child| {
        collect_comments(text, child, comments);
        false
    });
}

#[derive(PartialEq)]
enum Scope {
    Lines,
    File,
}

/// Reads `tsuka-ignore[a, b]: reason` or `tsuka-ignore-file[a]: reason` from a comment's text.
fn parse(body: &str) -> Option<(Scope, Vec<String>, Option<String>)> {
    let rest = body.strip_prefix(MARKER)?;
    let (scope, rest) = match rest.strip_prefix("-file") {
        Some(rest) => (Scope::File, rest),
        None => (Scope::Lines, rest),
    };
    let (rules, rest) = match rest.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
        Some((names, rest)) => {
            let mut rules: Vec<String> =
                names.split(',').map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned).collect();
            rules.sort();
            (rules, rest)
        }
        None => (Vec::new(), rest),
    };
    let reason = rest.trim_start().strip_prefix(':').unwrap_or(rest).trim();
    Some((scope, rules, (!reason.is_empty()).then(|| reason.to_owned())))
}

/// The comment's own line when code comes before it on that line. Otherwise the next line of code, through the
/// decorator lines that start there to the declaration below them.
fn covered_lines(lines: &[&str], code_before: bool, line: u32, end_line: u32) -> (u32, u32) {
    let code = |line: &&str| {
        let line = line.trim();
        !(line.is_empty() || line.starts_with("//") || line.starts_with("/*") || line.starts_with('*'))
    };
    let next_code = lines.iter().skip(end_line as usize).position(code);
    let Some(first) = next_code.filter(|_| !code_before).map(|skipped| end_line as usize + skipped) else {
        return (line, line);
    };
    let decorators = lines.iter().skip(first).take_while(|line| line.trim_start().starts_with('@')).count();
    let last = (first + decorators).min(lines.len() - 1);
    (first as u32 + 1, last as u32 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rules_scope_and_reason() {
        let (scope, rules, reason) = parse("tsuka-ignore[pass-through, field-leak]: the hook pins the type").unwrap();
        assert!(scope == Scope::Lines);
        assert_eq!(rules, ["field-leak", "pass-through"]);
        assert_eq!(reason.as_deref(), Some("the hook pins the type"));

        let (scope, rules, reason) = parse("tsuka-ignore-file[module-cycle]").unwrap();
        assert!(scope == Scope::File);
        assert_eq!(rules, ["module-cycle"]);
        assert_eq!(reason, None);

        let (_, rules, reason) = parse("tsuka-ignore: why").unwrap();
        assert!(rules.is_empty());
        assert_eq!(reason.as_deref(), Some("why"));

        assert!(parse("see tsuka-ignore in the README").is_none());
    }

    #[test]
    fn covers_the_next_code_line_through_decorators() {
        let lines = ["// tsuka-ignore[x]: y", "", "@Injectable()", "@Other()", "export class A {}", "const b = 1;"];
        assert_eq!(covered_lines(&lines, false, 1, 1), (3, 5));
        assert_eq!(covered_lines(&lines, true, 1, 1), (1, 1));
    }
}
