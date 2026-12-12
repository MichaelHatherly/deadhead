//! Dependency cycles in the corpus file graph, reported as the edges that break them.
//!
//! Cycle membership describes most of a real codebase (Melton and Tempero found around 45%
//! of studied Java applications carrying a cycle of 100 or more classes), so it names no
//! edit and would make the gate unsatisfiable. What a finding names instead is the small set
//! of edges whose removal makes the component acyclic. Tarjan finds the cycles; the
//! Eades-Lin-Smyth heuristic, weighted by reference count, picks the edges, leaving the
//! light dependencies pointing backwards: cutting three single-reference edges beats
//! cutting one carrying two hundred. Structure only, over the lexical file graph.

use std::collections::{BTreeMap, HashMap};

use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::digest::FileDigest;
use crate::file_graph::FileGraph;
use crate::placement::{Reading, file_paths, label_path};
use crate::report::{Finding, Location};
use crate::rules::relational;
use crate::scoring::{Ranked, Scored, scored_findings};
use crate::suppress::is_suppressed;

/// The most locations one cycle finding carries. Past this a feedback set has stopped
/// describing an edit, and the finding switches to naming the tangle.
pub const CYCLE_LOCATIONS_MAX: usize = 6;

/// The corpus needs this many cyclic components before the size percentile means anything;
/// under it only the absolute band fires, so one two-file cycle is not the hundredth
/// percentile of a corpus of one.
pub const MIN_CYCLE_COMPONENTS: usize = 5;

/// The `:dependency_cycle` pass, on by default.
pub struct DependencyCycle;

impl CorpusPass for DependencyCycle {
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        let reading = cx.reading(
            cx.config.relational().dependency_cycle,
            MIN_CYCLE_COMPONENTS,
        );
        cx.keep_withheld(cluster_dependency_cycles(
            cx.files,
            cx.file_graph(),
            &reading,
        ))
    }
}

/// Files caught in a dependency cycle, reported as `:dependency_cycle` through the edges
/// that break it. Each strongly connected component of two or more files is one finding,
/// scored by its size against `reading.band` and the percentile over every cyclic
/// component, withheld under `reading.min_files` components or when the sizes tie or crowd
/// at the cut.
///
/// The locations are the feedback arc set Eades-Lin-Smyth proposes, lightest cut first,
/// each at the import admitting the edge and labelled `cut -> <target>` relative to the
/// source file's directory, so the label reads the same in a ratchet's base checkout. The
/// heuristic bounds the set's size; it never claims a minimum. A set past
/// [`CYCLE_LOCATIONS_MAX`] names no bounded edit, so the finding names the component's
/// busiest members instead, each labelled `tangled: <n> cuts`.
///
/// A directive at any location accepts the finding. The cycle is one structure, and which
/// members the locations name moves with edits elsewhere in it, so no one site is stable.
pub fn cluster_dependency_cycles(
    files: &[FileDigest],
    fg: &FileGraph,
    reading: &Reading,
) -> Ranked {
    let paths = file_paths(files);
    // Every tie-break below reads files in path order, never the order the corpus walk found
    // them in, so the proposed cuts depend on the paths alone.
    let rank = path_ranks(&paths);
    let mut order: Vec<(usize, usize)> = fg.edges.keys().copied().collect();
    order.sort_by_key(|&(s, d)| (rank[s], rank[d]));
    let comps: Vec<Vec<usize>> = strong_components(&successors(fg.len(), &order))
        .into_iter()
        .filter(|c| c.len() >= 2)
        .map(|mut c| {
            c.sort_by_key(|&node| rank[node]);
            c
        })
        .collect();
    if comps.is_empty() {
        return Ranked::default();
    }
    let scored = comps
        .iter()
        .map(|members| Scored {
            directives: &[],
            value: members.len(),
            locations: cycle_locations(fg, &paths, members, &order),
        })
        .collect();
    let mut ranked = scored_findings(
        relational::DEPENDENCY_CYCLE,
        scored,
        reading.band,
        reading.cut,
        reading.min_files,
        0,
    );
    mark_suppressed(&mut ranked.findings, files, &paths);
    ranked
}

/// Each file's position when the files are sorted by path.
fn path_ranks(paths: &[String]) -> Vec<usize> {
    let mut by_path: Vec<usize> = (0..paths.len()).collect();
    by_path.sort_by(|&a, &b| paths[a].cmp(&paths[b]));
    let mut rank = vec![0; paths.len()];
    for (r, &node) in by_path.iter().enumerate() {
        rank[node] = r;
    }
    rank
}

/// Marks each finding a directive at any of its locations accepts.
fn mark_suppressed(findings: &mut [Finding], files: &[FileDigest], paths: &[String]) {
    let node_of: HashMap<&str, usize> = paths
        .iter()
        .enumerate()
        .map(|(node, p)| (p.as_str(), node))
        .collect();
    for f in findings {
        f.suppressed = f.locations.iter().any(|l| {
            let directives = &files[node_of[l.file.as_str()]].suppressions().directives;
            is_suppressed(directives, l.line, relational::DEPENDENCY_CYCLE)
        });
    }
}

/// The successor list of each of `n` nodes, in edge order.
fn successors(n: usize, order: &[(usize, usize)]) -> Vec<Vec<usize>> {
    let mut adj = vec![Vec::new(); n];
    for &(src, dst) in order {
        adj[src].push(dst);
    }
    adj
}

/// Tarjan's running state: discovery index and low-link per node (0 meaning unvisited),
/// the component stack, and the components closed so far.
struct Tarjan {
    index: Vec<usize>,
    low: Vec<usize>,
    on_stack: Vec<bool>,
    stack: Vec<usize>,
    next: usize,
    components: Vec<Vec<usize>>,
}

impl Tarjan {
    fn enter(&mut self, v: usize) {
        self.next += 1;
        self.index[v] = self.next;
        self.low[v] = self.next;
        self.stack.push(v);
        self.on_stack[v] = true;
    }

    /// The component rooted at `v`, sorted.
    fn pop_component(&mut self, v: usize) -> Vec<usize> {
        let mut comp = Vec::new();
        while let Some(w) = self.stack.pop() {
            self.on_stack[w] = false;
            comp.push(w);
            if w == v {
                break;
            }
        }
        comp.sort_unstable();
        comp
    }

    fn lower(&mut self, v: usize, to: usize) {
        self.low[v] = self.low[v].min(to);
    }

    /// The depth-first walk from `root` on an explicit frame stack: the depth is the corpus
    /// file count, which would overflow the call stack on a large repo. A child's low-link
    /// reaches its parent as the child's frame pops, before the parent reads its next
    /// successor, so components close in the recursive order.
    fn visit(&mut self, adj: &[Vec<usize>], root: usize) {
        let mut frames = vec![(root, 0)];
        self.enter(root);
        while let Some(&(v, i)) = frames.last() {
            if let Some(&w) = adj[v].get(i) {
                let top = frames.len() - 1;
                frames[top].1 += 1;
                if self.index[w] == 0 {
                    self.enter(w);
                    frames.push((w, 0));
                } else if self.on_stack[w] {
                    self.lower(v, self.index[w]);
                }
            } else {
                frames.pop();
                if self.low[v] == self.index[v] {
                    let comp = self.pop_component(v);
                    self.components.push(comp);
                }
                if let Some(&(p, _)) = frames.last() {
                    self.lower(p, self.low[v]);
                }
            }
        }
    }
}

/// The strongly connected components of `adj`, each sorted, in the order Tarjan closes
/// them. A component of one node is a file in no cycle.
pub fn strong_components(adj: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let n = adj.len();
    let mut st = Tarjan {
        index: vec![0; n],
        low: vec![0; n],
        on_stack: vec![false; n],
        stack: Vec::new(),
        next: 0,
        components: Vec::new(),
    };
    for v in 0..n {
        if st.index[v] == 0 {
            st.visit(adj, v);
        }
    }
    st.components
}

/// One cyclic component as a graph of its own, in local indices. `members` maps each back
/// to its file node, `incident` lists each vertex's edges both ways as `(neighbour, weight,
/// outgoing)`, and `weight` holds each internal edge's reference count.
struct CycleSub<'a> {
    members: &'a [usize],
    incident: Vec<Vec<(usize, usize, bool)>>,
    weight: BTreeMap<(usize, usize), usize>,
}

/// The subgraph `members` induces in `fg`; edges leaving the component are dropped.
fn induced_subgraph<'a>(
    fg: &FileGraph,
    members: &'a [usize],
    order: &[(usize, usize)],
) -> CycleSub<'a> {
    let local: BTreeMap<usize, usize> = members.iter().enumerate().map(|(i, &g)| (g, i)).collect();
    let mut sub = CycleSub {
        members,
        incident: vec![Vec::new(); members.len()],
        weight: BTreeMap::new(),
    };
    for &(src, dst) in order {
        let (Some(&s), Some(&d)) = (local.get(&src), local.get(&dst)) else {
            continue;
        };
        let w = fg.edges[&(src, dst)].weight;
        sub.incident[s].push((d, w, true));
        sub.incident[d].push((s, w, false));
        sub.weight.insert((s, d), w);
    }
    sub
}

/// Which end of the arrangement a placed vertex goes to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// The next vertex Eades-Lin-Smyth places and its end. A sink goes right and a source left,
/// since neither can carry a backward edge. Absent both, the vertex whose weighted
/// out-degree most exceeds its in-degree goes left, sending its heavy references forward;
/// ties take the lower index.
#[allow(
    clippy::cast_possible_wrap,
    reason = "a weighted degree is a reference count far below isize::MAX"
)]
fn next_vertex(alive: &[bool], outw: &[usize], inw: &[usize]) -> (usize, Side) {
    let live = || (0..alive.len()).filter(|&v| alive[v]);
    if let Some(sink) = live().find(|&v| outw[v] == 0) {
        return (sink, Side::Right);
    }
    if let Some(source) = live().find(|&v| inw[v] == 0) {
        return (source, Side::Left);
    }
    let mut best = (0, isize::MIN);
    for v in live() {
        let delta = outw[v] as isize - inw[v] as isize;
        if delta > best.1 {
            best = (v, delta);
        }
    }
    (best.0, Side::Left)
}

/// The position each vertex takes in the Eades-Lin-Smyth linear arrangement of `sub`,
/// peeling one vertex at a time onto either end and updating what remains.
fn linear_arrangement(sub: &CycleSub<'_>) -> Vec<usize> {
    let k = sub.members.len();
    let mut outw = vec![0; k];
    let mut inw = vec![0; k];
    for (&(s, d), &w) in &sub.weight {
        outw[s] += w;
        inw[d] += w;
    }
    let mut alive = vec![true; k];
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for _ in 0..k {
        let (v, side) = next_vertex(&alive, &outw, &inw);
        alive[v] = false;
        if side == Side::Left {
            left.push(v);
        } else {
            right.push(v);
        }
        for &(u, w, outgoing) in &sub.incident[v] {
            if !alive[u] {
                continue;
            }
            if outgoing {
                inw[u] -= w;
            } else {
                outw[u] -= w;
            }
        }
    }
    let mut pos = vec![0; k];
    for (i, v) in left.into_iter().chain(right.into_iter().rev()).enumerate() {
        pos[v] = i;
    }
    pos
}

/// The edges pointing backwards in the arrangement, whose removal leaves the component
/// acyclic: a heuristic's bounded set, never a claimed minimum. Lightest first.
fn feedback_arcs(sub: &CycleSub<'_>) -> Vec<(usize, usize)> {
    let pos = linear_arrangement(sub);
    let mut arcs: Vec<(usize, usize)> = sub
        .weight
        .keys()
        .filter(|&&(s, d)| pos[s] > pos[d])
        .copied()
        .collect();
    arcs.sort_by_key(|e| (sub.weight[e], *e));
    arcs
}

/// The site of one proposed cut: the import admitting the edge, else the source file's
/// representative line, labelled with the target relative to the source's directory.
fn cut_location(
    fg: &FileGraph,
    paths: &[String],
    sub: &CycleSub<'_>,
    arc: (usize, usize),
) -> Location {
    let (src, dst) = (sub.members[arc.0], sub.members[arc.1]);
    let edge = &fg.edges[&(src, dst)];
    let line = edge.declared.first().map_or(fg.first_line[src], |l| l.line);
    let target = label_path(&paths[dst], &paths[src]);
    Location::new(paths[src].as_str(), line, format!("cut -> {target}"))
}

/// A component no bounded edit untangles: its members carrying the most edges inside it,
/// heaviest coupling then path breaking a tie, capped, each labelled with the cut count the
/// locations stopped naming.
fn tangle_locations(
    fg: &FileGraph,
    paths: &[String],
    sub: &CycleSub<'_>,
    cuts: usize,
) -> Vec<Location> {
    let k = sub.members.len();
    let mut weight_at = vec![0; k];
    for (&(s, d), &w) in &sub.weight {
        weight_at[s] += w;
        weight_at[d] += w;
    }
    let mut ranked: Vec<usize> = (0..k).collect();
    ranked.sort_by(|&a, &b| {
        let key = |v: usize| {
            (
                std::cmp::Reverse(sub.incident[v].len()),
                std::cmp::Reverse(weight_at[v]),
                &paths[sub.members[v]],
            )
        };
        key(a).cmp(&key(b))
    });
    ranked.truncate(CYCLE_LOCATIONS_MAX);
    let label = format!("tangled: {cuts} cuts");
    ranked
        .iter()
        .map(|&v| {
            let node = sub.members[v];
            Location::new(paths[node].as_str(), fg.first_line[node], label.as_str())
        })
        .collect()
}

/// One component's locations: the cuts when the feedback
/// set fits [`CYCLE_LOCATIONS_MAX`], the tangle's busiest members when it does not. A
/// component of two or more files holds a cycle, so the set is never empty.
fn cycle_locations(
    fg: &FileGraph,
    paths: &[String],
    members: &[usize],
    order: &[(usize, usize)],
) -> Vec<Location> {
    let sub = induced_subgraph(fg, members, order);
    let arcs = feedback_arcs(&sub);
    if arcs.len() > CYCLE_LOCATIONS_MAX {
        return tangle_locations(fg, paths, &sub, arcs.len());
    }
    arcs.iter()
        .map(|&arc| cut_location(fg, paths, &sub, arc))
        .collect()
}
