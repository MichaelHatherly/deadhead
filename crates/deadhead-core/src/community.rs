//! Community detection over an undirected weighted graph: one level of modularity
//! optimisation (Louvain local moving), run on each connected component against that
//! component's own degree sum. The unit graph and the module graph both read their
//! neighbourhoods from it.

use std::collections::BTreeMap;

use crate::corpus_graph::{Adjacency, components};

/// A move must beat the current community's gain by more than this to count, so floating
/// noise between equal gains never moves a node and the lowest label wins a tie.
const GAIN_TOLERANCE: f64 = 1.0e-12;

/// A community label per node of `adj`, contiguous from 0 in first-seen node order. Nodes
/// that couple end up in one community; a node with no edge is its own.
///
/// Each connected component is optimised on its own, against its own degree sum. Modularity
/// weighs a move against the whole graph's mass, so on one global pass a component's
/// partition shifts as unrelated components are added: the resolution limit, which merges
/// real communities once the surrounding graph is large enough. A node's neighbourhood is
/// read as a placement verdict, so it has to follow from the code that couples to it.
pub fn communities(adj: &Adjacency) -> Vec<usize> {
    let n = adj.len();
    let degree: Vec<f64> = adj.iter().map(|nbrs| nbrs.values().sum()).collect();
    let mut louvain = Louvain {
        adj,
        comm: (0..n).collect(),
        total: degree.clone(),
        degree: &degree,
    };
    let all: Vec<usize> = (0..n).collect();
    for mut group in components(adj, &all) {
        group.sort_unstable();
        louvain.local_moving(&group);
    }
    relabel(&louvain.comm)
}

/// The optimiser's state over the whole graph. `total` carries each community's degree sum
/// and `comm` its labels, both indexed by node; a community never spans components, so
/// components optimised one after another never collide in them.
struct Louvain<'a> {
    adj: &'a Adjacency,
    degree: &'a [f64],
    comm: Vec<usize>,
    total: Vec<f64>,
}

impl Louvain<'_> {
    /// Louvain local moving over one connected component, `group` its nodes in ascending
    /// order. Candidate communities are tried in ascending label order and a move needs a
    /// strictly larger gain, so the result is fixed by the component's own shape.
    fn local_moving(&mut self, group: &[usize]) {
        let twom: f64 = group.iter().map(|&i| self.degree[i]).sum();
        if twom == 0.0 {
            return;
        }
        let mut improved = true;
        while improved {
            improved = false;
            for &i in group {
                let ci = self.comm[i];
                let ki = self.degree[i];
                self.total[ci] -= ki;
                let best = self.best_community(i, twom);
                self.total[best] += ki;
                if best != ci {
                    self.comm[i] = best;
                    improved = true;
                }
            }
        }
    }

    /// The community node `i` gains most by joining, its own unless another beats it by
    /// more than [`GAIN_TOLERANCE`]. `i`'s degree must already be out of its community's
    /// total.
    fn best_community(&self, i: usize, twom: f64) -> usize {
        let ci = self.comm[i];
        let ki = self.degree[i];
        let mut weight_to: BTreeMap<usize, f64> = BTreeMap::new();
        for (&j, &w) in &self.adj[i] {
            if j != i {
                *weight_to.entry(self.comm[j]).or_insert(0.0) += w;
            }
        }
        let mut best = ci;
        let mut best_gain = weight_to.get(&ci).copied().unwrap_or(0.0) - self.total[ci] * ki / twom;
        for (&c, &w) in &weight_to {
            let gain = w - self.total[c] * ki / twom;
            if gain > best_gain + GAIN_TOLERANCE {
                best = c;
                best_gain = gain;
            }
        }
        best
    }
}

/// Renumbers labels to a contiguous `0..k` in first-seen order, so the result does not
/// depend on the node ids the optimiser happened to settle on.
fn relabel(comm: &[usize]) -> Vec<usize> {
    let mut seen: BTreeMap<usize, usize> = BTreeMap::new();
    comm.iter()
        .map(|&c| {
            let next = seen.len();
            *seen.entry(c).or_insert(next)
        })
        .collect()
}
