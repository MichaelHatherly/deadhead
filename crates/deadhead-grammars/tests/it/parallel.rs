//! The corpus passes give byte-identical output at any thread count, over a corpus built so
//! each of them reports something.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use deadhead_core::{AnalyzeRequest, Config, ConfigChoice, Findings, analyze};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use tempfile::TempDir;

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A module over files that each pass reads: a unit envious of another file, and a file
/// whose units each lean toward a different one, and a
/// file of unrelated functions. The scattered file uses each home file as well as the file
/// its unit envies, so the envied file is no provider.
fn placement_corpus(dir: &Path) {
    let mut includes = String::new();
    for i in 0..8 {
        let _ = write!(
            includes,
            "include(\"home{i}.jl\")\ninclude(\"away{i}.jl\")\n"
        );
        write(
            &dir.join(format!("home{i}.jl")),
            &format!(
                "h{i}a() = h{i}b()\nh{i}b() = h{i}a()\nstray{i}() = w{i}a() + w{i}b() + w{i}c()\n"
            ),
        );
        write(
            &dir.join(format!("away{i}.jl")),
            &format!("w{i}a() = w{i}b()\nw{i}b() = w{i}c()\nw{i}c() = w{i}a()\n"),
        );
    }
    let mut scatter = String::new();
    for i in 0..8 {
        let _ = writeln!(scatter, "s{i}() = w{i}a() + w{i}b() + h{i}a()");
    }
    write(&dir.join("scatter.jl"), &scatter);
    write(
        &dir.join("bag.jl"),
        "p1() = 1\np2() = 2\np3() = 3\np4() = 4\np5() = 5\n",
    );
    includes.push_str("include(\"bag.jl\")\n");
    includes.push_str("include(\"scatter.jl\")\n");
    write(&dir.join("mod.jl"), &includes);
}

/// The metrics the corpus is built to report.
const REPORTED: &[&str] = &["misplaced", "scattered", "low_cohesion"];

#[test]
fn the_placement_passes_are_deterministic_across_thread_counts() {
    let dir = TempDir::new().unwrap();
    placement_corpus(dir.path());
    // The corpus's files are smaller than `low_cohesion`'s default floor.
    let config = Config::from_toml(
        "[low_cohesion]\nmin_units = 0\nmin_lines = 0\n",
        Path::new("c.toml"),
    )
    .unwrap()
    .config;
    let runs: Vec<Findings> = [1, 4]
        .into_iter()
        .map(|threads| {
            let req = AnalyzeRequest {
                config: ConfigChoice::Given(config.clone()),
                threads: Some(threads),
                ..AnalyzeRequest {
                    scripts: Some(LuaHost::builtin()),
                    ..AnalyzeRequest::new(vec![dir.path().to_owned()])
                }
            };
            let findings = analyze(&req, &Registry::new()).unwrap().findings;
            for metric in REPORTED {
                assert!(
                    findings.iter().any(|f| f.metric == *metric),
                    "no {metric}: a match on nothing proves nothing"
                );
            }
            findings
        })
        .collect();
    assert!(runs.iter().all(|r| *r == runs[0]));
}

/// Six provider files, each read by two consumers sharing no definition, so every provider
/// splits into two audiences.
fn audience_corpus(dir: &Path) {
    let mut includes = String::new();
    for i in 1..=6 {
        write(
            &dir.join(format!("p{i}.jl")),
            &format!("pa{i}() = 1\npb{i}() = 2\npc{i}() = 3\npd{i}() = 4\n"),
        );
        write(
            &dir.join(format!("x{i}.jl")),
            &format!("x{i}() = pa{i}() + pb{i}()\n"),
        );
        write(
            &dir.join(format!("y{i}.jl")),
            &format!("y{i}() = pc{i}() + pd{i}()\n"),
        );
        for f in ["p", "x", "y"] {
            let _ = writeln!(includes, "include(\"{f}{i}.jl\")");
        }
    }
    write(&dir.join("mod.jl"), &includes);
}

#[test]
fn split_audience_is_deterministic_across_thread_counts() {
    let dir = TempDir::new().unwrap();
    audience_corpus(dir.path());
    // Every provider reads 2, a tie no rank reports, so they fire on a band set to reach it.
    let config = Config::from_toml("[bands]\nsplit_audience = [2, 3]\n", Path::new("c.toml"))
        .unwrap()
        .config;
    let runs: Vec<Vec<_>> = [1, 4]
        .into_iter()
        .map(|threads| {
            let req = AnalyzeRequest {
                config: ConfigChoice::Given(config.clone()),
                threads: Some(threads),
                ..AnalyzeRequest {
                    scripts: Some(LuaHost::builtin()),
                    ..AnalyzeRequest::new(vec![dir.path().to_owned()])
                }
            };
            let findings = analyze(&req, &Registry::new()).unwrap().findings;
            findings
                .iter()
                .filter(|f| f.metric == "split_audience")
                .cloned()
                .collect()
        })
        .collect();
    assert_eq!(runs[0], runs[1]);
    // A match on an empty result would prove nothing: the corpus is built to split.
    assert_eq!(runs[0].len(), 6);
}

/// Two layered directories: api names core 20 times, core names api once.
fn layered_corpus(dir: &Path) {
    write(
        &dir.join("core/c.jl"),
        "core_a(x) = x\nbackc(x) = apihelp(x)\n",
    );
    write(
        &dir.join("api/a.jl"),
        &format!(
            "apihelp(y) = y\nusea(x) = {}\n",
            vec!["core_a(x)"; 20].join(" + ")
        ),
    );
    write(
        &dir.join("layered.jl"),
        "include(\"core/c.jl\")\ninclude(\"api/a.jl\")\n",
    );
}

/// The findings of `metric` over `dir` at each thread count.
fn runs_of(dir: &Path, metric: &str) -> Vec<Vec<deadhead_core::Finding>> {
    runs_under(dir, metric, || ConfigChoice::Given(Config::default()))
}

/// The findings of `metric` over `dir` at each thread count, under `dir/.deadhead.toml`.
fn configured_runs_of(dir: &Path, metric: &str) -> Vec<Vec<deadhead_core::Finding>> {
    let config = || {
        ConfigChoice::Discover(deadhead_core::ConfigSources {
            explicit: Some(dir.join(".deadhead.toml")),
            ..deadhead_core::ConfigSources::default()
        })
    };
    runs_under(dir, metric, config)
}

fn runs_under(
    dir: &Path,
    metric: &str,
    config: impl Fn() -> ConfigChoice,
) -> Vec<Vec<deadhead_core::Finding>> {
    [1, 4]
        .into_iter()
        .map(|threads| {
            let req = AnalyzeRequest {
                config: config(),
                threads: Some(threads),
                ..AnalyzeRequest {
                    scripts: Some(LuaHost::builtin()),
                    ..AnalyzeRequest::new(vec![dir.to_owned()])
                }
            };
            let findings = analyze(&req, &Registry::new()).unwrap().findings;
            findings
                .iter()
                .filter(|f| f.metric == metric)
                .cloned()
                .collect()
        })
        .collect()
}

#[test]
fn back_edge_is_deterministic_across_thread_counts() {
    let dir = TempDir::new().unwrap();
    layered_corpus(dir.path());
    let runs = runs_of(dir.path(), "back_edge");
    assert!(runs.iter().all(|r| *r == runs[0]));
    // The corpus is built to report a back edge, so a match on nothing is no proof.
    assert_eq!(runs[0].len(), 1);
}

/// A fourteen-file ring whose reference counts vary, so the weighted arrangement has a
/// real choice of cut, plus a disjoint pair.
fn cycle_corpus(dir: &Path) {
    for i in 1..=14 {
        let next = if i == 14 { 1 } else { i + 1 };
        let refs: Vec<String> = (1..=(1 + i % 3))
            .map(|k| format!("g{next}(x + {k})"))
            .collect();
        write(
            &dir.join(format!("r{i}.jl")),
            &format!(
                "include(\"r{next}.jl\")\nf{i}(x) = {}\ng{i}(y) = y\n",
                refs.join(" + ")
            ),
        );
    }
    write(
        &dir.join("p1.jl"),
        "include(\"p2.jl\")\nfp1(x) = gp2(x)\ngp1(y) = y\n",
    );
    write(
        &dir.join("p2.jl"),
        "include(\"p1.jl\")\nfp2(x) = gp1(x)\ngp2(y) = y\n",
    );
}

#[test]
fn dependency_cycle_is_deterministic_across_thread_counts() {
    let dir = TempDir::new().unwrap();
    cycle_corpus(dir.path());
    fs::write(
        dir.path().join(".deadhead.toml"),
        "[bands]\ndependency_cycle = [2, 4]\n",
    )
    .unwrap();
    let runs = configured_runs_of(dir.path(), "dependency_cycle");
    assert!(runs.iter().all(|r| *r == runs[0]));
    // Two components are planted, so a match on nothing is no proof.
    assert_eq!(runs[0].len(), 2);
}

/// Two interleaved chains: `a{i}` reaches three files back and `b{i}` six back, so every
/// middle file both depends on and is depended on by six others.
fn hub_corpus(dir: &Path) {
    let mut includes = String::new();
    for i in 1..=24_usize {
        let back = |offsets: std::ops::RangeInclusive<usize>, prefix: &str| {
            let calls: Vec<String> = offsets
                .filter(|&k| i > k)
                .map(|k| format!("{prefix}{}(x)", i - k))
                .collect();
            if calls.is_empty() {
                "x".to_owned()
            } else {
                calls.join(" + ")
            }
        };
        write(
            &dir.join(format!("f{i}.jl")),
            &format!(
                "a{i}(x) = {}\nb{i}(x) = {}\n",
                back(1..=3, "a"),
                back(4..=6, "b")
            ),
        );
        let _ = writeln!(includes, "include(\"f{i}.jl\")");
    }
    write(&dir.join("mod.jl"), &includes);
    write(&dir.join(".deadhead.toml"), "[bands]\nhub = [2, 3]\n");
}

#[test]
fn hub_is_deterministic_across_thread_counts() {
    let dir = TempDir::new().unwrap();
    hub_corpus(dir.path());
    let runs = configured_runs_of(dir.path(), "hub");
    assert!(runs.iter().all(|r| *r == runs[0]));
    // The corpus is built to produce hubs, so a match on nothing is no proof.
    assert_ne!(runs[0], [] as [deadhead_core::Finding; 0]);
}

/// Two packages of four files each, every file coupled to a different one of four other
/// directories, so both packages belong wholly elsewhere.
fn incoherent_corpus(dir: &Path) {
    let homes = ["a", "b", "c", "d"];
    let mut includes = String::new();
    for h in homes {
        write(
            &dir.join(h).join(format!("{h}.jl")),
            &format!("{h}y() = {h}z()\n{h}z() = {h}y()\n"),
        );
        let _ = writeln!(includes, "include(\"{h}/{h}.jl\")");
    }
    for pkg in ["pkg", "lib"] {
        for (i, h) in homes.iter().enumerate() {
            let i = i + 1;
            write(
                &dir.join(pkg).join(format!("f{i}.jl")),
                &format!("{pkg}{i}() = {h}y() + {h}z()\n"),
            );
            let _ = writeln!(includes, "include(\"{pkg}/f{i}.jl\")");
        }
    }
    write(&dir.join("mod.jl"), &includes);
    write(
        &dir.join(".deadhead.toml"),
        "[rules]\nincoherent_package = true\n",
    );
}

#[test]
fn incoherent_package_is_deterministic_across_thread_counts() {
    let dir = TempDir::new().unwrap();
    incoherent_corpus(dir.path());
    let runs = configured_runs_of(dir.path(), "incoherent_package");
    assert!(runs.iter().all(|r| *r == runs[0]));
    // Two packages are planted, so a match on nothing is no proof.
    assert_eq!(runs[0].len(), 2);
}

/// Twenty-four renamed chains of five lengths, so each length is one clone cluster in one
/// directory, plus one longer chain copied across two directories that reference each
/// other, so the ranking has a distance to decide rather than a constant to sort by.
fn clone_corpus(dir: &Path) {
    let chain = |name: &str, n: usize| {
        let mut s = format!("function {name}({name}0)\n");
        for i in 1..=n {
            let _ = writeln!(s, "    {name}{i} = {name}{} + {i}", i - 1);
        }
        let _ = write!(s, "    return {name}{n}\nend\n");
        s
    };
    for i in 1..=24 {
        write(
            &dir.join(format!("f{i}.jl")),
            &chain(&format!("f{i}"), 6 + i % 5),
        );
    }
    write(
        &dir.join("core/c.jl"),
        &format!(
            "core_a(x) = x\nbackc(x) = apihelp(x)\n{}",
            chain("dupc", 16)
        ),
    );
    write(
        &dir.join("api/a.jl"),
        &format!("apihelp(y) = y\nusea(x) = core_a(x)\n{}", chain("dupa", 16)),
    );
    write(
        &dir.join("layered.jl"),
        "include(\"core/c.jl\")\ninclude(\"api/a.jl\")\n",
    );
}

#[test]
fn duplicate_is_deterministic_across_thread_counts() {
    let dir = TempDir::new().unwrap();
    clone_corpus(dir.path());
    let runs = runs_of(dir.path(), "duplicate");
    assert!(runs.iter().all(|r| *r == runs[0]));
    // Five flat clusters and the cross-directory pair, so a match on nothing is no proof.
    assert_eq!(runs[0].len(), 6);
    let spans = |f: &deadhead_core::Finding| {
        f.locations
            .iter()
            .any(|l| Path::new(&l.file).parent() != Path::new(&f.locations[0].file).parent())
    };
    assert!(runs[0].iter().any(spans));
}

// The chains' five lengths sit one statement apart, so neighbouring lengths are near-misses:
// the candidate query and the parallel LCS confirmation both have pairs to decide.
#[test]
fn near_duplicate_is_deterministic_across_thread_counts() {
    let dir = TempDir::new().unwrap();
    clone_corpus(dir.path());
    let runs = runs_of(dir.path(), "near_duplicate");
    assert!(runs.iter().all(|r| *r == runs[0]));
    assert_ne!(runs[0], [] as [deadhead_core::Finding; 0]);
}

/// Forty vocabulary families, each written twice in different shapes in two directories,
/// so every family is a reimplementation pair and the parallel candidate sweep has eighty
/// units to split. Each family's words are its own, so no two families pair.
fn vocabulary_corpus(dir: &Path) {
    let word = |k: usize| {
        let letters = |d: usize| char::from(b'a' + u8::try_from(d).unwrap());
        format!("w{}{}", letters(k / 26), letters(k % 26))
    };
    for k in 0..40 {
        let p = word(k);
        write(
            &dir.join(format!("a/{p}.jl")),
            &format!(
                "function {p}_once(src)\n    {p}_state = {p}_load(src)\n    \
                 {p}_mark = {p}_check({p}_state)\n    {p}_emit({p}_state, {p}_mark)\n    \
                 return {p}_mark\nend\n"
            ),
        );
        write(
            &dir.join(format!("b/{p}.jl")),
            &format!(
                "function {p}_many(srcs)\n    for src in srcs\n        \
                 {p}_state = {p}_load(src)\n        {p}_mark = {p}_check({p}_state)\n        \
                 if {p}_emit({p}_state, {p}_mark)\n            return {p}_mark\n        end\n    \
                 end\n    return nothing\nend\n"
            ),
        );
    }
    write(
        &dir.join(".deadhead.toml"),
        "[rules]\nreimplementation = true\n",
    );
}

#[test]
fn reimplementation_is_deterministic_across_thread_counts() {
    let dir = TempDir::new().unwrap();
    vocabulary_corpus(dir.path());
    let runs = configured_runs_of(dir.path(), "reimplementation");
    assert!(runs.iter().all(|r| *r == runs[0]));
    assert_eq!(runs[0].len(), 40);
}

// Every file holds its own cache model and the chains are scored in parallel per file, so
// the cache builds and the scoring both fan out; the longest chains rank above the cut.
#[test]
fn unnatural_is_deterministic_across_thread_counts() {
    let dir = TempDir::new().unwrap();
    clone_corpus(dir.path());
    let runs = runs_of(dir.path(), "unnatural");
    assert!(runs.iter().all(|r| *r == runs[0]));
    assert_ne!(runs[0], [] as [deadhead_core::Finding; 0]);
}
