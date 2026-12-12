//! LuaJIT scripting: rules, query predicates, corpus passes, and the trust store that
//! decides which repository scripts may run.
//!
//! Scripts read a file's flattened tree through the bundled `deadhead.tree` module, which
//! reaches the Rust columns through LuaJIT's FFI so a walk compiles to array reads. Each
//! thread keeps one Lua state; [`call`] runs a script function there with a tree that is
//! valid only until the function returns.

mod bundled;
mod corpus;
mod ffi;
mod pass;
mod predicate;
mod rule;
mod runtime;
mod trust;
mod watchdog;

use std::sync::Arc;

pub use ffi::LAYOUT_VERSION;
pub use pass::LuaPass;
pub use predicate::LuaPredicate;
pub use rule::{LuaHost, LuaRule};
pub use runtime::{FileRun, call, call_corpus, call_in_run, check};
pub use trust::{
    TRUST_REPO_ENV, TRUST_STORE_ENV, Trust, TrustError, TrustStore, Verdict, scan_opt_in,
    scan_trust, trust_store_path, trust_store_path_in,
};
pub use watchdog::TIMEOUT_ENV;

/// Why a script could not run.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LuaError {
    #[error(transparent)]
    Lua(#[from] mlua::Error),
    /// A script must declare the tree layout it reads, as `layout` in its module table. A
    /// script declaring an earlier layout is told what moved since and how to follow it.
    #[error(
        "{script} targets tree layout {}, this build reads layout {supported}{}",
        declared.map_or_else(|| "(undeclared)".to_owned(), |v| v.to_string()),
        ffi::layout_change(*declared)
    )]
    Layout {
        script: String,
        declared: Option<u32>,
        supported: u32,
    },
    #[error("{script} defines no function {function}")]
    MissingFunction { script: String, function: String },
    /// A callback asked for a tree while another callback on this thread still held one.
    #[error("a Lua callback is already running on this thread")]
    Reentrant,
    /// The watchdog stopped a call that ran past the limit on a script callback.
    #[error(
        "`{function}` in {script} ran past the {limit} limit on a script callback; set \
         {TIMEOUT_ENV} to raise the limit"
    )]
    TimedOut {
        script: String,
        function: &'static str,
        limit: String,
    },
}

/// A Lua chunk returning a module table, which a state runs once and then reuses, keyed by
/// the chunk's name and text.
#[derive(Clone, Debug)]
pub struct Script {
    name: Arc<str>,
    source: Arc<str>,
    hash: blake3::Hash,
}

impl Script {
    pub fn new(name: impl Into<Arc<str>>, source: impl Into<Arc<str>>) -> Self {
        let name = name.into();
        let source = source.into();
        let mut hasher = blake3::Hasher::new();
        hasher.update(&(name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
        hasher.update(source.as_bytes());
        let hash = hasher.finalize();
        Self { name, source, hash }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn name_arc(&self) -> Arc<str> {
        Arc::clone(&self.name)
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn hash(&self) -> blake3::Hash {
        self.hash
    }
}
