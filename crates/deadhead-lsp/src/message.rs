//! A finding as one line of text, read at one of its sites: the message a diagnostic
//! carries, and what any other edit-time channel shows an agent.
//!
//! Every message reads `<unit>: <metric> <value or subject> (<scores>)`: the unit the finding
//! is about, or for a flag the callable holding it, then what the finding measured or names.
//! A client compares a diagnostic by its message, so the text holds nothing an unrelated edit
//! moves: no line number unless two sites would otherwise read alike, and no corpus rank on
//! a finding its band fired.

use std::fmt::Write;
use std::path::Path;

use deadhead_core::{
    Band, BandPair, Config, Finding, FloorHome, GrammarSource, Location, Profiles, floor_home,
    relational, relative_slashed, severity,
};
use deadhead_engine::Engine;

/// How many of a finding's other sites its message names before counting the rest.
const NAMED_SITES: usize = 5;

/// The language and dialect a scan read each file in.
pub trait ReadAs {
    fn read_as(&self, file: &Path) -> Option<(&str, Option<&str>)>;
}

impl<G: GrammarSource + Send + Sync> ReadAs for Engine<'_, G> {
    fn read_as(&self, file: &Path) -> Option<(&str, Option<&str>)> {
        self.digest(file).map(|d| (d.language(), d.dialect()))
    }
}

impl<G: GrammarSource + ?Sized> ReadAs for Profiles<'_, G> {
    fn read_as(&self, file: &Path) -> Option<(&str, Option<&str>)> {
        self.for_path(file)
            .map(|p| (&*p.name, p.dialect.as_deref()))
    }
}

/// The bands a message states a limit from: `config`, the config the scan resolved, read
/// for each file in the language and dialect `files` says the scan read it in.
#[derive(Clone, Copy)]
pub struct Limits<'a> {
    pub config: &'a Config,
    pub files: &'a dyn ReadAs,
}

#[cfg(test)]
impl<'a> Limits<'a> {
    /// `config`'s corpus-wide bands, for findings in files no scan read.
    pub(crate) fn corpus(config: &'a Config) -> Self {
        struct Unread;
        impl ReadAs for Unread {
            fn read_as(&self, _: &Path) -> Option<(&str, Option<&str>)> {
                None
            }
        }
        Self {
            config,
            files: &Unread,
        }
    }
}

impl Limits<'_> {
    /// The band `metric` is judged against in `file`. A file the scan read in no language
    /// holds no unit, so only the corpus-wide band can judge it.
    pub fn band(&self, metric: &str, file: &Path) -> Option<BandPair> {
        match self.files.read_as(file) {
            Some((language, dialect)) => self.config.band_in(metric, language, dialect),
            None => self.config.band(metric),
        }
    }
}

/// The message of `f` read at its `at`th site, with paths relative to `root` and the limit
/// a band-fired finding crossed read from `limits` in that site's file.
pub fn diagnostic_message(f: &Finding, at: usize, root: &Path, limits: &Limits<'_>) -> String {
    let read = stable_reading(f);
    let band = limits.band(&f.metric, Path::new(&f.locations[at].file));
    let scores = scores(&read, band);
    let mut message = match floor_home(&f.metric) {
        FloorHome::File => whole_message(&read, &scores, "file", root),
        FloorHome::Directory => whole_message(&read, &scores, "directory", root),
        _ => site_reading(&read, &scores, &f.locations[at]) + &other_sites(f, at, root),
    };
    if f.suppressed {
        message.push_str(" (suppressed by deadhead-ignore)");
    }
    message
}

/// The scores in parentheses: the band, then for a finding its band fired the limit it
/// reached, `(high ≥ 25)`, the band starting at that value, and for one fired by its corpus
/// rank alone that rank, `(ok, p97)`. The limit is left out where no band judges the metric,
/// or where `band` does not account for the finding's, as for a back edge reported below it.
fn scores(f: &Finding, band: Option<BandPair>) -> String {
    let mut out = f.absolute.name().to_owned();
    let value = f.value.and_then(|v| usize::try_from(v).ok());
    if let (Some(v), Some(band)) = (value, band)
        && f.absolute != Band::Ok
        && severity(v, band) == f.absolute
    {
        let limit = if f.absolute == Band::High {
            band.1
        } else {
            band.0
        };
        let _ = write!(out, " ≥ {limit}");
    }
    if let Some(p) = f.percentile {
        let _ = write!(out, ", p{}", (p * 100.0).round_ties_even());
    }
    format!("({out})")
}

/// The finding as its message reads it: a band-fired finding without its corpus rank, which
/// moves whenever any file changes and would make a client re-report an unchanged finding.
/// A finding fired by its rank alone keeps it, since the rank is why it fires.
fn stable_reading(f: &Finding) -> Finding {
    let mut read = f.clone();
    if f.absolute != Band::Ok {
        read.percentile = None;
    }
    read
}

/// The finding read at site `at`: `<name>: <metric> <value> (<scores>), <label>` for a
/// measurement, `<name>: <metric> <label> (<scores>)` for a flag, whose label names what it
/// is about. The name is the site's unit, else the callable holding it; either part is
/// dropped when empty.
fn site_reading(f: &Finding, scores: &str, at: &Location) -> String {
    let name = if at.unit.is_empty() {
        &at.within
    } else {
        &at.unit
    };
    let mut out = String::new();
    if !name.is_empty() {
        let _ = write!(out, "{name}: ");
    }
    let (subject, note) = f.value.map_or_else(
        || (flag_subject(&f.metric, &at.label), ""),
        |v| (v.to_string(), at.label.as_str()),
    );
    if f.metric == relational::DUPLICATE {
        let _ = write!(out, "duplicated in {subject} places");
    } else {
        out.push_str(&f.metric);
        if !subject.is_empty() {
            let _ = write!(out, " {subject}");
        }
    }
    let _ = write!(out, " {scores}");
    if !note.is_empty() {
        let _ = write!(out, ", {note}");
    }
    out + spread(f)
}

/// The verb a flag's label takes where the bare name would not say what the flag found:
/// an empty catch's label is the variable it binds, and `empty_catch e` reads as a stray
/// token. A flag on a binding names it, and `unused_parameter offset` already reads.
const SUBJECT_VERBS: [(&str, &str); 1] = [("empty_catch", "discards")];

/// What a flag site names, as a phrase following its metric: `discards e` for an empty
/// catch binding `e`, the bare label for any other, empty when the site has none.
pub fn flag_subject(metric: &str, label: &str) -> String {
    let verb = SUBJECT_VERBS.iter().find(|(m, _)| *m == metric);
    match verb {
        Some((_, verb)) if !label.is_empty() => format!("{verb} {label}"),
        _ => label.to_owned(),
    }
}

/// A clone cluster's module-graph spread, how far apart its copies sit, empty for every
/// other finding. A community is a group of directories that reference one another, so
/// copies in one read as neighbours and copies across communities as distant.
fn spread(f: &Finding) -> &'static str {
    match f.distance {
        None => "",
        Some(0) => ", copies in the same file",
        Some(1) => ", copies in the same directory",
        Some(2) => ", copies in neighbouring directories",
        Some(_) => ", copies in distant parts of the codebase",
    }
}

/// The finding's sites other than the `at`th, as `; also at <path> <unit> (<label>)`, the path
/// relative to `root` and dropped for a site in the same file. Related information carries
/// the same sites as links, but a client may show only the message.
fn other_sites(f: &Finding, at: usize, root: &Path) -> String {
    let here = &f.locations[at].file;
    let others: Vec<&Location> = f
        .locations
        .iter()
        .enumerate()
        .filter_map(|(i, l)| (i != at).then_some(l))
        .collect();
    let mut out = String::new();
    for l in others.iter().take(NAMED_SITES) {
        let path = (&l.file != here).then(|| relative(&l.file, root));
        let _ = write!(out, "; also at {}", place(f, l, path.as_deref()));
        out.push_str(&aside(l));
    }
    if others.len() > NAMED_SITES {
        let _ = write!(out, "; and {} more sites", others.len() - NAMED_SITES);
    }
    out
}

/// A site as `<path> <unit>`, either part dropped when absent, with `:<line>` after the path
/// only when the unit alone does not tell it from the finding's other sites in its file.
fn place(f: &Finding, l: &Location, path: Option<&str>) -> String {
    let at = match (path, ambiguous(f, l)) {
        (Some(p), true) => format!("{p}:{}", l.line),
        (Some(p), false) => p.to_owned(),
        (None, true) => format!("line {}", l.line),
        (None, false) => String::new(),
    };
    let parts = [at.as_str(), l.unit.as_str()];
    parts
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a site needs its line to be told apart: it has no unit name, or another site of
/// the finding in the same file has the same one.
fn ambiguous(f: &Finding, l: &Location) -> bool {
    l.unit.is_empty()
        || f.locations
            .iter()
            .filter(|o| o.file == l.file && o.unit == l.unit)
            .count()
            > 1
}

/// The message of a finding about a whole file or directory, `whole`: it speaks for that,
/// since its anchor is only the first of its sites, then lists every site. A low cohesion
/// finding's sites lead one group each, and the message says so.
fn whole_message(f: &Finding, scores: &str, whole: &str, root: &Path) -> String {
    let anchor = Path::new(&f.locations[0].file);
    let subject = if whole == "file" {
        anchor
    } else {
        anchor.parent().unwrap_or(anchor)
    };
    let subject = relative_slashed(subject, root);
    let value = f.value.map_or_else(String::new, |v| format!(" {v}"));
    let mut out = format!(
        "{}: {}{value} {scores} for the whole {whole}",
        subject, f.metric,
    );
    let sites: Vec<String> = f
        .locations
        .iter()
        .take(NAMED_SITES)
        .map(|l| {
            let path = (whole != "file").then(|| relative(&l.file, root));
            place(f, l, path.as_deref()) + &aside(l)
        })
        .collect();
    if f.metric == relational::LOW_COHESION {
        let _ = write!(
            out,
            ": {} groups of units that share no file-local name, led by {}",
            f.locations.len(),
            sites.join(", ")
        );
    } else if f.locations.len() > 1 {
        let _ = write!(out, "; sites: {}", sites.join(", "));
    }
    if f.locations.len() > NAMED_SITES {
        let _ = write!(out, "; and {} more", f.locations.len() - NAMED_SITES);
    }
    out
}

/// A site's label set off in parentheses after it, or nothing. Not brackets, which a client
/// may use for the diagnostic's code.
// deadhead-ignore: duplicate -- optional-column formatters; each column has its own framing
fn aside(l: &Location) -> String {
    if l.label.is_empty() {
        String::new()
    } else {
        format!(" ({})", l.label)
    }
}

fn relative(file: &str, root: &Path) -> String {
    relative_slashed(Path::new(file), root)
}
