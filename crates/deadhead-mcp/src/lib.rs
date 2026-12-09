//! `deadhead mcp`: a Model Context Protocol server over the warm engine, for coding agents.
//!
//! Three tools answer an agent: `check` lists the findings under some paths, `explain`
//! reads one finding with its metric's description, and `graph` draws one of the scan's
//! graphs as mermaid. One engine over the server's root lives on an analysis thread across
//! calls, and each call rereads every file, keeping the digest of any whose bytes did not
//! change, since an agent edits files without telling the server. There is no suppression
//! tool: accepting a finding is a `deadhead-ignore` comment, a source edit a reviewer sees.

mod server;
mod tools;

pub use server::{CheckParams, ExplainParams, GraphParams, McpError, Server, serve_stdio};
pub use tools::SUMMARY_BYTES;
