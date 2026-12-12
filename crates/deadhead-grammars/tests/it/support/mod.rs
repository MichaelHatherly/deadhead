//! Helpers shared by the grammar tests.

pub use deadhead_testkit::fixtures::fixtures;

pub mod digests;
pub mod findings;
pub mod indexer;
pub mod libraries;
pub mod scoped;

#[path = "../../../../deadhead-core/tests/it/support/agreement.rs"]
pub mod agreement;
#[path = "../../../../deadhead-core/tests/it/support/queries.rs"]
pub mod queries;
