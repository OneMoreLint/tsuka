mod edits;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;

use tsuka_semantic::FileOverride;
use tsuka_semantic::facts::{ImplementsEntry, ImportBinding, Location, ProgramFacts, TypeError};

use crate::fix::edits::{
    Lines, Sources, Span, TextEdit, apply_edits, delete_code, delete_declaration, has_no_code, map_offset,
    normalize_newlines, remove_implements_entry, remove_import_binding,
};
use crate::{Error, Finding, Note, Options, Outcome, evaluate};

/// Why `tsuka fix` could not run.
#[non_exhaustive]
#[derive(Debug)]
pub enum FixError {
    DirtyTree(String),
    Io { op: &'static str, path: PathBuf, source: std::io::Error },
    InvalidUtf8 { path: PathBuf, source: std::string::FromUtf8Error },
    Changed { path: PathBuf },
    Analysis(Error),
}

impl fmt::Display for FixError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DirtyTree(message) => f.write_str(message),
            Self::Io { op, path, source } => write!(f, "failed to {op} `{}`: {source}", path.display()),
            Self::InvalidUtf8 { path, source } => write!(f, "`{}` is not valid UTF-8: {source}", path.display()),
            Self::Changed { path } => write!(
                f,
                "`{}` changed while tsuka was fixing it, so tsuka wrote nothing; run `tsuka fix` again",
                path.display()
            ),
            Self::Analysis(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for FixError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::DirtyTree(_) | Self::Changed { .. } => None,
            Self::Io { source, .. } => Some(source),
            Self::InvalidUtf8 { source, .. } => Some(source),
            Self::Analysis(error) => Some(error),
        }
    }
}

/// An atomic mechanical edit attached to a fixable finding or unused suppression.
#[derive(Clone, Debug)]
pub(crate) enum FixOp {
    Replace(Location, String),
    DeleteCode(Location),
    DeleteDeclaration(Location),
    RemoveImplements(ImplementsEntry),
    RemoveImport(ImportBinding),
}

/// Options specific to `tsuka fix`, next to the rule selection `Options` shared with `check`.
#[derive(Debug, Default)]
pub struct FixOptions {
    pub dry_run: bool,
    pub allow_dirty: bool,
    /// Fingerprints hidden by `--baseline`; their findings are neither fixed nor counted in `left`.
    pub baselined: BTreeSet<String>,
}

/// One finding or unused suppression that `tsuka fix` tried to edit.
#[derive(Debug)]
pub struct Applied {
    pub rule: Option<&'static str>,
    pub at: Location,
    pub label: String,
    pub files: BTreeSet<String>,
}

/// What `tsuka fix` did.
#[derive(Debug)]
pub struct Fixed {
    /// Findings and unused suppressions whose edits were kept.
    pub applied: Vec<Applied>,
    /// Findings whose edits introduced TypeScript errors and were backed out, with the first error.
    pub broken: Vec<(Applied, String)>,
    /// Findings whose code could not be matched or clashed with another edit on the same lines.
    pub unmatched: Vec<Applied>,
    /// Findings remaining after the fixes (or what would remain under `--dry-run`).
    pub left: Outcome,
    pub dry_run: bool,
}

/// Fixes run in this order so deletions take precedence over smaller edits inside the deleted lines.
const FIX_ORDER: &[&str] =
    &["unused-contract-member", "pass-through", "write-only-state", "overwide-contract", "invariant-argument"];

struct Change {
    info: Applied,
    edits: Vec<TextEdit>,
}

/// Runs the selected rules, applies mechanical edits for fixable findings and unused suppressions, checks that no
/// new TypeScript errors are introduced (bisecting out changes that break type checking), writes the kept changes
/// unless `dry_run` is set, and re-analyzes what remains.
pub fn fix(root: &Path, options: &Options, fixing: &FixOptions) -> Result<Fixed, FixError> {
    if !fixing.allow_dirty {
        require_clean_tree(root).map_err(FixError::DirtyTree)?;
    }

    let sem_options = tsuka_semantic::Options { checkers: options.checkers };
    let (facts, baseline_errors) =
        tsuka_semantic::analyze_with_diagnostics(root, &sem_options).map_err(FixError::Analysis)?;
    let mut before = evaluate(&facts, options);
    before.hide_baselined(&fixing.baselined);

    let mut sources = Sources::new(root);
    let plan = plan(&mut sources, &before.findings, &before.notes)?;
    if plan.changes.is_empty() {
        return Ok(Fixed {
            applied: Vec::new(),
            broken: Vec::new(),
            unmatched: plan.unmatched,
            left: before,
            dry_run: fixing.dry_run,
        });
    }
    if !fixing.allow_dirty {
        let files: BTreeSet<&str> =
            plan.changes.iter().flat_map(|change| change.info.files.iter().map(String::as_str)).collect();
        require_tracked(root, &files).map_err(FixError::DirtyTree)?;
    }

    let existing = locate_errors(&mut sources, &baseline_errors)?;
    let mut fixer =
        Fixer { root, sem_options: &sem_options, sources: &mut sources, existing, broken: Vec::new(), verified: None };
    let all_indices: Vec<usize> = (0..plan.changes.len()).collect();
    let kept_indices = fixer.keep(&plan.changes, &all_indices, &[])?;
    let broken_indices = fixer.broken;
    let verified = fixer.verified;

    let left = if kept_indices.is_empty() {
        before
    } else {
        let after_facts = if let Some(verified) = verified {
            if !fixing.dry_run {
                sources.write_to_disk(&verified.texts)?;
            }
            verified.facts
        } else {
            let draft = build_draft(&mut sources, &plan.changes, &kept_indices)?;
            let overlay = if fixing.dry_run {
                draft.texts
            } else {
                sources.write_to_disk(&draft.texts)?;
                BTreeMap::new()
            };
            tsuka_semantic::analyze_overlay(root, &sem_options, &overlay).map_err(FixError::Analysis)?
        };
        let mut after = evaluate(&after_facts, options);
        after.hide_baselined(&fixing.baselined);
        after
    };

    let mut changes: Vec<Option<Change>> = plan.changes.into_iter().map(Some).collect();
    let mut take = |idx: usize| changes.get_mut(idx).and_then(Option::take).map(|change| change.info);
    let applied = kept_indices.into_iter().filter_map(&mut take).collect();
    let mut broken: Vec<(Applied, String)> =
        broken_indices.into_iter().filter_map(|(idx, reason)| take(idx).map(|info| (info, reason))).collect();
    broken.sort_by(|a, b| a.0.at.cmp(&b.0.at).then_with(|| a.0.label.cmp(&b.0.label)));

    Ok(Fixed { applied, broken, unmatched: plan.unmatched, left, dry_run: fixing.dry_run })
}

struct Plan {
    changes: Vec<Change>,
    unmatched: Vec<Applied>,
}

fn plan(sources: &mut Sources, findings: &[Finding], notes: &[Note]) -> Result<Plan, FixError> {
    let mut ordered: Vec<&Finding> = findings.iter().filter(|finding| finding.fixable()).collect();
    ordered.sort_by(|a, b| {
        let rank = |rule: &str| FIX_ORDER.iter().position(|&name| name == rule).unwrap_or(FIX_ORDER.len());
        rank(a.rule.name)
            .cmp(&rank(b.rule.name))
            .then_with(|| (&a.at, a.rule.name, &a.key).cmp(&(&b.at, b.rule.name, &b.key)))
    });

    let mut proposed: Vec<(Applied, Option<Vec<TextEdit>>)> = Vec::new();
    for finding in ordered {
        let label = format!("{}: {} `{}`", finding.at, finding.rule.name, finding.key);
        let edits = plan_ops(sources, &finding.autofix)?;
        let info = Applied { rule: Some(finding.rule.name), at: finding.at.clone(), label, files: BTreeSet::new() };
        proposed.push((info, edits));
    }

    for note in notes {
        if !note.removable_directive {
            continue;
        }
        let label = format!("{}: unused suppression", note.at);
        let edits = plan_ops(sources, &[FixOp::DeleteCode(note.at.clone())])?;
        let info = Applied { rule: None, at: note.at.clone(), label, files: BTreeSet::new() };
        proposed.push((info, edits));
    }

    Ok(choose(proposed))
}

/// Of the `proposed` changes, in priority order, keeps those that do not clash with an earlier change.
/// Edits completely inside an earlier deletion are dropped (they go with the deleted lines); a change whose
/// edits all sit inside an earlier deletion is dropped silently.
fn choose(proposed: Vec<(Applied, Option<Vec<TextEdit>>)>) -> Plan {
    let mut changes: Vec<Change> = Vec::new();
    let mut unmatched = Vec::new();
    for (mut info, edits) in proposed {
        let Some(edits) = edits.filter(|list| !list.is_empty()) else {
            unmatched.push(info);
            continue;
        };
        let remaining: Vec<TextEdit> = edits
            .into_iter()
            .filter(|edit| {
                !changes.iter().flat_map(|change| &change.edits).any(|other| {
                    other.text.is_empty()
                        && other.file == edit.file
                        && other.start <= edit.start
                        && edit.end <= other.end
                })
            })
            .collect();
        if remaining.is_empty() {
            continue;
        }
        info.files = remaining.iter().map(|edit| edit.file.clone()).collect();
        let has_clash = remaining.iter().any(|edit| {
            changes.iter().flat_map(|change| &change.edits).any(|other| other != edit && other.overlaps(edit))
        });
        if has_clash {
            unmatched.push(info);
            continue;
        }
        changes.push(Change { info, edits: remaining });
    }
    Plan { changes, unmatched }
}

fn plan_ops(sources: &mut Sources, ops: &[FixOp]) -> Result<Option<Vec<TextEdit>>, FixError> {
    let mut edits = Vec::with_capacity(ops.len());
    for op in ops {
        let edit = match op {
            FixOp::Replace(loc, replacement) => sources.original(&loc.file)?.and_then(|(text, lines)| {
                let (start, end) = lines.span(text, loc)?;
                let text = normalize_newlines(replacement).into_owned();
                Some(TextEdit { file: loc.file.clone(), start, end, text, lines: false })
            }),
            FixOp::DeleteCode(loc) => {
                sources.original(&loc.file)?.and_then(|(text, lines)| delete_code(&loc.file, text, lines, loc))
            }
            FixOp::DeleteDeclaration(loc) => {
                sources.original(&loc.file)?.and_then(|(text, lines)| delete_declaration(&loc.file, text, lines, loc))
            }
            FixOp::RemoveImplements(entry) => sources
                .original(&entry.clause.file)?
                .and_then(|(text, lines)| remove_implements_entry(&entry.clause.file, text, lines, entry)),
            FixOp::RemoveImport(binding) => sources
                .original(&binding.statement.file)?
                .and_then(|(text, lines)| remove_import_binding(&binding.statement.file, text, lines, binding)),
        };
        let Some(edit) = edit else {
            return Ok(None);
        };
        edits.push(edit);
    }
    Ok(Some(edits))
}

struct LocatedError {
    file: String,
    code: i32,
    offset: usize,
}

fn locate_errors(sources: &mut Sources, errors: &[TypeError]) -> Result<Vec<LocatedError>, FixError> {
    let mut located = Vec::with_capacity(errors.len());
    for err in errors {
        if let Some((text, lines)) = sources.original(&err.at.file)?
            && let Some(offset) = lines.offset(text, err.at.line, err.at.column)
        {
            located.push(LocatedError { file: err.at.file.clone(), code: err.code, offset });
        }
    }
    Ok(located)
}

/// The edited files for a candidate set of changes, plus offset maps from original texts.
struct Draft {
    texts: BTreeMap<String, FileOverride>,
    spans: BTreeMap<String, Vec<Vec<Span>>>,
}

impl Draft {
    fn map_offset(&self, file: &str, offset: usize) -> Option<usize> {
        let mut at = offset;
        if let Some(layers) = self.spans.get(file) {
            for layer in layers {
                at = map_offset(at, layer)?;
            }
        }
        Some(at)
    }
}

fn build_draft(sources: &mut Sources, changes: &[Change], chosen: &[usize]) -> Result<Draft, FixError> {
    let mut by_file: BTreeMap<&str, Vec<&TextEdit>> = BTreeMap::new();
    for &idx in chosen {
        if let Some(change) = changes.get(idx) {
            for edit in &change.edits {
                by_file.entry(edit.file.as_str()).or_default().push(edit);
            }
        }
    }
    let mut texts = BTreeMap::new();
    let mut spans = BTreeMap::new();
    for (file, file_edits) in by_file {
        let Some((original, _)) = sources.original(file)? else {
            continue;
        };
        let edited = apply_edits(original, file_edits);
        let emptied = has_no_code(&edited.text) && !has_no_code(original);
        spans.insert(file.to_owned(), edited.spans);
        texts.insert(file.to_owned(), if emptied { FileOverride::Delete } else { FileOverride::Replace(edited.text) });
    }
    Ok(Draft { texts, spans })
}

struct Verified {
    texts: BTreeMap<String, FileOverride>,
    facts: ProgramFacts,
}

struct Fixer<'a> {
    root: &'a Path,
    sem_options: &'a tsuka_semantic::Options,
    sources: &'a mut Sources,
    existing: Vec<LocatedError>,
    broken: Vec<(usize, String)>,
    verified: Option<Verified>,
}

impl Fixer<'_> {
    /// Returns the subset of `candidates` that introduces no new TypeScript errors on top of `accepted`.
    fn keep(&mut self, changes: &[Change], candidates: &[usize], accepted: &[usize]) -> Result<Vec<usize>, FixError> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let mut combined = Vec::with_capacity(accepted.len() + candidates.len());
        combined.extend_from_slice(accepted);
        combined.extend_from_slice(candidates);
        let want_facts = accepted.is_empty() && candidates.len() == changes.len();
        match self.verify(changes, &combined, want_facts)? {
            None => Ok(candidates.to_vec()),
            Some(reason) => {
                if let [only] = candidates {
                    self.broken.push((*only, reason));
                    return Ok(Vec::new());
                }
                let Some((left_slice, right_slice)) = candidates.split_at_checked(candidates.len() / 2) else {
                    return Ok(Vec::new());
                };
                let left = self.keep(changes, left_slice, accepted)?;
                let mut next_accepted = Vec::with_capacity(accepted.len() + left.len());
                next_accepted.extend_from_slice(accepted);
                next_accepted.extend_from_slice(&left);
                let right = self.keep(changes, right_slice, &next_accepted)?;
                let mut kept = left;
                kept.extend(right);
                Ok(kept)
            }
        }
    }

    /// `None` when the candidate set introduces no new TypeScript errors, or `Some(reason)` with the first error.
    fn verify(&mut self, changes: &[Change], chosen: &[usize], want_facts: bool) -> Result<Option<String>, FixError> {
        let draft = build_draft(self.sources, changes, chosen)?;
        let (facts, errors) = if want_facts {
            match tsuka_semantic::analyze_overlay_with_diagnostics(self.root, self.sem_options, &draft.texts) {
                Ok((facts, errors)) => (Some(facts), errors),
                Err(error) => return Ok(Some(error.to_string())),
            }
        } else {
            match tsuka_semantic::diagnose(self.root, self.sem_options, &draft.texts) {
                Ok(errors) => (None, errors),
                Err(error) => return Ok(Some(error.to_string())),
            }
        };
        if let Some(fresh) = self.first_fresh_error(&errors, &draft)? {
            return Ok(Some(format!("{}: TS{}: {}", fresh.at, fresh.code, fresh.message)));
        }
        if let Some(facts) = facts {
            self.verified = Some(Verified { texts: draft.texts, facts });
        }
        Ok(None)
    }

    fn first_fresh_error<'a>(
        &mut self,
        errors: &'a [TypeError],
        draft: &Draft,
    ) -> Result<Option<&'a TypeError>, FixError> {
        let mut expected: BTreeMap<(&str, i32, usize), usize> = BTreeMap::new();
        for err in &self.existing {
            if let Some(at) = draft.map_offset(&err.file, err.offset) {
                *expected.entry((err.file.as_str(), err.code, at)).or_default() += 1;
            }
        }
        let mut draft_lines: BTreeMap<&str, Lines> = BTreeMap::new();
        for err in errors {
            let offset = match draft.texts.get(&err.at.file) {
                Some(FileOverride::Replace(edited)) => {
                    let lines = draft_lines.entry(err.at.file.as_str()).or_insert_with(|| Lines::new(edited));
                    lines.offset(edited, err.at.line, err.at.column)
                }
                Some(FileOverride::Delete) => None,
                None => self
                    .sources
                    .original(&err.at.file)?
                    .and_then(|(text, lines)| lines.offset(text, err.at.line, err.at.column)),
            };
            let Some(offset) = offset else {
                return Ok(Some(err));
            };
            if let Some(count) = expected.get_mut(&(err.at.file.as_str(), err.code, offset))
                && *count > 0
            {
                *count -= 1;
                continue;
            }
            return Ok(Some(err));
        }
        Ok(None)
    }
}

/// Refuses a work tree with uncommitted tracked changes, or a directory git does not track, unless `--allow-dirty`.
fn require_clean_tree(root: &Path) -> Result<(), String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain", "--untracked-files=no", "--", "."])
        .output()
        .map_err(|err| format!("cannot run git: {err}; pass --allow-dirty to fix anyway"))?;
    if !output.status.success() {
        return Err(format!(
            "git does not track {}, so the fixes could not be undone; pass --allow-dirty to fix anyway",
            root.display()
        ));
    }
    let changed = String::from_utf8_lossy(&output.stdout);
    if !changed.trim().is_empty() {
        return Err(format!(
            "the work tree has uncommitted changes; commit or stash them so the fixes can be reviewed apart, or pass \
             --allow-dirty:\n{}",
            changed.trim_end()
        ));
    }
    let tracked = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--", "."])
        .output()
        .map_err(|err| format!("cannot run git: {err}; pass --allow-dirty to fix anyway"))?;
    if !tracked.status.success() || tracked.stdout.is_empty() {
        return Err(format!(
            "git does not track {}, so the fixes could not be undone; pass --allow-dirty to fix anyway",
            root.display()
        ));
    }
    Ok(())
}

/// Refuses to edit `files` unless git tracks them all, since otherwise the fixes could not be undone.
fn require_tracked(root: &Path, files: &BTreeSet<&str>) -> Result<(), String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["--literal-pathspecs", "ls-files", "--error-unmatch", "--"])
        .args(files)
        .output()
        .map_err(|err| format!("cannot run git: {err}; pass --allow-dirty to fix anyway"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "the fixes edit files that git does not track, so they could not be undone; add them to git or pass \
         --allow-dirty:\n{}",
        String::from_utf8_lossy(&output.stderr).trim_end()
    ))
}

/// The human-readable summary `tsuka fix` prints.
pub fn render(fixed: &Fixed) -> String {
    let mut out = String::new();
    let (fix_verb, remove_verb) = if fixed.dry_run { ("would fix", "would remove") } else { ("fixed", "removed") };
    let applied_findings: Vec<&Applied> = fixed.applied.iter().filter(|item| item.rule.is_some()).collect();
    let suppressions = fixed.applied.len() - applied_findings.len();
    let files: BTreeSet<&str> =
        applied_findings.iter().flat_map(|item| item.files.iter().map(String::as_str)).collect();
    let _ = write!(out, "tsuka: {fix_verb} {}", counted(applied_findings.len(), "finding"));
    if !files.is_empty() {
        let _ = write!(out, " in {}", counted(files.len(), "file"));
    }
    out.push('\n');
    for (rule, count) in by_rule(applied_findings.iter().filter_map(|item| item.rule)) {
        let _ = writeln!(out, "  {count:>5}  {rule}");
    }
    if suppressions > 0 {
        let _ = writeln!(out, "tsuka: {remove_verb} {}", counted(suppressions, "unused suppression"));
    }
    if !fixed.broken.is_empty() {
        let _ = writeln!(out, "tsuka: left {}: the fix breaks type checking", left_phrase(fixed.broken.len()));
        for (item, reason) in &fixed.broken {
            let _ = writeln!(out, "  {}\n      {reason}", item.label);
        }
    }
    if !fixed.unmatched.is_empty() {
        let _ = writeln!(
            out,
            "tsuka: left {}: the code is not in a shape tsuka can edit, or another fix changes the same lines",
            left_phrase(fixed.unmatched.len())
        );
        for item in &fixed.unmatched {
            let _ = writeln!(out, "  {}", item.label);
        }
    }
    if fixed.left.findings.is_empty() {
        let _ = writeln!(out, "tsuka: no findings left");
    } else {
        let _ = writeln!(
            out,
            "tsuka: {} left that tsuka could not fix by itself; `tsuka check` lists them",
            counted(fixed.left.findings.len(), "finding")
        );
        for (rule, count) in by_rule(fixed.left.findings.iter().map(|finding| finding.rule.name)) {
            let _ = writeln!(out, "  {count:>5}  {rule}");
        }
    }
    out
}

fn left_phrase(count: usize) -> String {
    if count == 1 { "1 fixable finding as it was".to_owned() } else { format!("{count} fixable findings as they were") }
}

fn by_rule<'a>(rules: impl Iterator<Item = &'a str>) -> Vec<(&'a str, usize)> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for rule in rules {
        *counts.entry(rule).or_default() += 1;
    }
    let mut rows: Vec<(&str, usize)> = counts.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    rows
}

fn counted(count: usize, noun: &str) -> String {
    if count == 1 { format!("1 {noun}") } else { format!("{count} {noun}s") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fix_order_names_only_known_rules() {
        for &name in FIX_ORDER {
            assert!(crate::rule(name).is_some(), "unknown rule in FIX_ORDER: {name}");
        }
    }
}
