//! Directed graphs over node indices. Adjacency lists must be sorted for the output to be deterministic.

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
