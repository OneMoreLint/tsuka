use std::collections::BTreeSet;

use tsrs_ast::{Node, SourceFile};
use tsrs_core::P;

use super::node_pos;
use crate::facts::{Directive, DirectiveScope, Location};
use crate::line_and_column;

const MARKER: &str = "tsuka-ignore";

/// The `tsuka-ignore` comments of `file`, in source order.
pub(super) fn directives(path: &str, file: P<SourceFile>) -> Vec<Directive> {
    let text = file.text();
    if !text.contains(MARKER) {
        return Vec::new();
    }
    // Every comment is trivia before a node: on the line of the token before it, or on lines of its own. A comment
    // alone before a closing brace is missed, but it precedes no code to silence.
    let mut comments = BTreeSet::new();
    collect_comments(text, file.as_node(), &mut comments);
    // Lines as `line_and_column` counts them: CR, LS and PS end a line too.
    let starts = tsrs_scanner::get_ecma_line_starts(&*file);
    let lines: Vec<&str> = starts
        .iter()
        .zip(starts.iter().skip(1).map(|&next| next as usize).chain([text.len()]))
        .map(|(&start, end)| text.get(start as usize..end).unwrap_or_default())
        .collect();
    comments
        .into_iter()
        .filter_map(|(pos, end)| {
            let comment = text.get(pos as usize..end as usize)?;
            let body = match comment.strip_prefix("//") {
                Some(body) => body,
                None => {
                    let inner = comment.strip_prefix("/*").unwrap_or(comment);
                    let inner = inner.strip_suffix("*/").unwrap_or(inner);
                    inner.trim_start_matches('*')
                }
            };
            let parsed = parse(body.trim())?;
            let (line, column) = line_and_column(file, pos);
            let (end_line, end_column) = line_and_column(file, end);
            let scope = match parsed.scope {
                Scope::File => DirectiveScope::File,
                Scope::Lines => {
                    let line_start = starts.get((line as usize).saturating_sub(1)).map_or(0, |&start| start as usize);
                    let code_before = !text.get(line_start..pos as usize)?.trim().is_empty();
                    let (first, last) = covered_lines(&lines, code_before, line, end_line);
                    DirectiveScope::Lines(first..=last)
                }
            };
            let at = Location { file: path.to_owned(), line, column, end_line, end_column };
            Some(Directive { at, scope, rules: parsed.rules, reason: parsed.reason })
        })
        .collect()
}

fn collect_comments(text: &'static str, node: P<Node>, comments: &mut BTreeSet<(u32, u32)>) {
    let pos = node_pos(node);
    let found =
        tsrs_scanner::get_trailing_comment_ranges(text, pos).chain(tsrs_scanner::get_leading_comment_ranges(text, pos));
    for range in found {
        let (start, end) = (range.pos(), range.end());
        if text.get(start as usize..end as usize).is_some_and(|raw| raw.contains(MARKER)) {
            comments.insert((start, end));
        }
    }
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

struct ParsedDirective {
    scope: Scope,
    rules: Vec<String>,
    reason: Option<String>,
}

/// Reads `tsuka-ignore[a, b]: reason` or `tsuka-ignore-file[a]: reason` from a comment's text.
fn parse(body: &str) -> Option<ParsedDirective> {
    let rest = body.strip_prefix(MARKER)?;
    let (scope, rest) = match rest.strip_prefix("-file") {
        Some(rest) => (Scope::File, rest),
        None => (Scope::Lines, rest),
    };
    // A longer word such as `tsuka-ignored` is prose.
    if rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
        return None;
    }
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
    Some(ParsedDirective { scope, rules, reason: (!reason.is_empty()).then(|| reason.to_owned()) })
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
    let last = (first + decorators).min(lines.len().saturating_sub(1));
    let start = u32::try_from(first).unwrap_or(u32::MAX - 1) + 1;
    let end = u32::try_from(last).unwrap_or(u32::MAX - 1) + 1;
    (start, end)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::{FileOverride, Options, analyze_overlay};

    #[test]
    fn parses_rules_scope_and_reason() {
        let parsed = parse("tsuka-ignore[pass-through, field-leak]: the hook pins the type").unwrap();
        assert!(parsed.scope == Scope::Lines);
        assert_eq!(parsed.rules, ["field-leak", "pass-through"]);
        assert_eq!(parsed.reason.as_deref(), Some("the hook pins the type"));

        let parsed = parse("tsuka-ignore-file[module-cycle]").unwrap();
        assert!(parsed.scope == Scope::File);
        assert_eq!(parsed.rules, ["module-cycle"]);
        assert_eq!(parsed.reason, None);

        let parsed = parse("tsuka-ignore: why").unwrap();
        assert!(parsed.rules.is_empty());
        assert_eq!(parsed.reason.as_deref(), Some("why"));

        assert!(parse("see tsuka-ignore in the README").is_none());
        assert!(parse("tsuka-ignored until the migration lands").is_none());
        assert!(parse("tsuka-ignore-files[module-cycle]: typo").is_none());
        assert!(parse("tsuka-ignore-next-line").is_some());
    }

    #[test]
    fn counts_lines_as_ecmascript_does() {
        let dir = crate::tests::TempDir::new("directive-line-breaks");
        let source = "export const a = \"\u{2028}\";\r\n// tsuka-ignore[x]: y\r\nexport const b = 1;\r// tsuka-ignore[x]: z\rexport const c = 2;\r\n";
        let overlay = BTreeMap::from([
            ("tsconfig.json".to_owned(), FileOverride::Replace(r#"{ "include": ["src"] }"#.to_owned())),
            ("src/a.ts".to_owned(), FileOverride::Replace(source.to_owned())),
        ]);
        let facts = analyze_overlay(dir.path(), &Options { checkers: Some(1) }, &overlay).unwrap();
        let file = facts.files.iter().find(|file| file.path == "src/a.ts").unwrap();
        let scopes: Vec<_> = file.directives.iter().map(|directive| directive.scope.clone()).collect();
        assert_eq!(scopes, [DirectiveScope::Lines(4..=4), DirectiveScope::Lines(6..=6)]);
    }

    #[test]
    fn covers_the_next_code_line_through_decorators() {
        let lines = ["// tsuka-ignore[x]: y", "", "@Injectable()", "@Other()", "export class A {}", "const b = 1;"];
        assert_eq!(covered_lines(&lines, false, 1, 1), (3, 5));
        assert_eq!(covered_lines(&lines, true, 1, 1), (1, 1));
    }
}
