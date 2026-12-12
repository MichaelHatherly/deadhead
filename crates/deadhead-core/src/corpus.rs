//! The files a scan reads: roots resolved to the source files a grammar claims, with
//! ignored paths dropped before anything is parsed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::diff::IgnoredPaths;
use crate::digest_cache::DigestCache;
use crate::generated::{CommentSyntax, SkipReason, SkippedFile, SourceLimits, screen};
use crate::gitattributes::{Linguist, LinguistAttributes, marked_by_attributes};
use crate::ignore::IgnoreSet;
use crate::libraries::normalize;
use crate::profile::GrammarSource;

/// Why a set of roots cannot be collected.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CorpusError {
    #[error("no paths given")]
    NoPaths,
    #[error("no such path {}", path.display())]
    NoSuchPath { path: PathBuf },
    #[error(
        "no language claims {}; a `[languages.<name>]` table's `extensions` registers its type",
        path.display()
    )]
    UnknownLanguage { path: PathBuf },
    /// The I/O error is part of the message, so it is not also chained as a source.
    #[error("{}: {error}", path.display())]
    Io { path: PathBuf, error: io::Error },
}

/// A scan's files: the ones to parse, the ones carrying an extension deadhead recognises but no
/// grammar it ships can parse, and the ones a walk left out as generated, vendored or too
/// large, the last two for the caller to report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Corpus {
    pub files: Vec<PathBuf>,
    pub skipped: Vec<PathBuf>,
    /// In path order.
    pub skipped_files: Vec<SkippedFile>,
}

/// What a scan's walk admits: the paths `ignore` matches and the files `limits` withholds
/// are left out, and `grammars` says which files are source. A walk may also force one
/// `language` on a named file, keep each file's generated-marker verdict in `cache`, and
/// prune what `git` ignores.
pub struct CorpusWalk<'a, G> {
    ignore: &'a IgnoreSet,
    limits: &'a SourceLimits,
    grammars: &'a G,
    language: Option<&'a str>,
    cache: Option<&'a DigestCache>,
    git: Option<&'a dyn IgnoredPaths>,
}

impl<'a, G: GrammarSource> CorpusWalk<'a, G> {
    pub fn new(ignore: &'a IgnoreSet, limits: &'a SourceLimits, grammars: &'a G) -> Self {
        Self {
            ignore,
            limits,
            grammars,
            language: None,
            cache: None,
            git: None,
        }
    }

    /// This walk taking a named file as `language` whatever its extension, when given.
    #[must_use]
    pub fn with_language(mut self, language: Option<&'a str>) -> Self {
        self.language = language;
        self
    }

    /// This walk keeping each file's generated-marker verdict in `cache`, so a later walk of
    /// an unchanged file reads no bytes of it.
    #[must_use]
    pub fn with_cache(mut self, cache: Option<&'a DigestCache>) -> Self {
        self.cache = cache;
        self
    }

    /// This walk pruning the paths `git` ignores, when given.
    #[must_use]
    pub fn with_git(mut self, git: Option<&'a dyn IgnoredPaths>) -> Self {
        self.git = git;
        self
    }

    /// Resolves `roots` into the unique files to parse, in a fixed order. A directory is
    /// walked for source a grammar claims, pruning dot-directories, other repositories nested
    /// in it, the paths `git` ignores, and the paths `ignore` matches relative to that
    /// directory, and leaving out the files `limits` withholds. A named file is taken as-is,
    /// ignore patterns and limits included, but only when its language can be inferred or
    /// `language` forces one.
    pub fn collect<P: AsRef<Path>>(&self, roots: &[P]) -> Result<Corpus, CorpusError> {
        if roots.is_empty() {
            return Err(CorpusError::NoPaths);
        }
        let mut corpus = Corpus::default();
        for root in roots {
            self.add_root(root.as_ref(), &mut corpus)?;
        }
        dedup(&mut corpus.files);
        drop_aliases(&mut corpus.files);
        dedup(&mut corpus.skipped);
        corpus.skipped_files.sort();
        corpus.skipped_files.dedup_by(|a, b| a.path == b.path);
        for path in corpus.files.iter_mut().chain(&mut corpus.skipped) {
            *path = slash_separated(path);
        }
        for skipped in &mut corpus.skipped_files {
            skipped.path = slash_separated(&skipped.path);
        }
        Ok(corpus)
    }

    /// Adds what `path`, one root, holds to `corpus`: a directory's walk, or a named file.
    fn add_root(&self, path: &Path, corpus: &mut Corpus) -> Result<(), CorpusError> {
        if !path.exists() {
            return Err(CorpusError::NoSuchPath {
                path: path.to_owned(),
            });
        }
        if path.is_dir() {
            let walk = Walk {
                root: path,
                ignore: self.ignore,
                git: GitView::new(self.git, path),
                limits: self.limits,
                grammars: self.grammars,
            };
            let mut walked = Corpus::default();
            walk.dir(path, &mut Vec::new(), &mut walked)?;
            self.screen_files(walked.files, corpus);
            corpus.skipped.extend(walked.skipped);
            corpus.skipped_files.extend(walked.skipped_files);
        } else if self.language.is_none() && self.grammars.unparseable_reason(path).is_some() {
            corpus.skipped.push(path.to_owned());
        } else if self.language.is_none() && self.grammars.for_path(path).is_none() {
            return Err(CorpusError::UnknownLanguage {
                path: path.to_owned(),
            });
        } else {
            corpus.files.push(path.to_owned());
        }
        Ok(())
    }

    /// Adds each of `files` to `out`, as a file to parse or, when [`screen`] withholds it,
    /// as a skipped one, reading comments as the language `grammars` gives each file writes
    /// them. The files are opened across the pool, and keep their order.
    fn screen_files(&self, files: Vec<PathBuf>, out: &mut Corpus) {
        let syntaxes: Vec<_> = files
            .iter()
            .map(|path| CommentSyntax::of(self.grammars.for_path(path)))
            .collect();
        let (limits, cache) = (self.limits, self.cache);
        let screened: Vec<_> = files
            .into_par_iter()
            .zip(syntaxes)
            .map(|(path, syntax)| (screen(&path, syntax, limits, cache), path))
            .collect();
        for (reason, path) in screened {
            match reason {
                Some(reason) => out.skipped_files.push(SkippedFile { path, reason }),
                None => out.files.push(path),
            }
        }
    }
}

/// `path` relative to `root` when under it, else as given, in the `/`-separated spelling
/// findings report.
pub fn relative_slashed(path: &Path, root: &Path) -> String {
    slash_separated(path.strip_prefix(root).unwrap_or(path))
        .to_string_lossy()
        .into_owned()
}

/// `path` with `/` separators, the spelling findings report a file in on every platform, so
/// a baseline or directive written on one platform matches on another. A verbatim
/// (`\\?\`) Windows path reads `/` as part of a name, so it keeps its separators.
pub(crate) fn slash_separated(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if cfg!(windows) && !text.starts_with(r"\\?\") {
        PathBuf::from(text.replace('\\', "/"))
    } else {
        path.to_owned()
    }
}

/// A directory walk from `root`: what it prunes and which files it lists.
struct Walk<'a, G> {
    root: &'a Path,
    ignore: &'a IgnoreSet,
    git: Option<GitView<'a>>,
    limits: &'a SourceLimits,
    grammars: &'a G,
}

impl<G: GrammarSource> Walk<'_, G> {
    /// Walks `dir`, a directory's files before its subdirectories, each level in name
    /// order. A symlinked directory is not followed, so a link cycle cannot recurse. A
    /// directory below the root holding a `.git` entry is another repository, a submodule or
    /// a nested clone, and is left out as git leaves it out of this one's tree.
    /// `attributes` holds the `.gitattributes` of `dir`'s ancestors within the walk, root
    /// first.
    fn dir(
        &self,
        dir: &Path,
        attributes: &mut Vec<LinguistAttributes>,
        out: &mut Corpus,
    ) -> Result<(), CorpusError> {
        let io_error = |error| CorpusError::Io {
            path: dir.to_owned(),
            error,
        };
        let mut entries = fs::read_dir(dir)
            .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            .map_err(io_error)?;
        if dir != self.root && entries.iter().any(|e| e.file_name() == GIT_ENTRY) {
            return Ok(());
        }
        entries.sort_by_key(fs::DirEntry::file_name);
        let pushed = self
            .linguist_attributes(dir, &entries)
            .map(|a| attributes.push(a))
            .is_some();
        let mut subdirs = Vec::new();
        for entry in entries {
            let path = entry.path();
            let file_type = entry.file_type().map_err(io_error)?;
            if !file_type.is_dir() {
                self.file(path, file_type.is_symlink(), attributes, out);
                continue;
            }
            if pruned_dir(self.root, &path, self.ignore).is_none()
                && !git_ignores(self.git.as_ref(), &relative(self.root, &path), true)
            {
                subdirs.push(path);
            }
        }
        for sub in subdirs {
            self.dir(&sub, attributes, out)?;
        }
        if pushed {
            attributes.pop();
        }
        Ok(())
    }

    /// The lines of the `.gitattributes` among `dir`'s `entries` on the linguist attributes
    /// whose files the walk leaves out.
    fn linguist_attributes(
        &self,
        dir: &Path,
        entries: &[fs::DirEntry],
    ) -> Option<LinguistAttributes> {
        let wanted: Vec<Linguist> = Linguist::ALL
            .into_iter()
            .filter(|&a| !self.scans(a))
            .collect();
        let listed = entries.iter().any(|e| e.file_name() == ".gitattributes");
        if wanted.is_empty() || !listed {
            return None;
        }
        let file = dir.join(".gitattributes");
        LinguistAttributes::read(&file, relative(self.root, dir), &wanted)
    }

    /// Whether the walk reads the files `attribute` marks anyway.
    fn scans(&self, attribute: Linguist) -> bool {
        match attribute {
            Linguist::Generated => self.limits.scan_generated,
            Linguist::Vendored => self.limits.scan_vendored,
        }
    }

    /// Lists `path`, a directory entry that is not a directory, as a file to parse or one
    /// to report skipped, unless no grammar knows its extension, `ignore` matches it or git
    /// ignores it. A
    /// symlink counts only when it resolves to a file, so a dangling one holds no source.
    /// A file `attributes` marks generated or vendored is skipped with that reason.
    fn file(
        &self,
        path: PathBuf,
        symlink: bool,
        attributes: &[LinguistAttributes],
        out: &mut Corpus,
    ) {
        if symlink && !path.is_file() {
            return;
        }
        let claimed = self.grammars.for_path(&path).is_some();
        if !claimed && self.grammars.unparseable_reason(&path).is_none() {
            return;
        }
        let rel = relative(self.root, &path);
        if self.ignore.is_ignored(&rel, false) || git_ignores(self.git.as_ref(), &rel, false) {
            return;
        }
        if !claimed {
            out.skipped.push(path);
        } else if let Some(reason) = linguist_reason(attributes, &rel) {
            out.skipped_files.push(SkippedFile { path, reason });
        } else {
            out.files.push(path);
        }
    }
}

/// Why `attributes` leave `rel` out, generated before vendored.
fn linguist_reason(attributes: &[LinguistAttributes], rel: &str) -> Option<SkipReason> {
    Linguist::ALL.into_iter().find_map(|attribute| {
        let file = marked_by_attributes(attributes, rel, attribute)?.to_owned();
        Some(match attribute {
            Linguist::Generated => SkipReason::LinguistGenerated { attributes: file },
            Linguist::Vendored => SkipReason::LinguistVendored { attributes: file },
        })
    })
}

/// The entry marking a directory as a repository of its own.
const GIT_ENTRY: &str = ".git";

/// Why a directory walk from `root` reads no file at or under `path`, a path below it that
/// exists: what pruned it before the walk reached it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeftOut {
    /// `dir`, at or above the path, holds a `.git` entry: another repository.
    NestedRepository { dir: PathBuf },
    /// `dir`, at or above the path, is a dot-directory.
    Hidden { dir: PathBuf },
    /// `ignore` matches `path`, at or above the path.
    Ignored { path: PathBuf },
    /// Git ignores `path`, at or above the path.
    GitIgnored { path: PathBuf },
}

/// Why a walk from `root` that consults `git` never reaches `path`, or `None` when it does:
/// the walk may still skip the file for what it holds, which it lists, or because no
/// language claims it.
pub fn left_out(
    root: &Path,
    path: &Path,
    ignore: &IgnoreSet,
    git: Option<&dyn IgnoredPaths>,
) -> Option<LeftOut> {
    let rel = path.strip_prefix(root).ok()?;
    let git = GitView::new(git, root);
    let mut at = root.to_path_buf();
    for component in rel.components() {
        at.push(component);
        let is_dir = at.is_dir();
        let rel = relative(root, &at);
        if !is_dir && ignore.is_ignored(&rel, false) {
            return Some(LeftOut::Ignored { path: at });
        }
        if is_dir && let Some(why) = pruned_dir(root, &at, ignore) {
            return Some(why);
        }
        if git_ignores(git.as_ref(), &rel, is_dir) {
            return Some(LeftOut::GitIgnored { path: at });
        }
        if !is_dir {
            return None;
        }
        if fs::symlink_metadata(at.join(GIT_ENTRY)).is_ok() {
            return Some(LeftOut::NestedRepository { dir: at });
        }
    }
    None
}

/// The ignore rules a walk from one root consults, asked about each path under `real_root`,
/// the root resolved as the working tree's paths are.
struct GitView<'a> {
    paths: &'a dyn IgnoredPaths,
    real_root: PathBuf,
}

impl<'a> GitView<'a> {
    fn new(paths: Option<&'a dyn IgnoredPaths>, root: &Path) -> Option<Self> {
        let paths = paths?;
        let real_root = dunce::canonicalize(root).ok()?;
        Some(Self { paths, real_root })
    }
}

/// Whether `git` ignores `rel`, a path relative to the walk's root.
fn git_ignores(git: Option<&GitView<'_>>, rel: &str, is_dir: bool) -> bool {
    git.is_some_and(|g| g.paths.is_ignored(&g.real_root.join(rel), is_dir))
}

/// Why a walk from `root` does not descend into `dir`, a directory below it, by its name and
/// path alone.
fn pruned_dir(root: &Path, dir: &Path, ignore: &IgnoreSet) -> Option<LeftOut> {
    let hidden = dir
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with('.'));
    if hidden {
        Some(LeftOut::Hidden {
            dir: dir.to_owned(),
        })
    } else if ignore.is_ignored(&relative(root, dir), true) {
        Some(LeftOut::Ignored {
            path: dir.to_owned(),
        })
    } else {
        None
    }
}

/// `path` relative to `root`, `/`-separated, as ignore patterns match it.
fn relative(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Drops repeats, keeping each path's first position and spelling. Paths compare as
/// absolute and normalised, so overlapping roots such as `.` and `src` list `./src/a.py`
/// and `src/a.py` once.
fn dedup(paths: &mut Vec<PathBuf>) {
    let mut seen = std::collections::HashSet::new();
    paths.retain(|p| {
        seen.insert(std::path::absolute(p).map_or_else(|_| p.clone(), |a| normalize(&a)))
    });
}

/// Drops a symlink whose target the corpus already holds, as a file of its own or through
/// an earlier link, so one file is never measured twice nor reported as its own clone.
fn drop_aliases(paths: &mut Vec<PathBuf>) {
    let is_link = |p: &PathBuf| fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
    if !paths.iter().any(is_link) {
        return;
    }
    let mut seen: std::collections::HashSet<PathBuf> = paths
        .iter()
        .filter(|p| !is_link(p))
        .filter_map(|p| dunce::canonicalize(p).ok())
        .collect();
    paths.retain(|p| !is_link(p) || dunce::canonicalize(p).map_or(true, |c| seen.insert(c)));
}
