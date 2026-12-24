//! Checks messages from files and standard input, outside any repository.

mod common;

use commit_check::config::Config;
use commit_check::rules::check;
use common::Sandbox;

const VALID: &str = "feat(auth): add google oauth support

This commit introduces google oauth2 login capabilities. It has been
fully tested and verified.

- User can click the google button to authenticate
- Added oauth flow handling in route middleware
- Automatically retrieves user profile details
";

const MISSING_PARAGRAPH_BREAK: &str = "feat(external): prune unmanaged vendored skills

Detect skill directories missing from sources and plan their removal,
including legacy imports and complete vendored trees. Apply cleanup
removes empty vendor directories and stale state; targeted syncs remain
scoped.
Allow empty source mappings and make sync_external.py executable.
";

/// The cases of the Python script's tests: name, message and violated rules.
/// Comments mark those whose result changed.
const PORTED: &[(&str, &str, &[&str])] = &[
    ("valid message", VALID, &[]),
    (
        "missing paragraph break",
        MISSING_PARAGRAPH_BREAK,
        &["paragraph-break"],
    ),
    (
        "paragraph break",
        "feat(external): prune unmanaged vendored skills\n\n\
         Detect skill directories missing from sources and plan their removal,\n\
         including legacy imports and complete vendored trees.\n\n\
         Allow empty source mappings and make sync_external.py executable.\n",
        &[],
    ),
    (
        "subject too long",
        "feat(auth): add google oauth support for all new customers in our system \
         which is way too long\n",
        &["subject-length", "description-length"],
    ),
    (
        "description too long",
        "feat: add google oauth support for all new customers in our system\n",
        &["description-length"],
    ),
    (
        "invalid type",
        "addition(auth): add google oauth support\n",
        &["subject-type"],
    ),
    (
        "body line too long",
        "feat(auth): add google oauth support\n\nThis body line is fine.\n\
         But this next body line is extremely long and exceeds the seventy-two \
         characters line limit by a significant margin.\n",
        &["body-line-length", "paragraph-break"],
    ),
    // Fix 3: the script rejected this.
    (
        "one-line paragraphs",
        "feat(auth): add google oauth support\n\n\
         This is a single line.\n\nThis is another single line.\n",
        &[],
    ),
    (
        "trailing whitespace",
        "feat(auth): add google oauth support \n\nThis is a body line.\n",
        &["trailing-whitespace"],
    ),
    (
        "merge branch",
        "Merge branch 'main' of github.com:org/repo\n",
        &[],
    ),
    (
        "merge pull request",
        "Merge pull request #456 from owner/feature-branch\n\n\
         This is a description of the PR being merged.\n",
        &[],
    ),
    (
        "merge bypasses other rules",
        "Merge branch 'extremely-long-branch-name-that-definitely-exceeds-\
         seventy-two-characters-limit' of github.com:org/repo \n\n\
         This body line has way more than seventy-two characters to ensure that \
         the body check is skipped.\nThis is another line.\n\n\
         This is a single line paragraph that would normally violate Rule 5.\n",
        &[],
    ),
    // Fix 5: the script accepted the next two, which Git does not generate.
    ("exact merge", "Merge\n", &["subject-format"]),
    (
        "merge with a unicode space",
        "Merge\u{2003}branch 'main'\n",
        &["subject-format"],
    ),
    ("merge colon", "Merge: fix conflict\n", &["subject-type"]),
    (
        "missing space",
        "feat(auth):login\n",
        &["subject-format", "subject-format"],
    ),
    (
        "empty description",
        "feat(auth): \n",
        &["trailing-whitespace", "description-empty"],
    ),
    // Fix 1: the script dropped these lines.
    (
        "comment lines",
        "feat(auth): add google login\n# Comments here\n# More comments\n",
        &["body-separator"],
    ),
    (
        "url block",
        "feat(auth): add google login\n\nThis is a body.\n\nhttps://github.com/issue/1\n",
        &[],
    ),
    (
        "uppercase description",
        "feat(auth): Add google login\n",
        &["subject-case"],
    ),
    (
        "description period",
        "feat(auth): add google login.\n",
        &["description-period"],
    ),
    (
        "bracket scope",
        "feat[auth]: add google login\n",
        &["subject-format"],
    ),
    (
        "unicode space after colon",
        "feat:\u{a0}add google login\n",
        &[],
    ),
    (
        "footers and url",
        "feat(auth): add google oauth login\n\n\
         This adds Google OAuth2 capabilities to the login system. It has been\n\
         fully tested and verified.\n\n\
         BREAKING CHANGE: The old login flow is deprecated.\n\
         Refs: #1234\nhttps://google.com\n",
        &[],
    ),
];

/// The rules a message violates under the default settings.
fn violations(message: &str) -> Vec<String> {
    check(message, false, &Config::default())
        .violations()
        .iter()
        .map(|violation| violation.rule.to_string())
        .collect()
}

fn with_body(body: &str) -> String {
    format!("feat: add a thing\n\n{body}\n")
}

#[test]
fn ported_cases_give_the_same_result_in_every_input_mode() {
    let sandbox = Sandbox::new();

    for (name, message, expected) in PORTED {
        sandbox.write("message.txt", message);

        let runs = [
            sandbox.check(&["--file", "message.txt", "--format", "json"]),
            sandbox.check_stdin(message, &["--stdin", "--format", "json"]),
        ];

        for run in runs {
            assert_eq!(run.rules(), *expected, "{name}");
            assert_eq!(run.code, i32::from(!expected.is_empty()), "{name}");
        }
    }
}

#[test]
fn options_have_short_forms_and_go_before_or_after_a_command() {
    let sandbox = Sandbox::new();
    sandbox.write("message.txt", "wrong\n");

    for arguments in [
        &["-f", "message.txt"][..],
        &["-s"],
        &["--format", "json", "hook", "message.txt"],
        &["hook", "message.txt", "--format", "json"],
    ] {
        let run = sandbox.check_stdin("wrong\n", arguments);
        assert_eq!(run.code, 1, "{arguments:?}: {run:?}");
    }
    assert!(sandbox.check(&["--format", "json", "rules"]).json()["rules"].is_array());
}

// Fix 1
#[test]
fn lines_starting_with_a_hash_are_checked() {
    let long_line = format!("#123 {}", "word ".repeat(20).trim_end());

    assert_eq!(violations(&with_body(&long_line)), ["body-line-length"]);
    assert_eq!(violations("# a heading\n"), ["subject-format"]);
}

// Fix 2
#[test]
fn a_url_that_cannot_be_wrapped_may_exceed_the_limit() {
    let url = format!("https://example.com/{}", "a".repeat(80));

    for body in [
        url.clone(),
        format!("- {url}"),
        format!("Refs: {url}"),
        format!("See {url} for more."),
    ] {
        assert!(violations(&with_body(&body)).is_empty(), "{body}");
    }

    let padded = format!("{} https://example.com/a", "word ".repeat(14));
    assert_eq!(violations(&with_body(&padded)), ["body-line-length"]);
}

// Fix 3
#[test]
fn short_paragraphs_and_code_blocks_are_accepted() {
    for body in [
        "Fix the parser\n\nUpdate the docs",
        "Run the tests\n\n    go test ./...\n    go vet ./...\n\nThen commit",
        "Run the tests\n\n  - one\n  Done.\n  All green\n\nThen commit",
        "First point made.\n\nSecond point made.\n\nThird point made.",
        "Run the tests\n\n    cargo test\n\nThen the linter\n\n\tcargo clippy\n\nDone",
        "Two things changed:\n\n- one\n- two\n\nBoth are safe\n\nBoth are tested",
    ] {
        assert!(violations(&with_body(body)).is_empty(), "{body}");
    }
}

#[test]
fn a_list_written_as_paragraphs_is_rejected() {
    assert_eq!(
        violations(&with_body(
            "Add the parser\n\nUpdate the docs\n\nRemove old code"
        )),
        ["loose-lines"]
    );
}

// Fix 4
#[test]
fn any_git_trailer_is_a_footer() {
    let fragments = "Add the parser\n\nUpdate the docs";

    for trailer in [
        "Resolves: #12",
        "Change-Id: I0123456789",
        "Closes #12",
        "Resolves: #12\n\nReviewed-by: A <a@example.com>",
    ] {
        let message = with_body(&format!("{fragments}\n\n{trailer}"));
        assert!(violations(&message).is_empty(), "{message}");
    }

    // Trailers that end like sentences are not paragraphs without a break.
    let trailers = "Tested-on: macOS etc.\nLink: https://example.com/a";
    assert!(violations(&with_body(trailers)).is_empty());

    // Git also finds trailers after prose, if it wrote one of them itself.
    let mixed = "Free-form note.\nTested-on: Linux.\n  Also macOS.\n  And BSD.\n\
                 Signed-off-by: A <a@example.com>";
    assert!(violations(&with_body(mixed)).is_empty());
}

#[test]
fn trailer_tokens_do_not_hide_prose_from_the_rules() {
    let prose = "Note: this is prose.\nSo is this.\n\nMore text";
    assert_eq!(violations(&with_body(prose)), ["paragraph-break"]);
}

// Fix 5
#[test]
fn only_generated_merge_messages_skip_the_rules() {
    assert_eq!(
        violations("Merge the login and signup flows\n"),
        ["subject-format"]
    );
    assert!(violations("Merge branch 'topic' into main\n").is_empty());
    assert!(violations("Merge tag 'v1.0'\n").is_empty());
}

#[test]
fn revert_and_fixup_subjects_fail_by_default() {
    assert_eq!(violations("Revert \"feat: add x\"\n"), ["subject-format"]);
    assert_eq!(violations("fixup! feat: add x\n"), ["subject-format"]);
}

#[test]
fn windows_line_endings_and_unicode_are_measured_in_characters() {
    let description = "é".repeat(50);
    let line = "語".repeat(72);

    let message = format!("feat: {description}\r\n\r\n{line}\r\n");

    assert!(violations(&message).is_empty());
}

#[test]
fn text_report_shows_the_message_and_every_violation() {
    let sandbox = Sandbox::new();
    sandbox.write("message.txt", "addition: Bad. \n");

    let run = sandbox.check(&["--file", "message.txt"]);

    assert_eq!(run.code, 1);
    assert_eq!(
        run.stdout,
        "FAIL: Commit FILE fails validation rules:\n\
         --- Message ---\n  \
         addition: Bad. \n\
         ---------------\n  \
         - trailing-whitespace: Line 1 has trailing whitespace\n  \
         - subject-type: Commit type 'addition' is invalid. Must be one of: build, \
         chore, ci, docs, feat, fix, perf, refactor, revert, style, test\n  \
         - subject-case: Subject description must start with a lowercase letter\n\n"
    );
}

#[test]
fn text_report_names_the_lines_without_a_paragraph_break() {
    let run = Sandbox::new().check_stdin(MISSING_PARAGRAPH_BREAK, &["--stdin"]);

    assert_eq!(run.code, 1);
    assert!(run.stdout.contains("between lines 6 and 7"), "{run:?}");
}

#[test]
fn empty_message_has_a_compact_report() {
    let run = Sandbox::new().check_stdin("\n\n", &["--stdin"]);

    assert_eq!(run.code, 1);
    assert_eq!(
        run.stdout,
        "FAIL: Commit STDIN fails validation rules:\n  \
         - empty-message: Commit message is empty\n\n"
    );
}

#[test]
fn json_report_locates_each_violation() {
    let sandbox = Sandbox::new();
    let message = "feat: add x\n\nfine\nends with a space \n";

    let failed = sandbox.check_stdin(message, &["--stdin", "--format", "json"]);
    let merge = sandbox.check_stdin("Merge branch 'a'\n", &["--stdin", "--format=json"]);

    assert_eq!(failed.code, 1);
    assert_eq!(
        failed.json(),
        serde_json::json!({
            "passed": false,
            "results": [{
                "source": "STDIN",
                "subject": "feat: add x",
                "passed": false,
                "exemption": null,
                "violations": [{
                    "rule": "trailing-whitespace",
                    "line": 4,
                    "message": "Line 4 has trailing whitespace",
                }],
            }],
        })
    );
    assert_eq!(merge.code, 0);
    assert_eq!(merge.json()["results"][0]["exemption"], "merge");
}

#[test]
fn usage_errors_exit_with_2() {
    let sandbox = Sandbox::new();

    for arguments in [
        &["--unknown"][..],
        &["--file"],
        &["--file", "missing.txt"],
        &["--file", "a.txt", "--stdin"],
        &["--all", "HEAD"],
        &["--stdin", "HEAD"],
        &["hook"],
        &["--stdin", "rules"],
        &["HEAD", "rules"],
        &["hook", "missing.txt"],
    ] {
        let run = sandbox.check(arguments);
        assert_eq!(run.code, 2, "{arguments:?}: {run:?}");
        assert!(run.stdout.is_empty(), "{arguments:?}: {run:?}");
        assert!(!run.stderr.is_empty(), "{arguments:?}: {run:?}");
    }
    assert_eq!(sandbox.check(&["--help"]).code, 0);
}
