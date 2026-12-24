//! All access to Git repositories. No other module uses `gix`.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use commit_check::cleanup::{self, CommentPrefix, Mode};
use gix::ObjectId;
use gix::bstr::BStr;
use gix::revision::plumbing::Spec;
use gix::revision::walk::Sorting;
use gix::traverse::commit::simple::CommitTimeOrder;

const NEWEST_FIRST: Sorting = Sorting::ByCommitTime(CommitTimeOrder::NewestFirst);
const OBJECT_CACHE_BYTES: usize = 4 * 1024 * 1024;

pub struct Repo {
    inner: gix::Repository,
}

/// What the rules need to know about a commit.
pub struct Commit {
    pub id: String,
    pub message: String,
    pub is_merge: bool,
}

impl Repo {
    /// Open the repository around the current directory, or the one `GIT_DIR`
    /// names. Returns `None` when there is no repository.
    pub fn discover() -> Result<Option<Self>> {
        let options = gix::discover::upwards::Options {
            // Git ignores ceilings that do not contain the directory.
            match_ceiling_dir_or_error: false,
            ..Default::default()
        };

        match gix::ThreadSafeRepository::discover_with_environment_overrides_opts(
            ".",
            options,
            |options, _| options,
        ) {
            Ok(repo) => {
                let mut inner = repo.to_thread_local();
                inner.object_cache_size_if_unset(OBJECT_CACHE_BYTES);
                Ok(Some(Self { inner }))
            }
            Err(error) if is_no_repository(&error) => Ok(None),
            Err(error) => Err(anyhow!(error).context("cannot open the Git repository")),
        }
    }

    /// The root of the working tree. A bare repository has none.
    pub fn workdir(&self) -> Option<&Path> {
        self.inner.workdir()
    }

    /// Return whether the next commit concludes a merge.
    pub fn is_merging(&self) -> bool {
        self.inner.git_dir().join("MERGE_HEAD").exists()
    }

    /// Decode a message that Git has not stored yet.
    pub fn decode_message(&self, message: &[u8]) -> String {
        let encoding = self.inner.config_snapshot().string("i18n.commitEncoding");
        decode(message, encoding.as_ref().map(|label| label.as_ref()))
    }

    /// Return how Git is configured to clean up a message from an editor.
    pub fn message_cleanup(&self) -> cleanup::Settings {
        let config = self.inner.config_snapshot();
        let mode = match config.string("commit.cleanup") {
            Some(mode) => match mode.as_slice() {
                b"verbatim" => Mode::Verbatim,
                b"whitespace" => Mode::Whitespace,
                b"strip" => Mode::Strip,
                b"scissors" => Mode::Scissors,
                _ => Mode::Default,
            },
            None => Mode::Default,
        };

        // A boolean, or a level of detail.
        let verbose = config
            .integer("commit.verbose")
            .map(|level| level > 0)
            .or_else(|| config.boolean("commit.verbose"))
            .unwrap_or(false);

        // Both keys set the same value, so the last one in any file wins.
        let prefix = config
            .plumbing()
            .sections_by_name("core")
            .into_iter()
            .flatten()
            .filter(|section| section.header().subsection_name().is_none())
            .flat_map(|section| {
                let body = section.body();
                body.into_iter()
                    .filter(|(name, _)| {
                        name.eq_ignore_ascii_case("commentChar")
                            || name.eq_ignore_ascii_case("commentString")
                    })
                    .map(|(_, value)| value.to_string())
                    .collect::<Vec<_>>()
            })
            .filter(|value| !value.is_empty())
            .last();

        let prefix = match prefix {
            Some(value) if value.eq_ignore_ascii_case("auto") => CommentPrefix::Auto,
            Some(value) => CommentPrefix::Fixed(value),
            None => CommentPrefix::default(),
        };
        cleanup::Settings {
            mode,
            prefix,
            verbose,
        }
    }

    /// Return the commits a revision or range names, newest first.
    ///
    /// A revision that names one commit gives that commit, not its history.
    pub fn select_commits(&self, revision: &str) -> Result<Vec<ObjectId>> {
        let invalid = || format!("invalid Git revision '{revision}'");

        let ids = match split_parent_suffix(revision) {
            Some((base, suffix)) => self.select_by_parents(base, suffix),
            None => self.select_by_spec(revision),
        };
        ids.with_context(invalid)
    }

    fn select_by_spec(&self, revision: &str) -> Result<Vec<ObjectId>> {
        match self.inner.rev_parse(revision)?.detach() {
            Spec::Include(id) => Ok(vec![self.peel(id)?]),
            Spec::Exclude(id) => {
                self.peel(id)?;
                Ok(Vec::new())
            }
            Spec::Range { from, to } => self.walk([self.peel(to)?], [self.peel(from)?]),
            Spec::Merge { theirs, ours } => {
                self.symmetric_difference(self.peel(theirs)?, self.peel(ours)?)
            }
            // `split_parent_suffix` takes the suffixes that produce these.
            Spec::IncludeOnlyParents(_) | Spec::ExcludeParents(_) => {
                bail!("unsupported combination of revisions")
            }
        }
    }

    /// Return the commits reachable from only one of two commits.
    ///
    /// This walks both histories completely. Merge bases would be faster, but
    /// `gix` looks for them beyond the boundary of a shallow clone.
    fn symmetric_difference(&self, left: ObjectId, right: ObjectId) -> Result<Vec<ObjectId>> {
        let reachable =
            |tip| -> Result<HashSet<ObjectId>> { Ok(self.walk([tip], [])?.into_iter().collect()) };
        let selected = &reachable(left)? ^ &reachable(right)?;

        // Walk both sides together to get the newest commits first.
        self.inner
            .rev_walk([left, right])
            .sorting(NEWEST_FIRST)
            .selected(|id| selected.contains(id))?
            .map(|info| Ok(info?.id))
            .collect()
    }

    fn select_by_parents(&self, base: &str, suffix: ParentSuffix) -> Result<Vec<ObjectId>> {
        let id = self.peel(self.inner.rev_parse_single(base)?.detach())?;

        // A shallow clone lacks the parents of the commits at its boundary.
        let is_boundary = self
            .inner
            .shallow_commits()?
            .is_some_and(|commits| commits.contains(&id));
        let parents: Vec<ObjectId> = if is_boundary {
            Vec::new()
        } else {
            let commit = self.inner.find_commit(id)?;
            commit.parent_ids().map(gix::Id::detach).collect()
        };

        match suffix {
            ParentSuffix::OnlyParents => self.walk(parents, []),
            ParentSuffix::WithoutParents => Ok(vec![id]),
            ParentSuffix::WithoutParent(number) => {
                let hidden = number
                    .checked_sub(1)
                    .and_then(|index| parents.get(index))
                    .with_context(|| format!("the commit has no parent number {number}"))?;
                self.walk([id], [*hidden])
            }
        }
    }

    /// Return the commits on branches, tags and remote branches.
    pub fn all_commits(&self) -> Result<Vec<ObjectId>> {
        // `gix` finds no references in other formats, and reports no error.
        let storage = self.inner.config_snapshot().string("extensions.refStorage");
        if let Some(storage) = storage.filter(|storage| *storage != "files") {
            bail!("the repository stores references as '{storage}', which is not supported");
        }

        let references = self.inner.references()?;
        let groups = [
            references.local_branches()?,
            references.tags()?,
            references.remote_branches()?,
        ];

        let mut tips = Vec::new();
        for reference in groups.into_iter().flatten() {
            let mut reference = reference?;
            let name = reference.name().as_bstr().to_string();

            let is_symbolic = reference.target().try_id().is_none();

            let object = match reference.peel_to_id().and_then(|id| id.object()) {
                Ok(object) => object,
                // A remote's HEAD can outlive the branch it points to.
                Err(error) if is_symbolic && error.classify().is_not_found() => continue,
                Err(error) => {
                    return Err(error).with_context(|| format!("cannot resolve '{name}'"));
                }
            };
            // Tags can also name trees and blobs.
            if object.kind == gix::object::Kind::Commit {
                tips.push(object.id);
            }
        }
        self.walk(tips, [])
    }

    pub fn read_commit(&self, id: ObjectId) -> Result<Commit> {
        let commit = self.inner.find_commit(id)?;
        let decoded = commit
            .decode()
            .with_context(|| format!("cannot read commit {id}"))?;

        Ok(Commit {
            id: id.to_string(),
            message: decode(decoded.message, decoded.encoding),
            is_merge: decoded.parents.len() > 1,
        })
    }

    fn walk(
        &self,
        tips: impl IntoIterator<Item = ObjectId>,
        hidden: impl IntoIterator<Item = ObjectId>,
    ) -> Result<Vec<ObjectId>> {
        self.inner
            .rev_walk(tips)
            .sorting(NEWEST_FIRST)
            .with_hidden(hidden)
            .all()?
            .map(|info| Ok(info?.id))
            .collect()
    }

    /// Follow annotated tags to the commit they name.
    fn peel(&self, id: ObjectId) -> Result<ObjectId> {
        let object = self.inner.find_object(id)?.peel_tags_to_end()?;
        if object.kind != gix::object::Kind::Commit {
            bail!("it names a {}, not a commit", object.kind);
        }
        Ok(object.id)
    }
}

/// Decode a message from the encoding Git calls `label`, or from UTF-8.
fn decode(message: &[u8], label: Option<&BStr>) -> String {
    let encoding = label
        .and_then(|label| encoding_rs::Encoding::for_label(label))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode_without_bom_handling(message).0.into_owned()
}

/// A suffix that selects commits by the parents of the one it follows.
enum ParentSuffix {
    /// `^@`: everything reachable from the parents.
    OnlyParents,
    /// `^!`: the commit without anything reachable from its parents.
    WithoutParents,
    /// `^-<n>`: the same for one parent.
    WithoutParent(usize),
}

/// Split a revision such as `HEAD~2^-` before its parent suffix.
///
/// `gix` 0.91 parses these suffixes, but not always as Git does. It reads
/// `HEAD~2^-` as `HEAD^-`, and `a..b^!`, which Git rejects, as `a^!`.
fn split_parent_suffix(revision: &str) -> Option<(&str, ParentSuffix)> {
    let (base, suffix) = revision.rsplit_once('^')?;
    let suffix = match suffix {
        "@" => ParentSuffix::OnlyParents,
        "!" => ParentSuffix::WithoutParents,
        "-" => ParentSuffix::WithoutParent(1),
        _ => ParentSuffix::WithoutParent(suffix.strip_prefix('-')?.parse().ok()?),
    };
    Some((base, suffix))
}

fn is_no_repository(error: &gix::Error) -> bool {
    use gix::discover::upwards::Error;

    matches!(
        error.downcast_any_ref::<Error>(),
        Some(
            Error::NoGitRepository { .. }
                | Error::NoGitRepositoryWithinCeiling { .. }
                | Error::NoGitRepositoryWithinFs { .. }
        )
    )
}
