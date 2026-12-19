use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use tsrs_ast::{self as ast, Kind, ModifierFlags, SourceFile, Symbol, SymbolFlags};
use tsrs_checker::types::{ObjectFlags, SignatureKind, TypeFlags};
use tsrs_checker::{Checker, Type};
use tsrs_compiler::Program;
use tsrs_core::P;
use tsrs_core::context::Context;
use tsrs_core::tspath;
use tsrs_tsoptions::outputpaths::{ForceEmitPaths, get_output_paths_for};
use tsrs_vfs::FS;

use crate::Error;
use crate::extract::{key_of_declaration, resolve_alias};
use crate::facts::SymbolKey;

const ASSET_EXTENSIONS: &[&str] = &[
    ".json", ".css", ".scss", ".less", ".svg", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".wasm", ".md", ".txt",
    ".html", ".map",
];
const SOURCE_EXTENSIONS: &[&str] = &[".ts", ".tsx", ".mts", ".cts"];
const NON_SOURCE_MODULE_EXTENSIONS: &[&str] = &[".d.ts", ".d.mts", ".d.cts", ".js", ".mjs", ".cjs"];
const EMIT_PREFIXES: &[&str] = &["dist/", "lib/", "build/", "out/"];

const SERVER_DEPS: &[&str] = &[
    "express",
    "fastify",
    "koa",
    "hono",
    "@nestjs/core",
    "next",
    "nuxt",
    "@sveltejs/kit",
    "socket.io",
    "@trpc/server",
    "graphql",
    "apollo-server",
    "@apollo/server",
    "elysia",
];

pub(crate) struct PackageSurface {
    pub(crate) public: BTreeSet<SymbolKey>,
    pub(crate) cli_only_packages: BTreeSet<String>,
}

/// The declarations that code outside the package (or outside a workspace package in a monorepo) can reach through
/// entry points in `package.json`, plus packages that declare `"bin"` without any server/HTTP/realtime dependency.
pub(crate) fn public_declarations(
    root: &str,
    fs: &dyn FS,
    program: &Program,
    ctx: &Context,
    files: &[P<SourceFile>],
) -> Result<PackageSurface, Error> {
    let packages = group_by_package(root, fs, files);
    if packages.is_empty() {
        return Ok(PackageSurface { public: BTreeSet::new(), cli_only_packages: BTreeSet::new() });
    }

    let by_output = files_by_output_path(program, files);
    let mut entries = Vec::new();
    let mut cli_only_packages = BTreeSet::new();
    for (pkg_dir, pkg_files) in &packages {
        let manifest_path = tspath::combine_paths(pkg_dir, &["package.json"]);
        let Some(text) = fs.read_file(&manifest_path) else {
            continue;
        };
        let rel = crate::relative(root, pkg_dir);
        let manifest = match serde_json::from_str::<Value>(&text) {
            Ok(manifest) => manifest,
            // A nested package with a broken manifest, such as a test fixture, publishes nothing.
            Err(_) if !rel.is_empty() => continue,
            Err(source) => return Err(Error::Manifest { path: manifest_path, source }),
        };
        let private = manifest.get("private") == Some(&Value::Bool(true));
        let nested = !rel.is_empty();
        if is_cli_only_manifest(&manifest) {
            cli_only_packages.insert(rel);
        }
        if nested && private {
            continue;
        }
        collect_package_entries(pkg_dir, &manifest, private, pkg_files, &by_output, &mut entries);
    }

    if entries.is_empty() {
        return Ok(PackageSurface { public: BTreeSet::new(), cli_only_packages });
    }

    let mut checker = program.get_type_checker(ctx);
    let mut public = BTreeSet::new();
    let mut exported = Vec::new();
    let mut visited: BTreeSet<&'static str> = BTreeSet::new();
    for file in entries {
        if visited.insert(file.get().file_name())
            && let Some(module) = file.symbol()
        {
            collect_exports(root, &mut checker, module, &mut visited, &mut public, &mut exported);
        }
    }
    let mut exposure = Exposure {
        root,
        checker: &mut checker,
        public: &mut public,
        walked: BTreeSet::new(),
        members_walked: BTreeSet::new(),
        pending: Vec::new(),
    };
    exposure.run(exported);
    Ok(PackageSurface { public, cli_only_packages })
}

fn is_cli_only_manifest(manifest: &Value) -> bool {
    if manifest.get("bin").is_none() {
        return false;
    }
    let has_server_dep = ["dependencies", "peerDependencies", "optionalDependencies"].iter().any(|section| {
        manifest
            .get(*section)
            .and_then(Value::as_object)
            .is_some_and(|deps| deps.keys().any(|dep| SERVER_DEPS.contains(&dep.as_str())))
    });
    !has_server_dep
}

/// Groups each source file under the nearest ancestor directory (up to `root`) that contains a `package.json`.
fn group_by_package(root: &str, fs: &dyn FS, files: &[P<SourceFile>]) -> BTreeMap<String, Vec<P<SourceFile>>> {
    let mut package_of_dir: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut packages: BTreeMap<String, Vec<P<SourceFile>>> = BTreeMap::new();
    for &file in files {
        let dir = tspath::get_directory_path(file.file_name());
        if dir == file.file_name() {
            continue;
        }
        if let Some(package) = nearest_package(root, fs, &dir, &mut package_of_dir) {
            packages.entry(package).or_default().push(file);
        }
    }
    packages
}

/// The nearest directory from `dir` up to `root` that holds a `package.json`, caching every visited ancestor.
fn nearest_package(root: &str, fs: &dyn FS, dir: &str, cache: &mut BTreeMap<String, Option<String>>) -> Option<String> {
    if let Some(cached) = cache.get(dir) {
        return cached.clone();
    }
    let mut visited = Vec::new();
    let mut cur = dir.to_owned();
    let found = loop {
        let Some(at_root) = crate::under_root(root, &cur).map(str::is_empty) else {
            break None;
        };
        if let Some(cached) = cache.get(&cur) {
            break cached.clone();
        }
        let manifest = tspath::combine_paths(&cur, &["package.json"]);
        visited.push(cur.clone());
        if fs.file_exists(&manifest) {
            break Some(cur);
        }
        if at_root {
            break None;
        }
        let parent = tspath::get_directory_path(&cur);
        if parent == cur {
            break None;
        }
        cur = parent;
    };
    for ancestor in visited {
        cache.insert(ancestor, found.clone());
    }
    found
}

fn collect_package_entries(
    pkg_dir: &str,
    manifest: &Value,
    private: bool,
    pkg_files: &[P<SourceFile>],
    by_output: &BTreeMap<String, P<SourceFile>>,
    entries: &mut Vec<P<SourceFile>>,
) {
    let mut groups: Vec<Vec<&str>> = Vec::new();
    let mut root_group = Vec::new();
    for field in ["main", "module", "types", "typings"] {
        if let Some(value) = manifest.get(field) {
            collect_strings(value, &mut root_group);
        }
    }
    if !root_group.is_empty() {
        groups.push(root_group);
    }
    if let Some(exports) = manifest.get("exports") {
        collect_export_groups(exports, &mut groups);
    }

    // `bin` targets are CLI executables rather than library API surfaces: resolve matching source files if any,
    // without treating a JS wrapper shim as an unknown library export surface.
    if let Some(bin) = manifest.get("bin") {
        let mut bins = Vec::new();
        collect_strings(bin, &mut bins);
        for specifier in bins {
            if !specifier.contains('*')
                && let Some(file) = resolve_entry(pkg_dir, specifier, by_output)
            {
                entries.push(file);
            }
        }
    }

    for group in &groups {
        let code: Vec<&str> = group.iter().copied().filter(|s| is_code_specifier(s)).collect();
        if code.is_empty() {
            continue;
        }
        let mut has_pattern = false;
        let mut matched = Vec::new();
        for specifier in code {
            if specifier.contains('*') {
                has_pattern = true;
            } else if let Some(file) = resolve_entry(pkg_dir, specifier, by_output) {
                matched.push(file);
            }
        }
        if !matched.is_empty() && !has_pattern {
            entries.extend(matched);
        } else if !private || has_pattern {
            entries.extend(pkg_files.iter().copied());
            return;
        }
    }
}

/// One group for each subpath of a subpath map (`{ ".": ..., "./utils": ... }`), or one for the whole field.
fn collect_export_groups<'a>(exports: &'a Value, groups: &mut Vec<Vec<&'a str>>) {
    let subpaths: Vec<&'a Value> = match exports {
        Value::Object(map) if map.keys().any(|key| key.starts_with('.')) => map.values().collect(),
        _ => vec![exports],
    };
    for value in subpaths {
        let mut group = Vec::new();
        collect_strings(value, &mut group);
        if !group.is_empty() {
            groups.push(group);
        }
    }
}

fn is_code_specifier(specifier: &str) -> bool {
    let bytes = specifier.as_bytes();
    !ASSET_EXTENSIONS.iter().any(|ext| {
        bytes
            .len()
            .checked_sub(ext.len())
            .and_then(|start| bytes.get(start..))
            .is_some_and(|tail| tail.eq_ignore_ascii_case(ext.as_bytes()))
    })
}

fn resolve_entry(pkg_dir: &str, specifier: &str, by_output: &BTreeMap<String, P<SourceFile>>) -> Option<P<SourceFile>> {
    let path = tspath::normalize_path(&tspath::combine_paths(pkg_dir, &[specifier]));
    if let Some(&file) = by_output.get(&path).or_else(|| by_output.get(&format!("{path}.js"))) {
        return Some(file);
    }
    let rel = specifier.strip_prefix("./").unwrap_or(specifier);
    let stem = strip_module_extension(rel);
    let try_stem = |candidate: &str| {
        SOURCE_EXTENSIONS.iter().find_map(|ext| {
            let file_rel = format!("{candidate}{ext}");
            let full = tspath::normalize_path(&tspath::combine_paths(pkg_dir, &[&file_rel]));
            by_output.get(&full).copied()
        })
    };
    if let Some(file) = try_stem(stem) {
        return Some(file);
    }
    for prefix in EMIT_PREFIXES {
        if let Some(rest) = stem.strip_prefix(prefix)
            && let Some(file) = try_stem(&format!("src/{rest}")).or_else(|| try_stem(rest))
        {
            return Some(file);
        }
    }
    if !stem.contains('/') {
        return try_stem(&format!("src/{stem}"));
    }
    None
}

fn strip_module_extension(path: &str) -> &str {
    NON_SOURCE_MODULE_EXTENSIONS
        .iter()
        .chain(SOURCE_EXTENSIONS)
        .find_map(|extension| path.strip_suffix(extension))
        .unwrap_or(path)
}

fn collect_strings<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => out.push(text.as_str()),
        Value::Object(map) => map.values().for_each(|value| collect_strings(value, out)),
        Value::Array(items) => items.iter().for_each(|value| collect_strings(value, out)),
        _ => {}
    }
}

/// Each source file under its own path and the paths of the JavaScript and declarations emitted for it.
fn files_by_output_path(program: &Program, files: &[P<SourceFile>]) -> BTreeMap<String, P<SourceFile>> {
    let options = program.options();
    let mut by_path = BTreeMap::new();
    for &file in files {
        let outputs = get_output_paths_for(
            file,
            &options,
            program,
            ForceEmitPaths { dts: true, js: true, declaration_map: false },
        );
        for path in [file.file_name(), outputs.js_file_path(), outputs.declaration_file_path()] {
            if !path.is_empty() {
                by_path.insert(tspath::normalize_path(path), file);
            }
        }
    }
    by_path
}

/// Adds what `module` exports to `public`, with the exports of the modules and namespaces it exports in turn.
fn collect_exports(
    root: &str,
    checker: &mut Checker,
    module: P<Symbol>,
    visited: &mut BTreeSet<&'static str>,
    public: &mut BTreeSet<SymbolKey>,
    exported: &mut Vec<P<Symbol>>,
) {
    for export in checker.get_exports_of_module_exported(module) {
        let target = resolve_alias(checker, export);
        let Some(&declaration) = target.declarations().first() else {
            continue;
        };
        if declaration.kind() == Kind::SourceFile {
            if visited.insert(declaration.as_source_file_p().get().file_name()) {
                collect_exports(root, checker, target, visited, public, exported);
            }
        } else if let Some(key) = key_of_declaration(root, declaration)
            && public.insert(key)
        {
            exported.push(target);
            if target.flags().intersects(SymbolFlags::NamespaceModule | SymbolFlags::ValueModule) {
                collect_exports(root, checker, target, visited, public, exported);
            }
        }
    }
}

/// The project declarations that code outside the package receives through the types of what it exports:
/// `export interface Client { rci: Rci }` hands out `Rci`, and every public member of it, though nothing exports
/// `Rci` by name. A parameter type is what outside code passes in, so it is not handed out, but a callback
/// parameter's own parameters are.
struct Exposure<'a> {
    root: &'a str,
    checker: &'a mut Checker,
    public: &'a mut BTreeSet<SymbolKey>,
    /// Each type with whether outside code receives it (`true`) or passes it in.
    walked: BTreeSet<(P<Type>, bool)>,
    /// The project types whose members were walked, once each and for each direction: as an instance type, or as
    /// the anonymous type of a class's constructor or a function. Each instantiation of a generic type still has
    /// its arguments walked.
    members_walked: BTreeSet<(P<Symbol>, bool, bool)>,
    pending: Vec<(P<Type>, bool)>,
}

impl Exposure<'_> {
    fn run(&mut self, exported: Vec<P<Symbol>>) {
        for symbol in exported {
            let flags = symbol.flags();
            if flags.intersects(SymbolFlags::Class | SymbolFlags::Interface | SymbolFlags::TypeAlias) {
                let declared = self.checker.get_declared_type_of_symbol_exported(symbol);
                self.pending.push((declared, true));
            }
            if flags.intersects(SymbolFlags::Value) {
                let value = self.checker.get_type_of_symbol_exported(symbol);
                self.pending.push((value, true));
            }
        }
        while let Some((t, out)) = self.pending.pop() {
            self.walk(t, out);
        }
    }

    fn walk(&mut self, t: P<Type>, out: bool) {
        if !self.walked.insert((t, out)) {
            return;
        }
        if t.flags().intersects(TypeFlags::UnionOrIntersection) {
            self.pending.extend(t.types().iter().map(|&part| (part, out)));
            return;
        }
        if !t.flags().contains(TypeFlags::Object) {
            return;
        }
        if t.object_flags().contains(ObjectFlags::Reference) {
            let arguments = self.checker.get_type_arguments_exported(t);
            self.pending.extend(arguments.iter().map(|&argument| (argument, out)));
        }
        // A lib type such as `Promise<Rci>` hands out its type arguments, not its own members.
        let Some(symbol) = t.symbol() else {
            return;
        };
        let Some(key) =
            symbol.declarations().first().and_then(|&declaration| key_of_declaration(self.root, declaration))
        else {
            return;
        };
        if out {
            self.public.insert(key);
        }
        if !self.members_walked.insert((symbol, t.object_flags().contains(ObjectFlags::Anonymous), out)) {
            return;
        }
        for &property in self.checker.get_properties_of_type_exported(t) {
            let hidden = property.declarations().first().is_some_and(|&declaration| {
                ast::has_syntactic_modifier(declaration, ModifierFlags::Private | ModifierFlags::Protected)
                    || declaration.name().is_some_and(|name| name.kind() == Kind::PrivateIdentifier)
            });
            if !hidden {
                let property_type = self.checker.get_type_of_symbol_exported(property);
                self.pending.push((property_type, out));
            }
        }
        for kind in [SignatureKind::Call, SignatureKind::Construct] {
            for &signature in self.checker.get_signatures_of_type_exported(t, kind) {
                for &parameter in signature.parameters() {
                    let parameter_type = self.checker.get_type_of_symbol_exported(parameter);
                    self.pending.push((parameter_type, !out));
                }
                let returned = self.checker.get_return_type_of_signature(signature);
                self.pending.push((returned, out));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::TempDir;
    use crate::{Error, Options, analyze};

    #[test]
    fn only_a_broken_root_manifest_stops_the_analysis() {
        let dir = TempDir::new("broken-manifests");
        let fixture = dir.path().join("tests/fixtures/broken");
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(&fixture).unwrap();
        std::fs::write(dir.path().join("tsconfig.json"), "{}").unwrap();
        std::fs::write(dir.path().join("package.json"), r#"{ "main": "src/index.ts" }"#).unwrap();
        std::fs::write(dir.path().join("src/index.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(fixture.join("package.json"), "{ broken").unwrap();
        std::fs::write(fixture.join("index.ts"), "export const b = 2;\n").unwrap();
        let facts = analyze(dir.path(), &Options { checkers: Some(1) }).unwrap();
        let public: Vec<_> = facts.public.iter().map(|key| key.name.as_ref()).collect();
        assert_eq!(public, ["a"]);

        std::fs::write(dir.path().join("package.json"), "{ broken").unwrap();
        let result = analyze(dir.path(), &Options { checkers: Some(1) });
        assert!(matches!(result, Err(Error::Manifest { .. })), "{result:?}");
    }
}
