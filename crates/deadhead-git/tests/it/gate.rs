//! `analyze` scoped by a base revision and the `errors` ratchet, over throwaway git
//! repositories. Every scan reads the repo `.deadhead.toml` and no user-global config, so a
//! developer's own config cannot change a result.

use crate::support;

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use deadhead_core::{
    AnalyzeError, AnalyzeRequest, ConfigChoice, ConfigSources, Findings, Library, Overrides,
    ReferenceCache, RootedPaths, analyze, errors, fkey,
};
use deadhead_git::GitRepository;
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use support::repo::{commit_all, gitrepo};

fn request<'a>(root: &Path, repo: &'a GitRepository) -> AnalyzeRequest<'a> {
    AnalyzeRequest {
        config: ConfigChoice::Discover(ConfigSources::default()),
        repository: Some(repo),
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![root.to_owned()])
        }
    }
}

fn gate(src: &Path, since: Option<&str>) -> Result<Findings, AnalyzeError> {
    let repo = GitRepository::discover(src).unwrap();
    errors(&request(src, &repo), &Registry::new(), since).map(|a| a.findings)
}

/// A module exporting `run`, which calls each of `calls`, around `defs`.
fn modsrc(calls: &[&str], defs: &str) -> String {
    format!(
        "module M\nexport run\nrun() = ({})\n{defs}\nend\n",
        calls.join("; ")
    )
}

/// A function nesting six `if` blocks, so its nesting depth trips the high band.
fn deepfn(name: &str) -> String {
    let mut body = format!("return {name}0");
    for i in (1..=6).rev() {
        body = format!("if {name}0 > {i}\n{body}\nend");
    }
    format!("function {name}({name}0)\n{body}\nend\n")
}

/// A function with `n` empty `catch` blocks, so `n` empty-catch flags.
fn catchfn(name: &str, n: usize) -> String {
    let catches = format!("    try\n        g({name}0)\n    catch\n    end\n").repeat(n);
    format!("function {name}({name}0)\n{catches}    return {name}0\nend\n")
}

/// A function with `n` sequential `if` guards, so a cyclomatic count of `n + 1`.
fn guards(name: &str, n: usize) -> String {
    let body: Vec<_> = (1..=n)
        .map(|i| format!("    if {name}0 > {i}\n        return {i}\n    end\n"))
        .collect();
    format!(
        "function {name}({name}0)\n{}    return 0\nend\n",
        body.concat()
    )
}

// With a base, a scan reports what the working tree changed, and leaves out a function
// the diff did not touch.
#[test]
fn analyze_with_base_scopes_to_changed_functions() {
    let (_dir, root, _src) = gitrepo();
    let file = root.join("m.jl");
    fs::write(&file, "function f(x)\n    x\nend\n").unwrap();
    commit_all(&root, "init");
    fs::write(
        &file,
        "function f(x)\n    x\nend\nfunction g(a, b, c, d, e, f)\n    1\nend\n",
    )
    .unwrap();

    let repo = GitRepository::discover(&root).unwrap();
    let req = AnalyzeRequest {
        base: Some("HEAD".into()),
        ..request(&root, &repo)
    };
    let found = analyze(&req, &Registry::new()).unwrap().findings;
    assert!(
        found
            .iter()
            .any(|f| f.locations[0].unit == "g" && f.metric == "parameter_count")
    );
    assert!(!found.iter().any(|f| f.locations[0].unit == "f"));
}

#[test]
fn the_ratchet_reports_a_new_violation() {
    let (_dir, root, src) = gitrepo();
    let m = src.join("m.jl");
    fs::write(&m, modsrc(&["clean(1)"], "clean(c) = c + 1\n")).unwrap();
    commit_all(&root, "clean base");
    let defs = format!("clean(c) = c + 1\n{}", deepfn("big"));
    fs::write(&m, modsrc(&["clean(1)", "big(0)"], &defs)).unwrap();

    let errs = gate(&src, Some("HEAD")).unwrap();
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert_eq!(errs[0].metric, "nesting_depth");
    assert_eq!(errs[0].locations[0].unit, "big");
}

// The violation predates the base, so a non-empty floor and an empty ratchet together
// prove the base finding matched; a path resolved differently on the two sides would
// leave it unmatched and report it again.
#[test]
fn the_ratchet_ignores_a_touched_but_unworsened_violation() {
    let (_dir, root, src) = gitrepo();
    let m = src.join("m.jl");
    fs::write(&m, modsrc(&["big(0)"], &deepfn("big"))).unwrap();
    commit_all(&root, "already over band");
    let defs = format!("{}helper() = 0\n", deepfn("big"));
    fs::write(&m, modsrc(&["big(0)", "helper()"], &defs)).unwrap();

    assert!(!gate(&src, None).unwrap().is_empty());
    assert!(gate(&src, Some("HEAD")).unwrap().is_empty());
}

#[test]
fn the_ratchet_counts_multiplicity() {
    let (_dir, root, src) = gitrepo();
    let m = src.join("m.jl");
    fs::write(&m, modsrc(&["f(0)"], &catchfn("f", 1))).unwrap();
    commit_all(&root, "one empty catch");
    fs::write(&m, modsrc(&["f(0)"], &catchfn("f", 2))).unwrap();

    let errs = gate(&src, Some("HEAD")).unwrap();
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert_eq!(errs[0].metric, "empty_catch");
}

#[test]
fn the_ratchet_treats_paths_absent_at_base_as_all_new() {
    let (_dir, root, src) = gitrepo();
    fs::remove_dir(&src).unwrap();
    fs::write(root.join("README.md"), "base\n").unwrap();
    commit_all(&root, "no src yet");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("m.jl"), modsrc(&["big(0)"], &deepfn("big"))).unwrap();

    let errs = gate(&src, Some("HEAD")).unwrap();
    assert!(
        errs.iter()
            .any(|f| f.metric == "nesting_depth" && f.locations[0].unit == "big")
    );
}

// A moved file keeps the findings it had: the base's are keyed under the path they moved
// to, and a scan of the new path alone reads the old one at the base. A violation the move
// added is still new.
#[test]
fn the_ratchet_follows_a_moved_file() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("m.jl"), modsrc(&["big(0)"], &deepfn("big"))).unwrap();
    commit_all(&root, "already over band");
    fs::create_dir(src.join("moved")).unwrap();
    let moved = src.join("moved/m.jl");
    fs::rename(src.join("m.jl"), &moved).unwrap();

    assert!(!gate(&src, None).unwrap().is_empty());
    assert!(gate(&src, Some("HEAD")).unwrap().is_empty());
    assert!(gate(&moved, Some("HEAD")).unwrap().is_empty());

    let defs = format!("{}{}", deepfn("big"), deepfn("wide"));
    fs::write(&moved, modsrc(&["big(0)", "wide(0)"], &defs)).unwrap();
    let errs = gate(&moved, Some("HEAD")).unwrap();
    let units: Vec<_> = errs
        .iter()
        .filter(|f| f.metric == "nesting_depth")
        .map(|f| f.locations[0].unit.as_str())
        .collect();
    assert_eq!(units, ["wide"], "{errs:?}");
}

#[test]
fn the_ratchet_errors_on_an_unknown_since_ref() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("m.jl"), modsrc(&["big(0)"], &deepfn("big"))).unwrap();
    commit_all(&root, "base");

    let err = gate(&src, Some("no-such-ref")).unwrap_err();
    assert!(err.to_string().contains("`since` ref not found"), "{err}");
}

// The gate resolves the same config as `analyze`, from the repo `.deadhead.toml` at the
// toplevel above the scanned folder.
#[test]
fn the_gate_honors_a_repo_config() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("m.jl"), modsrc(&["f(1)"], &guards("f", 6))).unwrap();
    assert!(gate(&src, None).unwrap().is_empty());

    fs::write(
        root.join(".deadhead.toml"),
        "[bands]\ncyclomatic = [1, 2]\n",
    )
    .unwrap();
    let flagged = gate(&src, None).unwrap();
    assert!(flagged.iter().any(|f| f.metric == "cyclomatic"));
}

// A pattern rule's queries live in the repo, not in the base checkout the ratchet scans,
// so the base reads the working tree's pattern directories. Read from the checkout instead,
// the base would find no rule and every pre-existing pattern finding would read as new.
#[test]
fn the_ratchet_matches_an_unchanged_pattern_finding_and_flags_a_new_one() {
    let (_dir, root, src) = gitrepo();
    fs::write(
        root.join(".deadhead.toml"),
        "[patterns.empty_catch_binding]\nmessage = \"m\"\nseverity = \"high\"\n",
    )
    .unwrap();
    let pdir = root.join(".deadhead/patterns");
    fs::create_dir_all(&pdir).unwrap();
    fs::write(
        pdir.join("julia.patterns.scm"),
        "(catch_clause) @empty_catch_binding\n(catch_clause (identifier)) @empty_catch_binding.not\n",
    )
    .unwrap();
    let swallow = |name: &str| format!("{name}(x) = try\n    g(x)\ncatch\n    rethrow()\nend\n");
    let m = src.join("m.jl");
    fs::write(&m, modsrc(&["old(1)"], &swallow("old"))).unwrap();
    commit_all(&root, "one swallowed error");
    let defs = format!("{}{}", swallow("old"), swallow("new"));
    fs::write(&m, modsrc(&["old(1)", "new(1)"], &defs)).unwrap();

    let floor = gate(&src, None).unwrap();
    let pattern = |f: &&deadhead_core::Finding| f.metric == "empty_catch_binding";
    assert_eq!(floor.iter().filter(pattern).count(), 2, "{floor:?}");
    let errs = gate(&src, Some("HEAD")).unwrap();
    let new: Vec<_> = errs.iter().filter(pattern).collect();
    // A flag keys by its file and holding unit, and a catch is no unit, so the two keys tie
    // and the excess is reported: one, not both.
    assert_eq!(new.len(), 1, "{errs:?}");
}

// A band the repo config retunes applies to the base as well as the working tree, so the
// retune alone never reads as a regression.
#[test]
fn the_ratchet_scores_both_sides_under_one_config() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("m.jl"), modsrc(&["f(1)"], &guards("f", 6))).unwrap();
    commit_all(&root, "base");
    fs::write(
        root.join(".deadhead.toml"),
        "[bands]\ncyclomatic = [1, 2]\n",
    )
    .unwrap();

    assert!(!gate(&src, None).unwrap().is_empty());
    assert!(gate(&src, Some("HEAD")).unwrap().is_empty());
}

// `:low_cohesion` is about the file, and its locations are one representative per
// component. Base: four components, `f1` representing the one it shares with `g1`.
#[test]
fn the_ratchet_matches_a_file_level_finding_whose_count_fell() {
    let (_dir, root, src) = gitrepo();
    fs::write(
        root.join(".deadhead.toml"),
        "[bands]\nlow_cohesion = [2, 3]\n[low_cohesion]\nmin_units = 0\nmin_lines = 0\n",
    )
    .unwrap();
    fs::write(
        src.join("mod.jl"),
        "include(\"m.jl\")\ninclude(\"other.jl\")\n",
    )
    .unwrap();
    let m = src.join("m.jl");
    let other = src.join("other.jl");
    fs::write(&m, "f1() = g1()\ng1() = 1\nh() = 2\nk() = 3\np() = 4\n").unwrap();
    fs::write(&other, "z() = 0\n").unwrap();
    commit_all(&root, "four components");
    let cohesion = |since: Option<&str>| {
        let found = gate(&src, since).unwrap();
        found.iter().filter(|f| f.metric == "low_cohesion").count()
    };

    // Moving `f1` and `p` out leaves three components and makes `g1` a representative. The
    // count fell, so the gate has nothing new to report.
    fs::write(&m, "g1() = 1\nh() = 2\nk() = 3\n").unwrap();
    fs::write(&other, "z() = f1() + p()\nf1() = g1()\np() = 4\n").unwrap();
    assert_eq!(cohesion(None), 1);
    assert_eq!(cohesion(Some("HEAD")), 0);

    // A fifth component raises the count over the base, which is worsening.
    fs::write(
        &m,
        "f1() = g1()\ng1() = 1\nh() = 2\nk() = 3\np() = 4\nq() = 5\n",
    )
    .unwrap();
    fs::write(&other, "z() = 0\n").unwrap();
    assert_eq!(cohesion(Some("HEAD")), 1);
}

// A back edge's location set is its ratchet key and grows with each reference across the
// edge, so adding one re-reports a finding the base already carried: the coupling worsened.
#[test]
fn the_ratchet_re_reports_a_deepened_back_edge() {
    let (_dir, root, src) = gitrepo();
    fs::create_dir_all(src.join("core")).unwrap();
    fs::create_dir_all(src.join("api")).unwrap();
    let heavy = vec!["core_a(x)"; 40].join(" + ");
    fs::write(
        src.join("api/render.jl"),
        format!("include(\"../core/core.jl\")\nrender(y) = y\nusec(x) = {heavy}\n"),
    )
    .unwrap();
    let core = src.join("core/core.jl");
    fs::write(
        &core,
        "include(\"../api/render.jl\")\ncore_a(x) = x\ncore_c(x) = render(x)\n",
    )
    .unwrap();
    commit_all(&root, "grain");
    let edges = |since: Option<&str>| -> Vec<_> {
        let found = gate(&src, since).unwrap();
        found
            .iter()
            .filter(|f| f.metric == "back_edge")
            .cloned()
            .collect()
    };

    // Committed and unchanged: the violation predates the ref, so the ratchet stays quiet.
    assert_eq!(edges(Some("HEAD")), [] as [deadhead_core::Finding; 0]);

    fs::write(
        &core,
        "include(\"../api/render.jl\")\ncore_a(x) = x\ncore_c(x) = render(x)\ncore_d(x) = render(x) + 1\n",
    )
    .unwrap();
    let reported = edges(Some("HEAD"));
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert_eq!(reported[0].absolute, deadhead_core::Band::High);
    assert_eq!(reported[0].locations.len(), 3);
}

// A ten-file ring is over the high band and one cut breaks it, so its locations carry a
// `cut -> target` label. The ratchet keys on that label verbatim while it makes the file
// path repo-relative, so a label naming an absolute path would differ between the working
// tree and the base checkout and re-report the cycle on every run.
#[test]
fn a_cut_label_survives_the_ratchets_base_revision() {
    let (_dir, root, src) = gitrepo();
    for i in 1..=10 {
        let next = if i == 10 { 1 } else { i + 1 };
        fs::write(
            src.join(format!("r{i}.jl")),
            format!("include(\"r{next}.jl\")\nf{i}(x) = g{next}(x)\ng{i}(y) = y\n"),
        )
        .unwrap();
    }
    commit_all(&root, "a ring of ten");

    let floor = gate(&src, None).unwrap();
    let cycles: Vec<_> = floor
        .iter()
        .filter(|f| f.metric == "dependency_cycle")
        .collect();
    assert_eq!(cycles.len(), 1, "{floor:?}");
    // Relative to the file the import sits in, so it reads as the statement being removed.
    assert!(
        cycles[0]
            .locations
            .iter()
            .all(|l| l.unit.starts_with("cut -> r"))
    );
    // Same code on both sides: a non-empty floor with an empty ratchet proves every key
    // matched across the two roots.
    assert!(gate(&src, Some("HEAD")).unwrap().is_empty());
}

// A hub's representatives move with its consumers, but the ratchet identifies a hub by its
// file and reports it again only when its score rises, so merging two audiences is not new.
#[test]
fn the_ratchet_keeps_a_hubs_identity_when_its_audiences_change() {
    let (_dir, root, src) = gitrepo();
    fs::write(root.join(".deadhead.toml"), "[bands]\nhub = [2, 3]\n").unwrap();
    let mut sources: Vec<(String, String)> = [
        (
            "hub.jl",
            "ha(x) = d1(x)\nhb(x) = d2(x)\nhc(x) = d3(x)\nhd(x) = d1(x) + d2(x)\n",
        ),
        ("dep1.jl", "d1(x) = x\n"),
        ("dep2.jl", "d2(x) = x\n"),
        ("dep3.jl", "d3(x) = x\n"),
        ("x1.jl", "x1a(x) = ha(x) + hb(x)\n"),
        ("x2.jl", "x2a(x) = ha(x) + hb(x)\n"),
        ("y1.jl", "y1a(x) = hc(x) + hd(x)\n"),
        ("y2.jl", "y2a(x) = hc(x) + hd(x)\n"),
    ]
    .iter()
    .map(|&(p, s)| (p.to_owned(), s.to_owned()))
    .collect();
    // Filler carries the corpus past the hub's file floor, which no config retunes.
    for i in 1..=13 {
        sources.push((format!("pad{i}.jl"), format!("pad{i}(x) = x\n")));
    }
    sources.sort();
    let mut includes = String::new();
    for (name, text) in &sources {
        fs::write(src.join(name), text).unwrap();
        let _ = writeln!(includes, "include(\"{name}\")");
    }
    fs::write(src.join("mod.jl"), includes).unwrap();
    commit_all(&root, "a hub with two audiences");
    let hubs = |since: Option<&str>| {
        let found = gate(&src, since).unwrap();
        found.iter().filter(|f| f.metric == "hub").count()
    };

    // In the floor, and matched against the base, so an unchanged corpus is quiet.
    assert_eq!(hubs(None), 1);
    assert_eq!(hubs(Some("HEAD")), 0);

    // x1 now reaches `hc` too, so the two audiences share a consumer and merge: the finding
    // loses its representatives, its score holds, and it is not new.
    fs::write(src.join("x1.jl"), "x1a(x) = ha(x) + hb(x) + hc(x)\n").unwrap();
    assert_eq!(hubs(None), 1);
    assert_eq!(hubs(Some("HEAD")), 0);
}

/// A function whose body is `n` chained assignments; two with different names are clones.
fn chain(name: &str, n: usize) -> String {
    let mut s = format!("function {name}({name}0)\n");
    for i in 1..=n {
        let _ = writeln!(s, "    {name}{i} = {name}{} + {i}", i - 1);
    }
    let _ = write!(s, "    return {name}{n}\nend\n");
    s
}

// Editing one copy breaks the clone and introduces nothing; a third copy grows the pair
// into a triple, a new finding.
#[test]
fn the_ratchet_matches_an_edited_clone_and_flags_a_third_copy() {
    let (_dir, root, src) = gitrepo();
    let m = src.join("m.jl");
    let pair = chain("alpha", 6) + &chain("beta", 6);
    fs::write(&m, modsrc(&["alpha(0)", "beta(0)"], &pair)).unwrap();
    commit_all(&root, "clone pair");

    let edited = chain("alpha", 6) + &chain("beta", 5);
    fs::write(&m, modsrc(&["alpha(0)", "beta(0)"], &edited)).unwrap();
    assert!(gate(&src, Some("HEAD")).unwrap().is_empty());

    let triple = pair + &chain("gamma", 6);
    fs::write(&m, modsrc(&["alpha(0)", "beta(0)", "gamma(0)"], &triple)).unwrap();
    let errs = gate(&src, Some("HEAD")).unwrap();
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert_eq!(errs[0].metric, "duplicate");
}

// Deleting one copy of a triple leaves a pair the triple already reported.
#[test]
fn the_ratchet_matches_a_clone_that_lost_a_copy() {
    let (_dir, root, src) = gitrepo();
    let m = src.join("m.jl");
    let pair = chain("alpha", 6) + &chain("beta", 6);
    let triple = pair.clone() + &chain("gamma", 6);
    fs::write(&m, modsrc(&["alpha(0)", "beta(0)", "gamma(0)"], &triple)).unwrap();
    commit_all(&root, "clone triple");

    fs::write(&m, modsrc(&["alpha(0)", "beta(0)"], &pair)).unwrap();
    assert!(!gate(&src, None).unwrap().is_empty());
    assert!(gate(&src, Some("HEAD")).unwrap().is_empty());
}

// A near-miss pair sits in the floor and is matched against the base while unchanged; a
// third near copy grows the cluster, a new finding.
#[test]
fn the_ratchet_matches_an_unchanged_near_miss_and_flags_a_grown_one() {
    let (_dir, root, src) = gitrepo();
    let m = src.join("m.jl");
    let pair = chain("alpha", 11) + &chain("beta", 12);
    fs::write(&m, modsrc(&["alpha(0)", "beta(0)"], &pair)).unwrap();
    commit_all(&root, "near pair");
    let near = |since: Option<&str>| {
        let found = gate(&src, since).unwrap();
        found
            .iter()
            .filter(|f| f.metric == "near_duplicate")
            .count()
    };
    assert_eq!(near(None), 1);
    assert_eq!(near(Some("HEAD")), 0);

    let grown = pair + &chain("gamma", 13);
    fs::write(&m, modsrc(&["alpha(0)", "beta(0)", "gamma(0)"], &grown)).unwrap();
    assert_eq!(near(Some("HEAD")), 1);
}

// A library site is never a location, so the diff scope resolves every path a library
// finding names, and the ratchet key mentions neither the library's path nor its version
// slug: upgrading a dependency never re-reports an unchanged finding.
#[test]
fn library_findings_survive_diff_scoping_and_keep_a_stable_ratchet_key() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("util.jl"), chain("chunk_by", 6)).unwrap();
    commit_all(&root, "base");
    let deps = tempfile::TempDir::new().unwrap();
    let dep = format!(
        "module Dep\nexport partition\n{}end\n",
        chain("partition", 6)
    );
    let lib = deps.path().join("dep/src");
    let moved = deps.path().join("dep-2.0/src");
    for d in [&lib, &moved] {
        fs::create_dir_all(d).unwrap();
        fs::write(d.join("Dep.jl"), &dep).unwrap();
    }
    let repo = GitRepository::discover(&src).unwrap();
    let scan = |lib: &Path, base: Option<&str>| {
        let request = AnalyzeRequest {
            base: base.map(str::to_owned),
            overrides: Overrides {
                libraries: Some(vec![Library::from_roots(&[lib], Vec::new()).unwrap()]),
                ..Overrides::default()
            },
            reference_cache: ReferenceCache::At(deps.path().join("cache")),
            ..request(&src, &repo)
        };
        analyze(&request, &Registry::new()).unwrap().findings
    };
    let key = |findings: &Findings| {
        let hit: Vec<_> = findings
            .iter()
            .filter(|f| f.metric == "library_duplicate")
            .collect();
        assert_eq!(hit.len(), 1);
        fkey(hit[0], &mut RootedPaths::new(&root))
    };
    scan(&lib, Some("HEAD"));
    assert_eq!(key(&scan(&lib, None)), key(&scan(&moved, None)));
}

/// One vocabulary twin of a family: straight through, or around a loop.
fn twin(name: &str, p: &str, looped: bool) -> String {
    let body = format!(
        "{p}_state = {p}_load(src)\n{p}_mark = {p}_check({p}_state)\n\
         ok = {p}_emit({p}_state, {p}_mark)\n"
    );
    if looped {
        let body = body.replace('\n', "\n        ");
        format!(
            "function {name}(srcs)\n    for src in srcs\n        {body}if ok\n            \
             return {p}_mark\n        end\n    end\n    return nothing\nend\n"
        )
    } else {
        let body = body.replace('\n', "\n    ");
        format!("function {name}(src)\n    {body}return {p}_mark\nend\n")
    }
}

// With the rule on, a reimplementation pair sits in the floor and is matched against the
// base while unchanged; a second pair is a new finding.
#[test]
fn the_ratchet_matches_an_unchanged_reimplementation_and_flags_a_new_one() {
    let (_dir, root, src) = gitrepo();
    let config = "[rules]\nreimplementation = true\n[reimplementation]\nthreshold = 0.3\n";
    fs::write(root.join(".deadhead.toml"), config).unwrap();
    let m = src.join("m.jl");
    let pair = twin("ledger_once", "ledger", false) + &twin("ledger_many", "ledger", true);
    let filler = twin("other_once", "tally", false);
    let calls = ["ledger_once(0)", "ledger_many(0)", "other_once(0)"];
    fs::write(&m, modsrc(&calls, &(pair.clone() + &filler))).unwrap();
    commit_all(&root, "reimplementation pair");
    let count = |since: Option<&str>| {
        let found = gate(&src, since).unwrap();
        found
            .iter()
            .filter(|f| f.metric == "reimplementation")
            .count()
    };
    assert_eq!(count(None), 1);
    assert_eq!(count(Some("HEAD")), 0);

    let grown =
        pair + &filler + &twin("frame_once", "frame", false) + &twin("frame_many", "frame", true);
    let calls = [&calls[..], &["frame_once(0)", "frame_many(0)"]].concat();
    fs::write(&m, modsrc(&calls, &grown)).unwrap();
    assert_eq!(count(None), 2);
    assert_eq!(count(Some("HEAD")), 1);
}

// An unnatural function is keyed by its site, never its value: the model is trained on the
// whole corpus, so any edit moves every score, and an unchanged function must still match.
#[test]
fn the_ratchet_keys_unnatural_by_site_and_flags_a_new_function() {
    let (_dir, root, src) = gitrepo();
    fs::write(root.join(".deadhead.toml"), "[bands]\nunnatural = [1, 2]\n").unwrap();
    let m = src.join("m.jl");
    let corpus: String = (0..30).map(|i| guards(&format!("g{i}"), 4)).collect();
    fs::write(&m, &corpus).unwrap();
    commit_all(&root, "guards");
    let count = |since: Option<&str>| {
        let found = gate(&src, since).unwrap();
        found.iter().filter(|f| f.metric == "unnatural").count()
    };
    assert_eq!(count(None), 30);
    assert_eq!(count(Some("HEAD")), 0);

    fs::write(&m, corpus + &guards("fresh", 6)).unwrap();
    assert_eq!(count(None), 31);
    assert_eq!(count(Some("HEAD")), 1);
}
