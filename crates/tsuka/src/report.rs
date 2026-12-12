use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::Path;

use crate::Finding;

const MAX_SNIPPET_WIDTH: usize = 120;
const TAB_WIDTH: usize = 4;

/// Compact plain-text report without source snippets or ANSI codes, used by snapshot tests.
pub fn text(findings: &[Finding]) -> String {
    let mut out = String::new();
    for finding in findings {
        let at = &finding.at;
        writeln!(out, "error[{}]: {}", finding.rule, finding.message).unwrap();
        writeln!(out, "  --> {}:{}:{}", at.file, at.line, at.column).unwrap();
        for evidence in &finding.evidence {
            writeln!(out, "   = evidence: {evidence}").unwrap();
        }
        writeln!(out, "   = fix: {}", finding.fix).unwrap();
        writeln!(out, "   = legit if: {}", finding.legit_if).unwrap();
        out.push('\n');
    }
    out
}

/// Human-readable report with single-line source snippets, caret underlines, optional ANSI colors and a summary.
pub fn pretty(root: &Path, findings: &[Finding], color: bool) -> String {
    if findings.is_empty() {
        return String::new();
    }
    let style = Palette::new(color);
    let mut sources: BTreeMap<&str, Option<String>> = BTreeMap::new();
    let mut files: BTreeSet<&str> = BTreeSet::new();
    let mut out = String::new();

    for finding in findings {
        let at = &finding.at;
        files.insert(&at.file);
        let gutter = at.line.to_string().len().max(2);
        let pad = " ".repeat(gutter);

        writeln!(
            out,
            "{error}error[{rule}]{reset}{bold}: {msg}{reset}",
            error = style.bold_red,
            rule = finding.rule,
            bold = style.bold,
            msg = finding.message,
            reset = style.reset,
        )
        .unwrap();
        writeln!(
            out,
            "{pad}{cyan}-->{reset} {}:{}:{}",
            at.file,
            at.line,
            at.column,
            cyan = style.bold_cyan,
            reset = style.reset,
        )
        .unwrap();

        let source =
            sources.entry(&at.file).or_insert_with(|| std::fs::read_to_string(root.join(&at.file)).ok()).as_deref();
        if let Some(snippet) = source.and_then(|text| extract_snippet(text, at.line, at.column, at.length)) {
            writeln!(out, "{pad} {cyan}|{reset}", cyan = style.bold_cyan, reset = style.reset).unwrap();
            writeln!(
                out,
                "{cyan}{line:>gutter$} |{reset} {code}",
                line = at.line,
                code = snippet.line,
                cyan = style.bold_cyan,
                reset = style.reset,
            )
            .unwrap();
            writeln!(
                out,
                "{pad} {cyan}|{reset} {indent}{red}{carets}{reset}",
                indent = " ".repeat(snippet.offset),
                carets = "^".repeat(snippet.width),
                cyan = style.bold_cyan,
                red = style.bold_red,
                reset = style.reset,
            )
            .unwrap();
        }

        for evidence in &finding.evidence {
            writeln!(out, "{pad} {cyan}= evidence:{reset} {evidence}", cyan = style.bold_cyan, reset = style.reset,)
                .unwrap();
        }
        writeln!(
            out,
            "{pad} {cyan}={reset} {green}fix:{reset} {}",
            finding.fix,
            cyan = style.bold_cyan,
            green = style.bold_green,
            reset = style.reset,
        )
        .unwrap();
        writeln!(
            out,
            "{pad} {cyan}={reset} {yellow}legit if:{reset} {}",
            finding.legit_if,
            cyan = style.bold_cyan,
            yellow = style.yellow,
            reset = style.reset,
        )
        .unwrap();
        out.push('\n');
    }

    let finding_word = if findings.len() == 1 { "finding" } else { "findings" };
    let file_word = if files.len() == 1 { "file" } else { "files" };
    writeln!(
        out,
        "{red}{} {finding_word}{reset}{bold} in {} {file_word}{reset}",
        findings.len(),
        files.len(),
        red = style.bold_red,
        bold = style.bold,
        reset = style.reset,
    )
    .unwrap();
    out
}

pub fn json(findings: &[Finding]) -> String {
    serde_json::to_string_pretty(findings).expect("findings serialize")
}

struct Palette {
    bold: &'static str,
    bold_red: &'static str,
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
                bold_cyan: "\x1b[1;36m",
                bold_green: "\x1b[1;32m",
                yellow: "\x1b[33m",
                reset: "\x1b[0m",
            }
        } else {
            Self { bold: "", bold_red: "", bold_cyan: "", bold_green: "", yellow: "", reset: "" }
        }
    }
}

struct Snippet {
    line: String,
    offset: usize,
    width: usize,
}

fn extract_snippet(source: &str, line: u32, column: u32, length: u32) -> Option<Snippet> {
    let raw = source.lines().nth(line.checked_sub(1)? as usize)?;
    let start_char = utf16_offset_to_char_index(raw, column.saturating_sub(1) as usize);
    let span_chars = length.max(1) as usize;

    let mut expanded = String::with_capacity(raw.len());
    let mut vis_start = None;
    let mut vis_end = None;
    for (idx, ch) in raw.chars().enumerate() {
        if idx == start_char {
            vis_start = Some(expanded.chars().count());
        }
        if ch == '\t' {
            for _ in 0..TAB_WIDTH {
                expanded.push(' ');
            }
        } else if ch != '\r' {
            expanded.push(ch);
        }
        if idx + 1 == start_char + span_chars {
            vis_end = Some(expanded.chars().count());
        }
    }
    let total = expanded.chars().count();
    let vis_start = vis_start.unwrap_or(total);
    let vis_end = vis_end.unwrap_or_else(|| total.max(vis_start + 1));
    let vis_width = vis_end.saturating_sub(vis_start).max(1);

    if total <= MAX_SNIPPET_WIDTH {
        let clamped_width = vis_width.min(total.saturating_sub(vis_start).max(1));
        return Some(Snippet { line: expanded, offset: vis_start, width: clamped_width });
    }

    let chars: Vec<char> = expanded.chars().collect();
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
    line.extend(&chars[win_start..win_end]);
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
    use tsuka_semantic::facts::Location;

    use super::*;

    fn sample_finding(file: &str, line: u32, column: u32, length: u32) -> Finding {
        Finding {
            rule: "invariant-argument",
            at: Location { file: file.into(), line, column, length },
            message: "every call of `fetchUser` passes `3` as `retries`".into(),
            evidence: vec!["production calls: src/page.ts:4:3".into()],
            fix: "remove `retries` and use `3` inside `fetchUser`".into(),
            legit_if: "callers outside this project need other values".into(),
        }
    }

    #[test]
    fn pretty_renders_snippet_and_summary() {
        let dir = std::env::temp_dir().join(format!("tsuka-report-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("src/api.ts"),
            "export function fetchUser(id: string, retries: number): string {\n  return `${id}:${retries}`;\n}\n",
        )
        .unwrap();

        let findings = [sample_finding("src/api.ts", 1, 39, 15)];
        let plain = pretty(&dir, &findings, false);
        assert!(plain.contains(" 1 | export function fetchUser(id: string, retries: number): string {\n"));
        assert!(plain.contains("   |                                       ^^^^^^^^^^^^^^^\n"));
        assert!(plain.ends_with("1 finding in 1 file\n"));
        assert!(!plain.contains('\x1b'));

        let colored = pretty(&dir, &findings, true);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(colored.contains("\x1b[1;31merror[invariant-argument]\x1b[0m"));
        assert!(colored.contains("\x1b[1;31m^^^^^^^^^^^^^^^\x1b[0m"));
    }

    #[test]
    fn snippet_expands_tabs_and_windows_long_lines() {
        let tabbed = extract_snippet("\t\tconst value = 42;", 1, 9, 5).unwrap();
        assert_eq!(tabbed.line, "        const value = 42;");
        assert_eq!(tabbed.offset, 14);
        assert_eq!(tabbed.width, 5);

        let long = format!("{}target{}", "a".repeat(80), "b".repeat(120));
        let windowed = extract_snippet(&long, 1, 81, 6).unwrap();
        assert!(windowed.line.starts_with('…'));
        assert!(windowed.line.ends_with('…'));
        assert!(windowed.line.chars().count() <= MAX_SNIPPET_WIDTH);
        let highlighted: String = windowed.line.chars().skip(windowed.offset).take(windowed.width).collect();
        assert_eq!(highlighted, "target");
    }
}
