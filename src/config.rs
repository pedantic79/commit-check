//! Settings for the rules, layered from TOML documents.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{Error, MapAccess, SeqAccess, Unexpected, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use toml::{Table, Value};

use crate::rules::Rule;

/// The types accepted by default, and what each one is for.
const DEFAULT_TYPES: [(&str, &str); 11] = [
    ("build", "Build system or dependencies"),
    ("chore", "Maintenance that fits no other type"),
    ("ci", "CI configuration"),
    ("docs", "Documentation only"),
    ("feat", "A new feature"),
    ("fix", "A bug fix"),
    ("perf", "A performance improvement"),
    (
        "refactor",
        "A code change that neither fixes a bug nor adds a feature",
    ),
    ("revert", "Undoes an earlier commit"),
    ("style", "Formatting only, no change in behaviour"),
    ("test", "Adds or corrects tests"),
];

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Accepted commit types, read from a list of names or from a table of
    /// names and descriptions. Written as a list of names.
    #[serde(deserialize_with = "deserialize_types")]
    pub types: Vec<CommitType>,
    /// Accepted scopes. Empty accepts any scope.
    pub scopes: Vec<String>,
    pub subject: SubjectConfig,
    pub body: BodyConfig,
    /// Rules switched on or off. A rule that is not listed is on.
    pub rules: BTreeMap<Rule, bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitType {
    pub name: String,
    /// What the type is for, on one line.
    pub description: Option<String>,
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
            types: DEFAULT_TYPES
                .map(|(name, _)| CommitType::new(name.into(), ""))
                .to_vec(),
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

impl CommitType {
    /// Without a description, a default type keeps its built-in one.
    fn new(name: String, description: &str) -> Self {
        let words: Vec<&str> = description.split_whitespace().collect();
        let description = if words.is_empty() {
            DEFAULT_TYPES
                .iter()
                .find(|(default, _)| *default == name)
                .map(|(_, description)| String::from(*description))
        } else {
            Some(words.join(" "))
        };

        Self { name, description }
    }
}

impl Serialize for CommitType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.name.serialize(serializer)
    }
}

fn deserialize_types<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<CommitType>, D::Error> {
    struct TypesVisitor;

    impl<'de> Visitor<'de> for TypesVisitor {
        type Value = Vec<CommitType>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a list of types or a table of types and descriptions")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut names: A) -> Result<Self::Value, A::Error> {
            let mut types = Vec::new();
            while let Some(name) = names.next_element()? {
                types.push(CommitType::new(name, ""));
            }
            Ok(types)
        }

        fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Self::Value, A::Error> {
            let mut types = Vec::new();
            while let Some((name, description)) = entries.next_entry::<String, String>()? {
                // `toml` passes a date or time as a map with this key.
                if name == "$__toml_private_datetime" {
                    return Err(A::Error::invalid_type(Unexpected::Other("datetime"), &self));
                }

                types.push(CommitType::new(name, &description));
            }
            Ok(types)
        }
    }

    deserializer.deserialize_any(TypesVisitor)
}

impl Config {
    /// The names of the accepted types, separated by commas.
    pub fn type_names(&self) -> String {
        let names: Vec<&str> = self.types.iter().map(|item| item.name.as_str()).collect();
        names.join(", ")
    }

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

        // A table of types replaces an earlier one, as a list does.
        if table.contains_key("types") {
            self.merged.remove("types");
        }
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

        assert_eq!(config.type_names(), "wip");
        assert_eq!(config.subject.max_length, 80);
        assert_eq!(config.subject.case, Case::Any);
        assert_eq!(config.subject.description_max_length, 50);
        assert!(!config.is_enabled(Rule::LooseLines));
        assert!(config.is_enabled(Rule::SubjectCase));
    }

    #[test]
    fn types_are_replaced_whichever_form_they_have() {
        let list = "types = ['one', 'two']";
        let table = "[types]\nwip = 'Unfinished'\ndeps = 'Dependencies'";
        let other_table = "[types]\nzeta = 'Last'\nalpha = 'First'";

        for (documents, expected) in [
            ([list, table], "wip, deps"),
            ([table, list], "one, two"),
            ([table, other_table], "zeta, alpha"),
            ([table, "scopes = ['api']"], "wip, deps"),
        ] {
            let config = build(&documents).unwrap();
            assert_eq!(config.type_names(), expected, "{documents:?}");
        }
    }

    #[test]
    fn types_without_a_description_use_the_built_in_one() {
        let described = |document| -> Vec<Option<String>> {
            let config = build(&[document]).unwrap();
            config
                .types
                .into_iter()
                .map(|item| item.description)
                .collect()
        };
        let built_in = Some("A bug fix".to_owned());

        assert_eq!(
            described("types = ['fix', 'wip']"),
            [built_in.clone(), None]
        );
        assert_eq!(described("[types]\nfix = ''\nwip = ' '"), [built_in, None]);
        assert_eq!(
            described("[types]\nfix = 'Mine'\nwip = \"\"\"\nTwo\nlines\n\"\"\""),
            [Some("Mine".into()), Some("Two lines".into())]
        );
    }

    #[test]
    fn types_of_another_kind_are_errors() {
        for (document, expected) in [
            ("types = 'feat'", "expected a list of types or a table"),
            ("types = 2020-01-01", "invalid type: datetime"),
            ("types = [1]", "expected a string"),
            ("[types]\nfeat = true", "expected a string"),
            ("[types]\nfeat = 'x'\nscopes = []", "expected a string"),
        ] {
            let error = Layers::default().push(document).unwrap_err();
            assert!(error.contains(expected), "{document}: {error}");
        }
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
            "[types]",
            "[subject]\nmax_length = 0",
            "[subject]\ndescription_max_length = 0",
            "[body]\nmax_line_length = 0",
        ] {
            assert!(build(&[document]).is_err(), "{document}");
        }
    }
}
