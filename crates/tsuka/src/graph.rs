//! Directed graphs over node indices. Adjacency lists must be sorted for the output to be deterministic.

use std::collections::{BTreeMap, BTreeSet};

/// Strongly connected components with more than one node, each sorted, in order of their smallest node.
pub fn cycles(adjacency: &[Vec<usize>]) -> Vec<Vec<usize>> {
    const UNSEEN: usize = usize::MAX;
    let count = adjacency.len();
    let mut order = vec![UNSEEN; count];
    let mut low = vec![0; count];
    let mut on_stack = vec![false; count];
    let mut stack = Vec::new();
    let mut components = Vec::new();
    let mut next = 0;

    for start in 0..count {
        if order[start] != UNSEEN {
            continue;
        }
        // Tarjan's algorithm with an explicit call stack of (node, next edge to follow).
        let mut calls = vec![(start, 0)];
        while let Some(&mut (node, ref mut edge)) = calls.last_mut() {
            if *edge == 0 {
                order[node] = next;
                low[node] = next;
                next += 1;
                stack.push(node);
                on_stack[node] = true;
            }
            if let Some(&target) = adjacency[node].get(*edge) {
                *edge += 1;
                if order[target] == UNSEEN {
                    calls.push((target, 0));
                } else if on_stack[target] {
                    low[node] = low[node].min(order[target]);
                }
                continue;
            }
            calls.pop();
            if let Some(&(parent, _)) = calls.last() {
                low[parent] = low[parent].min(low[node]);
            }
            if low[node] == order[node] {
                let mut component = Vec::new();
                while let Some(member) = stack.pop() {
                    on_stack[member] = false;
                    component.push(member);
                    if member == node {
                        break;
                    }
                }
                if component.len() > 1 {
                    component.sort_unstable();
                    components.push(component);
                }
            }
        }
    }
    components.sort();
    components
}

/// All nodes reachable from `start` via directed edges in `adjacency`.
pub fn reachable_from(adjacency: &[Vec<usize>], start: usize) -> Vec<bool> {
    let mut seen = vec![false; adjacency.len()];
    seen[start] = true;
    let mut queue = std::collections::VecDeque::from([start]);
    while let Some(node) = queue.pop_front() {
        for &target in &adjacency[node] {
            if !seen[target] {
                seen[target] = true;
                queue.push_back(target);
            }
        }
    }
    seen
}

/// The shortest path from `from` to `to` through nodes allowed by `inside`, both ends included.
pub fn shortest_path(
    adjacency: &[Vec<usize>],
    from: usize,
    to: usize,
    inside: impl Fn(usize) -> bool,
) -> Option<Vec<usize>> {
    let mut previous = vec![None; adjacency.len()];
    let mut queue = std::collections::VecDeque::from([from]);
    previous[from] = Some(from);
    while let Some(node) = queue.pop_front() {
        if node == to {
            let mut path = vec![to];
            while let Some(&last) = path.last()
                && last != from
            {
                path.push(previous[last].expect("every queued node has a predecessor"));
            }
            path.reverse();
            return Some(path);
        }
        for &target in &adjacency[node] {
            if inside(target) && previous[target].is_none() {
                previous[target] = Some(node);
                queue.push_back(target);
            }
        }
    }
    None
}

/// A graph whose nodes are numbered in the sorted order of their names.
pub struct Numbered<K, E> {
    pub names: Vec<K>,
    pub edges: BTreeMap<(usize, usize), E>,
    pub adjacency: Vec<Vec<usize>>,
}

/// Numbers the ends of `edges` in sorted order.
pub fn numbered<K: Ord + Copy, E>(edges: BTreeMap<(K, K), E>) -> Numbered<K, E> {
    let names: Vec<K> = edges.keys().flat_map(|&(from, to)| [from, to]).collect::<BTreeSet<_>>().into_iter().collect();
    let id = |key: K| names.binary_search(&key).expect("every end is named");
    let edges: BTreeMap<(usize, usize), E> =
        edges.into_iter().map(|((from, to), edge)| ((id(from), id(to)), edge)).collect();
    let adjacency = adjacency(names.len(), &edges);
    Numbered { names, edges, adjacency }
}

pub fn adjacency<E>(count: usize, edges: &BTreeMap<(usize, usize), E>) -> Vec<Vec<usize>> {
    let mut adjacency = vec![Vec::new(); count];
    for &(from, to) in edges.keys() {
        adjacency[from].push(to);
    }
    adjacency
}

/// The lightest edge inside a strongly connected `component`, by `weight` and then by its ends, and the shortest
/// cycle through it, which starts and ends at the edge's start.
pub fn lightest_cycle<'e, E, W: Ord>(
    edges: &'e BTreeMap<(usize, usize), E>,
    adjacency: &[Vec<usize>],
    component: &[usize],
    weight: impl Fn(&E) -> W,
) -> ((usize, usize), &'e E, Vec<usize>) {
    let inside = |node: usize| component.binary_search(&node).is_ok();
    let ((from, to), edge) = component
        .iter()
        .flat_map(|&from| {
            adjacency[from]
                .iter()
                .copied()
                .filter(move |&to| inside(to))
                .map(move |to| ((from, to), &edges[&(from, to)]))
        })
        .min_by_key(|&((from, to), edge)| (weight(edge), from, to))
        .expect("a cycle has edges");
    let mut cycle = vec![from];
    cycle.extend(shortest_path(adjacency, to, from, inside).expect("a cycle leads back"));
    ((from, to), edge, cycle)
}
