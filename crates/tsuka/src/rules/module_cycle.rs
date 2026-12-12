use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use tsuka_semantic::facts::{Import, Location};

use super::list_names;
use crate::Finding;
use crate::graph;
use crate::index::Index;

pub(super) const RULE: &str = "module-cycle";

/// The values one module or directory uses from another.
#[derive(Clone)]
struct Edge<'a> {
    symbols: BTreeSet<&'a str>,
    first_use: &'a Location,
}

type Edges<'a> = BTreeMap<(usize, usize), Edge<'a>>;

/// Production code only: tests are not checked, and an import from a test is not part of the design. Uses of
/// types, `implements` included, are left out: they do not order module loading, and a cycle through types alone
/// is common and harmless.
pub fn check(index: &Index) -> Vec<Finding> {
    let production: Vec<_> =
        index.facts.files.iter().filter(|file| !file.test && !file.support && !file.generated).collect();
    let files: Vec<&str> = production.iter().map(|file| file.path.as_str()).collect();
    let position: BTreeMap<&str, usize> = files.iter().enumerate().map(|(at, &path)| (path, at)).collect();
    let mut edges = Edges::new();
    for (from, file) in production.iter().enumerate() {
        let values =
            file.refs.iter().filter(|reference| reference.import == Import::Value && reference.kind.by_value());
        for reference in values {
            let Some(&to) = position.get(reference.to.file.as_str()).filter(|&&to| to != from) else {
                continue;
            };
            let edge = Edge { symbols: BTreeSet::from([reference.to.name.as_str()]), first_use: &reference.at };
            merge(&mut edges, (from, to), &edge);
        }
    }

    let mut findings = Vec::new();
    let mut component_of = vec![None; files.len()];
    let adjacency = graph::adjacency(files.len(), &edges);
    for (id, component) in graph::cycles(&adjacency).into_iter().enumerate() {
        for &file in &component {
            component_of[file] = Some(id);
        }
        findings.push(report("modules", &files, &edges, &adjacency, &component));
    }
    // A cycle of files already explains the cycle it makes between their directories.
    edges.retain(|&(from, to), _| component_of[from].is_none() || component_of[from] != component_of[to]);
    findings.extend(directory_cycles(&files, &edges));
    findings
}

/// Cycles between sibling directories, built from the uses between files in different subdirectories.
fn directory_cycles(files: &[&str], file_edges: &Edges) -> Vec<Finding> {
    let mut by_parent: BTreeMap<String, BTreeMap<(String, String), Edge>> = BTreeMap::new();
    for (&(from, to), edge) in file_edges {
        let from_dirs = directories(files[from]);
        let to_dirs = directories(files[to]);
        let common = from_dirs.iter().zip(&to_dirs).take_while(|(a, b)| a == b).count();
        if common == from_dirs.len() || common == to_dirs.len() {
            continue;
        }
        let key = (from_dirs[..=common].join("/"), to_dirs[..=common].join("/"));
        merge(by_parent.entry(from_dirs[..common].join("/")).or_default(), key, edge);
    }

    let mut findings = Vec::new();
    for edges in by_parent.values() {
        let graph::Numbered { names, edges: indexed, adjacency } = graph::numbered(
            edges.iter().map(|((from, to), edge)| ((from.as_str(), to.as_str()), edge.clone())).collect(),
        );
        for component in graph::cycles(&adjacency) {
            findings.push(report("directories", &names, &indexed, &adjacency, &component));
        }
    }
    findings
}

fn merge<'a, K: Ord>(edges: &mut BTreeMap<K, Edge<'a>>, key: K, edge: &Edge<'a>) {
    match edges.entry(key) {
        Entry::Vacant(slot) => {
            slot.insert(edge.clone());
        }
        Entry::Occupied(mut slot) => {
            let merged = slot.get_mut();
            merged.symbols.extend(&edge.symbols);
            merged.first_use = merged.first_use.min(edge.first_use);
        }
    }
}

fn directories(path: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    parts
}

/// Reports a strongly connected `component` through the shortest cycle that contains its weakest edge.
fn report(what: &str, names: &[&str], edges: &Edges, adjacency: &[Vec<usize>], component: &[usize]) -> Finding {
    let ((from, to), weakest, cycle) = graph::lightest_cycle(edges, adjacency, component, |edge| edge.symbols.len());

    let mut evidence: Vec<String> = cycle
        .windows(2)
        .map(|pair| {
            let symbols = list_names(edges[&(pair[0], pair[1])].symbols.iter().copied());
            format!("`{}` uses {symbols} from `{}`", names[pair[0]], names[pair[1]])
        })
        .collect();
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
    Finding {
        rule: RULE,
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
        legit_if: "the files are one unit that is always loaded and changed together".into(),
    }
}
