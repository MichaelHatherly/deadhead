//! What a long-lived frontend reads from outside the workspace it analyses.

use std::path::PathBuf;

use deadhead_core::{DigestCache, global_config_path};
use deadhead_lua::{Trust, TrustError, TrustStore, scan_opt_in, trust_store_path};

/// The user-global config, the trust store, a run-wide opt-in to every repository script,
/// and the digest cache directory. [`Environment::from_process`] reads them as `deadhead
/// check` does; a test names its own, since environment variables are process-global.
#[derive(Clone, Debug, Default)]
pub struct Environment {
    pub global_config: Option<PathBuf>,
    pub trust_store: Option<PathBuf>,
    pub opt_in: Option<String>,
    pub cache_dir: Option<PathBuf>,
}

impl Environment {
    /// The environment `deadhead check` scans in, `--trust-repo` given as `trust_repo`.
    pub fn from_process(trust_repo: bool) -> Result<Self, TrustError> {
        Ok(Self {
            global_config: global_config_path(),
            trust_store: trust_store_path(),
            opt_in: scan_opt_in(trust_repo)?,
            cache_dir: DigestCache::default_dir(),
        })
    }

    /// The trust policy over the store this environment names, read now.
    pub fn trust(&self) -> Result<Trust, TrustError> {
        let store = match &self.trust_store {
            Some(path) => TrustStore::load(path)?,
            None => TrustStore::default(),
        };
        Ok(self.trust_with(store))
    }

    /// The trust policy over `store`, with this environment's global config and opt-in.
    pub fn trust_with(&self, store: TrustStore) -> Trust {
        let trust = Trust::new(store, self.global_config.clone());
        match &self.opt_in {
            Some(reason) => trust.with_opt_in(reason.clone()),
            None => trust,
        }
    }

    /// The on-disk digest cache in the named directory, `None` when none is named.
    pub fn digest_cache(&self) -> Option<DigestCache> {
        self.cache_dir.clone().map(DigestCache::new)
    }
}
