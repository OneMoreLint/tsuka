mod entry;
mod extract;
pub mod facts;
mod overlay;

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex, Once, PoisonError};

use tsrs_ast::{Diagnostic, SourceFile};
use tsrs_compiler::{Program, ProgramOptions, new_compiler_host, new_program};
use tsrs_core::context::Context;
use tsrs_core::{CompilerOptions, P, tspath};
use tsrs_tsoptions::{ParseConfigHost, get_parsed_command_line_of_config_file};
use tsrs_vfs::{FS, bundled, osvfs};

use crate::facts::{Location, ProgramFacts, TypeError};

#[derive(Debug)]
pub enum Error {
    Io { path: String, source: std::io::Error },
    Manifest { path: String, source: serde_json::Error },
    TsConfig { path: String, message: String },
    NoSourceFiles { path: String },
    Thread(std::io::Error),
    Compiler(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{path}: {source}"),
            Self::Manifest { path, source } => write!(f, "{path}: {source}"),
            Self::TsConfig { path, message } => write!(f, "{path}: {message}"),
            Self::NoSourceFiles { path } => write!(
                f,
                "{path} includes no source files; if it only references other projects, run tsuka on each of them"
            ),
            Self::Thread(source) => write!(f, "cannot start the analysis thread: {source}"),
            Self::Compiler(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Manifest { source, .. } => Some(source),
            Self::Thread(source) => Some(source),
            Self::TsConfig { .. } | Self::NoSourceFiles { .. } | Self::Compiler(_) => None,
        }
    }
}

pub struct Options {
    /// The number of checkers; `None` lets tsrs choose.
    pub checkers: Option<usize>,
}

/// The stack that the `tsrs` CLI gives its checkers. They recurse deeply, as does the extraction of facts, and a
/// pool of one checker runs on the calling thread.
const STACK_SIZE: usize = 512 << 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Diagnostics {
    Skip,
    Collect,
}

/// Reads the project whose `tsconfig.json` is in `root` and describes it as facts.
pub fn analyze(root: &Path, options: &Options) -> Result<ProgramFacts, Error> {
    let empty = BTreeMap::new();
    analyze_overlay(root, options, &empty)
}

/// Reads the project with in-memory file overrides (`Some(text)` replaces a file, `None` hides it) and describes it
/// as facts.
pub fn analyze_overlay(
    root: &Path,
    options: &Options,
    overlay: &BTreeMap<String, Option<String>>,
) -> Result<ProgramFacts, Error> {
    run_on_worker(|| analyze_here(root, options, overlay, Diagnostics::Skip).map(|(facts, _)| facts))
}

/// Reads the project from disk, returning both extracted facts and TypeScript compiler errors for the project's own
/// source files.
pub fn analyze_with_diagnostics(root: &Path, options: &Options) -> Result<(ProgramFacts, Vec<TypeError>), Error> {
    let empty = BTreeMap::new();
    analyze_overlay_with_diagnostics(root, options, &empty)
}

/// Reads the project with in-memory file overrides, returning both extracted facts and TypeScript compiler errors for
/// the project's own source files.
pub fn analyze_overlay_with_diagnostics(
    root: &Path,
    options: &Options,
    overlay: &BTreeMap<String, Option<String>>,
) -> Result<(ProgramFacts, Vec<TypeError>), Error> {
    run_on_worker(|| analyze_here(root, options, overlay, Diagnostics::Collect))
}

/// Checks the project with in-memory file overrides and returns TypeScript compiler errors for the project's own
/// source files without extracting lint facts.
pub fn diagnose(
    root: &Path,
    options: &Options,
    overlay: &BTreeMap<String, Option<String>>,
) -> Result<Vec<TypeError>, Error> {
    run_on_worker(|| diagnose_here(root, options, overlay))
}

fn run_on_worker<T: Send>(job: impl FnOnce() -> Result<T, Error> + Send) -> Result<T, Error> {
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("tsuka".into())
            .stack_size(STACK_SIZE)
            .spawn_scoped(scope, job)
            .map_err(Error::Thread)?;
        worker.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

fn analyze_here(
    root: &Path,
    options: &Options,
    overlay: &BTreeMap<String, Option<String>>,
    diagnostics: Diagnostics,
) -> Result<(ProgramFacts, Vec<TypeError>), Error> {
    let loaded = load_own_files(root, options, overlay)?;
    let surface = entry::public_declarations(&loaded.root, loaded.program, &loaded.ctx, &loaded.files)?;
    let collected = Mutex::new(Vec::with_capacity(loaded.files.len()));
    let errors = Mutex::new(Vec::new());
    run_checkers(&loaded, |checker, file| {
        let facts = extract::file_facts(&loaded.root, checker, file, &surface.public);
        collected.lock().unwrap_or_else(PoisonError::into_inner).push(facts);
        if diagnostics == Diagnostics::Collect {
            let file_errors = collect_file_errors(&loaded.root, loaded.program, &loaded.ctx, checker, file);
            if !file_errors.is_empty() {
                errors.lock().unwrap_or_else(PoisonError::into_inner).extend(file_errors);
            }
        }
    })?;
    let mut files_facts = collected.into_inner().unwrap_or_else(PoisonError::into_inner);
    files_facts.sort_by(|a, b| a.path.cmp(&b.path));
    let type_errors = finish_errors(errors);
    Ok((
        ProgramFacts {
            files: files_facts,
            public: surface.public,
            fake_timers_everywhere: fake_timers_everywhere(&loaded.root),
            cli_only_packages: surface.cli_only_packages,
        },
        type_errors,
    ))
}

fn diagnose_here(
    root: &Path,
    options: &Options,
    overlay: &BTreeMap<String, Option<String>>,
) -> Result<Vec<TypeError>, Error> {
    let loaded = load_own_files(root, options, overlay)?;
    let errors = Mutex::new(Vec::new());
    run_checkers(&loaded, |checker, file| {
        let file_errors = collect_file_errors(&loaded.root, loaded.program, &loaded.ctx, checker, file);
        if !file_errors.is_empty() {
            errors.lock().unwrap_or_else(PoisonError::into_inner).extend(file_errors);
        }
    })?;
    Ok(finish_errors(errors))
}

fn run_checkers(
    loaded: &LoadedProgram,
    visit: impl Fn(&mut tsrs_checker::Checker, P<SourceFile>) + Sync,
) -> Result<(), Error> {
    let pooled = loaded.program.for_each_checker_group(&loaded.ctx, &loaded.files, |checker, _, file| {
        visit(checker, file);
    });
    if !pooled {
        return Err(Error::Compiler("tsrs created the program without a checker pool".into()));
    }
    Ok(())
}

fn finish_errors(errors: Mutex<Vec<TypeError>>) -> Vec<TypeError> {
    let mut type_errors = errors.into_inner().unwrap_or_else(PoisonError::into_inner);
    type_errors.sort();
    type_errors.dedup();
    type_errors
}

struct LoadedProgram {
    root: String,
    program: &'static Program,
    ctx: Context,
    files: Vec<P<SourceFile>>,
}

fn load_own_files(
    root: &Path,
    options: &Options,
    overlay: &BTreeMap<String, Option<String>>,
) -> Result<LoadedProgram, Error> {
    let canonical =
        std::fs::canonicalize(root).map_err(|source| Error::Io { path: root.display().to_string(), source })?;
    let root = normalize_fs_path(&canonical);
    let program = load(&root, options, overlay)?;
    let ctx = Context::default();
    let files: Vec<P<SourceFile>> =
        program.source_files().iter().copied().filter(|file| is_own_source(&root, *file)).collect();
    if files.is_empty() {
        return Err(Error::NoSourceFiles { path: tspath::combine_paths(&root, &["tsconfig.json"]) });
    }
    Ok(LoadedProgram { root, program, ctx, files })
}

fn collect_file_errors(
    root: &str,
    program: &'static Program,
    ctx: &Context,
    checker: &mut tsrs_checker::Checker,
    file: P<SourceFile>,
) -> Vec<TypeError> {
    let mut diagnostics = program.get_syntactic_diagnostics(ctx, Some(file));
    diagnostics.extend(program.get_bind_diagnostics(ctx, Some(file)));
    diagnostics.extend(program.get_semantic_diagnostics_with_checker(ctx, checker, file));
    diagnostics.into_iter().filter_map(|diagnostic| to_type_error(root, file, diagnostic)).collect()
}

fn to_type_error(root: &str, fallback: P<SourceFile>, diagnostic: P<Diagnostic>) -> Option<TypeError> {
    if diagnostic.category().name() != "error" {
        return None;
    }
    let file = diagnostic.file().unwrap_or(fallback);
    let start = diagnostic.pos().unwrap_or(0);
    let end = diagnostic.end().unwrap_or(start).max(start);
    let (line, column) = tsrs_scanner::get_ecma_line_and_utf16_character_of_position(&*file, start);
    let (end_line, end_column) = tsrs_scanner::get_ecma_line_and_utf16_character_of_position(&*file, end);
    let at = Location {
        file: relative(root, file.file_name()),
        line: line as u32 + 1,
        column: column + 1,
        end_line: end_line as u32 + 1,
        end_column: end_column + 1,
    };
    Some(TypeError { at, code: diagnostic.code(), message: diagnostic.localize() })
}

/// Whether the Jest configuration, in `package.json` or a `jest.config` file, turns fake timers on for every test.
fn fake_timers_everywhere(root: &str) -> bool {
    let in_manifest = std::fs::read_to_string(format!("{root}/package.json"))
        .ok()
        .and_then(|manifest| serde_json::from_str::<serde_json::Value>(&manifest).ok())
        .and_then(|manifest| manifest.get("jest").map(|jest| jest.to_string()));
    let configs = ["js", "ts", "mjs", "cjs", "json"]
        .into_iter()
        .filter_map(|extension| std::fs::read_to_string(format!("{root}/jest.config.{extension}")).ok());
    in_manifest.into_iter().chain(configs).any(|config| {
        let config: String = config.chars().filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\'')).collect();
        ["enableGlobally:true", "timers:fake", "timers:modern"].iter().any(|setting| config.contains(setting))
    })
}

/// Stands in for a missing `tsconfig.json`, so a project without one is checked as `tsc` checks a strict bundler project.
const DEFAULT_TSCONFIG: &str = r#"{
  "compilerOptions": {
    "strict": true,
    "target": "esnext",
    "module": "esnext",
    "moduleResolution": "bundler",
    "allowImportingTsExtensions": true,
    "noEmit": true
  },
  "include": ["**/*.ts", "**/*.tsx", "**/*.mts", "**/*.cts"],
  "exclude": ["node_modules", "dist", "build"]
}"#;

struct ConfigHost {
    cwd: String,
    fs: Arc<dyn FS>,
}

impl ParseConfigHost for ConfigHost {
    fn fs(&self) -> &dyn FS {
        &*self.fs
    }
    fn get_current_directory(&self) -> &str {
        &self.cwd
    }
}

fn load(root: &str, options: &Options, overlay: &BTreeMap<String, Option<String>>) -> Result<&'static Program, Error> {
    static TSRS_INIT: Once = Once::new();
    TSRS_INIT.call_once(|| {
        tsrs_core::fast::set_enabled(true);
        tsrs_compiler::enable_lazy_dts();
    });
    let open_fs = |overlay: &BTreeMap<String, Option<String>>| -> Arc<dyn FS> {
        if overlay.is_empty() {
            Arc::new(bundled::wrap_fs(osvfs::fs()))
        } else {
            Arc::new(bundled::wrap_fs(overlay::OverlayFs::new(osvfs::fs(), root, overlay)))
        }
    };
    let tsconfig = tspath::combine_paths(root, &["tsconfig.json"]);
    let mut fs = open_fs(overlay);
    if !fs.file_exists(&tsconfig) {
        let mut with_default = overlay.clone();
        with_default.insert("tsconfig.json".to_owned(), Some(DEFAULT_TSCONFIG.to_owned()));
        fs = open_fs(&with_default);
    }
    let host = ConfigHost { cwd: root.to_string(), fs: Arc::clone(&fs) };
    let overrides = CompilerOptions {
        checkers: options.checkers.map(|checkers| i64::try_from(checkers).unwrap_or(i64::MAX)),
        skip_lib_check: tsrs_core::Tristate::True,
        ..CompilerOptions::default()
    };
    let (config, errors) = get_parsed_command_line_of_config_file(&tsconfig, Some(&overrides), None, &host, None);
    let Some(config) = config else {
        let message = errors.first().map_or_else(|| "cannot be read".to_owned(), |error| error.localize());
        return Err(Error::TsConfig { path: tsconfig, message });
    };
    let compiler_host = new_compiler_host(root, fs, &bundled::default_lib_path(), None, None, None);
    let mut program_options = ProgramOptions::new(P::new(config), compiler_host);
    program_options.use_source_of_project_reference = true;
    new_program(&Context::default(), program_options).map_err(|error| Error::Compiler(error.to_string()))
}

/// Normalizes an OS path (including Windows `\\?\` verbatim prefixes and backslashes) into `tsrs`'s forward-slash
/// representation without a trailing slash (except for `/`).
pub(crate) fn normalize_fs_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.into_owned()
    };
    let normalized = tspath::normalize_path(&stripped);
    if normalized.len() > 1 { normalized.trim_end_matches('/').to_owned() } else { normalized }
}

/// The path of `file_name` relative to `root`, if `file_name` is under `root`.
fn under_root<'a>(root: &str, file_name: &'a str) -> Option<&'a str> {
    let rest = if root == "/" { Some(file_name) } else { file_name.strip_prefix(root) };
    rest?.strip_prefix('/')
}

fn is_own_source(root: &str, file: P<SourceFile>) -> bool {
    !file.is_declaration_file() && is_own_path(root, file.file_name())
}

/// Under `root` and not in a dependency. Only the path below `root` is checked for `node_modules`, so a project
/// that itself sits in a `node_modules` directory still has sources.
fn is_own_path(root: &str, file_name: &str) -> bool {
    under_root(root, file_name).is_some_and(|rel| !rel.split('/').any(|segment| segment == "node_modules"))
}

fn relative(root: &str, file_name: &str) -> String {
    under_root(root, file_name).unwrap_or(file_name).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_fs_path_handles_windows_verbatim_and_unix_root() {
        assert_eq!(normalize_fs_path(Path::new(r"\\?\C:\Users\dev\app\")), "C:/Users/dev/app");
        assert_eq!(normalize_fs_path(Path::new(r"\\?\UNC\server\share\app\")), "//server/share/app");
        assert_eq!(normalize_fs_path(Path::new("/tmp/project/")), "/tmp/project");
        assert_eq!(normalize_fs_path(Path::new("/")), "/");
        assert_eq!(relative("/", "/src/index.ts"), "src/index.ts");
        assert_eq!(relative("C:/Users/dev/app", "C:/Users/dev/app/src/index.ts"), "src/index.ts");
        assert_eq!(relative("/app", "/application/index.ts"), "/application/index.ts");
    }

    #[test]
    fn analyze_survives_a_deeply_nested_expression_with_one_checker() {
        let dir = std::env::temp_dir().join(format!("tsuka-deep-expression-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("tsconfig.json"), r#"{ "include": ["src"] }"#).unwrap();
        let chain = vec![r#""a""#; 20_000].join(" + ");
        std::fs::write(dir.join("src/big.ts"), format!("export const text = {chain};\n")).unwrap();
        let facts = analyze(&dir, &Options { checkers: Some(1) });
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(facts.unwrap().files.len(), 1);
    }

    #[test]
    fn analyze_without_tsconfig_uses_default_include() {
        let dir = std::env::temp_dir().join(format!("tsuka-no-tsconfig-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(dir.join("src/b.mts"), "export const b = 2;\n").unwrap();
        let facts = analyze(&dir, &Options { checkers: Some(1) });
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(facts.unwrap().files.len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_tsconfig_error_carries_the_reason() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("tsuka-bad-tsconfig-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tsconfig = dir.join("tsconfig.json");
        std::fs::write(&tsconfig, "{}").unwrap();
        std::fs::set_permissions(&tsconfig, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root ignores mode bits, so the file stays readable and the premise does not hold.
        let readable = std::fs::read(&tsconfig).is_ok();
        let result = analyze(&dir, &Options { checkers: Some(1) });
        let _ = std::fs::remove_dir_all(&dir);
        if readable {
            return;
        }
        match result {
            Err(Error::TsConfig { message, .. }) => assert!(!message.trim().is_empty()),
            other => panic!("expected Error::TsConfig, got {other:?}"),
        }
    }

    #[test]
    fn is_own_path_looks_for_node_modules_below_the_root_only() {
        assert!(is_own_path("/repo/node_modules/pkg", "/repo/node_modules/pkg/src/index.ts"));
        assert!(is_own_path("/", "/src/index.ts"));
        assert!(!is_own_path("/repo", "/repo/node_modules/dep/index.ts"));
        assert!(!is_own_path("/repo", "/repo/packages/a/node_modules/dep/index.ts"));
        assert!(!is_own_path("/repo", "/repository/src/index.ts"));
    }
}
