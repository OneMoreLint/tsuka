mod edits;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::path::Path;
use std::process::Command;

use tsuka_semantic::facts::{ImplementsEntry, ImportBinding, Location, NullCleanup, NullCleanupKind, TypeError};

use crate::fix::edits::{
    Lines, Sources, Span, TextEdit, apply_edits, delete_code, delete_declaration, has_no_code, map_offset,
    remove_implements_entry, remove_import_binding,
};
use crate::{Error, Finding, Note, Options, Outcome, evaluate};

/// Why `tsuka fix` could not run.
#[derive(Debug)]
pub enum FixError {
    DirtyTree(String),
    Io(String),
    Analysis(Error),
}

impl fmt::Display for FixError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DirtyTree(message) | Self::Io(message) => f.write_str(message),
            Self::Analysis(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for FixError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Analysis(error) => Some(error),
            Self::DirtyTree(_) | Self::Io(_) => None,
        }
    }
}

/// Structured mechanical edit carried by a fixable finding.
#[derive(Clone, Debug)]
pub(crate) enum Autofix {
    /// Narrow an overwide parameter (`?` removal, non-nullish type text, and dead null cleanups) or an overwide
    /// return type annotation.
    Overwide { question: Option<Location>, type_replace: Option<(Location, String)>, cleanups: Vec<NullCleanup> },
    /// Delete a write-only field or variable declaration and every pure write statement to it.
    DeleteDeclarationAndStatements { declaration: Location, statements: Vec<Location> },
    /// Remove an unused member from an interface, and optionally from its implementing classes.
    DeleteMembers { members: Vec<Location> },
    /// Remove an unused interface, its `implements` clause entries, and its named imports.
    DeleteInterface { declaration: Location, implements: Vec<ImplementsEntry>, imports: Vec<ImportBinding> },
    /// Delete a redundant parameter default (` = "ms"`).
    DeleteSpan(Location),
    /// Replace a public pass-through wrapper declaration with a direct re-export and rename same-file references.
    ReexportWrapper { declaration: Location, replacement: String, same_file_refs: Vec<(Location, String)> },
    /// Delete internal same-file pass-through wrapper declarations and replace their direct references.
    InlineSameFileWrapper { declarations: Vec<Location>, refs: Vec<(Location, String)> },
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
    let empty = BTreeMap::new();
    let (facts, baseline_errors) =
        tsuka_semantic::analyze_with_diagnostics(root, &sem_options, &empty).map_err(FixError::Analysis)?;
    let mut before = evaluate(&facts, options);
    hide_baselined(&mut before, &fixing.baselined);

    let mut sources = Sources::new(root);
    let plan = plan(&mut sources, &before.findings, &before.notes).map_err(FixError::Io)?;
    if plan.changes.is_empty() {
        return Ok(Fixed {
            applied: Vec::new(),
            broken: Vec::new(),
            unmatched: plan.unmatched,
            left: before,
            dry_run: fixing.dry_run,
        });
    }

    let existing = locate_errors(&mut sources, &baseline_errors).map_err(FixError::Io)?;
    let mut fixer =
        Fixer { root, sem_options: &sem_options, sources: &mut sources, existing, broken: Vec::new(), last_good: None };
    let all_indices: Vec<usize> = (0..plan.changes.len()).collect();
    let kept_indices = fixer.keep(&plan.changes, &all_indices, &[]).map_err(FixError::Io)?;
    let broken_indices = fixer.broken;
    let cached_good = fixer.last_good;

    let final_draft = if kept_indices.is_empty() {
        None
    } else if let Some((cached, draft)) = cached_good
        && cached == kept_indices
    {
        Some(draft)
    } else {
        Some(build_draft(&mut sources, &plan.changes, &kept_indices).map_err(FixError::Io)?)
    };

    let left = match final_draft {
        None => before,
        Some(draft) => {
            if !fixing.dry_run {
                sources.write_to_disk(&draft.texts).map_err(FixError::Io)?;
            }
            let overlay = if fixing.dry_run { draft.texts } else { BTreeMap::new() };
            let (after_facts, _) =
                tsuka_semantic::analyze_with_diagnostics(root, &sem_options, &overlay).map_err(FixError::Analysis)?;
            let mut after = evaluate(&after_facts, options);
            hide_baselined(&mut after, &fixing.baselined);
            after
        }
    };

    let mut changes: Vec<Option<Change>> = plan.changes.into_iter().map(Some).collect();
    let mut take = |idx: usize| changes.get_mut(idx).and_then(Option::take).map(|change| change.info);
    let applied = kept_indices.into_iter().filter_map(&mut take).collect();
    let mut broken: Vec<(Applied, String)> =
        broken_indices.into_iter().filter_map(|(idx, reason)| take(idx).map(|info| (info, reason))).collect();
    broken.sort_by(|a, b| a.0.at.cmp(&b.0.at).then_with(|| a.0.label.cmp(&b.0.label)));

    Ok(Fixed { applied, broken, unmatched: plan.unmatched, left, dry_run: fixing.dry_run })
}

fn hide_baselined(outcome: &mut Outcome, baselined: &BTreeSet<String>) {
    if baselined.is_empty() {
        return;
    }
    let before = outcome.findings.len();
    outcome.findings.retain(|finding| !baselined.contains(&finding.fingerprint()));
    outcome.baselined = before - outcome.findings.len();
}

struct Plan {
    changes: Vec<Change>,
    unmatched: Vec<Applied>,
}

fn plan(sources: &mut Sources, findings: &[Finding], notes: &[Note]) -> Result<Plan, String> {
    let mut ordered: Vec<&Finding> = findings.iter().filter(|finding| finding.autofix.is_some()).collect();
    ordered.sort_by(|a, b| {
        let rank = |rule: &str| FIX_ORDER.iter().position(|&name| name == rule).unwrap_or(FIX_ORDER.len());
        rank(a.rule).cmp(&rank(b.rule)).then_with(|| (&a.at, a.rule, &a.key).cmp(&(&b.at, b.rule, &b.key)))
    });

    let mut proposed: Vec<(Applied, Option<Vec<TextEdit>>)> = Vec::new();
    for finding in ordered {
        let label = format!(
            "{}:{}:{}: {} `{}`",
            finding.at.file, finding.at.line, finding.at.column, finding.rule, finding.key
        );
        let edits = match &finding.autofix {
            Some(autofix) => plan_autofix(sources, autofix)?,
            None => None,
        };
        let files = edits.as_ref().map(|list| list.iter().map(|edit| edit.file.clone()).collect()).unwrap_or_default();
        let info = Applied { rule: Some(finding.rule), at: finding.at.clone(), label, files };
        proposed.push((info, edits));
    }

    for note in notes {
        let Some(directive) = &note.unused_directive else {
            continue;
        };
        let label = format!("{}:{}:{}: unused suppression", note.at.file, note.at.line, note.at.column);
        let edits = plan_delete_code(sources, directive)?;
        let files = edits.as_ref().map(|list| list.iter().map(|edit| edit.file.clone()).collect()).unwrap_or_default();
        let info = Applied { rule: None, at: note.at.clone(), label, files };
        proposed.push((info, edits));
    }

    Ok(choose(proposed))
}

/// Of the `proposed` changes, in priority order, keeps those that do not clash with an earlier change.
/// Edits completely inside an earlier deletion are dropped (they go with the deleted lines); a change whose
/// edits all sit inside an earlier deletion is dropped silently.
fn choose(proposed: Vec<(Applied, Option<Vec<TextEdit>>)>) -> Plan {
    let mut taken: Vec<TextEdit> = Vec::new();
    let mut changes = Vec::new();
    let mut unmatched = Vec::new();
    for (info, edits) in proposed {
        let Some(edits) = edits.filter(|list| !list.is_empty()) else {
            unmatched.push(info);
            continue;
        };
        let remaining: Vec<TextEdit> = edits
            .into_iter()
            .filter(|edit| {
                !taken.iter().any(|other| {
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
        let has_clash = remaining.iter().any(|edit| taken.iter().any(|other| other != edit && other.overlaps(edit)));
        if has_clash {
            unmatched.push(info);
            continue;
        }
        taken.extend(remaining.iter().cloned());
        changes.push(Change { info, edits: remaining });
    }
    Plan { changes, unmatched }
}

fn plan_autofix(sources: &mut Sources, autofix: &Autofix) -> Result<Option<Vec<TextEdit>>, String> {
    match autofix {
        Autofix::Overwide { question, type_replace, cleanups } => {
            let mut edits = Vec::new();
            if let Some(q) = question {
                let Some(edit) = span_replace(sources, q, "")? else {
                    return Ok(None);
                };
                edits.push(edit);
            }
            if let Some((loc, replacement)) = type_replace {
                let Some(edit) = span_replace(sources, loc, replacement)? else {
                    return Ok(None);
                };
                edits.push(edit);
            }
            for cleanup in cleanups {
                if let Some(edit) = plan_null_cleanup(sources, cleanup)? {
                    edits.push(edit);
                }
            }
            Ok(Some(edits))
        }
        Autofix::DeleteDeclarationAndStatements { declaration, statements } => {
            let mut edits = Vec::new();
            let Some(decl_edit) = plan_delete_declaration(sources, declaration)? else {
                return Ok(None);
            };
            edits.push(decl_edit);
            for stmt in statements {
                let Some(edit) = plan_delete_code_single(sources, stmt)? else {
                    return Ok(None);
                };
                edits.push(edit);
            }
            Ok(Some(edits))
        }
        Autofix::DeleteMembers { members } => {
            let mut edits = Vec::new();
            for member in members {
                let Some(edit) = plan_delete_declaration(sources, member)? else {
                    return Ok(None);
                };
                edits.push(edit);
            }
            Ok(Some(edits))
        }
        Autofix::DeleteInterface { declaration, implements, imports } => {
            let mut edits = Vec::new();
            let Some(decl_edit) = plan_delete_declaration(sources, declaration)? else {
                return Ok(None);
            };
            edits.push(decl_edit);
            for entry in implements {
                let Some(text) = sources.original(&entry.clause.file)? else {
                    return Ok(None);
                };
                let lines = Lines::new(text);
                let Some(edit) = remove_implements_entry(&entry.clause.file, text, &lines, entry) else {
                    return Ok(None);
                };
                edits.push(edit);
            }
            for binding in imports {
                let Some(text) = sources.original(&binding.statement.file)? else {
                    return Ok(None);
                };
                let lines = Lines::new(text);
                let Some(edit) = remove_import_binding(&binding.statement.file, text, &lines, binding) else {
                    return Ok(None);
                };
                edits.push(edit);
            }
            Ok(Some(edits))
        }
        Autofix::DeleteSpan(loc) => Ok(span_replace(sources, loc, "")?.map(|edit| vec![edit])),
        Autofix::ReexportWrapper { declaration, replacement, same_file_refs } => {
            let mut edits = Vec::new();
            let Some(edit) = span_replace(sources, declaration, replacement)? else {
                return Ok(None);
            };
            edits.push(edit);
            for (loc, target) in same_file_refs {
                let Some(ref_edit) = span_replace(sources, loc, target)? else {
                    return Ok(None);
                };
                edits.push(ref_edit);
            }
            Ok(Some(edits))
        }
        Autofix::InlineSameFileWrapper { declarations, refs } => {
            let mut edits = Vec::new();
            for decl in declarations {
                let Some(edit) = plan_delete_declaration(sources, decl)? else {
                    return Ok(None);
                };
                edits.push(edit);
            }
            for (loc, target) in refs {
                let Some(ref_edit) = span_replace(sources, loc, target)? else {
                    return Ok(None);
                };
                edits.push(ref_edit);
            }
            Ok(Some(edits))
        }
    }
}

fn plan_null_cleanup(sources: &mut Sources, cleanup: &NullCleanup) -> Result<Option<TextEdit>, String> {
    match cleanup.kind {
        NullCleanupKind::OptionalDot => span_replace(sources, &cleanup.at, "."),
        NullCleanupKind::DeleteOptional
        | NullCleanupKind::DeleteNonNull
        | NullCleanupKind::DeleteNullishCoalesceTail => span_replace(sources, &cleanup.at, ""),
        NullCleanupKind::DeleteNullGuard => plan_delete_code_single(sources, &cleanup.at),
    }
}

fn span_replace(sources: &mut Sources, loc: &Location, replacement: &str) -> Result<Option<TextEdit>, String> {
    let Some(text) = sources.original(&loc.file)? else {
        return Ok(None);
    };
    let lines = Lines::new(text);
    let Some((start, end)) = lines.span(text, loc) else {
        return Ok(None);
    };
    Ok(Some(TextEdit { file: loc.file.clone(), start, end, text: replacement.to_owned(), lines: false }))
}

fn plan_delete_code(sources: &mut Sources, loc: &Location) -> Result<Option<Vec<TextEdit>>, String> {
    Ok(plan_delete_code_single(sources, loc)?.map(|edit| vec![edit]))
}

fn plan_delete_code_single(sources: &mut Sources, loc: &Location) -> Result<Option<TextEdit>, String> {
    let Some(text) = sources.original(&loc.file)? else {
        return Ok(None);
    };
    let lines = Lines::new(text);
    Ok(delete_code(&loc.file, text, &lines, loc))
}

fn plan_delete_declaration(sources: &mut Sources, loc: &Location) -> Result<Option<TextEdit>, String> {
    let Some(text) = sources.original(&loc.file)? else {
        return Ok(None);
    };
    let lines = Lines::new(text);
    Ok(delete_declaration(&loc.file, text, &lines, loc))
}

struct LocatedError {
    file: String,
    code: i32,
    offset: usize,
}

fn locate_errors(sources: &mut Sources, errors: &[TypeError]) -> Result<Vec<LocatedError>, String> {
    let mut located = Vec::with_capacity(errors.len());
    for err in errors {
        if let Some(text) = sources.original(&err.at.file)? {
            let lines = Lines::new(text);
            if let Some(offset) = lines.offset(text, err.at.line, err.at.column) {
                located.push(LocatedError { file: err.at.file.clone(), code: err.code, offset });
            }
        }
    }
    Ok(located)
}

/// The edited files for a candidate set of changes, plus offset maps from original texts.
struct Draft {
    texts: BTreeMap<String, Option<String>>,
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

fn build_draft(sources: &mut Sources, changes: &[Change], chosen: &[usize]) -> Result<Draft, String> {
    let mut by_file: BTreeMap<&str, Vec<TextEdit>> = BTreeMap::new();
    for &idx in chosen {
        if let Some(change) = changes.get(idx) {
            for edit in &change.edits {
                by_file.entry(edit.file.as_str()).or_default().push(edit.clone());
            }
        }
    }
    let mut texts = BTreeMap::new();
    let mut spans = BTreeMap::new();
    for (file, file_edits) in by_file {
        let Some(original) = sources.original(file)? else {
            continue;
        };
        let edited = apply_edits(original, file_edits);
        let emptied = has_no_code(&edited.text) && !has_no_code(original);
        spans.insert(file.to_owned(), edited.spans);
        texts.insert(file.to_owned(), if emptied { None } else { Some(edited.text) });
    }
    Ok(Draft { texts, spans })
}

struct Fixer<'a> {
    root: &'a Path,
    sem_options: &'a tsuka_semantic::Options,
    sources: &'a mut Sources,
    existing: Vec<LocatedError>,
    broken: Vec<(usize, String)>,
    last_good: Option<(Vec<usize>, Draft)>,
}

enum Verdict {
    Good(Draft),
    Bad(String),
}

impl Fixer<'_> {
    /// Returns the subset of `candidates` that introduces no new TypeScript errors on top of `accepted`.
    fn keep(&mut self, changes: &[Change], candidates: &[usize], accepted: &[usize]) -> Result<Vec<usize>, String> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let mut combined = Vec::with_capacity(accepted.len() + candidates.len());
        combined.extend_from_slice(accepted);
        combined.extend_from_slice(candidates);
        match self.verify(changes, &combined)? {
            Verdict::Good(draft) => {
                self.last_good = Some((combined, draft));
                Ok(candidates.to_vec())
            }
            Verdict::Bad(reason) => {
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

    fn verify(&mut self, changes: &[Change], chosen: &[usize]) -> Result<Verdict, String> {
        let draft = build_draft(self.sources, changes, chosen)?;
        let errors = match tsuka_semantic::diagnose(self.root, self.sem_options, &draft.texts) {
            Ok(errors) => errors,
            Err(error) => return Ok(Verdict::Bad(error.to_string())),
        };
        if let Some(fresh) = self.first_fresh_error(&errors, &draft)? {
            let reason =
                format!("{}:{}:{}: TS{}: {}", fresh.at.file, fresh.at.line, fresh.at.column, fresh.code, fresh.message);
            return Ok(Verdict::Bad(reason));
        }
        Ok(Verdict::Good(draft))
    }

    fn first_fresh_error<'a>(
        &mut self,
        errors: &'a [TypeError],
        draft: &Draft,
    ) -> Result<Option<&'a TypeError>, String> {
        let mut expected: BTreeMap<(&str, i32, usize), usize> = BTreeMap::new();
        for err in &self.existing {
            if let Some(at) = draft.map_offset(&err.file, err.offset) {
                *expected.entry((err.file.as_str(), err.code, at)).or_default() += 1;
            }
        }
        for err in errors {
            let text = match draft.texts.get(&err.at.file) {
                Some(Some(edited)) => Some(edited.as_str()),
                Some(None) => None,
                None => self.sources.original(&err.at.file)?,
            };
            let Some(text) = text else {
                return Ok(Some(err));
            };
            let lines = Lines::new(text);
            let Some(offset) = lines.offset(text, err.at.line, err.at.column) else {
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
    let ignored = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["check-ignore", "-q", "."])
        .status()
        .is_ok_and(|status| status.success());
    if !output.status.success() || ignored {
        return Err(format!(
            "git does not track {}, so the fixes could not be undone; pass --allow-dirty to fix anyway",
            root.display()
        ));
    }
    let changed = String::from_utf8_lossy(&output.stdout);
    if changed.trim().is_empty() {
        return Ok(());
    }
    Err(format!(
        "the work tree has uncommitted changes; commit or stash them so the fixes can be reviewed apart, or pass \
         --allow-dirty:\n{}",
        changed.trim_end()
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
        for (rule, count) in by_rule(fixed.left.findings.iter().map(|finding| finding.rule)) {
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
