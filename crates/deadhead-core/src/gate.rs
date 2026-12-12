//! The quality gate. `analyze` answers triage, "where to look", and ranks by corpus
//! percentile, so its result is never empty: the worst few percent always exist. A gate
//! wants a pass/fail signal that can be satisfied and stays stable. [`errors`] is that
//! view, the findings at the high band, optionally narrowed to those a change introduced
//! since a base revision.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use crate::analyze::{
    Analysis, AnalyzeError, AnalyzeRequest, ConfigChoice, analyze, resolve_config,
    resolve_pattern_dirs,
};
use crate::config::Overrides;
use crate::diff::BaseCorpus;
use crate::profile::GrammarSource;
use crate::report::{Band, Finding, Findings};
use crate::rules::relational;
use crate::scope::repo_relative;

/// The error floor: the findings at the high absolute band, every high-band scalar and
/// every flag. A finding fired by its percentile alone carries a lower band and falls out,
/// so the floor can be emptied, where the worst few percent of a corpus always exist.
pub fn high_floor(findings: &Findings) -> Findings {
    findings.filtered(|f| f.absolute == Band::High)
}

/// How the ratchet identifies a finding across revisions, by what its locations are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloorHome {
    /// Interchangeable sites of one claim, a clone's copies: a finding that lost members
    /// is the one it shrank from.
    Members,
    /// The file of the first location: the finding is that file, new only when its value
    /// rises.
    File,
    /// The directory of the first location, likewise.
    Directory,
    /// The unit at the first location, likewise.
    Unit,
    /// The exact site set: one location for a per-unit metric, and the proposed edit for a
    /// finding whose sites are one, so a site gained is worsening.
    Sites,
}

/// Every metric whose finding is not identified by its exact site set. A metric absent
/// here is [`FloorHome::Sites`].
pub static FLOOR_HOMES: [(&str, FloorHome); 10] = [
    (relational::DUPLICATE, FloorHome::Members),
    (relational::NEAR_DUPLICATE, FloorHome::Members),
    (relational::REIMPLEMENTATION, FloorHome::Members),
    (relational::LOW_COHESION, FloorHome::File),
    (relational::SCATTERED, FloorHome::File),
    (relational::SPLIT_AUDIENCE, FloorHome::File),
    (relational::HUB, FloorHome::File),
    (relational::INCOHERENT_PACKAGE, FloorHome::Directory),
    (relational::MISPLACED, FloorHome::Unit),
    (relational::DISTANT_DEFINITION, FloorHome::Unit),
];

pub fn floor_home(metric: &str) -> FloorHome {
    FLOOR_HOMES
        .iter()
        .find(|(m, _)| *m == metric)
        .map_or(FloorHome::Sites, |&(_, home)| home)
}

/// A finding keyed for comparison across revisions. A finding has no id, and its line
/// shifts with unrelated edits, so the key is the metric, the sorted `(repo-relative file,
/// unit)` of every location, the home its [`FloorHome`] reads, and the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloorKey {
    pub metric: String,
    pub sites: Vec<(String, String)>,
    pub home: (String, String),
    pub value: i64,
}

/// Paths made relative to one root, memoised: the ratchet resolves the same corpus file
/// once per location of every finding, and resolving a path is a syscall.
#[derive(Debug)]
pub struct RootedPaths {
    root: PathBuf,
    renames: BTreeMap<String, String>,
    resolved: HashMap<String, String>,
}

impl RootedPaths {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            renames: BTreeMap::new(),
            resolved: HashMap::new(),
        }
    }

    /// The paths with each file in `renames` named by the path it was renamed to, so a
    /// revision's findings key as the working tree's do.
    #[must_use]
    pub fn following(self, renames: BTreeMap<String, String>) -> Self {
        Self { renames, ..self }
    }

    /// `file` resolved and made relative to the root, `/`-separated, then renamed. A file
    /// that does not resolve under the root keys as given.
    fn relative(&mut self, file: &str) -> String {
        if let Some(hit) = self.resolved.get(file) {
            return hit.clone();
        }
        let rel = dunce::canonicalize(file)
            .ok()
            .and_then(|p| repo_relative(&p, &self.root))
            .unwrap_or_else(|| file.to_owned());
        let rel = self.renames.get(&rel).cloned().unwrap_or(rel);
        self.resolved.insert(file.to_owned(), rel.clone());
        rel
    }
}

/// The ratchet's key for `f`, its paths made relative through `paths`.
pub fn fkey(f: &Finding, paths: &mut RootedPaths) -> FloorKey {
    let mut sites: Vec<_> = f
        .locations
        .iter()
        .map(|l| (paths.relative(&l.file), l.unit.clone()))
        .collect();
    sites.sort();
    let first = f.locations.first();
    let first_file = first.map_or_default(|l| paths.relative(&l.file));
    let home = match floor_home(&f.metric) {
        FloorHome::File => (first_file, String::new()),
        FloorHome::Directory => {
            let dir = first_file.rsplit_once('/').map_or("", |(d, _)| d);
            (dir.to_owned(), String::new())
        }
        FloorHome::Unit => (first_file, first.map_or_default(|l| l.unit.clone())),
        FloorHome::Members | FloorHome::Sites => (String::new(), String::new()),
    };
    FloorKey {
        metric: f.metric.clone(),
        sites,
        home,
        value: f.value.unwrap_or(0),
    }
}

/// Every finding's key, in order, with paths relative to `root`: the base side of the
/// ratchet.
pub fn floor_keys(findings: &Findings, root: &Path) -> Vec<FloorKey> {
    keys_through(findings, RootedPaths::new(root))
}

fn keys_through(findings: &Findings, mut paths: RootedPaths) -> Vec<FloorKey> {
    findings.iter().map(|f| fkey(f, &mut paths)).collect()
}

/// Whether base finding `b` accounts for working-tree finding `k`. `exact` asks for the
/// same site set (and, for a homed finding, a value that did not rise); otherwise `k` may
/// be what `b` shrank to, or `b`'s home at a value no higher.
fn accounts_for(b: &FloorKey, k: &FloorKey, exact: bool) -> bool {
    if b.metric != k.metric {
        return false;
    }
    let mode = floor_home(&k.metric);
    let homed = matches!(
        mode,
        FloorHome::File | FloorHome::Directory | FloorHome::Unit
    );
    if homed && !(b.home == k.home && k.value <= b.value) {
        return false;
    }
    if exact {
        return b.sites == k.sites;
    }
    if mode == FloorHome::Members {
        return k.sites.iter().all(|s| b.sites.contains(s));
    }
    homed
}

/// The working-tree findings no base finding accounts for, with paths relative to `root`.
/// Each base finding accounts for one working-tree finding, so a new violation is
/// reported, a touched but unworsened one is matched and dropped, and an added copy of an
/// existing one reports the excess. Exact matches are taken first, so a shrunk finding
/// never spends the base an unchanged one needs; among candidates the one with the fewest
/// sites wins, then base order, so the match never depends on iteration order.
pub fn ratchet(head: &Findings, base: &[FloorKey], root: &Path) -> Findings {
    let mut paths = RootedPaths::new(root);
    let keys: Vec<_> = head.iter().map(|f| fkey(f, &mut paths)).collect();
    let mut used = vec![false; base.len()];
    let mut matched = vec![false; keys.len()];
    for exact in [true, false] {
        for (i, k) in keys.iter().enumerate() {
            if matched[i] {
                continue;
            }
            let best = base
                .iter()
                .enumerate()
                .filter(|&(j, b)| !used[j] && accounts_for(b, k, exact))
                .min_by_key(|&(j, b)| (b.sites.len(), j))
                .map(|(j, _)| j);
            if let Some(j) = best {
                used[j] = true;
                matched[i] = true;
            }
        }
    }
    let new = head
        .iter()
        .zip(matched)
        .filter(|&(_, m)| !m)
        .map(|(f, _)| f.clone())
        .collect();
    head.with_items(new)
}

/// The error-severity findings of a scan: the high-band floor of [`analyze`], after inline
/// directives, so a suppressed finding lifts the gate. Unlike `analyze` it reads no
/// percentile, so the result can be emptied and stays stable: a CI job asserts it empty.
///
/// With `since`, a revision, the result is the ratchet: the floor of the working tree
/// minus the floor at `since`. A finding the change introduced is reported; one that
/// predates `since`, even on a touched line, is not; nor is one in a file renamed since,
/// whose base findings are keyed under its new path. The working tree and the base are
/// scored under the same config, so a retuned band never reads as a regression on its
/// own. A `since` that names no commit is an error. `since` needs the request's
/// repository.
pub fn errors(
    request: &AnalyzeRequest<'_>,
    grammars: &(impl GrammarSource + Sync),
    since: Option<&str>,
) -> Result<Analysis, AnalyzeError> {
    let mut warnings = Vec::new();
    let config = resolve_config(request, &mut warnings)?;
    let pinned = AnalyzeRequest {
        pattern_dirs: Some(resolve_pattern_dirs(request, &config)),
        config: ConfigChoice::Given(config),
        overrides: Overrides::default(),
        ..request.clone()
    };
    let head = analyze(&pinned, grammars)?;
    warnings.extend(head.warnings);
    let floor = high_floor(&head.findings.active());
    let findings = match since {
        None => floor,
        Some(since) => {
            let repo = request
                .repository
                .ok_or(AnalyzeError::NoRepository("since"))?;
            let base = repo.base_corpus(since, &request.roots, "since")?;
            let keys = if base.paths().is_empty() {
                Vec::new()
            } else {
                base_floor_keys(&base, pinned, grammars)?
            };
            ratchet(&floor, &keys, repo.toplevel())
        }
    };
    Ok(Analysis {
        findings,
        warnings,
        skipped: head.skipped,
        withheld: head.withheld,
        covered: head.covered,
    })
}

/// The ratchet keys of the error floor at `base`, high-band covered clones included, scanned
/// under `pinned`'s config and keyed under each file's path in the working tree.
fn base_floor_keys(
    base: &BaseCorpus,
    pinned: AnalyzeRequest<'_>,
    grammars: &(impl GrammarSource + Sync),
) -> Result<Vec<FloorKey>, AnalyzeError> {
    let at_base = AnalyzeRequest {
        roots: base.paths().to_vec(),
        base: None,
        repository: None,
        checkout: true,
        ..pinned
    };
    let found = analyze(&at_base, grammars)?;
    let paths = RootedPaths::new(base.root()).following(base.renames().clone());
    let mut floor = high_floor(&found.findings.active()).items().to_vec();
    floor.extend(
        found
            .covered
            .into_iter()
            .filter(|f| f.absolute == Band::High),
    );
    Ok(keys_through(&found.findings.with_items(floor), paths))
}
