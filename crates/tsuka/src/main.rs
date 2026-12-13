mod baseline;
mod config;

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: tsuka check [<project>] [--format text|json|sarif] [--color auto|always|never]
                   [--profile <profile>] [--only <rule>,...] [--ignore <rule>,...]
                   [--baseline <file>] [--write-baseline <file>]
       tsuka --help | --version

Checks the TypeScript project whose tsconfig.json is in <project>, the current
directory by default.";

enum Format {
    Text,
    Json,
    Sarif,
}

enum Color {
    Auto,
    Always,
    Never,
}

impl Color {
    fn enabled(self) -> bool {
        match self {
            Color::Always => true,
            Color::Never => false,
            Color::Auto => {
                std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
            }
        }
    }
}

struct Command {
    root: Option<PathBuf>,
    format: Format,
    color: Color,
    selection: config::Selection,
    baseline: Option<PathBuf>,
    write_baseline: Option<PathBuf>,
}

fn main() -> ExitCode {
    let command = match parse(std::env::args().skip(1)) {
        Ok(Some(command)) => command,
        Ok(None) => return ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tsuka: {error}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(command) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("tsuka: {error}");
            ExitCode::from(2)
        }
    }
}

fn run(command: Command) -> Result<ExitCode, String> {
    let root = command.root.as_deref().unwrap_or(Path::new("."));
    let config = config::Config::load(root)?;
    let options = tsuka::Options {
        rules: config.select(&command.selection)?,
        exclude_paths: config.exclude_paths.clone(),
        ..tsuka::Options::default()
    };
    let mut outcome = tsuka::check(root, &options).map_err(|error| error.to_string())?;
    if let Some(path) = &command.write_baseline {
        baseline::write(path, &outcome.findings)?;
        let count = outcome.findings.len();
        eprintln!("tsuka: wrote {count} {} to {}", if count == 1 { "finding" } else { "findings" }, path.display());
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(path) = &command.baseline {
        baseline::hide(&mut outcome, &baseline::read(path)?);
    }
    let output = match command.format {
        Format::Text => tsuka::report::pretty(root, &outcome, command.color.enabled()),
        Format::Json => tsuka::report::json(&outcome),
        Format::Sarif => tsuka::report::sarif(&outcome),
    };
    // A reader that stops early, such as `tsuka check | head`, closes the pipe; that is not an error.
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = stdout.write_all(output.as_bytes()).and_then(|()| stdout.flush())
        && error.kind() != std::io::ErrorKind::BrokenPipe
    {
        return Err(error.to_string());
    }
    Ok(ExitCode::from(u8::from(!outcome.findings.is_empty())))
}

fn help() -> String {
    let mut text = format!("{USAGE}\n\nprofiles (default: all):\n");
    for profile in tsuka::Profile::ALL {
        text += &format!("  {:<14} {}\n", profile.name(), profile.description());
    }
    text += &format!("  {:<14} every rule\n\nrules:\n", "all");
    for rule in tsuka::RULES {
        text += &format!("  {:<25} {:<14} {}\n", rule.name, rule.profile.name(), rule.summary);
    }
    text += &format!(
        "\nconfig:     {} in <project> (profile, only, ignore, exclude_paths, [rules.<rule>] enabled)
suppress:   // tsuka-ignore[<rule>]: <reason>       (this line after code, or the next line of code)
            // tsuka-ignore-file[<rule>]: <reason>  (the whole file)
exit codes: 0 no findings, 1 findings, 2 error",
        config::CONFIG_FILE
    );
    text
}

/// Reads the arguments after the program name. `Ok(None)` means help or the version was printed.
fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Command>, String> {
    let mut args = args.into_iter();
    match args.next().as_deref() {
        Some("-h" | "--help") => {
            println!("{}", help());
            return Ok(None);
        }
        Some("-V" | "--version") => {
            println!("tsuka {}", env!("CARGO_PKG_VERSION"));
            return Ok(None);
        }
        Some("check") => {}
        Some(other) => return Err(format!("unknown command `{other}`")),
        None => return Err("no command".to_owned()),
    }
    let mut command = Command {
        root: None,
        format: Format::Text,
        color: Color::Auto,
        selection: config::Selection::default(),
        baseline: None,
        write_baseline: None,
    };
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with('-') => (flag, Some(value)),
            _ => (arg.as_str(), None),
        };
        let mut value =
            || inline.map(str::to_owned).or_else(|| args.next()).ok_or_else(|| format!("`{flag}` needs a value"));
        let rules = |list: &mut Option<Vec<String>>, value: String| {
            list.get_or_insert_default()
                .extend(value.split(',').map(str::trim).filter(|rule| !rule.is_empty()).map(str::to_owned));
        };
        match flag {
            "--format" => {
                command.format = match value()?.as_str() {
                    "text" => Format::Text,
                    "json" => Format::Json,
                    "sarif" => Format::Sarif,
                    other => return Err(format!("unknown format `{other}`")),
                };
            }
            "--color" => {
                command.color = match value()?.as_str() {
                    "auto" => Color::Auto,
                    "always" => Color::Always,
                    "never" => Color::Never,
                    other => return Err(format!("unknown color mode `{other}`")),
                };
            }
            "--profile" => command.selection.profile = Some(value()?),
            "--only" => rules(&mut command.selection.only, value()?),
            "--ignore" => rules(&mut command.selection.ignore, value()?),
            "--baseline" => command.baseline = Some(PathBuf::from(value()?)),
            "--write-baseline" => command.write_baseline = Some(PathBuf::from(value()?)),
            _ if flag.starts_with('-') => return Err(format!("unknown option `{flag}`")),
            _ if command.root.is_none() => command.root = Some(PathBuf::from(flag)),
            _ => return Err(format!("unexpected argument `{flag}`")),
        }
    }
    Ok(Some(command))
}
