//! What a frontend asks of a warm engine besides an update: a diff base set between
//! updates, every held path read again, the config a scan resolved, and a diagram over a
//! subset of the roots.

use crate::support;

use std::fs;
use std::path::{Path, PathBuf};

use deadhead_core::{
    AnalyzeRequest, BaseCorpus, ChangedRanges, Focus, Granularity, GraphKind, GraphRequest,
    IgnoredPaths, Repository, RepositoryError, analyze, mermaid,
};
use deadhead_engine::{Diagram, Engine};
use deadhead_grammars::Registry;
use support::{World, append, assert_same};

/// A repository whose working tree changed `ranges` against any base.
struct StubRepository {
    root: PathBuf,
    ranges: ChangedRanges,
}

impl Repository for StubRepository {
    fn toplevel(&self) -> &Path {
        &self.root
    }

    fn changed_ranges(&self, base: &str) -> Result<ChangedRanges, RepositoryError> {
        if base == "missing" {
            return Err(RepositoryError::UnknownRef {
                keyword: "base".to_owned(),
                rev: base.to_owned(),
            });
        }
        Ok(self.ranges.clone())
    }

    fn base_corpus(&self, _: &str, _: &[PathBuf], _: &str) -> Result<BaseCorpus, RepositoryError> {
        unimplemented!("scoping never reads a base corpus")
    }

    fn ignored_paths(&self) -> Result<Box<dyn IgnoredPaths + '_>, RepositoryError> {
        Ok(Box::new(|_: &Path, _: bool| false))
    }
}

#[test]
fn a_base_set_between_updates_scopes_the_next_one() {
    let world = World::new();
    let repo = StubRepository {
        root: world.root().to_owned(),
        ranges: [("src/julia/complexity.jl".to_owned(), vec![1..=400])].into(),
    };
    let request = || AnalyzeRequest {
        repository: Some(&repo),
        ..world.request(None)
    };
    let mut engine = Engine::new(request(), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let whole = engine.analysis().clone();

    engine.set_base(Some("HEAD".to_owned()));
    engine.update(&[]).unwrap();
    let scoped = AnalyzeRequest {
        base: Some("HEAD".to_owned()),
        ..request()
    };
    assert_same(
        engine.analysis(),
        &analyze(&scoped, &Registry::new()).unwrap(),
    );
    assert!(engine.analysis().findings.len() < whole.findings.len());

    engine.set_base(None);
    engine.update(&[]).unwrap();
    assert_same(engine.analysis(), &whole);
    assert_eq!(engine.stats().digests, world.file_count());
}

#[test]
fn the_scored_base_moves_only_with_a_successful_update() {
    let world = World::new();
    let repo = StubRepository {
        root: world.root().to_owned(),
        ranges: ChangedRanges::default(),
    };
    let request = AnalyzeRequest {
        repository: Some(&repo),
        ..world.request(None)
    };
    let mut engine = Engine::new(request, Registry::new()).unwrap();
    engine.set_base(Some("HEAD".to_owned()));
    assert_eq!(engine.scored_base(), None);
    engine.update(&[]).unwrap();
    assert_eq!(engine.scored_base(), Some("HEAD"));

    engine.set_base(Some("missing".to_owned()));
    assert!(engine.update(&[]).is_err());
    assert_eq!(engine.scored_base(), Some("HEAD"));

    engine.set_base(None);
    engine.update(&[]).unwrap();
    assert_eq!(engine.scored_base(), None);
}

#[test]
fn naming_every_held_path_reads_an_unnamed_edit() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let held = engine.paths();
    assert_eq!(held.len(), world.file_count());
    assert!(held.contains(&world.path("julia/complexity.jl")));

    append(
        &world.path("julia/complexity.jl"),
        "\nfunction extra(x)\n    x\nend\n",
    );
    engine.update(&engine.paths()).unwrap();
    assert_eq!(engine.stats().digests, world.file_count() + 1);
    assert_same(engine.analysis(), &world.cold(None));
}

#[test]
fn the_config_is_the_one_the_last_update_resolved() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    assert!(engine.config().is_none());
    fs::write(
        world.root().join(".deadhead.toml"),
        "[bands]\ncyclomatic = [3, 4]\n",
    )
    .unwrap();
    engine.update(&[]).unwrap();
    let band = engine.config().unwrap().bands().get("cyclomatic").copied();
    assert_eq!(band, Some((3, 4)));
}

#[test]
fn a_diagram_over_some_roots_draws_as_a_cold_one_over_them() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let before = engine.stats().digests;
    let roots = vec![world.path("julia")];
    let diagram = Diagram {
        kind: GraphKind::Coupling,
        granularity: Granularity::Unit,
        focus: Focus::All,
        context: 1,
    };
    let warm = engine.mermaid(&diagram, Some(&roots)).unwrap();
    let cold = mermaid(
        &GraphRequest {
            scan: AnalyzeRequest {
                roots: roots.clone(),
                ..world.request(None)
            },
            kind: GraphKind::Coupling,
            granularity: Granularity::Unit,
            focus: Focus::All,
            context: 1,
        },
        &Registry::new(),
    )
    .unwrap();
    assert_eq!(warm, cold);
    assert_ne!(warm, engine.mermaid(&diagram, None).unwrap());
    assert_eq!(engine.stats().digests, before);
}
