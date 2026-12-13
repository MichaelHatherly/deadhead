//! Exact clone detection end to end. Ports the exact-clone items of Dendro.jl's
//! `test/clones.jl` and the duplicate items of `test/corpus.jl`, `test/config.jl` and
//! `test/ignore.jl`.

use crate::support::findings::{assert_none, assert_some, only, with_metric};
use crate::support::libraries::pychain;
use deadhead_lua::LuaHost;
use std::fs;
use std::path::{Path, PathBuf};

use crate::support::{self, digests};

use deadhead_core::{
    AnalyzeRequest, Band, Config, ConfigChoice, ConfigSources, CorpusCx, CorpusPass,
    DEFAULT_MIN_SIZE, DEFAULT_THRESHOLD, ExactClones, Finding, FindingKind, Findings,
    GrammarSource, LineRange, Location, NearSettings, Overrides, PairCache, ScanRules, analyze,
    clone_similarity, clone_units, cluster_duplicates, cluster_near_duplicates, digest_file,
    errors, pair_similarity, unit_floor,
};
use deadhead_grammars::Registry;
use deadhead_testkit::julia::chain;
use deadhead_testkit::{scan, write_files};
use tempfile::TempDir;

fn write(path: &Path, text: &str) -> String {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    path.to_string_lossy().replace('\\', "/")
}

fn request(roots: &[&Path], overrides: Overrides) -> AnalyzeRequest<'static> {
    AnalyzeRequest {
        overrides,
        ..scan::request(roots)
    }
}

fn scan_with(roots: &[&Path], overrides: Overrides) -> Findings {
    analyze(&request(roots, overrides), &Registry::new())
        .unwrap()
        .findings
}

fn scan(root: &Path) -> Findings {
    scan_with(&[root], Overrides::default())
}

/// A scan with the clone floor at one named node, so a small fixture duplicates.
fn scan_small(roots: &[&Path]) -> Findings {
    scan_with(
        roots,
        Overrides {
            min_size: Some(1),
            ..Overrides::default()
        },
    )
}

fn duplicates(findings: &Findings) -> Vec<Finding> {
    with_metric(findings, "duplicate")
}

/// `read` of each of `f`'s locations, sorted.
fn sorted<'a>(f: &'a Finding, read: impl Fn(&'a Location) -> &'a String) -> Vec<&'a str> {
    let mut out: Vec<_> = f.locations.iter().map(|l| read(l).as_str()).collect();
    out.sort_unstable();
    out
}

/// The duplicates a scan finds over a folder holding each `(name, text)` of `files`.
fn duplicates_between(files: &[(&str, &str)]) -> Vec<Finding> {
    let dir = TempDir::new().unwrap();
    write_files(dir.path(), files);
    duplicates(&scan(dir.path()))
}

/// Asserts no duplicate joins the files `a.{ext}` and `b.{ext}`, holding `a` and `b`.
#[track_caller]
fn assert_no_duplicate(ext: &str, a: &str, b: &str) {
    let (a_path, b_path) = (format!("a.{ext}"), format!("b.{ext}"));
    assert_none(&duplicates_between(&[(&a_path, a), (&b_path, b)]));
}

/// Asserts `source("a")` in `a.{ext}` and `source("b")` in `b.{ext}` form one duplicate of
/// the units `a` and `b`.
#[track_caller]
fn assert_copies_duplicate(ext: &str, source: impl Fn(&str) -> String) {
    let (a_path, b_path) = (format!("a.{ext}"), format!("b.{ext}"));
    let hit = only(duplicates_between(&[
        (&a_path, source("a").as_str()),
        (&b_path, source("b").as_str()),
    ]));
    assert_eq!(units(&hit), ["a", "b"]);
}

/// [`assert_no_duplicate`] over `fill(a)` and `fill(b)`.
#[track_caller]
fn assert_fillings_apart(ext: &str, fill: impl Fn(&str) -> String, a: &str, b: &str) {
    assert_no_duplicate(ext, &fill(a), &fill(b));
}

/// [`assert_no_duplicate`] over Julia files.
#[track_caller]
fn assert_no_julia_duplicate(a: &str, b: &str) {
    assert_no_duplicate("jl", a, b);
}

fn units(f: &Finding) -> Vec<&str> {
    sorted(f, |l| &l.unit)
}

fn files(f: &Finding) -> Vec<&str> {
    sorted(f, |l| &l.file)
}

const F: &str = "function f(x)\n    y = x + 1\n    return y * 2\nend\n";
const G: &str = "function g(total)\n    acc = total + 99\n    return acc * 7\nend\n";
const H: &str = "function h(n)\n    m = n + 5\n    return m * 3\nend\n";

#[test]
fn analyze_clusters_duplicates_across_files() {
    let dir = TempDir::new().unwrap();
    let a = write(&dir.path().join("a.jl"), F);
    let b = write(&dir.path().join("b.jl"), G);
    write(
        &dir.path().join("c.jl"),
        "function busy(a, b, c, d, e, f)\n    1\nend\n",
    );
    let found = scan_small(&[dir.path()]);
    // The clone pass and the per-function metrics report from one scan.
    assert!(found.iter().any(|f| f.metric == "parameter_count"));
    let hit = only(duplicates(&found));
    assert_eq!(hit.metric, "duplicate");
    assert_eq!(hit.kind, FindingKind::Flag);
    assert_eq!(hit.value, Some(2));
    assert_eq!(files(&hit), [a.as_str(), b.as_str()]);
    assert_eq!(units(&hit), ["f", "g"]);
    assert!(hit.locations.iter().all(|l| l.line == 1));
}

#[test]
fn analyze_scans_multiple_roots_as_one_corpus() {
    let (r1, r2) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let a = write(&r1.path().join("a.jl"), F);
    let b = write(&r2.path().join("b.jl"), G);
    let hit = only(duplicates(&scan_small(&[r1.path(), r2.path()])));
    assert_eq!(hit.value, Some(2));
    let mut expected = [a, b];
    expected.sort();
    assert_eq!(files(&hit), expected);
    assert_eq!(units(&hit), ["f", "g"]);
}

#[test]
fn analyze_clusters_more_than_two_duplicates() {
    let dir = TempDir::new().unwrap();
    let a = write(&dir.path().join("a.jl"), F);
    let b = write(&dir.path().join("b.jl"), G);
    let c = write(&dir.path().join("c.jl"), H);
    let hit = only(duplicates(&scan_small(&[dir.path()])));
    assert_eq!(hit.value, Some(3));
    assert_eq!(files(&hit), [a.as_str(), b.as_str(), c.as_str()]);
}

#[test]
fn analyze_size_gate() {
    let dir = TempDir::new().unwrap();
    write(
        &dir.path().join("a.jl"),
        "function getx()\n    y = x\n    y\nend\n",
    );
    write(
        &dir.path().join("b.jl"),
        "function getx()\n    y = x\n    y\nend\n",
    );
    assert_none(&duplicates(&scan(dir.path())));
    assert_eq!(duplicates(&scan_small(&[dir.path()])).len(), 1);
}

#[test]
fn analyze_ignores_lone_functions() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("a.jl"), F);
    write(
        &dir.path().join("b.jl"),
        "function g(p, q)\n    while p > q\n        p -= 1\n    end\n    return p\nend\n",
    );
    assert_none(&duplicates(&scan_small(&[dir.path()])));
}

// Each language has its own pair; the (language, hash) key keeps them from merging into
// one cross-language cluster.
#[test]
fn analyze_does_not_cluster_across_languages() {
    let dir = TempDir::new().unwrap();
    write(
        &dir.path().join("a.jl"),
        "function f(x)\n    y = x + 1\n    return y * 2\nend\nfunction f2(x)\n    y = x + 1\n    return y * 2\nend\n",
    );
    write(
        &dir.path().join("a.py"),
        "def f(x):\n    y = x + 1\n    return y * 2\ndef f2(x):\n    y = x + 1\n    return y * 2\n",
    );
    let found = duplicates(&scan_small(&[dir.path()]));
    assert_eq!(found.len(), 2);
    for f in &found {
        let ext = |l: &deadhead_core::Location| Path::new(&l.file).extension().map(PathBuf::from);
        assert!(f.locations.iter().all(|l| ext(l) == ext(&f.locations[0])));
    }
}

#[test]
fn analyze_detects_duplicates_within_one_file() {
    let dir = TempDir::new().unwrap();
    let file = write(
        &dir.path().join("a.jl"),
        "function f(x)\n    y = x + 1\n    return y * 2\nend\nfunction g(t)\n    z = t + 9\n    return z * 7\nend\n",
    );
    let hit = only(duplicates(&scan_small(&[Path::new(&file)])));
    assert_eq!(hit.value, Some(2));
    assert!(hit.locations.iter().all(|l| l.file == file));
    assert_eq!(units(&hit), ["f", "g"]);
}

#[test]
fn analyze_respects_deadhead_ignore_duplicate() {
    let dir = TempDir::new().unwrap();
    write(
        &dir.path().join("a.jl"),
        &format!("# deadhead-ignore: duplicate\n{F}"),
    );
    write(
        &dir.path().join("b.jl"),
        &format!("# deadhead-ignore: duplicate\n{G}"),
    );
    let found = scan_small(&[dir.path()]);
    assert!(
        found
            .iter()
            .any(|f| f.metric == "duplicate" && f.suppressed)
    );
    assert_none(&duplicates(&found.active()));
}

// Each copy is a separate edit, so a directive accepts only the sites present when it was
// written: a copy without one keeps the cluster reported, and the report names it.
#[test]
fn a_duplicate_needs_a_directive_at_every_copy() {
    let dir = TempDir::new().unwrap();
    write(
        &dir.path().join("a.jl"),
        &format!("# deadhead-ignore: duplicate\n{F}"),
    );
    write(&dir.path().join("b.jl"), G);
    let found = scan_small(&[dir.path()]);
    let hit = only(duplicates(&found.active()));
    let accepted: Vec<(bool, bool)> = hit
        .locations
        .iter()
        .map(|l| (l.file.ends_with("a.jl"), l.accepted))
        .collect();
    assert_eq!(accepted, [(true, true), (false, false)]);
}

// alpha and beta are not whole-function clones: beta has an extra call and a different
// return. Only the while-loop body is shared, an identical block.
#[test]
fn analyze_detects_a_duplicated_block_across_functions() {
    let dir = TempDir::new().unwrap();
    let a = write(
        &dir.path().join("a.jl"),
        "function alpha(x)\n    seen = 0\n    while x > 0\n        seen += x\n        seen *= 2\n        x -= 1\n    end\n    return seen\nend\n",
    );
    let b = write(
        &dir.path().join("b.jl"),
        "function beta(p, q)\n    acc = 1\n    helper(q)\n    while p > 0\n        acc += p\n        acc *= 2\n        p -= 1\n    end\n    return acc + q\nend\n",
    );
    let hit = only(duplicates(&scan_small(&[dir.path()])));
    assert_eq!(hit.value, Some(2));
    assert_eq!(units(&hit), ["alpha", "beta"]);
    assert_eq!(files(&hit), [a.as_str(), b.as_str()]);
}

// The function, its body and the if-body all duplicate; only the maximal one, the
// function, is reported.
#[test]
fn maximality_reports_the_function_not_its_blocks() {
    let dir = TempDir::new().unwrap();
    let src = "function f(x)\n    if x > 0\n        y = x + 1\n        z = y * 2\n        return z\n    end\n    return 0\nend\n";
    write(&dir.path().join("a.jl"), src);
    write(&dir.path().join("b.jl"), &src.replace("f(x)", "g(w)"));
    let hit = only(duplicates(&scan_small(&[dir.path()])));
    assert_eq!(hit.value, Some(2));
    assert!(hit.locations.iter().all(|l| l.line == 1));
}

// The blocks maximality hides are kept beside the analysis, so a gate reading a base
// revision knows a block its cover hid there.
#[test]
fn maximality_keeps_the_blocks_it_hides_as_covered() {
    let dir = TempDir::new().unwrap();
    let src = "function f(x)\n    if x > 0\n        y = x + 1\n        z = y * 2\n        return z\n    end\n    return 0\nend\n";
    write(&dir.path().join("a.jl"), src);
    write(&dir.path().join("b.jl"), &src.replace("f(x)", "g(w)"));
    let overrides = Overrides {
        min_size: Some(1),
        ..Overrides::default()
    };
    let analysis = analyze(&request(&[dir.path()], overrides), &Registry::new()).unwrap();
    assert_eq!(duplicates(&analysis.findings).len(), 1);
    assert_some(&analysis.covered);
    for hidden in &analysis.covered {
        assert_eq!(hidden.metric, "duplicate");
        assert_eq!(units(hidden), ["f", "g"]);
        assert!(hidden.locations.iter().all(|l| l.line > 1), "{hidden:?}");
    }
}

// An enclosing function's hash leaves its nested callables out, so `outer`'s copy in
// b.py says nothing about `inner`: `inner` and `lone` are still a clone pair.
#[test]
fn a_nested_callable_is_not_covered_by_its_enclosing_functions_clone() {
    let dir = TempDir::new().unwrap();
    let tail = "    total = 0\n    for x in xs:\n        if x > 0:\n            total += x\n    return total\n";
    let a = write(
        &dir.path().join("a.py"),
        &format!(
            "def outer(xs):\n    def inner(rows):\n        for r in rows:\n            if r.kind == 1:\n                r.value = r.base * 2\n            elif r.kind == 2:\n                r.value = r.base * 3\n        return rows\n{tail}"
        ),
    );
    write(
        &dir.path().join("b.py"),
        &format!("def outer2(xs):\n    def helper(q):\n        return q\n{tail}"),
    );
    let c = write(
        &dir.path().join("c.py"),
        "def lone(cols):\n    for c in cols:\n        if c.kind == 1:\n            c.value = c.base * 2\n        elif c.kind == 2:\n            c.value = c.base * 3\n    return cols\n",
    );
    let found = duplicates(&scan(dir.path()));
    let nested = found
        .iter()
        .find(|f| f.locations.iter().any(|l| l.unit == "inner"))
        .unwrap_or_else(|| panic!("inner is not reported: {found:?}"));
    assert_eq!(units(nested), ["inner", "lone"]);
    assert_eq!(files(nested), [a.as_str(), c.as_str()]);
}

// When each copy of a nested callable sits inside a copy of one enclosing clone, the
// enclosing clone already says it: one finding, not one per nesting level.
#[test]
fn a_nested_callable_inside_each_enclosing_copy_is_not_reported_again() {
    let dir = TempDir::new().unwrap();
    let src = "def outer(xs):\n    def inner(rows):\n        for r in rows:\n            if r.kind == 1:\n                r.value = r.base * 2\n            elif r.kind == 2:\n                r.value = r.base * 3\n        return rows\n    total = 0\n    for x in xs:\n        if x > 0:\n            total += x\n    return total\n";
    write(&dir.path().join("a.py"), src);
    write(&dir.path().join("b.py"), &src.replace("outer", "outer2"));
    let hit = only(duplicates(&scan(dir.path())));
    assert_eq!(units(&hit), ["outer", "outer2"]);
}

// Two unrelated symbol-coercion stubs, 10 named nodes each, control-free: the shape
// coincides across unrelated code, so it anchors at the block floor.
#[test]
fn trivial_one_line_functions_of_the_same_shape_are_not_duplicates() {
    assert_no_julia_duplicate(
        "_normalize_syms(x::Symbol) = [x]\n",
        "_flatten_cols(c::Symbol) = [c]\n",
    );
}

// A comprehension's `for` is a clause, not a loop, so these are control-free at 16 named
// nodes: a shape, not logic.
#[test]
fn trivial_comprehension_wrappers_are_not_duplicates() {
    assert_no_julia_duplicate(
        "_as_pairs(v) = [_as_pair(p) for p in v]\n",
        "_truthy_vec(col) = [_truthy_one(v) for v in col]\n",
    );
}

// Control-free, with a body of three statements that clears the block floor on its own.
// Triviality raises a floor; it never exempts.
#[test]
fn a_control_free_function_above_the_block_floor_still_duplicates() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("a.jl"), &chain("f", 3));
    write(&dir.path().join("b.jl"), &chain("g", 3));
    let hit = only(duplicates(&scan(dir.path())));
    assert_eq!(units(&hit), ["f", "g"]);
}

/// A Rust accessor whose body is one call: a typed signature, a lone expression.
fn rust_accessor(ty: &str, field: &str, method: &str) -> String {
    format!(
        "pub struct {ty} {{ {field}: Vec<usize> }}\nimpl {ty} {{\n    pub fn {method}(&self, n: usize) -> Option<&usize> {{\n        self.{field}.get(n)\n    }}\n}}\n"
    )
}

// Each accessor is over 20 named nodes, most of them its signature; the body is one call.
// A control-free function clears the block floor on its body, so the signature's types do
// not make two unrelated getters a clone.
#[test]
fn a_one_line_rust_accessor_does_not_clear_the_floor_on_its_signature() {
    assert_no_duplicate(
        "rs",
        &rust_accessor("A", "ids", "id_at"),
        &rust_accessor("B", "names", "name_at"),
    );
    let files = digests::digest(&[("rust", "a.rs", &rust_accessor("A", "ids", "id_at"))]);
    assert!(clone_units(&files, DEFAULT_MIN_SIZE, "near_duplicate").is_empty());
}

// 16 named nodes each, the comprehension pair's size, but the ternary is control flow.
#[test]
fn a_small_control_bearing_function_still_duplicates() {
    let dir = TempDir::new().unwrap();
    write(
        &dir.path().join("a.jl"),
        "guard_a(v) = v > 0 ? v : zero(v)\n",
    );
    write(
        &dir.path().join("b.jl"),
        "guard_b(w) = w > 0 ? w : zero(w)\n",
    );
    let hit = only(duplicates(&scan(dir.path())));
    assert_eq!(units(&hit), ["guard_a", "guard_b"]);
}

// The `if` body is 29 named nodes and identical in both; everything around it differs.
#[test]
fn a_duplicated_block_inside_different_functions_still_anchors() {
    let dir = TempDir::new().unwrap();
    let body = "    if t > 0\n        t = t + 1\n        t = t * 2\n        t = t - 3\n        t = t + 4\n    end\n";
    write(
        &dir.path().join("a.jl"),
        &format!("function alpha(a)\n    t = a\n{body}    return t\nend\n"),
    );
    write(
        &dir.path().join("b.jl"),
        &format!(
            "function beta(b, c, d)\n    t = b * c * d\n{body}    q = t - b\n    return q\nend\n"
        ),
    );
    let hit = only(duplicates(&scan(dir.path())));
    assert_eq!(hit.locations.len(), 2);
    // Line 4 is the first statement of the shared block, not the enclosing function.
    assert!(hit.locations.iter().all(|l| l.line == 4));
    assert_eq!(units(&hit), ["alpha", "beta"]);
}

// 18 named nodes each, control-free, on a second grammar.
#[test]
fn trivial_python_methods_of_the_same_shape_are_not_duplicates() {
    assert_no_duplicate(
        "py",
        "class A:\n    def __repr__(self):\n        return \"A(%r, %r)\" % (self.x, self.y)\n",
        "class B:\n    def __repr__(self):\n        return \"B(%r, %r)\" % (self.u, self.v)\n",
    );
}

// The `if` keeps the pair above the control-free floor, so this exercises the config knob.
#[test]
fn config_sets_clone_detection_thresholds() {
    let dir = TempDir::new().unwrap();
    write(
        &dir.path().join("a.jl"),
        "function f(x)\n    y = x + 1\n    if y > 0\n        y = y * 2\n    end\n    return y\nend\n",
    );
    write(
        &dir.path().join("b.jl"),
        "function g(total)\n    acc = total + 99\n    if acc > 0\n        acc = acc * 7\n    end\n    return acc\nend\n",
    );
    let configured = || {
        let req = AnalyzeRequest {
            config: ConfigChoice::Discover(ConfigSources {
                explicit: Some(dir.path().join(".deadhead.toml")),
                ..ConfigSources::default()
            }),
            ..AnalyzeRequest {
                scripts: Some(LuaHost::builtin()),
                ..AnalyzeRequest::new(vec![dir.path().to_owned()])
            }
        };
        analyze(&req, &Registry::new()).unwrap().findings
    };
    write(&dir.path().join(".deadhead.toml"), "");
    assert_some(&duplicates(&configured()));
    write(
        &dir.path().join(".deadhead.toml"),
        "[clones]\nmin_size = 1000\n",
    );
    assert_none(&duplicates(&configured()));
}

// The duplicate exists only between the vendored file and the source file, so ignoring
// vendor leaves the source function unique.
#[test]
fn ignore_removes_files_from_the_corpus_not_just_the_findings() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("vendor/v.jl"), F);
    write(&dir.path().join("s.jl"), G);
    assert_some(&duplicates(&scan_small(&[dir.path()])));
    let ignoring = Overrides {
        min_size: Some(1),
        ignore: vec!["vendor/".to_owned()],
        ..Overrides::default()
    };
    assert_none(&duplicates(&scan_with(&[dir.path()], ignoring)));
}

/// The clone pass's own output over inline sources, ranked as `analyze` ranks it before
/// the report sorts it.
fn ranked(spec: &[(&str, &str, &str)]) -> Vec<Finding> {
    let files = digests::digest(spec);
    let config = Config::default();
    ExactClones.run(&CorpusCx::new(&files, &config, &[]))
}

// Two directories referencing nothing of each other's, so the module graph leaves each its
// own community. The pair duplicated across them spans that boundary; the triple sits in
// one file. Distance decides between them, ahead of cluster size.
#[test]
fn clone_clusters_rank_by_module_distance() {
    let z = chain("r", 11) + &chain("s", 11) + &chain("t", 11);
    let dups = ranked(&[
        ("julia", "a/x.jl", &chain("p", 6)),
        ("julia", "b/y.jl", &chain("q", 6)),
        ("julia", "a/z.jl", &z),
    ]);
    assert_eq!(dups.len(), 2, "{dups:?}");
    assert_eq!(units(&dups[0]), ["p", "q"]);
    assert_eq!(dups[1].locations.len(), 3);
}

// The same corpus through `analyze`: the report carries each cluster's spread and lists the
// widest first, so the ranking reaches the reader past the canonical sort.
#[test]
fn the_report_lists_clone_clusters_widest_spread_first() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("a/x.jl"), &chain("p", 6));
    write(&dir.path().join("b/y.jl"), &chain("q", 6));
    write(
        &dir.path().join("a/z.jl"),
        &(chain("r", 11) + &chain("s", 11) + &chain("t", 11)),
    );
    let dups = duplicates(&scan(dir.path()));
    let spread: Vec<_> = dups
        .iter()
        .map(|f| (f.locations.len(), f.distance))
        .collect();
    assert_eq!(spread, [(2, Some(3)), (3, Some(0))]);
}

/// A clone finding's metric, sorted `(file, unit)` sites, value and band.
type CloneKey = (String, Vec<(String, String)>, Option<i64>, Band);

/// A clone finding keyed as the ratchet keys it, with the two fields a re-rank must never
/// touch alongside, sites relative to `root`.
fn clone_keys(found: &[Finding], root: &Path) -> Vec<CloneKey> {
    let mut keys: Vec<_> = found
        .iter()
        .filter(|f| ["duplicate", "near_duplicate"].contains(&f.metric.as_str()) && !f.suppressed)
        .map(|f| {
            let mut sites: Vec<_> = f
                .locations
                .iter()
                .map(|l| {
                    let rel = Path::new(&l.file).strip_prefix(root).unwrap();
                    (rel.to_string_lossy().replace('\\', "/"), l.unit.clone())
                })
                .collect();
            sites.sort();
            (f.metric.clone(), sites, f.value, f.absolute)
        })
        .collect();
    keys.sort();
    keys
}

/// Every source file under `dir` the registry parses, digested, in path order.
fn digest_tree(dir: &Path) -> Vec<deadhead_core::FileDigest> {
    let registry = Registry::new();
    let mut paths = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if registry.for_path(&p).is_some() {
                paths.push(p);
            }
        }
    }
    paths.sort();
    paths
        .iter()
        .map(|p| {
            let lang = support::queries::compiled(registry.for_path(p).unwrap().clone());
            digest_file(lang, ScanRules::default(), p, &fs::read(p).unwrap()).unwrap()
        })
        .collect()
}

/// The unranked pass output's floor against the floor `errors` returns, over `dir`, and the
/// findings `errors` returned.
fn floors(dir: &Path) -> (Vec<CloneKey>, Vec<CloneKey>, Findings) {
    let config = Config::default();
    let files = digest_tree(dir);
    let c = config.clones();
    let mut before = cluster_duplicates(&files, c.min_size);
    before.extend(cluster_near_duplicates(&files, c.near(), None));
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(config),
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![dir.to_owned()])
        }
    };
    let after = errors(&req, &Registry::new(), None).unwrap().findings;
    (
        clone_keys(&before, dir),
        clone_keys(after.items(), dir),
        after,
    )
}

// `:duplicate` sits at the high band inside the floor `errors` returns, and the ratchet keys
// a finding by its metric and sites, so the re-rank must leave both untouched.
#[test]
fn the_clone_re_rank_leaves_the_error_floor_unchanged() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("a/x.jl"), &chain("p", 6));
    write(&dir.path().join("b/y.jl"), &chain("q", 6));
    write(&dir.path().join("b/w.jl"), &chain("u", 7));
    write(
        &dir.path().join("a/z.jl"),
        &(chain("r", 11) + &chain("s", 11)),
    );
    let (before, after, floor) = floors(dir.path());
    // The corpus is built to clone, so two empty floors would prove nothing.
    assert_ne!(
        before,
        [] as [(
            std::string::String,
            std::vec::Vec<(std::string::String, std::string::String)>,
            std::option::Option<i64>,
            deadhead_core::Band
        ); 0]
    );
    assert_eq!(before, after);
    // And the floor's clones are the ranked ones, every distance set.
    let distances: Vec<_> = floor
        .iter()
        .filter(|f| f.metric == "duplicate")
        .map(|f| f.distance)
        .collect();
    assert!(!distances.is_empty() && distances.iter().all(Option::is_some));
}

// The same over deadhead's own source, the corpus the dogfood floor gates on. It scans all of
// deadhead-core, so it runs beside the dogfood gate rather than in every suite run.
#[test]
#[ignore = "scans deadhead-core's source; run with --ignored"]
fn the_clone_re_rank_leaves_deadheads_own_error_floor_unchanged() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-core/src");
    let src = dunce::canonicalize(src).unwrap();
    let (before, after, _) = floors(&src);
    assert_eq!(before, after);
}

// Near-miss clones: the near items of Dendro.jl's `test/clones.jl`.

fn near_duplicates(findings: &Findings) -> Vec<Finding> {
    with_metric(findings, "near_duplicate")
}

#[test]
fn analyze_clusters_near_misses_across_files() {
    let dir = TempDir::new().unwrap();
    let a = write(&dir.path().join("a.jl"), &chain("f", 11));
    let b = write(&dir.path().join("b.jl"), &chain("g", 12));
    let hit = only(near_duplicates(&scan(dir.path())));
    assert_eq!(hit.kind, FindingKind::Flag);
    assert_eq!(units(&hit), ["f", "g"]);
    assert_eq!(files(&hit), [a.as_str(), b.as_str()]);
    // The weakest pairwise similarity as a percent, at or above the cutoff.
    let v = hit.value.unwrap();
    assert!((85..100).contains(&v), "{v}");
}

// The cache changes no result. A rescan of the same units queries none of them and measures
// no LCS, and after an edit to one unit only that unit is queried and only its pairs are
// measured.
#[test]
fn the_pair_cache_queries_only_changed_units_and_changes_no_result() {
    let spec = [
        ("julia", "a.jl", chain("f", 11)),
        ("julia", "b.jl", chain("g", 12)),
        ("julia", "c.jl", chain("h", 13)),
    ];
    let files = chains(&spec);
    let mut pairs = PairCache::new();
    assert_eq!(near(&files, Some(&pairs)), near(&files, None));
    let (measured, queried) = (pairs.evaluations(), pairs.queries());
    assert!(measured > 0);
    assert_eq!(queried, 3);
    pairs.rotate();
    assert_eq!(near(&files, Some(&pairs)), near(&files, None));
    assert_eq!(pairs.evaluations(), measured);
    assert_eq!(pairs.queries(), queried);

    pairs.rotate();
    let mut edited = spec.clone();
    edited[2].2 = chain("h", 14);
    let files = chains(&edited);
    assert_eq!(near(&files, Some(&pairs)), near(&files, None));
    // Only pairs with `h` in them are measured again, and at most both of them.
    let again = pairs.evaluations() - measured;
    assert!((1..=2).contains(&again), "{again}");
    assert_eq!(pairs.queries() - queried, 1);
}

// A unit edited from a near miss of its neighbours to a size band away and back breaks its
// pairs and makes them again; at every step the cached scan equals a cold one. At 17
// statements `h` (128 nodes) has just crossed into the band above `p` (16, 121 nodes), so
// only a query reaching the band below finds that pair.
#[test]
fn the_pair_cache_follows_a_unit_across_size_bands() {
    let mut spec = vec![
        ("julia", "a.jl", chain("f", 11)),
        ("julia", "b.jl", chain("g", 12)),
        ("julia", "c.jl", chain("h", 13)),
        ("julia", "d.jl", chain("k", 24)),
        ("julia", "e.jl", chain("m", 26)),
        ("julia", "f.jl", chain("p", 16)),
    ];
    let mut pairs = PairCache::new();
    let mut bands = Vec::new();
    let mut clusters = Vec::new();
    for n in [13, 17, 18, 20, 25, 40, 12, 13] {
        spec[2].2 = chain("h", n);
        let files = chains(&spec);
        let cold = near(&files, None);
        assert_eq!(near(&files, Some(&pairs)), cold, "h has {n} statements");
        pairs.rotate();
        let units = clone_units(&files, 10, "near_duplicate");
        let h = units.iter().find(|u| u.location.unit == "h").unwrap();
        bands.push(h.size.ilog2());
        clusters.push(cold.iter().map(|f| f.locations.len()).collect::<Vec<_>>());
    }
    bands.dedup();
    assert!(bands.len() >= 3, "{bands:?}");
    // `h` leaves the small cluster for `p`, joins the large one, and returns.
    assert_eq!(clusters[0], [3, 2]);
    assert_eq!(clusters[1], [2, 2, 2]);
    assert_eq!(clusters[4], [3, 2]);
    assert_eq!(clusters[5], [2, 2]);
    assert_eq!(clusters[7], [3, 2]);
}

fn chains(spec: &[(&str, &str, String)]) -> Vec<deadhead_core::FileDigest> {
    let spec: Vec<_> = spec.iter().map(|(l, p, s)| (*l, *p, s.as_str())).collect();
    digests::digest(&spec)
}

fn near(files: &[deadhead_core::FileDigest], pairs: Option<&PairCache>) -> Vec<Finding> {
    let settings = NearSettings {
        min_size: 10,
        threshold: 0.85,
        radius_factor: 0.5,
    };
    cluster_near_duplicates(files, settings, pairs)
}

#[test]
fn exact_clones_are_reported_as_duplicate_not_near_duplicate() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("a.jl"), &chain("f", 5));
    write(&dir.path().join("b.jl"), &chain("g", 5));
    let found = scan(dir.path());
    assert_some(&duplicates(&found));
    assert_none(&near_duplicates(&found));
}

#[test]
fn analyze_does_not_cluster_dissimilar_functions() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("a.jl"), &chain("f", 5));
    write(
        &dir.path().join("b.jl"),
        "function g(x)\n    while x > 0\n        x -= 1\n        x *= 2\n        x += 3\n    end\n    return x\nend\n",
    );
    assert_none(&near_duplicates(&scan(dir.path())));
}

// 58 named nodes (band 5) and 65 (band 6) straddle the power-of-two boundary; the query
// searches each band against the next, so the pair is still proposed.
#[test]
fn analyze_finds_near_misses_across_a_size_band_boundary() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("a.jl"), &chain("f", 7));
    write(&dir.path().join("b.jl"), &chain("g", 8));
    assert_eq!(near_duplicates(&scan(dir.path())).len(), 1);
}

#[test]
fn analyze_detects_near_misses_within_one_file() {
    let dir = TempDir::new().unwrap();
    let file = write(
        &dir.path().join("a.jl"),
        &(chain("f", 11) + &chain("g", 12)),
    );
    let hit = only(near_duplicates(&scan(dir.path())));
    assert_eq!(files(&hit), [file.as_str(), file.as_str()]);
    assert_eq!(units(&hit), ["f", "g"]);
}

#[test]
fn analyze_does_not_cluster_near_misses_across_languages() {
    let dir = TempDir::new().unwrap();
    write(
        &dir.path().join("a.jl"),
        &(chain("f", 11) + &chain("g", 12)),
    );
    write(
        &dir.path().join("a.py"),
        &(pychain("f", 11) + &pychain("g", 12)),
    );
    let found = near_duplicates(&scan(dir.path()));
    assert_eq!(found.len(), 2, "{found:?}");
    for f in &found {
        let exts: std::collections::BTreeSet<_> = f
            .locations
            .iter()
            .map(|l| Path::new(&l.file).extension().unwrap().to_owned())
            .collect();
        assert_eq!(exts.len(), 1);
    }
}

// The `[clones]` table tunes the near pass: a cutoff above the pair's similarity, or a
// radius too small for the candidate query to propose it, each silence the pair. A
// threshold override does the same without a config file.
#[test]
fn config_sets_near_miss_thresholds() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("a.jl"), &chain("f", 11));
    write(&dir.path().join("b.jl"), &chain("g", 12));
    let configured = |toml: &str| {
        write(&dir.path().join(".deadhead.toml"), toml);
        let req = AnalyzeRequest {
            config: ConfigChoice::Discover(ConfigSources {
                explicit: Some(dir.path().join(".deadhead.toml")),
                ..ConfigSources::default()
            }),
            ..AnalyzeRequest {
                scripts: Some(LuaHost::builtin()),
                ..AnalyzeRequest::new(vec![dir.path().to_owned()])
            }
        };
        near_duplicates(&analyze(&req, &Registry::new()).unwrap().findings)
    };
    assert_eq!(configured("").len(), 1);
    assert_none(&configured("[clones]\nthreshold = 0.95\n"));
    assert_none(&configured("[clones]\nradius_factor = 0.01\n"));
    let strict = Overrides {
        threshold: Some(0.95),
        ..Overrides::default()
    };
    assert_none(&near_duplicates(&scan_with(&[dir.path()], strict)));
}

#[test]
fn analyze_respects_deadhead_ignore_near_duplicate() {
    let dir = TempDir::new().unwrap();
    let accepted = |src: String| format!("# deadhead-ignore: near_duplicate\n{src}");
    write(&dir.path().join("a.jl"), &accepted(chain("f", 11)));
    write(&dir.path().join("b.jl"), &accepted(chain("g", 12)));
    let found = scan(dir.path());
    assert!(near_duplicates(&found).iter().any(|f| f.suppressed));
    assert_none(&near_duplicates(&found.active()));

    write(&dir.path().join("b.jl"), &chain("g", 12));
    let found = scan(dir.path());
    let hit = only(near_duplicates(&found.active()));
    let accepted: Vec<bool> = hit.locations.iter().map(|l| l.accepted).collect();
    assert_eq!(accepted, [true, false]);
}

// `High` is what puts an exact or near clone inside the floor `errors` gates on, so a
// package gating its own tests on deadhead depends on this literal.
#[test]
fn clone_findings_are_emitted_at_the_high_band() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("a.jl"), &chain("f", 11));
    write(&dir.path().join("b.jl"), &chain("g", 11));
    write(&dir.path().join("c.jl"), &chain("h", 12));
    let found = scan(dir.path());
    let dup = only(duplicates(&found));
    assert_eq!((dup.absolute, dup.value), (Band::High, Some(2)));
    let near = only(near_duplicates(&found));
    assert_eq!(near.absolute, Band::High);
    let v = near.value.unwrap();
    assert!((85..100).contains(&v), "{v}");
}

// The size ratio and the multiset bound sit before the DP, so a genuine near-miss has to
// survive both to be scored at all.
#[test]
#[allow(clippy::float_cmp)] // the scores are exact ratios of small counts
fn the_near_miss_prefilter_keeps_the_pairs_the_lcs_confirms() {
    let files = digests::digest(&[
        ("julia", "a.jl", &chain("f", 11)),
        ("julia", "b.jl", &chain("g", 12)),
    ]);
    let units = clone_units(&files, DEFAULT_MIN_SIZE, "near_duplicate");
    assert_eq!(units.len(), 2);
    let scored = pair_similarity(&units[0], &units[1], DEFAULT_THRESHOLD);
    assert!(scored >= DEFAULT_THRESHOLD);
    assert_eq!(
        scored,
        clone_similarity(&units[0].sequence, &units[1].sequence)
    );
}

// Go's `statement_list` is a body inside the block body, the same block read one level
// down; anchoring both would report one copied block twice.
#[test]
fn a_body_directly_inside_a_body_does_not_anchor_again() {
    use crate::support::indexer::Indexer;
    use deadhead_core::{ConceptName, FileView, anchor_floor};

    let src = "package p\nfunc f(x int) int {\n\tx = x + 1\n\treturn x\n}\n";
    let (flat, index) = Indexer::new(Registry::new().language("go").unwrap()).index(src);
    let view = FileView::new(&flat, &index, src);
    let kinds: Vec<_> = index[ConceptName::Body]
        .nodes()
        .iter()
        .map(|&n| (flat.kind_name(n), anchor_floor(&view, n, 10)))
        .collect();
    assert_eq!(kinds, [("block", Some(20)), ("statement_list", None)]);

    // A bare block beside other statements is a block of its own.
    let src = "int f(int x) { x = 1; { x = x + 1; x = x * 2; } return x; }";
    let (flat, index) = Indexer::new(Registry::new().language("c").unwrap()).index(src);
    let view = FileView::new(&flat, &index, src);
    let floors: Vec<_> = index[ConceptName::Body]
        .nodes()
        .iter()
        .map(|&n| anchor_floor(&view, n, 10))
        .collect();
    assert_eq!(floors, [Some(20), Some(20)]);
}

/// Two functions that differ in one call, sharing a loop `copies` times each.
fn near_pair_sharing_a_loop(dir: &Path, copies: usize) {
    let body = "    for x in xs\n        if x > limit\n            push!(out, x * 2)\n        else\n            push!(out, x + 1)\n        end\n    end\n";
    let near = |name: &str, log: &str| {
        format!(
            "function {name}(xs, limit)\n    out = []\n{}    {log}\n    return sort(out)\nend\n",
            body.repeat(copies)
        )
    };
    write(&dir.join("a.jl"), &near("near_one", "log(out)"));
    write(&dir.join("b.jl"), &near("near_two", "log(out, limit)"));
}

// The near pair already names both functions, so the identical loop inside them is the same
// redundancy reported a second time: the block yields to the pair.
#[test]
fn an_exact_block_inside_a_near_pair_is_reported_once() {
    let dir = TempDir::new().unwrap();
    near_pair_sharing_a_loop(dir.path(), 1);
    let found = scan(dir.path());
    assert_eq!(near_duplicates(&found).len(), 1, "{found:?}");
    assert!(duplicates(&found).is_empty(), "{found:?}");
}

// A block repeated inside each member says something the pair does not, that it repeats
// within one function, so it still reports.
#[test]
fn a_block_repeated_inside_each_near_member_still_reports() {
    let dir = TempDir::new().unwrap();
    near_pair_sharing_a_loop(dir.path(), 2);
    let found = scan(dir.path());
    assert_eq!(near_duplicates(&found).len(), 1, "{found:?}");
    let blocks = duplicates(&found);
    assert_eq!(blocks.len(), 1, "{found:?}");
    assert_eq!(blocks[0].value, Some(4));
}

/// A scan of `root` diff-scoped to `ranges`, root-relative.
fn scan_scoped(root: &Path, overrides: Overrides, ranges: &[(&str, LineRange)]) -> Findings {
    let repo = support::scoped::StubRepository::new(root, ranges);
    let req = AnalyzeRequest {
        base: Some("HEAD".into()),
        repository: Some(&repo),
        ..request(&[root], overrides)
    };
    analyze(&req, &Registry::new()).unwrap().findings
}

// An edit inside both functions of a near pair that leaves their first lines alone scopes
// the pair out. The block it covered then has nothing to yield to, so it reports; yielding
// first left the edit reporting nothing at all.
#[test]
fn a_block_inside_a_near_pair_reports_when_the_scope_drops_the_pair() {
    let dir = TempDir::new().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    near_pair_sharing_a_loop(&root, 1);
    let found = scan_scoped(
        &root,
        Overrides::default(),
        &[("a.jl", 3..=9), ("b.jl", 3..=9)],
    );
    assert!(near_duplicates(&found).is_empty(), "{found:?}");
    let block = only(duplicates(&found));
    assert!(block.locations.iter().all(|l| l.line == 4), "{block:?}");
    // A scope touching the pair keeps the yield.
    let found = scan_scoped(&root, Overrides::default(), &[("a.jl", 1..=9)]);
    assert_eq!(near_duplicates(&found).len(), 1, "{found:?}");
    assert!(duplicates(&found).is_empty(), "{found:?}");
}

// The same ordering for maximality: a block yields to its enclosing clone only when that
// clone survives the scope, so the outermost clone the edit touches reports.
#[test]
fn maximality_yields_only_to_a_clone_the_scope_keeps() {
    let dir = TempDir::new().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let src = "function f(x)\n    if x > 0\n        y = x + 1\n        z = y * 2\n        return z\n    end\n    return 0\nend\n";
    write(&root.join("a.jl"), src);
    write(&root.join("b.jl"), &src.replace("f(x)", "g(w)"));
    let small = || Overrides {
        min_size: Some(1),
        ..Overrides::default()
    };
    let found = scan_scoped(&root, small(), &[("a.jl", 3..=5), ("b.jl", 3..=5)]);
    let hit = only(duplicates(&found));
    assert!(hit.locations.iter().all(|l| l.line > 1), "{hit:?}");
    let found = scan_scoped(&root, small(), &[("a.jl", 1..=1)]);
    let hit = only(duplicates(&found));
    assert!(hit.locations.iter().all(|l| l.line == 1), "{hit:?}");
}

// A function whose body is itself a function, a curried arrow, is one expression: the inner
// arrow is a unit of its own, so the outer one never anchors, as a plain one-expression
// arrow does not.
#[test]
fn unit_floor_reads_a_body_that_is_a_function() {
    let files = digests::digest(&[(
        "typescript",
        "a.ts",
        "export const add = (a: number) => (b: number) => a + b;\n\
         export const id = (a: number) => a;\n",
    )]);
    let view = files[0].view();
    let floor = |name: &str| {
        let unit = view
            .units()
            .iter()
            .find(|u| view.unit_name(u) == name)
            .unwrap();
        unit_floor(&view, unit.node(), 10)
    };
    assert_eq!([floor("add"), floor("id")], [None, None]);
}

const DESCRIBE_RS: &str = "fn describe(x: u32) -> u32 {\n    if x > 10 {\n        emit(MSG, x);\n        return x - 10;\n    }\n    emit(\"fine\", x);\n    x\n}\n";

// A literal's value drops out of a clone, escapes included: the copies differ only in how
// many lines their message spans.
#[test]
fn a_string_literal_hashes_alike_whatever_its_escapes() {
    let one_line = DESCRIBE_RS.replace("MSG", "\"over the limit\"");
    let three_lines = DESCRIBE_RS.replace("MSG", "\"over\\nthe\\nlimit\"");
    let hit = only(duplicates_between(&[
        ("a.rs", one_line.as_str()),
        ("b.rs", three_lines.as_str()),
    ]));
    assert_eq!(sorted(&hit, |l| &l.file).len(), 2, "{hit:?}");
}

// A literal is one node however much text it holds, so a call passing a long message is
// as small as one passing a short one, and stays under the floor.
#[test]
fn a_long_string_literal_does_not_grow_a_clone_past_the_floor() {
    let call = |msg: &str| format!("fn check_all() {{\n    check({msg});\n}}\n");
    assert_fillings_apart(
        "rs",
        call,
        "\"a\\nb\\nc\\nd\\ne\\nf\\ng\\nh\\ni\\nj\\nk\"",
        "\"l\\nm\\nn\\no\\np\\nq\\nr\\ns\\nt\\nu\\nv\"",
    );
}

/// `describe` in each grammar that tags a string's text, calling `emit` on `MSG` when `x`
/// passes 10, by file extension.
const DESCRIBES: [(&str, &str); 13] = [
    ("rs", DESCRIBE_RS),
    (
        "py",
        "def describe(x):\n    if x > 10:\n        emit(MSG, x)\n        return x - 10\n    emit(\"fine\", x)\n    return x\n",
    ),
    (
        "js",
        "function describe(x) {\n  if (x > 10) {\n    emit(MSG, x);\n    return x - 10;\n  }\n  emit(\"fine\", x);\n  return x;\n}\n",
    ),
    (
        "ts",
        "function describe(x: number): number {\n  if (x > 10) {\n    emit(MSG, x);\n    return x - 10;\n  }\n  emit(\"fine\", x);\n  return x;\n}\n",
    ),
    (
        "jsx",
        "function Describe({ x }) {\n  if (x > 10) {\n    emit(x);\n    return <p title=MSG>{x - 10}</p>;\n  }\n  emit(x);\n  return <p title=\"fine\">{x}</p>;\n}\n",
    ),
    (
        "rb",
        "def describe(x)\n  if x > 10\n    emit(MSG, x)\n    return x - 10\n  end\n  emit(\"fine\", x)\n  x\nend\n",
    ),
    (
        "php",
        "<?php\nfunction describe($x) {\n    if ($x > 10) {\n        emit(MSG, $x);\n        return $x - 10;\n    }\n    emit(\"fine\", $x);\n    return $x;\n}\n",
    ),
    (
        "jl",
        "function describe(x)\n    if x > 10\n        emit(MSG, x)\n        return x - 10\n    end\n    emit(\"fine\", x)\n    return x\nend\n",
    ),
    (
        "sh",
        "describe() {\n  if [ \"$1\" -gt 10 ]; then\n    emit MSG \"$1\"\n    return 1\n  fi\n  emit \"fine\" \"$1\"\n  return 0\n}\n",
    ),
    (
        "c",
        "int describe(int x) {\n    if (x > 10) {\n        emit(MSG, x);\n        return x - 10;\n    }\n    emit(\"fine\", x);\n    return x;\n}\n",
    ),
    (
        "cpp",
        "int describe(int x) {\n    if (x > 10) {\n        emit(MSG, x);\n        return x - 10;\n    }\n    emit(\"fine\", x);\n    return x;\n}\n",
    ),
    (
        "java",
        "class Q {\n    int describe(int x) {\n        if (x > 10) {\n            emit(MSG, x);\n            return x - 10;\n        }\n        emit(\"fine\", x);\n        return x;\n    }\n}\n",
    ),
    (
        "go",
        "package q\n\nfunc describe(x int) int {\n\tif x > 10 {\n\t\temit(MSG, x)\n\t\treturn x - 10\n\t}\n\temit(\"fine\", x)\n\treturn x\n}\n",
    ),
];

/// Asserts `fill(a)` in `a.{ext}` and `fill(b)` in `b.{ext}` form one duplicate.
#[track_caller]
fn assert_fillings_duplicate(ext: &str, fill: impl Fn(&str) -> String, a: &str, b: &str) {
    let (a_path, b_path) = (format!("a.{ext}"), format!("b.{ext}"));
    let hit = only(duplicates_between(&[
        (&a_path, fill(a).as_str()),
        (&b_path, fill(b).as_str()),
    ]));
    assert_eq!(sorted(&hit, |l| &l.file).len(), 2, "{hit:?}");
}

/// [`assert_fillings_duplicate`] over the `describe` of `DESCRIBES` for `ext`, with `MSG` as
/// `a` in one copy and `b` in the other.
#[track_caller]
fn assert_messages_duplicate(ext: &str, a: &str, b: &str) {
    let describe = DESCRIBES.iter().find(|(e, _)| *e == ext).unwrap().1;
    assert_fillings_duplicate(ext, |m| describe.replace("MSG", m), a, b);
}

// Every grammar's literal text drops out, escapes and the pieces between them included: an
// empty message and one of escaped lines leave the copies alike.
#[test]
fn every_grammar_hashes_a_string_by_its_kind_alone() {
    let lines = "\"over\\nthe\\nlimit\"";
    assert_messages_duplicate("py", "\"\"", lines);
    assert_messages_duplicate("js", "\"\"", lines);
    assert_messages_duplicate("js", "\"\"", "'over\\nthe\\nlimit'");
    assert_messages_duplicate("ts", "\"\"", lines);
    assert_messages_duplicate("jsx", "\"\"", "\"over &amp; out\"");
    assert_messages_duplicate("rb", "\"\"", lines);
    assert_messages_duplicate("php", "\"\"", lines);
    assert_messages_duplicate("jl", "\"\"", lines);
    assert_messages_duplicate("sh", "\"\"", lines);
    assert_messages_duplicate("c", "\"\"", lines);
    assert_messages_duplicate("cpp", "\"\"", lines);
    assert_messages_duplicate("cpp", "R\"(over the limit)\"", "R\"x(over the limit)x\"");
    assert_messages_duplicate("java", "\"\"", lines);
    assert_messages_duplicate(
        "java",
        "\"\"",
        "\"\"\"\n            over\n            the limit\"\"\"",
    );
    assert_messages_duplicate("go", "\"\"", lines);
    assert_messages_duplicate("go", "``", "`over the limit`");
    // Bash reads a heredoc's text as a node only after an expansion.
    let heredoc = |between: &str| {
        format!(
            "describe() {{\n  if [ \"$1\" -gt 10 ]; then\n    cat <<EOF\nover ${{1}}{between}${{2}}\nEOF\n    return 1\n  fi\n  emit \"fine\" \"$1\"\n  return 0\n}}\n"
        )
    };
    assert_fillings_duplicate("sh", heredoc, "", " to ");
}

/// Asserts the `describe` of `DESCRIBES` for `ext` splits into two copies when its message
/// interpolates `x` in one and a longer expression in the other, `open` and `close` around
/// each.
#[track_caller]
fn assert_interpolations_apart(ext: &str, (open, close): (&str, &str), (a, b): (&str, &str)) {
    let describe = DESCRIBES.iter().find(|(e, _)| *e == ext).unwrap().1;
    let message = |inner: &str| describe.replace("MSG", &format!("{open}{inner}{close}"));
    assert_fillings_apart(ext, message, a, b);
}

// An interpolation is code inside the literal, so copies interpolating different
// expressions stay apart.
#[test]
fn an_interpolation_keeps_its_code_in_a_clone() {
    let calls = ("x", "limit(x, 10) * scale(x)");
    assert_interpolations_apart("py", ("f\"over {", "}\""), calls);
    assert_interpolations_apart("js", ("`over ${", "}`"), calls);
    assert_interpolations_apart("ts", ("`over ${", "}`"), calls);
    assert_interpolations_apart("rb", ("\"over #{", "}\""), calls);
    assert_interpolations_apart("jl", ("\"over $(", ")\""), calls);
    assert_interpolations_apart("php", ("\"over {", "}\""), ("$x", "$limits->over($x, 10)"));
    assert_interpolations_apart("sh", ("\"over $(", ")\""), ("x", "limit \"$1\" 10 | scale"));
}

/// `rows` literal `(name, count)` cases, numbered from `from`, as `open name, count close`
/// items joined by commas.
fn case_rows(rows: usize, from: usize, (open, close): (&str, &str)) -> String {
    (from..from + rows)
        .map(|i| format!("{open}\"case{i}\", {i}{close}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A Rust test whose body is one call over a table of `rows` literal cases.
fn rust_case_table(name: &str, rows: usize, from: usize) -> String {
    let cases = case_rows(rows, from, ("(", ")"));
    format!("fn {name}() {{\n    check(flag, &[{cases}]);\n}}\n")
}

// A test whose whole body is one call over a table of literal cases is a lone statement:
// two tables of the same length share a shape and no logic.
#[test]
fn a_function_of_one_plain_statement_never_anchors() {
    assert_no_duplicate(
        "rs",
        &rust_case_table("a", 8, 0),
        &rust_case_table("b", 8, 100),
    );
    let go = |name: &str, from| {
        let cases = case_rows(8, from, ("{", "}"));
        format!("package p\n\nfunc {name}(t *T) {{\n\tcheck(t, []c{{{cases}}})\n}}\n")
    };
    assert_no_duplicate("go", &go("A", 0), &go("B", 100));
    let py = |name: &str, from| {
        let cases = case_rows(8, from, ("(", ")"));
        format!("def {name}():\n    check(flag, [{cases}])\n")
    };
    assert_no_duplicate("py", &py("a", 0), &py("b", 100));
}

// Near-miss comparison holds a function to the same floor, so tables one row apart are no
// near pair either.
#[test]
fn a_function_of_one_plain_statement_is_no_near_duplicate_candidate() {
    let files = digests::digest(&[
        ("rust", "a.rs", &rust_case_table("a", 8, 0)),
        ("rust", "b.rs", &rust_case_table("b", 9, 100)),
    ]);
    assert!(clone_units(&files, DEFAULT_MIN_SIZE, "near_duplicate").is_empty());
}

// The same cases split over two calls are two statements: the function is code, not a
// lone call, and its copy still duplicates.
#[test]
fn a_control_free_function_of_two_statements_still_anchors() {
    let two_calls = |name: &str| {
        let (first, second) = (case_rows(4, 0, ("(", ")")), case_rows(4, 4, ("(", ")")));
        format!("fn {name}() {{\n    check(flag, &[{first}]);\n    check(flag, &[{second}]);\n}}\n")
    };
    assert_copies_duplicate("rs", two_calls);
}

// A block holding one plain statement is that statement, so the call alone inside two
// different functions' branches does not anchor.
#[test]
fn a_block_of_one_plain_statement_never_anchors() {
    let cases = case_rows(8, 0, ("(", ")"));
    let a =
        format!("fn a(x: u32) {{\n    if x > 1 {{\n        check(flag, &[{cases}]);\n    }}\n}}\n");
    let b = format!(
        "fn b(y: u32, z: u32) -> u32 {{\n    let w = y * z;\n    while w > z {{\n        check(flag, &[{cases}]);\n    }}\n    w\n}}\n"
    );
    assert_no_duplicate("rs", &a, &b);
}

// A comment is no code, so a copy that gained one is still a copy.
#[test]
fn a_comment_leaves_a_clone_alone() {
    let commented = DESCRIBE_RS
        .replace("MSG", "\"over\"")
        .replace("    x\n}", "    // the input, unchanged\n    x\n}");
    let hit = only(duplicates_between(&[
        ("a.rs", DESCRIBE_RS.replace("MSG", "\"over\"").as_str()),
        ("b.rs", commented.as_str()),
    ]));
    assert_eq!(sorted(&hit, |l| &l.file).len(), 2, "{hit:?}");
}

// Comments add nothing to a clone's size, so a short function does not clear the floor on
// the notes around its code.
#[test]
fn comments_do_not_grow_a_clone_past_the_floor() {
    let noted = |name: &str| {
        let notes = "    // one\n    // two\n    // three\n    // four\n    // five\n".repeat(3);
        format!("fn {name}(x: u32) -> u32 {{\n{notes}    let y = x + 1;\n{notes}    y\n}}\n")
    };
    assert_no_duplicate("rs", &noted("a"), &noted("b"));
}

/// A Rust method named `name` mapping three variants to the literals `words`.
fn rust_lookup(name: &str, words: [&str; 3]) -> String {
    let [a, b, c] = words;
    format!(
        "impl K {{\n    fn {name}(self) -> &'static str {{\n        match self {{\n            Self::A => \"{a}\",\n            Self::B => \"{b}\",\n            Self::C => \"{c}\",\n        }}\n    }}\n}}\n"
    )
}

// A function that is one branch mapping each case to a literal is a lookup table: two
// tables with as many rows share their shape and none of their logic.
#[test]
fn a_lookup_table_never_anchors() {
    assert_no_duplicate(
        "rs",
        &rust_lookup("name", ["alpha", "beta", "gamma"]),
        &rust_lookup("label", ["one", "two", "three"]),
    );
    let py = |name: &str, words: [&str; 3]| {
        let [a, b, c] = words;
        format!(
            "def {name}(kind):\n    match kind:\n        case 1:\n            return \"{a}\"\n        case 2:\n            return \"{b}\"\n        case _:\n            return \"{c}\"\n"
        )
    };
    assert_no_duplicate(
        "py",
        &py("name", ["alpha", "beta", "gamma"]),
        &py("label", ["one", "two", "three"]),
    );
    let js = |name: &str, words: [&str; 3]| {
        let [a, b, c] = words;
        format!(
            "function {name}(kind) {{\n  switch (kind) {{\n    case 1: return \"{a}\";\n    case 2: return \"{b}\";\n    default: return \"{c}\";\n  }}\n}}\n"
        )
    };
    assert_no_duplicate(
        "js",
        &js("name", ["alpha", "beta", "gamma"]),
        &js("label", ["one", "two", "three"]),
    );
}

// A branch whose arms call into other code or assign does work in each arm: it maps no case
// to a value, so its copy still duplicates.
#[test]
fn a_branch_whose_arms_do_work_still_anchors() {
    let dispatch = |name: &str| {
        format!(
            "fn {name}(k: K, x: u32) -> u32 {{\n    match k {{\n        K::A => scale(x, 2),\n        K::B => shift(x, 3),\n        K::C => clamp(x, 4),\n    }}\n}}\n"
        )
    };
    assert_copies_duplicate("rs", dispatch);
    let setup = |name: &str| {
        format!(
            "void {name}(struct st *s, int op, int x, int y) {{\n    switch (op) {{\n    case 1: s->mode = x; s->len = y; break;\n    case 2: s->mode = y; s->len = x; break;\n    case 3: s->mode = x; s->len = x; break;\n    default: s->mode = 0; s->len = 0; break;\n    }}\n}}\n"
        )
    };
    assert_copies_duplicate("c", setup);
    let pick = |name: &str| {
        format!(
            "{name}() {{\n  case \"$1\" in\n    one) mode=x; len=y ;;\n    two) mode=y; len=x ;;\n    *) mode=z; len=z ;;\n  esac\n}}\n"
        )
    };
    assert_copies_duplicate("sh", pick);
}
