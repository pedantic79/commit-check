//! Reproduces how `git commit` turns the file a `commit-msg` hook receives
//! into the message it stores.

/// The part of the cut line that follows the comment prefix.
const SCISSORS: &str = " ------------------------ >8 ------------------------";

/// The prefixes `core.commentChar = auto` chooses from, in Git's order.
const AUTO_PREFIXES: [&str; 10] = ["#", ";", "@", "!", "$", "%", "^", "&", "|", ":"];

/// A `commit.cleanup` mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cleanup {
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
pub fn clean(raw: &str, cleanup: Cleanup, prefix: &CommentPrefix, may_have_editor: bool) -> String {
    let prefix = match prefix {
        CommentPrefix::Fixed(prefix) => prefix,
        CommentPrefix::Auto => detect_prefix(raw),
    };
    let used_editor = may_have_editor || has_git_comments(raw, prefix);

    let message = if used_editor {
        before_scissors(raw, prefix)
    } else {
        raw
    };

    match (cleanup, used_editor) {
        (Cleanup::Verbatim, _) => message.to_owned(),
        (Cleanup::Strip, _) | (Cleanup::Default, true) => strip_space(message, Some(prefix)),
        (Cleanup::Whitespace | Cleanup::Scissors, _) | (Cleanup::Default, false) => {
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

    before_scissors(raw, prefix).len() < raw.len()
        || (comments().any(|comment| quotes(comment, prefix)) && comments().any(str::is_empty))
}

/// Return whether `prefix` stands between two punctuation characters.
fn quotes(comment: &str, prefix: &str) -> bool {
    let is_quote =
        |character: Option<char>| character.is_some_and(|c| !c.is_alphanumeric() && c != ' ');

    comment.match_indices(prefix).any(|(start, _)| {
        is_quote(comment[..start].chars().next_back())
            && is_quote(comment[start + prefix.len()..].chars().next())
    })
}

/// Drop the cut line and the diff `git commit --verbose` puts below it.
///
/// Git explains its cut line in a comment on the next line. Without that, the
/// line is part of the message.
fn before_scissors<'a>(raw: &'a str, prefix: &str) -> &'a str {
    let cut_line = format!("{prefix}{SCISSORS}\n");
    let explained = format!("{cut_line}{prefix} ");

    let is_line_start = |start: &usize| *start == 0 || raw[..*start].ends_with('\n');
    raw.match_indices(&explained)
        .map(|(start, _)| start)
        .find(is_line_start)
        .map_or(raw, |start| &raw[..start])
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

    fn hash() -> CommentPrefix {
        CommentPrefix::default()
    }

    #[test]
    fn editor_file_loses_comments_and_diff() {
        for may_have_editor in [true, false] {
            assert_eq!(
                clean(EDITED, Cleanup::Default, &hash(), may_have_editor),
                "feat: add x\n\nbody\n"
            );
        }
    }

    #[test]
    fn file_without_an_editor_keeps_hash_lines() {
        let raw = "feat: add x\n\n#123 body \n# note\n";
        assert_eq!(
            clean(raw, Cleanup::Default, &hash(), false),
            "feat: add x\n\n#123 body\n# note\n"
        );
        assert_eq!(clean(raw, Cleanup::Default, &hash(), true), "feat: add x\n");
    }

    #[test]
    fn comments_that_git_did_not_write_are_kept_without_an_editor() {
        let cut = format!("feat: add x\n\n#{SCISSORS}\nbody\n");

        for raw in ["feat: add x\n\n# Heading\n#\n# See '#12'\n", &cut] {
            assert_eq!(clean(raw, Cleanup::Default, &hash(), false), raw);
        }
    }

    #[test]
    fn form_feeds_are_not_trailing_whitespace_to_git() {
        let raw = "feat: add x\n\nbody\x0c\nmore\x0b\n";
        assert_eq!(clean(raw, Cleanup::Default, &hash(), false), raw);
    }

    #[test]
    fn configured_modes_decide_what_is_kept() {
        let raw = "\nfeat: add x \n\n# note\n";
        assert_eq!(clean(raw, Cleanup::Verbatim, &hash(), true), raw);
        assert_eq!(
            clean(raw, Cleanup::Whitespace, &hash(), true),
            "feat: add x\n\n# note\n"
        );
        assert_eq!(
            clean(raw, Cleanup::Scissors, &hash(), true),
            "feat: add x\n\n# note\n"
        );
        assert_eq!(clean(raw, Cleanup::Strip, &hash(), false), "feat: add x\n");
    }

    #[test]
    fn comment_prefix_can_be_configured() {
        let raw = "feat: add x\n\n#123 body\n// note\n//\n// more\n";
        assert_eq!(
            clean(
                raw,
                Cleanup::Default,
                &CommentPrefix::Fixed("//".into()),
                true
            ),
            "feat: add x\n\n#123 body\n"
        );
    }

    #[test]
    fn automatic_comment_prefix_is_read_from_the_file() {
        let hint = "feat: add x\n\n#123 body\n\n; Lines starting with ';'\n;\n; On main\n";
        let cut = format!("feat: add x\n\n#123 body\n;{SCISSORS}\n; Do not\ndiff\n");
        for raw in [hint, &cut] {
            assert_eq!(
                clean(raw, Cleanup::Default, &CommentPrefix::Auto, true),
                "feat: add x\n\n#123 body\n"
            );
        }

        let without_comments = "feat: add x\n\n! note\n";
        assert_eq!(
            clean(
                without_comments,
                Cleanup::Default,
                &CommentPrefix::Auto,
                true
            ),
            without_comments
        );
    }
}
