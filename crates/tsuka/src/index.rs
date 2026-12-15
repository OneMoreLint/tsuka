use std::collections::{BTreeMap, BTreeSet};

use tsuka_semantic::facts::{
    Call, Class, FileFacts, Function, ImportBinding, Interface, Location, NullCleanup, ProgramFacts, Ref, RefKind,
    SymbolKey,
};

pub struct Index<'a> {
    pub facts: &'a ProgramFacts,
    pub functions: BTreeMap<&'a SymbolKey, &'a Function>,
    pub classes: BTreeMap<&'a SymbolKey, &'a Class>,
    pub interfaces: BTreeMap<&'a SymbolKey, &'a Interface>,
    tests: BTreeSet<&'a str>,
    calls: BTreeMap<&'a SymbolKey, Vec<&'a Call>>,
    refs: BTreeMap<&'a SymbolKey, Vec<&'a Ref>>,
    null_cleanups: BTreeMap<&'a SymbolKey, Vec<&'a NullCleanup>>,
    import_bindings: BTreeMap<&'a SymbolKey, Vec<&'a ImportBinding>>,
    structural_reads: BTreeSet<&'a str>,
    whole_reads: BTreeSet<&'a SymbolKey>,
    name_compares: BTreeSet<&'a str>,
}

impl<'a> Index<'a> {
    pub fn new(facts: &'a ProgramFacts) -> Self {
        let mut index = Index {
            facts,
            functions: BTreeMap::new(),
            classes: BTreeMap::new(),
            interfaces: BTreeMap::new(),
            tests: BTreeSet::new(),
            calls: BTreeMap::new(),
            refs: BTreeMap::new(),
            null_cleanups: BTreeMap::new(),
            import_bindings: BTreeMap::new(),
            structural_reads: BTreeSet::new(),
            whole_reads: BTreeSet::new(),
            name_compares: BTreeSet::new(),
        };
        for file in &facts.files {
            index.functions.extend(file.functions.iter().map(|function| (&function.key, function)));
            index.classes.extend(file.classes.iter().map(|class| (&class.key, class)));
            index.interfaces.extend(file.interfaces.iter().map(|interface| (&interface.key, interface)));
            if file.test || file.support {
                index.tests.insert(&file.path);
            }
            for call in &file.calls {
                index.calls.entry(&call.callee).or_default().push(call);
            }
            for reference in &file.refs {
                index.refs.entry(&reference.to).or_default().push(reference);
            }
            for cleanup in &file.null_cleanups {
                index.null_cleanups.entry(&cleanup.param).or_default().push(cleanup);
            }
            for binding in &file.import_bindings {
                index.import_bindings.entry(&binding.target).or_default().push(binding);
            }
            index.structural_reads.extend(file.structural_reads.iter().map(String::as_str));
            index.whole_reads.extend(&file.whole_reads);
            index.name_compares.extend(file.name_compares.iter().map(String::as_str));
        }
        index
    }

    /// Files that are not tests, support code or generated code.
    pub fn production_files(&self) -> impl Iterator<Item = &'a FileFacts> + use<'a> {
        self.facts.files.iter().filter(|file| !file.test && !file.support && !file.generated)
    }

    pub fn calls_of(&self, key: &SymbolKey) -> &[&'a Call] {
        self.calls.get(key).map_or(&[], Vec::as_slice)
    }

    pub fn refs_of(&self, key: &SymbolKey) -> &[&'a Ref] {
        self.refs.get(key).map_or(&[], Vec::as_slice)
    }

    pub fn null_cleanups_of(&self, key: &SymbolKey) -> &[&'a NullCleanup] {
        self.null_cleanups.get(key).map_or(&[], Vec::as_slice)
    }

    pub fn import_bindings_of(&self, key: &SymbolKey) -> &[&'a ImportBinding] {
        self.import_bindings.get(key).map_or(&[], Vec::as_slice)
    }

    pub fn in_test(&self, at: &Location) -> bool {
        self.tests.contains(at.file.as_str())
    }

    pub fn is_public(&self, key: &SymbolKey) -> bool {
        self.facts.public.contains(key)
    }

    pub fn used_as_value(&self, key: &SymbolKey) -> bool {
        self.refs_of(key).iter().any(|reference| reference.kind == RefKind::Read)
    }

    /// Whether code may read the property `name` without naming a particular class member.
    pub fn read_structurally(&self, name: &str) -> bool {
        self.structural_reads.contains(name)
    }

    pub fn read_whole(&self, class: &SymbolKey) -> bool {
        self.whole_reads.contains(class)
    }

    pub fn name_compared(&self, name: &str) -> bool {
        self.name_compares.contains(name)
    }

    /// Walks `start` and its project `extends` chain up to 32 classes deep.
    pub fn ancestors(&self, start: &SymbolKey) -> impl Iterator<Item = &'a Class> + use<'_, 'a> {
        std::iter::successors(self.classes.get(start).copied(), |class| {
            class.extends.as_ref().and_then(|base| self.classes.get(base).copied())
        })
        .take(32)
    }
}
