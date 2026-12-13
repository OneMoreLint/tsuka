mod entry;
mod extract;
pub mod facts;

use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex};

use tsrs_ast::SourceFile;
use tsrs_compiler::{Program, ProgramOptions, new_compiler_host, new_program};
use tsrs_core::context::Context;
use tsrs_core::{CompilerOptions, P, tspath};
use tsrs_tsoptions::{ParseConfigHost, get_parsed_command_line_of_config_file};
use tsrs_vfs::{FS, bundled, osvfs};

use crate::facts::ProgramFacts;

#[derive(Debug)]
pub enum Error {
    Io { path: String, source: std::io::Error },
    Manifest { path: String, source: serde_json::Error },
    TsConfig { path: String, message: String },
    NoSourceFiles { path: String },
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
            Self::Compiler(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Manifest { source, .. } => Some(source),
            Self::TsConfig { .. } | Self::NoSourceFiles { .. } | Self::Compiler(_) => None,
        }
    }
}

pub struct Options {
    /// The number of checkers; `None` lets tsrs choose.
    pub checkers: Option<usize>,
}

/// Reads the project whose `tsconfig.json` is in `root` and describes it as facts.
pub fn analyze(root: &Path, options: &Options) -> Result<ProgramFacts, Error> {
    let canonical =
        std::fs::canonicalize(root).map_err(|source| Error::Io { path: root.display().to_string(), source })?;
    let root = normalize_fs_path(&canonical);
    let program = load(&root, options)?;
    let ctx = Context::default();
    let files: Vec<P<SourceFile>> =
        program.source_files().iter().copied().filter(|file| is_own_source(&root, *file)).collect();
    if files.is_empty() {
        return Err(Error::NoSourceFiles { path: tspath::combine_paths(&root, &["tsconfig.json"]) });
    }

    let collected = Mutex::new(Vec::with_capacity(files.len()));
    let pooled = program.for_each_checker_group(&ctx, &files, |checker, _, file| {
        let facts = extract::file_facts(&root, checker, file);
        collected.lock().unwrap().push(facts);
    });
    if !pooled {
        return Err(Error::Compiler("tsrs created the program without a checker pool".into()));
    }
    let mut files_facts = collected.into_inner().unwrap();
    files_facts.sort_by(|a, b| a.path.cmp(&b.path));

    let public = entry::public_declarations(&root, program, &ctx, &files)?;
    Ok(ProgramFacts { files: files_facts, public, fake_timers_everywhere: fake_timers_everywhere(&root) })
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

fn load(root: &str, options: &Options) -> Result<&'static Program, Error> {
    let fs: Arc<dyn FS> = Arc::new(bundled::wrap_fs(osvfs::fs()));
    let host = ConfigHost { cwd: root.to_string(), fs: Arc::clone(&fs) };
    let tsconfig = tspath::combine_paths(root, &["tsconfig.json"]);
    let overrides = CompilerOptions {
        checkers: options.checkers.map(|checkers| i64::try_from(checkers).unwrap_or(i64::MAX)),
        ..CompilerOptions::default()
    };
    let (config, errors) = get_parsed_command_line_of_config_file(&tsconfig, Some(&overrides), None, &host, None);
    let Some(config) = config else {
        let message = errors.first().map_or("cannot be read", |error| error.message_text()).to_owned();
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

fn is_own_source(root: &str, file: P<SourceFile>) -> bool {
    let name = file.file_name();
    let under_root =
        if root == "/" { name.starts_with('/') } else { name.strip_prefix(root).is_some_and(|r| r.starts_with('/')) };
    !file.is_declaration_file() && under_root && !name.contains("/node_modules/")
}

fn relative(root: &str, file_name: &str) -> String {
    let rel = if root == "/" {
        file_name.strip_prefix('/')
    } else {
        file_name.strip_prefix(root).and_then(|rest| rest.strip_prefix('/'))
    };
    rel.unwrap_or(file_name).to_string()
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
    }
}
