//! Checks commits selected from repositories.

mod common;

use std::process::Command;

use common::{Sandbox, run_with_input};

fn json(sandbox: &Sandbox, revision: &str) -> common::Run {
    sandbox.check(&[revision, "--format", "json"])
}

/// A history with merges of two and three parents, two roots, tags, and dates
/// that do not follow the order of the commits.
fn graph() -> Sandbox {
    // Each commit is a branch, its date and its parents.
    const COMMITS: [(&str, u32, &[&str]); 11] = [
        ("a", 100, &[]),
        ("b", 200, &["a"]),
        ("c", 150, &["a"]),
        ("d", 400, &["b", "c"]),
        ("other", 50, &[]),
        ("e", 300, &["c"]),
        ("f", 500, &["d", "e", "other"]),
        ("g", 450, &["f"]),
        ("h", 90, &["g"]),
        ("i", 600, &["e"]),
        ("main", 700, &["h", "i"]),
    ];

    let mut stream = String::new();
    for (index, (branch, time, parents)) in COMMITS.iter().enumerate() {
        stream += &format!("commit refs/heads/{branch}\nmark :{}\n", index + 1);
        stream += &format!(
            "committer T <t@example.com> {} +0000\n",
            1_700_000_000 + time
        );
        stream += "data 11\nfeat: add x\n";
        for (position, parent) in parents.iter().enumerate() {
            let command = if position == 0 { "from" } else { "merge" };
            stream += &format!("{command} refs/heads/{parent}\n");
        }
        stream += "\n";
    }

    let sandbox = Sandbox::with_repo();
    let mut import: Command = sandbox.command("git");
    import.args(["fast-import", "--quiet"]);
    let run = run_with_input(import, stream.as_bytes());
    assert_eq!(run.code, 0, "{run:?}");

    sandbox.git(&["tag", "--annotate", "--message=x", "annotated", "d"]);
    sandbox.git(&["tag", "light", "e"]);
    sandbox
}

#[test]
fn ranges_select_the_same_commits_as_git() {
    let sandbox = graph();

    for range in [
        "a..main",
        "main..a",
        "annotated..main",
        "light..annotated",
        "b...c",
        "main...light",
        "other...a",
        "main~2..",
        "..a",
        "^main",
        "main^@",
        "main^!",
        "main^-",
        "main^-2",
        "main~3^@",
        "main~3^!",
        "main~3^-",
        "main~3^-3",
        "main^2~1^-",
        "annotated^-",
        "main..main",
    ] {
        let expected = sandbox.git(&["rev-list", range]);
        let expected: Vec<&str> = expected.lines().collect();

        let run = json(&sandbox, range);

        assert_eq!(run.sources(), expected, "{range}");
        assert_eq!(run.code, 0, "{range}: {run:?}");
    }
}

#[test]
fn a_single_revision_selects_one_commit() {
    let sandbox = graph();

    for revision in ["HEAD", "main~2", "main^2", "main~1^0", "light", "annotated"] {
        let expected = sandbox.git(&["rev-parse", &format!("{revision}^{{commit}}")]);
        assert_eq!(json(&sandbox, revision).sources(), [expected], "{revision}");
    }

    let short_hash = sandbox.git(&["rev-parse", "--short", "main~2"]);
    assert_eq!(json(&sandbox, &short_hash).sources().len(), 1);
}

#[test]
fn revisions_can_search_messages_with_a_regular_expression() {
    let sandbox = Sandbox::with_repo();
    for (time, message) in (1..).zip(["fix: a parser", "docs: fix: a.b", "fix: axb", "ci: x"]) {
        sandbox.commit(message, time);
    }

    for revision in ["HEAD^{/a.b}", ":/a.b", "HEAD^{/^fix}", ":/^docs"] {
        let expected = sandbox.git(&["rev-parse", revision]);
        assert_eq!(json(&sandbox, revision).sources(), [expected], "{revision}");
    }
}

#[test]
fn the_boundary_of_a_shallow_clone_has_no_parents() {
    let sandbox = graph();
    let url = format!("file://{}", sandbox.dir().display());
    sandbox.git(&[
        "clone",
        "--quiet",
        "--depth=1",
        "--no-single-branch",
        &url,
        "shallow",
    ]);
    let shallow = sandbox.dir().join("shallow");

    let range = "HEAD...origin/h";
    let expected = sandbox.git(&["-C", "shallow", "rev-list", range]);
    let symmetric = sandbox.check_in(&shallow, &[range, "--format", "json"]);
    assert_eq!(symmetric.sources(), expected.lines().collect::<Vec<_>>());

    let parents = sandbox.check_in(&shallow, &["HEAD^@"]);
    let without_parent = sandbox.check_in(&shallow, &["HEAD^-"]);

    assert_eq!(parents.code, 0, "{parents:?}");
    assert_eq!(parents.stdout, "No commits found to check.\n");
    assert_eq!(without_parent.code, 2, "{without_parent:?}");
}

#[test]
fn invalid_revisions_are_errors() {
    let sandbox = graph();

    for revision in [
        "missing",
        "missing..HEAD",
        "HEAD..missing",
        "main~99",
        "main^3",
        "main^-3",
        "main^-0",
        "main^{tree}",
        "a..main^!",
        "a..main^@",
        "a..main^-",
    ] {
        let run = sandbox.check(&[revision]);
        assert_eq!(run.code, 2, "{revision}: {run:?}");
        assert!(run.stdout.is_empty(), "{revision}: {run:?}");
        assert!(
            run.stderr
                .starts_with(&format!("Error: invalid Git revision '{revision}'")),
            "{revision}: {run:?}"
        );
    }
}

#[test]
fn commits_are_checked_and_standard_input_is_ignored() {
    let sandbox = Sandbox::with_repo();
    let first = sandbox.commit("feat: add first file", 1);
    let second = sandbox.commit("invalid commit subject", 2);

    let valid = sandbox.check_stdin("bad stdin", &["HEAD~1"]);
    let invalid = sandbox.check(&["HEAD~1..HEAD"]);
    let default = sandbox.check(&["--format", "json"]);
    let empty = sandbox.check(&["HEAD..HEAD"]);

    assert_eq!(valid.code, 0, "{valid:?}");
    assert_eq!(
        valid.stdout,
        format!(
            "PASS: Commit {} satisfies validation rules.\n",
            &first[..10]
        )
    );
    assert_eq!(invalid.code, 1);
    assert!(invalid.stdout.contains("subject-format"), "{invalid:?}");
    assert_eq!(default.sources(), [second]);
    assert_eq!(empty.code, 0);
    assert_eq!(empty.stdout, "No commits found to check.\n");
}

// Fix 1
#[test]
fn hash_lines_in_commits_are_checked() {
    let sandbox = Sandbox::with_repo();
    sandbox.commit(&format!("feat: add x\n\n#123 {}", "a".repeat(80)), 1);

    assert_eq!(json(&sandbox, "HEAD").rules(), ["body-line-length"]);
}

#[test]
fn a_commit_with_two_parents_is_a_merge_whatever_its_message() {
    let sandbox = Sandbox::with_repo();
    sandbox.commit("feat: add base", 1);
    sandbox.git(&["checkout", "--quiet", "-b", "topic"]);
    sandbox.commit("feat: add topic", 2);
    sandbox.git(&["checkout", "--quiet", "main"]);
    sandbox.git(&["merge", "--quiet", "--no-ff", "-m", "invalid", "topic"]);

    let commit = sandbox.check(&[]);
    let all = sandbox.check(&["--all"]);
    let stdin = sandbox.check_stdin("invalid\n", &["--stdin"]);

    assert_eq!(commit.code, 0, "{commit:?}");
    assert!(commit.stdout.contains("is a merge commit (allowed)"));
    assert_eq!(all.code, 0, "{all:?}");
    assert_eq!(stdin.code, 1);
}

// Fix 5
#[test]
fn messages_git_generates_for_merges_are_accepted() {
    let sandbox = Sandbox::with_repo();
    sandbox.commit("feat: add base", 1);
    for branch in ["one", "it's", "three"] {
        sandbox.git(&["checkout", "--quiet", "-b", branch, "main"]);
        sandbox.commit("feat: add part", 2);
        sandbox.commit("feat: add more", 3);
    }
    sandbox.git(&["tag", "v1", "one"]);
    sandbox.git(&["update-ref", "refs/remotes/origin/x", "one"]);
    sandbox.git(&["clone", "--quiet", "--branch=one", ".", "remote"]);
    sandbox.git(&["checkout", "--quiet", "-b", "target", "main"]);

    for arguments in [
        &["merge", "one"][..],
        &["merge", "it's"],
        &["merge", "one~1"],
        &["merge", "v1"],
        &["merge", "origin/x"],
        &["merge", "one^{commit}"],
        &["merge", "one", "it's"],
        &["merge", "one", "it's", "three"],
        &["merge", "it's", "v1"],
        &["pull", "--no-rebase", "./remote"],
        &["pull", "--no-rebase", "./remote", "one"],
        &["pull", "--no-rebase", "./remote", "refs/tags/v1"],
        &["pull", "--no-rebase", ".", "one", "three"],
    ] {
        sandbox.git(&["reset", "--quiet", "--hard", "main"]);
        let mut command = arguments.to_vec();
        command.splice(1..1, ["--quiet", "--no-ff", "--no-edit"]);

        sandbox.git(&command);
        let message = sandbox.git(&["log", "-1", "--format=%B"]);
        let run = sandbox.check_stdin(&message, &["--stdin", "--format", "json"]);

        assert!(message.starts_with("Merge "), "{arguments:?}: {message}");
        assert_eq!(
            run.json()["results"][0]["exemption"],
            "merge",
            "{arguments:?}: {message}"
        );
    }
}

// Fix 6
#[test]
fn all_covers_only_branches_tags_and_remotes() {
    let sandbox = Sandbox::with_repo();
    let mut expected = vec![sandbox.commit("feat: add base", 1)];
    for (index, reference) in [
        "refs/heads/topic",
        "refs/tags/v1",
        "refs/remotes/origin/main",
        "refs/t3/checkpoint",
        "refs/codex/turn",
        "refs/stash",
        "refs/notes/commits",
    ]
    .into_iter()
    .enumerate()
    {
        sandbox.git(&["checkout", "--quiet", "--detach", "main"]);
        let id = sandbox.commit("wrong", 10 - index as u32);
        sandbox.git(&["update-ref", reference, &id]);
        if index < 3 {
            expected.insert(index, id);
        }
    }
    sandbox.git(&["checkout", "--quiet", "main"]);
    // A tag of a tree, and remote HEADs that lead to a branch that is gone.
    sandbox.git(&["tag", "tree", "main^{tree}"]);
    for (name, target) in [("alias", "old"), ("HEAD", "alias")] {
        let [name, target] = [name, target].map(|name| format!("refs/remotes/origin/{name}"));
        sandbox.git(&["symbolic-ref", &name, &target]);
    }

    let run = sandbox.check(&["--all", "--format", "json"]);

    assert_eq!(run.code, 1);
    assert_eq!(run.sources(), expected);
}

#[test]
fn all_is_an_error_when_references_cannot_be_read() {
    let sandbox = Sandbox::new();
    sandbox.git(&["init", "--quiet", "--ref-format=reftable"]);
    sandbox.commit("wrong", 1);

    let run = sandbox.check(&["--all"]);

    assert_eq!(run.code, 2, "{run:?}");
    assert!(run.stderr.contains("reftable"), "{run:?}");
}

#[test]
fn messages_in_other_encodings_are_decoded() {
    let sandbox = Sandbox::with_repo();
    let mut message = b"feat: add x\n\n".to_vec();
    // 50 characters in 100 bytes.
    message.extend(b"\x93\xfa".repeat(50));
    std::fs::write(sandbox.dir().join("message.txt"), message).unwrap();
    sandbox.git(&[
        "-c",
        "i18n.commitEncoding=Shift_JIS",
        "commit",
        "--quiet",
        "--allow-empty",
        "--file=message.txt",
    ]);

    assert_eq!(sandbox.check(&[]).code, 0);
}

#[test]
fn empty_repository_has_no_commits() {
    let sandbox = Sandbox::with_repo();

    let all = sandbox.check(&["--all"]);
    let head = sandbox.check(&[]);

    assert_eq!(all.code, 0);
    assert_eq!(all.stdout, "No commits found to check.\n");
    assert_eq!(head.code, 2);
}

#[test]
fn revisions_need_a_repository() {
    let run = Sandbox::new().check(&[]);

    assert_eq!(run.code, 2);
    assert!(run.stdout.is_empty());
    assert!(run.stderr.contains("not in a Git repository"), "{run:?}");
}
