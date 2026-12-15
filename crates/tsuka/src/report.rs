use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;

use serde::Serialize;
use serde_json::json;
use tsuka_semantic::facts::Location;

use crate::rules::Severity;
use crate::{Finding, Outcome, RULES, Rule, rule};

const MAX_SNIPPET_WIDTH: usize = 120;
const TAB_WIDTH: usize = 4;
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Human-readable report with single-line source snippets, caret underlines, optional ANSI colors and a summary.
pub fn pretty(root: &Path, outcome: &Outcome, color: bool) -> String {
    let Palette { bold, bold_red, bold_yellow, bold_cyan, bold_green, yellow, reset } = Palette::new(color);
    let mut sources = std::collections::BTreeMap::new();
    let mut out = String::new();

    for finding in &outcome.findings {
        let at = &finding.at;
        let severity = rule_of(finding).profile.severity();
        let paint = if severity == Severity::Error { bold_red } else { bold_yellow };
        let gutter = at.line.to_string().len().max(2);
        let pad = " ".repeat(gutter);
        writeln!(out, "{paint}{}[{}]{reset}{bold}: {}{reset}", severity.name(), finding.rule, finding.message).unwrap();
        writeln!(out, "{pad}{bold_cyan}-->{reset} {}:{}:{}", at.file, at.line, at.column).unwrap();

        let source =
            sources.entry(&at.file).or_insert_with(|| std::fs::read_to_string(root.join(&at.file)).ok()).as_deref();
        if let Some(snippet) = source.and_then(|text| extract_snippet(text, at)) {
            let (indent, carets) = (" ".repeat(snippet.offset), "^".repeat(snippet.width));
            writeln!(out, "{pad} {bold_cyan}|{reset}").unwrap();
            writeln!(out, "{bold_cyan}{:>gutter$} |{reset} {}", at.line, snippet.line).unwrap();
            writeln!(out, "{pad} {bold_cyan}|{reset} {indent}{paint}{carets}{reset}").unwrap();
        }

        for evidence in &finding.evidence {
            writeln!(out, "{pad} {bold_cyan}= evidence:{reset} {evidence}").unwrap();
        }
        writeln!(out, "{pad} {bold_cyan}={reset} {bold_green}fix:{reset} {}", finding.fix).unwrap();
        writeln!(out, "{pad} {bold_cyan}={reset} {yellow}legit if:{reset} {}", finding.legit_if).unwrap();
        out.push('\n');
    }

    for note in &outcome.notes {
        writeln!(out, "{bold_cyan}note{reset}: {}", note.message).unwrap();
        let at = &note.at;
        writeln!(out, "  {bold_cyan}-->{reset} {}:{}:{}", at.file, at.line, at.column).unwrap();
    }
    if !outcome.notes.is_empty() {
        out.push('\n');
    }

    let mut extras = Vec::new();
    if outcome.suppressed > 0 {
        extras.push(format!("{} suppressed", outcome.suppressed));
    }
    if outcome.baselined > 0 {
        extras.push(format!("{} baselined", outcome.baselined));
    }
    let extras = if extras.is_empty() { String::new() } else { format!(" ({})", extras.join(", ")) };
    let count = outcome.findings.len();
    if count == 0 {
        writeln!(out, "{bold}tsuka: no findings{extras}{reset}").unwrap();
    } else {
        let files = outcome.findings.iter().map(|finding| &finding.at.file).collect::<BTreeSet<_>>().len();
        let finding_word = if count == 1 { "finding" } else { "findings" };
        let file_word = if files == 1 { "file" } else { "files" };
        writeln!(out, "{bold_red}{count} {finding_word}{reset}{bold} in {files} {file_word}{extras}{reset}").unwrap();
    }
    if let Some(hint) = fix_hint(outcome) {
        writeln!(out, "{hint}").unwrap();
    }
    out
}

/// How many findings and unused suppressions `tsuka fix` can take; `None` when none.
fn fix_hint(outcome: &Outcome) -> Option<String> {
    let fixable = outcome.findings.iter().filter(|finding| finding.fixable()).count();
    let unused = outcome.notes.iter().filter(|note| note.fixable()).count();
    let mut parts = Vec::new();
    if fixable > 0 {
        if fixable == outcome.findings.len() {
            parts.push("fix all of them".to_owned());
        } else {
            parts.push(format!("fix {fixable} of them"));
        }
    }
    if unused > 0 {
        let word = if unused == 1 { "unused suppression" } else { "unused suppressions" };
        parts.push(format!("remove {unused} {word}"));
    }
    (!parts.is_empty()).then(|| format!("tsuka: `tsuka fix` can {} by itself", parts.join(" and ")))
}

/// Bump `SCHEMA_VERSION` when a field changes meaning or goes away; new fields keep it.
const SCHEMA_VERSION: u32 = 1;

#[derive(Serialize)]
struct Json<'a> {
    schema_version: u32,
    tool: Tool,
    count: usize,
    suppressed: usize,
    baselined: usize,
    findings: Vec<JsonFinding<'a>>,
    notes: Vec<JsonNote<'a>>,
}

#[derive(Serialize)]
struct Tool {
    name: &'static str,
    version: &'static str,
}

#[derive(Serialize)]
struct JsonFinding<'a> {
    rule: &'static str,
    severity: &'static str,
    profile: &'static str,
    category: &'static str,
    fingerprint: String,
    message: &'a str,
    location: &'a Location,
    evidence: &'a [String],
    fixable: bool,
    fix: &'a str,
    legit_if: &'a str,
    suppress: String,
    docs_url: String,
}

#[derive(Serialize)]
struct JsonNote<'a> {
    message: &'a str,
    location: &'a Location,
}

pub fn json(outcome: &Outcome) -> String {
    let findings = outcome
        .findings
        .iter()
        .map(|finding| {
            let rule = rule_of(finding);
            JsonFinding {
                rule: rule.name,
                severity: rule.profile.severity().name(),
                profile: rule.profile.name(),
                category: rule.category,
                fingerprint: finding.fingerprint(),
                message: &finding.message,
                location: &finding.at,
                evidence: &finding.evidence,
                fixable: finding.fixable(),
                fix: &finding.fix,
                legit_if: &finding.legit_if,
                suppress: rule.suppress(),
                docs_url: rule.docs_url(),
            }
        })
        .collect();
    let notes = outcome.notes.iter().map(|note| JsonNote { message: &note.message, location: &note.at }).collect();
    let report = Json {
        schema_version: SCHEMA_VERSION,
        tool: Tool { name: "tsuka", version: VERSION },
        count: outcome.findings.len(),
        suppressed: outcome.suppressed,
        baselined: outcome.baselined,
        findings,
        notes,
    };
    // korsai-ignore[panic-reachable-from-pub]: serde_json fails only on non-string map keys, and the report has none
    serde_json::to_string_pretty(&report).expect("reports serialize") + "\n"
}

/// SARIF 2.1.0, in the shape GitHub code scanning accepts.
pub fn sarif(outcome: &Outcome) -> String {
    let rules: Vec<_> = RULES
        .iter()
        .map(|rule| {
            let name: String = rule.name.split('-').flat_map(|word| word.split_at_checked(1)).map(|(head, tail)| head.to_uppercase() + tail).collect();
            json!({
                "id": rule.name,
                "name": name,
                "shortDescription": { "text": rule.summary },
                "fullDescription": { "text": rule.summary },
                "helpUri": rule.docs_url(),
                "help": { "text": format!("{} Suppress with `{}`. See {}", rule.summary, rule.suppress(), rule.docs_url()) },
                "defaultConfiguration": { "level": rule.profile.severity().name() },
                "properties": { "tags": [rule.category, rule.profile.name()] },
            })
        })
        .collect();
    let results: Vec<_> = outcome
        .findings
        .iter()
        .map(|finding| {
            let rule = rule_of(finding);
            let evidence: String = finding.evidence.iter().map(|line| format!("\nevidence: {line}")).collect();
            let at = &finding.at;
            json!({
                "ruleId": rule.name,
                "ruleIndex": RULES.iter().position(|other| other.name == rule.name),
                "level": rule.profile.severity().name(),
                "message": {
                    "text": format!("{}{evidence}\nfix: {}\nlegit if: {}", finding.message, finding.fix, finding.legit_if),
                },
                "locations": [{
                    "physicalLocation": {
                        "artifactLocation": { "uri": at.file, "uriBaseId": "%SRCROOT%" },
                        "region": {
                            "startLine": at.line,
                            "startColumn": at.column,
                            "endLine": at.end_line,
                            "endColumn": at.end_column,
                        },
                    },
                }],
                "partialFingerprints": { "tsuka/v1": finding.fingerprint() },
            })
        })
        .collect();
    let report = json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "tsuka",
                    "version": VERSION,
                    "semanticVersion": VERSION,
                    "informationUri": "https://github.com/OneMoreLint/tsuka",
                    "rules": rules,
                },
            },
            "results": results,
            "columnKind": "utf16CodeUnits",
        }],
    });
    format!("{report:#}\n")
}

struct Palette {
    bold: &'static str,
    bold_red: &'static str,
    bold_yellow: &'static str,
    bold_cyan: &'static str,
    bold_green: &'static str,
    yellow: &'static str,
    reset: &'static str,
}

impl Palette {
    fn new(color: bool) -> Self {
        if color {
            Self {
                bold: "\x1b[1m",
                bold_red: "\x1b[1;31m",
                bold_yellow: "\x1b[1;33m",
                bold_cyan: "\x1b[1;36m",
                bold_green: "\x1b[1;32m",
                yellow: "\x1b[33m",
                reset: "\x1b[0m",
            }
        } else {
            Self { bold: "", bold_red: "", bold_yellow: "", bold_cyan: "", bold_green: "", yellow: "", reset: "" }
        }
    }
}

struct Snippet {
    line: String,
    offset: usize,
    width: usize,
}

fn rule_of(finding: &Finding) -> &'static Rule {
    // korsai-ignore[panic-reachable-from-pub]: every rule takes the names of its findings from its entry in `RULES`
    rule(finding.rule).expect("findings come from known rules")
}

fn extract_snippet(source: &str, at: &Location) -> Option<Snippet> {
    let raw = source.lines().nth(at.line.checked_sub(1)? as usize)?;
    let start_char = utf16_offset_to_char_index(raw, at.column.saturating_sub(1) as usize);
    // A node that spans lines is underlined to the end of its first line.
    let end_char = if at.end_line == at.line {
        utf16_offset_to_char_index(raw, at.end_column.saturating_sub(1) as usize)
    } else {
        raw.chars().count()
    };
    let span_chars = end_char.saturating_sub(start_char).max(1);

    let mut expanded = String::with_capacity(raw.len());
    let mut vis_len = 0usize;
    let mut vis_start = None;
    let mut vis_end = None;
    for (idx, ch) in raw.chars().enumerate() {
        if idx == start_char {
            vis_start = Some(vis_len);
        }
        if ch == '\t' {
            expanded.extend(std::iter::repeat_n(' ', TAB_WIDTH));
            vis_len += TAB_WIDTH;
        } else if ch != '\r' {
            expanded.push(ch);
            vis_len += 1;
        }
        if idx + 1 == start_char + span_chars {
            vis_end = Some(vis_len);
        }
    }
    let total = vis_len;
    let vis_start = vis_start.unwrap_or(total);
    let vis_end = vis_end.unwrap_or_else(|| total.max(vis_start + 1));
    let vis_width = vis_end.saturating_sub(vis_start).max(1);

    if total <= MAX_SNIPPET_WIDTH {
        let clamped_width = vis_width.min(total.saturating_sub(vis_start).max(1));
        return Some(Snippet { line: expanded, offset: vis_start, width: clamped_width });
    }

    let win_start = vis_start.saturating_sub(30);
    let has_left = win_start > 0;
    let budget = MAX_SNIPPET_WIDTH - usize::from(has_left);
    let remaining = total.saturating_sub(win_start);
    let has_right = remaining > budget;
    let body_len = if has_right { budget.saturating_sub(1) } else { remaining };
    let win_end = (win_start + body_len).min(total);

    let mut line = String::new();
    if has_left {
        line.push('…');
    }
    line.extend(expanded.chars().skip(win_start).take(win_end - win_start));
    if has_right {
        line.push('…');
    }
    let offset = (vis_start - win_start) + usize::from(has_left);
    let max_carets = (win_end.saturating_sub(vis_start)).max(1);
    Some(Snippet { line, offset, width: vis_width.min(max_carets) })
}

fn utf16_offset_to_char_index(line: &str, utf16_col: usize) -> usize {
    let mut utf16 = 0;
    for (idx, ch) in line.chars().enumerate() {
        if utf16 >= utf16_col {
            return idx;
        }
        utf16 += ch.len_utf16();
    }
    line.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Finding, Note};

    fn at(line: u32, column: u32, end_column: u32) -> Location {
        Location { file: "src/api.ts".into(), line, column, end_line: line, end_column }
    }

    fn sample() -> Outcome {
        let finding = Finding {
            rule: "invariant-argument",
            key: "src/api.ts#fetchUser(retries)".into(),
            at: at(1, 39, 54),
            message: "every call of `fetchUser` passes `3` as `retries`".into(),
            evidence: vec!["production calls: src/page.ts:4:3".into()],
            fix: "remove `retries` and use `3` inside `fetchUser`".into(),
            legit_if: "callers outside this project need other values".into(),
            autofix: Vec::new(),
        };
        let note =
            Note { at: at(3, 1, 30), message: "unused tsuka-ignore[pass-through]".into(), unused_directive: None };
        Outcome { findings: vec![finding], suppressed: 2, baselined: 0, notes: vec![note] }
    }

    #[test]
    fn pretty_renders_snippet_notes_and_summary() {
        let dir = std::env::temp_dir().join(format!("tsuka-report-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("src/api.ts"),
            "export function fetchUser(id: string, retries: number): string {\n  return `${id}:${retries}`;\n}\n",
        )
        .unwrap();

        let outcome = sample();
        let plain = pretty(&dir, &outcome, false);
        assert!(plain.starts_with("warning[invariant-argument]: "));
        assert!(plain.contains(" 1 | export function fetchUser(id: string, retries: number): string {\n"));
        assert!(plain.contains("   |                                       ^^^^^^^^^^^^^^^\n"));
        assert!(plain.contains("note: unused tsuka-ignore[pass-through]\n  --> src/api.ts:3:1\n"));
        assert!(plain.ends_with("1 finding in 1 file (2 suppressed)\n"));
        assert!(!plain.contains('\x1b'));

        let colored = pretty(&dir, &outcome, true);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(colored.contains("\x1b[1;33mwarning[invariant-argument]\x1b[0m"));
        assert!(colored.contains("\x1b[1;33m^^^^^^^^^^^^^^^\x1b[0m"));

        let clean = Outcome { baselined: 1, ..Outcome::default() };
        assert_eq!(pretty(&dir, &clean, false), "tsuka: no findings (1 baselined)\n");
    }

    #[test]
    fn json_carries_the_contract() {
        let report: serde_json::Value = serde_json::from_str(&json(&sample())).unwrap();
        assert_eq!(report["schema_version"], 1);
        assert_eq!(report["count"], 1);
        assert_eq!(report["suppressed"], 2);
        let finding = &report["findings"][0];
        assert_eq!(finding["severity"], "warning");
        assert_eq!(finding["profile"], "experimental");
        assert_eq!(finding["fingerprint"], sample().findings[0].fingerprint());
        assert_eq!(finding["fixable"], false);
        assert_eq!(finding["location"]["end_column"], 54);
        assert_eq!(finding["suppress"], "// tsuka-ignore[invariant-argument]: <reason>");
        assert_eq!(
            finding["docs_url"],
            "https://github.com/OneMoreLint/tsuka/blob/main/docs/rules/invariant-argument.md"
        );
        assert_eq!(report["notes"][0]["location"]["line"], 3);
    }

    #[test]
    fn snippet_expands_tabs_and_windows_long_lines() {
        let tabbed = extract_snippet("\t\tconst value = 42;", &at(1, 9, 14)).unwrap();
        assert_eq!(tabbed.line, "        const value = 42;");
        assert_eq!(tabbed.offset, 14);
        assert_eq!(tabbed.width, 5);

        let long = format!("{}target{}", "a".repeat(80), "b".repeat(120));
        let windowed = extract_snippet(&long, &at(1, 81, 87)).unwrap();
        assert!(windowed.line.starts_with('…'));
        assert!(windowed.line.ends_with('…'));
        assert!(windowed.line.chars().count() <= MAX_SNIPPET_WIDTH);
        let highlighted: String = windowed.line.chars().skip(windowed.offset).take(windowed.width).collect();
        assert_eq!(highlighted, "target");
    }
}
