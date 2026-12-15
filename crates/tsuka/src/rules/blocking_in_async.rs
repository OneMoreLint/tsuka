use std::collections::{BTreeMap, BTreeSet, VecDeque};

use tsuka_semantic::facts::{AsyncCallable, BlockingCall, SymbolKey};

use super::{key, list_names};
use crate::Finding;
use crate::index::Index;

pub(super) const RULE: &str = "blocking-in-async";

const MAX_CALL_DEPTH: usize = 4;

/// Async functions and methods that call blocking Node.js/lib APIs (`fs.readFileSync`, `execSync`, `pbkdf2Sync`,
/// `zlib.*Sync`, `Atomics.wait`), directly or transitively through synchronous helpers across files.
pub fn check(index: &Index) -> Vec<Finding> {
    let mut direct_by_fn: BTreeMap<&SymbolKey, Vec<&BlockingCall>> = BTreeMap::new();
    let mut sync_by_fn: BTreeMap<&SymbolKey, Vec<&BlockingCall>> = BTreeMap::new();
    let mut sync_edges: BTreeMap<&SymbolKey, BTreeSet<&SymbolKey>> = BTreeMap::new();

    for file in index.production_files() {
        if skip_file(index, &file.path, file.is_worker_thread) {
            continue;
        }
        for call in &file.blocking_calls {
            let Some(from) = &call.from else {
                continue;
            };
            if call.in_async {
                direct_by_fn.entry(from).or_default().push(call);
            } else {
                sync_by_fn.entry(from).or_default().push(call);
            }
        }
        for edge in &file.call_edges {
            // Stop at async callees: an async callee is checked and reported on its own.
            if !edge.to_async {
                sync_edges.entry(&edge.from).or_default().insert(&edge.to);
            }
        }
    }

    let mut findings = Vec::new();
    // Group transitive blocking chains by the synchronous leaf function so one blocking helper reached from
    // ten async callers produces one actionable finding on that helper instead of ten duplicates.
    struct LeafGroup<'a> {
        callers: BTreeSet<&'a str>,
        all_startup: bool,
        shortest_chain: Vec<&'a SymbolKey>,
        calls: &'a [&'a BlockingCall],
    }
    let mut transitive_by_leaf: BTreeMap<&SymbolKey, LeafGroup<'_>> = BTreeMap::new();

    for file in index.production_files() {
        if skip_file(index, &file.path, file.is_worker_thread) {
            continue;
        }
        for callable in &file.async_callables {
            if let Some(direct) = direct_by_fn.get(&callable.key) {
                findings.push(report_direct(callable, direct));
                continue;
            }
            if let Some((chain, calls)) = find_transitive(&callable.key, &sync_edges, &sync_by_fn)
                && let Some(&leaf) = chain.last()
            {
                let entry = transitive_by_leaf.entry(leaf).or_insert_with(|| LeafGroup {
                    callers: BTreeSet::new(),
                    all_startup: true,
                    shortest_chain: chain.clone(),
                    calls,
                });
                entry.callers.insert(callable.key.name.as_str());
                entry.all_startup &= callable.is_startup_name;
                if chain.len() < entry.shortest_chain.len() {
                    entry.shortest_chain = chain;
                }
            }
        }
    }
    for (leaf, group) in transitive_by_leaf {
        if let Some(&first) = group.calls.first() {
            findings.push(report_transitive(
                leaf,
                first,
                &group.callers,
                group.all_startup,
                &group.shortest_chain,
                group.calls,
            ));
        }
    }
    findings
}

fn skip_file(index: &Index, path: &str, is_worker_thread: bool) -> bool {
    if is_worker_thread {
        return true;
    }
    if is_script_or_config_path(path) {
        return true;
    }
    index
        .facts
        .cli_only_packages
        .iter()
        .any(|pkg| pkg.is_empty() || path == pkg || path.starts_with(&format!("{pkg}/")))
}

fn is_script_or_config_path(path: &str) -> bool {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    if file_name.contains(".config.") {
        return true;
    }
    let stem = file_name.split('.').next().unwrap_or(file_name);
    if stem == "cli" {
        return true;
    }
    path.split('/').any(|seg| matches!(seg, "scripts" | "bin" | "cli"))
}

fn find_transitive<'a, 'b>(
    root: &'a SymbolKey,
    sync_edges: &BTreeMap<&'a SymbolKey, BTreeSet<&'a SymbolKey>>,
    sync_by_fn: &'b BTreeMap<&'a SymbolKey, Vec<&'a BlockingCall>>,
) -> Option<(Vec<&'a SymbolKey>, &'b [&'a BlockingCall])> {
    let mut visited: BTreeSet<&SymbolKey> = BTreeSet::from([root]);
    let mut queue: VecDeque<(&SymbolKey, Vec<&SymbolKey>)> = VecDeque::new();
    if let Some(edges) = sync_edges.get(root) {
        for &callee in edges {
            if visited.insert(callee) {
                queue.push_back((callee, vec![root, callee]));
            }
        }
    }
    while let Some((current, path)) = queue.pop_front() {
        if let Some(calls) = sync_by_fn.get(current) {
            return Some((path, calls.as_slice()));
        }
        if path.len() > MAX_CALL_DEPTH {
            continue;
        }
        if let Some(edges) = sync_edges.get(current) {
            for &next in edges {
                if visited.insert(next) {
                    let mut next_path = path.clone();
                    next_path.push(next);
                    queue.push_back((next, next_path));
                }
            }
        }
    }
    None
}

fn report_direct(callable: &AsyncCallable, calls: &[&BlockingCall]) -> Finding {
    let names: BTreeSet<&str> = calls.iter().map(|c| c.call).collect();
    let alts: Vec<String> = calls
        .iter()
        .map(|c| (c.call, c.async_alt))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|(sync, alt)| format!("`{sync}` → `{alt}`"))
        .collect();
    let mut evidence: Vec<String> = calls
        .iter()
        .take(3)
        .map(|c| format!("{}:{}:{}: `{}` blocks the Node.js event loop", c.at.file, c.at.line, c.at.column, c.call))
        .collect();
    if callable.is_startup_name {
        evidence.push("startup function: acceptable if this runs once before serving requests".to_owned());
    }
    Finding {
        rule: RULE,
        key: key(&callable.key.file, &callable.key.name),
        at: callable.at.clone(),
        message: format!("async `{}` calls blocking API directly: {}", callable.key.name, list_names(names)),
        evidence,
        fix: format!("in `{}`, switch to the async equivalents ({})", callable.key.name, alts.join(", ")),
        legit_if: "this runs once during startup or in a short-lived CLI script where blocking the event loop is fine"
            .to_owned(),
        autofix: Vec::new(),
    }
}

fn report_transitive(
    leaf: &SymbolKey,
    first: &BlockingCall,
    callers: &BTreeSet<&str>,
    all_startup: bool,
    chain: &[&SymbolKey],
    calls: &[&BlockingCall],
) -> Finding {
    let names: BTreeSet<&str> = calls.iter().map(|c| c.call).collect();
    let alts: Vec<String> = calls
        .iter()
        .map(|c| (c.call, c.async_alt))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|(sync, alt)| format!("`{sync}` → `{alt}`"))
        .collect();
    let chain_str = chain.iter().map(|k| k.name.as_str()).collect::<Vec<_>>().join(" → ");
    let mut evidence = vec![
        format!("reached from async callers: {}", list_names(callers.iter().copied())),
        format!("call chain: {chain_str}"),
        format!("{}:{}:{}: `{}`", first.at.file, first.at.line, first.at.column, first.call),
    ];
    if all_startup {
        evidence.push(
            "all async callers are startup functions: acceptable if this runs once before serving requests".to_owned(),
        );
    }
    Finding {
        rule: RULE,
        key: key(&leaf.file, &leaf.name),
        at: first.from_at.clone().unwrap_or_else(|| first.at.clone()),
        message: format!(
            "sync `{}` blocks the event loop via {} when called from async code",
            leaf.name,
            list_names(names)
        ),
        evidence,
        fix: format!("make `{}` async and use the async equivalents ({})", leaf.name, alts.join(", ")),
        legit_if: "this runs once during startup or in a short-lived CLI script where blocking the event loop is fine"
            .to_owned(),
        autofix: Vec::new(),
    }
}
