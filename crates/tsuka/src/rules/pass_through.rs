use std::collections::BTreeSet;

use tsuka_semantic::facts::{Forward, Function, Location, SymbolKey, Target};

use super::{key, list_locations};
use crate::Finding;
use crate::fix::FixOp;
use crate::index::Index;

pub(super) const RULE: &str = "pass-through";

pub fn check(index: &Index) -> Vec<Finding> {
    let wrapped: BTreeSet<&SymbolKey> = index
        .functions
        .values()
        .filter_map(|function| match forward_target(function)? {
            Target::Workspace(key) if index.functions.get(key).is_some_and(|next| can_collapse(index, next)) => {
                Some(key)
            }
            _ => None,
        })
        .collect();
    index
        .functions
        .values()
        .filter(|function| forward_target(function).is_some() && !wrapped.contains(&function.key))
        .filter_map(|head| report(index, head))
        .collect()
}

/// A deprecated wrapper is kept for old callers on purpose.
fn forward(function: &Function) -> Option<&Forward> {
    function.forward.as_ref().filter(|_| !function.deprecated)
}

fn forward_target(function: &Function) -> Option<&Target> {
    forward(function).map(|forward| &forward.target)
}

/// Whether `function` can be folded into a caller's forwarding chain. Public exports and `new Class` factories
/// passed around as values are independent boundaries and stay evaluated on their own.
fn can_collapse(index: &Index, function: &Function) -> bool {
    let Some(forward) = forward(function) else {
        return false;
    };
    !index.is_public(&function.key) && !(forward.construct && index.used_as_value(&function.key))
}

/// Reports the chain of wrappers that starts at `head`, which no other wrapper calls.
fn report(index: &Index, head: &Function) -> Option<Finding> {
    let mut chain = vec![head];
    let mut target = forward_target(head)?;
    while let Target::Workspace(key) = target
        && let Some(&next) = index.functions.get(key)
        && can_collapse(index, next)
        && let Some(next_target) = forward_target(next)
        && !chain.iter().any(|seen| seen.key == next.key)
    {
        chain.push(next);
        target = next_target;
    }
    // A mutual forwarding cycle (`a -> b -> c -> b`) has no outside target to call directly.
    if matches!(target, Target::Workspace(key) if chain.iter().any(|seen| seen.key == *key)) {
        return None;
    }
    let last = chain.last().and_then(|function| forward(function))?;
    let target_name = match target {
        Target::Workspace(key) => key.name.as_str(),
        Target::External(text) => text.as_str(),
    };
    let call = if last.construct { format!("new {target_name}") } else { target_name.to_string() };
    let names: Vec<&str> = chain.iter().map(|function| function.key.name.as_str()).collect();
    let head_name = head.key.name.as_str();

    // A `new Class(...)` factory passed around as a value cannot be replaced with `new Class`.
    if last.construct && index.used_as_value(&head.key) {
        return None;
    }

    let in_chain = |key: Option<&SymbolKey>| key.is_some_and(|key| chain.iter().any(|function| &function.key == key));
    let callers: Vec<_> = chain
        .iter()
        .flat_map(|function| index.calls_of(&function.key))
        .filter(|call| !in_chain(call.from.as_ref()))
        .map(|call| &call.at)
        .collect();
    if is_test_seam_name(head_name) && callers.iter().all(|at| index.in_test(at)) {
        return None;
    }

    let fix = if index.is_public(&head.key) {
        // A public factory, or a public name for a library function, is an API decision the rule leaves alone.
        if last.construct || matches!(target, Target::External(_)) {
            return None;
        }
        if head_name == target_name {
            format!("re-export `{target_name}` directly instead of wrapping it")
        } else {
            format!("re-export `{target_name}` as `{head_name}` instead of wrapping it")
        }
    } else {
        let removed = names.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ");
        format!("call `{call}` directly and remove {removed}")
    };
    let message = if chain.len() == 1 {
        if let Target::Workspace(key) = target
            && head_name == target_name
            && key.file != head.key.file
        {
            format!("`{head_name}` only passes its arguments to `{call}` in `{}`", key.file)
        } else {
            format!("`{head_name}` only passes its arguments to `{call}`")
        }
    } else {
        format!("`{head_name}` only passes its arguments on: {} → {call}", names.join(" → "))
    };

    let mut evidence = vec![format!("parameter and return types are identical to those of `{call}`")];
    if !callers.is_empty() {
        evidence.push(format!("callers: {}", list_locations(callers)));
    }
    let legit_if = match target {
        Target::Workspace(_) => format!(
            "callers must not depend on `{target_name}` directly, for example because it belongs to another layer"
        ),
        Target::External(_) => format!(
            "callers must not depend on the library behind `{target_name}`; then give `{head_name}` types of its own"
        ),
    };
    let autofix = pass_through_autofix(index, head, &chain, last);
    let key = key(&head.key.file, head_name);
    Some(Finding { rule: RULE, key, at: head.at.clone(), message, evidence, fix, legit_if, autofix })
}

fn pass_through_autofix(index: &Index, head: &Function, chain: &[&Function], last: &Forward) -> Vec<FixOp> {
    if index.is_public(&head.key) {
        if chain.len() != 1 || !last.plain_identifier {
            return Vec::new();
        }
        let Some(declaration) = head.decl_extent.clone() else {
            return Vec::new();
        };
        let head_name = &head.key.name;
        let replacement = if last.callee_text == *head_name {
            format!("export {{ {head_name} }};")
        } else {
            format!("export {{ {} as {head_name} }};", last.callee_text)
        };
        let mut ops = vec![FixOp::Replace(declaration.clone(), replacement)];
        for reference in index.refs_of(&head.key) {
            if reference.at.file != head.key.file || inside_span(&reference.at, &declaration) {
                continue;
            }
            if !reference.direct_ident {
                return Vec::new();
            }
            ops.push(FixOp::Replace(reference.at.clone(), last.callee_text.clone()));
        }
        return ops;
    }

    let file = &head.key.file;
    let mut declarations = Vec::with_capacity(chain.len());
    for wrapper in chain {
        if &wrapper.key.file != file {
            return Vec::new();
        }
        if index.import_bindings_of(&wrapper.key).iter().any(|binding| &binding.statement.file != file) {
            return Vec::new();
        }
        let Some(decl) = wrapper.decl_extent.clone() else {
            return Vec::new();
        };
        declarations.push(decl);
    }
    let target_expr = if last.construct { format!("new {}", last.callee_text) } else { last.callee_text.clone() };
    let mut ops: Vec<FixOp> = declarations.iter().cloned().map(FixOp::DeleteDeclaration).collect();
    for wrapper in chain {
        for reference in index.refs_of(&wrapper.key) {
            if declarations.iter().any(|decl| inside_span(&reference.at, decl)) {
                continue;
            }
            if &reference.at.file != file || !reference.direct_ident {
                return Vec::new();
            }
            ops.push(FixOp::Replace(reference.at.clone(), target_expr.clone()));
        }
    }
    ops
}

fn inside_span(inner: &Location, outer: &Location) -> bool {
    inner.file == outer.file
        && (inner.line, inner.column) >= (outer.line, outer.column)
        && (inner.end_line, inner.end_column) <= (outer.end_line, outer.end_column)
}

fn is_test_seam_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with("fortesting") || lower.ends_with("fortest") || lower.ends_with("fortests")
}
