use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use tsuka_semantic::FileOverride;
use tsuka_semantic::facts::{ImplementsEntry, ImportBinding, Location};

use super::{Draft, FixError, write_atomically};
use crate::starts_with_ignore_ascii_case;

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
/// on disk each file keeps its BOM and the original ending of every line break the edits leave.
pub(super) struct Sources {
    root: PathBuf,
    /// `None` for a file that did not exist when first read.
    originals: BTreeMap<String, Option<Original>>,
}

struct Original {
    /// The bytes on disk, to notice a file that changed before the fixes are written.
    raw: Vec<u8>,
    text: String,
    lines: Lines,
    /// The ending on disk of each `\n` in `text`; empty when they are all LF.
    endings: Vec<&'static str>,
    bom: bool,
}

impl Sources {
    pub(super) fn new(root: &Path) -> Self {
        Self { root: root.to_path_buf(), originals: BTreeMap::new() }
    }

    fn ensure_loaded(&mut self, file: &str) -> Result<(), FixError> {
        if !self.originals.contains_key(file) {
            let loaded = load_original(&self.root.join(file))?;
            self.originals.insert(file.to_owned(), loaded);
        }
        Ok(())
    }

    pub(super) fn original(&mut self, file: &str) -> Result<Option<(&str, &Lines)>, FixError> {
        self.ensure_loaded(file)?;
        Ok(self.originals.get(file).and_then(Option::as_ref).map(|orig| (orig.text.as_str(), &orig.lines)))
    }

    /// Writes the files of `draft` to disk, deleting those marked `FileOverride::Delete` and restoring each file's
    /// BOM and line endings. Writes nothing if any of the files changed on disk since it was first read.
    pub(super) fn write_to_disk(&mut self, draft: &Draft) -> Result<(), FixError> {
        for file in draft.texts.keys() {
            self.ensure_loaded(file)?;
            let path = self.root.join(file);
            let current = match fs::read(&path) {
                Ok(bytes) => Some(bytes),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
                Err(source) => return Err(FixError::Io { op: "read", path, source }),
            };
            let read = self.originals.get(file).and_then(Option::as_ref).map(|orig| orig.raw.as_slice());
            if current.as_deref() != read {
                return Err(FixError::Changed { path });
            }
        }
        for (file, wanted) in &draft.texts {
            let path = self.root.join(file);
            match wanted {
                FileOverride::Delete => {
                    if let Err(source) = fs::remove_file(&path)
                        && source.kind() != std::io::ErrorKind::NotFound
                    {
                        return Err(FixError::Io { op: "remove", path, source });
                    }
                }
                FileOverride::Replace(content) => {
                    let out = match self.originals.get(file).and_then(Option::as_ref) {
                        Some(orig) => orig.restore(content, |offset| draft.map_offset(file, offset)),
                        None => Cow::Borrowed(content.as_str()),
                    };
                    if let Err(source) = write_atomically(&path, out.as_bytes()) {
                        return Err(FixError::Io { op: "write", path, source });
                    }
                }
            }
        }
        Ok(())
    }
}

impl Original {
    /// `content`, an edit of `text`, as it goes to disk: with the BOM, and each `\n` that `map` carries over from
    /// `text` back in its original ending. A line break an edit brought in takes the ending of the one before it.
    fn restore<'a>(&self, content: &'a str, map: impl Fn(usize) -> Option<usize>) -> Cow<'a, str> {
        if !self.bom && self.endings.is_empty() {
            return Cow::Borrowed(content);
        }
        let mut out = String::with_capacity(content.len() + self.endings.len() + 3);
        if self.bom {
            out.push('\u{feff}');
        }
        let newlines = self.lines.starts.iter().skip(1).map(|start| start - 1);
        let kept: BTreeMap<usize, &str> =
            newlines.zip(self.endings.iter().copied()).filter_map(|(at, ending)| Some((map(at)?, ending))).collect();
        let mut last = self.endings.first().copied().unwrap_or("\n");
        let mut newline_at = 0;
        for (idx, line) in content.split('\n').enumerate() {
            if idx > 0 {
                last = kept.get(&newline_at).copied().unwrap_or(last);
                out.push_str(last);
                newline_at += 1;
            }
            out.push_str(line);
            newline_at += line.len();
        }
        Cow::Owned(out)
    }
}

fn load_original(path: &Path) -> Result<Option<Original>, FixError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(FixError::Io { op: "read", path: path.to_path_buf(), source }),
    };
    let decoded =
        String::from_utf8(bytes).map_err(|source| FixError::InvalidUtf8 { path: path.to_path_buf(), source })?;
    let bom = decoded.starts_with('\u{feff}');
    let unmarked = decoded.strip_prefix('\u{feff}').unwrap_or(&decoded);
    let endings = line_endings(unmarked);
    let text = normalize_newlines(unmarked).into_owned();
    let lines = Lines::new(&text);
    Ok(Some(Original { raw: decoded.into_bytes(), text, lines, endings, bom }))
}

/// The ending of each line break in `text`, in order; empty when they are all LF.
fn line_endings(text: &str) -> Vec<&'static str> {
    if !text.contains('\r') {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    text.match_indices(['\r', '\n'])
        .filter_map(|(idx, found)| match found {
            "\n" if idx.checked_sub(1).and_then(|before| bytes.get(before)) == Some(&b'\r') => None,
            "\n" => Some("\n"),
            _ if bytes.get(idx + 1) == Some(&b'\n') => Some("\r\n"),
            _ => Some("\r"),
        })
        .collect()
}

/// `text` with CRLF and lone CR line breaks turned into LF, which keeps TypeScript's line numbers.
pub(super) fn normalize_newlines(text: &str) -> Cow<'_, str> {
    if text.contains('\r') { Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n")) } else { Cow::Borrowed(text) }
}

/// Line starts of LF-normalized text, turning 1-based lines and UTF-16 columns into UTF-8 byte offsets.
pub(super) struct Lines {
    /// Starts of the `\n`-separated lines that whole-line edits work on.
    starts: Vec<usize>,
    /// Starts of ECMAScript lines, which U+2028 and U+2029 also end; TypeScript positions count these.
    ecma_starts: Vec<usize>,
    len: usize,
}

impl Lines {
    pub(super) fn new(text: &str) -> Self {
        let mut starts = vec![0];
        let mut ecma_starts = vec![0];
        for (idx, separator) in text.match_indices(['\n', '\u{2028}', '\u{2029}']) {
            let next = idx + separator.len();
            if separator == "\n" {
                starts.push(next);
            }
            ecma_starts.push(next);
        }
        Self { starts, ecma_starts, len: text.len() }
    }

    /// The byte offset of a 1-based ECMAScript line and UTF-16 column, or `None` past the line's end or inside
    /// a surrogate pair.
    pub(super) fn offset(&self, text: &str, line: u32, utf16_col: u32) -> Option<usize> {
        let line_idx = usize::try_from(line).ok()?.checked_sub(1)?;
        let line_start = *self.ecma_starts.get(line_idx)?;
        let line_end = self.ecma_starts.get(line_idx + 1).copied().unwrap_or(self.len);
        let slice = text.get(line_start..line_end)?;
        let slice = slice.strip_suffix(['\n', '\u{2028}', '\u{2029}']).unwrap_or(slice);
        let target_utf16 = usize::try_from(utf16_col).ok()?.checked_sub(1)?;
        let mut utf16 = 0;
        for (byte_idx, ch) in slice.char_indices() {
            if utf16 >= target_utf16 {
                return (utf16 == target_utf16).then_some(line_start + byte_idx);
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

    fn line_index(&self, offset: usize) -> usize {
        self.starts.partition_point(|&start| start <= offset).saturating_sub(1)
    }

    pub(super) fn line_start(&self, offset: usize) -> usize {
        self.starts.get(self.line_index(offset)).copied().unwrap_or(0)
    }

    pub(super) fn next_line_start(&self, offset: usize) -> usize {
        self.starts.get(self.line_index(offset) + 1).copied().unwrap_or(self.len)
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
    let mut mapped = offset;
    for span in spans {
        if offset < span.start {
            break;
        }
        if offset < span.end {
            return None;
        }
        let removed = span.end.checked_sub(span.start)?;
        mapped = mapped.checked_sub(removed)?.checked_add(span.length)?;
    }
    Some(mapped)
}

pub(super) struct Edited {
    pub(super) text: String,
    pub(super) spans: Vec<Vec<Span>>,
}

struct MergedEdit<'a> {
    start: usize,
    end: usize,
    text: &'a str,
    lines: bool,
}

/// Applies `edits` (all for one file) to `text`. Overlapping deletions merge; another edit overlapping an earlier
/// one is dropped. Blank lines left doubled or next to a brace by whole-line deletions go too.
pub(super) fn apply_edits(text: &str, mut edits: Vec<&TextEdit>) -> Edited {
    // The wider edit goes first at a shared start, so an edit nested in a deletion goes with the deleted text.
    edits.sort_by(|a, b| (a.start, Reverse(a.end), &a.text, a.lines).cmp(&(b.start, Reverse(b.end), &b.text, b.lines)));
    edits.dedup();
    let mut merged: Vec<MergedEdit<'_>> = Vec::with_capacity(edits.len());
    for edit in edits {
        match merged.last_mut() {
            None => merged.push(MergedEdit { start: edit.start, end: edit.end, text: &edit.text, lines: edit.lines }),
            Some(last) if edit.start >= last.end => {
                merged.push(MergedEdit { start: edit.start, end: edit.end, text: &edit.text, lines: edit.lines });
            }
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
        debug_assert!(edit.start <= edit.end && at <= edit.start);
        if let Some(prefix) = text.get(at..edit.start) {
            out.push_str(prefix);
        }
        spans.push(Span { start: edit.start, end: edit.end, length: edit.text.len() });
        out.push_str(edit.text);
        if edit.lines {
            seams.insert(out.len());
        }
        at = edit.end;
    }
    if let Some(tail) = text.get(at..) {
        out.push_str(tail);
    }

    let tidied = tidy_blank_lines(out, &seams);
    let mut all_spans = Vec::with_capacity(1 + tidied.spans.len());
    all_spans.push(spans);
    all_spans.extend(tidied.spans);
    Edited { text: tidied.text, spans: all_spans }
}

/// Removes blank lines left doubled, at the start/end of a file, or next to `{`/`}`/`(`/`)` at each `seam`.
fn tidy_blank_lines(text: String, seams: &BTreeSet<usize>) -> Edited {
    if seams.is_empty() {
        return Edited { text, spans: Vec::new() };
    }
    let lines = Lines::new(&text);
    let raw_lines: Vec<&str> = text.split('\n').collect();
    let count = if text.ends_with('\n') { raw_lines.len().saturating_sub(1) } else { raw_lines.len() };
    let seam_lines: BTreeSet<usize> = seams.iter().map(|&seam| lines.line_index(seam)).collect();
    let deleted = needless_blank_lines(raw_lines.get(..count).unwrap_or(&raw_lines), &seam_lines);
    if deleted.is_empty() {
        return Edited { text, spans: Vec::new() };
    }

    let mut out = String::with_capacity(text.len());
    let mut spans = Vec::with_capacity(deleted.len());
    for (i, line) in raw_lines.iter().enumerate() {
        let start = lines.starts.get(i).copied().unwrap_or(0);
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
    for &seam in seam_lines {
        let above = (0..seam.min(lines.len())).rev().find(|i| !deleted.contains(i));
        let below = (seam..lines.len()).find(|i| !deleted.contains(i));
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
    let raw_tail = text.get(end..line_end)?;
    let tail = raw_tail.strip_suffix('\n').unwrap_or(raw_tail);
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

/// The start of the line that opens the block comment ending the line at `[end_line_start, end_line_end)`, or
/// `None` unless the comment fills its lines alone.
fn find_block_comment_start(text: &str, lines: &Lines, end_line_start: usize, end_line_end: usize) -> Option<usize> {
    let line = text.get(end_line_start..end_line_end)?.trim();
    let body = line.strip_suffix("*/")?;
    if body.contains("*/") {
        return None;
    }
    if body.contains("/*") {
        return (line.starts_with("/*") && !is_kept_comment_line(line)).then_some(end_line_start);
    }
    let mut cur = end_line_start;
    while cur > 0 {
        let up = lines.line_start(cur - 1);
        let trimmed = text.get(up..cur)?.trim();
        if trimmed.contains("*/") {
            return None;
        }
        if trimmed.contains("/*") {
            return (trimmed.starts_with("/*") && !is_kept_comment_line(trimmed)).then_some(up);
        }
        cur = up;
    }
    None
}

fn starts_with_keyword_ci(text: &str, keyword: &str) -> bool {
    starts_with_ignore_ascii_case(text, keyword)
        && text
            .get(keyword.len()..)
            .is_some_and(|tail| tail.chars().next().is_none_or(|ch| !ch.is_alphanumeric() && ch != '_'))
}

fn is_kept_comment_line(trimmed: &str) -> bool {
    let rest = trimmed.trim_start_matches('/').trim_start_matches('*').trim_start();
    starts_with_keyword_ci(rest, "#region")
        || starts_with_keyword_ci(rest, "#endregion")
        || starts_with_keyword_ci(rest, "region")
        || starts_with_keyword_ci(rest, "endregion")
        || starts_with_ignore_ascii_case(rest, "<editor-fold")
        || starts_with_ignore_ascii_case(rest, "</editor-fold")
        || starts_with_ignore_ascii_case(rest, "tsuka-ignore-file")
        || starts_with_ignore_ascii_case(rest, "@ts-")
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
    if entry.sole_in_clause {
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
pub(super) fn has_no_code(mut text: &str) -> bool {
    loop {
        text = text.trim_start();
        if text.is_empty() {
            return true;
        }
        if let Some(rest) = text.strip_prefix("//") {
            text = rest.split_once('\n').map_or("", |(_, tail)| tail);
        } else if let Some(rest) = text.strip_prefix("/*") {
            text = rest.split_once("*/").map_or("", |(_, tail)| tail);
        } else {
            return false;
        }
    }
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
    fn lines_count_ecmascript_line_separators() {
        let text = "const s = \"a\u{2028}b\u{2029}\";\nlet x = 1;\n";
        let lines = Lines::new(text);
        assert_eq!(lines.offset(text, 4, 5), text.find("x ="));
        assert_eq!(lines.offset(text, 2, 2), text.find('\u{2029}'));
        assert_eq!(lines.line_start(text.find("x =").unwrap()), text.find("let").unwrap());
    }

    #[test]
    fn lines_reject_a_column_inside_a_surrogate_pair() {
        let text = "\"😀\";\n";
        let lines = Lines::new(text);
        assert_eq!(lines.offset(text, 1, 3), None);
        assert_eq!(lines.offset(text, 1, 4), Some("\"😀".len()));
    }

    #[test]
    fn apply_edits_drops_an_edit_nested_at_the_start_of_a_deletion() {
        let text = "aaaa bbbb\ncccc\n";
        let replace = TextEdit { file: "src/a.ts".into(), start: 0, end: 4, text: "X".into(), lines: false };
        let delete = TextEdit { file: "src/a.ts".into(), start: 0, end: 10, text: String::new(), lines: true };
        assert_eq!(apply_edits(text, vec![&replace, &delete]).text, "cccc\n");
    }

    #[test]
    fn delete_declaration_spares_code_before_a_block_comment() {
        for text in [
            "/* a */\nfoo(); /* b */\nconst x = 1;\n",
            "/* a */\nfoo(); /* b\n   c */\nconst x = 1;\n",
            "/* a */ foo(); /* b */\nconst x = 1;\n",
        ] {
            let lines = Lines::new(text);
            let line = u32::try_from(text.lines().count()).unwrap();
            let edit = delete_declaration("src/a.ts", text, &lines, &loc(line, 1, line, 13)).unwrap();
            assert!(apply_edits(text, vec![&edit]).text.contains("foo();"), "{text:?}");
        }
        let text = "foo();\n/**\n * doc\n */\nconst x = 1;\n";
        let lines = Lines::new(text);
        let edit = delete_declaration("src/a.ts", text, &lines, &loc(5, 1, 5, 13)).unwrap();
        assert_eq!(apply_edits(text, vec![&edit]).text, "foo();\n");
    }

    #[test]
    fn restore_keeps_each_line_ending_around_edits() {
        let unmarked = "a;\r\nb;\nc;\rd;\n";
        let text = normalize_newlines(unmarked).into_owned();
        let original =
            Original { raw: Vec::new(), lines: Lines::new(&text), endings: line_endings(unmarked), bom: true, text };
        let delete = TextEdit { file: "src/a.ts".into(), start: 3, end: 6, text: String::new(), lines: true };
        let replace = TextEdit { file: "src/a.ts".into(), start: 6, end: 8, text: "c1;\nc2;".into(), lines: false };
        let edited = apply_edits(&original.text, vec![&delete, &replace]);
        let map = |offset| edited.spans.iter().try_fold(offset, |at, layer| map_offset(at, layer));
        assert_eq!(original.restore(&edited.text, map), "\u{feff}a;\r\nc1;\r\nc2;\rd;\n");
    }

    #[test]
    fn write_to_disk_keeps_line_endings_and_refuses_a_file_changed_since_read() {
        let root = std::env::temp_dir().join(format!("tsuka-fix-sources-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join("a.ts");
        let texts = BTreeMap::from([("a.ts".to_owned(), FileOverride::Replace("b;\nc;\n".to_owned()))]);
        let wanted = Draft { texts, spans: BTreeMap::new() };

        fs::write(&path, "\u{feff}a;\r\nc;\r\n").unwrap();
        let mut sources = Sources::new(&root);
        assert_eq!(sources.original("a.ts").unwrap().map(|(text, _)| text), Some("a;\nc;\n"));
        sources.write_to_disk(&wanted).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "\u{feff}b;\r\nc;\r\n");

        let mut sources = Sources::new(&root);
        sources.original("a.ts").unwrap();
        fs::write(&path, "edited;\n").unwrap();
        let refused = sources.write_to_disk(&wanted);
        let contents = fs::read_to_string(&path);
        let _ = fs::remove_dir_all(&root);
        assert!(matches!(refused, Err(FixError::Changed { .. })), "{refused:?}");
        assert_eq!(contents.unwrap(), "edited;\n");
    }

    #[test]
    fn delete_declaration_takes_jsdoc_and_tidies_blank_lines() {
        let text = "export class A {\n  /** doc */\n  count = 0;\n\n  keep = 1;\n}\n";
        let lines = Lines::new(text);
        let edit = delete_declaration("src/a.ts", text, &lines, &loc(3, 3, 3, 13)).unwrap();
        let edited = apply_edits(text, vec![&edit]);
        assert_eq!(edited.text, "export class A {\n  keep = 1;\n}\n");
    }

    #[test]
    fn delete_code_handles_inline_trailing_comment() {
        let text = "const x = 1; // tsuka-ignore[pass-through]: old\n";
        let lines = Lines::new(text);
        let edit = delete_code("src/a.ts", text, &lines, &loc(1, 14, 1, 48)).unwrap();
        let edited = apply_edits(text, vec![&edit]);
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

    #[test]
    fn kept_comment_line_requires_exact_region_keyword() {
        assert!(is_kept_comment_line("// #region helpers"));
        assert!(is_kept_comment_line("// #ENDREGION"));
        assert!(is_kept_comment_line("// region: utils"));
        assert!(is_kept_comment_line("// endregion"));
        assert!(is_kept_comment_line("// @ts-expect-error"));
        assert!(is_kept_comment_line("// tsuka-ignore-file[pass-through]: ok"));
        assert!(!is_kept_comment_line("// Regional settings"));
        assert!(!is_kept_comment_line("// regions of interest"));
    }
}
