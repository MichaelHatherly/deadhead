//! Resolving the corpus against itself. The per-file binding resolver leaves a reference
//! unbound when its definition lives in another file. This builds the table those
//! references resolve against, works out what each file can see across the boundary,
//! matches every unbound reference to the definitions it names, and reads the two
//! corpus-wide summaries the rules want off the result: who consumes each definition, and
//! each file's public surface. [`crate::linkage`] holds the per-language rules.
//!
//! [`resolve_linkage`] is the entry point, and the one value it returns is what every pass
//! past a single file takes, so a scan resolves its corpus once.
//!
//! Name-based and lexical, never typed: a reference matches the definition it lexically
//! names, gated by declared visibility. A name matching several visible definitions keeps
//! all of them, since picking one would need the dispatch resolution deadhead does not do.
//! C first narrows them to those one build of the file could link.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::OnceLock;

use rayon::prelude::*;

use crate::bindings::Namespace;
use crate::candidates::FileCandidates;
use crate::corpus_graph::definition_reach;
use crate::cpp_lookup::{
    CppCorpus, CppLookup, Known, Reading, corpus_inline, corpus_namespaces, looks_up,
    namespace_member, through_inline,
};
use crate::digest::FileDigest;
use crate::flat_tree::NodeId;
use crate::graph_edges::UnitLookup;
use crate::linkage::{
    CorpusDef, CorpusPaths, LinkageFlag, LinkageModel, UnitReach, UnitSight, VisibilityIndex,
    dir_parts, file_symbols, include_reach, is_type_kind, linkage, links_by_module, module_path_of,
    posix_dirname, reference_name,
};
use crate::namespaces::NamespaceIndex;
use crate::union_find;

/// Every top-level definition across the corpus. A cross-file reference resolves against
/// it by name, gated by what its file can see. Each definition's `file` indexes the files
/// the table was built from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SymbolTable {
    pub defs: Vec<CorpusDef>,
}

impl SymbolTable {
    /// Per file, the span of each definition that is a unit, with its index into `defs`, in
    /// `defs` order. `files` are the files the table was built from.
    pub(crate) fn unit_spans(&self, files: &[FileDigest]) -> Vec<Vec<(Range<usize>, usize)>> {
        let mut spans = vec![Vec::new(); files.len()];
        for (i, d) in self.defs.iter().enumerate() {
            if let Some(u) = d.unit {
                let view = files[d.file].view();
                spans[d.file].push((view.unit_span(&view.units()[u]), i));
            }
        }
        spans
    }

    /// Per file, the extent of each definition with its index into `defs`: its unit's span,
    /// and for a type or class the declaration its name node sits in, so a field or method
    /// in a class body or a type an interface names is the declaration's. A const's
    /// initializer runs when its module loads, so only the function it binds is its extent,
    /// unless the language has [`LinkageFlag::DeclarationsRunOnUse`]. Extents nest where a
    /// definition holds another, a method inside its class.
    pub(crate) fn def_spans(&self, files: &[FileDigest]) -> Vec<Vec<(Range<usize>, usize)>> {
        let mut spans = vec![Vec::new(); files.len()];
        for (i, d) in self.defs.iter().enumerate() {
            let view = files[d.file].view();
            let flat = files[d.file].tree();
            let unit = d.unit.map(|u| view.unit_span(&view.units()[u]));
            let on_use = linkage(files[d.file].language())
                .is_some_and(|l| l.has(LinkageFlag::DeclarationsRunOnUse));
            let declaration = (on_use || is_type_kind(d.kind))
                .then(|| flat.byte_range(flat.parent(d.id).unwrap_or(d.id)));
            let span = match (declaration, unit) {
                (Some(a), Some(b)) => a.start.min(b.start)..a.end.max(b.end),
                (Some(span), None) | (None, Some(span)) => span,
                (None, None) => continue,
            };
            spans[d.file].push((span, i));
        }
        spans
    }
}

/// The top-level definitions across `files`, each carrying its enclosing module path: the
/// functions, types, macros and consts visible at module scope, in file order. Locals and
/// languages with no scopes query contribute nothing.
pub fn corpus_symbols(files: &[FileDigest]) -> SymbolTable {
    let per_file: Vec<Vec<CorpusDef>> = files
        .par_iter()
        .enumerate()
        .map(|(i, f)| file_symbols(i, f))
        .collect();
    let mut defs = per_file.concat();
    keep_namespace_members(files, &mut defs);
    SymbolTable { defs }
}

/// Keeps of the out-of-line definitions of a [`LinkageFlag::NamespaceLookup`] language,
/// `int Catch::helper(int)`, those whose qualifier names a namespace the corpus declares,
/// read as that namespace's members. The rest are members of a class, which no namespace
/// lookup reaches, as is one whose own file defines a class of the qualified name. Each kept
/// definition's path drops the namespaces some file declares inline.
fn keep_namespace_members(files: &[FileDigest], defs: &mut Vec<CorpusDef>) {
    let inline = corpus_inline(files);
    let namespaces = corpus_namespaces(files, &inline);
    for d in defs.iter_mut().filter(|d| looks_up(&files[d.file])) {
        d.module_path = through_inline(std::mem::take(&mut d.module_path), &inline);
    }
    let classes: HashSet<(usize, Vec<String>)> = defs
        .iter()
        .filter(|d| is_type_kind(d.kind) && looks_up(&files[d.file]))
        .map(|d| {
            (
                d.file,
                [d.module_path.as_slice(), std::slice::from_ref(&d.name)].concat(),
            )
        })
        .collect();
    defs.retain_mut(|d| {
        if d.namespace != Namespace::Members || !looks_up(&files[d.file]) {
            return true;
        }
        d.namespace = Namespace::Values;
        namespace_member(&d.module_path, &namespaces)
            && !classes.contains(&(d.file, d.module_path.clone()))
    });
}

/// A reference with no in-file definition: its node, the name it resolves under, the
/// namespace it reads first, and the callable unit it sits in (`None` outside any).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnboundRef {
    pub id: NodeId,
    /// The byte its name starts at, within the node for a name in unparsed code.
    pub start: usize,
    pub name: String,
    pub namespace: Namespace,
    pub unit: Option<usize>,
}

/// The references in `file` that resolve to no in-file definition, an import aside: a use
/// bound only to an import, and the import's own name, both stay cross-file. A reference
/// qualified by a namespace carries the qualified name ([`reference_name`]). A file whose
/// language ships no scopes query yields none.
pub fn unbound_references(file: &FileDigest) -> Vec<UnboundRef> {
    if !file.has_scopes() {
        return Vec::new();
    }
    let caps = file.index().scope_captures();
    let source = file.source();
    let access = linkage(file.language()).and_then(|l| l.access.as_ref());
    let view = file.view();
    let lookup = UnitLookup::new(view);
    let mut out = Vec::new();
    for r in caps.references() {
        let id = r.node();
        if caps.is_definition(id) && !caps.is_import(id) {
            continue;
        }
        let range = r.byte_range();
        let name = r.name(source);
        let bound = if file.index().decides(id) && range == view.flat.byte_range(id) {
            file.index().binding(id).is_some()
        } else {
            caps.lookup_definition(range.clone(), name, r.namespace())
                .is_some_and(|d| !caps.is_import(d))
        };
        if bound {
            continue;
        }
        out.push(UnboundRef {
            id,
            start: range.start,
            name: reference_name(&view, access, id, name),
            namespace: r.namespace(),
            unit: lookup.containing_callable(&range, None),
        });
    }
    out
}

/// One cross-file reference the corpus resolved: the index of the file it sits in, the
/// reference, and the `candidates`, indices into [`SymbolTable::defs`], its name reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CorpusReference {
    pub file: usize,
    pub reference: UnboundRef,
    pub candidates: Vec<usize>,
}

impl CorpusReference {
    /// The weight each candidate takes when the reference counts once in total: a name
    /// matching several definitions splits evenly across them.
    #[allow(
        clippy::cast_precision_loss,
        reason = "a candidate count is far below 2^52"
    )]
    pub fn share(&self) -> f64 {
        1.0 / self.candidates.len() as f64
    }
}

/// Four readings of the corpus splice graph: the inclusion component each file belongs to
/// (a root file index), the module path each file is spliced into, `None` for a file in an
/// include cycle no root reaches, the files each file includes directly, and the files
/// including each directly.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SpliceGraph {
    components: Vec<usize>,
    namespaces: Vec<Option<Vec<String>>>,
    includes: Vec<Vec<usize>>,
    included_by: Vec<Vec<usize>>,
}

/// Follows every splice edge in the corpus. An include joins two files into one
/// namespace, and the file it pulls in lands in the module enclosing the include.
fn splice_graph(files: &[FileDigest], corpus: &CorpusPaths) -> SpliceGraph {
    let n = files.len();
    let mut edges: Vec<Vec<(usize, Vec<String>)>> = vec![Vec::new(); n];
    let mut parent: Vec<usize> = (0..n).collect();
    for (i, f) in files.iter().enumerate() {
        let Some(link) = linkage(f.language()).filter(|l| l.model == LinkageModel::Splice) else {
            continue;
        };
        let captures = f.linkage();
        for target in captures.includes() {
            for j in (link.resolve_target)(&target.path, corpus.path(i), corpus) {
                edges[i].push((j, module_path_of(captures.regions(), &target.span)));
                let (rj, ri) = (
                    union_find::find(&mut parent, j),
                    union_find::find(&mut parent, i),
                );
                parent[rj] = ri;
            }
        }
    }
    let components = (0..n).map(|i| union_find::find(&mut parent, i)).collect();
    let includes: Vec<Vec<usize>> = edges
        .iter()
        .map(|out| out.iter().map(|(j, _)| *j).collect())
        .collect();
    let mut included_by = vec![Vec::new(); n];
    for (i, out) in includes.iter().enumerate() {
        for &j in out {
            included_by[j].push(i);
        }
    }
    SpliceGraph {
        components,
        namespaces: splice_namespaces(&edges, &included_by),
        includes,
        included_by,
    }
}

/// The module path each file is spliced into, outermost first, accumulated breadth-first
/// down the include chain from each splice root, a file nothing includes. The first path to
/// reach a file wins.
fn splice_namespaces(
    edges: &[Vec<(usize, Vec<String>)>],
    included_by: &[Vec<usize>],
) -> Vec<Option<Vec<String>>> {
    let mut paths: Vec<Option<Vec<String>>> = vec![None; edges.len()];
    let mut queue = std::collections::VecDeque::new();
    for i in 0..edges.len() {
        if included_by[i].is_empty() {
            paths[i] = Some(Vec::new());
            queue.push_back(i);
        }
    }
    while let Some(i) = queue.pop_front() {
        for (j, site) in &edges[i] {
            if paths[*j].is_some() {
                continue;
            }
            let mut path = paths[i].clone().unwrap_or_default();
            path.extend(site.iter().cloned());
            paths[*j] = Some(path);
            queue.push_back(*j);
        }
    }
    paths
}

/// What the corpus declares about linkage, walked once per scan: the splice graph joining
/// files into one namespace. Each file's export names ride on its digest.
/// [`visible_defs`] and [`public_surface`] are two readings of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredLinkage {
    splices: SpliceGraph,
}

impl DeclaredLinkage {
    pub fn new(files: &[FileDigest], corpus: &CorpusPaths) -> Self {
        Self {
            splices: splice_graph(files, corpus),
        }
    }

    /// The files a translation unit holding `at` compiles alongside it: whatever it and the
    /// files including it include.
    pub(crate) fn compiled_with(&self, at: usize) -> BTreeSet<usize> {
        include_reach(&self.splices.includes, &self.splices.included_by, at).1
    }
}

/// For each file, indexed as `files`, the corpus definitions it can reference from another
/// file, by name. The linkage model selects how: a splice shares every file-scope name in
/// an inclusion component, or per translation unit what the file's includes reach and the
/// names the linker joins, an import brings the named definitions of a resolved module, a
/// directory shares a package's names, and a package adds the same-directory types an
/// import model resolves without an import. A file's own definitions are excluded, and a
/// file whose language has no linkage sees nothing across the boundary. A translation unit,
/// like a namespace file, lists only the names it reads or declares.
pub fn visible_defs(
    files: &[FileDigest],
    table: &SymbolTable,
    corpus: &CorpusPaths,
    declared: &DeclaredLinkage,
) -> Vec<FileCandidates> {
    let namespaces = NamespaceIndex::new(files, &table.defs);
    visible_through(files, table, corpus, declared, &namespaces).0
}

/// [`visible_defs`] with the namespace index built, and what each translation-unit file
/// sees beyond the names it reads or declares.
fn visible_through(
    files: &[FileDigest],
    table: &SymbolTable,
    corpus: &CorpusPaths,
    declared: &DeclaredLinkage,
    namespaces: &NamespaceIndex,
) -> (Vec<FileCandidates>, UnitReach) {
    let components = &declared.splices.components;
    let mut by_component: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut by_name: HashMap<(usize, &str), Vec<usize>> = HashMap::new();
    let mut linked_in: HashMap<(usize, &str), BTreeSet<usize>> = HashMap::new();
    let mut by_file = vec![Vec::new(); files.len()];
    let mut by_dir: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut by_module: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (di, d) in table.defs.iter().enumerate() {
        let component = components[d.file];
        by_component.entry(component).or_default().push(di);
        if let Some(linked) = linkage(files[d.file].language()).and_then(|l| l.external_linkage) {
            by_name.entry((component, &d.name)).or_default().push(di);
            if linked(d) {
                linked_in
                    .entry((component, &d.name))
                    .or_default()
                    .insert(d.file);
            }
        }
        by_file[d.file].push(di);
        by_dir
            .entry(posix_dirname(corpus.path(d.file)))
            .or_default()
            .push(di);
        if links_by_module(&files[d.file]) && !d.module_path.is_empty() {
            by_module
                .entry(d.module_path.join("."))
                .or_default()
                .push(di);
        }
    }
    let mut rivals: HashMap<usize, BTreeSet<&str>> = HashMap::new();
    for ((component, name), homes) in linked_in {
        if homes.len() > 1 {
            rivals.entry(component).or_default().insert(name);
        }
    }
    let index = VisibilityIndex {
        defs: &table.defs,
        corpus,
        components,
        splices: &declared.splices.namespaces,
        includes: &declared.splices.includes,
        included_by: &declared.splices.included_by,
        compiled: files.iter().map(|_| OnceLock::new()).collect(),
        by_component,
        by_name,
        rivals,
        by_file,
        by_dir,
        dirs: (0..files.len())
            .map(|i| dir_parts(corpus.path(i)))
            .collect(),
        by_module,
        namespaces,
        files,
    };
    let (visible, sights): (Vec<FileCandidates>, Vec<Option<UnitSight>>) = (0..files.len())
        .into_par_iter()
        .map(|i| index.file_visible(i))
        .unzip();
    (visible, index.unit_reach(&sights))
}

/// Each file's cross-file candidates by name, for a translation-unit or namespace file only
/// under the names it reads or declares: [`visible_defs`] over the corpus `files` themselves
/// form under the scan's `roots`. A caller wanting the references or surface too
/// resolves once through [`resolve_linkage`].
pub fn corpus_visibility(
    files: &[FileDigest],
    table: &SymbolTable,
    roots: &[PathBuf],
) -> Vec<FileCandidates> {
    let corpus = CorpusPaths::from_files(files, roots);
    visible_defs(files, table, &corpus, &DeclaredLinkage::new(files, &corpus))
}

/// Whether a reference reading `reference` can reach a definition bound in `def`.
pub(crate) fn reaches(reference: Namespace, def: Namespace) -> bool {
    match def {
        Namespace::Values => reference != Namespace::Variables,
        Namespace::Types => matches!(reference, Namespace::Types | Namespace::ValuesOrTypes),
        Namespace::Members | Namespace::Variables => reference == def,
        Namespace::ValuesOrTypes => unreachable!("nothing binds in a reference-only namespace"),
    }
}

/// Every cross-file reference in `files` its file's `visible` map admits, in file order,
/// each with the candidates among `table`'s definitions its name reaches where it sits. As
/// within a file, a type, such as a C struct tag, is reached only by a type or value-or-type
/// reference, a member, such as a Go method, only by a member reference and a variable only
/// by a variable reference. A reference in top-level code is kept: the reachability pass
/// reads it as a root edge. Second, the references of [`LinkageFlag::NamespaceLookup`]
/// files only `unreferenced` reads, as [`ResolvedLinkage::reaching`] holds them.
pub fn corpus_references(
    files: &[FileDigest],
    visible: &[FileCandidates],
    table: &SymbolTable,
    declared: &DeclaredLinkage,
) -> (Vec<CorpusReference>, Vec<CorpusReference>) {
    let cpp = files.iter().any(looks_up).then(|| CppCorpus::new(files));
    let mut own: Vec<HashMap<&str, Vec<usize>>> = vec![HashMap::new(); files.len()];
    if cpp.is_some() {
        for (di, d) in table.defs.iter().enumerate() {
            if looks_up(&files[d.file]) {
                own[d.file].entry(d.name.as_str()).or_default().push(di);
            }
        }
    }
    let per_file: Vec<(Vec<CorpusReference>, Vec<CorpusReference>)> = files
        .par_iter()
        .enumerate()
        .map(|(i, f)| {
            let view = f.view();
            let unit = cpp.as_ref().filter(|_| looks_up(f)).map(|cpp| {
                let mut compiled = declared.compiled_with(i);
                let included = compiled.iter().copied().filter(|&c| c != i);
                let known = Known {
                    namespaces: &cpp.namespaces,
                    inline: &cpp.inline,
                    included: Known::included_from(files, included),
                };
                compiled.insert(i);
                let captures = f.linkage();
                CppUnit {
                    files,
                    table,
                    file: i,
                    cpp,
                    compiled,
                    lookup: CppLookup::new(
                        view.flat,
                        view.source,
                        captures.regions(),
                        f.cpp_scopes(),
                        known,
                    ),
                    own: &own[i],
                }
            });
            let mut cross = Vec::new();
            let mut reaching = Vec::new();
            for reference in unbound_references(f) {
                let mut candidates: Vec<usize> = visible[i]
                    .at(&reference.name, view.flat.byte_range(reference.id).start)
                    .into_iter()
                    .filter(|&di| reaches(reference.namespace, table.defs[di].namespace))
                    .collect();
                if let Some(unit) = &unit {
                    let kept;
                    (candidates, kept) = unit.split(&reference, candidates);
                    if !kept.is_empty() {
                        reaching.push(CorpusReference {
                            file: i,
                            reference: reference.clone(),
                            candidates: kept,
                        });
                    }
                }
                if !candidates.is_empty() {
                    cross.push(CorpusReference {
                        file: i,
                        reference,
                        candidates,
                    });
                }
            }
            (cross, reaching)
        })
        .collect();
    let (cross, reaching): (Vec<_>, Vec<_>) = per_file.into_iter().unzip();
    (cross.concat(), reaching.concat())
}

/// One [`LinkageFlag::NamespaceLookup`] file read for C++ lookup across the corpus: the
/// files it compiles with, its lookup, and its own definitions by name.
struct CppUnit<'a> {
    files: &'a [FileDigest],
    table: &'a SymbolTable,
    file: usize,
    cpp: &'a CppCorpus,
    compiled: BTreeSet<usize>,
    lookup: CppLookup<'a>,
    own: &'a HashMap<&'a str, Vec<usize>>,
}

impl CppUnit<'_> {
    /// Of a `reference`'s cross-file `candidates` and its file's own same-named
    /// definitions, those lookup finds in other files, then those only `unreferenced`
    /// reads. Lookup can find a file's own definition the scope walk left unbound, through
    /// a header's `using`. Where it finds nothing, a parse break, a macro or an argument's
    /// type may have hidden the name's real scope, so any of them may be the one meant. A
    /// header parsed as C records no namespace or class, so one it defines always may be. A
    /// name in `std` is the standard library's, whatever the file defines.
    fn split(&self, reference: &UnboundRef, candidates: Vec<usize>) -> (Vec<usize>, Vec<usize>) {
        let def = |di: usize| &self.table.defs[di];
        let mut named = candidates;
        named.extend(
            self.own
                .get(reference.name.as_str())
                .into_iter()
                .flatten()
                .filter(|&&di| reaches(reference.namespace, def(di).namespace)),
        );
        if named.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let reading = self
            .lookup
            .reading(reference.id, reference.start, &reference.name);
        if !reading.places() {
            return (Vec::new(), Vec::new());
        }
        let scopes = self.lookup.written_scopes(reference.id, reference.start);
        let std = scopes.first().is_some_and(|s| s == "std");
        let found = self.found(&reading, &named, !std && !scopes.is_empty());
        if std {
            named.clear();
        }
        if found.is_empty() {
            return (Vec::new(), named);
        }
        let (mut own, cross): (Vec<usize>, Vec<usize>) =
            found.into_iter().partition(|&di| def(di).file == self.file);
        named.retain(|di| !looks_up(&self.files[def(*di).file]) && !cross.contains(di));
        own.extend(named);
        (cross, own)
    }

    /// Those of `named` the `reading` finds, the first of these to hold any:
    ///
    /// 1. what ordinary lookup finds among the definitions the translation unit defines or
    ///    declares, except for a name with no reliable place, as in a macro body;
    /// 2. what ordinary lookup finds among the rest, whose declaration a macro or a header
    ///    parsed as C may hide;
    /// 3. for a name `through_c`, one qualified outside `std`, what a header parsed as C and
    ///    compiled with the file defines;
    /// 4. what argument-dependent lookup could find.
    fn found(&self, reading: &Reading, named: &[usize], through_c: bool) -> Vec<usize> {
        let def = |di: usize| &self.table.defs[di];
        let ordinary = |among: &[usize]| {
            reading.ordinary(
                among,
                |di| &def(di).module_path,
                |di| is_type_kind(def(di).kind),
            )
        };
        let compiled = |di: usize| self.compiled.contains(&def(di).file);
        let declared: Vec<usize> = named
            .iter()
            .copied()
            .filter(|&di| {
                let d = def(di);
                compiled(di) || self.cpp.declares(&d.module_path, &d.name, &self.compiled)
            })
            .collect();
        if !matches!(reading, Reading::Unscoped(_)) {
            let found = ordinary(&declared);
            if !found.is_empty() {
                return found;
            }
        }
        let found = ordinary(named);
        if !found.is_empty() {
            return found;
        }
        if through_c {
            return declared
                .into_iter()
                .filter(|&di| compiled(di) && !looks_up(&self.files[def(di).file]))
                .collect();
        }
        if reading.argued() {
            declared
        } else {
            Vec::new()
        }
    }
}

/// Per file, the definitions in it something else references and the files referencing
/// each. A reference matching several definitions counts toward each, and one in top-level
/// code counts like any other: the question is which file consumes a definition.
pub fn consumer_sets(
    references: &[CorpusReference],
    table: &SymbolTable,
    file_count: usize,
) -> Vec<BTreeMap<usize, BTreeSet<usize>>> {
    let mut out = vec![BTreeMap::<usize, BTreeSet<usize>>::new(); file_count];
    for r in references {
        for &di in &r.candidates {
            out[table.defs[di].file]
                .entry(di)
                .or_default()
                .insert(r.file);
        }
    }
    out
}

/// The export names gating each file's public definitions: its own exports for an import
/// model, the union across its inclusion component for a splice, so a Julia name exported
/// from the module file is public for the spliced file defining it.
pub fn public_surface(files: &[FileDigest], declared: &DeclaredLinkage) -> Vec<BTreeSet<String>> {
    let components = &declared.splices.components;
    let is_splice =
        |f: &FileDigest| linkage(f.language()).is_some_and(|l| l.model == LinkageModel::Splice);
    let mut by_component: HashMap<usize, BTreeSet<String>> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        if is_splice(f) {
            by_component
                .entry(components[i])
                .or_default()
                .extend(f.linkage().exports().iter().cloned());
        }
    }
    files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            if is_splice(f) {
                by_component
                    .get(&components[i])
                    .cloned()
                    .unwrap_or_default()
            } else {
                f.linkage().exports().clone()
            }
        })
        .collect()
}

/// The corpus resolved against itself, the substrate every pass past a single file reads.
/// Every per-file reading is indexed as the files it was resolved from. `corpus` is the
/// path set, `visible` each file's cross-file candidates by name, `references` every
/// cross-file reference they admit, `consumers` per file the files referencing each of its
/// consumed definitions, and `surface` the export names gating each file's public ones. A
/// translation-unit or namespace file's `visible` lists only the names it reads or declares,
/// so `reach`, not `visible`, says who else could reference a definition.
#[derive(Clone, Debug)]
pub struct ResolvedLinkage {
    pub corpus: CorpusPaths,
    pub visible: Vec<FileCandidates>,
    pub references: Vec<CorpusReference>,
    /// References only `unreferenced` reads: C++ lookup binding one to its own file, or
    /// unable to rule a candidate out.
    pub reaching: Vec<CorpusReference>,
    pub consumers: Vec<BTreeMap<usize, BTreeSet<usize>>>,
    pub surface: Vec<BTreeSet<String>>,
    /// Per definition, the units that can reference it across the file boundary.
    pub reach: Vec<usize>,
}

/// Resolves `files` against `table` once: the path set, the visibility map, the
/// references it admits, the consumer index and the public surface, all from one splice
/// walk and one visibility pass. The scan's `roots` are include paths a C or C++ build
/// passes.
pub fn resolve_linkage(
    files: &[FileDigest],
    table: &SymbolTable,
    roots: &[PathBuf],
) -> ResolvedLinkage {
    let corpus = CorpusPaths::from_files(files, roots);
    let declared = DeclaredLinkage::new(files, &corpus);
    let namespaces = NamespaceIndex::new(files, &table.defs);
    let (visible, units) = visible_through(files, table, &corpus, &declared, &namespaces);
    let reach = definition_reach(files, &visible, &units, &namespaces, &table.defs);
    let (references, reaching) = corpus_references(files, &visible, table, &declared);
    let consumers = consumer_sets(&references, table, files.len());
    let surface = public_surface(files, &declared);
    ResolvedLinkage {
        corpus,
        visible,
        references,
        reaching,
        consumers,
        surface,
        reach,
    }
}
