//! Loads settings from files and applies them.

mod common;

use common::Sandbox;

fn rules_for(sandbox: &Sandbox, message: &str) -> Vec<String> {
    sandbox
        .check_stdin(message, &["--stdin", "--format", "json"])
        .rules()
}

#[test]
fn repository_settings_override_user_settings() {
    let sandbox = Sandbox::with_repo();
    sandbox.write_user_config(
        "types = ['user']\n[subject]\ncase = 'any'\ndescription_max_length = 5\n",
    );
    sandbox.write(
        ".commit-check.toml",
        "types = ['repo']\n[subject]\ndescription_max_length = 60\n",
    );
    let description = "A".repeat(55);

    assert!(rules_for(&sandbox, &format!("repo: {description}\n")).is_empty());
    assert_eq!(rules_for(&sandbox, "user: x\n"), ["subject-type"]);
}

#[test]
fn repository_settings_apply_in_subdirectories() {
    let sandbox = Sandbox::with_repo();
    sandbox.write(".commit-check.toml", "types = ['repo']\n");
    let subdirectory = sandbox.dir().join("sub");
    std::fs::create_dir(&subdirectory).unwrap();
    sandbox.write("sub/message.txt", "repo: x\n");

    let run = sandbox.check_in(&subdirectory, &["--file", "message.txt"]);

    assert_eq!(run.code, 0, "{run:?}");
}

#[test]
fn user_settings_fall_back_to_the_home_directory() {
    let sandbox = Sandbox::new();
    let home = sandbox.dir().join("home");
    std::fs::create_dir_all(home.join(".config/commit-check")).unwrap();
    sandbox.write(
        "home/.config/commit-check/config.toml",
        "types = ['user']\n",
    );
    sandbox.write("message.txt", "user: x\n");

    for config_home in [None, Some(""), Some("relative")] {
        let mut command = sandbox.checker();
        command.env("HOME", &home).env_remove("XDG_CONFIG_HOME");
        if let Some(value) = config_home {
            command.env("XDG_CONFIG_HOME", value);
        }

        let output = command.args(["--file", "message.txt"]).output().unwrap();

        assert!(output.status.success(), "{config_home:?}: {output:?}");
    }
}

#[test]
fn invalid_settings_exit_with_2_and_name_the_file() {
    for document in ["typos = []\n", "[rules]\nnope = false\n", "types = \n"] {
        let sandbox = Sandbox::with_repo();
        let path = sandbox.write(".commit-check.toml", document);

        for arguments in [&["rules"][..], &["--stdin"], &["hook", "x"]] {
            let run = sandbox.check(arguments);
            assert_eq!(run.code, 2, "{document}: {run:?}");
            assert!(
                run.stderr
                    .contains(path.file_name().unwrap().to_str().unwrap()),
                "{run:?}"
            );
        }
    }
}

#[test]
fn settings_change_the_rules() {
    let long_url = format!("https://example.com/{}", "a".repeat(80));
    let cases = [
        ("scopes = ['api']", "feat(api): x", None),
        ("scopes = ['api']", "feat: x", None),
        ("scopes = ['api']", "feat(ui): x", Some("subject-scope")),
        (
            "[subject]\nmax_length = 10",
            "feat: add x",
            Some("subject-length"),
        ),
        ("[subject]\ncase = 'upper'", "feat: Add x", None),
        (
            "[subject]\ncase = 'upper'",
            "feat: écrire x",
            Some("subject-case"),
        ),
        (
            "[subject]\ncase = 'upper'",
            "feat: add x",
            Some("subject-case"),
        ),
        (
            "[body]\nmax_line_length = 10",
            "feat: x\n\nmore than ten",
            Some("body-line-length"),
        ),
        (
            "[body]\nexempt_urls = false",
            &format!("feat: x\n\n{long_url}"),
            Some("body-line-length"),
        ),
        ("[subject]\nallow_fixup = true", "fixup! any thing.", None),
        ("[subject]\nallow_fixup = true", "squash! any thing.", None),
        (
            "[subject]\nallow_revert = true",
            "Revert \"feat: x\"\n\nThis reverts commit 0123456789.",
            None,
        ),
        (
            "[subject]\nallow_revert = true",
            "Revert \"feat: x\"\n\ntrailing ",
            Some("trailing-whitespace"),
        ),
        (
            "[subject]\nallow_revert = true",
            "Revert the change",
            Some("subject-format"),
        ),
        ("[rules]\nsubject-type = false", "anything: x", None),
        ("[rules]\nsubject-format = false", "no format at all", None),
    ];

    for (settings, message, expected) in cases {
        let sandbox = Sandbox::new();
        sandbox.write_user_config(settings);
        let rules = rules_for(&sandbox, message);
        assert_eq!(
            rules,
            expected.into_iter().collect::<Vec<_>>(),
            "{settings}: {message}"
        );
    }
}

#[test]
fn types_can_be_a_table_of_descriptions() {
    let sandbox = Sandbox::new();
    sandbox.write_user_config(
        "scopes = ['api']\n\
         [types]\nwip = 'Unfinished work'\nfeat = ''\ndeps = ''\n",
    );

    let text = sandbox.check(&["rules"]);
    let json = sandbox.check(&["rules", "--format", "json"]).json();
    let failure = sandbox.check_stdin("fix: x\n", &["--stdin"]);

    assert!(
        text.stdout.contains(
            "- subject-type: The type is one of:\n  \
             - wip: Unfinished work\n  \
             - feat: A new feature\n  \
             - deps\n\
             - subject-scope: "
        ),
        "{text:?}"
    );
    assert_eq!(
        json["config"]["types"],
        serde_json::json!(["wip", "feat", "deps"])
    );
    assert!(
        failure.stdout.contains("Must be one of: wip, feat, deps\n"),
        "{failure:?}"
    );
    assert!(rules_for(&sandbox, "wip: x\n").is_empty());
}

#[test]
fn rules_command_prints_only_active_rules() {
    let sandbox = Sandbox::new();
    let defaults = sandbox.check(&["rules"]);

    sandbox.write_user_config(
        "types = ['one', 'two']\nscopes = ['api']\n\
         [subject]\nmax_length = 60\nallow_revert = true\n\
         [rules]\nloose-lines = false\n",
    );
    let text = sandbox.check(&["rules"]);
    let json = sandbox.check(&["rules", "--format", "json"]).json();

    assert_eq!(defaults.code, 0);
    assert!(defaults.stdout.contains("\n  - fix: A bug fix\n"));
    assert!(defaults.stdout.contains("- loose-lines: "));
    assert!(!defaults.stdout.contains("- subject-scope: "));
    assert!(!defaults.stdout.contains("Revert"));

    assert!(
        text.stdout
            .contains("- subject-type: The type is one of: one, two.")
    );
    assert!(text.stdout.contains("- subject-scope: "));
    assert!(text.stdout.contains("at most 60 characters"));
    assert!(text.stdout.contains("Revert"));
    assert!(!text.stdout.contains("- loose-lines: "));

    let names: Vec<&str> = json["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| rule["rule"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 13);
    assert!(!names.contains(&"loose-lines"));
    assert_eq!(json["config"]["subject"]["max_length"], 60);
}
