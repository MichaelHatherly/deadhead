//! The on-disk digest cache: a scan reading its digests back from disk reports what a cold
//! scan reports, an entry is found again only while everything its digest read is unchanged,
//! and the cache survives concurrent writers, corrupt entries and its own size cap.

use crate::support;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use deadhead_core::{Analysis, CacheStats, DigestCache, analyze};
use deadhead_engine::Engine;
use deadhead_grammars::Registry;
use support::{World, append, assert_same, count_files};
use tempfile::TempDir;

/// A scan of `world` through a fresh handle on the cache at `dir`, and what the handle saw.
fn cached(world: &World, cache: DigestCache) -> (Analysis, CacheStats, DigestCache) {
    let request = deadhead_core::AnalyzeRequest {
        digest_cache: Some(&cache),
        ..world.request(None)
    };
    let analysis = analyze(&request, &Registry::new()).unwrap();
    let stats = cache.stats();
    (analysis, stats, cache)
}

fn json(analysis: &Analysis) -> String {
    serde_json::to_string_pretty(&analysis.findings).unwrap()
}

/// Every file in the cache directory, sorted.
fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    files
}

/// The pack files in the cache directory, sorted.
fn packs(dir: &Path) -> Vec<PathBuf> {
    entries(dir)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "pack"))
        .collect()
}

/// How many digest entries the cache at `dir` holds: every entry but the near-clone pairs
/// and the generated-marker verdicts.
fn digest_count(dir: &Path) -> usize {
    let info = DigestCache::new(dir.to_owned()).info().unwrap();
    info.entries - info.pairs - info.screens
}

#[test]
fn a_warm_scan_reads_every_digest_back_and_equals_a_cold_one() {
    let world = World::new();
    let dir = TempDir::new().unwrap();
    let files = world.file_count();
    let cold = world.cold(None);

    let (first, stats, _) = cached(&world, DigestCache::new(dir.path().to_owned()));
    assert_eq!((stats.hits, stats.misses, stats.stores), (0, files, files));
    assert_eq!(digest_count(dir.path()), files);
    assert_eq!(json(&first), json(&cold));

    let (warm, stats, _) = cached(&world, DigestCache::new(dir.path().to_owned()));
    assert_eq!((stats.hits, stats.misses, stats.stores), (files, 0, 0));
    assert_eq!(json(&warm), json(&cold));
    assert_same(&warm, &cold);
}

/// Fills the cache at `dir` from `world`, then returns how many files a second scan misses
/// after `change` runs.
fn misses_after(world: &World, dir: &Path, change: impl FnOnce()) -> usize {
    cached(world, DigestCache::new(dir.to_owned()));
    change();
    let (warm, stats, _) = cached(world, DigestCache::new(dir.to_owned()));
    assert_same(&warm, &world.cold(None));
    stats.misses
}

#[test]
fn an_edited_file_misses_alone() {
    let world = World::new();
    let dir = TempDir::new().unwrap();
    let edited = world.path("julia/complexity.jl");
    let misses = misses_after(&world, dir.path(), || {
        append(&edited, "\nf(x) = x\n");
    });
    assert_eq!(misses, 1);
}

#[test]
fn a_config_retune_misses_every_file() {
    let world = World::new();
    let dir = TempDir::new().unwrap();
    let toml = world.root().join(".deadhead.toml");
    let misses = misses_after(&world, dir.path(), || {
        fs::write(&toml, "[bands]\ncyclomatic = [1, 2]\n").unwrap();
    });
    assert_eq!(misses, world.file_count());
}

#[test]
fn another_deadhead_version_misses_every_file() {
    let world = World::new();
    let dir = TempDir::new().unwrap();
    cached(&world, DigestCache::new(dir.path().to_owned()));
    let other = DigestCache::new(dir.path().to_owned()).with_version("0.0.0-other");
    let (warm, stats, _) = cached(&world, other);
    assert_eq!(stats.misses, world.file_count());
    assert_same(&warm, &world.cold(None));
}

// Four scans writing the same entries at once each see a whole entry or none, and leave the
// cache whole for the next.
#[test]
fn concurrent_scans_share_one_cache() {
    let world = World::new();
    let dir = TempDir::new().unwrap();
    let cold = json(&world.cold(None));
    std::thread::scope(|s| {
        let runs: Vec<_> = (0..4)
            .map(|_| {
                s.spawn(|| {
                    let cache = DigestCache::new(dir.path().to_owned());
                    let request = deadhead_core::AnalyzeRequest {
                        digest_cache: Some(&cache),
                        threads: Some(2),
                        ..world.request(None)
                    };
                    json(&analyze(&request, &Registry::new()).unwrap())
                })
            })
            .collect();
        for run in runs {
            assert_eq!(run.join().unwrap(), cold);
        }
    });
    assert_eq!(digest_count(dir.path()), world.file_count());
    let (warm, stats, _) = cached(&world, DigestCache::new(dir.path().to_owned()));
    assert_eq!(stats.hits, world.file_count());
    assert_eq!(json(&warm), cold);
}

// A pack cut short, or with a byte flipped, leaves the entries it damaged to miss: each is
// noted, digested afresh and written again, and the next scan reads every one back. The
// near-clone pairs entries, written after every digest, are lost with the pack's end and
// confirmed again.
#[test]
fn a_corrupt_entry_is_a_miss_noted_and_rewritten() {
    let world = World::new();
    let dir = TempDir::new().unwrap();
    cached(&world, DigestCache::new(dir.path().to_owned()));
    let pack = &packs(dir.path())[0];
    let mut bytes = fs::read(pack).unwrap();
    let len = bytes.len();
    bytes[len / 4] ^= 0x01;
    bytes.truncate(len - len / 3);
    fs::write(pack, bytes).unwrap();

    let (warm, stats, cache) = cached(&world, DigestCache::new(dir.path().to_owned()));
    let notes = cache.take_notes();
    assert!(stats.misses > 1 && stats.misses < world.file_count());
    assert_eq!(stats.stores, stats.misses);
    assert_eq!((stats.pair_hits, stats.pair_stores), (0, 2));
    assert_eq!(notes.len(), stats.misses);
    assert!(notes.iter().all(|n| n.entry == *pack), "{notes:?}");
    assert_same(&warm, &world.cold(None));
    drop(cache);

    let (_, stats, cache) = cached(&world, DigestCache::new(dir.path().to_owned()));
    assert_eq!((stats.hits, stats.misses), (world.file_count(), 0));
    assert_eq!(cache.take_notes(), [] as [deadhead_core::CacheNote; 0]);
}

/// A scan of `world`'s Julia files alone through `cache`.
fn julia(world: &World, cache: &DigestCache) {
    let request = deadhead_core::AnalyzeRequest {
        roots: vec![world.path("julia")],
        digest_cache: Some(cache),
        ..world.request(None)
    };
    analyze(&request, &Registry::new()).unwrap();
}

// Eviction removes the least recently read entries first: a scan of the Julia files alone
// refreshes their digests and their near-clone pairs, so a cap holding only those keeps
// exactly them.
#[test]
fn eviction_keeps_the_most_recently_read_entries_under_the_cap() {
    let world = World::new();
    let dir = TempDir::new().unwrap();
    let long_ago = SystemTime::now() - Duration::from_hours(72);
    cached(
        &world,
        DigestCache::new(dir.path().to_owned()).with_now(long_ago),
    );
    let total = DigestCache::new(dir.path().to_owned()).info().unwrap();
    assert_eq!(
        total.entries - total.pairs - total.screens,
        world.file_count()
    );

    let cache = DigestCache::new(dir.path().to_owned());
    julia(&world, &cache);
    let julia_files = count_files(&world.path("julia"));
    assert_eq!(
        (cache.stats().hits, cache.stats().pair_hits),
        (julia_files, 1)
    );
    drop(cache);

    let alone = TempDir::new().unwrap();
    julia(&world, &DigestCache::new(alone.path().to_owned()));
    let kept = DigestCache::new(alone.path().to_owned()).info().unwrap();
    // A digest and a generated-marker verdict per file, and the pairs entry.
    assert_eq!(kept.entries, 2 * julia_files + 1);
    let cap = (kept.bytes..=2 * kept.bytes)
        .find(|c| c - c / 4 >= kept.bytes)
        .unwrap();

    let capped = DigestCache::new(dir.path().to_owned()).with_max_bytes(cap);
    let evicted = capped.evict().unwrap();
    assert_eq!(evicted.entries, total.entries - kept.entries);
    assert_eq!(capped.info().unwrap(), kept);
    let cache = DigestCache::new(dir.path().to_owned());
    julia(&world, &cache);
    assert_eq!(cache.stats().misses, 0);
}

#[test]
fn clear_removes_every_entry_and_info_counts_them() {
    let world = World::new();
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("NOTES"), "not deadhead's").unwrap();
    let (_, _, cache) = cached(&world, DigestCache::new(dir.path().to_owned()));
    assert_eq!(cache.info().unwrap().entries, 0);
    cache.publish().unwrap();
    let info = cache.info().unwrap();
    assert_eq!(
        (info.entries - info.pairs - info.screens, info.pairs),
        (world.file_count(), 2)
    );
    let on_disk: u64 = entries(dir.path())
        .iter()
        .filter(|e| !e.ends_with("NOTES"))
        .map(|e| fs::metadata(e).unwrap().len())
        .sum();
    assert_eq!(info.bytes, on_disk);
    assert_eq!(cache.clear().unwrap(), info);
    assert_eq!(cache.info().unwrap().entries, 0);
    assert_eq!(
        entries(dir.path()),
        vec![dir.path().join("NOTES"), dir.path().join("lock")]
    );
}

#[test]
fn a_cache_directory_that_does_not_exist_reads_as_empty() {
    let dir = TempDir::new().unwrap();
    let cache = DigestCache::new(dir.path().join("absent"));
    assert_eq!(cache.info().unwrap().entries, 0);
    assert_eq!(cache.clear().unwrap().entries, 0);
    assert_eq!(cache.evict().unwrap().entries, 0);
}

// An engine starting cold reads back what an earlier run cached instead of digesting.
#[test]
fn an_engine_starts_from_the_cached_digests() {
    let world = World::new();
    let dir = TempDir::new().unwrap();
    cached(&world, DigestCache::new(dir.path().to_owned()));
    let cache = DigestCache::new(dir.path().to_owned());
    let request = deadhead_core::AnalyzeRequest {
        digest_cache: Some(&cache),
        ..world.request(None)
    };
    let mut engine = Engine::new(request, Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    assert_eq!(engine.stats().digests, 0);
    assert_eq!(engine.stats().loaded, world.file_count());
    assert_same(engine.analysis(), &world.cold(None));

    let edited = world.path("julia/complexity.jl");
    append(&edited, "\nf(x) = x\n");
    engine.update(std::slice::from_ref(&edited)).unwrap();
    assert_eq!(engine.stats().digests, 1);
    assert_same(engine.analysis(), &world.cold(None));
}

/// How many near-clone pairs entries the cache at `dir` holds.
fn pair_count(dir: &Path) -> usize {
    DigestCache::new(dir.to_owned()).info().unwrap().pairs
}

// A scan through the cache keeps each language's near-clone pairs beside the digests, under
// a name read from the units it compared. A rescan of the same units reads them back, an
// edit to one language's units misses that language alone, and every scan equals a cold one.
// The entries count toward `info` and go with `clear`.
#[test]
fn near_clone_pairs_persist_beside_the_digests() {
    let world = World::new();
    let dir = TempDir::new().unwrap();
    let cold = world.cold(None);
    let (first, stats, _) = cached(&world, DigestCache::new(dir.path().to_owned()));
    assert_eq!((stats.pair_hits, stats.pair_stores), (0, 2));
    assert_eq!(pair_count(dir.path()), 2);
    assert_eq!(json(&first), json(&cold));

    let (warm, stats, _) = cached(&world, DigestCache::new(dir.path().to_owned()));
    assert_eq!((stats.pair_hits, stats.pair_stores), (2, 0));
    assert_eq!(json(&warm), json(&cold));

    append(
        &world.path("julia/near_miss.jl"),
        "\nfunction extra(x)\n    y = x + 1\n    if y > 2\n        return y * 3\n    end\n    return y - 4\nend\n",
    );
    let (edited, stats, _) = cached(&world, DigestCache::new(dir.path().to_owned()));
    assert_eq!((stats.pair_hits, stats.pair_stores), (1, 1));
    assert_eq!(json(&edited), json(&world.cold(None)));
    assert_eq!(pair_count(dir.path()), 3);

    let cache = DigestCache::new(dir.path().to_owned());
    assert_eq!(cache.clear().unwrap().pairs, 3);
    assert_eq!(packs(dir.path()), [] as [std::path::PathBuf; 0]);
}

// A scan writes its entries into one pack file and names them in the index, so a warm scan
// opens a pack once rather than a file per entry.
#[test]
fn a_scan_writes_one_pack_and_an_index() {
    let world = World::new();
    let dir = TempDir::new().unwrap();
    cached(&world, DigestCache::new(dir.path().to_owned()));
    assert_eq!(packs(dir.path()).len(), 1);
    let names: Vec<_> = entries(dir.path())
        .iter()
        .map(|e| e.file_name().unwrap().to_owned())
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(names.contains(&"index".into()) && names.contains(&"lock".into()));
}
