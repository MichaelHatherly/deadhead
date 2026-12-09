//! The diff scope: which lines an edit since a base revision changed, and the findings that
//! touch them. A scan without a base has no scope and keeps every finding.

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path};

use crate::analyze::{AnalyzeError, AnalyzeRequest};
use crate::diff::{ChangedRanges, LineRange, in_ranges};
use crate::digest::FileDigest;
use crate::report::{Finding, Location};

/// A diff scope: the changed line ranges per repo-relative file, and each corpus file's
/// reported path resolved to its repo-relative one. The paths are resolved once up front,
/// since every pass scopes its findings against the same files, and read-only from then on.
#[derive(Debug)]
pub(crate) struct Scope {
    ranges: ChangedRanges,
    /// Reported path to repo-relative path; `None` for a file outside the repository.
    rels: HashMap<String, Option<String>>,
}

impl Scope {
    /// The scope of the diff `request.base` names, `None` for a whole-corpus scan.
    pub(crate) fn requested(
        request: &AnalyzeRequest<'_>,
        files: &[FileDigest],
    ) -> Result<Option<Self>, AnalyzeError> {
        let Some(base) = &request.base else {
            return Ok(None);
        };
        let repo = request
            .repository
            .ok_or(AnalyzeError::NoRepository("base"))?;
        Ok(Some(Self::new(
            repo.toplevel(),
            repo.changed_ranges(base)?,
            files,
        )))
    }

    fn new(toplevel: &Path, ranges: ChangedRanges, files: &[FileDigest]) -> Self {
        let rels = files
            .iter()
            .map(|f| {
                let rel = fs::canonicalize(f.path())
                    .ok()
                    .and_then(|p| repo_relative(&p, toplevel));
                (f.path().to_string_lossy().into_owned(), rel)
            })
            .collect();
        Self { ranges, rels }
    }

    /// The changed ranges of the file reported as `file`, `None` when it changed no line.
    pub(crate) fn ranges_of(&self, file: &str) -> Option<&[LineRange]> {
        let rel = self.rels.get(file)?.as_ref()?;
        self.ranges.get(rel).map(Vec::as_slice)
    }

    /// Whether `loc` sits on a changed line. Every location names a corpus file, so a path
    /// the scan never digested is a bug in the pass that built it, not an out-of-scope site.
    pub(crate) fn contains(&self, loc: &Location) -> bool {
        assert!(
            self.rels.contains_key(&loc.file),
            "a finding names {}, which the scan never read",
            loc.file
        );
        self.ranges_of(&loc.file)
            .is_some_and(|r| in_ranges(r, loc.line))
    }
}

/// `path` relative to `root`, `/`-separated, or `None` outside it.
pub(crate) fn repo_relative(path: &Path, root: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<_> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy()),
            _ => None,
        })
        .collect();
    Some(parts.join("/"))
}

/// The findings touching a changed line, the diff-scoped view every multi-site pass
/// shares. Without a scope every finding passes through.
pub(crate) fn scope_clusters(findings: Vec<Finding>, scope: Option<&Scope>) -> Vec<Finding> {
    match scope {
        None => findings,
        Some(scope) => findings
            .into_iter()
            .filter(|f| f.locations.iter().any(|l| scope.contains(l)))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{Band, FindingKind};

    fn finding(sites: &[(&str, usize)]) -> Finding {
        Finding {
            metric: "duplicate".into(),
            kind: FindingKind::Flag,
            value: Some(2),
            absolute: Band::High,
            percentile: None,
            suppressed: false,
            locations: sites
                .iter()
                .map(|&(file, line)| Location::new(file, line, "f"))
                .collect(),
            distance: None,
        }
    }

    fn scope() -> Scope {
        Scope {
            ranges: [("src/a.jl".to_owned(), vec![3..=5])].into(),
            rels: [
                ("/r/src/a.jl".to_owned(), Some("src/a.jl".to_owned())),
                ("/r/src/b.jl".to_owned(), Some("src/b.jl".to_owned())),
            ]
            .into(),
        }
    }

    // A multi-site finding stays when any one of its sites is on a changed line.
    #[test]
    fn scope_clusters_keeps_a_finding_touching_a_changed_line() {
        let touching = finding(&[("/r/src/b.jl", 1), ("/r/src/a.jl", 4)]);
        let elsewhere = finding(&[("/r/src/b.jl", 1), ("/r/src/a.jl", 9)]);
        let kept = scope_clusters(vec![touching.clone(), elsewhere.clone()], Some(&scope()));
        assert_eq!(kept, std::slice::from_ref(&touching));
        let all = scope_clusters(vec![touching, elsewhere], None);
        assert_eq!(all.len(), 2);
    }

    #[test]
    #[should_panic(expected = "never read")]
    fn scope_clusters_rejects_a_site_outside_the_corpus() {
        scope_clusters(vec![finding(&[("/elsewhere.jl", 1)])], Some(&scope()));
    }
}
