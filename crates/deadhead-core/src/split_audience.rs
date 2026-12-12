//! A file whose definitions serve two or more audiences that never meet. The outward dual of
//! within-file cohesion: `:low_cohesion` splits a file by the bindings its own units share,
//! this splits it by the files that consume its definitions. The two are independent.
//!
//! The audience is read from resolved references, never from declared exports: a language
//! with no export marker exposes every top-level name, so an export-counting reading would
//! collapse to "this file is big". Where a language declares exports they refine what a
//! consumer can see, through the visibility gate the rest of placement reads, but never
//! decide the finding. Name-based and lexical throughout.

use std::collections::{BTreeMap, BTreeSet};

use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::corpus_graph::{Adjacency, components};
use crate::digest::FileDigest;
use crate::placement::{Reading, file_paths, label_path};
use crate::report::{Finding, Location};
use crate::resolution::{ResolvedLinkage, SymbolTable};
use crate::rules::relational;
use crate::scoring::{Ranked, Scored, scored_findings};

/// An audience group needs this many definitions before it reads as an interface rather
/// than a helper with a caller.
pub const MIN_AUDIENCE_DEFS: usize = 2;

/// A file consumed by fewer than this many other files has one audience by construction, so
/// it stays out of the scored population.
pub const MIN_SPLIT_CONSUMERS: usize = 2;

/// A file with fewer units than this is too small to read as serving separate audiences.
pub const MIN_AUDIENCE_UNITS: usize = 3;

/// The fewest audiences that name a split. A file with one still counts toward the
/// distribution: it is the population two audiences are unusual against.
pub const MIN_SPLIT_GROUPS: usize = 2;

/// The corpus needs this many scored files before the group-count percentile means
/// anything; under it only the absolute band fires.
pub const MIN_AUDIENCE_FILES: usize = 5;

/// The most consumer files one audience label names before a count stands for the rest.
pub const AUDIENCE_CONSUMERS_MAX: usize = 3;

/// The `:split_audience` pass, on by default.
pub struct SplitAudience;

impl CorpusPass for SplitAudience {
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        let reading = cx.reading(cx.config.relational().split_audience, MIN_AUDIENCE_FILES);
        cx.keep_withheld(cluster_split_audience(
            cx.files,
            cx.symbols(),
            cx.linkage(),
            &reading,
        ))
    }
}

/// The file at `path` as its consumers see it: `defs` maps each of its consumed definitions,
/// an index into `table.defs`, to the consumer files, which index `paths`.
#[derive(Clone, Copy)]
pub struct FileAudience<'a> {
    pub path: &'a str,
    pub defs: &'a BTreeMap<usize, BTreeSet<usize>>,
    pub table: &'a SymbolTable,
    pub paths: &'a [String],
}

impl FileAudience<'_> {
    /// One audience group's representative definition, its first, labelled with the files
    /// that consume the group: the nearest [`AUDIENCE_CONSUMERS_MAX`] by path, and a count of
    /// the rest.
    pub fn location(&self, group: &[usize]) -> Location {
        let consumers: BTreeSet<usize> = group
            .iter()
            .filter_map(|di| self.defs.get(di))
            .flatten()
            .copied()
            .collect();
        let mut shown: Vec<String> = consumers
            .iter()
            .map(|&c| label_path(&self.paths[c], self.path))
            .collect();
        shown.sort();
        if shown.len() > AUDIENCE_CONSUMERS_MAX {
            let extra = shown.len() - AUDIENCE_CONSUMERS_MAX;
            shown.truncate(AUDIENCE_CONSUMERS_MAX);
            shown.push(format!("+{extra} more"));
        }
        let rep = &self.table.defs[group[0]];
        Location {
            label: format!("used by {}", shown.join(", ")),
            ..Location::new(self.path, rep.line, rep.name.as_str())
        }
    }
}

/// The audience groups among one file's consumed definitions, `defs` mapping each to the
/// files referencing it. Two definitions share an audience when a consumer reaches both, so
/// the groups are the connected components of that projection. A group below
/// [`MIN_AUDIENCE_DEFS`] definitions or `min_consumers` consumers is dropped. Groups come
/// out earliest line first, each led by its earliest definition; each is a vector of
/// indices into `table.defs`.
pub fn audience_components(
    defs: &BTreeMap<usize, BTreeSet<usize>>,
    table: &SymbolTable,
    min_consumers: usize,
) -> Vec<Vec<usize>> {
    let mut dis: Vec<usize> = defs.keys().copied().collect();
    dis.sort_by(|&a, &b| {
        let (da, db) = (&table.defs[a], &table.defs[b]);
        (da.line, &da.name, a).cmp(&(db.line, &db.name, b))
    });
    let mut by_consumer: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, di) in dis.iter().enumerate() {
        for &consumer in &defs[di] {
            by_consumer.entry(consumer).or_default().push(i);
        }
    }
    // Star-link each consumer's definitions to its first: the components are the same as
    // the clique's and the edge count stays linear.
    let mut adj: Adjacency = vec![BTreeMap::new(); dis.len()];
    for members in by_consumer.values() {
        let base = members[0];
        for &m in &members[1..] {
            adj[base].insert(m, 1.0);
            adj[m].insert(base, 1.0);
        }
    }
    let nodes: Vec<usize> = (0..dis.len()).collect();
    components(&adj, &nodes)
        .into_iter()
        .filter(|group| group.len() >= MIN_AUDIENCE_DEFS)
        .filter(|group| {
            let consumers: BTreeSet<usize> = group
                .iter()
                .flat_map(|&i| &defs[&dis[i]])
                .copied()
                .collect();
            consumers.len() >= min_consumers
        })
        .map(|mut group| {
            group.sort_unstable();
            group.into_iter().map(|i| dis[i]).collect()
        })
        .collect()
}

/// Files serving several disjoint audiences, reported as `:split_audience`. The score is a
/// file's count of [`audience_components`]; the locations one representative definition per
/// group, earliest line first, each labelled with who it serves. A file below
/// [`MIN_SPLIT_GROUPS`] is never reported but stays in the scored population. Only fewer
/// than [`MIN_AUDIENCE_UNITS`] units or fewer than [`MIN_SPLIT_CONSUMERS`] consumer files
/// leave a file out of it.
pub fn cluster_split_audience(
    files: &[FileDigest],
    table: &SymbolTable,
    linkage: &ResolvedLinkage,
    reading: &Reading,
) -> Ranked {
    let paths = file_paths(files);
    let mut scored = Vec::new();
    for (fi, f) in files.iter().enumerate() {
        if f.view().units().len() < MIN_AUDIENCE_UNITS {
            continue;
        }
        let defs = &linkage.consumers[fi];
        let audience: BTreeSet<usize> = defs.values().flatten().copied().collect();
        if audience.len() < MIN_SPLIT_CONSUMERS {
            continue;
        }
        let audience = FileAudience {
            path: paths[fi].as_str(),
            defs,
            table,
            paths: &paths,
        };
        let locations: Vec<Location> = audience_components(defs, table, 1)
            .iter()
            .map(|g| audience.location(g))
            .collect();
        scored.push(Scored {
            directives: &f.suppressions().directives,
            value: locations.len(),
            locations,
        });
    }
    scored_findings(
        relational::SPLIT_AUDIENCE,
        scored,
        reading,
        MIN_SPLIT_GROUPS,
    )
}
