//! Unsaved editor text standing in for a file's bytes, the source the engine holds, and the
//! diagrams it draws over its own digests.

use crate::support;

use std::fs;
use std::sync::Arc;

use deadhead_core::{Focus, Granularity, GraphKind, GraphRequest, mermaid};
use deadhead_engine::{Diagram, Engine};
use deadhead_grammars::Registry;
use support::{World, assert_same};

const EXTRA_JULIA: &str =
    "\nfunction extra(x)\n    if x > 1\n        return 2\n    end\n    return x\nend\n";

#[test]
fn an_overlay_is_analysed_in_place_of_the_file_on_disk() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let path = world.path("julia/complexity.jl");
    let saved = fs::read_to_string(&path).unwrap();
    let edited = saved.clone() + EXTRA_JULIA;

    let before = engine.stats().digests;
    engine.set_overlay(path.clone(), Some(Arc::from(edited.as_bytes())));
    engine.update(&[]).unwrap();
    assert_eq!(engine.stats().digests - before, 1);
    assert_eq!(engine.source(&path), Some(edited.as_str()));
    let unsaved = engine.analysis().clone();

    fs::write(&path, &edited).unwrap();
    assert_same(&unsaved, &world.cold(None));

    fs::write(&path, &saved).unwrap();
    engine.set_overlay(path.clone(), None);
    engine.update(&[]).unwrap();
    assert_eq!(engine.source(&path), Some(saved.as_str()));
    assert_same(engine.analysis(), &world.cold(None));
}

// Unsaved text is not written to the on-disk digest cache, where every pause in typing would
// otherwise leave an entry.
#[test]
fn an_overlay_digest_skips_the_disk_cache() {
    let world = World::new();
    let cache_dir = world.root().join("cache");
    let cache = deadhead_core::DigestCache::new(cache_dir);
    let request = deadhead_core::AnalyzeRequest {
        digest_cache: Some(&cache),
        ..world.request(None)
    };
    let mut engine = Engine::new(request, Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let stored = cache.stats().stores;
    let path = world.path("julia/complexity.jl");
    let edited = fs::read_to_string(&path).unwrap() + EXTRA_JULIA;
    engine.set_overlay(path, Some(Arc::from(edited.as_bytes())));
    engine.update(&[]).unwrap();
    assert_eq!(cache.stats().stores, stored);
}

#[test]
fn the_engine_draws_every_view_as_a_cold_mermaid_does() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let before = engine.stats().digests;
    for kind in [
        GraphKind::Coupling,
        GraphKind::Reachability,
        GraphKind::Clones,
    ] {
        for granularity in [Granularity::File, Granularity::Unit] {
            let diagram = Diagram {
                kind: kind.clone(),
                granularity,
                focus: Focus::Auto,
                context: 1,
            };
            let warm = engine.mermaid(&diagram, None).unwrap();
            let cold = mermaid(
                &GraphRequest {
                    scan: world.request(None),
                    kind: kind.clone(),
                    granularity,
                    focus: Focus::Auto,
                    context: 1,
                },
                &Registry::new(),
            )
            .unwrap();
            assert_eq!(warm, cold, "{kind:?} {granularity:?}");
        }
    }
    assert_eq!(engine.stats().digests, before);
}

#[test]
fn a_diagram_reads_the_overlay() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let path = world.path("julia/complexity.jl");
    let edited = fs::read_to_string(&path).unwrap() + EXTRA_JULIA;
    engine.set_overlay(path.clone(), Some(Arc::from(edited.as_bytes())));
    let diagram = Diagram {
        kind: GraphKind::Coupling,
        granularity: Granularity::Unit,
        focus: Focus::All,
        context: 1,
    };
    let warm = engine.mermaid(&diagram, None).unwrap();
    assert!(warm.contains("extra"), "{warm}");
}
