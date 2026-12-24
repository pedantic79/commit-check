//! Command line interface: chooses the messages, checks them and reports.

mod git;
mod report;
mod settings;

use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::error::ErrorKind as UsageError;
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use commit_check::cleanup;
use commit_check::config::Config;

use crate::git::Repo;
use crate::report::Checked;

/// Check commit messages against configurable Conventional Commits rules.
///
/// Exits with 0 when every message passes, 1 when one does not, and 2 on
/// usage, configuration and Git errors.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Revision to check, or a range such as main..HEAD
    ///
    /// A single revision such as HEAD~2 is one commit, not its history. The
    /// default is HEAD.
    #[arg(value_name = "REV")]
    revision: Option<String>,

    /// Check the message in a file
    #[arg(short, long, value_name = "FILE", conflicts_with_all = ["revision", "stdin", "all"])]
    file: Option<PathBuf>,

    /// Check the message on standard input
    #[arg(short, long, conflicts_with_all = ["revision", "all"])]
    stdin: bool,

    /// Check every commit on branches, tags and remote branches
    #[arg(short, long, conflicts_with = "revision")]
    all: bool,

    /// Output format
    #[arg(long, global = true, value_enum, default_value_t = Format::Text)]
    format: Format,
}

#[derive(Subcommand)]
enum Command {
    /// Check the message file Git passes to a commit-msg hook
    Hook {
        /// The hook's first argument
        file: PathBuf,
    },
    /// Print the active rules
    Rules,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    Text,
    Json,
}

impl Cli {
    /// Reject a message source given together with a command. Clap can only
    /// reject every option, which would include `--format`.
    fn check_conflicts(&self) {
        let has_source = self.revision.is_some() || self.file.is_some() || self.stdin || self.all;
        if self.command.is_some() && has_source {
            Self::command()
                .error(
                    UsageError::ArgumentConflict,
                    "a command cannot be combined with REV, --file, --stdin or --all",
                )
                .exit();
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    cli.check_conflicts();

    match run(&cli) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("Error: {error:#}");
            ExitCode::from(2)
        }
    }
}

/// Run the command and return whether every message passed.
fn run(cli: &Cli) -> Result<bool> {
    let repo = Repo::discover()?;
    let config = settings::load(repo.as_ref().and_then(Repo::workdir))?;

    let checked = match &cli.command {
        Some(Command::Rules) => {
            print(&match cli.format {
                Format::Text => report::rules_text(&config),
                Format::Json => report::rules_json(&config)?,
            })?;
            return Ok(true);
        }
        Some(Command::Hook { file }) => vec![check_hook(file, repo.as_ref(), &config)?],
        None if cli.stdin => {
            let mut message = Vec::new();
            io::stdin()
                .read_to_end(&mut message)
                .context("cannot read standard input")?;
            let message = String::from_utf8_lossy(&message);
            vec![Checked::new("STDIN", &message, false, &config)]
        }
        None => match &cli.file {
            Some(file) => {
                let message = read(file)?;
                let message = String::from_utf8_lossy(&message);
                vec![Checked::new("FILE", &message, false, &config)]
            }
            None => check_commits(cli, repo.as_ref(), &config)?,
        },
    };

    let passed = checked.iter().all(Checked::passed);
    let is_quiet = passed && matches!(cli.command, Some(Command::Hook { .. }));
    match cli.format {
        Format::Json => print(&report::json(&checked)?)?,
        Format::Text if is_quiet => {}
        Format::Text => print(&report::text(&checked, report::use_color()))?,
    }
    Ok(passed)
}

fn check_hook(file: &Path, repo: Option<&Repo>, config: &Config) -> Result<Checked> {
    let raw = read(file)?;
    let raw = match repo {
        Some(repo) => repo.decode_message(&raw),
        None => String::from_utf8_lossy(&raw).into_owned(),
    };

    // Git tells the hook that it did not launch an editor with this value.
    let may_have_editor = std::env::var_os("GIT_EDITOR").is_none_or(|editor| editor != ":");
    let (cleanup, prefix) = repo.map(Repo::message_cleanup).unwrap_or_default();
    let message = cleanup::clean(&raw, cleanup, &prefix, may_have_editor);

    let is_merge = repo.is_some_and(Repo::is_merging);
    Ok(Checked::new("HOOK", &message, is_merge, config))
}

fn check_commits(cli: &Cli, repo: Option<&Repo>, config: &Config) -> Result<Vec<Checked>> {
    let repo = repo
        .context("not in a Git repository; use --file or --stdin to check a message outside one")?;
    let ids = if cli.all {
        repo.all_commits()?
    } else {
        repo.select_commits(cli.revision.as_deref().unwrap_or("HEAD"))?
    };

    ids.into_iter()
        .map(|id| {
            let commit = repo.read_commit(id)?;
            Ok(Checked::new(
                &commit.id,
                &commit.message,
                commit.is_merge,
                config,
            ))
        })
        .collect()
}

fn read(file: &Path) -> Result<Vec<u8>> {
    fs::read(file).with_context(|| format!("cannot read '{}'", file.display()))
}

/// Write to standard output. A reader that stops early is not an error.
fn print(output: &str) -> Result<()> {
    let mut stdout = io::stdout().lock();
    match stdout
        .write_all(output.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => {
            Err(error).context("cannot write to standard output")
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
