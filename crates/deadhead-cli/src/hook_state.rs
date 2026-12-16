//! What the post-edit hook last reported on each file, kept per Claude Code session, so the
//! next report can say what an edit introduced and what it cleared.
//!
//! A session's state is a directory under deadhead's cache, one small JSON file per reported
//! file, each written to a temporary file and renamed into place. Hooks that run at once
//! never read a torn file; two racing on one file keep the later write, which at worst
//! skips one cleared line. A session untouched for [`STALE_AFTER`] is swept on the next run.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use deadhead_core::{Finding, FloorKey, RootedPaths, cache_subdir, fkey};
use deadhead_lsp::{Limits, diagnostic_message};
use serde::{Deserialize, Serialize};

/// How long a session's state outlives its last report.
const STALE_AFTER: Duration = Duration::from_hours(7 * 24);

/// One finding as reported: its identity across edits, the line a cleared report gives it,
/// the message the language server publishes for it, the repository-relative files its
/// sites are in, and whether a directive accepted it, which the hook names once and then
/// only counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reported {
    pub key: String,
    pub name: String,
    pub files: Vec<String>,
    #[serde(default)]
    pub suppressed: bool,
}

/// Reads findings as [`Reported`] under one project root and the limits its scan judged by.
pub struct Reader<'a> {
    root: &'a Path,
    limits: Limits<'a>,
    paths: RootedPaths,
}

impl<'a> Reader<'a> {
    pub fn new(root: &'a Path, limits: Limits<'a>) -> Self {
        Self {
            root,
            limits,
            paths: RootedPaths::new(root),
        }
    }

    pub fn root(&self) -> &'a Path {
        self.root
    }

    pub fn limits(&self) -> Limits<'a> {
        self.limits
    }

    /// `f`'s identity across edits: the ratchet's [`fkey`] without its value, so a reading
    /// that moves within its band is the same finding, never cleared and never new. A flag
    /// adds each site's callable and label: its sites carry no unit, so the ratchet's key
    /// folds every hit of one rule in a file together, and an edit adding a second unused
    /// parameter would read as nothing new.
    pub fn key(&mut self, f: &Finding) -> String {
        let key = self.identity(f);
        if f.value.is_some() {
            return format!("{key:?}");
        }
        let mut named: Vec<(&str, &str)> = f
            .locations
            .iter()
            .map(|l| (l.within.as_str(), l.label.as_str()))
            .collect();
        named.sort_unstable();
        format!("{key:?} {named:?}")
    }

    fn identity(&mut self, f: &Finding) -> FloorKey {
        let mut key = fkey(f, &mut self.paths);
        key.value = 0;
        key
    }

    /// `f` as reported on `file`, keyed by [`Self::key`]. The name is the finding's message
    /// at its site in `file`, without the mark a suppressed finding's message carries.
    pub fn read(&mut self, f: &Finding, file: &Path) -> Reported {
        let key = self.key(f);
        let at = f
            .locations
            .iter()
            .position(|l| Path::new(&l.file) == file)
            .unwrap_or(0);
        let mut files: Vec<String> = self.identity(f).sites.into_iter().map(|(f, _)| f).collect();
        files.dedup();
        let name = if f.suppressed {
            let accepted = Finding {
                suppressed: false,
                ..f.clone()
            };
            diagnostic_message(&accepted, at, self.root, &self.limits)
        } else {
            diagnostic_message(f, at, self.root, &self.limits)
        };
        Reported {
            key,
            name,
            files,
            suppressed: f.suppressed,
        }
    }
}

/// A session's state directory, or nothing to keep when the session or the cache directory
/// is unknown.
pub struct Session {
    dir: Option<PathBuf>,
}

impl Session {
    /// The state of `session_id` for `agent`, sweeping stale sessions first. An id that is
    /// not a plain token keeps no state, since it names a directory.
    pub fn open(agent: &str, session_id: Option<&str>) -> Self {
        let sessions = cache_subdir("hooks").map(|d| d.join(agent));
        if let Some(sessions) = &sessions {
            sweep(sessions);
        }
        let valid = |id: &&str| {
            !id.is_empty()
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        };
        let dir = sessions
            .zip(session_id.filter(valid))
            .map(|(s, id)| s.join(id));
        Self { dir }
    }

    /// Whether the session keeps state, so a report can be compared with the last one.
    pub fn keeps(&self) -> bool {
        self.dir.is_some()
    }

    /// What the hook last reported on `file`, a repository-relative path; `None` when it
    /// never has, or the state cannot be read.
    pub fn load(&self, file: &str) -> Option<Vec<Reported>> {
        self.path(file)
            .and_then(|p| fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    }

    /// Records `reported` as what the hook said about `file`. A failure to write costs only
    /// the next cleared line, so it is not an error.
    pub fn save(&self, file: &str, reported: &[Reported]) {
        let (Some(dir), Some(path)) = (&self.dir, self.path(file)) else {
            return;
        };
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(dir)?;
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            serde_json::to_writer(&mut tmp, reported)?;
            tmp.persist(path).map_err(|e| e.error)?;
            Ok(())
        };
        let _ = write();
    }

    fn path(&self, file: &str) -> Option<PathBuf> {
        let name = blake3::hash(file.as_bytes()).to_hex();
        self.dir
            .as_ref()
            .map(|d| d.join(format!("{}.json", &name[..32])))
    }
}

/// Removes every session directory under `sessions` last written before [`STALE_AFTER`].
fn sweep(sessions: &Path) {
    let Ok(entries) = fs::read_dir(sessions) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > STALE_AFTER);
        if stale && entry.path().is_dir() {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}
