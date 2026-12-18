//! Directed graphs over node indices. Adjacency lists must be sorted for the output to be deterministic.

use std::collections::VecDeque;

/// Strongly connected components with more than one node, each sorted, in order of their smallest node.
pub(crate) fn cycles(adjacency: &[Vec<usize>]) -> Vec<Vec<usize>> {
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
                if let Some(&target_order) = order.get(target) {
                    if target_order == UNSEEN {
                        calls.push((target, 0));
                    } else if on_stack[target] {
                        low[node] = low[node].min(target_order);
                    }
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

/// All nodes reachable from `start` via directed edges in `adjacency` permitted by `allow_edge`.
pub(crate) fn reachable_from(
    adjacency: &[Vec<usize>],
    start: usize,
    allow_edge: impl Fn(usize, usize) -> bool,
) -> Vec<bool> {
    let mut seen = vec![false; adjacency.len()];
    let Some(slot) = seen.get_mut(start) else {
        return seen;
    };
    *slot = true;
    let mut queue = VecDeque::from([start]);
    while let Some(node) = queue.pop_front() {
        for &target in &adjacency[node] {
            if allow_edge(node, target)
                && let Some(target_seen) = seen.get_mut(target)
                && !*target_seen
            {
                *target_seen = true;
                queue.push_back(target);
            }
        }
    }
    seen
}

/// Whether `to` is reachable from `from` via directed edges in `adjacency`.
pub(crate) fn can_reach(adjacency: &[Vec<usize>], from: usize, to: usize) -> bool {
    if from >= adjacency.len() || to >= adjacency.len() {
        return false;
    }
    if from == to {
        return true;
    }
    let mut seen = vec![false; adjacency.len()];
    seen[from] = true;
    let mut queue = VecDeque::from([from]);
    while let Some(node) = queue.pop_front() {
        for &target in &adjacency[node] {
            if target == to {
                return true;
            }
            if let Some(target_seen) = seen.get_mut(target)
                && !*target_seen
            {
                *target_seen = true;
                queue.push_back(target);
            }
        }
    }
    false
}

/// The shortest path from `from` to `to` through nodes allowed by `inside`, both ends included.
pub(crate) fn shortest_path(
    adjacency: &[Vec<usize>],
    from: usize,
    to: usize,
    inside: impl Fn(usize) -> bool,
) -> Option<Vec<usize>> {
    let mut previous = vec![None; adjacency.len()];
    *previous.get_mut(from)? = Some(from);
    let mut queue = VecDeque::from([from]);
    while let Some(node) = queue.pop_front() {
        if node == to {
            let mut path = vec![to];
            let mut cur = to;
            while cur != from {
                let prev = previous[cur]?;
                path.push(prev);
                cur = prev;
            }
            path.reverse();
            return Some(path);
        }
        for &target in &adjacency[node] {
            if inside(target)
                && let Some(slot) = previous.get_mut(target)
                && slot.is_none()
            {
                *slot = Some(node);
                queue.push_back(target);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_out_of_bounds_graphs_do_not_panic() {
        let empty: Vec<Vec<usize>> = Vec::new();
        assert!(cycles(&empty).is_empty());
        assert!(!can_reach(&empty, 0, 0));
        assert_eq!(shortest_path(&empty, 0, 0, |_| true), None);

        let small = vec![vec![99], vec![]];
        assert!(cycles(&small).is_empty());
        assert!(!can_reach(&small, 0, 5));
        assert!(!can_reach(&small, 5, 0));
        assert_eq!(shortest_path(&small, 5, 0, |_| true), None);
    }

    #[test]
    fn singletons_self_loops_and_diamond_dag_have_no_multi_node_cycles() {
        let self_loop = vec![vec![0]];
        assert!(cycles(&self_loop).is_empty());
        assert!(can_reach(&self_loop, 0, 0));
        assert_eq!(shortest_path(&self_loop, 0, 0, |_| true), Some(vec![0]));

        // 0 -> 1, 0 -> 2, 1 -> 3, 2 -> 3
        let diamond = vec![vec![1, 2], vec![3], vec![3], vec![]];
        assert!(cycles(&diamond).is_empty());
        assert!(can_reach(&diamond, 0, 3));
        assert!(!can_reach(&diamond, 3, 0));
        assert!(!can_reach(&diamond, 1, 2));
        assert_eq!(shortest_path(&diamond, 0, 3, |_| true), Some(vec![0, 1, 3]));
        assert_eq!(shortest_path(&diamond, 0, 3, |n| n != 1), Some(vec![0, 2, 3]));
        assert_eq!(shortest_path(&diamond, 0, 3, |n| n != 1 && n != 2), None);
    }

    #[test]
    fn finds_multiple_sccs_and_disconnected_components() {
        // Component A: 0 <-> 1, bridge 1 -> 2, Component B: 2 -> 3 -> 4 -> 2, isolated 5
        let adj = vec![vec![1], vec![0, 2], vec![3], vec![4], vec![2], vec![]];
        assert_eq!(cycles(&adj), vec![vec![0, 1], vec![2, 3, 4]]);
        assert!(can_reach(&adj, 0, 4));
        assert!(!can_reach(&adj, 2, 0));
        assert!(!can_reach(&adj, 0, 5));
        assert_eq!(shortest_path(&adj, 0, 4, |_| true), Some(vec![0, 1, 2, 3, 4]));
        assert_eq!(shortest_path(&adj, 0, 4, |n| n != 2), None);
    }

    #[test]
    fn long_chains_do_not_overflow_the_stack() {
        let count = 200_000;
        let ring: Vec<Vec<usize>> = (0..count).map(|node| vec![(node + 1) % count]).collect();
        assert_eq!(cycles(&ring), vec![(0..count).collect::<Vec<_>>()]);
        assert!(can_reach(&ring, 1, 0));
        assert_eq!(shortest_path(&ring, 0, count - 1, |_| true).map(|path| path.len()), Some(count));
    }
}
