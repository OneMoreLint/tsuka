use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;

use tsuka::{Profile, RULES, rule};

pub(crate) const CONFIG_FILE: &str = "tsuka.toml";

/// `tsuka.toml` in the project directory. An unknown key, profile or rule is an error, never a silent default.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub profile: Option<String>,
    pub only: Option<Vec<String>>,
    pub ignore: Option<Vec<String>>,
    #[serde(default)]
    pub exclude_paths: Vec<String>,
    #[serde(default)]
    pub rules: BTreeMap<String, RuleConfig>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleConfig {
    pub enabled: bool,
}

/// What the command line asks for; `None` leaves the choice to the config file.
#[derive(Debug, Default)]
pub struct Selection {
    pub profile: Option<String>,
    pub only: Option<Vec<String>>,
    pub ignore: Option<Vec<String>>,
}

impl Config {
    pub(crate) fn load(root: &Path) -> Result<Config, String> {
        let path = root.join(CONFIG_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
        };
        let config: Config = toml::from_str(&text).map_err(|error| format!("{CONFIG_FILE}: {error}"))?;
        for name in config.only.iter().chain(&config.ignore).flatten().chain(config.rules.keys()) {
            known_rule(name).map_err(|error| format!("{CONFIG_FILE}: {error}"))?;
        }
        if let Some(profile) = &config.profile {
            profile_rules(profile).map_err(|error| format!("{CONFIG_FILE}: {error}"))?;
        }
        Ok(config)
    }

    /// The rules to run. The command line wins: `--profile` sets the config's `only` aside, and `--only` its
    /// `ignore`. `[rules.<rule>] enabled` adjusts a profile, not an `only` list.
    pub(crate) fn select(&self, cli: &Selection) -> Result<BTreeSet<&'static str>, String> {
        let profile = cli.profile.as_ref().or(self.profile.as_ref()).map_or("all", String::as_str);
        let mut rules = profile_rules(profile)?;
        let only = cli.only.as_ref().or(self.only.as_ref().filter(|_| cli.profile.is_none()));
        let ignore = cli.ignore.as_ref().or(self.ignore.as_ref().filter(|_| cli.only.is_none()));
        if let Some(only) = only {
            rules = only.iter().map(|name| known_rule(name)).collect::<Result<_, _>>()?;
        } else {
            for (name, config) in &self.rules {
                let name = known_rule(name)?;
                if config.enabled {
                    rules.insert(name);
                } else {
                    rules.remove(name);
                }
            }
        }
        for name in ignore.into_iter().flatten() {
            rules.remove(known_rule(name)?);
        }
        Ok(rules)
    }
}

fn known_rule(name: &str) -> Result<&'static str, String> {
    rule(name).map(|rule| rule.name).ok_or_else(|| {
        let names: Vec<&str> = RULES.iter().map(|rule| rule.name).collect();
        format!("unknown rule `{name}`; rules are {}", names.join(", "))
    })
}

fn profile_rules(name: &str) -> Result<BTreeSet<&'static str>, String> {
    let profile = match name {
        "all" => None,
        _ => Some(Profile::ALL.into_iter().find(|profile| profile.name() == name).ok_or_else(|| {
            let names: Vec<&str> = Profile::ALL.iter().map(|profile| profile.name()).collect();
            format!("unknown profile `{name}`; profiles are {} and all", names.join(", "))
        })?),
    };
    Ok(RULES
        .iter()
        .filter(|rule| profile.is_none_or(|profile| rule.profile == profile))
        .map(|rule| rule.name)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_wins_over_the_file() {
        let config: Config =
            toml::from_str("profile = \"slop\"\nignore = [\"pass-through\"]\n[rules.module-cycle]\nenabled = true\n")
                .unwrap();
        let selected = config.select(&Selection::default()).unwrap();
        assert_eq!(
            selected.into_iter().collect::<Vec<_>>(),
            ["module-cycle", "overwide-contract", "semantic-clone", "undistinguished-error"]
        );
        let only = Selection { only: Some(vec!["pass-through".into()]), ..Selection::default() };
        assert_eq!(config.select(&only).unwrap().into_iter().collect::<Vec<_>>(), ["pass-through"]);
        assert!(toml::from_str::<Config>("profiles = \"slop\"").is_err());
    }
}
