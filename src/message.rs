//! Recognises the parts of a commit message: generated subjects, paragraphs,
//! trailers and URLs.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

/// Defines a regular expression that is compiled on first use.
macro_rules! pattern {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(&$pattern).expect("pattern is valid"));
    };
}

pattern!(LIST_ITEM, r"^\s*(?:[-*+^]|[0-9]+[.)])\s+");
pattern!(URL, r"[A-Za-z][A-Za-z0-9+.-]*://\S");
pattern!(URL_LINE, r"^\s*[A-Za-z][A-Za-z0-9+.-]*://\S");
pattern!(WORD, r"\S+");

// Tokens that are footers wherever they start a line.
pattern!(
    KNOWN_FOOTER,
    r"^(?:BREAKING CHANGE|[a-zA-Z0-9_-]+-by|Closes|Refs|Fixes|Addresses):\s"
);

// Any trailer, which counts only in the closing paragraphs. Git separates the
// token with a colon. Issue references such as `Closes #12` do without one.
pattern!(
    TRAILER,
    r"^(?:(?:BREAKING CHANGE|[A-Za-z0-9-]+)[ \t]*:|[A-Za-z0-9-]+ #[0-9]+(?:, (?:[A-Za-z]+ )?#[0-9]+)*\s*$|\(cherry picked from commit )"
);

// Trailers that Git writes itself. One of them is enough for Git to find
// trailers in a closing paragraph that is up to three quarters prose.
pattern!(
    GIT_TRAILER,
    r"^(?:Signed-off-by: |\(cherry picked from commit )"
);

// What has to stay on the same line as a URL: indentation, a list marker, and
// a label such as `Refs:` or `[1]`.
pattern!(
    URL_PREFIX,
    r"^\s*(?:(?:[-*+^]|[0-9]+[.)])\s+)?(?:(?:\[[^\]\s]+\]:?|BREAKING CHANGE:|[A-Za-z0-9-]+:)\s+)?"
);

// `git merge` and `git pull` build the title in `fmt-merge-msg`: quoted names
// grouped by kind, `; ` between repositories, and the target branch.
pattern!(MERGE_SUBJECT, {
    // Branches can contain quotes, and revisions such as `:/some text` spaces.
    const NAME: &str = r"(?:'\S+?'|'[^']+')(?: \(early part\))?";
    const KIND: &str = "(?:(?:remote-tracking )?branch(?:es)?|tags?|commits?)";
    // Only a local path or a `file:` URL can contain spaces.
    const LOCATION: &str = r"(?:\S+|(?:file:|[^\s:]*/).*?)\s*";

    let names = format!("{KIND} {NAME}(?:(?:, | and ){NAME})*");
    let names = format!("(?:HEAD, )?{names}(?:, {names})*(?: of {LOCATION})?");
    let source = format!("(?:HEAD of {LOCATION}|{names})");
    format!(r"^Merge {source}(?:; {source})*(?: into \S+| as '[^']+')?$")
});

// `git pull <location>` without a branch names only the location. A location
// without a slash or a colon, or with a space, looks like prose.
pattern!(MERGE_LOCATION, r"^Merge \S*[:/]\S+(?: into \S+)?$");
pattern!(
    MERGE_PULL_REQUEST,
    r"^Merge pull request #[0-9]+ from \S+/\S+$"
);

pattern!(AUTOSQUASH_SUBJECT, r"^(?:fixup|squash|amend)! ");
pattern!(REVERT_SUBJECT, r#"^(?:Revert|Reapply) ".+"$"#);

/// Split a message into lines, without the blank ones that end it.
pub fn lines(message: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = message
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();

    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines
}

/// Return whether Git or GitHub generated this subject for a merge.
pub fn is_merge_subject(subject: &str) -> bool {
    MERGE_SUBJECT.is_match(subject)
        || MERGE_LOCATION.is_match(subject)
        || MERGE_PULL_REQUEST.is_match(subject)
}

/// Return whether the subject marks a commit for `git rebase --autosquash`.
pub fn is_autosquash_subject(subject: &str) -> bool {
    AUTOSQUASH_SUBJECT.is_match(subject)
}

/// Return whether `git revert` generated this subject.
pub fn is_revert_subject(subject: &str) -> bool {
    REVERT_SUBJECT.is_match(subject)
}

/// Return whether the text ends a sentence, ignoring closing quotes, brackets
/// and Markdown emphasis.
pub fn ends_sentence(text: &str) -> bool {
    text.trim_end_matches(['\'', '"', '`', '*', '_', ')', ']', '}'])
        .ends_with(['.', '!', '?'])
}

/// Return whether a line exceeds `limit` only because of a URL.
///
/// That is the case when a URL, with the marker or label it follows, is itself
/// longer than the limit, and the rest of the line is not.
pub fn is_too_long_for_url(line: &str, limit: usize) -> bool {
    let line_length = line.chars().count();
    let prefix_end = URL_PREFIX.find(line).map_or(0, |prefix| prefix.end());

    WORD.find_iter(line)
        .filter(|word| URL.is_match(word.as_str()))
        .any(|word| {
            let start = if word.start() == prefix_end {
                0
            } else {
                word.start()
            };
            let length = line[start..word.end()].chars().count();
            length > limit && line_length - length <= limit
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Prose,
    List,
    Footer,
    /// Every line is indented by a tab or at least two spaces, like code.
    Indented,
}

/// A paragraph: consecutive lines that are not empty.
#[derive(Debug)]
pub struct Block {
    pub kind: BlockKind,
    pub lines: Range<usize>,
}

/// The body of a message, divided into paragraphs.
pub struct Body {
    pub blocks: Vec<Block>,
    is_prose: Vec<bool>,
}

impl Body {
    pub fn new(lines: &[&str]) -> Self {
        let ranges = paragraphs(lines);
        let closing_blocks = ranges
            .iter()
            .rev()
            .take_while(|range| is_trailer_block(&lines[(*range).clone()]))
            .count();
        let trailers_start = ranges.len() - closing_blocks;
        let last = ranges.len().saturating_sub(1);

        let mut is_prose = vec![false; lines.len()];
        let mut blocks = Vec::with_capacity(ranges.len());
        for (index, range) in ranges.into_iter().enumerate() {
            let block = &lines[range.clone()];
            let kind = if index >= trailers_start {
                BlockKind::Footer
            } else {
                block_kind(block)
            };

            if index < trailers_start && kind != BlockKind::Indented {
                let trailers = trailer_lines(block);
                let has_trailers = index == last && is_mixed_trailer_block(block, &trailers);
                for (offset, line) in block.iter().enumerate() {
                    is_prose[range.start + offset] =
                        is_prose_line(line) && !(has_trailers && trailers[offset]);
                }
            }
            blocks.push(Block { kind, lines: range });
        }

        Self { blocks, is_prose }
    }

    pub fn is_prose_line(&self, index: usize) -> bool {
        self.is_prose[index]
    }
}

fn paragraphs(lines: &[&str]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.is_empty() {
            continue;
        }

        match ranges.last_mut() {
            Some(range) if range.end == index => range.end += 1,
            _ => ranges.push(index..index + 1),
        }
    }
    ranges
}

fn block_kind(lines: &[&str]) -> BlockKind {
    let is_indented = |line: &&str| line.starts_with('\t') || line.starts_with("  ");

    if lines.iter().all(is_indented) {
        BlockKind::Indented
    } else if LIST_ITEM.is_match(lines[0]) {
        BlockKind::List
    } else if is_footer_line(lines[0]) {
        BlockKind::Footer
    } else {
        BlockKind::Prose
    }
}

fn is_prose_line(line: &str) -> bool {
    !line.trim().is_empty() && !LIST_ITEM.is_match(line) && !is_footer_line(line)
}

fn is_footer_line(line: &str) -> bool {
    KNOWN_FOOTER.is_match(line) || URL_LINE.is_match(line)
}

/// Say for each line whether it belongs to a trailer, whose value can continue
/// on indented lines.
fn trailer_lines(lines: &[&str]) -> Vec<bool> {
    let mut is_trailer = false;
    lines
        .iter()
        .map(|line| {
            if !line.starts_with([' ', '\t']) {
                is_trailer = !URL_LINE.is_match(line)
                    && (KNOWN_FOOTER.is_match(line) || TRAILER.is_match(line));
            }
            is_trailer
        })
        .collect()
}

/// Return whether a paragraph holds only trailers and URLs.
fn is_trailer_block(lines: &[&str]) -> bool {
    trailer_lines(lines)
        .iter()
        .zip(lines)
        .all(|(is_trailer, line)| *is_trailer || URL_LINE.is_match(line))
}

/// Return whether Git finds trailers in a closing paragraph that also holds
/// other lines.
fn is_mixed_trailer_block(lines: &[&str], trailer_lines: &[bool]) -> bool {
    let others = trailer_lines.iter().filter(|is_trailer| !**is_trailer);
    let trailers = lines
        .iter()
        .zip(trailer_lines)
        .filter(|(line, is_trailer)| **is_trailer && !line.starts_with([' ', '\t']));

    lines.iter().any(|line| GIT_TRAILER.is_match(line)) && trailers.count() * 3 >= others.count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_merge_subjects_are_recognised() {
        for subject in [
            "Merge branch 'topic'",
            "Merge branch 'topic' into main",
            "Merge branch 'it's' (early part) into main",
            "Merge branches 'a' and 'b'",
            "Merge branches 'a', 'b' and 'c' into next",
            "Merge branch 'a', tag 'v1', commit 'abc'",
            "Merge commit ':/add a thing'",
            "Merge branch 'main' of sibling",
            "Merge branch 'main' of github.com:org/repo ",
            "Merge branches 'a' and 'b' of /srv/repo; branch 'c' of ../other",
            "Merge remote-tracking branch 'origin/main'",
            "Merge remote-tracking branches 'o/a' and 'o/b' into main",
            "Merge tag 'v1.0' into main",
            "Merge tags 'v1' and 'v2'",
            "Merge commit 'HEAD~2'",
            "Merge commit 'abc' as 'vendor/lib'",
            "Merge HEAD of ../other",
            "Merge HEAD, branch 'a' of ../my other",
            "Merge branch 'main' of vendor/other repo",
            "Merge branch 'main' of file:///srv/other repo",
            "Merge https://example.com/repo",
            "Merge ../other into topic",
            "Merge git@example.com:org/repo",
            "Merge pull request #456 from owner/feature-branch",
        ] {
            assert!(is_merge_subject(subject), "{subject}");
        }
    }

    #[test]
    fn written_merge_subjects_are_not_recognised() {
        for subject in [
            "Merge",
            "Merge ",
            "Merge: fix conflict",
            "Merge the login and signup flows",
            "Merge branch handling into one function",
            "Merge branch 'topic' because it is ready",
            "Merge client/server code",
            "Merge note: this is not generated",
            "Merge pull request handling",
            "Merge pull request #42 until the build is green",
            "Merge branch 'x' into one big function.",
            "Merge src/a.rs into src/b.rs because it is small.",
            "Merge /login and /signup flows",
            "Merge HEAD",
            "Merge branch 'x' of https://example.com/project and update tests",
            "Merge HEAD of the queue into the pool",
            "Merge branch 'x' of the old flow because it is ready",
            "Merge commit 'a' and fix 'b'",
            "Merge tag 'v1' because we don't need 'v0'",
            "Merge pull request #42 from memory",
            "Merge\u{2003}branch 'main'",
            "Merged branch 'topic'",
            "merge branch 'topic'",
        ] {
            assert!(!is_merge_subject(subject), "{subject}");
        }
    }

    #[test]
    fn only_a_url_that_fits_on_no_line_excuses_a_long_line() {
        let short_url = "https://example.com/a";
        let long_url = format!("https://example.com/{}", "a".repeat(60));
        let nearly_long_url = format!("https://example.com/{}", "a".repeat(52));
        let prose = "This sentence of plain prose is long enough on its own to exceed the limit";

        for line in [
            long_url.clone(),
            format!("See {long_url} for details."),
            format!("Closes: <{long_url}>"),
            format!("- {nearly_long_url}"),
            format!("Refs: {nearly_long_url}"),
            format!("[1]: {nearly_long_url}"),
        ] {
            assert!(is_too_long_for_url(&line, 72), "{line}");
        }
        for line in [
            prose.to_owned(),
            format!("{prose} {short_url}"),
            format!("[{prose}] {short_url}"),
            format!("{prose} {long_url}"),
            format!("See {nearly_long_url}"),
            format!("{long_url} {long_url}"),
            "a".repeat(80),
        ] {
            assert!(!is_too_long_for_url(&line, 72), "{line}");
        }
    }

    fn kinds(body: &str) -> Vec<BlockKind> {
        Body::new(&lines(body))
            .blocks
            .iter()
            .map(|block| block.kind)
            .collect()
    }

    #[test]
    fn closing_trailers_are_footers() {
        use BlockKind::{Footer, Prose};

        for trailer in [
            "Resolves: #12",
            "Resolves:#12",
            "Change-Id : I123",
            "Closes #12",
            "Closes #12, #13, fixes #14",
            "BREAKING CHANGE: the old flow is gone",
            "Reviewed-by: A <a@example.com>\nLink: https://example.com/1",
            "(cherry picked from commit 0123456789)",
            "Note: a folded value\n  goes on here",
            "https://example.com/1",
            "Resolves: #12\n\nReviewed-by: A <a@example.com>",
        ] {
            let kinds = kinds(&format!("Some prose\n\n{trailer}"));
            assert_eq!(kinds[0], Prose, "{trailer}");
            assert!(kinds[1..].iter().all(|kind| *kind == Footer), "{trailer}");
        }
    }

    #[test]
    fn other_token_lines_are_prose() {
        for body in [
            "Note: this is prose\n\nand so is this",
            "Resolves: #12\nand more prose",
            "Two words: not a token",
            "Issue #12 broke it",
            "Prose first\nResolves: #12",
        ] {
            assert_eq!(kinds(body)[0], BlockKind::Prose, "{body}");
        }
    }

    #[test]
    fn indented_paragraphs_are_not_prose() {
        assert_eq!(
            kinds("Run this\n\n    cargo test\n    cargo doc\n\n- an item\n\n One space"),
            [
                BlockKind::Prose,
                BlockKind::Indented,
                BlockKind::List,
                BlockKind::Prose
            ]
        );
    }
}
