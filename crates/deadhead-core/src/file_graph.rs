//! The corpus file graph, the file-level companion to the unit graph in
//! [`crate::corpus_graph`]. Nodes are corpus files, indexed as the files the graph was built
//! from; a directed edge records that one file's code references definitions in another,
//! weighted by how many references cross it and carrying the evidence a finding needs to
//! name an edit: the definition names behind the edge and the import statements admitting
//! it.
//!
//! It reads the same resolution as the unit graph but keeps the references the unit graph
//! drops as cross-cutting. A file every other file reaches for is what an architecture
//! question is after, so the two graphs stay separate constructors rather than one growing
//! a mode flag.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rayon::prelude::*;

use crate::community::communities;
use crate::corpus_graph::fold_edges;
use crate::digest::FileDigest;
use crate::linkage::{CorpusPaths, LinkageFlag, linkage, posix_dirname, resolved_targets};
use crate::query_index::Unit;
use crate::report::Location;
use crate::resolution::{ResolvedLinkage, SymbolTable};

/// The most definition names one edge carries as evidence. A hot edge can name hundreds,
/// so the heaviest few stand for it and [`FileEdge::name_count`] keeps the true number.
pub const EDGE_NAMES_MAX: usize = 8;

/// One directed file-to-file dependency and the evidence for it.
///
/// - `weight`: how many resolved references cross the edge.
/// - `names`: the distinct definition names referenced, sorted, at most [`EDGE_NAMES_MAX`]
///   of them, the heaviest past that cap.
/// - `name_count`: how many distinct names the edge really carries.
/// - `declared`: the import or include statements admitting the edge, in line order. Empty
///   for a language whose linkage declares no statement for the dependency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEdge {
    pub weight: usize,
    pub names: Vec<String>,
    pub name_count: usize,
    pub declared: Vec<Location>,
}

/// A [`FileGraph`] contracted by directory, the level the rules that read directories work
/// at. `groups` holds the sorted directory paths, `members` the file nodes each holds in
/// corpus order, and `edges` the summed weight of every file edge crossing from one group to
/// another. An edge inside one group is dropped: a directory depending on itself says
/// nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleGraph {
    pub groups: Vec<String>,
    pub members: Vec<Vec<usize>>,
    pub edges: BTreeMap<(usize, usize), usize>,
}

impl ModuleGraph {
    /// The node of the directory `group`.
    pub fn index(&self, group: &str) -> Option<usize> {
        self.groups.binary_search_by(|g| g.as_str().cmp(group)).ok()
    }

    /// A community label per directory, [`communities`] over the undirected reading of the
    /// contracted edges: directories that couple heavily land in one community.
    #[allow(
        clippy::cast_precision_loss,
        reason = "a reference count is far below 2^52"
    )]
    pub fn communities(&self) -> Vec<usize> {
        let mut adj = vec![BTreeMap::new(); self.groups.len()];
        fold_edges(&mut adj, self.edges.iter().map(|(&k, &w)| (k, w as f64)));
        communities(&adj)
    }
}

/// The corpus as files depending on files. Every corpus file is a node, one with no units
/// and one with no edges included: a file nothing references is a real observation and a
/// denominator every corpus-relative score reads. `edges` maps a `(source, target)` file
/// pair to its [`FileEdge`], `first_line` gives each file a representative line, and
/// `modules` is the contraction by directory every directory-level rule reads, held here so
/// those rules agree on what a module is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileGraph {
    pub edges: BTreeMap<(usize, usize), FileEdge>,
    pub first_line: Vec<usize>,
    pub modules: ModuleGraph,
}

impl FileGraph {
    /// The number of file nodes.
    pub fn len(&self) -> usize {
        self.first_line.len()
    }

    pub fn is_empty(&self) -> bool {
        self.first_line.is_empty()
    }
}

/// The file dependency graph over `files`. Every cross-file reference `linkage` admits adds
/// to the edge from its file to the file it names, top-level code included, and a reference
/// matching `k` visible definitions splits `1/k` across them; the split rounds once, when
/// the edge is finalised. No cross-cutting definition is dropped and no self-edge drawn.
/// A corpus of one file carries no edge, so it stops before the reference walk.
pub fn build_file_graph(
    files: &[FileDigest],
    table: &SymbolTable,
    linkage: &ResolvedLinkage,
) -> FileGraph {
    let first_line = files
        .iter()
        .map(|f| f.index().units().first().map_or(1, Unit::firstline))
        .collect();
    if files.len() < 2 {
        return FileGraph {
            first_line,
            modules: module_graph(files, &linkage.corpus, &BTreeMap::new()),
            ..FileGraph::default()
        };
    }

    let EdgeMass {
        total: mass,
        by_name: names,
    } = cross_file_mass(table, linkage);

    let mut declared = declared_edges(files, &linkage.corpus);
    let edges: BTreeMap<(usize, usize), FileEdge> = mass
        .into_iter()
        .map(|(key, m)| {
            let byname = &names[&key];
            let mut sites = declared.remove(&key).unwrap_or_default();
            sites.sort_by_key(|l| l.line);
            let edge = FileEdge {
                weight: edge_weight(m),
                names: top_names(byname),
                name_count: byname.len(),
                declared: sites,
            };
            (key, edge)
        })
        .collect();
    let modules = module_graph(files, &linkage.corpus, &edges);
    FileGraph {
        edges,
        first_line,
        modules,
    }
}

/// The reference mass of each cross-file edge `(source, target)`, and its split per name the
/// source references in the target.
struct EdgeMass<'t> {
    total: BTreeMap<(usize, usize), f64>,
    by_name: HashMap<(usize, usize), BTreeMap<&'t str, f64>>,
}

/// The [`EdgeMass`] of every cross-file reference `linkage` admits.
fn cross_file_mass<'t>(table: &'t SymbolTable, linkage: &ResolvedLinkage) -> EdgeMass<'t> {
    let mut mass: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    let mut names: HashMap<(usize, usize), BTreeMap<&str, f64>> = HashMap::new();
    for r in &linkage.references {
        let share = r.share();
        for &di in &r.candidates {
            let d = &table.defs[di];
            if d.file == r.file {
                continue;
            }
            let key = (r.file, d.file);
            *mass.entry(key).or_insert(0.0) += share;
            *names
                .entry(key)
                .or_default()
                .entry(d.name.as_str())
                .or_insert(0.0) += share;
        }
    }
    EdgeMass {
        total: mass,
        by_name: names,
    }
}

/// The reference count of an edge whose split references sum to `mass`, rounded half to
/// even. An edge exists only because a reference built it, so the count floors at one.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "mass is a positive reference count far below 2^52"
)]
fn edge_weight(mass: f64) -> usize {
    (mass.round_ties_even() as usize).max(1)
}

/// The names standing for one edge: the heaviest [`EDGE_NAMES_MAX`], ties broken by name,
/// returned sorted.
fn top_names(byname: &BTreeMap<&str, f64>) -> Vec<String> {
    let mut ranked: Vec<(&str, f64)> = byname.iter().map(|(&n, &w)| (n, w)).collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    ranked.truncate(EDGE_NAMES_MAX);
    let mut out: Vec<String> = ranked.into_iter().map(|(n, _)| n.to_owned()).collect();
    out.sort();
    out
}

/// The declared import and include statements per file edge: each corpus file a statement
/// resolves to, recorded at the statement's location. A statement resolving to no corpus
/// file records nothing, and one admitting an edge no reference crosses attaches to
/// nothing, since an edge is a reference, never a declaration. Per-file resolution fans
/// out; the fold runs in corpus order, so each edge's sites are the same at any thread
/// count.
fn declared_edges(
    files: &[FileDigest],
    corpus: &CorpusPaths,
) -> HashMap<(usize, usize), Vec<Location>> {
    let per_file: Vec<Vec<(usize, usize)>> = files
        .par_iter()
        .map(|f| resolved_targets(f, corpus))
        .collect();
    let mut out: HashMap<(usize, usize), Vec<Location>> = HashMap::new();
    for (src, targets) in per_file.into_iter().enumerate() {
        let file = files[src].path().to_string_lossy();
        for (dst, line) in targets {
            if dst != src {
                out.entry((src, dst))
                    .or_default()
                    .push(Location::new(file.as_ref(), line, ""));
            }
        }
    }
    out
}

/// `path` without its extension, where `file`'s language makes it the root of that directory.
fn namesake_dir<'p>(file: &FileDigest, path: &'p str) -> Option<&'p str> {
    linkage(file.language()).filter(|l| l.has(LinkageFlag::RootsNamesakeDir))?;
    let (stem, ext) = path.rsplit_once('.')?;
    (!ext.contains('/')).then_some(stem)
}

/// Contracts the file graph over `corpus` by directory, summing the weight of the edges
/// crossing between two directories and dropping the edges inside one. Grouping by
/// directory needs no query work and reads the same in every language, where a declared
/// module exists in some languages and not others. A file whose language roots a namesake
/// directory joins that directory when the corpus holds files there.
fn module_graph(
    files: &[FileDigest],
    corpus: &CorpusPaths,
    edges: &BTreeMap<(usize, usize), FileEdge>,
) -> ModuleGraph {
    let dirs: BTreeSet<&str> = (0..corpus.len())
        .map(|i| posix_dirname(corpus.path(i)))
        .collect();
    let labels: Vec<&str> = (0..corpus.len())
        .map(|i| {
            let path = corpus.path(i);
            namesake_dir(&files[i], path)
                .filter(|dir| dirs.contains(dir))
                .unwrap_or_else(|| posix_dirname(path))
        })
        .collect();
    let mut groups: Vec<String> = labels.iter().map(|&l| l.to_owned()).collect();
    groups.sort();
    groups.dedup();
    let mut graph = ModuleGraph {
        members: vec![Vec::new(); groups.len()],
        groups,
        edges: BTreeMap::new(),
    };
    let group: Vec<usize> = labels
        .iter()
        .map(|l| graph.index(l).expect("every label is a group"))
        .collect();
    for (node, &g) in group.iter().enumerate() {
        graph.members[g].push(node);
    }
    for (&(src, dst), edge) in edges {
        let pair = (group[src], group[dst]);
        if pair.0 != pair.1 {
            *graph.edges.entry(pair).or_insert(0) += edge.weight;
        }
    }
    graph
}
