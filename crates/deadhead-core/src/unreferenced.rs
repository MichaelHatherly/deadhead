//! Dead private code by reachability. A top-level definition no path reaches from the
//! corpus's public surface is unreferenced: nothing outside the corpus can name it and
//! nothing inside does. The cross-file companion to `:misplaced` and `:scattered`, reading
//! the same name-based, lexical resolution, never a type or a dispatch.
//!
//! Dead code needs reachability, not in-degree zero: a private cluster that only calls
//! itself is dead though each member is referenced. A definition is a root when it is
//! declared public, referenced from top-level code, registered with the runtime by name or
//! by a wrapper, a plausible override, or named an entry point. Edges come from within-file
//! bindings and cross-file references, none discounted: a ubiquitous definition is
//! maximally alive. The model is sound only over a whole module, so a private definition
//! called from a same-module file outside the scan is falsely flagged, as is a runtime-only
//! entry point no syntactic reference reaches; accept one with a directive.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use crate::bindings::{DefKind, ScopeEntry};
use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::digest::FileDigest;
use crate::flat_tree::NodeId;
use crate::linkage::{LinkageFlag, is_type_kind, linkage};
use crate::report::{Band, Finding, FindingKind, Location};
use crate::resolution::{ResolvedLinkage, SymbolTable, unbound_references};
use crate::rules::relational;
use crate::suppress::is_suppressed;

/// The `:unreferenced` pass, on by default.
pub struct Unreferenced;

impl CorpusPass for Unreferenced {
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        cluster_unreferenced(cx)
    }
}

/// The definitions a base class plausibly calls: each function inside a class extending
/// another, when that base is defined nowhere in the corpus (its methods are unknown, so any
/// could be overridden) or when the base defines a function of the same name. A base matches
/// a corpus type by name, never by resolving which one it is.
fn plausible_overrides(table: &SymbolTable) -> impl Iterator<Item = usize> + '_ {
    let types: BTreeSet<&str> = table
        .defs
        .iter()
        .filter(|d| is_type_kind(d.kind))
        .map(|d| d.name.as_str())
        .collect();
    let members: BTreeSet<(&str, &str)> = table
        .defs
        .iter()
        .filter(|d| d.kind == DefKind::Function)
        .filter_map(|d| Some((d.module_path.last()?.as_str(), d.name.as_str())))
        .collect();
    table.defs.iter().enumerate().filter_map(move |(i, d)| {
        let base = d.base.as_str();
        let overrides = d.kind == DefKind::Function
            && !base.is_empty()
            && (!types.contains(base) || members.contains(&(base, d.name.as_str())));
        overrides.then_some(i)
    })
}

/// The top-level definition whose extent most tightly contains `at`, or `None` for
/// top-level code. Attribution is by containment, not the innermost unit: a reference
/// inside a nested helper or a lambda belongs to the enclosing top-level definition, and
/// one in a class body outside any method belongs to the class.
fn enclosing_def(ranges: &[(Range<usize>, usize)], at: &Range<usize>) -> Option<usize> {
    ranges
        .iter()
        .filter(|(r, _)| r.start <= at.start && at.end <= r.end)
        .min_by_key(|(r, _)| r.len())
        .map(|&(_, di)| di)
}

/// The forward reference graph over `table.defs` and the roots a dead-code search starts
/// from. `adj[i]` lists the definitions definition `i` references; the roots are the
/// declared-public definitions, those referenced from top-level code, the external roots,
/// the plausible overrides, and every definition named in `entry_points`. Each reference
/// is attributed to the innermost top-level definition enclosing it by byte range. Under
/// [`LinkageFlag::MembersReachFileWide`] a reference no scope binds reaches its file's
/// definitions of that name. The references [`ResolvedLinkage::reaching`] holds count too.
pub fn reach_graph(
    files: &[FileDigest],
    table: &SymbolTable,
    linkage_of: &ResolvedLinkage,
    entry_points: &[String],
) -> (Vec<Vec<usize>>, Vec<usize>) {
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); table.defs.len()];
    let mut roots: Vec<usize> = plausible_overrides(table).collect();
    roots.extend(declared_roots(files, table, linkage_of, entry_points));
    let classes = NameClasses::new(files, table, linkage_of);
    let extents = table.def_spans(files);
    let mut attribute =
        |fi: usize, at: &Range<usize>, targets: &[usize]| match enclosing_def(&extents[fi], at) {
            Some(src) => adj[src].extend(targets),
            None => roots.extend(targets),
        };
    for (fi, f) in files.iter().enumerate() {
        let flat = f.tree();
        for &(r, d) in f.index().bindings() {
            if let Some(targets) = classes.targets(fi, d) {
                attribute(fi, &flat.byte_range(r), targets);
            }
        }
        if linkage(f.language()).is_some_and(|l| l.has(LinkageFlag::MembersReachFileWide)) {
            for r in unbound_references(f) {
                if let Some(targets) = classes.named(fi, &r.name) {
                    attribute(fi, &flat.byte_range(r.id), targets);
                }
            }
        }
    }
    for reference in linkage_of.references.iter().chain(&linkage_of.reaching) {
        let at = files[reference.file]
            .tree()
            .byte_range(reference.reference.id);
        attribute(reference.file, &at, &reference.candidates);
    }
    (adj, roots)
}

/// The definitions reachable from outside the corpus, in definition order: the
/// declared-public ones, the external roots, and every one named in `entry_points`.
fn declared_roots(
    files: &[FileDigest],
    table: &SymbolTable,
    linkage_of: &ResolvedLinkage,
    entry_points: &[String],
) -> Vec<usize> {
    let named: BTreeSet<&str> = entry_points.iter().map(String::as_str).collect();
    let mut roots = Vec::new();
    for (i, d) in table.defs.iter().enumerate() {
        let file = &files[d.file];
        let public =
            linkage(file.language()).is_none_or(|l| (l.is_public)(d, &linkage_of.surface[d.file]));
        if public || d.external_root || named.contains(d.name.as_str()) {
            roots.push(i);
        }
    }
    roots
}

/// Each definition, and each variable sharing a scope with one, by its file and name node,
/// and per file and name the definitions a reference to that name reaches. Reaching one
/// same-file same-name definition reaches all: name resolution cannot tell a type from its
/// constructor or a method from its overload. Where the language has
/// [`LinkageFlag::OneBindingPerName`], a variable sharing a scope with a same-name definition
/// reaches it too.
struct NameClasses<'t> {
    table: &'t SymbolTable,
    by_id: HashMap<(usize, NodeId), usize>,
    classes: HashMap<usize, HashMap<&'t str, Vec<usize>>>,
}

impl<'t> NameClasses<'t> {
    fn new(files: &[FileDigest], table: &'t SymbolTable, linkage_of: &ResolvedLinkage) -> Self {
        let mut by_id: HashMap<(usize, NodeId), usize> = HashMap::new();
        let mut classes: HashMap<usize, HashMap<&str, Vec<usize>>> = HashMap::new();
        for (i, d) in table.defs.iter().enumerate() {
            by_id.insert((d.file, d.id), i);
            classes
                .entry(d.file)
                .or_default()
                .entry(&d.name)
                .or_default()
                .push(i);
        }
        for (fi, f) in files.iter().enumerate() {
            if linkage(f.language()).is_some_and(|l| l.has(LinkageFlag::OneBindingPerName)) {
                for scope in f.index().scope_captures().scopes() {
                    alias_scope_variables(&mut by_id, fi, scope);
                }
            }
        }
        // A function's methods can sit in several files of one namespace, so a name class
        // also holds the same-name definitions its file sees across the boundary.
        for (file, names) in &mut classes {
            for (name, class) in names {
                class.extend(linkage_of.visible[*file].anywhere(name));
            }
        }
        Self {
            table,
            by_id,
            classes,
        }
    }

    /// The definitions a binding to name node `d` of file `fi` reaches, `None` when `d`
    /// names no corpus definition and shares no scope with a same-name one.
    fn targets(&self, fi: usize, d: NodeId) -> Option<&[usize]> {
        let &target = self.by_id.get(&(fi, d))?;
        self.named(fi, &self.table.defs[target].name)
    }

    /// The definitions a reference to `name` in file `fi` reaches, `None` when file `fi`
    /// declares no corpus definition of that name.
    fn named(&self, fi: usize, name: &str) -> Option<&[usize]> {
        self.classes.get(&fi)?.get(name).map(Vec::as_slice)
    }
}

/// Files each variable of `scope`, in file `fi`, under the definition `by_id` holds for a
/// name the scope also binds to one.
fn alias_scope_variables(
    by_id: &mut HashMap<(usize, NodeId), usize>,
    fi: usize,
    scope: &ScopeEntry,
) {
    let shared: HashMap<&str, usize> = scope
        .bindings()
        .filter_map(|(name, _, node)| Some((name, *by_id.get(&(fi, node))?)))
        .collect();
    for (name, _, node) in scope.bindings() {
        if let Some(&di) = shared.get(name) {
            by_id.entry((fi, node)).or_insert(di);
        }
    }
}

/// The definitions reachable from `roots` over `adj`. A node with an empty adjacency is a
/// leaf, so a type or const reached as a target stays reached.
pub(crate) fn reachable(adj: &[Vec<usize>], roots: &[usize]) -> Vec<bool> {
    let mut seen = vec![false; adj.len()];
    let mut stack = roots.to_vec();
    while let Some(v) = stack.pop() {
        if !std::mem::replace(&mut seen[v], true) {
            stack.extend(&adj[v]);
        }
    }
    seen
}

/// Top-level definitions no path reaches from the corpus's public surface, reported as
/// `:unreferenced`, one `:high` flag per definition, in file and line order. Reachability
/// follows [`reach_graph`]; an unreached definition is necessarily private. The config's
/// roots name entry points reached from outside the scan, which `[unreferenced] roots` sets. Marked
/// suppressed when its line carries a `deadhead-ignore: unreferenced` directive.
pub fn cluster_unreferenced(cx: &CorpusCx<'_>) -> Vec<Finding> {
    let (files, table) = (cx.files, cx.symbols());
    let (adj, starts) = reach_graph(files, table, cx.linkage(), cx.config.unreferenced_roots());
    let seen = reachable(&adj, &starts);
    let mut findings: Vec<Finding> = table
        .defs
        .iter()
        .zip(&seen)
        .filter(|&(_, &live)| !live)
        .map(|(d, _)| {
            let path = files[d.file].path().to_string_lossy();
            let directives = &files[d.file].suppressions().directives;
            Finding {
                metric: relational::UNREFERENCED.to_owned(),
                kind: FindingKind::Flag,
                value: None,
                absolute: Band::High,
                percentile: None,
                suppressed: is_suppressed(directives, d.line, relational::UNREFERENCED),
                locations: vec![Location::new(path.as_ref(), d.line, d.name.as_str())],
                distance: None,
            }
        })
        .collect();
    findings.sort_by(|a, b| {
        let site = |f: &Finding| (f.locations[0].file.clone(), f.locations[0].line);
        site(a).cmp(&site(b))
    });
    findings
}
