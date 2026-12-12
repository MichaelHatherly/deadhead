//! Reimplementation candidates: functions sharing rare vocabulary but no structure. Ports
//! Dendro.jl's `test/reimplementation.jl` and the reimplementation item of
//! `test/clones.jl`.

use crate::support::findings::{assert_none, assert_some, scanned};
use deadhead_testkit::write;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use crate::support::digests;

use deadhead_core::{
    Band, Config, ConfigChoice, ConfigSources, CorpusCx, FileDigest, Finding, FindingKind,
    NearSettings, Vocabulary, cluster_near_duplicates, cluster_reimplementations,
    reimpl_candidates, reimpl_score, reimpl_units, subtokens,
};
use tempfile::TempDir;

const FETCH_ONCE: &str = "\
function fetch_once(url)
    delay = backoff_delay(url)
    jitter = compute_jitter(delay)
    response = http_get(url, delay + jitter)
    check_status(response)
    return response
end
";

const FETCH_RETRYING: &str = "\
function fetch_retrying(url)
    for attempt in 1:3
        delay = backoff_delay(url)
        jitter = compute_jitter(delay)
        response = http_get(url, delay + jitter)
        if check_status(response)
            return response
        end
    end
    return nothing
end
";

/// A third unit keeps a pair's shared terms rare: with two units a shared term is in every
/// unit, its IDF is zero, and a test of a gate passes vacuously.
const BACKGROUND: &str = "\
function sum_lengths(items)
    total = 0
    for item in items
        total += length(item)
    end
    return total
end
";

/// A config at a clone floor of 5 and a reimplementation threshold of `threshold`, with
/// `clones` added to its `[clones]` table.
fn reimpl_config(threshold: f64, clones: &str) -> Config {
    let toml =
        format!("[clones]\nmin_size = 5\n{clones}[reimplementation]\nthreshold = {threshold}\n");
    Config::from_toml(&toml, Path::new("c.toml"))
        .unwrap()
        .config
}

/// The reimplementation findings over `files` under `config`, unranked.
fn reimplementations_under(files: &[FileDigest], config: &Config) -> Vec<Finding> {
    cluster_reimplementations(&CorpusCx::new(files, config, &[]))
}

/// The reimplementation findings over `files` at a clone floor of 5 and `threshold`.
fn reimplementations_at(files: &[FileDigest], threshold: f64) -> Vec<Finding> {
    reimplementations_under(files, &reimpl_config(threshold, ""))
}

/// The reimplementation findings over `spec` at a clone floor of 5 and a threshold of 0.1.
fn reimplementations(spec: &[(&str, &str, &str)]) -> Vec<Finding> {
    reimplementations_at(&digests::digest(spec), 0.1)
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn units_named(f: &Finding) -> BTreeSet<String> {
    f.locations.iter().map(|l| l.unit.clone()).collect()
}

#[test]
fn subtokens_split_identifiers_into_words() {
    let st = |s: &str| subtokens(s);
    assert_eq!(st("parse_header"), ["parse", "header"]);
    assert_eq!(st("validateEmailAddress"), ["validate", "email", "address"]);
    assert_eq!(st("HTTPServer"), ["http", "server"]);
    assert_eq!(st("parseHTTPResponse"), ["parse", "http", "response"]);
    assert_eq!(st("SCREAMING_CASE"), ["screaming", "case"]);
    assert_eq!(st("kebab-case"), ["kebab", "case"]);
    assert_eq!(st("__init__"), ["init"]);
    assert_eq!(st("base64"), ["base64"]);
    assert_eq!(st("x"), [] as [std::string::String; 0]);
    assert_eq!(st("a_1"), [] as [std::string::String; 0]);
    assert_eq!(st(""), [] as [std::string::String; 0]);
}

#[test]
fn reimpl_units_fingerprint_callees_and_identifier_words() {
    let src = "\
function fetch_with_backoff(url)
    delay = backoff_delay(url)
    return http_get(url, delay)
end
";
    let files = digests::digest(&[("julia", "f.jl", src)]);
    let units = reimpl_units(&files, 1);
    assert_eq!(units.len(), 1);
    let u = &units[0];
    assert_eq!(u.name, "fetch_with_backoff");
    assert_eq!(u.callees, BTreeSet::from(["backoff_delay", "http_get"]));
    // Callee full names are namespaced apart from identifier subtokens.
    assert!(u.terms.contains("c:backoff_delay"));
    assert!(u.terms.contains("c:http_get"));
    // Identifier subtokens, including the unit's own name.
    for t in ["fetch", "backoff", "delay", "url"] {
        assert!(u.terms.contains(t), "{t}");
    }
    assert!(!u.terms.contains("http_get"));
}

#[test]
fn reimpl_units_keep_the_size_floor_and_mark_suppression() {
    let src = "function f(x)\n    g(x)\nend\n";
    let files = digests::digest(&[("julia", "f.jl", src)]);
    assert!(reimpl_units(&files, 100).is_empty());
    assert!(!reimpl_units(&files, 1)[0].suppressed);

    let src = format!("# deadhead-ignore: reimplementation\n{src}");
    let files = digests::digest(&[("julia", "f.jl", &src)]);
    assert!(reimpl_units(&files, 1)[0].suppressed);
}

#[test]
fn reimpl_units_attribute_words_to_the_innermost_callable() {
    let src = "\
function outer(x)
    function inner()
        return zebra_token(x)
    end
    return inner
end
";
    let files = digests::digest(&[("julia", "f.jl", src)]);
    let units = reimpl_units(&files, 1);
    let outer = units.iter().find(|u| u.name == "outer").unwrap();
    assert!(!outer.terms.contains("zebra"));
    assert!(
        units
            .iter()
            .any(|u| u.name != "outer" && u.terms.contains("zebra"))
    );
}

#[test]
fn vocabulary_weighs_terms_by_rarity() {
    let units = [
        set(&["shared", "a"]),
        set(&["shared", "b"]),
        set(&["shared", "c"]),
    ];
    let v = Vocabulary::new(units.iter());
    // N = 3: idf(t) = log2(4 / (df + 1)).
    assert!((v.idf("shared").unwrap() - (4.0f64 / 4.0).log2()).abs() < 1e-12);
    assert!((v.idf("a").unwrap() - (4.0f64 / 2.0).log2()).abs() < 1e-12);
    // The cap is max(2, ceil(3 / 50)) = 2: a hapax pairs nothing, and a term in every unit
    // is not rare.
    assert_eq!(v.rare_terms(), [] as [&str; 0]);

    let units = [set(&["dup", "x"]), set(&["dup", "y"]), set(&["z"])];
    assert_eq!(Vocabulary::new(units.iter()).rare_terms(), ["dup"]);
}

#[test]
fn reimpl_candidates_pair_units_sharing_two_rare_terms() {
    let units = [
        set(&["r1", "r2", "x"]),
        set(&["r1", "r2", "y"]),
        set(&["r1", "z"]),
    ];
    let v = Vocabulary::new(units.iter());
    let mask = |rare: &[&str]| -> Vec<bool> {
        (0..v.len()).map(|id| rare.contains(&v.term(id))).collect()
    };
    // Units 0 and 1 share two rare terms; unit 2 shares only one with each.
    assert_eq!(reimpl_candidates(v.units(), &mask(&["r1", "r2"])), [(0, 1)]);
    // A term outside the rare set proposes nothing.
    assert_eq!(
        reimpl_candidates(v.units(), &mask(&["x", "y", "z"])),
        [] as [(usize, usize); 0]
    );

    let units = [set(&["r1", "r2"]), set(&["r1", "r2"]), set(&["r1", "r2"])];
    let v = Vocabulary::new(units.iter());
    let all = vec![true; v.len()];
    assert_eq!(reimpl_candidates(v.units(), &all), [(0, 1), (0, 2), (1, 2)]);
}

#[test]
fn reimpl_score_is_a_weighted_jaccard() {
    // Term ids 0, 1, 2 for x, y, z.
    let idf = [1.0, 2.0, 3.0];
    let (a, b) = ([0, 1], [1, 2]);
    assert!((reimpl_score(&a, &b, &idf) - 2.0 / 6.0).abs() < 1e-12);
    assert!((reimpl_score(&a, &b, &idf) - reimpl_score(&b, &a, &idf)).abs() < f64::EPSILON);
    assert!((reimpl_score(&a, &a, &idf) - 1.0).abs() < 1e-12);
    assert!(reimpl_score(&[], &[], &idf).abs() < f64::EPSILON);
}

#[test]
fn cluster_reimplementations_flags_vocabulary_twins() {
    let files = digests::digest(&[
        ("julia", "a.jl", FETCH_ONCE),
        ("julia", "b.jl", FETCH_RETRYING),
        ("julia", "c.jl", BACKGROUND),
    ]);
    let findings = reimplementations_at(&files, 0.3);
    assert_eq!(findings.len(), 1, "{findings:?}");
    let f = &findings[0];
    assert_eq!(f.metric, "reimplementation");
    assert_eq!(f.kind, FindingKind::Flag);
    assert_eq!(f.absolute, Band::High);
    assert_eq!(f.percentile, None);
    assert_eq!(units_named(f), set(&["fetch_once", "fetch_retrying"]));
    let files: BTreeSet<_> = f.locations.iter().map(|l| l.file.as_str()).collect();
    assert_eq!(files, BTreeSet::from(["a.jl", "b.jl"]));
    assert!((1..=100).contains(&f.value.unwrap()));
    assert!(!f.suppressed);
}

#[test]
fn cluster_reimplementations_keeps_its_gates() {
    // Caller/callee: shares vocabulary because it calls the original.
    let caller = "\
function fetch_wrapper(url)
    delay = backoff_delay(url)
    jitter = compute_jitter(delay)
    response = fetch_once(url, delay, jitter)
    check_status(response)
    return response
end
";
    assert_none(&reimplementations(&[
        ("julia", "w.jl", caller),
        ("julia", "o.jl", FETCH_ONCE),
        ("julia", "c.jl", BACKGROUND),
    ]));

    // Same-named units never pair: overloads and interface methods share vocabulary.
    let other = "\
function fetch_once(url, retries)
    delay = backoff_delay(url)
    jitter = compute_jitter(delay)
    result = http_get(url, delay * jitter * retries)
    check_status(result)
    return result
end
";
    assert_none(&reimplementations(&[
        ("julia", "o.jl", FETCH_ONCE),
        ("julia", "p.jl", other),
        ("julia", "c.jl", BACKGROUND),
    ]));

    // Renamed, the same pair fires, so the gates above silenced the cases, not the score.
    let renamed = other.replace("fetch_once", "fetch_again");
    assert_some(&reimplementations(&[
        ("julia", "o.jl", FETCH_ONCE),
        ("julia", "p.jl", &renamed),
        ("julia", "c.jl", BACKGROUND),
    ]));
}

#[test]
fn cluster_reimplementations_skips_pairs_far_apart_in_size() {
    // The same vocabulary as `fetch_once`, padded with enough extra statements to more
    // than double its size: a fragment against a whole, not a reimplementation.
    let mut padded = String::from("function fetch_padded(url)\n");
    padded.push_str("    delay = backoff_delay(url)\n    jitter = compute_jitter(delay)\n");
    padded.push_str("    response = http_get(url, delay + jitter)\n    check_status(response)\n");
    for i in 0..12 {
        let _ = writeln!(padded, "    response = response + {i} * delay");
    }
    padded.push_str("    return response\nend\n");
    let files = digests::digest(&[
        ("julia", "a.jl", FETCH_ONCE),
        ("julia", "b.jl", &padded),
        ("julia", "c.jl", BACKGROUND),
    ]);
    let sizes: Vec<usize> = reimpl_units(&files, 5).iter().map(|u| u.size).collect();
    assert!(2 * sizes[0] < sizes[1], "{sizes:?}");
    assert_eq!(
        reimplementations_at(&files, 0.1),
        [] as [deadhead_core::Finding; 0]
    );
}

#[test]
fn cluster_reimplementations_defers_to_clone_findings() {
    // One extra statement makes a near-miss clone, which is the near pass's finding.
    let src = |name: &str, extra: &str| {
        format!(
            "function {name}(url)\n    {extra}\n    delay = backoff_delay(url)\n    \
             jitter = compute_jitter(delay)\n    response = http_get(url, delay + jitter)\n    \
             check_status(response)\n    return response\nend\n"
        )
    };
    let files = digests::digest(&[
        ("julia", "a.jl", &src("fetch_a", "")),
        ("julia", "b.jl", &src("fetch_b", "log_request(url)")),
        ("julia", "c.jl", BACKGROUND),
    ]);
    let settings = NearSettings {
        min_size: 5,
        threshold: 0.8,
        radius_factor: 0.5,
    };
    let clones = cluster_near_duplicates(&files, settings, None);
    assert!(!clones.is_empty(), "the pair is a near-miss clone");
    let near = reimpl_config(0.1, "threshold = 0.8\nradius_factor = 0.5\n");
    assert_eq!(
        reimplementations_under(&files, &near),
        [] as [deadhead_core::Finding; 0]
    );
    // Without the handoff the pair would fire.
    let exact_only = reimpl_config(0.1, "threshold = 1.0\n");
    assert_ne!(
        reimplementations_under(&files, &exact_only),
        [] as [deadhead_core::Finding; 0]
    );
}

#[test]
fn cluster_reimplementations_marks_a_suppressed_pair() {
    let src = |name: &str, tail: &str| {
        format!(
            "function {name}(url)\n    delay = backoff_delay(url)\n    \
             jitter = compute_jitter(delay)\n    response = http_get(url, delay, jitter, {tail})\n    \
             check_status(response)\n    return response\nend\n"
        )
    };
    let a = format!(
        "# deadhead-ignore: reimplementation\n{}",
        src("fetch_a", "1")
    );
    let files = digests::digest(&[
        ("julia", "a.jl", &a),
        ("julia", "b.jl", &src("fetch_b", "2 + 2")),
        ("julia", "c.jl", BACKGROUND),
    ]);
    let findings = reimplementations_at(&files, 0.1);
    assert!(!findings.is_empty(), "suppressed is marked, never dropped");
    assert!(findings.iter().all(|f| f.suppressed));
}

const PY_FETCH_ONCE: &str = "\
def fetch_once(url):
    delay = backoff_delay(url)
    jitter = compute_jitter(delay)
    response = http_get(url, delay + jitter)
    check_status(response)
    return response
";

const PY_BACKGROUND: &str = "\
def sum_lengths(items):
    total = 0
    for item in items:
        total += len(item)
    return total
";

const PY_COUNT_WORDS: &str = "\
def count_words(lines):
    words = 0
    for line in lines:
        words += len(line.split())
    return words
";

const COUNT_WORDS: &str = "\
function count_words(lines)
    words = 0
    for line in lines
        words += length(split(line))
    end
    return words
end
";

#[test]
fn cluster_reimplementations_stays_within_one_language() {
    // Three units a side keep the twins' shared terms rare within either language, so
    // pooling the languages would pair them.
    assert_none(&reimplementations(&[
        ("julia", "a.jl", FETCH_RETRYING),
        ("julia", "c.jl", BACKGROUND),
        ("julia", "d.jl", COUNT_WORDS),
        ("python", "a.py", PY_FETCH_ONCE),
        ("python", "c.py", PY_BACKGROUND),
        ("python", "d.py", PY_COUNT_WORDS),
    ]));
    assert_some(&reimplementations(&[
        ("julia", "a.jl", FETCH_RETRYING),
        ("julia", "b.jl", FETCH_ONCE),
        ("julia", "c.jl", BACKGROUND),
        ("julia", "d.jl", COUNT_WORDS),
    ]));
}

fn twins(dir: &Path) {
    write(&dir.join("a.jl"), FETCH_ONCE);
    write(&dir.join("b.jl"), FETCH_RETRYING);
    write(&dir.join("c.jl"), BACKGROUND);
}

fn reimpl_findings(dir: &Path, config: ConfigChoice) -> Vec<Finding> {
    scanned(dir, config, "reimplementation")
}

fn enabled() -> Config {
    Config::from_toml("[rules]\nreimplementation = true\n", Path::new("c.toml"))
        .unwrap()
        .config
}

/// The repo `.deadhead.toml` and nothing global, so a developer's own config cannot leak in.
fn repo_config(dir: &Path) -> ConfigChoice {
    ConfigChoice::Discover(ConfigSources {
        explicit: Some(dir.join(".deadhead.toml")),
        ..ConfigSources::default()
    })
}

#[test]
fn analyze_runs_the_reimplementation_pass_only_when_enabled() {
    let dir = TempDir::new().unwrap();
    twins(dir.path());
    assert_eq!(
        reimpl_findings(dir.path(), ConfigChoice::Given(Config::default())),
        [] as [deadhead_core::Finding; 0]
    );

    let found = reimpl_findings(dir.path(), ConfigChoice::Given(enabled()));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, FindingKind::Flag);
    assert_eq!(
        units_named(&found[0]),
        set(&["fetch_once", "fetch_retrying"])
    );

    let toml = dir.path().join(".deadhead.toml");
    fs::write(
        &toml,
        "[rules]\nreimplementation = true\n[reimplementation]\nthreshold = 0.2\n",
    )
    .unwrap();
    assert_ne!(
        reimpl_findings(dir.path(), repo_config(dir.path())),
        [] as [deadhead_core::Finding; 0]
    );

    fs::write(
        &toml,
        "[rules]\nreimplementation = true\n[reimplementation]\nthreshold = 0.99\n",
    )
    .unwrap();
    assert_eq!(
        reimpl_findings(dir.path(), repo_config(dir.path())),
        [] as [deadhead_core::Finding; 0]
    );
}

#[test]
fn reimplementation_findings_are_suppressible_end_to_end() {
    let dir = TempDir::new().unwrap();
    twins(dir.path());
    write(
        &dir.path().join("a.jl"),
        &format!("# deadhead-ignore: reimplementation\n{FETCH_ONCE}"),
    );
    let found = reimpl_findings(dir.path(), ConfigChoice::Given(enabled()));
    assert_eq!(found.len(), 1);
    assert!(found[0].suppressed);
}

const ENCODE_FRAMES: &str = "\
function encode_frame(frame)
    header = frame_header(frame)
    checksum = frame_checksum(header)
    trailer = frame_trailer(checksum)
    payload = frame_payload(frame, checksum)
    emit_frame(header, payload, trailer)
    return payload
end

function encode_frame_stream(frames)
    for frame in frames
        header = frame_header(frame)
        checksum = frame_checksum(header)
        trailer = frame_trailer(checksum)
        payload = frame_payload(frame, checksum)
        if emit_frame(header, payload, trailer)
            return payload
        end
    end
    return nothing
end
";

/// Writes the two vocabulary families under `d`, `FETCH_ONCE` and `FETCH_RETRYING` split
/// across `net` and `web` and the frame encoders together in `net/c.jl`, and digests them.
fn two_families(d: &Path) -> Vec<FileDigest> {
    write(&d.join("net/a.jl"), FETCH_ONCE);
    write(&d.join("web/b.jl"), FETCH_RETRYING);
    write(&d.join("net/c.jl"), ENCODE_FRAMES);
    write(&d.join("web/d.jl"), BACKGROUND);

    let paths = ["net/a.jl", "net/c.jl", "web/b.jl", "web/d.jl"];
    let sources: Vec<(String, String)> = paths
        .iter()
        .map(|p| {
            let path = d.join(p).to_string_lossy().into_owned();
            let text = fs::read_to_string(&path).unwrap();
            (path, text)
        })
        .collect();
    let triples: Vec<(&str, &str, &str)> = sources
        .iter()
        .map(|(p, t)| ("julia", p.as_str(), t.as_str()))
        .collect();
    digests::digest(&triples)
}

// Two vocabulary families, each written twice, once straight-line and once around a loop,
// so no structural pass claims either pair. The first family is split across two
// directories that reference nothing of each other's, the second sits in one file.
#[test]
fn the_rank_orders_reimplementation_pairs_without_rescoring_them() {
    let dir = TempDir::new().unwrap();
    let d = dir.path();
    let files = two_families(d);
    let config = enabled();
    let before = reimplementations_under(&files, &config);
    assert_eq!(before.len(), 2);

    let after = reimpl_findings(d, ConfigChoice::Given(config));
    assert_eq!(after.len(), 2);
    // Split across two communities, so it leads the pair sharing one file.
    assert_eq!(
        units_named(&after[0]),
        set(&["fetch_once", "fetch_retrying"])
    );
    assert_eq!(
        units_named(&after[1]),
        set(&["encode_frame", "encode_frame_stream"])
    );
    assert!(after[0].distance > after[1].distance);
    // Ranked, not rescored: the value and band come through as the pass wrote them.
    for f in &after {
        let same = before
            .iter()
            .find(|b| units_named(b) == units_named(f))
            .unwrap();
        assert_eq!((same.value, same.absolute), (f.value, f.absolute));
        assert_eq!(f.absolute, Band::High);
    }
}
