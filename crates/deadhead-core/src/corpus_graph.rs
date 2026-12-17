//! The corpus unit graph. Each callable across the corpus is a node; a cross-file reference,
//! resolved through linkage against the corpus symbol table, is a weighted `edges` entry,
//! and a within-file binding link a `within_edges` entry. The graph every placement pass
//! reads: feature envy from where a unit's reference mass lands, neighbourhoods from the
//! communities the cross-file edges form, and connected components from the within-file
//! edges. Name-based and lexical throughout, never typed.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rayon::prelude::*;

use crate::community::communities;
use crate::digest::FileDigest;
use crate::graph_edges::{COHESION_UBIQUITY, binding_groups};
use crate::linkage::{CorpusDef, UnitReach, Visible};
use crate::namespaces::{NamespaceIndex, links_by_namespace};
use crate::resolution::{ResolvedLinkage, SymbolTable};

/// A definition referenced from more than this fraction of the units that can see it is
/// cross-cutting, infrastructure every concern reaches for rather than a placement pull, so
/// edges to it are dropped. The denominator is the definition's own reach, never the whole
/// corpus, so adding an unrelated module cannot reclassify it.
pub const CORPUS_UBIQUITY: f64 = 0.05;

/// The fewest referencing units that can make a definition cross-cutting, so a small corpus
/// never marks ordinary names as shared helpers.
pub const CORPUS_UBIQUITY_FLOOR: usize = 3;

/// One callable unit somewhere in the corpus: the index of its file, its index among that
/// file's units, its name, and its first line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CorpusUnit {
    pub file: usize,
    pub unit: usize,
    pub name: String,
    pub line: usize,
}

/// A node's neighbours and the undirected weight joining each.
pub type Adjacency = Vec<BTreeMap<usize, f64>>;

/// The corpus unit graph. `units` are the nodes, ordered by file then unit. `edges` holds
/// the directed cross-file reference weight between two units, and `within_edges` the
/// within-file binding links keyed `(lower, higher)`, each weighted by how many file-local
/// definitions both units reference. `file_mass` holds per source node the mass of the
/// distinct definitions it references in each target file, which carries mass to a target
/// even when the definition is a type or const outside any unit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CorpusGraph {
    pub units: Vec<CorpusUnit>,
    pub edges: BTreeMap<(usize, usize), f64>,
    pub within_edges: BTreeMap<(usize, usize), f64>,
    pub file_mass: BTreeMap<usize, BTreeMap<usize, f64>>,
}

impl CorpusGraph {
    /// The node of the `unit`-th unit of the `file`-th file, if it is callable.
    pub fn node(&self, file: usize, unit: usize) -> Option<usize> {
        self.units
            .binary_search_by_key(&(file, unit), |u| (u.file, u.unit))
            .ok()
    }

    /// The undirected neighbour weights over the units: a directed edge and its reverse fold
    /// into one weight. With `within`, the within-file binding links fold in too, the view
    /// `:scattered` and `:low_cohesion` read. No self-loop can arise: a cross-file edge joins
    /// units in different files, and a within edge two distinct members of one group.
    pub fn adjacency(&self, within: bool) -> Adjacency {
        let mut adj = vec![BTreeMap::new(); self.units.len()];
        fold_edges(&mut adj, self.edges.iter().map(|(&k, &w)| (k, w)));
        if within {
            fold_edges(&mut adj, self.within_edges.iter().map(|(&k, &w)| (k, w)));
        }
        adj
    }

    /// A community label per unit over the cross-file reading, [`communities`] of
    /// `adjacency(false)`: the module the references say each unit belongs to.
    pub fn communities(&self) -> Vec<usize> {
        communities(&self.adjacency(false))
    }
}

/// Folds weighted `edges` into `adj` undirected, each edge added to both endpoints. Give the
/// edges in key order, as a `BTreeMap` yields them, so the sums accumulate in corpus order.
pub fn fold_edges(adj: &mut Adjacency, edges: impl IntoIterator<Item = ((usize, usize), f64)>) {
    for ((a, b), w) in edges {
        *adj[a].entry(b).or_insert(0.0) += w;
        *adj[b].entry(a).or_insert(0.0) += w;
    }
}

/// The connected components of `nodes` over `adj`, found by flood fill, each listing its
/// nodes in visiting order. Only edges between two of `nodes` are followed, so restricting
/// the within view to one file's nodes drops its cross-file edges and counts the file's
/// independent concerns. Every node seeds its own component, so an isolated one stands alone.
pub fn components(adj: &Adjacency, nodes: &[usize]) -> Vec<Vec<usize>> {
    let inset: BTreeSet<usize> = nodes.iter().copied().collect();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &start in nodes {
        if !seen.insert(start) {
            continue;
        }
        let mut group = Vec::new();
        let mut stack = vec![start];
        while let Some(n) = stack.pop() {
            group.push(n);
            let unseen = adj[n]
                .keys()
                .filter(|&&j| inset.contains(&j) && seen.insert(j));
            stack.extend(unseen);
        }
        out.push(group);
    }
    out
}

/// The referencing-unit count above which a definition reachable from `reach` units reads
/// as cross-cutting.
fn ubiquity_threshold(reach: usize) -> usize {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a unit count is far below 2^52 and the ceiling is non-negative"
    )]
    let share = (CORPUS_UBIQUITY * reach as f64).ceil() as usize;
    CORPUS_UBIQUITY_FLOOR.max(share)
}

/// Per definition, the number of units that can reference it across the file boundary: the
/// population its reference breadth is measured against. A file's own definitions are
/// outside its `visible` map, so this counts the same population the cross-file references
/// draw from. `units` counts the translation-unit files, whose maps list only the names they
/// read or declare.
pub(crate) fn definition_reach(
    files: &[FileDigest],
    visible: &[Visible],
    units: &UnitReach,
    namespaces: &NamespaceIndex,
    defs: &[CorpusDef],
) -> Vec<usize> {
    let mut reach = units.reach.clone();
    for ((f, seen), &counted) in files.iter().zip(visible).zip(&units.files) {
        let count = f.index().units().len();
        if count == 0 || counted || links_by_namespace(f) {
            continue;
        }
        let distinct: BTreeSet<usize> = seen.values().flatten().copied().collect();
        for di in distinct {
            reach[di] += count;
        }
    }
    namespaces.add_reach(files, defs, visible, &mut reach);
    reach
}

/// Resolves every cross-file reference `linkage` admits into a weighted edge between units,
/// and records each file's within-file binding links. A reference matching `k` visible
/// definitions splits its weight `1/k`, so each reference contributes 1 however many
/// same-named definitions it could mean. An edge weighs every reference, so a call made
/// often binds two units tighter. `file_mass` weighs each (unit, definition) pair once,
/// with the largest share any reference gave it: a unit depends on a definition once
/// however often it names it. A reference in top-level code couples no unit and
/// is skipped. References to a cross-cutting definition, one reached by more than
/// [`CORPUS_UBIQUITY`] of the units that can see it, are dropped so a shared helper does not
/// pull a unit toward its file.
pub fn build_corpus_graph(
    files: &[FileDigest],
    table: &SymbolTable,
    linkage: &ResolvedLinkage,
) -> CorpusGraph {
    build_corpus_graph_within(files, table, linkage, COHESION_UBIQUITY)
}

/// [`build_corpus_graph`] with the within-file binding links dropping any binding more than
/// `within_ubiquity` of a file's units reference, where the scan uses [`COHESION_UBIQUITY`].
pub fn build_corpus_graph_within(
    files: &[FileDigest],
    table: &SymbolTable,
    linkage: &ResolvedLinkage,
    within_ubiquity: f64,
) -> CorpusGraph {
    let mut graph = CorpusGraph {
        units: corpus_units(files),
        ..CorpusGraph::default()
    };

    let mut resolved = Vec::new();
    let mut breadth: HashMap<usize, BTreeSet<usize>> = HashMap::new();
    for r in &linkage.references {
        let Some(src) = r.reference.unit.and_then(|u| graph.node(r.file, u)) else {
            continue;
        };
        resolved.push((src, &r.candidates));
        for &di in &r.candidates {
            breadth.entry(di).or_default().insert(src);
        }
    }
    let reach = &linkage.reach;
    let utility: BTreeSet<usize> = breadth
        .into_iter()
        .filter(|(di, srcs)| srcs.len() > ubiquity_threshold(reach[*di]))
        .map(|(di, _)| di)
        .collect();

    add_reference_weights(&mut graph, table, &resolved, &utility);

    graph.within_edges = within_binding_edges(files, &graph, within_ubiquity);
    graph
}

/// Adds each resolved reference `(source node, candidate definitions)` to `graph`'s edges
/// and file mass, the `cross_cutting` definitions left out.
fn add_reference_weights(
    graph: &mut CorpusGraph,
    table: &SymbolTable,
    resolved: &[(usize, &Vec<usize>)],
    cross_cutting: &BTreeSet<usize>,
) {
    let mut shares: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for &(src, candidates) in resolved {
        let keep: Vec<usize> = candidates
            .iter()
            .copied()
            .filter(|di| !cross_cutting.contains(di))
            .collect();
        #[allow(
            clippy::cast_precision_loss,
            reason = "a candidate count is far below 2^52"
        )]
        let weight = 1.0 / keep.len() as f64;
        for di in keep {
            let share = shares.entry((src, di)).or_insert(0.0);
            *share = share.max(weight);
            let d = &table.defs[di];
            if let Some(dst) = d.unit.and_then(|u| graph.node(d.file, u)) {
                *graph.edges.entry((src, dst)).or_insert(0.0) += weight;
            }
        }
    }
    for ((src, di), weight) in shares {
        *graph
            .file_mass
            .entry(src)
            .or_default()
            .entry(table.defs[di].file)
            .or_insert(0.0) += weight;
    }
}

/// The callable units across `files`, in file then unit order. `unit` stays the position in
/// the file's unit list, so it means what a definition's `unit` means.
fn corpus_units(files: &[FileDigest]) -> Vec<CorpusUnit> {
    let mut units = Vec::new();
    for (fi, f) in files.iter().enumerate() {
        let view = f.view();
        for (ui, u) in view.units().iter().enumerate() {
            if view.is_callable(u) {
                units.push(CorpusUnit {
                    file: fi,
                    unit: ui,
                    name: view.unit_name(u).to_owned(),
                    line: u.firstline(),
                });
            }
        }
    }
    units
}

/// Each file's binding groups joined as cliques over graph nodes, so an edge's weight is the
/// number of file-local definitions both its units reference. A language with no scopes
/// query carries none.
///
/// A clique rather than a star round one member: a star has to pick a hub, and the weight
/// it gives each spoke depends on which unit was picked. Counting each group once drops
/// reference multiplicity, since naming one helper three times is not three times the
/// coupling.
fn within_binding_edges(
    files: &[FileDigest],
    graph: &CorpusGraph,
    ubiquity: f64,
) -> BTreeMap<(usize, usize), f64> {
    let per_file: Vec<Vec<Vec<usize>>> = files
        .par_iter()
        .enumerate()
        .map(|(fi, f)| {
            if !f.has_scopes() {
                return Vec::new();
            }
            binding_groups(&f.view(), ubiquity)
                .into_iter()
                .map(|members| {
                    let mut nodes: Vec<usize> =
                        members.iter().filter_map(|&m| graph.node(fi, m)).collect();
                    nodes.sort_unstable();
                    nodes.dedup();
                    nodes
                })
                .collect()
        })
        .collect();
    let mut within = BTreeMap::new();
    for nodes in per_file.iter().flatten() {
        for (i, &a) in nodes.iter().enumerate() {
            for &b in &nodes[i + 1..] {
                *within.entry((a, b)).or_insert(0.0) += 1.0;
            }
        }
    }
    within
}
