// korsai-ignore-file[wide-directory]: one independent module per rule

mod blocking_in_async;
mod fake_implementation;
mod field_leak;
mod inert_config_field;
mod invariant_argument;
mod module_cycle;
mod overwide_contract;
mod pass_through;
mod pass_through_layer;
mod semantic_clone;
mod single_impl_abstraction;
mod speculative_generic;
mod stringly_matched_error;
mod time_in_test;
mod undistinguished_error;
mod unused_contract_member;
mod write_only_state;

use std::fmt::{self, Write as _};

use tsuka_semantic::facts::SymbolKey;

use crate::index::Index;
use crate::{Finding, Rule};

#[derive(Clone, Copy)]
pub(crate) struct Check(pub(crate) fn(&Index<'_>) -> Vec<Finding>);

impl fmt::Debug for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Check(..)")
    }
}

const HOLLOW: &str = "Hollow layers";
const OVERWIDE: &str = "Overwide interfaces";
const STATE: &str = "State & layers";

/// Every rule, in the order they run.
pub const RULES: &[Rule] = &[
    blocking_in_async::RULE,
    fake_implementation::RULE,
    field_leak::RULE,
    inert_config_field::RULE,
    invariant_argument::RULE,
    module_cycle::RULE,
    overwide_contract::RULE,
    pass_through::RULE,
    pass_through_layer::RULE,
    semantic_clone::RULE,
    single_impl_abstraction::RULE,
    speculative_generic::RULE,
    stringly_matched_error::RULE,
    time_in_test::RULE,
    undistinguished_error::RULE,
    unused_contract_member::RULE,
    write_only_state::RULE,
];

pub fn rule(name: &str) -> Option<&'static Rule> {
    RULES.iter().find(|rule| rule.name == name)
}

/// A finding's key: the file and name of the declaration it is about.
fn key(file: &str, name: impl fmt::Display) -> String {
    format!("{file}#{name}")
}

/// The key of a function or method. A class method is named `Class.method`, so methods of the same name in two
/// classes of one file get different keys.
fn callable_key(index: &Index<'_>, callable: &SymbolKey) -> String {
    // A class's name comes before its members, so its owner is among the classes declared earlier in the file.
    let owner = index
        .classes
        .range::<SymbolKey, _>(..callable)
        .rev()
        .take_while(|(class, _)| class.file == callable.file)
        .find(|(_, class)| class.members.iter().any(|member| member.key == *callable));
    match owner {
        Some((class, _)) => key(&callable.file, format_args!("{}.{}", class.name, callable.name)),
        None => key(&callable.file, &callable.name),
    }
}

/// Source text on one line, cut to `max_len` characters so it fits in a message.
fn snippet(text: &str, max_len: usize) -> String {
    let mut line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((end, _)) = line.char_indices().nth(max_len) {
        line.truncate(end);
        line.push('…');
    }
    line
}

/// Up to three items and how many more there are.
fn list<T: fmt::Display>(items: impl IntoIterator<Item = T, IntoIter: ExactSizeIterator>) -> String {
    const SHOWN: usize = 3;
    let items = items.into_iter();
    let total = items.len();
    let mut text = String::new();
    for (index, item) in items.take(SHOWN).enumerate() {
        if index > 0 {
            text.push_str(", ");
        }
        let _ = write!(text, "{item}");
    }
    if total > SHOWN {
        let _ = write!(text, ", … (+{})", total - SHOWN);
    }
    text
}

fn list_names<'a>(names: impl IntoIterator<Item = &'a str, IntoIter: ExactSizeIterator>) -> String {
    struct Backtick<'a>(&'a str);

    impl fmt::Display for Backtick<'_> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "`{}`", self.0)
        }
    }

    list(names.into_iter().map(Backtick))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_has_a_docs_page() {
        let docs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/rules");
        for rule in RULES {
            assert!(docs.join(format!("{}.md", rule.name)).is_file(), "docs/rules/{}.md is missing", rule.name);
        }
    }

    #[test]
    fn methods_of_the_same_name_in_one_file_get_their_own_keys() {
        let mut source = String::from(
            r#"import { readFileSync } from "node:fs";
export class Users { async load() { return readFileSync("users.json"); } }
export class Orders { async load() { return readFileSync("orders.json"); } }
"#,
        );
        for class in ["Csv", "Tsv", "Ssv"] {
            let _ = write!(
                source,
                r#"export class {class} {{
  render(rows: string[][]): string {{
    const out: string[] = [];
    for (const row of rows) {{
      out.push(row.map((cell) => cell.replace(/"/g, '""')).join(","));
    }}
    return out.join("\n");
  }}
}}
"#
            );
        }
        let root = std::env::temp_dir().join(format!("tsuka-callable-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("tsconfig.json"), r#"{ "compilerOptions": { "strict": true }, "include": ["src"] }"#)
            .unwrap();
        std::fs::write(
            root.join("src/node.d.ts"),
            r#"declare module "node:fs" { export function readFileSync(path: string): string; }"#,
        )
        .unwrap();
        std::fs::write(root.join("src/classes.ts"), source).unwrap();
        let outcome = crate::check(&root, &crate::Options::default());
        let _ = std::fs::remove_dir_all(&root);

        let keys: Vec<(&str, &str)> = outcome
            .as_ref()
            .unwrap()
            .findings
            .iter()
            .filter(|finding| matches!(finding.rule.name, "blocking-in-async" | "semantic-clone"))
            .map(|finding| (finding.rule.name, finding.key.as_str()))
            .collect();
        assert_eq!(
            keys,
            [
                ("blocking-in-async", "src/classes.ts#Users.load"),
                ("blocking-in-async", "src/classes.ts#Orders.load"),
                ("semantic-clone", "src/classes.ts#Tsv.render"),
                ("semantic-clone", "src/classes.ts#Ssv.render"),
            ]
        );
    }
}
