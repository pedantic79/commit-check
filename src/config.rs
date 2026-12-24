//! Settings for the rules, layered from TOML documents.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::rules::Rule;

const DEFAULT_TYPES: [&str; 11] = [
    "build", "chore", "ci", "docs", "feat", "fix", "perf", "refactor", "revert", "style", "test",
];

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Accepted commit types.
    pub types: Vec<String>,
    /// Accepted scopes. Empty accepts any scope.
    pub scopes: Vec<String>,
    pub subject: SubjectConfig,
    pub body: BodyConfig,
    /// Rules switched on or off. A rule that is not listed is on.
    pub rules: BTreeMap<Rule, bool>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SubjectConfig {
    pub max_length: usize,
    pub description_max_length: usize,
    pub case: Case,
    /// Accept `fixup!`, `squash!` and `amend!` commits without checking them.
    pub allow_fixup: bool,
    /// Accept the `Revert "..."` and `Reapply "..."` subjects Git generates.
    pub allow_revert: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct BodyConfig {
    pub max_line_length: usize,
    /// Accept a body line that is too long only because of a URL.
    pub exempt_urls: bool,
}

/// The case required of the first letter of the description.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Case {
    Lower,
    Upper,
    Any,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            types: DEFAULT_TYPES.map(String::from).to_vec(),
            scopes: Vec::new(),
            subject: SubjectConfig::default(),
            body: BodyConfig::default(),
            rules: BTreeMap::new(),
        }
    }
}

impl Default for SubjectConfig {
    fn default() -> Self {
        Self {
            max_length: 72,
            description_max_length: 50,
            case: Case::Lower,
            allow_fixup: false,
            allow_revert: false,
        }
    }
}

impl Default for BodyConfig {
    fn default() -> Self {
        Self {
            max_line_length: 72,
            exempt_urls: true,
        }
    }
}

impl Config {
    pub fn is_enabled(&self, rule: Rule) -> bool {
        self.rules.get(&rule).copied().unwrap_or(true)
    }

    fn validate(&self) -> Result<(), String> {
        if self.types.is_empty() {
            return Err("`types` is empty; to accept any type, set \
                        `subject-type = false` under `[rules]`"
                .into());
        }

        let limits = [
            ("subject.max_length", self.subject.max_length),
            (
                "subject.description_max_length",
                self.subject.description_max_length,
            ),
            ("body.max_line_length", self.body.max_line_length),
        ];
        match limits.iter().find(|(_, limit)| *limit == 0) {
            Some((name, _)) => Err(format!(
                "`{name}` must be at least 1; to remove a limit, turn its rule off"
            )),
            None => Ok(()),
        }
    }
}

/// Collects TOML documents, each overriding the keys it sets.
#[derive(Debug, Default)]
pub struct Layers {
    merged: Table,
}

impl Layers {
    /// Add a document on top of the earlier ones.
    ///
    /// Each document is checked by itself, so that an error points into the
    /// document that caused it.
    pub fn push(&mut self, document: &str) -> Result<(), String> {
        let config: Config = toml::from_str(document).map_err(|error| error.to_string())?;
        config.validate()?;

        let table: Table = document
            .parse()
            .map_err(|error: toml::de::Error| error.to_string())?;
        merge(&mut self.merged, table);
        Ok(())
    }

    pub fn build(self) -> Result<Config, String> {
        self.merged.try_into().map_err(|error| error.to_string())
    }
}

/// Merge tables key by key. Any other value, including an array, is replaced.
fn merge(base: &mut Table, overlay: Table) {
    for (key, value) in overlay {
        match (base.get_mut(&key), value) {
            (Some(Value::Table(base)), Value::Table(overlay)) => merge(base, overlay),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(documents: &[&str]) -> Result<Config, String> {
        let mut layers = Layers::default();
        for document in documents {
            layers.push(document)?;
        }
        layers.build()
    }

    #[test]
    fn no_layers_give_the_defaults() {
        assert_eq!(build(&[]).unwrap(), Config::default());
    }

    #[test]
    fn later_layers_override_only_the_keys_they_set() {
        let config = build(&[
            "types = ['feat', 'fix']\n\
             [subject]\nmax_length = 60\ncase = 'any'\n\
             [rules]\nloose-lines = false\nsubject-case = false",
            "types = ['wip']\n\
             [subject]\nmax_length = 80\n\
             [rules]\nsubject-case = true",
        ])
        .unwrap();

        assert_eq!(config.types, ["wip"]);
        assert_eq!(config.subject.max_length, 80);
        assert_eq!(config.subject.case, Case::Any);
        assert_eq!(config.subject.description_max_length, 50);
        assert!(!config.is_enabled(Rule::LooseLines));
        assert!(config.is_enabled(Rule::SubjectCase));
    }

    #[test]
    fn unknown_keys_are_errors_at_every_level() {
        for document in [
            "type = ['feat']",
            "[subject]\nlength = 1",
            "[body]\nlength = 1",
            "[rules]\nno-such-rule = false",
            "[subject]\ncase = 'title'",
        ] {
            let error = build(&[document]).unwrap_err();
            assert!(error.contains("unknown"), "{document}: {error}");
        }
    }

    #[test]
    fn settings_that_reject_every_message_are_errors() {
        for document in [
            "types = []",
            "[subject]\nmax_length = 0",
            "[subject]\ndescription_max_length = 0",
            "[body]\nmax_line_length = 0",
        ] {
            assert!(build(&[document]).is_err(), "{document}");
        }
    }
}
