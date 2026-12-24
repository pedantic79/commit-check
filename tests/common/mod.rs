//! A temporary directory in which the binary and Git see no user settings.

#![allow(dead_code)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use tempfile::TempDir;

pub struct Sandbox {
    root: TempDir,
}

pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    fn new(output: Output) -> Self {
        Self {
            code: output.status.code().expect("process was not killed"),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: String::from_utf8(output.stderr).unwrap(),
        }
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|error| panic!("{error}: {self:?}"))
    }

    /// The names of the violated rules, from JSON output.
    pub fn rules(&self) -> Vec<String> {
        self.json()["results"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|result| result["violations"].as_array().unwrap())
            .map(|violation| violation["rule"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The hashes of the checked commits, from JSON output.
    pub fn sources(&self) -> Vec<String> {
        self.json()["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|result| result["source"].as_str().unwrap().to_owned())
            .collect()
    }
}

impl std::fmt::Debug for Run {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "exit code {}\n{}\n{}",
            self.code, self.stdout, self.stderr
        )
    }
}

impl Sandbox {
    /// A directory without a repository.
    pub fn new() -> Self {
        let sandbox = Self {
            root: TempDir::new().unwrap(),
        };
        fs::create_dir(sandbox.dir()).unwrap();
        sandbox
    }

    /// A directory with an empty repository.
    pub fn with_repo() -> Self {
        let sandbox = Self::new();
        sandbox.git(&["init", "--quiet", "--initial-branch=main"]);
        sandbox
    }

    /// Where commands run.
    pub fn dir(&self) -> PathBuf {
        self.root.path().join("work")
    }

    pub fn write(&self, name: &str, content: &str) -> PathBuf {
        let path = self.dir().join(name);
        fs::write(&path, content).unwrap();
        path
    }

    pub fn write_user_config(&self, content: &str) {
        let dir = self.root.path().join("config/commit-check");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.toml"), content).unwrap();
    }

    /// A command that inherits nothing but `PATH`.
    pub fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.dir())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.root.path())
            .env("XDG_CONFIG_HOME", self.root.path().join("config"))
            .env("GIT_CEILING_DIRECTORIES", self.root.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_AUTHOR_DATE", "1700000000 +0000")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_DATE", "1700000000 +0000");
        command
    }

    pub fn checker(&self) -> Command {
        self.command(env!("CARGO_BIN_EXE_commit-check"))
    }

    pub fn check(&self, arguments: &[&str]) -> Run {
        Run::new(self.checker().args(arguments).output().unwrap())
    }

    pub fn check_in(&self, dir: &Path, arguments: &[&str]) -> Run {
        let mut command = self.checker();
        Run::new(command.current_dir(dir).args(arguments).output().unwrap())
    }

    pub fn check_stdin(&self, input: &str, arguments: &[&str]) -> Run {
        let mut command = self.checker();
        command.args(arguments);
        run_with_input(command, input.as_bytes())
    }

    /// Run Git and return its output, without the final newline.
    pub fn git(&self, arguments: &[&str]) -> String {
        self.git_with(arguments, &[])
    }

    pub fn git_with(&self, arguments: &[&str], variables: &[(&str, &str)]) -> String {
        let run = self.try_git(arguments, variables);
        assert_eq!(run.code, 0, "git {arguments:?}: {run:?}");
        run.stdout.trim_end_matches('\n').to_owned()
    }

    pub fn try_git(&self, arguments: &[&str], variables: &[(&str, &str)]) -> Run {
        let mut command = self.command("git");
        command.args(arguments).envs(variables.iter().copied());
        Run::new(command.output().unwrap())
    }

    /// Commit exactly this message and return the commit's hash.
    ///
    /// Later commits get later dates when `time` grows.
    pub fn commit(&self, message: &str, time: u32) -> String {
        let date = format!("{} +0000", 1_700_000_000 + time);
        self.git_with(
            &[
                "commit",
                "--quiet",
                "--allow-empty",
                "--allow-empty-message",
                "--cleanup=verbatim",
                "-m",
                message,
            ],
            &[("GIT_COMMITTER_DATE", &date)],
        );
        self.git(&["rev-parse", "HEAD"])
    }
}

pub fn run_with_input(mut command: Command, input: &[u8]) -> Run {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child.stdin.take().unwrap().write_all(input).unwrap();
    Run::new(child.wait_with_output().unwrap())
}
