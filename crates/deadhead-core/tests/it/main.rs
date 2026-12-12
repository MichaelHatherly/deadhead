//! Every integration test of deadhead-core, one module per file, linked as one binary.

mod support {
    pub use deadhead_testkit::{agreement, queries};

    pub mod bug_marker;
    pub mod grammars;
    pub mod indexed;
    pub mod pipeline;
    pub mod scripts;
}

mod analyze;
mod baseline;
mod bindings;
mod clones;
mod community;
mod config;
mod corpus;
mod diff;
mod digest;
mod digest_cache_env;
mod findings_for;
mod flags;
mod flat_tree;
mod gate;
mod graph_edges;
mod graph_view;
mod ignore;
mod metric_docs;
mod metrics;
mod query_index;
mod reference_cache_env;
mod render;
mod report;
mod rules;
mod scoring;
mod suppress;
mod test_paths;
mod units;
