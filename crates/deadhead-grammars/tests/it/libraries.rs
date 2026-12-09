//! Library comparison end to end. Ports Dendro.jl's `test/libraries.jl`.

use crate::support::libraries;

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use deadhead_core::{
    AnalyzeRequest, AnalyzeWarning, Band, Config, ConfigChoice, Finding, FindingKind, Findings,
    IndexOptions, Library, LibraryGrain, LineRange, Overrides, ReferenceCache, ReferenceIndex,
    analyze, errors, reference_index, text_report,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use libraries::{cache_entries, chain, guards, libmod, library_corpus, nested_chain, pychain};
use tempfile::TempDir;

fn options(min_size: usize, grain: LibraryGrain, exclude: &HashSet<PathBuf>) -> IndexOptions<'_> {
    IndexOptions {
        min_size,
        grain,
        exclude,
        cache: None,
    }
}

fn index_at(lib: &Path, min_size: usize, grain: LibraryGrain) -> ReferenceIndex {
    let library = Library::new("Dep", &[lib], Vec::new()).unwrap();
    reference_index(
        &library,
        &Registry::new(),
        &options(min_size, grain, &HashSet::new()),
    )
    .unwrap()
}

fn dep(dir: &Path, defs: &str) -> PathBuf {
    let (_, lib) = library_corpus(
        dir,
        &[("util.jl", &chain("chunk_by", 6))],
        &[("Dep.jl", &libmod(&["partition"], defs))],
    );
    lib
}

// A unit-grain index carries near-miss features on whole functions only, since the exact
// hash is the whole verdict for a block; the anchor grain carries them on every anchor.
#[test]
fn the_grain_decides_which_anchors_carry_near_features() {
    let dir = TempDir::new().unwrap();
    let lib = dep(dir.path(), &nested_chain("partition", 8, 0));
    let units = index_at(&lib, 10, LibraryGrain::Unit);
    let anchors = index_at(&lib, 10, LibraryGrain::Anchor);
    assert_eq!(units.grain(), LibraryGrain::Unit);
    assert!(units.anchors().iter().any(|a| !a.whole_unit));
    assert!(
        units
            .anchors()
            .iter()
            .filter(|a| !a.whole_unit)
            .all(|a| a.sequence.is_empty() && a.histogram.is_empty())
    );
    assert!(
        units
            .anchors()
            .iter()
            .filter(|a| a.whole_unit)
            .all(|a| a.sequence.len() == a.size)
    );
    assert!(anchors.anchors().iter().all(|a| !a.sequence.is_empty()));
    assert_eq!(
        units.anchors().iter().map(|a| a.hash).collect::<Vec<_>>(),
        anchors.anchors().iter().map(|a| a.hash).collect::<Vec<_>>()
    );
}

// Each anchor names the top-level definition enclosing it, that definition's publicness in
// the library, and its site relative to the root it was found under, so a depot's version
// slug never reaches a finding.
#[test]
fn an_anchor_names_its_definition_publicness_and_root_relative_site() {
    let dir = TempDir::new().unwrap();
    let defs = chain("partition", 8) + &nested_chain("hidden", 7, 0);
    let index = index_at(&dep(dir.path(), &defs), 10, LibraryGrain::Unit);
    assert_eq!(index.library(), "Dep");
    let whole: Vec<_> = index.anchors().iter().filter(|a| a.whole_unit).collect();
    let sites: Vec<_> = whole
        .iter()
        .map(|a| (a.symbol.as_str(), a.public, a.file.as_str(), a.line))
        .collect();
    assert_eq!(
        sites,
        [
            ("partition", true, "Dep.jl", 4),
            ("hidden", false, "Dep.jl", 15)
        ]
    );
    assert!(index.anchors().iter().any(|a| !a.whole_unit && !a.public));
    assert_eq!(
        index.units(),
        index
            .anchors()
            .iter()
            .enumerate()
            .filter(|(_, a)| a.whole_unit)
            .map(|(i, _)| i)
            .collect::<Vec<_>>()
    );
    let first = &index.anchors()[0];
    assert_eq!(index.matching("julia", first.hash), [0]);
    assert_eq!(index.matching("python", first.hash), [] as [usize; 0]);
}

// A floor nothing in the library clears is how a library of small helpers indexes to
// nothing at all.
#[test]
fn a_floor_nothing_clears_indexes_nothing() {
    let dir = TempDir::new().unwrap();
    let index = index_at(
        &dep(dir.path(), &chain("partition", 6)),
        200,
        LibraryGrain::Unit,
    );
    assert_eq!(index.anchors(), []);
    assert_eq!(index.units(), [] as [usize; 0]);
}

#[test]
fn a_library_whose_language_has_no_linkage_reads_as_private() {
    let dir = TempDir::new().unwrap();
    let lib = dir.path().join("dep");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(
        lib.join("dep.sh"),
        "final_amount() {\n  local accum=0\n  for item in $1; do\n    accum=$((accum + item))\n  done\n  local sum=$((accum + $2))\n  echo \"$sum\"\n}\n",
    )
    .unwrap();
    let index = index_at(&lib, 4, LibraryGrain::Unit);
    assert_ne!(index.anchors(), []);
    assert!(index.anchors().iter().all(|a| !a.public));
}

// --- the passes ---------------------------------------------------------------------

/// A scan of `proj` against `libraries` under `config` (`None` for the defaults), its
/// reference cache in `cache`.
fn scan_against(
    proj: &Path,
    libraries: Vec<Library>,
    config: Option<&str>,
    cache: &Path,
) -> Findings {
    analyze(&request(proj, libraries, config, cache), &Registry::new())
        .unwrap()
        .findings
}

fn request(
    proj: &Path,
    libraries: Vec<Library>,
    config: Option<&str>,
    cache: &Path,
) -> AnalyzeRequest<'static> {
    let config = config.map_or_else(Config::default, |text| {
        let file = cache.with_extension("toml");
        std::fs::write(&file, text).unwrap();
        Config::load(&[file]).unwrap().config
    });
    AnalyzeRequest {
        config: ConfigChoice::Given(config),
        overrides: Overrides {
            libraries: Some(libraries),
            ..Overrides::default()
        },
        reference_cache: ReferenceCache::At(cache.to_owned()),
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![proj.to_owned()])
        }
    }
}

fn of_metric(findings: &Findings, metric: &str) -> Vec<Finding> {
    findings
        .iter()
        .filter(|f| f.metric == metric)
        .cloned()
        .collect()
}

fn only(found: Vec<Finding>) -> Finding {
    assert_eq!(found.len(), 1, "{found:?}");
    found.into_iter().next().unwrap()
}

/// `dir/proj/src` holding `project` and `dir/dep/src` holding `library`, with the library
/// named after its root as a bare path would be, and a cache directory under `dir`.
struct Corpus {
    _dir: TempDir,
    proj: PathBuf,
    lib: Library,
    cache: PathBuf,
}

fn corpus(project: &[(&str, &str)], library: &[(&str, &str)]) -> Corpus {
    let dir = TempDir::new().unwrap();
    let (proj, lib) = library_corpus(dir.path(), project, library);
    Corpus {
        proj,
        lib: Library::from_roots(&[lib], Vec::new()).unwrap(),
        cache: dir.path().join("cache"),
        _dir: dir,
    }
}

impl Corpus {
    fn scan(&self) -> Findings {
        scan_against(&self.proj, vec![self.lib.clone()], None, &self.cache)
    }

    fn scan_with(&self, config: &str) -> Findings {
        scan_against(
            &self.proj,
            vec![self.lib.clone()],
            Some(config),
            &self.cache,
        )
    }
}

fn dep_partition(n: usize) -> String {
    libmod(&["partition"], &chain("partition", n))
}

#[test]
fn an_exact_match_against_a_public_library_function_gates() {
    let c = corpus(
        &[("util.jl", &chain("chunk_by", 6))],
        &[("Dep.jl", &dep_partition(6))],
    );
    let hit = only(of_metric(&c.scan(), "library_duplicate"));
    assert_eq!(hit.kind, FindingKind::Flag);
    assert_eq!(hit.absolute, Band::High);
    // The whole of the project's function is in the library, so coverage is 100.
    assert_eq!(hit.value, Some(100));
    // One location, in the project. Every library fact is evidence in the label.
    assert_eq!(hit.locations.len(), 1);
    let loc = &hit.locations[0];
    assert_eq!(Path::new(&loc.file), c.proj.join("util.jl"));
    assert_eq!(loc.unit, "chunk_by");
    assert!(loc.label.contains("dep.partition public"), "{}", loc.label);
    assert!(loc.label.contains("Dep.jl:"), "{}", loc.label);
}

#[test]
fn a_match_against_a_private_library_function_only_warns() {
    let lib = libmod(&[], &chain("partition", 6));
    let c = corpus(&[("util.jl", &chain("chunk_by", 6))], &[("Dep.jl", &lib)]);
    let hit = only(of_metric(&c.scan(), "library_duplicate"));
    assert_eq!(hit.absolute, Band::Warn);
    assert_eq!(hit.value, Some(100));
    assert!(hit.locations[0].label.contains("internal"));
}

// Half a function cannot be imported, so a block match never gates however public the
// function holding it.
#[test]
fn a_block_matching_inside_a_library_function_warns_and_names_the_symbol() {
    let c = corpus(
        &[("parse.jl", &nested_chain("read_header", 6, 0))],
        &[("Dep.jl", &dep_partition(6))],
    );
    let hit = only(of_metric(&c.scan(), "library_duplicate"));
    assert_eq!(hit.absolute, Band::Warn);
    assert!(hit.value.is_some_and(|v| 0 < v && v < 100));
    assert!(hit.locations[0].label.contains("dep.partition public"));
}

#[test]
fn a_library_whose_language_has_no_linkage_never_gates() {
    let f = |name: &str, a: &str, b: &str| {
        format!(
            "{name}() {{\n  local {a}=0\n  for item in $1; do\n    {a}=$(({a} + item))\n  done\n  local {b}=$(({a} + $2))\n  echo \"${b}\"\n}}\n"
        )
    };
    let c = corpus(
        &[("util.sh", &f("total_price", "subtotal", "grand"))],
        &[("dep.sh", &f("final_amount", "accum", "sum"))],
    );
    let hits = of_metric(&c.scan(), "library_duplicate");
    assert_ne!(hits, [] as [deadhead_core::Finding; 0]);
    assert!(hits.iter().all(|f| f.absolute == Band::Warn));
}

#[test]
fn a_library_in_another_language_reports_nothing() {
    let c = corpus(
        &[("util.jl", &chain("chunk_by", 6))],
        &[("dep.py", &pychain("chunk_by", 6))],
    );
    assert_eq!(
        of_metric(&c.scan(), "library_duplicate"),
        [] as [deadhead_core::Finding; 0]
    );
}

fn library_warnings(c: &Corpus) -> Vec<String> {
    let request = request(&c.proj, vec![c.lib.clone()], None, &c.cache);
    let analysis = analyze(&request, &Registry::new()).unwrap();
    analysis
        .warnings
        .iter()
        .filter(|w| matches!(w, AnalyzeWarning::EmptyLibrary(_)))
        .map(ToString::to_string)
        .collect()
}

// A library that reads nothing turns both library passes off, as a missing path would.
#[test]
fn a_library_with_no_file_in_a_scanned_language_warns() {
    let other = corpus(
        &[("util.jl", &chain("chunk_by", 6))],
        &[("dep.py", &pychain("chunk_by", 6))],
    );
    let empty = corpus(&[("util.jl", &chain("chunk_by", 6))], &[]);
    for c in [other, empty] {
        let root = c.lib.roots()[0].display().to_string();
        let warned = library_warnings(&c);
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(
            warned[0].contains(&format!("`{}`", c.lib.name())),
            "{warned:?}"
        );
        assert!(warned[0].contains(&root), "{warned:?}");
    }
}

#[test]
fn a_library_in_a_scanned_language_raises_no_warning() {
    let c = corpus(
        &[("util.jl", &chain("chunk_by", 6))],
        &[("Dep.jl", &dep_partition(6))],
    );
    assert_eq!(library_warnings(&c), [] as [std::string::String; 0]);
}

#[test]
fn deadhead_ignore_suppresses_a_library_duplicate_and_keeps_counting_it() {
    let src = format!(
        "# deadhead-ignore: library_duplicate\n{}",
        chain("chunk_by", 6)
    );
    let c = corpus(&[("util.jl", &src)], &[("Dep.jl", &dep_partition(6))]);
    let findings = c.scan();
    assert!(only(of_metric(&findings, "library_duplicate")).suppressed);
    assert_eq!(
        of_metric(&findings.active(), "library_duplicate"),
        [] as [deadhead_core::Finding; 0]
    );
}

// Pointing a library at the project's own source would otherwise report every function as
// a duplicate of itself.
#[test]
fn a_library_root_inside_the_scanned_corpus_is_dropped() {
    let c = corpus(&[("util.jl", &chain("chunk_by", 6))], &[]);
    let own = Library::from_roots(&[&c.proj], Vec::new()).unwrap();
    let findings = scan_against(&c.proj, vec![own], None, &c.cache);
    assert_eq!(
        of_metric(&findings, "library_duplicate"),
        [] as [deadhead_core::Finding; 0]
    );
}

#[test]
fn a_named_library_labels_its_evidence_with_its_name() {
    let c = corpus(
        &[("util.jl", &chain("chunk_by", 6))],
        &[("Dep.jl", &dep_partition(6))],
    );
    let named = Library::new("Dep", c.lib.roots(), Vec::new()).unwrap();
    let hit = only(of_metric(
        &scan_against(&c.proj, vec![named], None, &c.cache),
        "library_duplicate",
    ));
    assert!(hit.locations[0].label.contains("Dep.partition public"));
}

#[test]
fn no_libraries_leaves_the_scan_unchanged() {
    let c = corpus(&[("util.jl", &chain("chunk_by", 6))], &[]);
    let plain = analyze(
        &AnalyzeRequest {
            config: ConfigChoice::Given(Config::default()),
            ..AnalyzeRequest {
                scripts: Some(LuaHost::builtin()),
                ..AnalyzeRequest::new(vec![c.proj.clone()])
            }
        },
        &Registry::new(),
    )
    .unwrap()
    .findings;
    let empty = scan_against(&c.proj, Vec::new(), None, &c.cache);
    assert_eq!(text_report(&plain, true), text_report(&empty, true));
    assert!(!text_report(&plain, true).contains("library_"));
    assert_eq!(cache_entries(&c.cache), [] as [std::string::String; 0]);
}

// Indexing is the dominant cost of a cross-corpus scan, so a project that turned both
// passes off pays none of it. An empty cache says the work did not happen, where an empty
// report only says it was discarded.
#[test]
fn both_passes_off_costs_no_indexing_at_all() {
    let c = corpus(
        &[("util.jl", &chain("chunk_by", 6))],
        &[("Dep.jl", &dep_partition(6))],
    );
    let findings =
        c.scan_with("[rules]\nlibrary_duplicate = false\nlibrary_near_duplicate = false\n");
    assert_eq!(
        of_metric(&findings, "library_duplicate"),
        [] as [deadhead_core::Finding; 0]
    );
    assert_eq!(cache_entries(&c.cache), [] as [std::string::String; 0]);
}

#[test]
fn an_edited_copy_of_a_library_function_is_a_near_duplicate() {
    let c = corpus(
        &[("util.jl", &chain("chunk_by", 9))],
        &[("Dep.jl", &dep_partition(8))],
    );
    let findings = c.scan();
    // One added statement changes the shape, so the exact join misses it entirely.
    assert_eq!(
        of_metric(&findings, "library_duplicate"),
        [] as [deadhead_core::Finding; 0]
    );
    let hit = only(of_metric(&findings, "library_near_duplicate"));
    assert_eq!(hit.kind, FindingKind::Flag);
    // Never `High`, whatever the evidence: it proposes and never gates.
    assert_eq!(hit.absolute, Band::Warn);
    // Coverage is the LCS against the project's own unit, so the added statement is what
    // it falls short of 100 by.
    assert!(hit.value.is_some_and(|v| (80..100).contains(&v)), "{hit:?}");
    assert!(hit.locations[0].label.contains("dep.partition public"));
    let gated = errors(
        &request(&c.proj, vec![c.lib.clone()], None, &c.cache),
        &Registry::new(),
        None,
    )
    .unwrap()
    .findings;
    assert_eq!(
        of_metric(&gated, "library_near_duplicate"),
        [] as [deadhead_core::Finding; 0]
    );
    let off = c.scan_with("[rules]\nlibrary_near_duplicate = false\n");
    assert_eq!(
        of_metric(&off, "library_near_duplicate"),
        [] as [deadhead_core::Finding; 0]
    );
}

#[test]
fn an_exact_library_match_is_not_reported_again_as_a_near_duplicate() {
    let c = corpus(
        &[("util.jl", &chain("chunk_by", 8))],
        &[("Dep.jl", &dep_partition(8))],
    );
    let findings = c.scan();
    assert_eq!(of_metric(&findings, "library_duplicate").len(), 1);
    assert_eq!(
        of_metric(&findings, "library_near_duplicate"),
        [] as [deadhead_core::Finding; 0]
    );
}

const ANCHOR_GRAIN: &str = "[clones]\nlibrary_anchor_grain = true\n";

// A function the library already holds whole names its import through the exact finding; a
// similar library function besides adds a second import to weigh for the same code.
#[test]
fn a_unit_matched_whole_is_not_also_a_near_duplicate_of_another_library_function() {
    let library = libmod(
        &["partition", "grow"],
        &(chain("partition", 8) + &chain("grow", 9)),
    );
    let c = corpus(
        &[("util.jl", &chain("chunk_by", 8))],
        &[("Dep.jl", &library)],
    );
    for config in ["", ANCHOR_GRAIN] {
        let findings = c.scan_with(config);
        let exact = only(of_metric(&findings, "library_duplicate"));
        assert!(exact.locations[0].label.contains("dep.partition public"));
        assert!(
            of_metric(&findings, "library_near_duplicate").is_empty(),
            "{config}: {findings:?}"
        );
    }
}

// The near pass leaves a unit held whole to the exact finding only while the exact pass runs;
// with `library_duplicate` off nothing else would report the code.
#[test]
fn a_unit_matched_whole_reports_its_near_matches_when_the_exact_pass_is_off() {
    let library = libmod(
        &["partition", "grow"],
        &(chain("partition", 8) + &chain("grow", 9)),
    );
    let c = corpus(
        &[("util.jl", &chain("chunk_by", 8))],
        &[("Dep.jl", &library)],
    );
    for config in ["", ANCHOR_GRAIN] {
        let findings = c.scan_with(&format!("{config}[rules]\nlibrary_duplicate = false\n"));
        assert_eq!(
            of_metric(&findings, "library_duplicate"),
            [] as [deadhead_core::Finding; 0]
        );
        let near = only(of_metric(&findings, "library_near_duplicate"));
        let label = &near.locations[0].label;
        assert!(label.contains("dep.partition public"), "{config}: {label}");
        assert!(label.contains("dep.grow public"), "{config}: {label}");
    }
}

#[test]
fn the_anchor_grain_finds_an_edited_copy_inside_a_larger_function() {
    // Padded far enough that the enclosing function lands two size bands above the library
    // function, so the unit-grain query never proposes the pair.
    let c = corpus(
        &[("parse.jl", &nested_chain("read_header", 9, 40))],
        &[("Dep.jl", &dep_partition(8))],
    );
    assert_eq!(
        of_metric(&c.scan(), "library_near_duplicate"),
        [] as [deadhead_core::Finding; 0]
    );
    let hit = only(of_metric(
        &c.scan_with(ANCHOR_GRAIN),
        "library_near_duplicate",
    ));
    // The coverage denominator stays the project's whole enclosing unit.
    assert!(hit.value.is_some_and(|v| 0 < v && v < 100));
    assert_eq!(hit.absolute, Band::Warn);
    assert!(hit.locations[0].label.contains("dep.partition public"));
}

// Julia puts several methods of one name in one file, so a name does not identify a unit.
// The first method matches the library function whole; the second is far larger and holds
// a matching block. Keyed by name, the second would read as covered by the first.
#[test]
fn two_methods_of_one_name_are_not_confused_for_each_other() {
    let second = nested_chain("decode", 9, 40).replacen(
        "function decode(decode0)",
        "function decode(decode0, fallback::Int)",
        1,
    );
    let src = chain("decode", 9) + &second;
    let c = corpus(&[("util.jl", &src)], &[("Dep.jl", &dep_partition(8))]);
    let hits = of_metric(&c.scan_with(ANCHOR_GRAIN), "library_near_duplicate");
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert!(hits.iter().all(|f| f.locations[0].unit == "decode"));
    assert_ne!(hits[0].locations[0].line, hits[1].locations[0].line);
}

#[test]
fn a_dissimilar_project_function_matches_no_library_function() {
    let c = corpus(
        &[("util.jl", &guards("chunk_by", 8))],
        &[("Dep.jl", &dep_partition(8))],
    );
    let findings = c.scan();
    assert_eq!(
        of_metric(&findings, "library_near_duplicate"),
        [] as [deadhead_core::Finding; 0]
    );
    assert_eq!(
        of_metric(&findings, "library_duplicate"),
        [] as [deadhead_core::Finding; 0]
    );
}

// Both library passes fan out over files and pairs, so the report must not depend on the
// thread count.
#[test]
fn library_findings_are_the_same_at_any_thread_count() {
    let project = [
        ("a.jl", chain("chunk_by", 9)),
        ("b.jl", chain("split_at", 6)),
        ("c.jl", nested_chain("read_header", 6, 0)),
    ];
    let project: Vec<(&str, &str)> = project.iter().map(|(n, s)| (*n, s.as_str())).collect();
    let lib = libmod(
        &["partition"],
        &(chain("partition", 8) + &chain("window", 6)),
    );
    let c = corpus(&project, &[("Dep.jl", &lib)]);
    let at = |threads: usize| {
        let request = AnalyzeRequest {
            threads: Some(threads),
            ..request(&c.proj, vec![c.lib.clone()], Some(ANCHOR_GRAIN), &c.cache)
        };
        analyze(&request, &Registry::new()).unwrap().findings
    };
    let one = at(1);
    assert!(one.iter().any(|f| f.metric == "library_near_duplicate"));
    assert!(one.iter().any(|f| f.metric == "library_duplicate"));
    assert_eq!(at(4), one);
}

// A library inside the scanned roots has its scanned files left out, so a file never
// matches itself. When that leaves nothing, the warning names the overlap as the cause.
#[test]
fn a_library_that_is_the_scanned_corpus_says_so() {
    let mut c = corpus(&[("util.jl", &chain("chunk_by", 6))], &[]);
    c.lib = Library::from_roots(std::slice::from_ref(&c.proj), Vec::new()).unwrap();
    let warned = library_warnings(&c);
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0].contains("also scanned"), "{warned:?}");
    assert!(!warned[0].contains("no file in a language"), "{warned:?}");
}

impl Corpus {
    /// A scan under `config` diff-scoped to `ranges`, relative to the project root.
    fn scan_scoped(&self, config: &str, ranges: &[(&str, LineRange)]) -> Findings {
        let proj = std::fs::canonicalize(&self.proj).unwrap();
        let repo = crate::support::scoped::StubRepository::new(&proj, ranges);
        let req = AnalyzeRequest {
            base: Some("HEAD".into()),
            repository: Some(&repo),
            ..request(&proj, vec![self.lib.clone()], Some(config), &self.cache)
        };
        analyze(&req, &Registry::new()).unwrap().findings
    }
}

// A region yields to the larger match around it only when that match survives the scope:
// an edit inside a function the library holds whole, its first line untouched, reports the
// body it touched rather than nothing.
#[test]
fn an_exact_region_yields_only_to_a_match_the_scope_keeps() {
    let c = corpus(
        &[("util.jl", &chain("chunk_by", 8))],
        &[("Dep.jl", &dep_partition(8))],
    );
    let body = c.scan_scoped("", &[("util.jl", 2..=9)]);
    let hit = only(of_metric(&body, "library_duplicate"));
    assert_eq!(hit.locations[0].line, 2, "{hit:?}");
    let head = c.scan_scoped("", &[("util.jl", 1..=1)]);
    let hit = only(of_metric(&head, "library_duplicate"));
    assert_eq!(hit.locations[0].line, 1, "{hit:?}");
}

#[test]
fn a_near_region_yields_only_to_a_whole_match_the_scope_keeps() {
    let c = corpus(
        &[("util.jl", &chain("chunk_by", 9))],
        &[("Dep.jl", &dep_partition(8))],
    );
    let whole = only(of_metric(
        &c.scan_with(ANCHOR_GRAIN),
        "library_near_duplicate",
    ));
    assert_eq!(whole.locations[0].line, 1, "{whole:?}");
    let body = c.scan_scoped(ANCHOR_GRAIN, &[("util.jl", 2..=10)]);
    let hit = only(of_metric(&body, "library_near_duplicate"));
    assert_eq!(hit.locations[0].line, 2, "{hit:?}");
}

// A block a library holds exactly is `library_duplicate`'s, whether or not its unit is: a
// similar library block besides is a second import to weigh for the same code. Unscoped,
// the project function's own near match covers the block; an edit below its first line
// scopes that out, and the block must still report once.
#[test]
fn a_block_matched_exactly_is_not_also_a_near_duplicate_of_another_library_block() {
    // Each library function wraps its block in guard clauses the project lacks, so no
    // project function is near a library function whole and no block sits below one.
    let guarded = |name: &str, n: usize| {
        let inner = nested_chain(name, n, 0);
        let (head, rest) = inner.split_once('\n').unwrap();
        let guards = (1..=12).fold(String::new(), |mut out, i| {
            let _ = writeln!(out, "    if {name}0 < -{i}\n        return -{i}\n    end");
            out
        });
        format!("{head}\n{guards}{rest}")
    };
    let library = libmod(
        &["part", "grow"],
        &(guarded("part", 8) + &guarded("grow", 9)),
    );
    let c = corpus(
        &[("util.jl", &nested_chain("chunk_by", 8, 6))],
        &[("Dep.jl", &library)],
    );
    let findings = c.scan_scoped(ANCHOR_GRAIN, &[("util.jl", 2..=20)]);
    let exact = only(of_metric(&findings, "library_duplicate"));
    let block = exact.locations[0].line;
    assert!(block > 1, "{exact:?}");
    let near = of_metric(&findings, "library_near_duplicate");
    assert!(
        near.iter().all(|f| f.locations[0].line != block),
        "{near:?}"
    );
}

// The unit-level drop is decided against the scope too. An edit inside a function the
// library holds whole, its first line untouched, scopes the whole match out, and the body
// block it reports instead stays the exact pass's alone.
#[test]
fn a_unit_matched_whole_yields_its_near_blocks_only_while_the_scope_keeps_it() {
    let library = libmod(
        &["partition", "grow"],
        &(chain("partition", 8) + &chain("grow", 9)),
    );
    let c = corpus(
        &[("util.jl", &chain("chunk_by", 8))],
        &[("Dep.jl", &library)],
    );
    let body = c.scan_scoped(ANCHOR_GRAIN, &[("util.jl", 2..=9)]);
    let hit = only(of_metric(&body, "library_duplicate"));
    assert_eq!(hit.locations[0].line, 2, "{hit:?}");
    assert!(
        of_metric(&body, "library_near_duplicate").is_empty(),
        "{body:?}"
    );
}
