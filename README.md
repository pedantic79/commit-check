# commit-check

Checks commit messages against configurable
[Conventional Commits](https://www.conventionalcommits.org) rules. It checks
commits, ranges, files and standard input, and runs as a `commit-msg` hook.

## Installation

You need a Rust toolchain. In a checkout of this repository, run:

```sh
cargo install --path .
```

Git does not have to be installed, because the tool reads repositories itself.
It does not support SHA-256 repositories, and it cannot select commits in
repositories that store references as reftables.

## Usage

```sh
commit-check                  # the commit at HEAD
commit-check HEAD~2           # one commit, not its history
commit-check main..HEAD       # a range
commit-check --all            # every commit on branches, tags and remote branches
commit-check --file msg.txt   # a message in a file
commit-check --stdin          # a message on standard input
commit-check rules            # print the active rules
```

Ranges can be written as `A..B`, `A...B`, `^A`, `A^@`, `A^!` or `A^-`, and
select the same commits as `git rev-list`, unless commit dates are badly out of
order. `@{upstream}` works only when the upstream is on a remote, not when it is
a local branch. `:/<text>` does not search a detached `HEAD`, but
`HEAD^{/<text>}` does. In both, `.` does not match a line break unless the text
starts with `(?s)`. To check a branch called `hook`, `rules` or `help`, write
`refs/heads/<branch>`.

`--file` and `--stdin` also work outside a repository. They check the message
as it is, like `git commit -F` with `--cleanup=verbatim`, so lines that start
with `#` count as content.

Add `--format json` for output that programs can read. Each entry in `results`
has `source` (the commit hash, `FILE`, `STDIN` or `HOOK`), `subject`,
`passed`, `exemption` (`"merge"`, `"fixup"` or `null`) and `violations`, a list
of `rule`, `line` and `message`.

| Exit code | Meaning                              |
| --------- | ------------------------------------ |
| 0         | Every message passed                 |
| 1         | At least one message broke a rule    |
| 2         | Usage, configuration or Git error    |

## Hook setup

Save this as `.git/hooks/commit-msg` and make it executable:

```sh
#!/bin/sh
exec commit-check hook "$1"
```

To use it in every repository, put it in a directory of your own and set
`git config --global core.hooksPath <directory>`. Git then ignores the hooks in
each repository's `.git/hooks`.

The hook prints nothing when the message passes. When it fails, Git keeps your
message in `.git/COMMIT_EDITMSG`.

Git runs the hook before it cleans up the message, so `commit-check hook` does
the same cleanup first. It follows `commit.cleanup`, `commit.verbose`,
`core.commentChar` and `core.commentString`, and ignores the diff that
`git commit --verbose` adds.
Comment lines are dropped only when Git will drop them: with `git commit -m` or
`-F`, a line such as `#123 is fixed` stays in the message and is checked.

Git does not tell hooks about its command line, which has these consequences:

- The hook misses `--cleanup=<mode>` and settings passed with `git -c`.
- `git commit --amend` on a merge checks the message, so a merge with a subject
  of your own needs `--no-verify`.
- After a conflict, `git commit --no-edit` looks like
  `git cherry-pick --continue`. The hook then drops comment lines, although Git
  keeps them.
- `GIT_EDITOR=:` looks like a commit without an editor. The hook then drops
  comment lines only if the file contains the hint Git writes for editors,
  which `--no-status` and `commit.status = false` leave out.

## Configuration

Settings come from these files. Each one overrides only the keys it sets:

1. Built-in defaults
2. `$XDG_CONFIG_HOME/commit-check/config.toml`, or
   `~/.config/commit-check/config.toml` if the variable is not set
3. `.commit-check.toml` at the root of the repository's working tree

An unknown key is an error. These are all the settings, with their defaults:

```toml
types = [
  "build", "chore", "ci", "docs", "feat", "fix",
  "perf", "refactor", "revert", "style", "test",
]
scopes = []                   # accepted scopes; empty accepts any scope

[subject]
max_length = 72
description_max_length = 50   # without the type and scope
case = "lower"                # first letter: "lower", "upper" or "any"
allow_fixup = false           # accept fixup!, squash! and amend! commits
allow_revert = false          # accept the subjects `git revert` writes

[body]
max_line_length = 72
exempt_urls = true            # accept lines too long only because of a URL

[rules]                       # set a rule to false to turn it off
# loose-lines = false
```

To describe your own types, make `types` a table instead of a list:

```toml
[types]
feat = "A new feature"
fix = "A bug fix"
wip = "Unfinished work, squashed before merge"
```

`commit-check rules` prints the descriptions. The default types have built-in
ones, which also apply in a list or if you leave the description empty (`""`).
Either form replaces all earlier types, so name every type you want to accept.
Put `[types]` after `scopes`, because TOML reads the keys below it as types.

With `allow_fixup`, those commits are not checked at all. With `allow_revert`,
subjects such as `Revert "feat: add login"` and `Reapply "feat: add login"` are
accepted, and the body is still checked.

## Rules

`commit-check rules` prints the rules with your settings applied, which is
useful for agents that write commit messages.

| Rule                  | Requirement                                             |
| --------------------- | ------------------------------------------------------- |
| `empty-message`       | The message is not empty                                |
| `trailing-whitespace` | No line ends with a space or a tab                      |
| `subject-length`      | The subject line is within `subject.max_length`         |
| `subject-format`      | The subject is `<type>[(scope)][!]: <description>`      |
| `subject-type`        | The type is in `types`                                  |
| `subject-scope`       | The scope, if there is one, is in `scopes`              |
| `description-empty`   | The description is not empty                            |
| `description-length`  | It is within `subject.description_max_length`           |
| `description-period`  | It does not end with a period                           |
| `subject-case`        | Its first letter follows `subject.case`                 |
| `body-separator`      | A blank line separates the subject and the body         |
| `body-line-length`    | Body lines are within `body.max_line_length`            |
| `paragraph-break`     | Paragraphs are separated by a blank line                |
| `loose-lines`         | Lists are marked as lists                               |

Lengths are counted in characters, not bytes.

### Merges

A commit with several parents passes unless its message is empty, and so does a
message that concludes a merge in the hook. Elsewhere, a merge is recognised
only by the subjects that Git and GitHub generate, such as
`Merge branch 'topic' into main` or `Merge pull request #1 from owner/topic`.
`Merge the login flows` is checked like any other message.

A `git pull` that names only a location gives a subject such as
`Merge ../other`. With `--file` and `--stdin`, it is recognised only if the
location contains a slash or a colon, and no spaces.

### `body-line-length` and URLs

A URL cannot be wrapped. A line may exceed the limit if a URL on it, together
with a list marker or label before it such as `- `, `Refs: ` or `[1] `, is longer
than the limit, and the rest of the line is not. A long sentence that contains
a short URL still has to be wrapped.

### `paragraph-break`

This rule reports a line that ends a sentence and is followed by more prose,
although the next word would have fit on the line. The lines are either two
paragraphs without a blank line or one paragraph that needs reflowing. Footers,
indented blocks and lines that start a list item are not prose.

### `loose-lines`

This rule reports three or more one-line paragraphs in a row that do not end
like a sentence or with a colon:

```text
feat: rework login

Add the form

Validate the email

Remove the old page
```

They are list items without markers, which is also what several `-m` options
produce. One or two short paragraphs pass, and so do full sentences. A list, an
indented block, a footer or a longer paragraph ends the row, so prose around a
code block passes. A block is indented if each line starts with a tab or at
least two spaces.

### Footers

Any [Git trailer](https://git-scm.com/docs/git-interpret-trailers), such as
`Resolves: #12`, is a footer when the message ends with paragraphs that hold
only trailers and URLs. `Closes #12` without a colon counts too. As in Git, the
last paragraph can also mix trailers with other lines if one of the trailers is
`Signed-off-by:` or `(cherry picked from commit ...)`.

Footers are not prose, so `paragraph-break` and `loose-lines` skip them.
`Refs:`, `Closes:`, `Fixes:`, `Addresses:`, `BREAKING CHANGE:` and `...-by:` are
footers anywhere in the body.
