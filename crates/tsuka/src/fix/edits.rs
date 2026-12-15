use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use tsuka_semantic::facts::{ImplementsEntry, ImportBinding, Location};

/// Replaces `[start, end)` (UTF-8 byte offsets in LF-normalized text) of `file` with `text`.
/// `lines` marks a whole-line deletion, after which doubled blank lines or blank lines next to a brace go too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TextEdit {
    pub(super) file: String,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) text: String,
    pub(super) lines: bool,
}

impl TextEdit {
    pub(super) fn overlaps(&self, other: &Self) -> bool {
        self.file == other.file && self.start < other.end && other.start < self.end
    }
}

/// Source files as `tsuka fix` reads and writes them. Inside, text has LF line endings and no UTF-8 BOM;
/// on disk each file keeps its original line endings and BOM.
pub(super) struct Sources {
    root: PathBuf,
    originals: BTreeMap<String, Original>,
}

struct Original {
    text: Option<(String, Lines)>,
    crlf: bool,
    bom: bool,
}

impl Sources {
    pub(super) fn new(root: &Path) -> Self {
        Self { root: root.to_path_buf(), originals: BTreeMap::new() }
    }

    fn ensure_loaded(&mut self, file: &str) -> Result<(), String> {
        if !self.originals.contains_key(file) {
            let loaded = load_original(&self.root.join(file))?;
            self.originals.insert(file.to_owned(), loaded);
        }
        Ok(())
    }

    pub(super) fn original(&mut self, file: &str) -> Result<Option<(&str, &Lines)>, String> {
        self.ensure_loaded(file)?;
        Ok(self.originals.get(file).and_then(|orig| orig.text.as_ref().map(|(text, lines)| (text.as_str(), lines))))
    }

    /// Writes `texts` to disk, deleting files mapped to `None` and preserving original CRLF and BOM.
    pub(super) fn write_to_disk(&mut self, texts: &BTreeMap<String, Option<String>>) -> Result<(), String> {
        for (file, wanted) in texts {
            self.ensure_loaded(file)?;
            let path = self.root.join(file);
            match wanted {
                None => {
                    if let Err(err) = fs::remove_file(&path)
                        && err.kind() != std::io::ErrorKind::NotFound
                    {
                        return Err(format!("cannot remove {}: {err}", path.display()));
                    }
                }
                Some(content) => {
                    let orig = self.originals.get(file);
                    let crlf = orig.is_some_and(|o| o.crlf);
                    let bom = orig.is_some_and(|o| o.bom);
                    let encoded = if crlf { content.replace('\n', "\r\n") } else { content.clone() };
                    let mut out = String::with_capacity(encoded.len() + if bom { 3 } else { 0 });
                    if bom {
                        out.push('\u{feff}');
                    }
                    out.push_str(&encoded);
                    fs::write(&path, out).map_err(|err| format!("cannot write {}: {err}", path.display()))?;
                }
            }
        }
        Ok(())
    }
}

fn load_original(path: &Path) -> Result<Original, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Original { text: None, crlf: false, bom: false });
        }
        Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
    };
    let decoded = String::from_utf8(bytes).map_err(|err| format!("{} is not valid UTF-8: {err}", path.display()))?;
    let (bom, stripped) = match decoded.strip_prefix('\u{feff}') {
        Some(rest) => (true, rest),
        None => (false, decoded.as_str()),
    };
    let crlf = stripped.contains("\r\n");
    let text = if crlf || stripped.contains('\r') {
        stripped.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        stripped.to_owned()
    };
    let lines = Lines::new(&text);
    Ok(Original { text: Some((text, lines)), crlf, bom })
}

/// Line starts of LF-normalized text, turning 1-based lines and UTF-16 columns into UTF-8 byte offsets.
pub(super) struct Lines {
    starts: Vec<usize>,
    len: usize,
}

impl Lines {
    pub(super) fn new(text: &str) -> Self {
        let mut starts = vec![0];
        for (idx, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(idx + 1);
            }
        }
        Self { starts, len: text.len() }
    }

    pub(super) fn offset(&self, text: &str, line: u32, utf16_col: u32) -> Option<usize> {
        let line_idx = usize::try_from(line).ok()?.checked_sub(1)?;
        let line_start = *self.starts.get(line_idx)?;
        let line_end = self.starts.get(line_idx + 1).copied().unwrap_or(self.len);
        let slice = text.get(line_start..line_end)?.trim_end_matches('\n');
        let target_utf16 = usize::try_from(utf16_col).ok()?.checked_sub(1)?;
        let mut utf16 = 0;
        for (byte_idx, ch) in slice.char_indices() {
            if utf16 >= target_utf16 {
                return Some(line_start + byte_idx);
            }
            utf16 += ch.len_utf16();
        }
        (utf16 == target_utf16).then_some(line_start + slice.len())
    }

    pub(super) fn span(&self, text: &str, loc: &Location) -> Option<(usize, usize)> {
        let start = self.offset(text, loc.line, loc.column)?;
        let end = self.offset(text, loc.end_line, loc.end_column)?;
        (start <= end).then_some((start, end))
    }

    pub(super) fn line_start(&self, offset: usize) -> usize {
        let idx = match self.starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        self.starts.get(idx).copied().unwrap_or(0)
    }

    pub(super) fn next_line_start(&self, offset: usize) -> usize {
        let idx = match self.starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        self.starts.get(idx + 1).copied().unwrap_or(self.len)
    }
}

/// A replaced range `[start, end)` of a text and the byte length of what replaced it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Span {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) length: usize,
}

/// Where `offset` of the text before `spans` (sorted by `start`) sits after them; `None` if a span replaced it.
pub(super) fn map_offset(offset: usize, spans: &[Span]) -> Option<usize> {
    let mut shift: isize = 0;
    for span in spans {
        if offset < span.start {
            break;
        }
        if offset < span.end {
            return None;
        }
        let delta = isize::try_from(span.length).ok()? - isize::try_from(span.end - span.start).ok()?;
        shift += delta;
    }
    let shifted = isize::try_from(offset).ok()? + shift;
    usize::try_from(shifted).ok()
}

pub(super) struct Edited {
    pub(super) text: String,
    pub(super) spans: Vec<Vec<Span>>,
}

/// Applies `edits` (all for one file) to `text`. Overlapping deletions merge; another edit overlapping an earlier
/// one is dropped. Blank lines left doubled or next to a brace by whole-line deletions go too.
pub(super) fn apply_edits(text: &str, mut edits: Vec<TextEdit>) -> Edited {
    edits.sort_by(|a, b| (a.start, a.end, &a.text, a.lines).cmp(&(b.start, b.end, &b.text, b.lines)));
    edits.dedup();
    let mut merged: Vec<TextEdit> = Vec::new();
    for edit in edits {
        match merged.last_mut() {
            None => merged.push(edit),
            Some(last) if edit.start >= last.end => merged.push(edit),
            Some(last) if last.text.is_empty() && edit.text.is_empty() => {
                last.end = last.end.max(edit.end);
                last.lines = last.lines || edit.lines;
            }
            Some(_) => {}
        }
    }

    let mut out = String::with_capacity(text.len());
    let mut spans = Vec::with_capacity(merged.len());
    let mut seams = BTreeSet::new();
    let mut at = 0;
    for edit in merged {
        if let Some(prefix) = text.get(at..edit.start) {
            out.push_str(prefix);
        }
        spans.push(Span { start: edit.start, end: edit.end, length: edit.text.len() });
        out.push_str(&edit.text);
        if edit.lines {
            seams.insert(out.len());
        }
        at = edit.end;
    }
    if let Some(tail) = text.get(at..) {
        out.push_str(tail);
    }

    let tidied = tidy_blank_lines(&out, &seams);
    let mut all_spans = Vec::with_capacity(1 + tidied.spans.len());
    all_spans.push(spans);
    all_spans.extend(tidied.spans);
    Edited { text: tidied.text, spans: all_spans }
}

/// Removes blank lines left doubled, at the start/end of a file, or next to `{`/`}`/`(`/`)` at each `seam`.
fn tidy_blank_lines(text: &str, seams: &BTreeSet<usize>) -> Edited {
    if seams.is_empty() {
        return Edited { text: text.to_owned(), spans: Vec::new() };
    }
    let raw_lines: Vec<&str> = text.split('\n').collect();
    let mut starts = Vec::with_capacity(raw_lines.len());
    let mut pos = 0;
    for line in &raw_lines {
        starts.push(pos);
        pos += line.len() + 1;
    }
    let count = if text.ends_with('\n') { raw_lines.len().saturating_sub(1) } else { raw_lines.len() };
    let seam_lines: BTreeSet<usize> = seams
        .iter()
        .map(|&seam| match starts.binary_search(&seam) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        })
        .collect();
    let deleted = needless_blank_lines(raw_lines.get(..count).unwrap_or(&raw_lines), &seam_lines);
    if deleted.is_empty() {
        return Edited { text: text.to_owned(), spans: Vec::new() };
    }

    let mut out = String::with_capacity(text.len());
    let mut spans = Vec::with_capacity(deleted.len());
    for (i, line) in raw_lines.iter().enumerate() {
        let start = starts.get(i).copied().unwrap_or(0);
        let end = if i + 1 < raw_lines.len() { start + line.len() + 1 } else { text.len() };
        if deleted.contains(&i) {
            spans.push(Span { start, end, length: 0 });
        } else if let Some(slice) = text.get(start..end) {
            out.push_str(slice);
        }
    }
    Edited { text: out, spans: vec![spans] }
}

fn needless_blank_lines(lines: &[&str], seam_lines: &BTreeSet<usize>) -> BTreeSet<usize> {
    let mut deleted = BTreeSet::new();
    let kept = |from: isize, step: isize, deleted: &BTreeSet<usize>| -> Option<usize> {
        let mut idx = from;
        while idx >= 0 && (idx as usize) < lines.len() {
            let u = idx as usize;
            if !deleted.contains(&u) {
                return Some(u);
            }
            idx += step;
        }
        None
    };

    for &seam in seam_lines {
        let seam = seam as isize;
        let above = kept(seam - 1, -1, &deleted);
        let below = kept(seam, 1, &deleted);
        let previous = above.and_then(|i| lines.get(i)).map(|line| line.trim());
        let next = below.and_then(|i| lines.get(i)).map(|line| line.trim());
        let opens = previous.is_none_or(|line| line.is_empty() || line.ends_with('{') || line.ends_with('('));
        let closes = next.is_none_or(|line| line.starts_with('}') || line.starts_with(')'));
        if let Some(b) = below
            && next == Some("")
            && opens
        {
            deleted.insert(b);
        } else if let Some(a) = above
            && previous == Some("")
            && closes
        {
            deleted.insert(a);
        }
    }
    deleted
}

/// Deletes the code at `loc`: whole lines when nothing except `;`, `,` or a `//` comment is beside it,
/// otherwise the code and the horizontal spaces between it and what stays on the line.
pub(super) fn delete_code(file: &str, text: &str, lines: &Lines, loc: &Location) -> Option<TextEdit> {
    let (start, end) = lines.span(text, loc)?;
    let line_start = lines.line_start(start);
    let last_offset = if end > start { end - 1 } else { start };
    let line_end = lines.next_line_start(last_offset);
    let head = text.get(line_start..start)?;
    let tail = text.get(end..line_end)?.strip_suffix('\n').unwrap_or_else(|| text.get(end..line_end).unwrap_or(""));
    if head.trim().is_empty() && is_ignorable_line_tail(tail) {
        return Some(TextEdit {
            file: file.to_owned(),
            start: line_start,
            end: line_end,
            text: String::new(),
            lines: true,
        });
    }
    let bytes = text.as_bytes();
    let is_space = |idx: usize| matches!(bytes.get(idx), Some(b' ' | b'\t'));
    let mut from = start;
    let mut to = end;
    if tail.trim().is_empty() {
        while from > line_start && is_space(from - 1) {
            from -= 1;
        }
    } else {
        while is_space(to) {
            to += 1;
        }
    }
    Some(TextEdit { file: file.to_owned(), start: from, end: to, text: String::new(), lines: false })
}

/// Deletes a declaration together with immediately preceding doc comments (`/** ... */`) and `//` comments
/// attached to it (sparing region markers and file-level directives).
pub(super) fn delete_declaration(file: &str, text: &str, lines: &Lines, loc: &Location) -> Option<TextEdit> {
    let mut edit = delete_code(file, text, lines, loc)?;
    if !edit.lines {
        return Some(edit);
    }
    let mut from = edit.start;
    while from > 0 {
        let above = lines.line_start(from - 1);
        let line = text.get(above..from)?.trim();
        if line.starts_with("//") {
            if is_kept_comment_line(line) {
                break;
            }
            from = above;
        } else if line.ends_with("*/") {
            // Walk up to the opening `/*` of a block/JSDoc comment, staying within one comment.
            let Some(block_start) = find_block_comment_start(text, lines, above, from) else {
                break;
            };
            from = block_start;
        } else {
            break;
        }
    }
    edit.start = from;
    Some(edit)
}

fn find_block_comment_start(text: &str, lines: &Lines, end_line_start: usize, end_line_end: usize) -> Option<usize> {
    let line = text.get(end_line_start..end_line_end)?.trim();
    if line.starts_with("/*") {
        return (!is_kept_comment_line(line)).then_some(end_line_start);
    }
    let mut cur = end_line_start;
    while cur > 0 {
        let up = lines.line_start(cur - 1);
        let trimmed = text.get(up..cur)?.trim();
        if trimmed.starts_with("/*") {
            return (!is_kept_comment_line(trimmed)).then_some(up);
        }
        if trimmed.contains("*/") {
            return None;
        }
        cur = up;
    }
    None
}

fn is_kept_comment_line(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower.trim_start_matches('/').trim_start_matches('*').trim_start();
    rest.starts_with("#region")
        || rest.starts_with("#endregion")
        || rest.starts_with("region")
        || rest.starts_with("endregion")
        || rest.starts_with("<editor-fold")
        || rest.starts_with("</editor-fold")
        || rest.starts_with("tsuka-ignore-file")
        || rest.starts_with("@ts-")
}

fn is_ignorable_line_tail(tail: &str) -> bool {
    let trimmed = tail.trim_start_matches([' ', '\t', ';', ',']);
    trimmed.is_empty() || trimmed.starts_with("//")
}

/// Removes one entry from a class's `implements` clause, or the whole `implements` clause when it is the last entry.
pub(super) fn remove_implements_entry(
    file: &str,
    text: &str,
    lines: &Lines,
    entry: &ImplementsEntry,
) -> Option<TextEdit> {
    if entry.clause_len <= 1 {
        let (mut start, end) = lines.span(text, &entry.clause)?;
        let bytes = text.as_bytes();
        while start > 0 && matches!(bytes.get(start - 1), Some(b' ' | b'\t')) {
            start -= 1;
        }
        return Some(TextEdit { file: file.to_owned(), start, end, text: String::new(), lines: false });
    }
    let (start, end) = lines.span(text, &entry.entry)?;
    let (clause_start, clause_end) = lines.span(text, &entry.clause)?;
    remove_comma_list_item(file, text, lines, start, end, clause_start, clause_end)
}

/// Removes one named import specifier, deleting the whole `import` statement when it is the sole binding.
pub(super) fn remove_import_binding(
    file: &str,
    text: &str,
    lines: &Lines,
    binding: &ImportBinding,
) -> Option<TextEdit> {
    if binding.sole_in_statement {
        return delete_code(file, text, lines, &binding.statement);
    }
    let (start, end) = lines.span(text, &binding.specifier)?;
    let (stmt_start, stmt_end) = lines.span(text, &binding.statement)?;
    let before = text.get(stmt_start..start)?;
    let after = text.get(end..stmt_end)?;
    let before_trim = before.trim_end();
    let after_trim = after.trim_start();
    // `import Default, { Only } from "./mod";` -> remove `, { Only }`.
    if before_trim.ends_with('{') && after_trim.starts_with('}') {
        let open_brace = stmt_start + before_trim.len() - 1;
        let close_brace = end + (after.len() - after_trim.len()) + 1;
        let before_brace = text.get(stmt_start..open_brace)?.trim_end();
        if before_brace.ends_with(',') {
            let comma = stmt_start + before_brace.len() - 1;
            return Some(TextEdit {
                file: file.to_owned(),
                start: comma,
                end: close_brace,
                text: String::new(),
                lines: false,
            });
        }
        return None;
    }
    remove_comma_list_item(file, text, lines, start, end, stmt_start, stmt_end)
}

/// Removes an item at `[start, end)` from a comma-separated list inside `[container_start, container_end)`.
fn remove_comma_list_item(
    file: &str,
    text: &str,
    lines: &Lines,
    start: usize,
    end: usize,
    container_start: usize,
    container_end: usize,
) -> Option<TextEdit> {
    let after = text.get(end..container_end)?;
    let after_trim = after.trim_start();
    if after_trim.starts_with(',') {
        let comma_end = end + (after.len() - after_trim.len()) + 1;
        // Multi-line entry on its own line: delete the whole line.
        let line_start = lines.line_start(start);
        let line_end = lines.next_line_start(comma_end.saturating_sub(1));
        if text.get(line_start..start)?.trim().is_empty() && text.get(comma_end..line_end)?.trim().is_empty() {
            return Some(TextEdit {
                file: file.to_owned(),
                start: line_start,
                end: line_end,
                text: String::new(),
                lines: true,
            });
        }
        let rest = text.get(comma_end..container_end)?;
        let ws = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        return Some(TextEdit { file: file.to_owned(), start, end: comma_end + ws, text: String::new(), lines: false });
    }
    let before = text.get(container_start..start)?;
    let before_trim = before.trim_end();
    if before_trim.ends_with(',') {
        let comma = container_start + before_trim.len() - 1;
        return Some(TextEdit { file: file.to_owned(), start: comma, end, text: String::new(), lines: false });
    }
    None
}

/// Whether `text` contains only whitespace and JS/TS comments (no statements, imports, or declarations).
pub(super) fn has_no_code(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' => i += 1,
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
            }
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loc(line: u32, column: u32, end_line: u32, end_column: u32) -> Location {
        Location { file: "src/a.ts".into(), line, column, end_line, end_column }
    }

    #[test]
    fn lines_handles_utf16_columns() {
        let text = "const a = \"😀\";\nconst b = 1;\n";
        let lines = Lines::new(text);
        // `😀` is 2 UTF-16 code units (4 UTF-8 bytes), starting at col 12.
        assert_eq!(lines.offset(text, 1, 1), Some(0));
        assert_eq!(lines.offset(text, 1, 14), Some("const a = \"😀".len()));
        assert_eq!(lines.offset(text, 2, 7), Some("const a = \"😀\";\nconst ".len()));
    }

    #[test]
    fn delete_declaration_takes_jsdoc_and_tidies_blank_lines() {
        let text = "export class A {\n  /** doc */\n  count = 0;\n\n  keep = 1;\n}\n";
        let lines = Lines::new(text);
        let edit = delete_declaration("src/a.ts", text, &lines, &loc(3, 3, 3, 13)).unwrap();
        let edited = apply_edits(text, vec![edit]);
        assert_eq!(edited.text, "export class A {\n  keep = 1;\n}\n");
    }

    #[test]
    fn delete_code_handles_inline_trailing_comment() {
        let text = "const x = 1; // tsuka-ignore[pass-through]: old\n";
        let lines = Lines::new(text);
        let edit = delete_code("src/a.ts", text, &lines, &loc(1, 14, 1, 48)).unwrap();
        let edited = apply_edits(text, vec![edit]);
        assert_eq!(edited.text, "const x = 1;\n");
    }

    #[test]
    fn map_offset_tracks_shifts_and_deletions() {
        let spans = vec![Span { start: 5, end: 10, length: 2 }];
        assert_eq!(map_offset(4, &spans), Some(4));
        assert_eq!(map_offset(5, &spans), None);
        assert_eq!(map_offset(9, &spans), None);
        assert_eq!(map_offset(10, &spans), Some(7));
        assert_eq!(map_offset(15, &spans), Some(12));
    }

    #[test]
    fn has_no_code_detects_comment_only_files() {
        assert!(has_no_code("  \n// header\n/* block */\n"));
        assert!(!has_no_code("// header\nexport const x = 1;\n"));
        assert!(!has_no_code("import \"./side-effect\";\n"));
    }
}
