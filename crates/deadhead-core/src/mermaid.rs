//! Mermaid diagram export. The graphs deadhead builds during a scan, the corpus coupling
//! graph, the dead-code reachability graph, the clone clusters, and the file and unit
//! reference graphs at two revisions, rendered as mermaid `flowchart` text. A renderer
//! takes the corpus rather than the findings: findings flatten a graph to location pairs,
//! so a structural diagram has to reach the graph itself. The rendering is name-based and
//! lexical like the rest, never typed.
//!
//! Every view iterates sorted keys or corpus order, so the text is the same at any thread
//! count. Node ids count from 1.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::analyze::{
    AnalyzeError, AnalyzeRequest, ConfigChoice, Digested, PreparedScan, digest_corpus, in_pool,
    resolve_pattern_dirs,
};
use crate::clones::{cluster_duplicates, cluster_near_duplicates, unit_digest};
use crate::config::Overrides;
use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::diff::{BaseCorpus, RepositoryError};
use crate::digest::FileDigest;
use crate::file_graph::{FileEdge, build_file_graph};
use crate::graph_edges::binding_reference_edges;
use crate::libraries::root_relative;
use crate::placement::{Misplaced, community_plurality, dominant, file_paths};
use crate::profile::GrammarSource;
use crate::report::Finding;
use crate::resolution::{corpus_symbols, resolve_linkage};
use crate::rules::relational;
use crate::scattered::Scattered;
use crate::scope::repo_relative;
use crate::unreferenced::{reach_graph, reachable};

/// Which of deadhead's graphs a diagram draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphKind {
    /// The corpus reference graph behind `:misplaced` and `:scattered`.
    Coupling,
    /// The dead-code graph behind `:unreferenced`.
    Reachability,
    /// The exact and near-miss duplicate clusters.
    Clones,
    /// The reference graph at the `base` revision against the working tree's, drawing only
    /// the edges whose weight moved.
    Change { base: String },
}

impl GraphKind {
    /// The graph the view `name` names, the change view against `base`. Every frontend reads
    /// a view through this, so each words a bad one the same way.
    pub fn from_view(name: &str, base: Option<String>) -> Result<Self, GraphViewError> {
        match (name, base) {
            ("coupling", _) => Ok(Self::Coupling),
            ("reachability", _) => Ok(Self::Reachability),
            ("clones", _) => Ok(Self::Clones),
            ("change", Some(base)) => Ok(Self::Change { base }),
            ("change", None) => Err(GraphViewError::NoBase),
            (other, _) => Err(GraphViewError::UnknownView(other.to_owned())),
        }
    }
}

/// Why a frontend's view name, base or granularity names no diagram.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum GraphViewError {
    #[error("unknown graph kind `{0}`: choose coupling, reachability, clones or change")]
    UnknownView(String),
    #[error("the change view needs a `base` git ref to compare against")]
    NoBase,
    #[error("unknown granularity `{0}`: choose file or unit")]
    UnknownGranularity(String),
}

/// What a node is: a file, with its units collapsed into it, or one unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Granularity {
    File,
    Unit,
}

impl Granularity {
    /// The granularity `name` names.
    pub fn from_name(name: &str) -> Result<Self, GraphViewError> {
        match name {
            "file" => Ok(Self::File),
            "unit" => Ok(Self::Unit),
            other => Err(GraphViewError::UnknownGranularity(other.to_owned())),
        }
    }
}

/// How much of the graph a diagram keeps. `Findings` keeps the flagged nodes and the
/// `context` hops of neighbours around them, drawn greyed; `All` keeps every node. `Auto`
/// is `Findings` at unit granularity, where the whole graph of a real corpus is too large to
/// read or render, and `All` at file granularity, where it is already legible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Auto,
    All,
    Findings,
}

impl Focus {
    /// `Auto` resolved for `granularity`; `All` and `Findings` as they are.
    #[must_use]
    pub fn resolve(self, granularity: Granularity) -> Self {
        match (self, granularity) {
            (Self::Auto, Granularity::Unit) => Self::Findings,
            (Self::Auto, Granularity::File) => Self::All,
            (focus, _) => focus,
        }
    }
}

/// One diagram: the scan that builds the corpus, which graph to draw, at what granularity,
/// and how much of it. The scan's own `base` is not read: a diagram is not scoped to a diff,
/// and the change view names its revision in [`GraphKind::Change`].
#[derive(Clone)]
pub struct GraphRequest<'a> {
    pub scan: AnalyzeRequest<'a>,
    pub kind: GraphKind,
    pub granularity: Granularity,
    pub focus: Focus,
    /// The neighbour radius kept around a finding when focusing: 0 keeps only the flagged
    /// nodes, 1 their immediate neighbours.
    pub context: usize,
}

/// Renders the requested graph over the scan's corpus as a mermaid `flowchart`.
///
/// Active findings overlay onto the diagram: misplaced and scattered nodes are classed and a
/// misplaced unit's suggested home drawn as a dashed edge; dead definitions and public roots
/// are classed. The clone view is already finding-only, so focus does not change it.
///
/// The change view answers a reviewer's first question on a large diff, whether an edit
/// stayed in one place or rewired the corpus. Only the edges whose weight moved are drawn,
/// with the state in the arrow: `==>` for an edge added or grown and `-.->` for one
/// weakened or gone. At file granularity an edge is the references crossing from one file
/// to another, labelled with the definition names it gained. At unit granularity it is one
/// file's own references, drawn from the unit that named a definition to the unit holding
/// it, so an edit that never left a file still shows. A unit is matched across revisions by
/// name, and by body digest where the name moved, so a rename reads as one node. The change
/// view needs the scan's repository; a change that rewired nothing draws a header alone.
pub fn mermaid(
    request: &GraphRequest<'_>,
    grammars: &(impl GrammarSource + Sync),
) -> Result<String, AnalyzeError> {
    in_pool(request.scan.threads, || render(request, grammars))
}

fn render(
    request: &GraphRequest<'_>,
    grammars: &impl GrammarSource,
) -> Result<String, AnalyzeError> {
    let scan = AnalyzeRequest {
        base: None,
        ..request.scan.clone()
    };
    let head = digest_corpus(&scan, grammars)?;
    draw(request, &scan, &scan.roots, &head, grammars)
}

/// [`mermaid`] over `files`, one digest per file of `scan` in its order, as a warm caller
/// holds them, rather than digesting the corpus afresh. `scopes` are the paths drawn, each at
/// or under one of the request's roots, and `scan` holds only the files under them. Runs on
/// the current rayon pool.
pub fn mermaid_digests(
    request: &GraphRequest<'_>,
    grammars: &impl GrammarSource,
    scan: PreparedScan,
    files: Vec<FileDigest>,
    scopes: &[PathBuf],
) -> Result<String, AnalyzeError> {
    assert_eq!(files.len(), scan.len(), "one digest per file of the scan");
    let request_scan = AnalyzeRequest {
        base: None,
        ..request.scan.clone()
    };
    let head = Digested { scan, files };
    draw(request, &request_scan, scopes, &head, grammars)
}

fn draw(
    request: &GraphRequest<'_>,
    scan: &AnalyzeRequest<'_>,
    scopes: &[PathBuf],
    head: &Digested,
    grammars: &impl GrammarSource,
) -> Result<String, AnalyzeError> {
    let cx = CorpusCx::new(&head.files, &head.scan.config, &head.scan.rules).with_roots(scopes);
    let (granularity, focus, context) = (request.granularity, request.focus, request.context);
    Ok(match &request.kind {
        GraphKind::Coupling => mermaid_coupling(&cx, granularity, focus, context),
        GraphKind::Reachability => mermaid_reachability(&cx, granularity, focus, context),
        GraphKind::Clones => mermaid_clones(&cx, granularity),
        GraphKind::Change { base } => {
            change_base(scan, scopes, head, base, grammars)?.draw(granularity, &head.files)
        }
    })
}

// --- mermaid text ---------------------------------------------------------------------

/// A label for inside a `["..."]` node: a double quote becomes the mermaid HTML entity and
/// a line break a space, so neither breaks the line.
pub fn mmd_label(s: &str) -> String {
    s.replace('"', "#quot;").replace(['\n', '\r'], " ")
}

/// A node `id["label"]`, the label escaped.
fn mmd_node(id: &str, label: &str) -> String {
    format!("{id}[\"{}\"]", mmd_label(label))
}

/// Mermaid's default `maxTextSize`: a renderer refuses a longer diagram unless raised.
pub const MERMAID_MAX_TEXT_SIZE: usize = 50_000;
/// Mermaid's default `maxEdges`: a renderer refuses a diagram with more links unless raised.
pub const MERMAID_MAX_EDGES: usize = 500;

/// A diagram's size in the two measures mermaid's default renderer limits read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderLoad {
    pub chars: usize,
    pub links: usize,
}

/// The size of `text`, a diagram this module drew, when it passes either of mermaid's
/// default limits, and `None` when a default renderer draws it.
pub fn render_load(text: &str) -> Option<RenderLoad> {
    let load = RenderLoad {
        chars: text.chars().count(),
        links: text.lines().filter(|l| is_link(l)).count(),
    };
    (load.chars > MERMAID_MAX_TEXT_SIZE || load.links > MERMAID_MAX_EDGES).then_some(load)
}

/// Whether `line` is a link `a <op> b`: every writer here puts one per line, its first
/// token a bare id and its second the operator, where a node line's id carries its label.
fn is_link(line: &str) -> bool {
    let mut tokens = line.split_whitespace();
    let (Some(from), Some(op)) = (tokens.next(), tokens.next()) else {
        return false;
    };
    !from.contains(['[', '(', '{']) && ["--", "-.", "=="].iter().any(|start| op.starts_with(start))
}

/// The diagram header: the `flowchart` declaration and one `classDef` per overlay style.
fn header(classes: &[(&str, &str)]) -> String {
    let mut out = String::from("flowchart LR\n");
    for (name, style) in classes {
        let _ = writeln!(out, "  classDef {name} {style};");
    }
    out
}

const COUPLING_CLASSES: [(&str, &str); 2] = [
    ("misplaced", "fill:#ffe0e0,stroke:#d33"),
    ("scattered", "fill:#ffe6f5,stroke:#a3a"),
];
const REACH_CLASSES: [(&str, &str); 2] = [
    ("root", "fill:#e0f5e0,stroke:#3a3"),
    ("dead", "fill:#eee,stroke:#999,stroke-dasharray:3 3"),
];
const CLONE_CLASSES: [(&str, &str); 2] = [
    ("exact", "fill:#e0ecff,stroke:#36c"),
    ("near", "fill:#fff3d6,stroke:#d90"),
];

/// The style for a node kept only as context around a finding, added to the header when
/// focusing so the eye separates the finding from its surroundings.
const CONTEXT_CLASS: (&str, &str) = ("context", "fill:#f4f4f4,stroke:#bbb");

/// A view's header, the context style appended when focusing.
fn view_header(base: &[(&str, &str)], focus: Focus) -> String {
    let mut classes = base.to_vec();
    if focus == Focus::Findings {
        classes.push(CONTEXT_CLASS);
    }
    header(&classes)
}

/// The last component of a path, or the path itself when it has none.
fn basename(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path)
}

/// `path` as a label shows it: below the scan root holding it, so two files sharing a
/// basename read apart, or its basename when the root is the file itself.
fn path_label(path: &str, roots: &[PathBuf]) -> String {
    match root_relative(Path::new(path), roots) {
        rel if rel.is_empty() => basename(path).to_owned(),
        rel => rel,
    }
}

/// A community's subgraph title: its number and the file most of its units sit in.
fn community_title(c: usize, plurality: &str, roots: &[PathBuf]) -> String {
    mmd_label(&format!(
        "community {} (mostly {})",
        c + 1,
        path_label(plurality, roots)
    ))
}

/// `s` with every character outside `[A-Za-z0-9]` replaced by `_`, a valid mermaid id.
fn slug(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// `base`, numbered from 2 when `used` already holds it, recorded in `used`.
fn unique_id(base: &str, used: &mut BTreeSet<String>) -> String {
    let mut id = base.to_owned();
    let mut k = 1;
    while used.contains(&id) {
        k += 1;
        id = format!("{base}_{k}");
    }
    used.insert(id.clone());
    id
}

/// A readable node id per file, its basename slugged, so `src/corpus.jl` reads as
/// `corpus_jl` in the edge lines. Two files with one basename are numbered in sorted order,
/// so the ids are stable.
fn file_ids<'f>(files: impl IntoIterator<Item = &'f str>) -> BTreeMap<String, String> {
    let sorted: BTreeSet<&str> = files.into_iter().collect();
    let mut used = BTreeSet::new();
    sorted
        .into_iter()
        .map(|f| (f.to_owned(), unique_id(&slug(basename(f)), &mut used)))
        .collect()
}

/// Each subgraph: its id, its title (already escaped), and its node lines.
fn emit_subgraphs(out: &mut String, subs: &[(String, String, Vec<String>)]) {
    for (id, title, lines) in subs {
        let _ = writeln!(out, "  subgraph {id}[\"{title}\"]");
        for line in lines {
            let _ = writeln!(out, "    {line}");
        }
        out.push_str("  end\n");
    }
}

/// `(subgraph id, subgraph title, node id, node label)` rows grouped into subgraphs, groups
/// in first-seen order.
fn emit_node_groups(out: &mut String, rows: Vec<(String, String, String, String)>) {
    let mut subs: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut slot: HashMap<String, usize> = HashMap::new();
    for (gid, title, nid, label) in rows {
        let i = *slot.entry(gid.clone()).or_insert_with(|| {
            subs.push((gid, title, Vec::new()));
            subs.len() - 1
        });
        subs[i].2.push(mmd_node(&nid, &label));
    }
    emit_subgraphs(out, &subs);
}

/// One node per kept file, sorted, each labelled by its path below `roots`.
fn file_nodes(
    out: &mut String,
    fids: &BTreeMap<String, String>,
    keep: &BTreeSet<String>,
    roots: &[PathBuf],
) {
    for (file, id) in fids {
        if keep.contains(file) {
            let _ = writeln!(out, "  {}", mmd_node(id, &path_label(file, roots)));
        }
    }
}

/// Classes each file in `files` that carries a node.
fn class_files<'a>(
    out: &mut String,
    fids: &BTreeMap<String, String>,
    files: impl IntoIterator<Item = &'a String>,
    class: &str,
) {
    for file in files {
        if let Some(id) = fids.get(file) {
            let _ = writeln!(out, "  class {id} {class}");
        }
    }
}

/// The undirected adjacency of directed edge pairs, self-loops dropped.
fn undirected<T: Ord + Clone>(pairs: impl IntoIterator<Item = (T, T)>) -> BTreeMap<T, Vec<T>> {
    let mut adj: BTreeMap<T, Vec<T>> = BTreeMap::new();
    for (a, b) in pairs {
        if a == b {
            continue;
        }
        adj.entry(a.clone()).or_default().push(b.clone());
        adj.entry(b).or_default().push(a);
    }
    adj
}

/// The flagged nodes grown by `hops` steps over `adj`: every node within `hops` of one.
fn neighbourhood<T: Ord + Clone>(
    flagged: &BTreeSet<T>,
    adj: &BTreeMap<T, Vec<T>>,
    hops: usize,
) -> BTreeSet<T> {
    let mut keep = flagged.clone();
    let mut frontier: Vec<T> = flagged.iter().cloned().collect();
    for _ in 0..hops {
        frontier = frontier
            .iter()
            .flat_map(|n| adj.get(n).into_iter().flatten())
            .filter(|&m| keep.insert(m.clone()))
            .cloned()
            .collect();
    }
    keep
}

/// How much of a view's graph a diagram keeps: the focus, resolved for the view's
/// granularity, and the hops of context kept around a finding.
#[derive(Clone, Copy)]
struct Lens {
    focus: Focus,
    context: usize,
}

impl Lens {
    fn focused(self) -> bool {
        self.focus == Focus::Findings
    }

    /// The nodes a diagram draws: under a findings focus, `flagged` grown by the context
    /// hops over the undirected edge `pairs`, and otherwise `all`.
    fn keep<T: Ord + Clone>(
        self,
        flagged: &BTreeSet<T>,
        pairs: impl IntoIterator<Item = (T, T)>,
        all: impl FnOnce() -> BTreeSet<T>,
    ) -> BTreeSet<T> {
        if self.focused() {
            neighbourhood(flagged, &undirected(pairs), self.context)
        } else {
            all()
        }
    }

    /// Classes each kept file that carries no finding as context. A no-op unless focusing.
    fn file_context(
        self,
        out: &mut String,
        fids: &BTreeMap<String, String>,
        keep: &BTreeSet<String>,
        flagged: &BTreeSet<String>,
    ) {
        if self.focused() {
            class_files(out, fids, keep.difference(flagged), "context");
        }
    }
}

/// A weight rounded to one decimal, as a float always prints: `1.0`, `0.3`.
fn decimal(w: f64) -> String {
    format!("{:?}", (w * 10.0).round_ties_even() / 10.0)
}

/// The active findings `pass` reports over `cx`.
fn active(pass: &dyn CorpusPass, cx: &CorpusCx<'_>) -> Vec<Finding> {
    pass.run(cx).into_iter().filter(|f| !f.suppressed).collect()
}

// --- coupling -------------------------------------------------------------------------

/// The corpus coupling graph: units (or files) as nodes, the cross-file reference edges
/// weighted, the communities as subgraphs, and misplaced and scattered findings overlaid.
pub fn mermaid_coupling(
    cx: &CorpusCx<'_>,
    granularity: Granularity,
    focus: Focus,
    context: usize,
) -> String {
    let lens = Lens {
        focus: focus.resolve(granularity),
        context,
    };
    let mut out = view_header(&COUPLING_CLASSES, lens.focus);
    let paths = file_paths(cx.files);
    match granularity {
        Granularity::Unit => coupling_unit(&mut out, cx, &paths, lens),
        Granularity::File => coupling_file(&mut out, cx, &paths, lens),
    }
    out
}

/// The set of files an active `:scattered` finding covers.
fn scattered_files(cx: &CorpusCx<'_>) -> BTreeSet<String> {
    active(&Scattered, cx)
        .into_iter()
        .flat_map(|f| f.locations.into_iter().map(|l| l.file))
        .collect()
}

/// The coupling findings over unit nodes: each misplaced unit with its suggested-home node
/// when the finding names one, and the units of scattered files.
struct UnitFlags {
    misplaced: Vec<(usize, Option<usize>)>,
    scattered: BTreeSet<usize>,
}

impl UnitFlags {
    fn new(cx: &CorpusCx<'_>, paths: &[String]) -> Self {
        let graph = cx.unit_graph();
        let node_at: HashMap<(&str, usize), usize> = graph
            .units
            .iter()
            .enumerate()
            .map(|(i, u)| ((paths[u.file].as_str(), u.line), i))
            .collect();
        let at = |l: &crate::report::Location| node_at.get(&(l.file.as_str(), l.line)).copied();
        let misplaced = active(&Misplaced, cx)
            .iter()
            .filter_map(|f| Some((at(f.locations.first()?)?, f.locations.get(1).and_then(at))))
            .collect();
        let sfiles = scattered_files(cx);
        let scattered = graph
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| sfiles.contains(&paths[u.file]))
            .map(|(i, _)| i)
            .collect();
        Self {
            misplaced,
            scattered,
        }
    }

    /// The nodes a focused view grows its neighbourhood from: every flagged unit and every
    /// suggested home.
    fn seed(&self) -> BTreeSet<usize> {
        let mut seed = self.scattered.clone();
        for &(n, m) in &self.misplaced {
            seed.insert(n);
            seed.extend(m);
        }
        seed
    }

    /// Classes the kept flagged units, draws each kept move, and under a findings focus
    /// classes every other kept unit as context.
    fn overlay(&self, out: &mut String, keep: &BTreeSet<usize>, focus: Focus) {
        for &(n, m) in &self.misplaced {
            if keep.contains(&n) {
                let _ = writeln!(out, "  class u{} misplaced", n + 1);
                if let Some(m) = m.filter(|m| keep.contains(m)) {
                    let _ = writeln!(out, "  u{} -.->|move| u{}", n + 1, m + 1);
                }
            }
        }
        for i in keep.intersection(&self.scattered) {
            let _ = writeln!(out, "  class u{} scattered", i + 1);
        }
        if focus == Focus::Findings {
            let flagged: BTreeSet<usize> = self
                .scattered
                .iter()
                .copied()
                .chain(self.misplaced.iter().map(|&(n, _)| n))
                .collect();
            for i in keep.difference(&flagged) {
                let _ = writeln!(out, "  class u{} context", i + 1);
            }
        }
    }
}

fn coupling_unit(out: &mut String, cx: &CorpusCx<'_>, paths: &[String], lens: Lens) {
    let graph = cx.unit_graph();
    let comm = cx.communities();
    let plur = community_plurality(graph, comm, |u| paths[u.file].as_str());
    let flags = UnitFlags::new(cx, paths);
    let keep = lens.keep(&flags.seed(), graph.edges.keys().copied(), || {
        (0..graph.units.len()).collect()
    });
    let rows = keep
        .iter()
        .map(|&i| {
            let c = comm[i];
            (
                format!("community_{}", c + 1),
                community_title(c, plur[c], cx.roots()),
                format!("u{}", i + 1),
                graph.units[i].name.clone(),
            )
        })
        .collect();
    emit_node_groups(out, rows);
    for (&(a, b), &w) in &graph.edges {
        if keep.contains(&a) && keep.contains(&b) {
            let _ = writeln!(out, "  u{} -->|{}| u{}", a + 1, decimal(w), b + 1);
        }
    }
    flags.overlay(out, &keep, lens.focus);
}

fn coupling_file(out: &mut String, cx: &CorpusCx<'_>, paths: &[String], lens: Lens) {
    let graph = cx.unit_graph();
    let comm = cx.communities();
    let plur = community_plurality(graph, comm, |u| paths[u.file].as_str());
    let fids = file_ids(graph.units.iter().map(|u| paths[u.file].as_str()));
    let agg = file_edges(graph, paths);
    let sfiles = scattered_files(cx);
    let pairs = agg.keys().map(|&(a, b)| (a.to_owned(), b.to_owned()));
    let keep = lens.keep(&sfiles, pairs, || fids.keys().cloned().collect());
    let mut by_comm: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for (file, c) in file_community(graph, comm, paths) {
        if keep.contains(file) {
            by_comm.entry(c).or_default().push(file);
        }
    }
    let subs: Vec<_> = by_comm
        .into_iter()
        .map(|(c, mut files)| {
            files.sort_unstable();
            let lines = files
                .iter()
                .map(|f| mmd_node(&fids[*f], &path_label(f, cx.roots())))
                .collect();
            (
                format!("community_{}", c + 1),
                community_title(c, plur[c], cx.roots()),
                lines,
            )
        })
        .collect();
    emit_subgraphs(out, &subs);
    for (&(a, b), &w) in &agg {
        if keep.contains(a) && keep.contains(b) {
            let _ = writeln!(out, "  {} -->|{}| {}", fids[a], decimal(w), fids[b]);
        }
    }
    class_files(out, &fids, &sfiles, "scattered");
    lens.file_context(out, &fids, &keep, &sfiles);
}

/// The unit graph's cross-file reference weight summed per pair of file paths.
fn file_edges<'p>(
    graph: &crate::corpus_graph::CorpusGraph,
    paths: &'p [String],
) -> BTreeMap<(&'p str, &'p str), f64> {
    let mut agg: BTreeMap<(&str, &str), f64> = BTreeMap::new();
    for (&(a, b), &w) in &graph.edges {
        let (fa, fb) = (graph.units[a].file, graph.units[b].file);
        if fa != fb {
            *agg.entry((&paths[fa], &paths[fb])).or_insert(0.0) += w;
        }
    }
    agg
}

/// The plurality community of each file's units, ties to the lower label: the module the
/// file mostly sits in.
fn file_community<'p>(
    graph: &crate::corpus_graph::CorpusGraph,
    comm: &[usize],
    paths: &'p [String],
) -> BTreeMap<&'p str, usize> {
    let mut counts: BTreeMap<&str, BTreeMap<usize, usize>> = BTreeMap::new();
    for (u, &c) in graph.units.iter().zip(comm) {
        *counts
            .entry(&paths[u.file])
            .or_default()
            .entry(c)
            .or_insert(0) += 1;
    }
    counts
        .into_iter()
        .filter_map(|(file, d)| Some((file, dominant(d.into_iter().map(|(c, n)| (c, c, n)))?)))
        .collect()
}

// --- reachability ---------------------------------------------------------------------

/// The dead-code reachability graph: definitions (or files) as nodes, the reference edges
/// directed, public roots and unreachable definitions classed.
pub fn mermaid_reachability(
    cx: &CorpusCx<'_>,
    granularity: Granularity,
    focus: Focus,
    context: usize,
) -> String {
    let lens = Lens {
        focus: focus.resolve(granularity),
        context,
    };
    let mut out = view_header(&REACH_CLASSES, lens.focus);
    let table = cx.symbols();
    let (adj, roots) = reach_graph(
        cx.files,
        table,
        cx.linkage(),
        cx.config.unreferenced_roots(),
    );
    let seen = reachable(&adj, &roots);
    let paths = file_paths(cx.files);
    let def_file: Vec<&str> = table.defs.iter().map(|d| paths[d.file].as_str()).collect();
    let reach = Reach {
        adj: &adj,
        roots: roots.into_iter().collect(),
        seen: &seen,
        def_file: &def_file,
    };
    match granularity {
        Granularity::Unit => reach_unit(&mut out, cx, &reach, lens),
        Granularity::File => reach_file(&mut out, &reach, lens, cx.roots()),
    }
    out
}

/// The reachability reading a view draws: the forward edges, the roots, which definitions
/// a root reaches, and each definition's file.
struct Reach<'r> {
    adj: &'r [Vec<usize>],
    roots: BTreeSet<usize>,
    seen: &'r [bool],
    def_file: &'r [&'r str],
}

impl Reach<'_> {
    fn pairs(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.adj
            .iter()
            .enumerate()
            .flat_map(|(i, out)| out.iter().map(move |&j| (i, j)))
    }
}

fn reach_unit(out: &mut String, cx: &CorpusCx<'_>, reach: &Reach<'_>, lens: Lens) {
    let table = cx.symbols();
    let dead: BTreeSet<usize> = (0..table.defs.len()).filter(|&i| !reach.seen[i]).collect();
    let keep = lens.keep(&dead, reach.pairs(), || (0..table.defs.len()).collect());
    let fids = file_ids(reach.def_file.iter().copied());
    let rows = keep
        .iter()
        .map(|&i| {
            let file = reach.def_file[i];
            (
                fids[file].clone(),
                mmd_label(&path_label(file, cx.roots())),
                format!("d{}", i + 1),
                table.defs[i].name.clone(),
            )
        })
        .collect();
    emit_node_groups(out, rows);
    let edges: BTreeSet<(usize, usize)> = reach
        .pairs()
        .filter(|&(i, j)| i != j && keep.contains(&i) && keep.contains(&j))
        .collect();
    for (i, j) in edges {
        let _ = writeln!(out, "  d{} --> d{}", i + 1, j + 1);
    }
    for &i in &keep {
        let class = if dead.contains(&i) {
            "dead"
        } else if reach.roots.contains(&i) {
            "root"
        } else if lens.focused() {
            "context"
        } else {
            continue;
        };
        let _ = writeln!(out, "  class d{} {class}", i + 1);
    }
}

fn reach_file(out: &mut String, reach: &Reach<'_>, lens: Lens, roots: &[PathBuf]) {
    let fids = file_ids(reach.def_file.iter().copied());
    let edges: BTreeSet<(String, String)> = reach
        .pairs()
        .map(|(i, j)| (reach.def_file[i], reach.def_file[j]))
        .filter(|(a, b)| a != b)
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .collect();
    let alive: BTreeSet<&str> = reach
        .def_file
        .iter()
        .zip(reach.seen)
        .filter(|&(_, &seen)| seen)
        .map(|(&f, _)| f)
        .collect();
    let dead: BTreeSet<String> = fids
        .keys()
        .filter(|f| !alive.contains(f.as_str()))
        .cloned()
        .collect();
    let keep = lens.keep(&dead, edges.iter().cloned(), || {
        fids.keys().cloned().collect()
    });
    file_nodes(out, &fids, &keep, roots);
    for (a, b) in &edges {
        if keep.contains(a) && keep.contains(b) {
            let _ = writeln!(out, "  {} --> {}", fids[a], fids[b]);
        }
    }
    class_files(out, &fids, &dead, "dead");
    lens.file_context(out, &fids, &keep, &dead);
}

// --- clones ---------------------------------------------------------------------------

/// The clone clusters: each cluster a subgraph of its members (or the files they span),
/// exact clones solid and near-misses dashed. Clusters appear in detection order, exact
/// first, unranked.
pub fn mermaid_clones(cx: &CorpusCx<'_>, granularity: Granularity) -> String {
    let mut out = header(&CLONE_CLASSES);
    let t = cx.config.clones();
    let mut clusters = cluster_duplicates(cx.files, t.min_size);
    clusters.extend(cluster_near_duplicates(cx.files, t.near(), cx.pairs()));
    clusters.retain(|f| !f.suppressed);
    match granularity {
        Granularity::Unit => clones_unit(&mut out, &clusters, cx.roots()),
        Granularity::File => clones_file(&mut out, &clusters, cx.roots()),
    }
    out
}

fn is_exact(f: &Finding) -> bool {
    f.metric == relational::DUPLICATE
}

fn clones_unit(out: &mut String, clusters: &[Finding], roots: &[PathBuf]) {
    let mut counter = 0;
    for (ci, cl) in clusters.iter().enumerate() {
        let exact = is_exact(cl);
        let kind = if exact { "duplicate" } else { "near-duplicate" };
        let _ = writeln!(
            out,
            "  subgraph clone_{}[\"{kind} ×{}\"]",
            ci + 1,
            cl.locations.len()
        );
        let mut ids = Vec::new();
        for loc in &cl.locations {
            counter += 1;
            let id = format!("c{counter}");
            let label = format!(
                "{} @ {}:{}",
                loc.unit,
                path_label(&loc.file, roots),
                loc.line
            );
            let _ = writeln!(out, "    {}", mmd_node(&id, &label));
            ids.push(id);
        }
        out.push_str("  end\n");
        let class = if exact { "exact" } else { "near" };
        for id in &ids {
            let _ = writeln!(out, "  class {id} {class}");
        }
        let link = if exact { "---" } else { "-.-" };
        for id in ids.iter().skip(1) {
            let _ = writeln!(out, "  {} {link} {id}", ids[0]);
        }
    }
}

fn clones_file(out: &mut String, clusters: &[Finding], roots: &[PathBuf]) {
    let fids = file_ids(
        clusters
            .iter()
            .flat_map(|cl| cl.locations.iter().map(|l| l.file.as_str())),
    );
    let all: BTreeSet<String> = fids.keys().cloned().collect();
    file_nodes(out, &fids, &all, roots);
    let mut edges: BTreeSet<(&str, &str, bool)> = BTreeSet::new();
    for cl in clusters {
        let spans: BTreeSet<&str> = cl.locations.iter().map(|l| l.file.as_str()).collect();
        let mut spans = spans.into_iter();
        if let Some(first) = spans.next() {
            edges.extend(spans.map(|other| (first, other, is_exact(cl))));
        }
    }
    for (a, b, exact) in edges {
        let link = if exact { "---" } else { "-.-" };
        let _ = writeln!(out, "  {} {link} {}", fids[a], fids[b]);
    }
}

// --- change ---------------------------------------------------------------------------

/// One file-to-file dependency's movement between two revisions of the corpus.
///
/// `base` and `head` are the edge's weight at each revision, either of them zero where the
/// edge did not exist. `names` holds the definitions the edge gained, so a thickened arrow
/// says what arrived on it. An edge that lost references names nothing: the definitions
/// behind the drop are gone from head, and naming them sends a reader to code that is not
/// there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeDelta {
    pub from: String,
    pub to: String,
    pub base: usize,
    pub head: usize,
    pub names: Vec<String>,
}

/// File-graph edges keyed by repo-relative endpoint paths: two revisions number their files
/// independently, so a path is the only key meaning the same thing in both.
pub type PathEdges = BTreeMap<(String, String), FileEdge>;

/// `path` resolved and made relative to `root`, `/`-separated; as given when it does not
/// resolve under `root`.
fn relative_to(path: &Path, root: &Path) -> String {
    dunce::canonicalize(path)
        .ok()
        .and_then(|p| repo_relative(&p, root))
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// The file graph over `files`, scanned from `roots`, its edges keyed by paths relative to
/// `root`.
pub fn edges_by_path(files: &[FileDigest], roots: &[PathBuf], root: &Path) -> PathEdges {
    let table = corpus_symbols(files);
    let graph = build_file_graph(files, &table, &resolve_linkage(files, &table, roots));
    let rels: Vec<String> = files.iter().map(|f| relative_to(f.path(), root)).collect();
    graph
        .edges
        .into_iter()
        .map(|((a, b), e)| ((rels[a].clone(), rels[b].clone()), e))
        .collect()
}

/// `edges` with each endpoint in `renames` spelled by the path it was renamed to, so a
/// rename alone leaves a revision's edges equal to the working tree's and reports nothing.
fn rename_paths(edges: PathEdges, renames: &BTreeMap<String, String>) -> PathEdges {
    let follow = |p: String| renames.get(&p).cloned().unwrap_or(p);
    edges
        .into_iter()
        .map(|((a, b), e)| ((follow(a), follow(b)), e))
        .collect()
}

/// The edges whose weight moved between two revisions, ordered by endpoint. An edge at the
/// same weight in both is dropped: drawing every edge is the coupling view, and the
/// question here is what the change did.
pub fn change_deltas(base: &PathEdges, head: &PathEdges) -> Vec<EdgeDelta> {
    let keys: BTreeSet<&(String, String)> = base.keys().chain(head.keys()).collect();
    keys.into_iter()
        .filter_map(|key| {
            let (b, h) = (base.get(key), head.get(key));
            let bw = b.map_or(0, |e| e.weight);
            let hw = h.map_or(0, |e| e.weight);
            if bw == hw {
                return None;
            }
            let before: BTreeSet<&String> = b.map_or_default(|e| e.names.iter().collect());
            let gained: BTreeSet<&String> =
                h.map_or_default(|e| e.names.iter().filter(|n| !before.contains(n)).collect());
            Some(EdgeDelta {
                from: key.0.clone(),
                to: key.1.clone(),
                base: bw,
                head: hw,
                names: gained.into_iter().cloned().collect(),
            })
        })
        .collect()
}

/// A weight for a label: whole numbers plain, a split reference's fraction to one decimal,
/// so "+1.5" is honest where "+2" would not be.
fn weight_label(x: f64) -> String {
    if x.fract() == 0.0 {
        format!("{x:.0}")
    } else {
        decimal(x)
    }
}

/// The arrow and label an edge's movement draws with. Mermaid styles a link by its ordinal
/// index, so drawing state in colour would make every emitter count its links; the arrow
/// shape carries it instead and survives being read without colour.
fn state_arrow(base: f64, head: f64, gained: &[String]) -> (&'static str, String) {
    if head == 0.0 {
        return ("-.->", "gone".to_owned());
    }
    if head < base {
        return ("-.->", format!("-{}", weight_label(base - head)));
    }
    let listed = gained.join(", ");
    let label = match (base == 0.0, listed.is_empty()) {
        (true, true) => "new".to_owned(),
        (true, false) => format!("new: {listed}"),
        (false, true) => format!("+{}", weight_label(head - base)),
        (false, false) => format!("+{} {listed}", weight_label(head - base)),
    };
    ("==>", label)
}

/// A renamed file's label: its path, then the name it had, given in full when the file
/// also changed directory, since the old basename alone would not say where it came from.
fn renamed_label(file: &str, old: &str) -> String {
    let was = if Path::new(file).parent() == Path::new(old).parent() {
        basename(old)
    } else {
        old
    };
    format!("{file} (was {was})")
}

/// The file-level change view: the edges that moved, drawn between their endpoint files.
/// `was` maps a renamed file's path to the path it had, and labels its node with both.
/// An untouched corpus draws a header and nothing else, the honest picture of a change that
/// rewired nothing.
#[allow(
    clippy::cast_precision_loss,
    reason = "a reference count is far below 2^52"
)]
pub fn change_file(deltas: &[EdgeDelta], was: &BTreeMap<String, String>) -> String {
    let mut out = header(&[]);
    let fids = file_ids(deltas.iter().flat_map(|d| [d.from.as_str(), d.to.as_str()]));
    for (file, id) in &fids {
        let label = match was.get(file) {
            Some(old) => renamed_label(file, old),
            None => file.clone(),
        };
        let _ = writeln!(out, "  {}", mmd_node(id, &label));
    }
    for d in deltas {
        let (arrow, label) = state_arrow(d.base as f64, d.head as f64, &d.names);
        let _ = writeln!(
            out,
            "  {} {arrow}|{}| {}",
            fids[&d.from],
            mmd_label(&label),
            fids[&d.to]
        );
    }
    out
}

/// The base side of the change view: the scan's roots checked out at the base revision,
/// the roots walked there, their digests, none when the checkout holds no file, the
/// repository root the head's paths are keyed against, and the head's drawn scopes, the
/// roots its corpus context reads.
struct ChangeBase<'r> {
    root: &'r Path,
    checkout: BaseCorpus,
    base_roots: Vec<PathBuf>,
    prior: Option<Digested>,
    head_roots: Vec<PathBuf>,
}

impl ChangeBase<'_> {
    /// The change view of the graph `head` digested against the graph at the base.
    fn draw(&self, granularity: Granularity, head: &[FileDigest]) -> String {
        let prior = self.prior.as_ref().map_or(&[][..], |d| d.files.as_slice());
        match granularity {
            Granularity::File => file_change(
                (prior, &self.base_roots),
                &self.checkout,
                (head, &self.head_roots),
                self.root,
            ),
            Granularity::Unit => unit_change(prior, &self.checkout, head, self.root),
        }
    }
}

/// The change view's base side over `scopes` at `base`. The base revision is read with the
/// head's resolved config and pattern directories, and walked from the scan's roots, so the
/// two sides differ only in their source.
fn change_base<'r>(
    scan: &AnalyzeRequest<'r>,
    scopes: &[PathBuf],
    head: &Digested,
    base: &str,
    grammars: &impl GrammarSource,
) -> Result<ChangeBase<'r>, AnalyzeError> {
    let repo = scan.repository.ok_or(AnalyzeError::NoRepository("base"))?;
    let checkout = repo.base_corpus(base, scopes, "base")?;
    let walked = if checkout.paths().is_empty() {
        Vec::new()
    } else {
        base_roots(&checkout, &scan.roots, repo.toplevel())?
    };
    let prior = if checkout.paths().is_empty() {
        None
    } else {
        let at_base = AnalyzeRequest {
            roots: walked.clone(),
            config: ConfigChoice::Given(head.scan.config.clone()),
            overrides: Overrides::default(),
            pattern_dirs: Some(resolve_pattern_dirs(scan, &head.scan.config)),
            repository: None,
            checkout: true,
            ..scan.clone()
        };
        Some(digest_corpus(&at_base, grammars)?)
    };
    Ok(ChangeBase {
        root: repo.toplevel(),
        checkout,
        base_roots: walked,
        prior,
        head_roots: scopes.to_vec(),
    })
}

/// The roots to walk `checkout` from: each of `walked`, the roots the head's scan walked, at
/// its place in the checkout when it holds one of the checkout's paths, and each checkout
/// path none holds. The checkout holds only the scoped paths, so a walk from the scan roots
/// reads them under the ignore patterns and `.gitattributes` the head's walk read.
fn base_roots(
    checkout: &BaseCorpus,
    walked: &[PathBuf],
    toplevel: &Path,
) -> Result<Vec<PathBuf>, AnalyzeError> {
    let mut placed = Vec::new();
    for root in walked {
        let real = dunce::canonicalize(root).map_err(RepositoryError::from)?;
        placed.extend(checkout.place(&real, toplevel));
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    for path in checkout.paths() {
        let holding: Vec<&PathBuf> = placed.iter().filter(|r| path.starts_with(r)).collect();
        let holding = if holding.is_empty() {
            vec![path]
        } else {
            holding
        };
        for root in holding {
            if !roots.contains(root) {
                roots.push(root.clone());
            }
        }
    }
    Ok(roots)
}

/// The file-level change view of `head` against `prior`, the base corpus's files, each
/// renamed file's prior edges keyed by the path it has now. Each side carries the roots its
/// scan walked.
fn file_change(
    (prior, prior_roots): (&[FileDigest], &[PathBuf]),
    checkout: &BaseCorpus,
    (head, head_roots): (&[FileDigest], &[PathBuf]),
    root: &Path,
) -> String {
    let renames = checkout.renames();
    let was = renames
        .iter()
        .map(|(from, to)| (to.clone(), from.clone()))
        .collect();
    let deltas = change_deltas(
        &rename_paths(edges_by_path(prior, prior_roots, checkout.root()), renames),
        &edges_by_path(head, head_roots, root),
    );
    change_file(&deltas, &was)
}

/// The unit-level change view of `head` against `prior`, the base corpus's files. A unit in
/// a renamed file keys by the path it has now, before units are matched by body, so a file
/// rename alone moves nothing.
fn unit_change(
    prior: &[FileDigest],
    checkout: &BaseCorpus,
    head: &[FileDigest],
    root: &Path,
) -> String {
    let moved = checkout.renames();
    let follow = |(file, name): UnitKey| (moved.get(&file).cloned().unwrap_or(file), name);
    let prior_digests = unit_digests(prior, checkout.root())
        .into_iter()
        .map(|(k, d)| (follow(k), d))
        .collect();
    let renames = unit_renames(&prior_digests, &unit_digests(head, root));
    let was = renames
        .iter()
        .map(|(from, to)| (to.clone(), from.1.clone()))
        .collect();
    let prior_edges = reference_edges_by_key(prior, checkout.root())
        .into_iter()
        .map(|((a, b), w)| ((follow(a), follow(b)), w))
        .collect();
    change_unit(
        &unit_deltas(
            &apply_renames(&prior_edges, &renames),
            &reference_edges_by_key(head, root),
        ),
        &was,
    )
}

// --- change, inside one file ----------------------------------------------------------

/// A unit's identity across two revisions: its repo-relative file and its name. Overloads
/// merge into one node, since a reader of a file thinks in function names.
pub type UnitKey = (String, String);

/// Within-file reference weights keyed by the units at each end.
pub type UnitEdges = BTreeMap<(UnitKey, UnitKey), f64>;

/// One within-file reference edge's movement between two revisions.
///
/// `from` is the unit that named a definition and `to` the unit holding it, both inside
/// `file`, and `base`/`head` how many times it was named at each revision, either zero where
/// the edge did not exist. The companion to [`EdgeDelta`] one granularity down: the file
/// graph goes quiet when an edit stays inside one file, and these are the edges it cannot
/// see.
#[derive(Clone, Debug, PartialEq)]
pub struct UnitDelta {
    pub file: String,
    pub from: String,
    pub to: String,
    pub base: f64,
    pub head: f64,
}

/// Each named unit's set of exact body digests. The digests let a rename read as a rename:
/// a name that vanished and a name that appeared with the same body are one unit. An
/// unnamed unit carries no identity across revisions, so it is no node here.
pub fn unit_digests(files: &[FileDigest], root: &Path) -> BTreeMap<UnitKey, BTreeSet<u64>> {
    let mut out: BTreeMap<UnitKey, BTreeSet<u64>> = BTreeMap::new();
    for f in files {
        let rel = relative_to(f.path(), root);
        let view = f.view();
        for unit in view.units() {
            let name = view.unit_name(unit);
            if !name.is_empty() {
                out.entry((rel.clone(), name.to_owned()))
                    .or_default()
                    .insert(unit_digest(f, unit));
            }
        }
    }
    out
}

/// Each file's directed within-file reference edges keyed by unit, overloads summed into
/// their shared name. An unnamed unit is not a node, and an edge whose ends share a name is
/// dropped, since the overloads merge into one node and the edge would be a self-loop.
#[allow(
    clippy::cast_precision_loss,
    reason = "a reference count is far below 2^52"
)]
pub fn reference_edges_by_key(files: &[FileDigest], root: &Path) -> UnitEdges {
    let mut out = UnitEdges::new();
    for f in files {
        let rel = relative_to(f.path(), root);
        let view = f.view();
        let names: Vec<&str> = view.units().iter().map(|u| view.unit_name(u)).collect();
        for ((a, b), w) in binding_reference_edges(&view) {
            if names[a].is_empty() || names[b].is_empty() || names[a] == names[b] {
                continue;
            }
            let key = (
                (rel.clone(), names[a].to_owned()),
                (rel.clone(), names[b].to_owned()),
            );
            *out.entry(key).or_insert(0.0) += w as f64;
        }
    }
    out
}

/// Base units matched to the head units they were renamed into. A name present on one side
/// only, whose body digest is shared with exactly one name present on the other side only
/// and in the same file, is that unit under a new name. The uniqueness test keeps this
/// honest both ways: two identical stubs renamed together offer no evidence about which
/// became which, so neither is claimed.
pub fn unit_renames(
    base: &BTreeMap<UnitKey, BTreeSet<u64>>,
    head: &BTreeMap<UnitKey, BTreeSet<u64>>,
) -> BTreeMap<UnitKey, UnitKey> {
    let gone: Vec<&UnitKey> = base.keys().filter(|k| !head.contains_key(*k)).collect();
    let born: Vec<&UnitKey> = head.keys().filter(|k| !base.contains_key(*k)).collect();
    let shares = |a: &BTreeSet<u64>, b: &BTreeSet<u64>| !a.is_disjoint(b);
    let mut out = BTreeMap::new();
    for &g in &gone {
        let hits: Vec<&UnitKey> = born
            .iter()
            .copied()
            .filter(|b| b.0 == g.0 && shares(&base[g], &head[*b]))
            .collect();
        let [hit] = hits[..] else { continue };
        let back = gone
            .iter()
            .filter(|x| x.0 == g.0 && shares(&base[**x], &head[hit]))
            .count();
        if back == 1 {
            out.insert(g.clone(), hit.clone());
        }
    }
    out
}

/// The base edges with every renamed endpoint spelled as its head name, so a rename alone
/// leaves the two edge sets equal and reports nothing.
pub fn apply_renames(edges: &UnitEdges, renames: &BTreeMap<UnitKey, UnitKey>) -> UnitEdges {
    let mut out = UnitEdges::new();
    for ((a, b), &w) in edges {
        let key = (
            renames.get(a).unwrap_or(a).clone(),
            renames.get(b).unwrap_or(b).clone(),
        );
        *out.entry(key).or_insert(0.0) += w;
    }
    out
}

/// The within-file edges whose weight moved, ordered by file and then endpoint.
#[allow(
    clippy::float_cmp,
    reason = "the weights are sums of whole reference counts, exact in f64"
)]
pub fn unit_deltas(base: &UnitEdges, head: &UnitEdges) -> Vec<UnitDelta> {
    let keys: BTreeSet<&(UnitKey, UnitKey)> = base.keys().chain(head.keys()).collect();
    keys.into_iter()
        .filter_map(|key| {
            let bw = base.get(key).copied().unwrap_or(0.0);
            let hw = head.get(key).copied().unwrap_or(0.0);
            (bw != hw).then(|| UnitDelta {
                file: key.0.0.clone(),
                from: key.0.1.clone(),
                to: key.1.1.clone(),
                base: bw,
                head: hw,
            })
        })
        .collect()
}

/// A mermaid id per unit key, the file's basename and the unit name slugged, numbered where
/// two keys slug alike so an id is never reused across files. Each id is recorded in `used`.
fn unit_ids(keys: &BTreeSet<UnitKey>, used: &mut BTreeSet<String>) -> BTreeMap<UnitKey, String> {
    keys.iter()
        .map(|k| {
            let id = unique_id(&slug(&format!("{}_{}", basename(&k.0), k.1)), used);
            (k.clone(), id)
        })
        .collect()
}

/// The within-file change view: one subgraph per file that moved, its units as nodes and
/// the reference edges that changed between them. Files whose units never moved are absent
/// rather than drawn empty. `was` names the unit a node was renamed from. The heaviest
/// mover comes first: a reviewer reads top to bottom and stops when attention runs out, so
/// the order decides what gets read.
pub fn change_unit(deltas: &[UnitDelta], was: &BTreeMap<UnitKey, String>) -> String {
    let mut out = header(&[]);
    let keys: BTreeSet<UnitKey> = deltas
        .iter()
        .flat_map(|d| {
            [
                (d.file.clone(), d.from.clone()),
                (d.file.clone(), d.to.clone()),
            ]
        })
        .collect();
    let mut used = BTreeSet::new();
    let ids = unit_ids(&keys, &mut used);
    let mut moved: BTreeMap<&str, usize> = BTreeMap::new();
    for d in deltas {
        *moved.entry(&d.file).or_insert(0) += 1;
    }
    let mut files: Vec<(&str, usize)> = moved.into_iter().collect();
    files.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let subs: Vec<_> = files
        .into_iter()
        .map(|(file, _)| {
            let lines = keys
                .iter()
                .filter(|k| k.0 == file)
                .map(|k| {
                    let label = match was.get(k) {
                        Some(old) => format!("{} (was {old})", k.1),
                        None => k.1.clone(),
                    };
                    mmd_node(&ids[k], &label)
                })
                .collect();
            (unique_id(&slug(file), &mut used), mmd_label(file), lines)
        })
        .collect();
    emit_subgraphs(&mut out, &subs);
    for d in deltas {
        let (arrow, label) = state_arrow(d.base, d.head, &[]);
        let from = &ids[&(d.file.clone(), d.from.clone())];
        let to = &ids[&(d.file.clone(), d.to.clone())];
        let _ = writeln!(out, "  {from} {arrow}|{}| {to}", mmd_label(&label));
    }
    out
}
