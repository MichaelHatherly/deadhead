use crate::support;

use deadhead_core::{
    Baseline, BaselinePartial, MIN_RANK_SAMPLES, RuleSet, Withheld, WithheldRank, builtin_rules,
    measure_file,
};
use deadhead_lua::LuaHost;
use support::indexed::{Indexed, julia};

fn sampled(i: &Indexed, rules: &RuleSet) -> BaselinePartial {
    let mut partial = BaselinePartial::default();
    let measures = measure_file(&i.view(), rules).unwrap();
    partial.add_samples(i.language, &i.view(), rules, &measures);
    partial
}

#[test]
fn percentile_is_the_fraction_at_or_below() {
    let b = Baseline::from_samples([("julia", "cyclomatic", (1..=10).rev().collect())]);
    assert_eq!(b.percentile("julia", "cyclomatic", 5), Some(0.5));
    assert_eq!(b.percentile("julia", "cyclomatic", 10), Some(1.0));
    assert_eq!(b.percentile("julia", "cyclomatic", 100), Some(1.0));
    assert_eq!(b.percentile("julia", "cyclomatic", 0), Some(0.0));
    // No samples recorded for this metric, so there is nothing to rank against.
    assert_eq!(b.percentile("julia", "nesting_depth", 3), None);
    assert_eq!(b.percentile("python", "cyclomatic", 3), None);
}

#[test]
fn ties_count_every_equal_sample() {
    let b = Baseline::from_samples([("julia", "m", vec![1, 2, 2, 2, 3])]);
    assert_eq!(b.percentile("julia", "m", 2), Some(0.8));
    assert_eq!(b.percentile("julia", "m", 1), Some(0.2));
}

#[test]
fn a_baseline_accumulates_corpus_samples() {
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let a = julia("function s(x)\n    x + 1\nend\n");
    let b = julia("function t(x)\n    if x > 0\n        1\n    else\n        2\n    end\nend\n");
    let mut partial = sampled(&b, &rules);
    partial.merge(sampled(&a, &rules));
    let baseline = partial.finish();
    assert_eq!(baseline.samples("julia", "cyclomatic"), Some(&[1, 2][..]));
    assert_eq!(baseline.percentile("julia", "cyclomatic", 2), Some(1.0));
}

#[test]
fn merging_partials_in_any_order_gives_one_baseline() {
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let files = [
        julia("function s(x)\n    x + 1\nend\n"),
        julia("function t(x)\n    if x > 0 && x < 3\n        1\n    end\nend\n"),
        julia("a = 1\nfunction u(a, b, c)\n    a\nend\n"),
    ];
    let merged = |order: &[usize]| {
        let mut partial = BaselinePartial::default();
        for &k in order {
            partial.merge(sampled(&files[k], &rules));
        }
        partial.finish()
    };
    assert_eq!(merged(&[0, 1, 2]), merged(&[2, 0, 1]));
}

#[test]
fn the_baseline_samples_only_the_units_a_rule_measures() {
    let src = format!(
        "function f(x)\n    x\nend\n{}\n",
        (1..=40)
            .map(|n| format!("a{n} = {n}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let i = julia(&src);
    assert_eq!(
        i.view().units().len(),
        2,
        "the definition and the run after it"
    );
    let baseline = sampled(&i, &builtin_rules(&LuaHost::default()).unwrap()).finish();
    // The definition alone: a top-level run's length must not move the distribution a
    // definition is ranked against.
    assert_eq!(baseline.samples("julia", "function_length"), Some(&[3][..]));
    // A rule that measures any unit sees both.
    assert_eq!(
        baseline.samples("julia", "cyclomatic").map(<[usize]>::len),
        Some(2)
    );
}

#[test]
fn a_degenerate_rank_is_withheld() {
    // 95 units score zero, five score one. A unit holding a single occurrence lands at p95,
    // so at the default cut every one of them would fire on rank alone.
    let sparse: Vec<usize> = std::iter::repeat_n(0, 95)
        .chain(std::iter::repeat_n(1, 5))
        .collect();
    let dense: Vec<usize> = (1..=100).map(|i| i % 20).collect();
    let b = Baseline::from_samples([("julia", "sparse", sparse), ("julia", "dense", dense)]);
    assert!(!b.percentile_informs("julia", "sparse", 0.95));
    // A metric that spreads out ranks fine: one occurrence sits well below the cut.
    assert!(b.percentile_informs("julia", "dense", 0.95));
    // No samples is no rank at all, which `percentile` already reports, not a degenerate one.
    assert!(b.percentile_informs("julia", "absent", 0.95));

    let ranking = b.ranking(0.95);
    assert!(!ranking.ranks("julia", "sparse"));
    assert_eq!(ranking.percentile("julia", "sparse", 1), None);
    assert_eq!(ranking.percentile("julia", "dense", 19), Some(1.0));
    assert!((ranking.cut() - 0.95).abs() < f64::EPSILON);
}

#[test]
fn a_rule_set_without_scalars_samples_nothing() {
    let rules: RuleSet = builtin_rules(&LuaHost::default())
        .unwrap()
        .into_iter()
        .filter(|r| r.name() == "empty_body")
        .collect();
    let baseline = sampled(&julia("function f(x)\n    x\nend\n"), &rules).finish();
    assert_eq!(baseline, Baseline::default());
}

#[test]
fn a_rank_needs_enough_readings() {
    // Spread out, so only the sample count can withhold the rank.
    let thin: Vec<usize> = (0..MIN_RANK_SAMPLES - 1).collect();
    let enough: Vec<usize> = (0..MIN_RANK_SAMPLES).collect();
    let b = Baseline::from_samples([("julia", "thin", thin), ("julia", "enough", enough)]);
    assert!(!b.percentile_informs("julia", "thin", 0.95));
    assert!(b.percentile_informs("julia", "enough", 0.95));

    let ranking = b.ranking(0.95);
    assert_eq!(ranking.percentile("julia", "thin", MIN_RANK_SAMPLES), None);
    assert_eq!(
        ranking.percentile("julia", "enough", MIN_RANK_SAMPLES),
        Some(1.0)
    );
    assert_eq!(
        ranking.withheld(),
        vec![WithheldRank {
            language: Some("julia".to_owned()),
            metric: "thin".to_owned(),
            readings: MIN_RANK_SAMPLES - 1,
            cause: Withheld::Thin,
        }]
    );
}

// Five short functions and 35 of one length: the first value to reach the cut is the
// shared top, so every unit holding it would fire on rank alone. A p95 cut leaving out
// under half the 95% it is set to names a crowd, not an outlier; 20 of 40 is enough.
#[test]
fn a_rank_most_readings_reach_is_withheld() {
    let crowded: Vec<usize> = std::iter::repeat_n(1, 5)
        .chain(std::iter::repeat_n(2, 35))
        .collect();
    let half: Vec<usize> = std::iter::repeat_n(1, 20)
        .chain(std::iter::repeat_n(2, 20))
        .collect();
    let b = Baseline::from_samples([("julia", "crowded", crowded), ("julia", "half", half)]);
    assert!(!b.percentile_informs("julia", "crowded", 0.95));
    assert!(b.percentile_informs("julia", "half", 0.95));

    let ranking = b.ranking(0.95);
    assert_eq!(ranking.percentile("julia", "crowded", 2), None);
    assert_eq!(ranking.percentile("julia", "half", 2), Some(1.0));
    assert_eq!(
        ranking.withheld(),
        vec![WithheldRank {
            language: Some("julia".to_owned()),
            metric: "crowded".to_owned(),
            readings: 40,
            cause: Withheld::Crowded { firing: 35 },
        }]
    );
}
