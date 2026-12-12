use std::collections::BTreeMap;

use deadhead_core::{
    Band, Directive, DirectiveScope, Location, Reading, Scored, Withheld, directory_findings,
    fires, scored_findings, two_scores,
};

fn reading(band: (usize, usize), min_files: usize) -> Reading {
    Reading {
        band,
        cut: 0.95,
        min_files,
    }
}

fn at(file: &str, line: usize) -> Vec<Location> {
    vec![Location::new(file, line, "")]
}

#[test]
fn two_scores_reads_the_band_and_the_rank() {
    let counts = [1, 2, 3, 4];
    assert_eq!(
        two_scores(3, &counts, (3, 5), true),
        (Band::Warn, Some(0.75))
    );
    assert_eq!(
        two_scores(9, &counts, (3, 5), true),
        (Band::High, Some(1.0))
    );
    // Too few scored to rank against: the absolute band alone.
    assert_eq!(two_scores(1, &counts, (3, 5), false), (Band::Ok, None));
}

#[test]
fn either_score_fires() {
    assert!(fires(Band::Warn, None, 0.95));
    assert!(fires(Band::Ok, Some(0.95), 0.95));
    assert!(!fires(Band::Ok, Some(0.9), 0.95));
    assert!(!fires(Band::Ok, None, 0.95));
}

#[test]
fn scored_findings_emit_on_either_score_sorted_by_value() {
    let none: [Directive; 0] = [];
    let scored = (1..=20)
        .map(|v| Scored {
            directives: &none,
            value: v,
            locations: at(&format!("f{v:02}.jl"), 1),
        })
        .collect();
    let out = scored_findings("scattered", scored, &reading((20, 30), 10), 1).findings;
    let values: Vec<_> = out.iter().map(|f| f.value).collect();
    // 20 is at p100 and in the warn band; 19 is at p95 and fires on its rank alone.
    assert_eq!(values, [Some(20), Some(19)]);
    assert_eq!(out[0].absolute, Band::Warn);
    assert_eq!(out[0].percentile, Some(1.0));
    assert_eq!(out[1].absolute, Band::Ok);
    assert_eq!(out[1].percentile, Some(0.95));
    assert_eq!(out[0].metric, "scattered");
}

#[test]
fn a_thin_corpus_is_read_on_the_band_alone() {
    let none: [Directive; 0] = [];
    let scored = vec![
        Scored {
            directives: &none,
            value: 1,
            locations: at("a.jl", 1),
        },
        Scored {
            directives: &none,
            value: 5,
            locations: at("b.jl", 1),
        },
    ];
    let out = scored_findings("scattered", scored, &reading((5, 9), 3), 1).findings;
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].percentile, None);
}

#[test]
fn below_min_reported_counts_toward_the_rank_but_never_emits() {
    let none: [Directive; 0] = [];
    let scored = [1, 1, 1, 2]
        .into_iter()
        .enumerate()
        .map(|(k, v)| Scored {
            directives: &none,
            value: v,
            locations: at(&format!("{k}.jl"), 1),
        })
        .collect();
    let out = scored_findings("split_audience", scored, &reading((9, 10), 1), 2).findings;
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].value, Some(2));
    assert_eq!(out[0].percentile, Some(1.0));
}

#[test]
fn a_directive_at_the_anchor_suppresses() {
    let dirs = [Directive {
        scope: DirectiveScope::Comment { first: 3, last: 3 },
        metrics: None,
    }];
    let scored = vec![Scored {
        directives: &dirs,
        value: 9,
        locations: at("a.jl", 4),
    }];
    let out = scored_findings("scattered", scored, &reading((5, 9), 1), 1).findings;
    assert!(out[0].suppressed);
}

#[test]
fn directory_findings_read_directives_by_anchor_path() {
    let mut directives = BTreeMap::new();
    directives.insert(
        "src/a/x.jl".to_owned(),
        vec![Directive {
            scope: DirectiveScope::File,
            metrics: None,
        }],
    );
    let scored = vec![
        (3, at("src/b/y.jl", 1)),
        (7, at("src/a/x.jl", 1)),
        (7, at("src/a/w.jl", 1)),
    ];
    let out = directory_findings(
        "incoherent_package",
        scored,
        &directives,
        &reading((5, 8), 4),
    )
    .findings;
    let sites: Vec<_> = out
        .iter()
        .map(|f| (f.locations[0].file.as_str(), f.suppressed))
        .collect();
    // Value descending, then file: the two sevens fire on the band, the three does not.
    assert_eq!(sites, [("src/a/w.jl", false), ("src/a/x.jl", true)]);
}

fn readings(values: &[usize]) -> Vec<Scored<'static>> {
    values
        .iter()
        .enumerate()
        .map(|(k, &value)| Scored {
            directives: &[],
            value,
            locations: at(&format!("f{k:02}.jl"), 1),
        })
        .collect()
}

// Nine files that all read 1: each sits at p100, so a rank would report the whole corpus.
#[test]
fn a_corpus_pass_tied_at_one_is_read_on_the_band_alone() {
    let out = scored_findings("scattered", readings(&[1; 9]), &reading((5, 9), 5), 1);
    assert!(out.findings.is_empty(), "{out:?}");
    let withheld = out.withheld.expect("a tied rank is withheld");
    assert_eq!(withheld.cause, Withheld::Tied { low: 9 });
    assert_eq!((withheld.language, withheld.readings), (None, 9));
}

// Five of six readings rank at p100, so the cut leaves out one where it is set to leave out
// six: the rank names a crowd, and the warn-band readings carry no percentile.
#[test]
fn a_corpus_pass_crowded_at_the_cut_is_read_on_the_band_alone() {
    let out = scored_findings(
        "scattered",
        readings(&[1, 5, 5, 5, 5, 5]),
        &reading((5, 9), 5),
        1,
    );
    assert_eq!(out.findings.len(), 5);
    assert!(
        out.findings.iter().all(|f| f.percentile.is_none()),
        "{out:?}"
    );
    let withheld = out.withheld.expect("a crowded rank is withheld");
    assert_eq!(withheld.cause, Withheld::Crowded { firing: 5 });
}
