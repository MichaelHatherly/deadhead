//! The on-disk reference cache. Ports Dendro.jl's `test/reference_cache.jl` and the cache
//! items of `test/libraries.jl`. Every test points the cache at its own temporary directory.

use crate::support::libraries;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use deadhead_core::{
    GrammarSource, IndexOptions, LanguageProfile, Library, LibraryGrain, Profiles,
    REFERENCE_FORMAT, REFERENCE_MAGIC, REFERENCE_SWEEP_STAMP, ReferenceIndex, decode_index,
    encode_index, reference_index, sweep_references,
};
use deadhead_grammars::Registry;
use libraries::{cache_entries, chain, libmod, library_corpus, nested_chain};
use tempfile::TempDir;

fn dep(dir: &Path, exports: &[&str], defs: &str) -> PathBuf {
    let (_, lib) = library_corpus(
        dir,
        &[("util.jl", &chain("chunk_by", 6))],
        &[("Dep.jl", &libmod(exports, defs))],
    );
    lib
}

fn index_with(
    lib: &Path,
    (min_size, grain): (usize, LibraryGrain),
    profiles: &impl GrammarSource,
    cache: Option<&Path>,
) -> ReferenceIndex {
    let library = Library::new("Dep", &[lib], Vec::new()).unwrap();
    let exclude = HashSet::new();
    let options = IndexOptions {
        min_size,
        grain,
        exclude: &exclude,
        cache,
    };
    reference_index(&library, profiles, &options).unwrap()
}

fn uncached(lib: &Path, min_size: usize, grain: LibraryGrain) -> ReferenceIndex {
    index_with(lib, (min_size, grain), &Registry::new(), None)
}

fn cached(lib: &Path, min_size: usize, cache: &Path) -> ReferenceIndex {
    index_with(
        lib,
        (min_size, LibraryGrain::Unit),
        &Registry::new(),
        Some(cache),
    )
}

fn hashes(index: &ReferenceIndex) -> Vec<u64> {
    index.anchors().iter().map(|a| a.hash).collect()
}

// --- the format ---------------------------------------------------------------------

#[test]
fn a_reference_index_round_trips_through_its_own_format() {
    let dir = TempDir::new().unwrap();
    let defs = chain("partition", 8) + &nested_chain("hidden", 7, 0);
    let index = uncached(
        &dep(dir.path(), &["partition"], &defs),
        10,
        LibraryGrain::Unit,
    );
    // Both flags have to vary, or a swapped bit passes: `public` is what promotes a
    // finding into the gate.
    assert!(index.anchors().iter().any(|a| a.public));
    assert!(index.anchors().iter().any(|a| !a.public));
    assert!(index.anchors().iter().any(|a| a.whole_unit));
    assert!(index.anchors().iter().any(|a| !a.whole_unit));
    assert_eq!(decode_index(&encode_index(&index)).unwrap(), index);
}

// Histogram keys and pool positions follow anchor order, so an entry is comparable with
// itself.
#[test]
fn one_index_encodes_to_the_same_bytes_every_time() {
    let dir = TempDir::new().unwrap();
    let lib = dep(dir.path(), &["partition"], &chain("partition", 8));
    let a = uncached(&lib, 10, LibraryGrain::Unit);
    let b = uncached(&lib, 10, LibraryGrain::Unit);
    assert_eq!(encode_index(&a), encode_index(&b));
}

// The block features only the anchor grain carries are what the wider near pass reads, so
// losing them in a round-trip would under-report rather than fail.
#[test]
fn an_anchor_grain_index_round_trips_its_block_features() {
    let dir = TempDir::new().unwrap();
    let lib = dep(dir.path(), &["partition"], &nested_chain("partition", 8, 0));
    let index = uncached(&lib, 10, LibraryGrain::Anchor);
    assert!(index.anchors().iter().any(|a| !a.whole_unit));
    assert!(index.anchors().iter().all(|a| !a.sequence.is_empty()));
    let back = decode_index(&encode_index(&index)).unwrap();
    assert_eq!(back.grain(), LibraryGrain::Anchor);
    assert_eq!(back, index);
}

#[test]
fn an_index_with_no_anchors_round_trips() {
    let dir = TempDir::new().unwrap();
    let lib = dep(dir.path(), &["partition"], &chain("partition", 6));
    let index = uncached(&lib, 200, LibraryGrain::Unit);
    let back = decode_index(&encode_index(&index)).unwrap();
    assert_eq!(back.anchors(), []);
    assert_eq!(back.library(), "Dep");
}

// A string is length-prefixed in bytes, not characters, and the two differ for both names.
#[test]
fn a_non_ascii_symbol_and_file_name_survive_a_round_trip() {
    let dir = TempDir::new().unwrap();
    let (_, lib) = library_corpus(
        dir.path(),
        &[("util.jl", &chain("chunk_by", 6))],
        &[("Dép.jl", &libmod(&["münze"], &chain("münze", 8)))],
    );
    let index = uncached(&lib, 10, LibraryGrain::Unit);
    let back = decode_index(&encode_index(&index)).unwrap();
    assert!(back.anchors().iter().any(|a| a.symbol == "münze"));
    assert!(back.anchors().iter().any(|a| a.file == "Dép.jl"));
    assert_eq!(back, index);
}

#[test]
fn an_entry_that_is_not_a_reference_index_is_refused() {
    let dir = TempDir::new().unwrap();
    let lib = dep(dir.path(), &["partition"], &chain("partition", 8));
    let good = encode_index(&uncached(&lib, 10, LibraryGrain::Unit));
    let mut wrong_magic = good.clone();
    wrong_magic[0] = 0;
    assert!(decode_index(&wrong_magic).is_err());
    let mut future = good.clone();
    future[REFERENCE_MAGIC.len()] = 0xff;
    assert!(decode_index(&future).is_err());
    assert!(decode_index(&[]).is_err());
}

// The interesting cuts are mid-record, inside a length-prefixed run, so this walks the
// whole buffer rather than picking an offset and hoping it is one of them.
#[test]
fn a_truncated_reference_index_is_refused_wherever_it_is_cut() {
    let dir = TempDir::new().unwrap();
    let lib = dep(dir.path(), &["partition"], &chain("partition", 8));
    let good = encode_index(&uncached(&lib, 10, LibraryGrain::Unit));
    for n in (0..good.len()).step_by(7) {
        assert!(decode_index(&good[..n]).is_err(), "cut to {n} bytes");
    }
}

/// One entry written out by hand, so the reader can be handed bytes the encoder never
/// makes: a one-string pool, one anchor claiming `seqlen` sequence entries.
fn crafted(library: u32, seqlen: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(REFERENCE_MAGIC);
    b.extend_from_slice(&REFERENCE_FORMAT.to_le_bytes());
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&5u32.to_le_bytes());
    b.extend_from_slice(b"julia");
    b.push(1);
    b.extend_from_slice(&library.to_le_bytes());
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&0u64.to_le_bytes());
    b.extend_from_slice(&1u32.to_le_bytes());
    b.push(1);
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&seqlen.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b
}

// A reader that believed a count of four billion sequence entries in a ninety-byte file
// would ask for 34 GB. It refuses before it allocates; the honest entry decodes, so the
// refusals are the checks firing and not a malformed fixture.
#[test]
fn a_reference_index_cannot_ask_for_memory_it_does_not_hold() {
    assert!(decode_index(&crafted(1, u32::MAX)).is_err());
    assert!(decode_index(&crafted(2, 0)).is_err());
    assert!(decode_index(&crafted(1, 0)).is_ok());
}

// --- the cache ----------------------------------------------------------------------

#[test]
fn a_reference_index_is_cached_and_reused_until_the_library_changes() {
    let dir = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let lib = dep(dir.path(), &["partition"], &chain("partition", 6));
    let first = cached(&lib, 10, cache.path());
    assert_eq!(cache_entries(cache.path()).len(), 1);
    let second = cached(&lib, 10, cache.path());
    assert_eq!(cache_entries(cache.path()).len(), 1);
    assert_eq!(second, first);
    // A different clone floor indexes different anchors, so it keys differently.
    cached(&lib, 4, cache.path());
    assert_eq!(cache_entries(cache.path()).len(), 2);
    // Editing the library changes a file's size and mtime, so the key moves and the stale
    // entry is never served.
    fs::write(
        lib.join("Dep.jl"),
        libmod(&["partition"], &chain("partition", 7)),
    )
    .unwrap();
    let edited = cached(&lib, 10, cache.path());
    assert_eq!(cache_entries(cache.path()).len(), 3);
    assert_ne!(hashes(&edited), hashes(&first));
}

// A unit-grain index carries no features on its blocks, so serving one to the
// anchor-grain pass would silently under-report.
#[test]
fn the_anchor_grain_keys_the_cache_apart_from_the_unit_grain() {
    let dir = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let lib = dep(dir.path(), &["partition"], &chain("partition", 6));
    let registry = Registry::new();
    let units = index_with(
        &lib,
        (10, LibraryGrain::Unit),
        &registry,
        Some(cache.path()),
    );
    let anchors = index_with(
        &lib,
        (10, LibraryGrain::Anchor),
        &registry,
        Some(cache.path()),
    );
    assert_eq!(cache_entries(cache.path()).len(), 2);
    assert_eq!(units.grain(), LibraryGrain::Unit);
    assert!(anchors.anchors().iter().all(|a| !a.sequence.is_empty()));
}

// The queries decide what an anchor is, so an index built against a retuned query must
// not be served the entry the shipped query wrote.
#[test]
fn the_reference_cache_keys_on_the_queries_it_read() {
    let dir = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let lib = dep(dir.path(), &["partition"], &chain("partition", 8));
    let registry = Registry::new();
    index_with(
        &lib,
        (10, LibraryGrain::Unit),
        &registry,
        Some(cache.path()),
    );
    assert_eq!(cache_entries(cache.path()).len(), 1);
    let shipped = registry.language("julia").unwrap().clone();
    let mut retuned = shipped.clone();
    retuned.query = format!("{}\n; a query edited in place\n", shipped.query).into();
    let profiles = Profiles::new(&registry, vec![retuned]);
    index_with(
        &lib,
        (10, LibraryGrain::Unit),
        &profiles,
        Some(cache.path()),
    );
    assert_eq!(cache_entries(cache.path()).len(), 2);
}

/// The registry with its TSX dialect's concept query edited, every other profile shipped.
struct RetunedTsx {
    registry: Registry,
    tsx: LanguageProfile,
}

impl GrammarSource for RetunedTsx {
    fn language(&self, name: &str) -> Option<&LanguageProfile> {
        self.registry.language(name)
    }

    fn dialect(&self, name: &str) -> Option<&LanguageProfile> {
        self.registry.dialect(name)
    }

    fn for_path(&self, path: &Path) -> Option<&LanguageProfile> {
        let base = self.registry.for_path(path)?;
        Some(if base.id() == self.tsx.id() {
            &self.tsx
        } else {
            base
        })
    }
}

// Two dialects of one language read different queries, so a library reaching both keys on
// each: retuning only the TSX query must miss the entry the shipped one wrote.
#[test]
fn the_reference_cache_keys_on_each_dialect_it_read() {
    let dir = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let lib = dir.path().join("dep");
    fs::create_dir_all(&lib).unwrap();
    fs::write(
        lib.join("a.ts"),
        "export function a(x: number) {\n  return x + 1;\n}\n",
    )
    .unwrap();
    fs::write(
        lib.join("b.tsx"),
        "export function B() {\n  return <p>b</p>;\n}\n",
    )
    .unwrap();
    let registry = Registry::new();
    index_with(&lib, (1, LibraryGrain::Unit), &registry, Some(cache.path()));
    assert_eq!(cache_entries(cache.path()).len(), 1);
    let mut tsx = registry.for_path(Path::new("b.tsx")).unwrap().clone();
    tsx.query = format!("{}\n; a query edited in place\n", tsx.query).into();
    let retuned = RetunedTsx { registry, tsx };
    index_with(&lib, (1, LibraryGrain::Unit), &retuned, Some(cache.path()));
    assert_eq!(cache_entries(cache.path()).len(), 2);
}

// A cache is an optimisation and must not be able to break a scan, whatever a stale
// format, a truncated write, or another tool left behind.
#[test]
fn an_unreadable_cache_entry_is_a_miss_never_an_error() {
    let dir = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let lib = dep(dir.path(), &["partition"], &chain("partition", 6));
    let built = cached(&lib, 10, cache.path());
    for e in cache_entries(cache.path()) {
        fs::write(cache.path().join(e), "not a serialized index").unwrap();
    }
    assert_eq!(cached(&lib, 10, cache.path()), built);
}

// A cache shared by two scans running at once: every writer renames a whole entry over
// the key, so a reader at any moment sees a whole entry or a miss, never a torn one.
#[test]
fn concurrent_scans_share_a_cache_safely() {
    let dir = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let lib = dep(dir.path(), &["partition"], &chain("partition", 8));
    let expected = uncached(&lib, 10, LibraryGrain::Unit);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                for _ in 0..5 {
                    assert_eq!(cached(&lib, 10, cache.path()), expected);
                }
            });
        }
    });
    assert_eq!(cache_entries(cache.path()).len(), 1);
}

#[test]
fn an_untouched_reference_cache_entry_is_collected() {
    let dir = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    cached(
        &dep(dir.path(), &["partition"], &chain("partition", 6)),
        10,
        cache.path(),
    );
    assert_eq!(cache_entries(cache.path()).len(), 1);
    sweep_references(cache.path(), -1.0, -1.0);
    assert_eq!(cache_entries(cache.path()), [] as [std::string::String; 0]);
    assert!(cache.path().join(REFERENCE_SWEEP_STAMP).is_file());
}

// `DEADHEAD_CACHE_DIR` is a path a user chose, so the directory may hold files deadhead did not
// put there. Entry names are hex digests, and nothing else is collected.
#[test]
fn the_sweep_collects_only_what_deadhead_wrote() {
    let cache = TempDir::new().unwrap();
    fs::write(cache.path().join("notes.txt"), "a user's file").unwrap();
    fs::write(cache.path().join("Manifest.toml"), "[deps]").unwrap();
    fs::write(cache.path().join("0123456789abcdef"), "an entry").unwrap();
    sweep_references(cache.path(), -1.0, -1.0);
    assert!(!cache.path().join("0123456789abcdef").exists());
    assert!(cache.path().join("notes.txt").is_file());
    assert!(cache.path().join("Manifest.toml").is_file());
}

#[test]
fn a_fresh_reference_cache_entry_survives_collection() {
    let dir = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    cached(
        &dep(dir.path(), &["partition"], &chain("partition", 6)),
        10,
        cache.path(),
    );
    sweep_references(cache.path(), deadhead_core::REFERENCE_MAX_AGE, -1.0);
    assert_eq!(cache_entries(cache.path()).len(), 1);
}

#[test]
fn the_reference_cache_sweep_runs_at_most_once_per_interval() {
    let cache = TempDir::new().unwrap();
    sweep_references(cache.path(), -1.0, -1.0);
    let stale = cache.path().join("0123456789abcdef");
    fs::write(&stale, "an index").unwrap();
    sweep_references(cache.path(), -1.0, deadhead_core::REFERENCE_SWEEP_INTERVAL);
    assert!(stale.is_file());
}

// The sweep reads time since last use, so serving an entry has to record that it was used.
#[test]
fn a_reference_cache_hit_records_the_entry_as_used() {
    let dir = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let lib = dep(dir.path(), &["partition"], &chain("partition", 6));
    cached(&lib, 10, cache.path());
    let entry = cache.path().join(&cache_entries(cache.path())[0]);
    let past = SystemTime::now() - Duration::from_hours(1);
    fs::File::options()
        .write(true)
        .open(&entry)
        .unwrap()
        .set_modified(past)
        .unwrap();
    cached(&lib, 10, cache.path());
    assert!(fs::metadata(&entry).unwrap().modified().unwrap() > past);
}
