//! Formats results and rules as text and JSON.

use std::env;
use std::fmt::Write;
use std::io::{self, IsTerminal};

use anyhow::Result;
use commit_check::config::Config;
use commit_check::message;
use commit_check::rules::{self, Exemption, Outcome, Rule};
use serde_json::{Value, json};

/// A message and what the rules made of it.
pub struct Checked {
    /// The commit hash, or `FILE`, `STDIN` or `HOOK`.
    source: String,
    lines: Vec<String>,
    outcome: Outcome,
}

impl Checked {
    pub fn new(source: &str, message: &str, is_merge: bool, config: &Config) -> Self {
        Self {
            source: source.to_owned(),
            lines: message::lines(message)
                .into_iter()
                .map(String::from)
                .collect(),
            outcome: rules::check(message, is_merge, config),
        }
    }

    pub fn passed(&self) -> bool {
        self.outcome.passed()
    }
}

/// Return whether standard output shows colors.
pub fn use_color() -> bool {
    let is_set = |name| env::var_os(name).is_some_and(|value| !value.is_empty());

    // The terminal in IBM Bob prints the escape codes.
    let is_bob = env::var_os("__CFBundleIdentifier").is_some_and(|id| id == "com.ibm.software.bob");
    io::stdout().is_terminal() && !is_set("NO_COLOR") && !is_bob
}

pub fn text(checked: &[Checked], color: bool) -> String {
    if checked.is_empty() {
        return "No commits found to check.\n".into();
    }

    let paint = |code, label| {
        if color {
            format!("\x1b[{code}m{label}\x1b[0m")
        } else {
            String::from(label)
        }
    };
    let pass = paint(92, "PASS");
    let fail = paint(91, "FAIL");

    let mut output = String::new();
    for item in checked {
        let source: String = item.source.chars().take(10).collect();
        let line = match &item.outcome {
            Outcome::Exempt(Exemption::Merge) => {
                format!("{pass}: Commit {source} is a merge commit (allowed).")
            }
            Outcome::Exempt(Exemption::Fixup) => {
                format!("{pass}: Commit {source} is a fixup commit (allowed).")
            }
            Outcome::Checked(violations) if violations.is_empty() => {
                format!("{pass}: Commit {source} satisfies validation rules.")
            }
            Outcome::Checked(_) => format!("{fail}: Commit {source} fails validation rules:"),
        };
        output.push_str(&line);
        output.push('\n');

        if !item.passed() {
            write_violations(&mut output, item);
        }
    }
    output
}

fn write_violations(output: &mut String, item: &Checked) {
    if !item.lines.is_empty() {
        output.push_str("--- Message ---\n");
        for line in &item.lines {
            _ = writeln!(output, "  {line}");
        }
        output.push_str("---------------\n");
    }

    for violation in item.outcome.violations() {
        _ = writeln!(output, "  - {}: {}", violation.rule, violation.message);
    }
    output.push('\n');
}

pub fn json(checked: &[Checked]) -> Result<String> {
    let results: Vec<Value> = checked
        .iter()
        .map(|item| {
            let exemption = match item.outcome {
                Outcome::Exempt(exemption) => Some(exemption),
                Outcome::Checked(_) => None,
            };
            json!({
                "source": item.source,
                "subject": item.lines.first(),
                "passed": item.passed(),
                "exemption": exemption,
                "violations": item.outcome.violations(),
            })
        })
        .collect();

    to_json(&json!({
        "passed": checked.iter().all(Checked::passed),
        "results": results,
    }))
}

pub fn rules_text(config: &Config) -> String {
    let mut output = String::from("Commit messages must follow these rules:\n\n");
    for rule in active_rules(config) {
        _ = writeln!(output, "- {rule}: {}", rule.describe(config));
    }

    output.push_str("\nAccepted without these checks:\n\n");
    output.push_str("- Merge commits, and the merge messages Git generates.\n");
    if config.subject.allow_fixup {
        output.push_str("- `fixup!`, `squash!` and `amend!` commits.\n");
    }
    if config.subject.allow_revert {
        output.push_str(
            "- The subject of a `Revert \"...\"` or `Reapply \"...\"` commit. Its body is \
             checked.\n",
        );
    }
    output
}

pub fn rules_json(config: &Config) -> Result<String> {
    let rules: Vec<Value> = active_rules(config)
        .map(|rule| json!({ "rule": rule, "description": rule.describe(config) }))
        .collect();
    to_json(&json!({ "rules": rules, "config": config }))
}

fn active_rules(config: &Config) -> impl Iterator<Item = Rule> {
    Rule::ALL.into_iter().filter(|rule| rule.is_active(config))
}

fn to_json(value: &Value) -> Result<String> {
    Ok(serde_json::to_string_pretty(value)? + "\n")
}
