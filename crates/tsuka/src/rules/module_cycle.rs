use std::collections::{BTreeMap, BTreeSet};

use tsuka_semantic::facts::{Import, Location};

use super::{Check, STATE, list_names};
use crate::graph;
use crate::index::Index;
use crate::{Finding, Profile, Rule};

pub(super) const RULE: Rule = Rule {
    name: "module-cycle",
    profile: Profile::Architecture,
    category: STATE,
    summary: "Runtime import cycles between files or sibling directories.",
    check: Check(check),
    checks_tests: false,
};

/// The values one module or directory uses from another.
struct Edge<'a> {
    symbols: BTreeSet<&'a str>,
    first_use: &'a Location,
}

type Edges<'a> = BTreeMap<(usize, usize), Edge<'a>>;

#[derive(Clone, Copy)]
enum CycleScope {
    Modules,
    Directories,
}

impl CycleScope {
    fn label(self) -> &'static str {
        match self {
            CycleScope::Modules => "modules",
            CycleScope::Directories => "directories",
        }
    }
}

/// Production code only: tests are not checked, and an import from a test is not part of the design. Uses of
/// types, `implements` included, are left out: they do not order module loading, and a cycle through types alone
/// is common and harmless.
fn check(index: &Index<'_>) -> Vec<Finding> {
    let files: Vec<&str> = index.production_files().map(|file| file.path.as_str()).collect();
    let position: BTreeMap<&str, usize> = files.iter().enumerate().map(|(at, &path)| (path, at)).collect();
    let mut edges = Edges::new();
    for (from, file) in index.production_files().enumerate() {
        let values =
            file.refs.iter().filter(|reference| reference.import == Import::Value && reference.kind.by_value());
        for reference in values {
            let Some(&to) = position.get(reference.to.file.as_str()).filter(|&&to| to != from) else {
                continue;
            };
            let name = reference.to.name.as_str();
            edges
                .entry((from, to))
                .and_modify(|edge| {
                    edge.symbols.insert(name);
                    edge.first_use = edge.first_use.min(&reference.at);
                })
                .or_insert_with(|| Edge { symbols: BTreeSet::from([name]), first_use: &reference.at });
        }
    }

    let mut findings = Vec::new();
    let mut component_of = vec![None; files.len()];
    let adjacency = adjacency(files.len(), &edges);
    for (id, component) in graph::cycles(&adjacency).into_iter().enumerate() {
        for &file in &component {
            component_of[file] = Some(id);
        }
        findings.extend(report(CycleScope::Modules, &files, &edges, &adjacency, &component));
    }
    // A cycle of files already explains the cycle it makes between their directories.
    edges.retain(|&(from, to), _| component_of[from].is_none() || component_of[from] != component_of[to]);
    findings.extend(directory_cycles(&files, &edges));
    findings
}

/// Cycles between sibling directories, built from the uses between files in different subdirectories.
fn directory_cycles(files: &[&str], file_edges: &Edges<'_>) -> Vec<Finding> {
    let mut by_parent: BTreeMap<&str, BTreeMap<(&str, &str), Edge<'_>>> = BTreeMap::new();
    for (&(from, to), edge) in file_edges {
        let Some((parent, from_dir, to_dir)) = sibling_dirs(files[from], files[to]) else {
            continue;
        };
        merge(by_parent.entry(parent).or_default(), (from_dir, to_dir), edge);
    }

    let mut findings = Vec::new();
    for edges in by_parent.into_values() {
        let names: Vec<&str> =
            edges.keys().flat_map(|&(from, to)| [from, to]).collect::<BTreeSet<_>>().into_iter().collect();
        let id: BTreeMap<&str, usize> = names.iter().enumerate().map(|(at, &name)| (name, at)).collect();
        let indexed: Edges<'_> =
            edges.into_iter().filter_map(|((from, to), edge)| Some(((*id.get(from)?, *id.get(to)?), edge))).collect();
        let adjacency = adjacency(names.len(), &indexed);
        for component in graph::cycles(&adjacency) {
            findings.extend(report(CycleScope::Directories, &names, &indexed, &adjacency, &component));
        }
    }
    findings
}

fn adjacency(count: usize, edges: &Edges<'_>) -> Vec<Vec<usize>> {
    let mut adjacency = vec![Vec::new(); count];
    for &(from, to) in edges.keys() {
        adjacency[from].push(to);
    }
    adjacency
}

fn merge<'a>(edges: &mut BTreeMap<(&'a str, &'a str), Edge<'a>>, key: (&'a str, &'a str), edge: &Edge<'a>) {
    let merged = edges.entry(key).or_insert_with(|| Edge { symbols: BTreeSet::new(), first_use: edge.first_use });
    merged.symbols.extend(&edge.symbols);
    merged.first_use = merged.first_use.min(edge.first_use);
}

/// For two file paths in different sibling subdirectories under a shared parent directory, returns
/// `(parent_dir, from_subdir, to_subdir)` as slices of `from` and `to`.
fn sibling_dirs<'a>(from: &'a str, to: &'a str) -> Option<(&'a str, &'a str, &'a str)> {
    let from_dir = from.rsplit_once('/')?.0;
    let to_dir = to.rsplit_once('/')?.0;
    let mut from_parts = from_dir.split('/');
    let mut to_parts = to_dir.split('/');
    let mut shared_len: Option<usize> = None;
    loop {
        match (from_parts.next(), to_parts.next()) {
            (Some(a), Some(b)) if a == b => {
                shared_len = Some(match shared_len {
                    None => a.len(),
                    Some(len) => len + 1 + a.len(),
                });
            }
            (Some(a), Some(b)) => {
                let (parent, prefix_len) = match shared_len {
                    None => ("", 0),
                    Some(len) => (&from_dir[..len], len + 1),
                };
                return Some((parent, &from_dir[..prefix_len + a.len()], &to_dir[..prefix_len + b.len()]));
            }
            _ => return None,
        }
    }
}

/// Reports a strongly connected `component` through the shortest cycle that contains its weakest edge: the one
/// with the fewest symbols, then the first by its ends.
fn report(
    scope: CycleScope,
    names: &[&str],
    edges: &Edges<'_>,
    adjacency: &[Vec<usize>],
    component: &[usize],
) -> Option<Finding> {
    let what = scope.label();
    let inside = |node: usize| component.binary_search(&node).is_ok();
    let ((from, to), weakest) = component
        .iter()
        .flat_map(|&from| {
            adjacency[from]
                .iter()
                .copied()
                .filter(move |&to| inside(to))
                .filter_map(move |to| edges.get(&(from, to)).map(|edge| ((from, to), edge)))
        })
        .min_by_key(|&((from, to), edge)| (edge.symbols.len(), from, to))?;
    let mut cycle = vec![from];
    cycle.extend(graph::shortest_path(adjacency, to, from, inside)?);

    let mut evidence: Vec<String> = cycle
        .array_windows()
        .map(|&[a, b]| {
            let edge = edges.get(&(a, b))?;
            let symbols = list_names(edge.symbols.iter().copied());
            Some(format!("`{}` uses {symbols} from `{}`", names[a], names[b]))
        })
        .collect::<Option<Vec<_>>>()?;
    let others: Vec<&str> = component.iter().filter(|node| !cycle.contains(node)).map(|&node| names[node]).collect();
    if !others.is_empty() {
        evidence.push(format!(
            "{} more {what} are tangled with these: {}",
            others.len(),
            list_names(others.iter().copied())
        ));
    }
    let path: Vec<&str> = cycle.iter().map(|&node| names[node]).collect();
    let needs = if weakest.symbols.len() == 1 { "it" } else { "them" };
    let mut members: Vec<&str> = component.iter().map(|&node| names[node]).collect();
    members.sort_unstable();
    Some(Finding {
        rule: &RULE,
        key: format!("{what}:{}", members.join(",")),
        at: weakest.first_use.clone(),
        message: format!("{what} depend on each other in a cycle: {}", path.join(" → ")),
        evidence,
        fix: format!(
            "break the cycle where `{from}` uses `{to}`: it needs only {}; move {needs} out of `{to}`, into `{from}` \
             or into a new module that does not depend on `{from}`",
            list_names(weakest.symbols.iter().copied()),
            from = names[from],
            to = names[to],
        ),
        legit_if: "the files are one unit that is always loaded and changed together".to_owned(),
        autofix: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sibling_dirs_handles_leading_slash_utf8_paths() {
        assert_eq!(sibling_dirs("/日本/a/x.ts", "/日本/b/y.ts"), Some(("/日本", "/日本/a", "/日本/b")));
        assert_eq!(sibling_dirs("/a/x.ts", "/b/y.ts"), Some(("", "/a", "/b")));
        assert_eq!(sibling_dirs("src/a/x.ts", "src/b/y.ts"), Some(("src", "src/a", "src/b")));
        assert_eq!(sibling_dirs("a/x.ts", "b/y.ts"), Some(("", "a", "b")));
        assert_eq!(sibling_dirs("src/a/x.ts", "src/a/sub/y.ts"), None);
    }
}
