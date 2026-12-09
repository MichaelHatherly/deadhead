//! Trust on first use for repository scripts. A script a repository's config declares runs
//! arbitrary code, so it runs only once `deadhead trust` has recorded its hash under the
//! directory of the config declaring it, and only while the script still hashes the same.
//! A user-global config is the user's own, so its scripts always run.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use deadhead_core::ScriptSpec;

/// The environment variable naming the trust store file, overriding its default place
/// beside the user-global config.
pub const TRUST_STORE_ENV: &str = "DEADHEAD_TRUST_STORE";

/// The environment variable that, set to `1`, runs the scanned repository's scripts for one
/// run as `--trust-repo` does, so a CI job can opt in without changing its command line.
pub const TRUST_REPO_ENV: &str = "DEADHEAD_TRUST_REPO";

/// Why the trust store could not be read or written.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TrustError {
    #[error("cannot read trust store {}: {error}", path.display())]
    Read { path: PathBuf, error: io::Error },
    #[error("trust store {} does not parse: {message}", path.display())]
    Parse { path: PathBuf, message: String },
    #[error("cannot write trust store {}: {error}", path.display())]
    Write { path: PathBuf, error: io::Error },
    #[error("cannot resolve {}: {error}", path.display())]
    Resolve { path: PathBuf, error: io::Error },
    #[error("{TRUST_REPO_ENV} must be 1 or 0, not `{value}`")]
    OptIn { value: String },
}

/// The policy a scan applies: the recorded store, empty when there is none or no place for
/// one, and the user-global config whose scripts need no trust. Under `--trust-repo`
/// (`trust_repo`) or `DEADHEAD_TRUST_REPO=1` every script runs for this run, and the store is
/// left as it was.
pub fn scan_trust(trust_repo: bool) -> Result<Trust, TrustError> {
    let store = match trust_store_path() {
        Some(path) => TrustStore::load(&path)?,
        None => TrustStore::default(),
    };
    let trust = Trust::new(store, deadhead_core::global_config_path());
    Ok(match scan_opt_in(trust_repo)? {
        Some(reason) => trust.with_opt_in(reason),
        None => trust,
    })
}

/// Why every repository script runs for this run without recorded trust: `--trust-repo`
/// (`trust_repo`), else `DEADHEAD_TRUST_REPO=1`; `None` when neither opts in.
pub fn scan_opt_in(trust_repo: bool) -> Result<Option<String>, TrustError> {
    let by = if trust_repo {
        Some("--trust-repo")
    } else {
        trust_repo_env()?.then_some("DEADHEAD_TRUST_REPO=1")
    };
    Ok(by.map(|by| format!("trusted for this run by {by}")))
}

/// Whether `DEADHEAD_TRUST_REPO` opts in: `1` does, unset, empty or `0` does not, and any
/// other value is an error rather than a guess.
fn trust_repo_env() -> Result<bool, TrustError> {
    let Some(value) = std::env::var_os(TRUST_REPO_ENV) else {
        return Ok(false);
    };
    match value.to_str() {
        Some("" | "0") => Ok(false),
        Some("1") => Ok(true),
        _ => Err(TrustError::OptIn {
            value: value.to_string_lossy().into_owned(),
        }),
    }
}

/// The trust store's file: `$DEADHEAD_TRUST_STORE` when set, else `trust.toml` beside the
/// user-global config.
pub fn trust_store_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    trust_store_path_in(
        std::env::var_os(TRUST_STORE_ENV).as_deref(),
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        home.as_deref(),
    )
}

/// [`trust_store_path`] for the given override, XDG config home and home directory. An
/// empty value counts as unset.
pub fn trust_store_path_in(
    over: Option<&OsStr>,
    xdg: Option<&OsStr>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(path) = over.filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let config = deadhead_core::xdg_config_path(xdg, home)?;
    Some(config.with_file_name("trust.toml"))
}

/// Recorded script hashes, keyed by root and then by script. A root is the canonical
/// directory of the config that declared the scripts; a script is its path relative to the
/// root, `/`-separated, or its canonical path when it lies outside.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustStore {
    roots: BTreeMap<PathBuf, BTreeMap<String, String>>,
}

impl TrustStore {
    /// The store at `path`, empty when the file does not exist.
    pub fn load(path: &Path) -> Result<Self, TrustError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => {
                return Err(TrustError::Read {
                    path: path.to_owned(),
                    error,
                });
            }
        };
        let table: BTreeMap<String, BTreeMap<String, String>> =
            toml::from_str(&text).map_err(|e| TrustError::Parse {
                path: path.to_owned(),
                message: e.message().to_owned(),
            })?;
        Ok(Self {
            roots: table
                .into_iter()
                .map(|(root, scripts)| (PathBuf::from(root), scripts))
                .collect(),
        })
    }

    /// Writes the store to `path` through a temporary file renamed over it, so a reader
    /// sees the old store or the new one and never half of either.
    pub fn save(&self, path: &Path) -> Result<(), TrustError> {
        let write = |error| TrustError::Write {
            path: path.to_owned(),
            error,
        };
        let table: BTreeMap<String, &BTreeMap<String, String>> = self
            .roots
            .iter()
            .map(|(root, scripts)| (root.to_string_lossy().into_owned(), scripts))
            .collect();
        let body = toml::to_string(&table).map_err(|e| write(io::Error::other(e)))?;
        let text = format!(
            "# Repository scripts `deadhead trust` has recorded, by the directory of the\n\
             # config declaring them. Each runs while its blake3 hash still matches.\n\n{body}"
        );
        let dir = match path.parent() {
            Some(d) if !d.as_os_str().is_empty() => d,
            _ => Path::new("."),
        };
        fs::create_dir_all(dir).map_err(write)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(write)?;
        tmp.write_all(text.as_bytes()).map_err(write)?;
        tmp.persist(path).map_err(|e| write(e.error))?;
        Ok(())
    }

    /// Records `specs` under their roots, replacing everything each of those roots held, so
    /// a script the config no longer declares is no longer trusted. Returns the roots, in
    /// order.
    pub fn trust<'a>(
        &mut self,
        specs: impl IntoIterator<Item = &'a ScriptSpec>,
    ) -> Result<Vec<PathBuf>, TrustError> {
        let mut recorded: BTreeMap<PathBuf, BTreeMap<String, String>> = BTreeMap::new();
        for spec in specs {
            let (root, key) = locate(spec)?;
            recorded
                .entry(root)
                .or_default()
                .insert(key, spec.hash.to_hex().to_string());
        }
        let roots = recorded.keys().cloned().collect();
        self.roots.extend(recorded);
        Ok(roots)
    }

    /// Drops everything recorded under `root`, which is resolved first. Returns whether
    /// there was anything.
    pub fn untrust(&mut self, root: &Path) -> bool {
        let root = dunce::canonicalize(root).unwrap_or_else(|_| root.to_owned());
        self.roots.remove(&root).is_some()
    }

    /// Every root with its scripts and their hex hashes, roots in path order.
    pub fn roots(&self) -> impl Iterator<Item = (&Path, &BTreeMap<String, String>)> {
        self.roots.iter().map(|(r, s)| (r.as_path(), s))
    }

    // deadhead-ignore: duplicate -- two-level map lookups over unrelated types coincide in shape
    fn recorded(&self, root: &Path, key: &str) -> Option<&str> {
        self.roots.get(root)?.get(key).map(String::as_str)
    }
}

/// A script's root, the canonical directory of the config declaring it, and its key there.
fn locate(spec: &ScriptSpec) -> Result<(PathBuf, String), TrustError> {
    let resolve = |path: &Path| {
        dunce::canonicalize(path).map_err(|error| TrustError::Resolve {
            path: path.to_owned(),
            error,
        })
    };
    let root = resolve(config_dir(&spec.origin))?;
    let script = resolve(&spec.path)?;
    let key = match script.strip_prefix(&root) {
        Ok(rel) => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => script.to_string_lossy().into_owned(),
    };
    Ok((root, key))
}

fn config_dir(origin: &Path) -> &Path {
    match origin.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    }
}

/// The trust policy a scan applies: the store, the user-global config whose scripts need no
/// trust, and an opt-in that lets every script run for this run alone.
#[derive(Clone, Debug, Default)]
pub struct Trust {
    store: TrustStore,
    global: Option<PathBuf>,
    opt_in: Option<String>,
}

/// Whether a script may run, and on what grounds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The store records it unchanged, or a user-global config declared it.
    Trusted,
    /// The store does not vouch for it, and it runs under the run's opt-in, given here.
    OptedIn(String),
    /// It may not run, for the reason given, which names the command that would let it.
    Untrusted(String),
}

impl Trust {
    pub fn new(store: TrustStore, global: Option<PathBuf>) -> Self {
        Self {
            store,
            global,
            opt_in: None,
        }
    }

    /// The same policy, also running every script the store does not vouch for, for this
    /// run only. `reason` names the opt-in, and the report carries it.
    #[must_use]
    pub fn with_opt_in(mut self, reason: impl Into<String>) -> Self {
        self.opt_in = Some(reason.into());
        self
    }

    /// Whether `spec` runs only once trusted: whether a config other than the user-global
    /// one declared it.
    pub fn needs_trust(&self, spec: &ScriptSpec) -> bool {
        self.global.as_deref() != Some(spec.origin.as_path())
    }

    /// Whether `spec` may run, and on what grounds.
    pub fn check(&self, spec: &ScriptSpec) -> Verdict {
        match (self.recorded_check(spec), &self.opt_in) {
            (Err(_), Some(reason)) => Verdict::OptedIn(reason.clone()),
            (Err(reason), None) => Verdict::Untrusted(reason),
            (Ok(()), _) => Verdict::Trusted,
        }
    }

    /// `Ok` when the store or the user-global config lets `spec` run, else the reason not.
    fn recorded_check(&self, spec: &ScriptSpec) -> Result<(), String> {
        if !self.needs_trust(spec) {
            return Ok(());
        }
        let command = trust_command(&spec.origin);
        let Ok((root, key)) = locate(spec) else {
            return Err(format!(
                "not trusted; run `{command}` once you have read it"
            ));
        };
        match self.store.recorded(&root, &key) {
            Some(hash) if hash == spec.hash.to_hex().as_str() => Ok(()),
            Some(_) => Err(format!(
                "changed since it was trusted; run `{command}` once you have read the change"
            )),
            None => Err(format!(
                "not trusted; run `{command}` once you have read it"
            )),
        }
    }
}

/// The `deadhead trust` invocation that records the scripts `origin` declares: the
/// directory for a discovered `.deadhead.toml`, the file for any other config.
fn trust_command(origin: &Path) -> String {
    if origin.file_name() == Some(OsStr::new(".deadhead.toml")) {
        let dir = config_dir(origin);
        let dir = dunce::canonicalize(dir).unwrap_or_else(|_| dir.to_owned());
        format!("deadhead trust {}", dir.display())
    } else {
        format!("deadhead trust --config {}", origin.display())
    }
}
