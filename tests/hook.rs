//! Runs the binary as the `commit-msg` hook of real `git commit` commands.

#![cfg(unix)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;

use common::{Run, Sandbox};

/// A repository with one commit, a staged change, the hook, and an editor
/// that puts `text` before what Git wrote into the message file.
fn repo_with_hook(text: &str) -> Sandbox {
    let sandbox = Sandbox::with_repo();
    sandbox.commit("feat: add base", 1);

    write_script(
        &sandbox,
        ".git/hooks/commit-msg",
        &format!("exec '{}' hook \"$1\"", env!("CARGO_BIN_EXE_commit-check")),
    );
    sandbox.write("text", text);
    let text = sandbox.dir().join("text");
    write_script(
        &sandbox,
        "editor",
        &format!(
            "cat '{}' \"$1\" > \"$1.new\" && mv \"$1.new\" \"$1\"",
            text.display()
        ),
    );

    sandbox.write("changed", "content\n");
    sandbox.git(&["add", "changed"]);
    sandbox
}

fn write_script(sandbox: &Sandbox, name: &str, body: &str) {
    let path = sandbox.write(name, &format!("#!/bin/sh\n{body}\n"));
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn commit_with_editor(sandbox: &Sandbox, arguments: &[&str]) -> Run {
    let editor = sandbox.dir().join("editor").display().to_string();
    sandbox.try_git(arguments, &[("GIT_EDITOR", &editor)])
}

fn last_message(sandbox: &Sandbox) -> String {
    sandbox.git(&["log", "-1", "--format=%B"])
}

#[test]
fn comments_and_the_verbose_diff_are_not_checked() {
    let long = "a".repeat(100);
    let text = format!("feat: add x  \n\n\n# {long}\nBody\n");

    for arguments in [&["commit"][..], &["commit", "--verbose"]] {
        let sandbox = repo_with_hook(&text);
        sandbox.write("changed", &format!("{long} \n"));
        sandbox.git(&["add", "changed"]);

        let run = commit_with_editor(&sandbox, arguments);

        assert_eq!(run.code, 0, "{run:?}");
        assert!(!run.stderr.contains("PASS"), "{run:?}");
        assert_eq!(last_message(&sandbox), "feat: add x\n\nBody");
    }
}

#[test]
fn violations_stop_the_commit() {
    let sandbox = repo_with_hook("Bad subject\n");

    let run = commit_with_editor(&sandbox, &["commit"]);

    assert_eq!(run.code, 1);
    assert!(run.stderr.contains("FAIL: Commit HOOK"), "{run:?}");
    assert!(run.stderr.contains("  - subject-format: "), "{run:?}");
    assert!(!run.stderr.contains("On branch"), "{run:?}");
    assert_eq!(last_message(&sandbox), "feat: add base");
}

// Fix 1
#[test]
fn hash_lines_are_checked_when_git_keeps_them() {
    let sandbox = repo_with_hook("");
    let kept = "feat: add x\n\n#123 is fixed";
    let long = "a".repeat(80);

    // Neither a line with only `#` nor a cut line shows that Git used an editor.
    for body in [
        format!("#124 {long}"),
        format!("#### Heading\n#\n# {long}"),
        format!("# ------------------------ >8 ------------------------\n{long}"),
    ] {
        let message = format!("{kept}\n{body}");
        let rejected = sandbox.try_git(&["commit", "-m", &message], &[]);
        assert_eq!(rejected.code, 1, "{body}: {rejected:?}");
        assert!(rejected.stderr.contains("body-line-length"), "{rejected:?}");
    }

    let accepted = sandbox.try_git(&["commit", "-m", kept], &[]);
    assert_eq!(accepted.code, 0, "{accepted:?}");
    assert_eq!(last_message(&sandbox), kept);
}

#[test]
fn an_editor_that_does_nothing_leaves_comments_out() {
    let sandbox = repo_with_hook("");

    let run = sandbox.try_git(
        &["commit", "--edit", "-m", "feat: add x"],
        &[("GIT_EDITOR", ":")],
    );

    assert_eq!(run.code, 0, "{run:?}");
    assert_eq!(last_message(&sandbox), "feat: add x");
}

#[test]
fn comment_character_and_cleanup_mode_are_read_from_git() {
    let text = "feat: add x\n\n#123 is fixed\n";

    for (setting, value) in [
        ("core.commentChar", ";"),
        ("core.commentString", "//"),
        ("commit.cleanup", "scissors"),
    ] {
        let sandbox = repo_with_hook(text);
        sandbox.git(&["config", setting, value]);

        let run = commit_with_editor(&sandbox, &["commit"]);

        assert_eq!(run.code, 0, "{setting}: {run:?}");
        assert_eq!(last_message(&sandbox), text.trim_end(), "{setting}");
    }
}

#[test]
fn messages_are_decoded_as_git_will_read_them() {
    let sandbox = repo_with_hook("");
    sandbox.git(&["config", "i18n.commitEncoding", "Shift_JIS"]);
    // 50 characters in 100 bytes.
    let message = [b"feat: add x\n\n", b"\x93\xfa".repeat(50).as_slice()].concat();
    fs::write(sandbox.dir().join("message.txt"), message).unwrap();

    let run = sandbox.try_git(&["commit", "--file=message.txt"], &[]);

    assert_eq!(run.code, 0, "{run:?}");
}

#[test]
fn a_message_of_comments_is_empty() {
    let sandbox = repo_with_hook("# only a comment\n");

    let run = commit_with_editor(&sandbox, &["commit"]);

    assert_eq!(run.code, 1);
    assert!(run.stderr.contains("empty-message"), "{run:?}");
}

#[test]
fn any_message_can_conclude_a_merge() {
    let sandbox = repo_with_hook("");
    sandbox.git(&["commit", "--quiet", "-m", "feat: add x"]);
    sandbox.git(&["checkout", "--quiet", "-b", "topic", "HEAD~1"]);
    sandbox.commit("feat: add topic", 2);

    let run = sandbox.try_git(&["merge", "--no-ff", "-m", "Join them", "main"], &[]);

    assert_eq!(run.code, 0, "{run:?}");
    assert_eq!(sandbox.check(&["HEAD"]).code, 0);
}

#[test]
fn the_list_of_conflicts_is_not_checked() {
    let sandbox = repo_with_hook("");
    let path = format!("{}.txt", "a".repeat(80));
    let commit_path = |content: &str, message: &str| {
        sandbox.write(&path, content);
        sandbox.git(&["add", "."]);
        sandbox.git(&["commit", "--quiet", "-m", message]);
    };
    commit_path("base", "feat: add x");
    sandbox.git(&["checkout", "--quiet", "-b", "topic"]);
    commit_path("topic", "fix: change x");
    sandbox.git(&["checkout", "--quiet", "main"]);
    commit_path("main", "feat: change x");

    let conflict = sandbox.try_git(&["cherry-pick", "topic"], &[]);
    assert_ne!(conflict.code, 0, "{conflict:?}");
    sandbox.write(&path, "resolved");
    sandbox.git(&["add", "."]);
    let run = sandbox.try_git(&["cherry-pick", "--continue"], &[]);

    assert_eq!(run.code, 0, "{run:?}");
    assert_eq!(last_message(&sandbox), "fix: change x");
}

#[test]
fn hooks_in_linked_worktrees_use_the_config_at_their_root() {
    let sandbox = repo_with_hook("");
    sandbox.git(&["worktree", "add", "--quiet", "linked"]);
    sandbox.write("linked/.commit-check.toml", "types = ['wip']\n");
    let linked = sandbox.dir().join("linked").display().to_string();
    let commit = |message| {
        sandbox.try_git(
            &["-C", &linked, "commit", "--allow-empty", "-m", message],
            &[],
        )
    };

    let rejected = commit("feat: add x");
    let accepted = commit("wip: add x");

    assert_eq!(rejected.code, 1, "{rejected:?}");
    assert!(rejected.stderr.contains("Must be one of: wip"));
    assert_eq!(accepted.code, 0, "{accepted:?}");
}

#[test]
fn hook_mode_works_outside_a_repository() {
    let sandbox = Sandbox::new();
    sandbox.write("message.txt", "feat: add x\n\n# comment\n");

    let run = sandbox.check(&["hook", "message.txt"]);

    assert_eq!(run.code, 0, "{run:?}");
    assert!(run.stdout.is_empty());
}
