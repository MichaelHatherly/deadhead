//! What every scanning subcommand resolves before it scans: the repository, the config and
//! its pattern directories, the script host and the digest cache.

use std::path::PathBuf;

use anyhow::Result;
use deadhead_core::{AnalyzeRequest, Config, ConfigChoice, DigestCache, Repository};
use deadhead_git::GitRepository;
use deadhead_lua::{LuaHost, scan_trust};

use crate::cache;
use crate::config::{require_paths, resolve_config, resolve_pattern_dirs};
use crate::options::ConfigArgs;

/// One scan's inputs over `paths`, resolved as `check` resolves them.
pub struct Scan {
    pub paths: Vec<PathBuf>,
    pub repo: Option<GitRepository>,
    pub config: Config,
    pattern_dirs: Vec<PathBuf>,
    host: LuaHost,
    cache: Option<DigestCache>,
}

impl Scan {
    /// Resolves the inputs for `paths`, which must exist; the repository is the one the
    /// first path sits in.
    pub fn new(
        paths: &[PathBuf],
        config: &ConfigArgs,
        trust_repo: bool,
        no_cache: bool,
    ) -> Result<Self> {
        require_paths(paths)?;
        let repo = GitRepository::discover(&paths[0]).ok();
        let resolved = resolve_config(paths, config, repo.as_ref())?;
        let pattern_dirs = resolve_pattern_dirs(paths, config, repo.as_ref(), &resolved);
        Ok(Self {
            paths: paths.to_vec(),
            repo,
            config: resolved,
            pattern_dirs,
            host: LuaHost::new(scan_trust(trust_repo)?),
            cache: cache::open(no_cache),
        })
    }

    /// The request scanning these inputs on `threads` workers, with nothing else set.
    pub fn request(&self, threads: Option<u16>) -> AnalyzeRequest<'_> {
        AnalyzeRequest {
            pattern_dirs: Some(self.pattern_dirs.clone()),
            config: ConfigChoice::Given(self.config.clone()),
            repository: self.repo.as_ref().map(|r| r as &dyn Repository),
            scripts: Some(&self.host),
            threads: threads.map(usize::from),
            digest_cache: self.cache.as_ref(),
            ..AnalyzeRequest::new(self.paths.clone())
        }
    }

    /// Reports and evicts the digest cache after the scan, as [`cache::finish`] does.
    pub fn finish(&self) {
        cache::finish(self.cache.as_ref());
    }
}
