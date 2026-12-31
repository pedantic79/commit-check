//! The rules, and the checks that apply them to a message.

use std::fmt;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::config::{Case, Config};
use crate::message::{self, BlockKind, Body};

/// The fewest one-line paragraphs in a row that `loose-lines` reports.
const LOOSE_LINES: usize = 3;

static SUBJECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([a-zA-Z0-9_-]+)(?:\(([^)]+)\))?!?:(\s*)(.*)$").expect("pattern is valid")
});

/// A rule. Its kebab-case name identifies it in settings and reports.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rule {
    EmptyMessage,
    TrailingWhitespace,
    SubjectLength,
    SubjectFormat,
    SubjectType,
    SubjectScope,
    DescriptionEmpty,
    DescriptionLength,
    DescriptionPeriod,
    SubjectCase,
    BodySeparator,
    BodyLineLength,
    ParagraphBreak,
    LooseLines,
}

impl Rule {
    pub const ALL: [Self; 14] = [
        Self::EmptyMessage,
        Self::TrailingWhitespace,
        Self::SubjectLength,
        Self::SubjectFormat,
        Self::SubjectType,
        Self::SubjectScope,
        Self::DescriptionEmpty,
        Self::DescriptionLength,
        Self::DescriptionPeriod,
        Self::SubjectCase,
        Self::BodySeparator,
        Self::BodyLineLength,
        Self::ParagraphBreak,
        Self::LooseLines,
    ];

    /// Return whether the rule can report anything under these settings.
    pub fn is_active(self, config: &Config) -> bool {
        let has_effect = match self {
            Self::SubjectScope => !config.scopes.is_empty(),
            Self::SubjectCase => config.subject.case != Case::Any,
            _ => true,
        };
        config.is_enabled(self) && has_effect
    }

    /// Say what the rule requires under these settings.
    pub fn describe(self, config: &Config) -> String {
        match self {
            Self::EmptyMessage => "The message is not empty.".into(),
            Self::TrailingWhitespace => "No line ends with a space or a tab.".into(),
            Self::SubjectLength => format!(
                "The subject line has at most {} characters.",
                config.subject.max_length
            ),
            Self::SubjectFormat => {
                "The subject line is `<type>[(scope)][!]: <description>`.".into()
            }
            Self::SubjectType => describe_types(config),
            Self::SubjectScope => format!(
                "The scope, if there is one, is one of: {}.",
                config.scopes.join(", ")
            ),
            Self::DescriptionEmpty => "The description is not empty.".into(),
            Self::DescriptionLength => format!(
                "The description, without type and scope, has at most {} characters.",
                config.subject.description_max_length
            ),
            Self::DescriptionPeriod => "The description does not end with a period.".into(),
            Self::SubjectCase => format!(
                "The description does not start with {} letter.",
                rejected_case(config.subject.case)
            ),
            Self::BodySeparator => "A blank line separates the subject and the body.".into(),
            Self::BodyLineLength => format!(
                "Body lines have at most {} characters{}.",
                config.body.max_line_length,
                if config.body.exempt_urls {
                    ", unless a URL alone is longer"
                } else {
                    ""
                }
            ),
            Self::ParagraphBreak => {
                "A line that ends a sentence is followed by a blank line, unless the \
                 next word would not have fit on it."
                    .into()
            }
            Self::LooseLines => format!(
                "Fragments are written as a list, not as {LOOSE_LINES} or more one-line \
                 paragraphs in a row that do not end like a sentence."
            ),
        }
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.serialize(formatter)
    }
}

/// List the types on one line, or one per line if any has a description.
fn describe_types(config: &Config) -> String {
    if config.types.iter().all(|item| item.description.is_none()) {
        return format!("The type is one of: {}.", config.type_names());
    }

    let mut text = String::from("The type is one of:");
    for item in &config.types {
        text.push_str("\n  - ");
        text.push_str(&item.name);
        if let Some(description) = &item.description {
            text.push_str(": ");
            text.push_str(description);
        }
    }
    text
}

fn rejected_case(case: Case) -> &'static str {
    match case {
        Case::Upper => "a lowercase",
        Case::Lower | Case::Any => "an uppercase",
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Violation {
    pub rule: Rule,
    /// The first line concerned, counted from 1.
    pub line: usize,
    pub message: String,
}

/// Why a message was accepted without applying the rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Exemption {
    Merge,
    Fixup,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Exempt(Exemption),
    Checked(Vec<Violation>),
}

impl Outcome {
    pub fn passed(&self) -> bool {
        self.violations().is_empty()
    }

    pub fn violations(&self) -> &[Violation] {
        match self {
            Self::Exempt(_) => &[],
            Self::Checked(violations) => violations,
        }
    }
}

/// Check one message.
///
/// `is_merge` says that the commit is known to have several parents. Without
/// that knowledge, a merge is recognised by the subject Git generates for it.
pub fn check(message: &str, is_merge: bool, config: &Config) -> Outcome {
    let lines = message::lines(message);
    let mut checker = Checker {
        config,
        violations: Vec::new(),
    };

    let Some(&subject) = lines.first() else {
        checker.report(Rule::EmptyMessage, 1, "Commit message is empty");
        return Outcome::Checked(checker.violations);
    };
    if is_merge || message::is_merge_subject(subject) {
        return Outcome::Exempt(Exemption::Merge);
    }
    if config.subject.allow_fixup && message::is_autosquash_subject(subject) {
        return Outcome::Exempt(Exemption::Fixup);
    }

    checker.check_whitespace(&lines);
    if !(config.subject.allow_revert && message::is_revert_subject(subject)) {
        checker.check_subject(subject);
    }
    checker.check_body(&lines);
    Outcome::Checked(checker.violations)
}

struct Checker<'a> {
    config: &'a Config,
    violations: Vec<Violation>,
}

impl Checker<'_> {
    fn report(&mut self, rule: Rule, line: usize, message: impl Into<String>) {
        if self.config.is_enabled(rule) {
            self.violations.push(Violation {
                rule,
                line,
                message: message.into(),
            });
        }
    }

    fn check_whitespace(&mut self, lines: &[&str]) {
        for (number, line) in (1..).zip(lines) {
            if line.ends_with([' ', '\t']) {
                self.report(
                    Rule::TrailingWhitespace,
                    number,
                    format!("Line {number} has trailing whitespace"),
                );
            }
        }
    }

    fn check_subject(&mut self, subject: &str) {
        let limit = self.config.subject.max_length;
        let length = subject.chars().count();
        if length > limit {
            self.report(
                Rule::SubjectLength,
                1,
                format!("Subject line exceeds {limit} characters ({length} chars)"),
            );
        }

        let captures = SUBJECT.captures(subject);
        let has_space = captures.as_ref().is_some_and(|parts| !parts[3].is_empty());
        if !has_space && captures.as_ref().is_some_and(|parts| !parts[4].is_empty()) {
            self.report(
                Rule::SubjectFormat,
                1,
                "Space required after colon in subject line \
                 (e.g., 'feat: description', not 'feat:description')",
            );
        }

        let Some(parts) = captures.filter(|_| has_space) else {
            self.report(
                Rule::SubjectFormat,
                1,
                "Subject line does not match conventional commit format: \
                 '<type>[optional scope]: <description>' \
                 (e.g., 'feat(auth): add login')",
            );
            return;
        };

        self.check_type_and_scope(&parts[1], parts.get(2).map(|scope| scope.as_str()));
        self.check_description(&parts[4]);
    }

    fn check_type_and_scope(&mut self, commit_type: &str, scope: Option<&str>) {
        let Config { types, scopes, .. } = self.config;

        if !types.iter().any(|allowed| allowed.name == commit_type) {
            self.report(
                Rule::SubjectType,
                1,
                format!(
                    "Commit type '{commit_type}' is invalid. Must be one of: {}",
                    self.config.type_names()
                ),
            );
        }

        if let Some(scope) = scope
            && !scopes.is_empty()
            && !scopes.iter().any(|allowed| allowed == scope)
        {
            self.report(
                Rule::SubjectScope,
                1,
                format!(
                    "Scope '{scope}' is invalid. Must be one of: {}",
                    scopes.join(", ")
                ),
            );
        }
    }

    fn check_description(&mut self, description: &str) {
        let Some(first) = description.chars().next() else {
            self.report(Rule::DescriptionEmpty, 1, "Description cannot be empty");
            return;
        };

        let limit = self.config.subject.description_max_length;
        let length = description.chars().count();
        if length > limit {
            self.report(
                Rule::DescriptionLength,
                1,
                format!(
                    "Subject description (excluding type/scope prefix) exceeds \
                     {limit} characters ({length} chars)"
                ),
            );
        }

        if description.ends_with('.') {
            self.report(
                Rule::DescriptionPeriod,
                1,
                "Subject description should not end with a period",
            );
        }

        let required = match self.config.subject.case {
            Case::Lower if first.is_ascii_uppercase() => "a lowercase",
            Case::Upper if first.is_lowercase() => "an uppercase",
            _ => return,
        };
        self.report(
            Rule::SubjectCase,
            1,
            format!("Subject description must start with {required} letter"),
        );
    }

    fn check_body(&mut self, lines: &[&str]) {
        let has_separator = lines.get(1).is_none_or(|line| line.is_empty());
        if !has_separator {
            self.report(
                Rule::BodySeparator,
                2,
                "Subject and body must be separated by a blank line",
            );
        }

        let start = if has_separator { 2 } else { 1 };
        let body_lines = lines.get(start..).unwrap_or_default();
        let first_number = start + 1;

        self.check_line_lengths(body_lines, first_number);

        let body = Body::new(body_lines);
        self.check_paragraph_breaks(&body, body_lines, first_number);
        self.check_loose_lines(&body, body_lines, first_number);
    }

    fn check_line_lengths(&mut self, lines: &[&str], first_number: usize) {
        let limit = self.config.body.max_line_length;
        for (number, line) in (first_number..).zip(lines) {
            let length = line.chars().count();
            if length <= limit
                || (self.config.body.exempt_urls && message::is_too_long_for_url(line, limit))
            {
                continue;
            }

            self.report(
                Rule::BodyLineLength,
                number,
                format!("Body line {number} exceeds {limit} characters ({length} chars)"),
            );
        }
    }

    /// Report a sentence that ends early on its line and is followed by more
    /// prose. That is either two paragraphs or one that needs reflowing.
    fn check_paragraph_breaks(&mut self, body: &Body, lines: &[&str], first_number: usize) {
        for (index, pair) in lines.windows(2).enumerate() {
            let next_word = pair[1].split_whitespace().next().unwrap_or_default();
            let joined_length = pair[0].chars().count() + 1 + next_word.chars().count();
            if !body.is_prose_line(index)
                || !body.is_prose_line(index + 1)
                || !message::ends_sentence(pair[0])
                || joined_length > self.config.body.max_line_length
            {
                continue;
            }

            let number = first_number + index;
            self.report(
                Rule::ParagraphBreak,
                number,
                format!(
                    "Body paragraphs must be separated by a blank line between lines \
                     {number} and {}; reflow the lines if they belong to one paragraph",
                    number + 1
                ),
            );
        }
    }

    /// Report the first run of one-line fragments that should be a list.
    fn check_loose_lines(&mut self, body: &Body, lines: &[&str], first_number: usize) {
        let loose_run = body
            .blocks
            .chunk_by(|left, right| is_fragment(left, lines) && is_fragment(right, lines))
            .find(|run| run.len() >= LOOSE_LINES);

        if let Some(run) = loose_run {
            self.report(
                Rule::LooseLines,
                first_number + run[0].lines.start,
                "Body consists of several single lines separated by blank lines. Either \
                 group them into multi-line paragraphs or format them as a \
                 bulleted/numbered list.",
            );
        }
    }
}

/// Return whether a paragraph is one line of prose that does not end like a
/// sentence or introduce what follows.
fn is_fragment(block: &message::Block, lines: &[&str]) -> bool {
    let line = lines[block.lines.start];
    block.kind == BlockKind::Prose
        && block.lines.len() == 1
        && !message::ends_sentence(line)
        && !line.ends_with(':')
}
