//! Reproduces how `git commit` turns the file a `commit-msg` hook receives
//! into the message it stores.

/// The part of the cut line that follows the comment prefix.
const SCISSORS: &str = " ------------------------ >8 ------------------------";

/// The prefixes `core.commentChar = auto` chooses from, in Git's order.
const AUTO_PREFIXES: [&str; 10] = ["#", ";", "@", "!", "$", "%", "^", "&", "|", ":"];

/// The quotation marks around the prefix in Git's hint and its translations.
const QUOTES: [char; 12] = [
    '\'', '"', '‘', '’', '‚', '“', '”', '„', '«', '»', '「', '」',
];

/// How Git is configured to clean up a message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub mode: Mode,
    pub prefix: CommentPrefix,
    /// `commit.verbose`: Git ends the message at a cut line in every mode.
    pub verbose: bool,
}

/// A `commit.cleanup` mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// `strip` when an editor is used, otherwise `whitespace`.
    #[default]
    Default,
    Verbatim,
    Whitespace,
    Strip,
    Scissors,
}

/// What marks a comment line, from `core.commentChar`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommentPrefix {
    Fixed(String),
    /// Git picks a prefix for each message.
    Auto,
}

impl Default for CommentPrefix {
    fn default() -> Self {
        Self::Fixed("#".into())
    }
}

/// Return the message Git will store for the hook file `raw`.
///
/// `may_have_editor` is false when Git told the hook that it did not launch an
/// editor. Git then adds no comments to the file and keeps the ones it finds.
/// That signal, `GIT_EDITOR=:`, is also a setting people use to accept the
/// prepared message unchanged, so a file that holds Git's own comments counts
/// as edited either way.
pub fn clean(raw: &str, settings: &Settings, may_have_editor: bool) -> String {
    let prefix = match &settings.prefix {
        CommentPrefix::Fixed(prefix) => prefix,
        CommentPrefix::Auto => detect_prefix(raw),
    };
    let used_editor = may_have_editor || has_git_comments(raw, prefix);

    // `git cherry-pick --continue` and `git revert --continue` commit without
    // an editor, but always strip comments.
    let mode = if !may_have_editor && has_conflict_list(raw, prefix) {
        Mode::Strip
    } else {
        settings.mode
    };

    // `git commit --verbose` cuts too, but shows only in what Git wrote.
    let is_cut = settings.verbose
        || (mode == Mode::Scissors && used_editor)
        || has_git_cut_line(raw, prefix);
    let message = if is_cut {
        before_cut_line(raw, prefix)
    } else {
        raw
    };

    match (mode, used_editor) {
        (Mode::Verbatim, _) => message.to_owned(),
        (Mode::Strip, _) | (Mode::Default, true) => strip_space(message, Some(prefix)),
        (Mode::Whitespace | Mode::Scissors, _) | (Mode::Default, false) => {
            strip_space(message, None)
        }
    }
}

/// Work out which prefix Git chose from the comments it wrote.
fn detect_prefix(raw: &str) -> &'static str {
    AUTO_PREFIXES
        .into_iter()
        .find(|prefix| has_git_comments(raw, prefix))
        .unwrap_or("#")
}

/// Return whether the file holds the comments Git writes for an editor.
///
/// These are either a cut line or the hint that lines starting with `'#'` will
/// be ignored. The hint is translated, but it always quotes the prefix, and a
/// line that holds only the prefix always follows it.
fn has_git_comments(raw: &str, prefix: &str) -> bool {
    let comments = || raw.lines().filter_map(|line| line.strip_prefix(prefix));

    has_git_cut_line(raw, prefix)
        || (comments().any(|comment| quotes(comment, prefix)) && comments().any(str::is_empty))
}

/// Return whether the file holds the comment in which Git lists the files that
/// had conflicts. Git does not translate it.
fn has_conflict_list(raw: &str, prefix: &str) -> bool {
    raw.contains(&format!("\n{prefix} Conflicts:\n{prefix}\t"))
}

fn quotes(comment: &str, prefix: &str) -> bool {
    comment.match_indices(prefix).any(|(start, _)| {
        comment[..start].ends_with(QUOTES) && comment[start + prefix.len()..].starts_with(QUOTES)
    })
}

/// Return whether Git wrote a cut line, which it follows with an explanation
/// in a comment and the diff. A cut line before other text is content.
fn has_git_cut_line(raw: &str, prefix: &str) -> bool {
    let explanation = format!("{prefix} ");
    cut_lines(raw, prefix)
        .any(|(_, rest)| rest.starts_with(&explanation) || rest.starts_with("diff --git "))
}

/// Drop everything from the first cut line on.
fn before_cut_line<'a>(raw: &'a str, prefix: &str) -> &'a str {
    cut_lines(raw, prefix)
        .next()
        .map_or(raw, |(before, _)| before)
}

/// Return the text before and after each cut line.
fn cut_lines<'a>(raw: &'a str, prefix: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let cut_line = format!("{prefix}{SCISSORS}\n");
    let mut end = 0;
    raw.split_inclusive('\n').filter_map(move |line| {
        let start = end;
        end += line.len();
        (line == cut_line).then(|| (&raw[..start], &raw[end..]))
    })
}

/// `git stripspace`: drop comment lines, trailing whitespace, blank lines at
/// both ends and repeated blank lines.
fn strip_space(message: &str, comment_prefix: Option<&str>) -> String {
    let mut cleaned = String::with_capacity(message.len());
    let mut blank_pending = false;

    for line in message.split('\n') {
        if comment_prefix.is_some_and(|prefix| line.starts_with(prefix)) {
            continue;
        }

        let line = line.trim_end_matches([' ', '\t', '\r']);
        if line.is_empty() {
            blank_pending = true;
            continue;
        }

        if blank_pending && !cleaned.is_empty() {
            cleaned.push('\n');
        }
        blank_pending = false;
        cleaned.push_str(line);
        cleaned.push('\n');
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDITED: &str = "feat: add x  \n\n\n#12 is gone\nbody\n\n\
        # Please enter the message. Lines starting\n# with '#' will be ignored.\n#\n\
        # On branch main\n\
        # ------------------------ >8 ------------------------\n\
        # Do not modify or remove the line above.\ndiff --git a/a b/a\n+x\n";

    fn settings(mode: Mode, prefix: &str) -> Settings {
        Settings {
            mode,
            prefix: CommentPrefix::Fixed(prefix.into()),
            verbose: false,
        }
    }

    fn defaults() -> Settings {
        Settings::default()
    }

    #[test]
    fn editor_file_loses_comments_and_diff() {
        for may_have_editor in [true, false] {
            assert_eq!(
                clean(EDITED, &defaults(), may_have_editor),
                "feat: add x\n\nbody\n"
            );
        }
    }

    #[test]
    fn file_without_an_editor_keeps_hash_lines() {
        let raw = "feat: add x\n\n#123 body \n# note\n";
        assert_eq!(
            clean(raw, &defaults(), false),
            "feat: add x\n\n#123 body\n# note\n"
        );
        assert_eq!(clean(raw, &defaults(), true), "feat: add x\n");
    }

    #[test]
    fn comments_that_git_did_not_write_are_kept_without_an_editor() {
        let cut = format!("feat: add x\n\n#{SCISSORS}\nbody\n");

        let headings = "feat: add x\n\n#### Heading\n#\n# See '#12'\n";

        for raw in [headings, &cut] {
            assert_eq!(clean(raw, &defaults(), false), raw);
        }
    }

    #[test]
    fn message_ends_at_a_cut_line_when_git_cuts_there() {
        let by_user = format!("feat: add x\n#{SCISSORS}\nbody\n");
        let by_git = format!("feat: add x\n#{SCISSORS}\ndiff --git a/a b/a\n");
        let verbose = Settings {
            verbose: true,
            ..Settings::default()
        };

        for (raw, settings, may_have_editor) in [
            (&by_user, settings(Mode::Scissors, "#"), true),
            (&by_user, verbose, false),
            (&by_git, defaults(), true),
        ] {
            assert_eq!(clean(raw, &settings, may_have_editor), "feat: add x\n");
        }
        assert_eq!(
            clean(&by_user, &settings(Mode::Scissors, "#"), false),
            by_user
        );
        assert_eq!(clean(&by_user, &defaults(), true), "feat: add x\nbody\n");
    }

    #[test]
    fn form_feeds_are_not_trailing_whitespace_to_git() {
        let raw = "feat: add x\n\nbody\x0c\nmore\x0b\n";
        assert_eq!(clean(raw, &defaults(), false), raw);
    }

    #[test]
    fn configured_modes_decide_what_is_kept() {
        let raw = "\nfeat: add x \n\n# note\n";
        assert_eq!(clean(raw, &settings(Mode::Verbatim, "#"), true), raw);
        assert_eq!(
            clean(raw, &settings(Mode::Whitespace, "#"), true),
            "feat: add x\n\n# note\n"
        );
        assert_eq!(
            clean(raw, &settings(Mode::Scissors, "#"), true),
            "feat: add x\n\n# note\n"
        );
        assert_eq!(
            clean(raw, &settings(Mode::Strip, "#"), false),
            "feat: add x\n"
        );
    }

    #[test]
    fn comment_prefix_can_be_configured() {
        let raw = "feat: add x\n\n#123 body\n// note\n//\n// more\n";
        assert_eq!(
            clean(raw, &settings(Mode::Default, "//"), true),
            "feat: add x\n\n#123 body\n"
        );
    }

    #[test]
    fn automatic_comment_prefix_is_read_from_the_file() {
        let auto = Settings {
            prefix: CommentPrefix::Auto,
            ..Settings::default()
        };
        let hint = "feat: add x\n\n#123 body\n\n; Lines starting with ';'\n;\n; On main\n";
        let cut = format!("feat: add x\n\n#123 body\n;{SCISSORS}\n; Do not\ndiff\n");
        for raw in [hint, &cut] {
            assert_eq!(clean(raw, &auto, true), "feat: add x\n\n#123 body\n");
        }

        let without_comments = "feat: add x\n\n! note\n";
        assert_eq!(clean(without_comments, &auto, true), without_comments);
    }
}
