use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str =
    "usage: tsuka check [<project>] [--format text|json] [--color auto|always|never] [--ignore <rule>[,<rule>...]]
       tsuka --help | --version

Checks the TypeScript project whose tsconfig.json is in <project>, the current
directory by default. Exits with 1 when there are findings.";

enum Format {
    Text,
    Json,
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
    options: tsuka::Options,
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
    let root = command.root.as_deref().unwrap_or(Path::new("."));
    match tsuka::check(root, &command.options) {
        Ok(findings) => {
            let output = match command.format {
                Format::Text => tsuka::report::pretty(root, &findings, command.color.enabled()),
                Format::Json => tsuka::report::json(&findings),
            };
            // A reader that stops early, such as `tsuka check | head`, closes the pipe; that is not an error.
            let mut stdout = std::io::stdout().lock();
            if let Err(error) = stdout.write_all(output.as_bytes()).and_then(|()| stdout.flush())
                && error.kind() != std::io::ErrorKind::BrokenPipe
            {
                eprintln!("tsuka: {error}");
                return ExitCode::from(2);
            }
            ExitCode::from(u8::from(!findings.is_empty()))
        }
        Err(error) => {
            eprintln!("tsuka: {error}");
            ExitCode::from(2)
        }
    }
}

/// Reads the arguments after the program name. `Ok(None)` means help or the version was printed.
fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Command>, String> {
    let mut args = args.into_iter();
    match args.next().as_deref() {
        Some("-h" | "--help") => {
            println!("{USAGE}\n\nrules: {}", tsuka::rule_names().collect::<Vec<_>>().join(", "));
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
    let mut command =
        Command { root: None, format: Format::Text, color: Color::Auto, options: tsuka::Options::default() };
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with('-') => (flag.to_owned(), Some(value.to_owned())),
            _ => (arg.clone(), None),
        };
        let mut value = || inline.clone().or_else(|| args.next()).ok_or_else(|| format!("`{flag}` needs a value"));
        match flag.as_str() {
            "--format" => {
                command.format = match value()?.as_str() {
                    "text" => Format::Text,
                    "json" => Format::Json,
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
            "--ignore" => {
                for rule in value()?.split(',').filter(|rule| !rule.is_empty()) {
                    if !tsuka::rule_names().any(|name| name == rule) {
                        return Err(format!("unknown rule `{rule}`"));
                    }
                    command.options.ignore.insert(rule.to_owned());
                }
            }
            _ if flag.starts_with('-') => return Err(format!("unknown option `{flag}`")),
            _ if command.root.is_none() => command.root = Some(PathBuf::from(arg)),
            _ => return Err(format!("unexpected argument `{arg}`")),
        }
    }
    Ok(Some(command))
}
