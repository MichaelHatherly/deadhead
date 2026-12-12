//! Every integration test of deadhead-git, one module per file, linked as one binary.

mod support {
    pub use deadhead_testkit::repo;
}

mod gate;
mod git;
mod ignore;
mod mermaid;
