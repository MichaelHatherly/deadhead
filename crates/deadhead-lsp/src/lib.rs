//! `deadhead lsp`: a language server over the warm engine.
//!
//! The main loop reads the client and the file watcher and gathers edits into a batch, which
//! a debounce hands to one analysis thread. That thread owns an engine per workspace folder,
//! merges every batch queued behind the one it takes, so a newer update supersedes a pending
//! one, and publishes the diagnostics of every file whose findings changed: one edit can
//! move percentiles and graphs corpus-wide.

mod debounce;
mod diagnostics;
mod message;
mod server;
mod text;
mod uri;
mod watch;
mod worker;

pub use deadhead_engine::Environment;
pub use diagnostics::Shown;
pub use message::{Limits, ReadAs, diagnostic_message, flag_subject};
pub use server::{LspError, run, serve_stdio};
pub use text::{DiagnosticLine, diagnostic_lines};
pub use uri::path_to_uri;
