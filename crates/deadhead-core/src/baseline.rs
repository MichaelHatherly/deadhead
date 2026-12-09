//! The corpus distribution relative scoring ranks against. A value's percentile among the
//! corpus says whether a function is worse than the codebase's own norm, the signal that
//! complements the fixed absolute bands.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::rules::{FileMeasures, Measure, Rule, RuleKind, applies};
use crate::units::FileView;

/// Samples per language, then per metric.
type Samples = BTreeMap<String, BTreeMap<String, Vec<usize>>>;

/// Scalar readings sampled from part of a corpus, in no particular order. Partials sampled
/// in parallel merge into one, and [`Self::finish`] sorts them, so the result does not
/// depend on how the corpus was split.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BaselinePartial {
    samples: Samples,
}

impl BaselinePartial {
    /// Adds one file's scalar readings under `language`. A rule samples only the units it
    /// measures, the gate scoring reads, so top-level readings never move the percentile a
    /// definition is ranked against.
    pub fn add_samples(
        &mut self,
        language: &str,
        view: &FileView<'_>,
        rules: &[Arc<dyn Rule>],
        measures: &FileMeasures,
    ) {
        for (k, rule) in rules.iter().enumerate() {
            let (RuleKind::Scalar { .. }, Measure::Units(values)) = (rule.kind(), &measures[k])
            else {
                continue;
            };
            let sampled = view
                .units()
                .iter()
                .zip(values)
                .filter(|(u, _)| applies(rule.as_ref(), view, u))
                .map(|(_, &v)| v);
            let into = self
                .samples
                .entry(language.to_owned())
                .or_default()
                .entry(rule.name().to_owned())
                .or_default();
            into.extend(sampled);
        }
    }

    /// Appends `other`'s samples to this partial's.
    pub fn merge(&mut self, other: Self) {
        for (language, metrics) in other.samples {
            let into = self.samples.entry(language).or_default();
            for (metric, values) in metrics {
                into.entry(metric).or_default().extend(values);
            }
        }
    }

    pub fn finish(mut self) -> Baseline {
        for values in self.samples.values_mut().flat_map(BTreeMap::values_mut) {
            values.sort_unstable();
        }
        Baseline {
            samples: self.samples,
        }
    }
}

/// Per language and metric, the sorted scalar readings of a corpus.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Baseline {
    samples: Samples,
}

impl Baseline {
    /// A baseline holding the given `(language, metric, values)` samples.
    pub fn from_samples<'a>(
        samples: impl IntoIterator<Item = (&'a str, &'a str, Vec<usize>)>,
    ) -> Self {
        let mut partial = BaselinePartial::default();
        for (language, metric, values) in samples {
            partial
                .samples
                .entry(language.to_owned())
                .or_default()
                .entry(metric.to_owned())
                .or_default()
                .extend(values);
        }
        partial.finish()
    }

    /// The sorted samples for `(language, metric)`.
    // deadhead-ignore: duplicate -- two-level map lookups over unrelated types coincide in shape
    pub fn samples(&self, language: &str, metric: &str) -> Option<&[usize]> {
        self.samples.get(language)?.get(metric).map(Vec::as_slice)
    }

    /// The fraction of `(language, metric)` samples at or below `value`, or `None` when the
    /// corpus holds none to rank against.
    pub fn percentile(&self, language: &str, metric: &str, value: usize) -> Option<f64> {
        let samples = self.samples(language, metric).filter(|s| !s.is_empty())?;
        Some(rank(samples, value))
    }

    /// Whether `(language, metric)`'s distribution supports a rank at `cut`.
    ///
    /// A percentile says something only when the corpus spreads out under it. Under
    /// [`MIN_RANK_SAMPLES`] readings the highest few rank at the top whatever their value, so
    /// a rank would name them alone. For a metric that is zero across most units, a unit
    /// holding a single occurrence already lands at or above the cut, so every such unit
    /// would fire on rank alone. Either way the metric is read on its absolute band alone. No
    /// samples is no rank at all rather than a degenerate one. And when so many readings tie
    /// at the values from the cut up that the cut leaves out under half the readings it is
    /// set to, a rank names a crowd rather than the outliers it exists to find.
    pub fn percentile_informs(&self, language: &str, metric: &str, cut: f64) -> bool {
        self.withheld(language, metric, cut).is_none()
    }

    /// Why `(language, metric)`'s rank at `cut` is withheld, or `None` when it informs or
    /// there are no samples to rank against.
    fn withheld(&self, language: &str, metric: &str, cut: f64) -> Option<Withheld> {
        withheld_rank(self.samples(language, metric)?, MIN_RANK_SAMPLES, cut)
    }

    /// The ranking at `cut`, with [`Self::percentile_informs`] resolved once per sampled
    /// metric, since scoring reads it for every unit.
    pub fn ranking(&self, cut: f64) -> Ranking<'_> {
        let guard = self
            .samples
            .iter()
            .map(|(language, metrics)| {
                let withheld = metrics
                    .keys()
                    .map(|metric| (metric.clone(), self.withheld(language, metric, cut)))
                    .collect();
                (language.clone(), withheld)
            })
            .collect();
        Ranking {
            baseline: self,
            cut,
            guard,
        }
    }
}

/// A [`Baseline`] read at one percentile cut, the corpus half of the two-score model.
#[derive(Clone, Debug)]
pub struct Ranking<'a> {
    baseline: &'a Baseline,
    cut: f64,
    guard: BTreeMap<String, BTreeMap<String, Option<Withheld>>>,
}

/// The fewest readings of a metric in one language that a scan ranks. Under it a rank names
/// the few highest readings whatever their value: at the default cut of p95, the top 5% of
/// fewer than 20 readings is less than one reading, so only the maximum would rank there.
pub const MIN_RANK_SAMPLES: usize = 20;

/// Why a scan reads a metric on its absolute band alone in one language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Withheld {
    /// Fewer readings than the floor a rank needs: [`MIN_RANK_SAMPLES`] for a per-unit
    /// metric, the pass's own floor for a corpus pass.
    Thin,
    /// So many readings are 0 or 1 that a single occurrence already ranks at the cut: `low`
    /// of them sit at or below 1.
    Tied { low: usize },
    /// `firing` readings rank at or above the cut, so many that it leaves out under half
    /// the readings it is set to: at p95, more than 52.5% of them fire.
    Crowded { firing: usize },
}

/// A metric whose rank a scan withholds, out of `readings` samples: per-unit in one
/// `language`, or a corpus pass's (`None`), which ranks every language together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WithheldRank {
    pub language: Option<String>,
    pub metric: String,
    pub readings: usize,
    pub cause: Withheld,
}

impl Ranking<'_> {
    /// Every `(language, metric)` whose rank [`Self::ranks`] withholds, with the reason.
    pub fn withheld(&self) -> Vec<WithheldRank> {
        let withheld = self.guard.iter().flat_map(|(language, metrics)| {
            metrics
                .iter()
                .filter_map(move |(metric, cause)| Some((language, metric, (*cause)?)))
        });
        withheld
            .filter_map(|(language, metric, cause)| {
                Some(WithheldRank {
                    language: Some(language.clone()),
                    metric: metric.clone(),
                    readings: self.baseline.samples(language, metric)?.len(),
                    cause,
                })
            })
            .collect()
    }

    /// The percentile at or above which a reading fires on rank.
    pub fn cut(&self) -> f64 {
        self.cut
    }

    /// Whether `metric`'s rank is read at all: false where its distribution is too thin or
    /// degenerate.
    pub fn ranks(&self, language: &str, metric: &str) -> bool {
        self.guard
            .get(language)
            .and_then(|m| m.get(metric))
            .is_none_or(Option::is_none)
    }

    /// `value`'s percentile, or `None` where the corpus holds no samples or the rank is
    /// withheld as too thin or degenerate.
    pub fn percentile(&self, language: &str, metric: &str, value: usize) -> Option<f64> {
        if !self.ranks(language, metric) {
            return None;
        }
        self.baseline.percentile(language, metric, value)
    }
}

/// Why a rank over `samples`, sorted, says nothing at `cut`, or `None` when it informs or
/// there are no samples to rank against. Under `floor` readings it is [`Withheld::Thin`]: a
/// per-unit metric's floor is [`MIN_RANK_SAMPLES`], a corpus pass's the one it declares. The
/// tie and crowding tests are the same for both, so the two readings withhold on one rule.
pub(crate) fn withheld_rank(samples: &[usize], floor: usize, cut: f64) -> Option<Withheld> {
    if samples.is_empty() {
        return None;
    }
    if samples.len() < floor {
        return Some(Withheld::Thin);
    }
    let low = samples.partition_point(|&s| s <= 1);
    if rank(samples, 1) >= cut {
        return Some(Withheld::Tied { low });
    }
    let below = samples.partition_point(|&s| rank(samples, s) < cut);
    crowded(below, samples.len(), cut).then_some(Withheld::Crowded {
        firing: samples.len() - below,
    })
}

/// A corpus pass's withheld rank over its `counts`, for the reason `cause` gives.
pub(crate) fn pass_withheld(
    metric: &str,
    counts: &[usize],
    cause: Option<Withheld>,
) -> Option<WithheldRank> {
    cause.map(|cause| WithheldRank {
        language: None,
        metric: metric.to_owned(),
        readings: counts.len(),
        cause,
    })
}

/// Whether a cut leaving `below` of `readings` under it leaves out fewer than half the
/// `cut` share it is set to.
#[allow(
    clippy::cast_precision_loss,
    reason = "sample counts stay far below 2^52"
)]
fn crowded(below: usize, readings: usize, cut: f64) -> bool {
    2.0 * (below as f64) < cut * readings as f64
}

/// The fraction of sorted, non-empty `samples` at or below `value`.
#[allow(
    clippy::cast_precision_loss,
    reason = "sample counts stay far below 2^52"
)]
pub(crate) fn rank(samples: &[usize], value: usize) -> f64 {
    samples.partition_point(|&s| s <= value) as f64 / samples.len() as f64
}
