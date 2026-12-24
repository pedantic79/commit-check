# Repository Guidelines

## Required checks

Run these from the repository root before considering work complete:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Architecture

- The library (`src/lib.rs`) is pure: strings and settings in, violations out.
  File, environment and Git access belongs to the binary.
- `src/git.rs` is the only module that uses `gix`, whose API is not stable yet.
- Git is the reference for behaviour. Range selection matches `git rev-list`,
  and hook cleanup matches the message `git commit` stores.
- `gix` 0.91 misreads some revisions with a `^@`, `^!` or `^-` suffix, so
  `split_parent_suffix` handles these. When you upgrade `gix`, compare
  `HEAD~2^-` and `a..b^!` with Git before removing it.

## Tests

- Add a regression test with every bug fix.
- Run commands through `Sandbox` in `tests/common/mod.rs`. It isolates them from
  user settings, the user's Git configuration and the network.
- Take expected results for Git behaviour from a real `git` command in the test.

## Documentation

When a rule, setting or option changes, update `README.md` and the text of
`commit-check rules` (`Rule::describe`) with it.
