//! How a language lets one file see another's names. This is the registry side of
//! cross-file resolution: the readings of a language's imports query, taken once at digest
//! time; one independent resolver, export rule and visibility rule per language in
//! [`LINKAGES`]; and what each linkage model makes visible for one file. What resolves a
//! whole corpus against this is [`crate::resolution`].
//!
//! Name-based and lexical, never typed: a rule here records what a name is declared as and
//! where a declared target points, not what a call dispatches to.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use tree_sitter::QueryCapture;

use crate::bindings::{DefKind, Definition, Namespace, ScopeCaptures, ScopeEntry, name_text};
use crate::candidates::{Binding, FileCandidates, ScopedVisible};
use crate::cpp_lookup::{definition_path, is_anonymous};
use crate::digest::FileDigest;
use crate::elixir_directives::{Binds, arities, directives, excepted, last_name, lists};
use crate::flat_tree::{FlatTree, NodeId};
use crate::graph_edges::UnitLookup;
use crate::namespaces::NamespaceIndex;
use crate::namespaces::swiftpm_module;
use crate::resolution::{reaches, unbound_references};
use crate::suppress::line_of;
use crate::tsconfig::JsAliases;
use crate::units::FileView;

/// A namespace region: its byte span and name, a Julia `module`, a Rust `mod`, a C++
/// `namespace`. A class region also carries the name of the class it extends, empty when it
/// extends nothing or the language tags no base, and the modules it mixes in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleRegion {
    pub span: Range<usize>,
    pub name: String,
    pub base: String,
    pub mixins: Vec<String>,
}

impl ModuleRegion {
    /// The classes and modules whose members the region inherits: its base, then its mixins.
    pub fn parents(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.base.as_str())
            .filter(|b| !b.is_empty())
            .chain(self.mixins.iter().map(String::as_str))
    }
}

/// One import statement: the module string its `@import.from` names, the names it brings
/// into scope (empty for a whole-module import), whether `@import.listed` marks those as a
/// list, so an empty one brings in nothing, the names `@import.hidden` leaves out,
/// the local its `@import.alias` binds the module to, whether `@import.global` opens it in
/// every file of the corpus, whether `@import.testable` opens its internal declarations too,
/// its byte span and the 1-based line it sits on. A module bound to an alias is reached through it, its names
/// qualified by it as Lua's `m.f`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportStatement {
    pub module_name: String,
    pub names: BTreeSet<String>,
    pub listed: bool,
    pub hidden: BTreeSet<String>,
    pub alias: Option<String>,
    pub global: bool,
    pub testable: bool,
    pub span: Range<usize>,
    pub line: usize,
}

/// A part of a call after its first block, an `@import.clause` such as Elixir's `else`: the
/// span of the block holding it and where it starts. A statement in that block holds only up
/// to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clause {
    pub block: Range<usize>,
    pub start: usize,
}

/// A declared namespace, a C# `namespace`: its byte span and its name as written, `A.B`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamespaceRegion {
    pub span: Range<usize>,
    pub name: String,
}

/// One splice target an imports query tagged (`@include.path`): the path text as written,
/// quotes and all, its byte span, which locates the namespace the splice lands in, and the
/// 1-based line of the call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpliceTarget {
    pub path: String,
    pub span: Range<usize>,
    pub line: usize,
}

/// How an imports query capture is read.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Role {
    Module,
    ModuleName,
    ModuleBase,
    ModuleMixin,
    Export,
    ExternalRoot,
    Import,
    ImportFrom,
    ImportName,
    ImportListed,
    ImportHidden,
    ImportAlias,
    ImportGlobal,
    ImportTestable,
    ImportClause,
    IncludePath,
    NamespaceRegion,
    NamespaceName,
    /// A predicate helper (`@_x`) or an `@import.*` capture nothing reads.
    Ignored,
}

/// Each imports query capture name a role reads, by name.
const ROLE_NAMES: [(&str, Role); 18] = [
    ("module", Role::Module),
    ("module.name", Role::ModuleName),
    ("module.base", Role::ModuleBase),
    ("module.mixin", Role::ModuleMixin),
    ("export", Role::Export),
    ("external_root", Role::ExternalRoot),
    ("import", Role::Import),
    ("import.from", Role::ImportFrom),
    ("import.name", Role::ImportName),
    ("import.listed", Role::ImportListed),
    ("import.hidden", Role::ImportHidden),
    ("import.alias", Role::ImportAlias),
    ("import.global", Role::ImportGlobal),
    ("import.testable", Role::ImportTestable),
    ("import.clause", Role::ImportClause),
    ("include.path", Role::IncludePath),
    ("namespace", Role::NamespaceRegion),
    ("namespace.name", Role::NamespaceName),
];

impl Role {
    pub(crate) fn from_capture(name: &str) -> Option<Self> {
        if let Some(&(_, role)) = ROLE_NAMES.iter().find(|(n, _)| *n == name) {
            return Some(role);
        }
        (name.starts_with('_') || name.starts_with("import.")).then_some(Self::Ignored)
    }
}

/// What a file's imports query declares, read once at digest time so no corpus stage
/// re-walks a tree: its module regions, its declared namespaces, the definitions handed to
/// outside machinery, the names it exports, its import statements and its splice targets.
/// Empty for a language with no imports query.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkageCaptures {
    regions: Vec<ModuleRegion>,
    namespaces: Vec<NamespaceRegion>,
    /// Sorted.
    external_roots: Vec<NodeId>,
    exports: BTreeSet<String>,
    imports: Vec<ImportStatement>,
    includes: Vec<SpliceTarget>,
    clauses: Vec<Clause>,
}

/// The captures one match-ordered walk of an imports query collects, before pairing.
#[derive(Default)]
struct RawCaptures {
    modules: Vec<NodeId>,
    module_names: Vec<NodeId>,
    module_bases: Vec<NodeId>,
    module_mixins: Vec<NodeId>,
    imports: Vec<NodeId>,
    froms: Vec<NodeId>,
    names: Vec<NodeId>,
    listed: Vec<NodeId>,
    hidden: Vec<NodeId>,
    aliases: Vec<NodeId>,
    globals: Vec<NodeId>,
    testables: Vec<NodeId>,
    clauses: Vec<NodeId>,
    namespaces: Vec<NodeId>,
    namespace_names: Vec<NodeId>,
}

impl RawCaptures {
    /// The list a capture of `role` waits in until pairing, or `None` for a role read as
    /// it is captured.
    fn awaiting(&mut self, role: Role) -> Option<&mut Vec<NodeId>> {
        Some(match role {
            Role::Module => &mut self.modules,
            Role::ModuleName => &mut self.module_names,
            Role::ModuleBase => &mut self.module_bases,
            Role::ModuleMixin => &mut self.module_mixins,
            Role::Import => &mut self.imports,
            Role::ImportFrom => &mut self.froms,
            Role::ImportName => &mut self.names,
            Role::ImportListed => &mut self.listed,
            Role::ImportHidden => &mut self.hidden,
            Role::ImportAlias => &mut self.aliases,
            Role::ImportGlobal => &mut self.globals,
            Role::ImportTestable => &mut self.testables,
            Role::ImportClause => &mut self.clauses,
            Role::NamespaceRegion => &mut self.namespaces,
            Role::NamespaceName => &mut self.namespace_names,
            Role::Export | Role::ExternalRoot | Role::IncludePath | Role::Ignored => return None,
        })
    }
}

/// What an imports query's matches captured, gathered match by match, before any name is
/// paired with its region or statement.
#[derive(Default)]
pub(crate) struct LinkageCollector {
    raw: RawCaptures,
    out: LinkageCaptures,
}

impl LinkageCollector {
    /// Reads one match's `captures` by the role `roles` gives each capture index.
    pub(crate) fn add(
        &mut self,
        captures: &[QueryCapture<'_>],
        roles: &[Role],
        flat: &FlatTree,
        source: &str,
    ) {
        let Self { raw, out } = self;
        for cap in captures {
            let node = flat.id_of(cap.node);
            let role = roles[cap.index as usize];
            if let Some(list) = raw.awaiting(role) {
                list.push(node);
                continue;
            }
            match role {
                Role::Export => {
                    out.exports.insert(name_text(flat, node, source).to_owned());
                }
                Role::ExternalRoot => out.external_roots.push(node),
                Role::IncludePath => out.includes.push(SpliceTarget {
                    path: flat.text(node, source).to_owned(),
                    span: flat.byte_range(node),
                    line: line_of(flat, node),
                }),
                _ => {}
            }
        }
    }

    /// The captures gathered, each name, base, module string and imported name paired with
    /// the region or statement whose span contains it.
    pub(crate) fn finish(self, flat: &FlatTree, source: &str) -> LinkageCaptures {
        let Self { raw, mut out } = self;
        out.external_roots.sort_unstable();
        out.external_roots.dedup();
        let spans: Vec<_> = raw.modules.iter().map(|&n| flat.byte_range(n)).collect();
        let names = region_texts(&spans, &raw.module_names, flat, source);
        let bases = region_texts(&spans, &raw.module_bases, flat, source);
        let mixins = region_texts(&spans, &raw.module_mixins, flat, source);
        out.regions = spans
            .into_iter()
            .zip(names)
            .zip(bases)
            .zip(mixins)
            .map(|(((span, name), base), mixins)| ModuleRegion {
                span,
                name: first(name),
                base: first(base),
                mixins,
            })
            .collect();
        let spans: Vec<_> = raw.namespaces.iter().map(|&n| flat.byte_range(n)).collect();
        let names = region_texts(&spans, &raw.namespace_names, flat, source);
        out.namespaces = spans
            .into_iter()
            .zip(names)
            .map(|(span, name)| NamespaceRegion {
                span,
                name: first(name),
            })
            .collect();
        out.imports = import_statements(&raw, flat, source);
        out.clauses = raw
            .clauses
            .iter()
            .filter_map(|&c| {
                let block = flat.byte_range(flat.parent(c)?);
                let start = flat.byte_range(c).start;
                Some(Clause { block, start })
            })
            .collect();
        out
    }
}

impl LinkageCaptures {
    pub fn regions(&self) -> &[ModuleRegion] {
        &self.regions
    }

    /// The namespace enclosing `range`: the names of the namespaces containing it,
    /// outermost first, joined by `.`. Empty in the global namespace.
    pub fn namespace_at(&self, range: &Range<usize>) -> String {
        let mut containing: Vec<&NamespaceRegion> = self
            .namespaces
            .iter()
            .filter(|n| contains(&n.span, range))
            .collect();
        containing.sort_by_key(|n| std::cmp::Reverse(n.span.len()));
        let names: Vec<String> = containing
            .iter()
            .map(|n| n.name.split_whitespace().collect())
            .collect();
        names.join(".")
    }

    /// Every namespace the file declares, each as [`Self::namespace_at`] names it.
    pub fn declared_namespaces(&self) -> impl Iterator<Item = String> + '_ {
        self.namespaces.iter().map(|n| self.namespace_at(&n.span))
    }

    /// Whether the query tagged `n` `@external_root`: a definition a decorator, annotation
    /// or attribute hands to machinery outside the corpus.
    pub fn is_external_root(&self, n: NodeId) -> bool {
        self.external_roots.binary_search(&n).is_ok()
    }

    /// The names the file marks for export. Empty for a language with no export marker.
    pub fn exports(&self) -> &BTreeSet<String> {
        &self.exports
    }

    /// The import statements naming a module, in match order.
    pub fn imports(&self) -> &[ImportStatement] {
        &self.imports
    }

    /// The splice targets, in match order.
    pub fn includes(&self) -> &[SpliceTarget] {
        &self.includes
    }

    /// The parts of calls after their first block.
    pub fn clauses(&self) -> &[Clause] {
        &self.clauses
    }

    /// Every linkage target the file declares, each as the string its language's resolver
    /// maps to corpus paths and the 1-based line of its statement: the splice targets, then
    /// the import statements' modules.
    pub fn declared_targets(&self) -> Vec<(&str, usize)> {
        self.includes
            .iter()
            .map(|t| (t.path.as_str(), t.line))
            .chain(
                self.imports
                    .iter()
                    .map(|s| (s.module_name.as_str(), s.line)),
            )
            .collect()
    }
}

fn contains(outer: &Range<usize>, inner: &Range<usize>) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

/// Per span, the text of each node whose innermost containing span it is, in node order.
fn region_texts(
    spans: &[Range<usize>],
    nodes: &[NodeId],
    flat: &FlatTree,
    source: &str,
) -> Vec<Vec<String>> {
    let mut texts = vec![Vec::new(); spans.len()];
    for &n in nodes {
        let range = flat.byte_range(n);
        let mut best: Option<usize> = None;
        for (k, s) in spans.iter().enumerate() {
            if contains(s, &range) && best.is_none_or(|b| s.len() < spans[b].len()) {
                best = Some(k);
            }
        }
        if let Some(b) = best {
            texts[b].push(name_text(flat, n, source).to_owned());
        }
    }
    texts
}

/// The first of a region's `texts`, or "" when it has none.
fn first(texts: Vec<String>) -> String {
    texts.into_iter().next().unwrap_or_default()
}

/// Each `@import` statement paired with the first `@import.from` and `@import.alias` inside
/// it, and every `@import.name` and `@import.hidden` inside it. It is listed when an
/// `@import.listed` sits inside it. A statement naming no module declares nothing and is
/// dropped.
fn import_statements(raw: &RawCaptures, flat: &FlatTree, source: &str) -> Vec<ImportStatement> {
    let mut out = Vec::new();
    for &statement in &raw.imports {
        let span = flat.byte_range(statement);
        let inside = |&n: &NodeId| contains(&span, &flat.byte_range(n));
        let module_name = raw
            .froms
            .iter()
            .find(|n| inside(n))
            .map_or("", |&n| name_text(flat, n, source));
        if module_name.is_empty() {
            continue;
        }
        let texts = |nodes: &[NodeId]| {
            nodes
                .iter()
                .filter(|n| inside(n))
                .map(|&n| name_text(flat, n, source).to_owned())
                .collect()
        };
        let alias = raw
            .aliases
            .iter()
            .find(|n| inside(n))
            .map(|&n| name_text(flat, n, source).to_owned());
        out.push(ImportStatement {
            module_name: module_name.to_owned(),
            names: texts(&raw.names),
            listed: raw.listed.iter().any(inside),
            hidden: texts(&raw.hidden),
            alias,
            global: raw.globals.iter().any(inside),
            testable: raw.testables.iter().any(inside),
            line: line_of(flat, statement),
            span,
        });
    }
    out
}

/// The base the innermost region containing `range` extends, or "" outside any region.
fn region_base<'r>(regions: &'r [ModuleRegion], range: &Range<usize>) -> &'r str {
    let mut base = "";
    let mut best = usize::MAX;
    for r in regions {
        if contains(&r.span, range) && r.span.len() < best {
            base = &r.base;
            best = r.span.len();
        }
    }
    base
}

/// The names of every region containing `range`, outermost (largest span) first. Empty at
/// file scope.
pub fn module_path_of(regions: &[ModuleRegion], range: &Range<usize>) -> Vec<String> {
    let mut containing: Vec<&ModuleRegion> = regions
        .iter()
        .filter(|r| contains(&r.span, range))
        .collect();
    containing.sort_by_key(|r| std::cmp::Reverse(r.span.len()));
    containing.into_iter().map(|r| r.name.clone()).collect()
}

/// A definition's declared visibility: public, private, private to its own file, or
/// unknown where the language marks nothing per definition. Unknown reads as public, the
/// safe direction. A file-private definition is private, and no other file reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Visibility {
    Public,
    Private,
    Unknown,
    File,
}

/// A top-level definition somewhere in the corpus: the index of the file it lives in, its
/// node, the bound name, kind and namespace, the enclosing module path (outermost first),
/// the callable unit it belongs to, its 1-based line, its declared visibility, whether it is
/// an external-entry root, and the class its innermost enclosing region extends ("" for
/// none).
///
/// An external root is a definition a construct the analyzer cannot expand consumes (a
/// macro, decorator, annotation, attribute) or the runtime calls by name, so reachability
/// roots from it rather than judging it dead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CorpusDef {
    pub file: usize,
    pub id: NodeId,
    pub name: String,
    pub kind: DefKind,
    pub namespace: Namespace,
    pub module_path: Vec<String>,
    pub unit: Option<usize>,
    pub line: usize,
    pub visibility: Visibility,
    pub external_root: bool,
    pub base: String,
}

/// Definition kinds that name a top-level, corpus-visible symbol. Locals bind inside a
/// function scope and never reach another file.
pub fn is_symbol_kind(kind: DefKind) -> bool {
    matches!(
        kind,
        DefKind::Function | DefKind::Struct | DefKind::Macro | DefKind::Class | DefKind::Const
    )
}

/// Definition kinds that name a type, the symbols a same-package reference resolves to.
pub fn is_type_kind(kind: DefKind) -> bool {
    matches!(kind, DefKind::Struct | DefKind::Class)
}

/// The top-level definitions of `file`, the `at`-th of its corpus. A definition is
/// top-level when its owning scope, hoisted for functions and types, is a namespace: the
/// file root or a module region. That excludes a helper defined inside another function.
pub fn file_symbols(at: usize, file: &FileDigest) -> Vec<CorpusDef> {
    let caps = file.index().scope_captures();
    let flat = file.tree();
    let source = file.source();
    let captures = file.linkage();
    let regions = captures.regions();
    let link = linkage(file.language());
    let lookup = UnitLookup::new(file.view());
    let by_namespace = link.is_some_and(|l| l.has(LinkageFlag::NamespaceLookup));
    let mut out = Vec::new();
    for d in top_level_definitions(caps, flat, regions) {
        let range = flat.byte_range(d.node());
        let external = captures.is_external_root(d.node())
            || link.is_some_and(|l| (l.external_root)(flat, source, d.node()));
        let module_path = if by_namespace {
            definition_path(flat, source, regions, d.node())
        } else {
            module_path_of(regions, &range)
        };
        out.push(CorpusDef {
            file: at,
            id: d.node(),
            name: name_text(flat, d.node(), source).to_owned(),
            kind: d.kind(),
            namespace: d.namespace(),
            module_path,
            unit: lookup.definition_owner(d.node()),
            line: line_of(flat, d.node()),
            visibility: link.map_or(Visibility::Unknown, |l| {
                (l.visibility)(flat, source, d.node())
            }),
            external_root: external,
            base: region_base(regions, &range).to_owned(),
        });
    }
    out
}

/// The symbol definitions of `caps` at the top level: those whose owning scope, hoisted for
/// functions and types, is the file root or a module `regions` names. That excludes a
/// helper defined inside another function.
pub(crate) fn top_level_definitions<'c>(
    caps: &'c ScopeCaptures,
    flat: &FlatTree,
    regions: &[ModuleRegion],
) -> Vec<&'c Definition> {
    let Some(root) = root_scope(caps.scopes()) else {
        return Vec::new();
    };
    caps.definitions()
        .iter()
        .filter(|d| {
            if !is_symbol_kind(d.kind()) {
                return false;
            }
            let range = flat.byte_range(d.node());
            caps.definition_scope(d, range).is_some_and(|owner| {
                let owner = caps.scopes()[owner].byte_range();
                owner == root || regions.iter().any(|r| r.span == owner)
            })
        })
        .collect()
}

/// The span of the widest scope, the earliest among equals: the file's root scope.
fn root_scope(scopes: &[ScopeEntry]) -> Option<Range<usize>> {
    scopes
        .iter()
        .enumerate()
        .max_by(|(i, a), (j, b)| {
            a.byte_range()
                .len()
                .cmp(&b.byte_range().len())
                .then(j.cmp(i))
        })
        .map(|(_, s)| s.byte_range())
}

/// No per-definition marker: every symbol is unknown, read as public.
fn no_visibility(_: &FlatTree, _: &str, _: NodeId) -> Visibility {
    Visibility::Unknown
}

/// Java: a class is public only when marked `public`, since the package linkage resolves
/// its same-package references; a method is private only when marked `private`, since a
/// package-private one is reached through a receiver the resolver does not follow.
fn java_visibility(flat: &FlatTree, _: &str, def: NodeId) -> Visibility {
    let Some(decl) = flat.parent(def) else {
        return Visibility::Unknown;
    };
    match flat.kind_name(decl) {
        "class_declaration" if has_modifier(flat, decl, "public") => Visibility::Public,
        "class_declaration" => Visibility::Private,
        "method_declaration" if has_modifier(flat, decl, "private") => Visibility::Private,
        _ => Visibility::Public,
    }
}

/// Whether a declaration's `modifiers` child holds a keyword node of kind `keyword`.
fn has_modifier(flat: &FlatTree, decl: NodeId, keyword: &str) -> bool {
    flat.children(decl)
        .filter(|&c| flat.kind_name(c) == "modifiers")
        .any(|c| flat.children(c).any(|m| flat.kind_name(m) == keyword))
}

/// Lua: a `local function` or `local` name is private to its file; a global function or a
/// member of a table is reachable from outside it. A `local` declaration holds its names in
/// a list, directly or under the assignment giving them values.
fn lua_visibility(flat: &FlatTree, _: &str, def: NodeId) -> Visibility {
    let local = flat
        .parent(def)
        .is_some_and(|holder| match flat.kind_name(holder) {
            "function_declaration" => flat.children(holder).any(|c| flat.kind_name(c) == "local"),
            "variable_list" => flat
                .ancestors(holder)
                .take(2)
                .any(|n| flat.kind_name(n) == "variable_declaration"),
            _ => false,
        });
    if local {
        Visibility::Private
    } else {
        Visibility::Public
    }
}

/// Zig: a declaration marked `pub` is public, any other private to its file.
fn zig_visibility(flat: &FlatTree, _: &str, def: NodeId) -> Visibility {
    let public = flat
        .parent(def)
        .is_some_and(|decl| flat.children(decl).any(|c| flat.kind_name(c) == "pub"));
    if public {
        Visibility::Public
    } else {
        Visibility::Private
    }
}

/// C#: a type or method is reached from outside the file unless its access is `private`
/// or, for a type, `internal`, where an unmarked one is `internal` at namespace level and
/// `private` nested in a type. An unmarked method is `private` too, except in an interface.
/// An `internal` or `protected` method, and an explicit interface implementation, is
/// reached through a receiver the resolver does not follow, so it reads as public.
fn csharp_visibility(flat: &FlatTree, source: &str, def: NodeId) -> Visibility {
    let Some(decl) = flat.parent(def) else {
        return Visibility::Unknown;
    };
    let modifiers: Vec<&str> = flat
        .children(decl)
        .filter(|&c| flat.kind_name(c) == "modifier")
        .map(|c| flat.text(c, source))
        .collect();
    let has = |m: &str| modifiers.contains(&m);
    let in_interface = || {
        flat.parent(decl)
            .and_then(|body| flat.parent(body))
            .is_some_and(|t| flat.kind_name(t) == "interface_declaration")
    };
    let public = match flat.kind_name(decl) {
        "class_declaration"
        | "struct_declaration"
        | "record_declaration"
        | "interface_declaration"
        | "enum_declaration"
        | "delegate_declaration" => has("public") || has("protected"),
        "method_declaration" => {
            has("protected")
                || (!has("private")
                    && (has("public")
                        || has("internal")
                        || in_interface()
                        || flat
                            .children(decl)
                            .any(|c| flat.kind_name(c) == "explicit_interface_specifier")))
        }
        _ => true,
    };
    if public {
        Visibility::Public
    } else {
        Visibility::Private
    }
}

/// Swift: a type or top-level declaration is `internal` unless marked, private to its
/// module, so it is reached from outside only when `public` or `open`. A member is reached
/// through a receiver the resolver does not follow, or satisfies a protocol, so it is public
/// unless `private` or `fileprivate`. Those keep a declaration in its file, and so does a
/// `private` or `fileprivate` extension around it, which declares no conformance. A
/// file-private type's conformance may still lean on such an extension's members, so they
/// stay public there. A protocol requirement is reached through the protocol.
fn swift_visibility(flat: &FlatTree, source: &str, def: NodeId) -> Visibility {
    let Some(mut decl) = flat.parent(def) else {
        return Visibility::Unknown;
    };
    if flat.kind_name(decl) == "pattern" {
        let Some(property) = flat.parent(decl) else {
            return Visibility::Unknown;
        };
        decl = property;
    }
    let access = |n: NodeId| -> Vec<&str> {
        flat.children(n)
            .filter(|&c| flat.kind_name(c) == "modifiers")
            .flat_map(|m| flat.children(m))
            .filter(|&c| flat.kind_name(c) == "visibility_modifier")
            .map(|c| flat.text(c, source))
            .collect()
    };
    let file_private = |n: NodeId| {
        access(n)
            .iter()
            .any(|&m| m == "private" || m == "fileprivate")
    };
    let named = |n: NodeId, kind: &str| {
        flat.children(n)
            .find(|&c| flat.kind_name(c) == kind)
            .and_then(|c| {
                flat.descendants(c)
                    .filter(|&t| flat.kind_name(t) == "type_identifier")
                    .last()
            })
            .map(|t| flat.text(t, source))
    };
    let file_private_type = |name: &str| {
        let root = flat.ancestors(decl).last().unwrap_or(decl);
        flat.descendants(root).any(|n| {
            flat.kind_name(n) == "class_declaration"
                && named(n, "type_identifier") == Some(name)
                && file_private(n)
        })
    };
    for n in flat.ancestors(decl) {
        let Some(extended) = named(n, "user_type") else {
            continue;
        };
        let is_extension = flat.children(n).any(|c| flat.kind_name(c) == "extension");
        if is_extension && file_private(n) && !file_private_type(extended) {
            return Visibility::File;
        }
    }
    if file_private(decl) {
        return Visibility::File;
    }
    let own = access(decl);
    let public = match flat.parent(decl).map(|p| flat.kind_name(p)) {
        Some("protocol_body" | "class_body" | "enum_class_body") => true,
        _ => own.iter().any(|&m| m == "public" || m == "open"),
    };
    if public {
        Visibility::Public
    } else {
        Visibility::Private
    }
}

/// PHP: only a method marked `private` is private.
fn php_visibility(flat: &FlatTree, source: &str, def: NodeId) -> Visibility {
    let Some(decl) = flat.parent(def) else {
        return Visibility::Unknown;
    };
    if flat.kind_name(decl) != "method_declaration" {
        return Visibility::Public;
    }
    match flat
        .children(decl)
        .find(|&c| flat.kind_name(c) == "visibility_modifier")
    {
        Some(m) if flat.text(m, source).contains("private") => Visibility::Private,
        _ => Visibility::Public,
    }
}

/// Rust: a `visibility_modifier` on the declaration is public, its absence module-private.
fn rust_visibility(flat: &FlatTree, _: &str, def: NodeId) -> Visibility {
    let Some(decl) = flat.parent(def) else {
        return Visibility::Unknown;
    };
    if flat
        .children(decl)
        .any(|c| flat.kind_name(c) == "visibility_modifier")
    {
        Visibility::Public
    } else {
        Visibility::Private
    }
}

/// C and C++: a `static` free function has internal linkage, visible only in its file.
fn static_visibility(flat: &FlatTree, source: &str, def: NodeId) -> Visibility {
    let Some(fdef) = flat
        .ancestors(def)
        .find(|&a| flat.kind_name(a) == "function_definition")
    else {
        return Visibility::Public;
    };
    let is_static = flat.children(fdef).any(|c| {
        flat.kind_name(c) == "storage_class_specifier" && flat.text(c, source).contains("static")
    });
    if is_static {
        Visibility::Private
    } else {
        Visibility::Public
    }
}

/// C++: a function in an anonymous namespace has internal linkage, as a `static` one does. A
/// type there reads as a C type does, since a qualifier naming it, `T::f`, is no reference.
fn cpp_visibility(flat: &FlatTree, source: &str, def: NodeId) -> Visibility {
    let mut ancestors = flat.ancestors(def);
    let in_function = ancestors
        .by_ref()
        .any(|a| flat.kind_name(a) == "function_definition");
    let anonymous =
        ancestors.any(|a| flat.kind_name(a) == "namespace_definition" && is_anonymous(flat, a));
    if in_function && anonymous {
        Visibility::Private
    } else {
        static_visibility(flat, source, def)
    }
}

/// Ruby: methods are public until a bare `private` or `protected` statement in the class
/// body toggles the ones after it; `public` toggles back. A bare identifier statement, not
/// a `private :sym` call, which parses as a call.
fn ruby_visibility(flat: &FlatTree, source: &str, def: NodeId) -> Visibility {
    let Some(method) = flat.parent(def) else {
        return Visibility::Unknown;
    };
    let Some(body) = flat
        .parent(method)
        .filter(|&b| flat.kind_name(b) == "body_statement")
    else {
        return Visibility::Public;
    };
    let mut current = Visibility::Public;
    for c in flat.children(body) {
        if flat.kind_name(c) == "identifier" {
            match name_text(flat, c, source) {
                "private" | "protected" => current = Visibility::Private,
                "public" => current = Visibility::Public,
                _ => {}
            }
        } else if c == method {
            return current;
        }
    }
    current
}

/// The Elixir calls that define a function, each with whether it defines a private one.
const ELIXIR_DEFINERS: [(&str, bool); 7] = [
    ("def", false),
    ("defp", true),
    ("defmacro", false),
    ("defmacrop", true),
    ("defguard", false),
    ("defguardp", true),
    ("defdelegate", false),
];

/// Elixir: a function defined by `defp`, `defmacrop` or `defguardp` is private to its module,
/// any other public. The definer is the nearest call around the name whose target names one.
fn elixir_visibility(flat: &FlatTree, source: &str, def: NodeId) -> Visibility {
    let private = flat.ancestors(def).find_map(|call| {
        let target = flat.first_child(call)?;
        let text = flat.text(target, source);
        ELIXIR_DEFINERS
            .iter()
            .find(|(name, _)| *name == text)
            .map(|&(_, private)| private)
    });
    match private {
        Some(true) => Visibility::Private,
        Some(false) => Visibility::Public,
        None => Visibility::Unknown,
    }
}

/// A language with no wrapping construct or runtime hook that consumes a definition.
fn no_external_root(_: &FlatTree, _: &str, _: NodeId) -> bool {
    false
}

/// Base and stdlib macros that wrap an ordinary definition without handing it to external
/// machinery, so they do not root. Any other macro is assumed to consume what it wraps.
const JULIA_TRANSPARENT_MACROS: [&str; 10] = [
    "@inline",
    "@noinline",
    "@generated",
    "@propagate_inbounds",
    "@assume_effects",
    "@doc",
    "@eval",
    "@static",
    "@kwdef",
    "@enum",
];

/// Julia: the runtime calls a module's `__init__`, and a macro consumes a definition when
/// walking out from the name reaches a `macrocall_expression` before a body scope, so
/// `@GET function h(req) ... end` roots `h` while a helper inside `@testitem begin ... end`
/// does not.
fn julia_external_root(flat: &FlatTree, source: &str, def: NodeId) -> bool {
    if name_text(flat, def, source) == "__init__" {
        return true;
    }
    for n in flat.ancestors(def) {
        match flat.kind_name(n) {
            "block" | "compound_statement" => return false,
            "macrocall_expression" => {
                let name = flat
                    .first_child(n)
                    .map_or("", |c| name_text(flat, c, source));
                return !JULIA_TRANSPARENT_MACROS.contains(&name);
            }
            _ => {}
        }
    }
    false
}

/// How a language writes a reference into a namespace, for the languages whose splice
/// carries namespaces. A definition inside a Julia `module` never joins the includer's
/// namespace, so a caller writes `Mod.name`. `access` is the node kind of a qualified
/// access, `separator` what joins the namespace to the name. `macro_name`, where set, is the
/// node kind wrapping a macro's name on the name side of an access: Julia's
/// `macro_identifier` in `Mod.@name`. `whole_path` keeps every module a qualifier names, for
/// a language whose module model reads a name's first component, Elixir's `__MODULE__.A.f`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModuleAccess {
    pub access: &'static str,
    pub separator: &'static str,
    pub macro_name: Option<&'static str>,
    pub whole_path: bool,
}

/// The modules the qualifier before the name `node` names, outermost first: `[M, N]` for
/// `f` in `M.N.f`, or for `m` in `M.N.@m` and `@M.N.m`, whose access is one flat node.
/// `None` when `node` is not the name side of a qualified access, which keeps `Mod` in
/// `Mod.f` bare.
fn qualifier_components(
    flat: &FlatTree,
    node: NodeId,
    access: &ModuleAccess,
) -> Option<Vec<NodeId>> {
    let mut name = node;
    let mut parent = flat.parent(node)?;
    if Some(flat.kind_name(parent)) == access.macro_name {
        name = parent;
        parent = flat.parent(parent)?;
    }
    if flat.kind_name(parent) != access.access || flat.children(parent).last() != Some(name) {
        return None;
    }
    let mut path = Vec::new();
    for qualifier in flat.named_children(parent).take_while(|&c| c != name) {
        push_components(flat, qualifier, access, &mut path);
    }
    (!path.is_empty()).then_some(path)
}

/// Appends the components `qualifier` spells to `path`, an access's own in order.
fn push_components(
    flat: &FlatTree,
    qualifier: NodeId,
    access: &ModuleAccess,
    path: &mut Vec<NodeId>,
) {
    if flat.kind_name(qualifier) == access.access {
        for part in flat.named_children(qualifier) {
            push_components(flat, part, access, path);
        }
    } else {
        path.push(qualifier);
    }
}

/// The name `node` resolves under across the file boundary. A reference qualified by a
/// namespace (`Mod.f`) resolves under the qualified form; a bare one under its own name.
/// This also keeps a field read (`row.total`) from resolving as a bare `total`: the two are
/// the same syntax, and a value's field matches no namespace. Only the innermost module is
/// read unless the access keeps the [`ModuleAccess::whole_path`], since a definition's module
/// path is per file and the outer modules can be declared in another.
pub fn reference_name(
    view: &FileView<'_>,
    access: Option<&ModuleAccess>,
    node: NodeId,
    name: &str,
) -> String {
    let (flat, source) = (view.flat, view.source);
    let qualified = access.and_then(|access| {
        let components = qualifier_components(flat, node, access)?;
        let kept = if access.whole_path {
            &components[..]
        } else {
            &components[components.len() - 1..]
        };
        let mut qualified = String::new();
        for &c in kept {
            qualified.push_str(name_text(flat, c, source));
            qualified.push_str(access.separator);
        }
        qualified.push_str(name);
        Some(qualified)
    });
    qualified.unwrap_or_else(|| name.to_owned())
}

/// Each reference `view` left unbound that a qualified access names into a module the same
/// file defines, `M.f` beside `module M`, paired with that module's definition of the name.
/// The scope walk misses it because the module's scope does not enclose the reference. The
/// qualifier resolves outward from the modules around the reference, then without its
/// leading modules, which can be `Main` or declared in another file.
pub(crate) fn module_bindings(
    view: &FileView<'_>,
    regions: &[ModuleRegion],
    access: &ModuleAccess,
) -> Vec<(NodeId, NodeId)> {
    let (flat, source) = (view.flat, view.source);
    let caps = view.index.scope_captures();
    let members = module_members(view, regions);
    if members.is_empty() {
        return Vec::new();
    }
    caps.references()
        .iter()
        .filter(|r| {
            let n = r.node();
            !caps.is_definition(n)
                && view.index.binding(n).is_none()
                && view.index.import(n).is_none()
        })
        .filter_map(|r| {
            let qualifier = qualifier_path(flat, source, r.node(), access)?;
            let around = module_path_of(regions, &r.byte_range());
            (0..qualifier.len()).find_map(|from| {
                (0..=around.len()).rev().find_map(|depth| {
                    let path = around[..depth]
                        .iter()
                        .map(String::as_str)
                        .chain(qualifier[from..].iter().copied());
                    let key = (path.map(str::to_owned).collect(), r.name(source));
                    let defs = members.get(&key)?;
                    let &(_, d) = defs.iter().find(|&&(ns, _)| reaches(r.namespace(), ns))?;
                    Some((r.node(), d))
                })
            })
        })
        .collect()
}

/// The definitions a file binds directly in its modules, by module path and name, each
/// with its namespace, in definition order.
type ModuleMembers<'s> = HashMap<(Vec<String>, &'s str), Vec<(Namespace, NodeId)>>;

/// The [`ModuleMembers`] of `view` in the module `regions`.
fn module_members<'s>(view: &FileView<'s>, regions: &[ModuleRegion]) -> ModuleMembers<'s> {
    let (flat, source) = (view.flat, view.source);
    let caps = view.index.scope_captures();
    let mut members = HashMap::new();
    for d in caps.definitions() {
        let Some(owner) = caps.definition_scope(d, flat.byte_range(d.node())) else {
            continue;
        };
        let span = caps.scopes()[owner].byte_range();
        if regions.iter().any(|r| r.span == span) {
            let name = name_text(flat, d.node(), source);
            members
                .entry((module_path_of(regions, &span), name))
                .or_insert_with(Vec::new)
                .push((d.namespace(), d.node()));
        }
    }
    members
}

/// The modules a qualified access names before `node`, its last component: `[B, M]` for `Q`
/// in `B.M.Q`. `None` when `node` is no qualified access's last component.
fn qualifier_path<'s>(
    flat: &FlatTree,
    source: &'s str,
    node: NodeId,
    access: &ModuleAccess,
) -> Option<Vec<&'s str>> {
    let components = qualifier_components(flat, node, access)?;
    Some(
        components
            .into_iter()
            .map(|c| name_text(flat, c, source))
            .collect(),
    )
}

/// How a linkage model lets one file see another's names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkageModel {
    /// Included files join one namespace (Julia `include`, C `#include`).
    Splice,
    /// Named or whole-module names come in by import (Python, JS).
    Import,
    /// A package directory shares its names (Go).
    Directory,
    /// An import model plus the same-directory types resolved without an import (Java).
    Package,
    /// A file sees the types of the namespaces it declares, those enclosing them, and those
    /// its imports open, wherever their files sit (C#).
    Namespace,
    /// A module is named in its source, wherever its file sits, and a file reaches its
    /// functions by that name, by the name an alias binds, or bare through an import
    /// (Elixir).
    Module,
}

/// A language's linkage. `resolve_target` maps a declared include or import string to the
/// corpus files it names; `is_exported` decides whether a definition is visible outside its
/// file; `is_public` whether it is part of the corpus's public API, the surface
/// reachability roots from; `visibility` reads a definition's declared modifier;
/// `external_root` whether something the source never shows calling consumes it; `access`
/// how a reference qualifies a namespace, where the language reaches one that way.
///
/// `external_linkage`, where set, makes a splice a translation unit. A definition is then
/// visible from the files that reach its own along include edges, in the include direction,
/// and across the rest of the inclusion component only when the linker joins it. Unset, a
/// splice shares every file-scope name across its component, unless the language has
/// [`LinkageFlag::SplicePerRoot`]. `flags` lists that and the language's other traits.
///
/// Visible to another file and public are different questions: a Julia name is visible
/// across an `include` splice without being exported.
#[derive(Clone, Copy)]
pub struct Linkage {
    pub model: LinkageModel,
    pub resolve_target: fn(&str, &str, &CorpusPaths) -> Vec<usize>,
    pub is_exported: fn(&CorpusDef, &BTreeSet<String>) -> bool,
    pub is_public: fn(&CorpusDef, &BTreeSet<String>) -> bool,
    pub visibility: fn(&FlatTree, &str, NodeId) -> Visibility,
    pub external_root: fn(&FlatTree, &str, NodeId) -> bool,
    pub access: Option<ModuleAccess>,
    pub external_linkage: Option<fn(&CorpusDef) -> bool>,
    /// The namespace a [`LinkageModel::Namespace`] file's path puts its declarations in,
    /// for a language whose source declares none (Swift's module).
    pub module_of_path: Option<fn(&Path) -> String>,
    pub flags: &'static [LinkageFlag],
}

impl Linkage {
    pub fn has(&self, flag: LinkageFlag) -> bool {
        self.flags.contains(&flag)
    }
}

/// A trait of a language's linkage that most languages lack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkageFlag {
    /// A file in a splice sees only the files it shares a root with, its includers and what
    /// they and it include, so two scripts including one setup file stay apart.
    SplicePerRoot,
    /// `a/b.rs` is the module whose submodules sit in `a/b/`, so the file belongs with that
    /// directory.
    RootsNamesakeDir,
    /// A class calls the members of the classes it extends or mixes in bare, so a file sees
    /// the members of its classes' ancestors.
    InheritsMembers,
    /// The language rejects a variable and a function sharing a name in one scope. A scope
    /// table holding both then means a macro scoped each apart, so a reference to the
    /// variable may name the function.
    OneBindingPerName,
    /// A module-level declaration's initializer runs only when something uses the
    /// declaration, so the names it reads are used only through it.
    DeclarationsRunOnUse,
    /// Every top-level declaration of a namespace, a function or a variable as well as a
    /// type, is visible across the namespace's files.
    NamespaceSharesTopLevel,
    /// A project file can open a namespace in every file, which no source shows, so a type
    /// name no namespace reaches resolves to the same-named types anywhere.
    ProjectOpensNamespaces,
    /// A member may sit anywhere in its file and still be reached, through a value as a
    /// Swift `fileprivate` one is, or bare from another part of its type, so a reference no
    /// scope binds reaches each definition of that name in its file.
    MembersReachFileWide,
    /// A linked program holds one definition of each external name, so a name defined in
    /// several files names rival programs or builds, and a reference reaches those one build
    /// of its file links. C++ overloads and namespaces let same-named functions coexist.
    OneDefinitionPerName,
    /// An angle-bracket include searches only the include paths a build passes, which the
    /// corpus's own includes imply.
    IncludePaths,
    /// A reference finds a namespace's members through C++ name lookup: qualified by the
    /// namespace, or bare from inside it or where a `using` opens it. The namespace narrows
    /// the definitions a name reaches, and a member of a class is no namespace's.
    NamespaceLookup,
}

impl std::fmt::Debug for Linkage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Linkage")
            .field("model", &self.model)
            .field("access", &self.access)
            .finish_non_exhaustive()
    }
}

// deadhead-ignore: parameter_count -- the constructor `LINKAGES` fills: the five rules every language sets, the rest defaulted
const fn link(
    model: LinkageModel,
    resolve_target: fn(&str, &str, &CorpusPaths) -> Vec<usize>,
    is_exported: fn(&CorpusDef, &BTreeSet<String>) -> bool,
    is_public: fn(&CorpusDef, &BTreeSet<String>) -> bool,
    visibility: fn(&FlatTree, &str, NodeId) -> Visibility,
) -> Linkage {
    Linkage {
        model,
        resolve_target,
        is_exported,
        is_public,
        visibility,
        external_root: no_external_root,
        access: None,
        external_linkage: None,
        module_of_path: None,
        flags: &[],
    }
}

/// Every language with a linkage, by name. A language missing here sees nothing across
/// the file boundary.
pub static LINKAGES: [(&str, Linkage); 16] = {
    use LinkageModel::{Directory, Import, Module, Namespace, Package, Splice};
    [
        (
            "julia",
            Linkage {
                external_root: julia_external_root,
                flags: &[LinkageFlag::SplicePerRoot, LinkageFlag::OneBindingPerName],
                access: Some(ModuleAccess {
                    access: "field_expression",
                    separator: ".",
                    macro_name: Some("macro_identifier"),
                    whole_path: false,
                }),
                ..link(
                    Splice,
                    julia_resolve,
                    splice_exported,
                    in_export_list,
                    no_visibility,
                )
            },
        ),
        (
            "c",
            Linkage {
                external_linkage: Some(links_function),
                flags: &[LinkageFlag::IncludePaths, LinkageFlag::OneDefinitionPerName],
                ..link(
                    Splice,
                    include_resolve,
                    splice_exported,
                    modifier_public,
                    static_visibility,
                )
            },
        ),
        (
            "cpp",
            Linkage {
                external_linkage: Some(links_function),
                flags: &[LinkageFlag::IncludePaths, LinkageFlag::NamespaceLookup],
                ..link(
                    Splice,
                    include_resolve,
                    namespace_member_exported,
                    modifier_public,
                    cpp_visibility,
                )
            },
        ),
        (
            "ruby",
            Linkage {
                flags: &[LinkageFlag::InheritsMembers],
                ..link(
                    Splice,
                    ruby_resolve,
                    splice_exported,
                    modifier_public,
                    ruby_visibility,
                )
            },
        ),
        (
            "go",
            link(
                Directory,
                no_resolve,
                import_exported,
                capitalized_public,
                no_visibility,
            ),
        ),
        (
            "lua",
            Linkage {
                access: Some(ModuleAccess {
                    access: "dot_index_expression",
                    separator: ".",
                    macro_name: None,
                    whole_path: false,
                }),
                ..link(
                    Import,
                    lua_resolve,
                    member_exported,
                    modifier_public,
                    lua_visibility,
                )
            },
        ),
        (
            "python",
            link(
                Import,
                python_resolve,
                import_exported,
                underscore_public,
                no_visibility,
            ),
        ),
        (
            "javascript",
            link(
                Import,
                js_resolve,
                in_export_list,
                in_export_list,
                no_visibility,
            ),
        ),
        (
            "typescript",
            link(
                Import,
                js_resolve,
                in_export_list,
                in_export_list,
                no_visibility,
            ),
        ),
        (
            "rust",
            Linkage {
                flags: &[LinkageFlag::RootsNamesakeDir],
                ..link(
                    Import,
                    rust_resolve,
                    import_exported,
                    modifier_public,
                    rust_visibility,
                )
            },
        ),
        (
            "java",
            link(
                Package,
                java_resolve,
                import_exported,
                modifier_public,
                java_visibility,
            ),
        ),
        (
            "csharp",
            Linkage {
                flags: &[LinkageFlag::ProjectOpensNamespaces],
                ..link(
                    Namespace,
                    no_resolve,
                    import_exported,
                    modifier_public,
                    csharp_visibility,
                )
            },
        ),
        (
            "swift",
            Linkage {
                module_of_path: Some(swiftpm_module),
                flags: &[
                    LinkageFlag::NamespaceSharesTopLevel,
                    LinkageFlag::MembersReachFileWide,
                ],
                ..link(
                    Namespace,
                    no_resolve,
                    import_exported,
                    modifier_public,
                    swift_visibility,
                )
            },
        ),
        (
            "php",
            link(
                Import,
                php_resolve,
                import_exported,
                modifier_public,
                php_visibility,
            ),
        ),
        (
            "zig",
            Linkage {
                access: Some(ModuleAccess {
                    access: "field_expression",
                    separator: ".",
                    macro_name: None,
                    whole_path: false,
                }),
                flags: &[LinkageFlag::DeclarationsRunOnUse],
                ..link(
                    Import,
                    zig_resolve,
                    modifier_public,
                    modifier_public,
                    zig_visibility,
                )
            },
        ),
        (
            "elixir",
            Linkage {
                access: Some(ModuleAccess {
                    access: "dot",
                    separator: ".",
                    macro_name: None,
                    whole_path: true,
                }),
                ..link(
                    Module,
                    no_resolve,
                    modifier_public,
                    modifier_public,
                    elixir_visibility,
                )
            },
        ),
    ]
};

/// The linkage of the language named `language`.
pub fn linkage(language: &str) -> Option<&'static Linkage> {
    LINKAGES
        .iter()
        .find(|(name, _)| *name == language)
        .map(|(_, l)| l)
}

/// Whether `f`'s language links by module name.
pub(crate) fn links_by_module(f: &FileDigest) -> bool {
    linkage(f.language()).is_some_and(|l| l.model == LinkageModel::Module)
}

/// A spliced file's top-level names join the includer's namespace; a name inside a nested
/// module does not.
fn splice_exported(def: &CorpusDef, _: &BTreeSet<String>) -> bool {
    def.module_path.is_empty()
}

/// C++: a namespace hides no name from another file. A reference names a member through
/// the namespace, which [`LinkageFlag::NamespaceLookup`] reads.
fn namespace_member_exported(_: &CorpusDef, _: &BTreeSet<String>) -> bool {
    true
}

/// C and C++: the linker joins a function that is not `static` across translation units.
/// Every other definition, a type or a `static` function, reaches only the files including
/// its own.
fn links_function(def: &CorpusDef) -> bool {
    def.kind == DefKind::Function
        && !matches!(def.visibility, Visibility::Private | Visibility::File)
}

/// No export marker: an imported top-level name is visible, the import list gates it.
fn import_exported(_: &CorpusDef, _: &BTreeSet<String>) -> bool {
    true
}

/// Named by the export list (Julia `export`/`public`, JS/TS `export`), which makes a name
/// public, and in JavaScript also the only names visible to an importer. The export set is
/// the inclusion component's for a splice, so a name exported from the module file is
/// public for the spliced file defining it.
fn in_export_list(def: &CorpusDef, exports: &BTreeSet<String>) -> bool {
    exports.contains(&def.name)
}

/// Lua: a module is the table its file returns, so a requiring file reaches only the
/// functions stored in a table, never the module's locals or globals.
fn member_exported(def: &CorpusDef, _: &BTreeSet<String>) -> bool {
    def.namespace == Namespace::Members
}

/// Python: public unless the name leads with an underscore.
fn underscore_public(def: &CorpusDef, _: &BTreeSet<String>) -> bool {
    !def.name.starts_with('_')
}

/// Go: exported, and so public, when the name starts with an uppercase letter.
fn capitalized_public(def: &CorpusDef, _: &BTreeSet<String>) -> bool {
    def.name.chars().next().is_some_and(char::is_uppercase)
}

/// Public unless the declared visibility marks it private; unknown reads as public, so
/// `:unreferenced` never fires on a guess.
fn modifier_public(def: &CorpusDef, _: &BTreeSet<String>) -> bool {
    !matches!(def.visibility, Visibility::Private | Visibility::File)
}

/// The corpus file paths, `/`-separated, with a basename index. The splice and
/// relative-path resolvers test membership directly; the absolute-path resolvers (Rust,
/// Java, PHP) match a path suffix, which the index turns from a full scan into a lookup
/// keyed by the last component. A path's index is its file's index in the corpus.
#[derive(Clone, Debug, Default)]
pub struct CorpusPaths {
    paths: Vec<String>,
    index: HashMap<String, usize>,
    by_basename: HashMap<String, Vec<usize>>,
    js_aliases: JsAliases,
    include_roots: HashSet<String>,
}

impl CorpusPaths {
    /// The corpus `paths` form, each converted to `/` separators and normalised as the
    /// resolvers' joins are, so a root given as `.` or `./src` still matches, in the order
    /// given.
    pub fn new<S: AsRef<str>>(paths: impl IntoIterator<Item = S>) -> Self {
        let mut out = Self::default();
        for p in paths {
            let p = normpath(&to_posix(p.as_ref()));
            let i = out.paths.len();
            out.by_basename
                .entry(posix_basename(&p).to_owned())
                .or_default()
                .push(i);
            out.index.entry(p.clone()).or_insert(i);
            out.paths.push(p);
        }
        out
    }

    /// The corpus `files` form, indexed as `files`, with the module aliases the
    /// TypeScript and JavaScript project configs above them declare and the include paths
    /// the scan's `roots` and its C and C++ includes imply.
    pub fn from_files(files: &[FileDigest], roots: &[PathBuf]) -> Self {
        let mut out = Self::new(files.iter().map(|f| f.path().to_string_lossy()));
        out.js_aliases = JsAliases::load(out.paths.iter().map(String::as_str));
        let includes = files
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                linkage(f.language()).is_some_and(|l| l.has(LinkageFlag::IncludePaths))
            })
            .flat_map(|(i, f)| {
                f.linkage()
                    .includes()
                    .iter()
                    .map(move |t| (i, t.path.as_str()))
            });
        out.add_include_roots(roots, includes);
        out
    }

    /// Records the include paths a build passes, which deadhead never sees, as the corpus
    /// implies them. Each scan root is one, as a build's `-I.` names its project's top: a
    /// directory named, or a named file's parent. So is `D` for every include, the `i`-th
    /// file's `target`, whose path of two or more components resolves to the corpus file
    /// `D/path`.
    fn add_include_roots<'a>(
        &mut self,
        scan_roots: &[PathBuf],
        includes: impl IntoIterator<Item = (usize, &'a str)>,
    ) {
        let mut roots: HashSet<String> = includes
            .into_iter()
            .filter_map(|(i, target)| self.implied_root(target, self.path(i)))
            .collect();
        roots.extend(scan_roots.iter().map(|r| self.scan_root_dir(r)));
        self.include_roots = roots;
    }

    /// The directory the scan root `root` names, `/`-separated as corpus paths are: the root
    /// itself, or its parent when it is a corpus file.
    fn scan_root_dir(&self, root: &Path) -> String {
        let root = normpath(&to_posix(&root.to_string_lossy()));
        let dir = if self.index_of(&root).is_some() {
            posix_dirname(&root)
        } else {
            &root
        };
        if dir == "." {
            String::new()
        } else {
            dir.to_owned()
        }
    }

    /// The include path `D` the build must pass for `target`, included from `from`, to reach
    /// the one file it resolves to as `D/path`: beside the includer or by path suffix for a
    /// quoted include, the one file ending in the path for an angle-bracket one. A
    /// one-component path implies nothing, since any directory holding a same-named file
    /// would do.
    fn implied_root(&self, target: &str, from: &str) -> Option<String> {
        let (rel, angled) = include_path(target);
        let parts: Vec<&str> = rel.split('/').collect();
        if parts.len() < 2 || parts.iter().any(|p| matches!(*p, "" | "." | "..")) {
            return None;
        }
        let found = if angled {
            self.suffix_match(&[rel.to_owned()])
        } else {
            include_resolve(target, from, self)
        };
        let [only] = found[..] else {
            return None;
        };
        Some(include_dir(self.path(only), rel).to_owned())
    }

    /// Whether `dir`, `/`-separated with no trailing `/`, is an include path the corpus
    /// implies.
    fn is_include_root(&self, dir: &str) -> bool {
        self.include_roots.contains(dir)
    }

    /// The `/`-separated path of the `i`-th file.
    pub fn path(&self, i: usize) -> &str {
        &self.paths[i]
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// The index of the file at `path`, `/`-separated.
    pub fn index_of(&self, path: &str) -> Option<usize> {
        self.index.get(path).copied()
    }

    /// The files whose path is one of `options` or ends in `/` and one of them, each once,
    /// in option order.
    fn suffix_match(&self, options: &[String]) -> Vec<usize> {
        let mut found = Vec::new();
        for option in options {
            let Some(cands) = self.by_basename.get(posix_basename(option)) else {
                continue;
            };
            for &i in cands {
                let p = &self.paths[i];
                let suffix = p.len() > option.len()
                    && p.ends_with(option.as_str())
                    && p.as_bytes()[p.len() - option.len() - 1] == b'/';
                if p == option || suffix {
                    push_unique(&mut found, i);
                }
            }
        }
        found
    }

    fn push_if_present(&self, found: &mut Vec<usize>, path: &str) {
        if let Some(i) = self.index_of(path) {
            push_unique(found, i);
        }
    }
}

fn push_unique(found: &mut Vec<usize>, i: usize) {
    if !found.contains(&i) {
        found.push(i);
    }
}

/// `path` with `\` separators turned into `/`, the space resolution compares paths in.
pub fn to_posix(path: &str) -> String {
    path.replace('\\', "/")
}

/// The final `/`-separated component.
fn posix_basename(path: &str) -> &str {
    path.rfind('/').map_or(path, |i| &path[i + 1..])
}

/// Everything before the final `/`-separated component, without trailing separators: ""
/// for a bare name, "/" for a file at the root.
pub fn posix_dirname(path: &str) -> &str {
    let Some(i) = path.rfind('/') else {
        return "";
    };
    let dir = path[..i].trim_end_matches('/');
    if dir.is_empty() && path.starts_with('/') {
        "/"
    } else {
        dir
    }
}

/// `dir` joined to `rel` and normalised, `.` and `..` folded, as a `/`-separated path. An
/// absolute `rel` replaces `dir`.
pub(crate) fn corpus_join(dir: &str, rel: &str) -> String {
    let joined = if dir.is_empty() || rel.starts_with('/') {
        rel.to_owned()
    } else if dir.ends_with('/') {
        format!("{dir}{rel}")
    } else {
        format!("{dir}/{rel}")
    };
    normpath(&joined)
}

/// `path` with empty and `.` components dropped and each `..` folded into the component
/// before it. A `..` with nothing to fold stays, except at the root of an absolute path.
fn normpath(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|&p| p != "..") => {
                parts.pop();
            }
            ".." if absolute => {}
            _ => parts.push(part),
        }
    }
    let body = parts.join("/");
    match (absolute, body.is_empty()) {
        (true, _) => format!("/{body}"),
        (false, true) => ".".to_owned(),
        (false, false) => body,
    }
}

fn strip_quotes<'a>(s: &'a str, quotes: &[char]) -> &'a str {
    s.trim_matches(|c| quotes.contains(&c))
}

/// A splice target (`include("path")`) is relative to the including file's directory.
fn splice_resolve(target: &str, from: &str, corpus: &CorpusPaths) -> Vec<usize> {
    let rel = strip_quotes(target, &['"', '\'']);
    let mut found = Vec::new();
    corpus.push_if_present(&mut found, &corpus_join(posix_dirname(from), rel));
    found
}

/// A Julia `include` names its file as a string, or as `joinpath` over string literals,
/// whose argument list the imports query hands over whole: `(@__DIR__, "a", "b.jl")`.
fn julia_resolve(target: &str, from: &str, corpus: &CorpusPaths) -> Vec<usize> {
    let Some(args) = target.strip_prefix('(') else {
        return splice_resolve(target, from, corpus);
    };
    let rel: Vec<&str> = args
        .trim_end_matches(')')
        .split(',')
        .map(str::trim)
        .filter(|arg| *arg != "@__DIR__")
        .map(|arg| strip_quotes(arg, &['"']))
        .collect();
    splice_resolve(&rel.join("/"), from, corpus)
}

/// A C or C++ `#include`. A quoted one looks beside the including file first, as a compiler
/// searches, else takes the corpus file whose path ends in the target, since the include
/// path (`-I`) the build passes is outside what deadhead reads. An angle-bracket one searches
/// the include path alone, so it takes only a file `D/target` for a directory `D` the corpus
/// implies is on it, and a system header no such file shadows names nothing. The includer's
/// place says nothing about an angle include, and the order of the include path is unknown,
/// so one found under two such directories names nothing either.
fn include_resolve(target: &str, from: &str, corpus: &CorpusPaths) -> Vec<usize> {
    let (rel, angled) = include_path(target);
    let candidates = corpus.suffix_match(&[rel.to_owned()]);
    if angled {
        let mut on_path = candidates
            .into_iter()
            .filter(|&i| corpus.is_include_root(include_dir(corpus.path(i), rel)));
        return match (on_path.next(), on_path.next()) {
            (Some(only), None) => vec![only],
            _ => Vec::new(),
        };
    }
    let found = splice_resolve(target, from, corpus);
    if !found.is_empty() {
        return found;
    }
    closest_include(candidates, from, corpus)
}

/// The directory `D` of `path`, a corpus path ending in the include path `rel` as `D/rel`,
/// empty for `rel` itself.
fn include_dir<'p>(path: &'p str, rel: &str) -> &'p str {
    let dir = &path[..path.len() - rel.len()];
    dir.strip_suffix('/').unwrap_or(dir)
}

/// An include's path without its delimiters, and whether the delimiters were angle brackets.
fn include_path(target: &str) -> (&str, bool) {
    match target.strip_prefix('<') {
        Some(angled) => (angled.trim_end_matches('>'), true),
        None => (strip_quotes(target, &['"']), false),
    }
}

/// The one of `candidates` a build picks: the closest to the includer, with the most leading
/// directories shared, then the most trailing ones. A tie resolves to nothing, since joining
/// two unrelated translation units costs more than one missing edge.
fn closest_include(candidates: Vec<usize>, from: &str, corpus: &CorpusPaths) -> Vec<usize> {
    let here: Vec<&str> = dir_parts(from);
    let closeness = |i: &usize| closeness(&here, &dir_parts(corpus.path(*i)));
    let best = candidates.iter().map(closeness).max();
    let mut closest = candidates
        .into_iter()
        .filter(|i| Some(closeness(i)) == best);
    match (closest.next(), closest.next()) {
        (Some(only), None) => vec![only],
        _ => Vec::new(),
    }
}

/// How close directory `there` is to `here`: the leading directories they share, then the
/// trailing ones.
fn closeness(here: &[&str], there: &[&str]) -> (usize, usize) {
    let leading = here.iter().zip(there).take_while(|(a, b)| a == b).count();
    let trailing = here
        .iter()
        .rev()
        .zip(there.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (leading, trailing)
}

/// The directory components of a `/`-separated path.
pub(crate) fn dir_parts(path: &str) -> Vec<&str> {
    posix_dirname(path)
        .split('/')
        .filter(|p| !p.is_empty())
        .collect()
}

/// A Python module: a relative import (`.util`, `..pkg.mod`) resolves against the
/// importing file's directory, one level up per dot past the first; an absolute one
/// (`a.b`) matches any corpus path ending in that module path. Each names a module file or
/// a package's `__init__.py`.
fn python_resolve(target: &str, from: &str, corpus: &CorpusPaths) -> Vec<usize> {
    let level = target.chars().take_while(|&c| c == '.').count();
    let rel = target[level..]
        .split('.')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    if level == 0 {
        return corpus.suffix_match(&[format!("{rel}.py"), format!("{rel}/__init__.py")]);
    }
    let mut base = posix_dirname(from);
    for _ in 1..level {
        base = posix_dirname(base);
    }
    let init = if rel.is_empty() {
        "__init__.py".to_owned()
    } else {
        format!("{rel}/__init__.py")
    };
    let mut found = Vec::new();
    for suffix in [format!("{rel}.py"), init] {
        corpus.push_if_present(&mut found, &corpus_join(base, &suffix));
    }
    found
}

/// The extensions an ECMAScript corpus file carries, the forms a module path is tried under.
const JS_SOURCE_EXTENSIONS: [&str; 6] = [".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx"];

/// The extensions a specifier names a compiled module under. TypeScript's ESM convention
/// names the emitted `.js` while the source is `.ts`, so such a specifier is also tried
/// with the extension dropped.
const JS_OUTPUT_EXTENSIONS: [&str; 4] = [".js", ".jsx", ".mjs", ".cjs"];

/// Lua: `require("a.b")` names `a/b.lua`, or the package `a/b/init.lua`, along a search
/// path the source does not hold, so either matches by suffix.
fn lua_resolve(target: &str, _: &str, corpus: &CorpusPaths) -> Vec<usize> {
    let rel = target.replace('.', "/");
    corpus.suffix_match(&[format!("{rel}.lua"), format!("{rel}/init.lua")])
}

/// A JavaScript or TypeScript module specifier. A relative one names a path beside the
/// importing file, and a bare one the paths its project config's `paths` or `baseUrl` map
/// it to; a bare one no config maps names a package. Each path is tried as written, under
/// each source extension, as a directory's `index`, and with a compiled extension dropped.
/// A specifier matching under several forms resolves to each.
fn js_resolve(target: &str, from: &str, corpus: &CorpusPaths) -> Vec<usize> {
    let spec = strip_quotes(target, &['"', '\'', '`']);
    let bases = if spec.starts_with('.') {
        vec![corpus_join(posix_dirname(from), spec)]
    } else {
        corpus.js_aliases.targets(from, spec)
    };
    let mut found = Vec::new();
    for base in bases {
        corpus.push_if_present(&mut found, &base);
        js_candidates(&mut found, &base, corpus);
        if let Some(stem) = JS_OUTPUT_EXTENSIONS
            .iter()
            .find_map(|ext| base.strip_suffix(ext))
        {
            js_candidates(&mut found, stem, corpus);
        }
    }
    found
}

fn js_candidates(found: &mut Vec<usize>, base: &str, corpus: &CorpusPaths) {
    for ext in JS_SOURCE_EXTENSIONS {
        corpus.push_if_present(found, &format!("{base}{ext}"));
        corpus.push_if_present(found, &corpus_join(base, &format!("index{ext}")));
    }
}

/// Ruby `require_relative` names a file relative to the requiring one, `.rb` optional.
#[allow(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "Ruby appends `.rb` unless the name already ends in exactly that"
)]
fn ruby_resolve(target: &str, from: &str, corpus: &CorpusPaths) -> Vec<usize> {
    let rel = strip_quotes(target, &['"', '\'']);
    let rel = if rel.ends_with(".rb") {
        rel.to_owned()
    } else {
        format!("{rel}.rb")
    };
    let mut found = Vec::new();
    corpus.push_if_present(&mut found, &corpus_join(posix_dirname(from), &rel));
    found
}

/// Rust `use a::b::c` puts module `a::b` in `@import.from`, so drop only the path roots and
/// resolve `a/b.rs` or `a/b/mod.rs` by suffix.
fn rust_resolve(target: &str, _: &str, corpus: &CorpusPaths) -> Vec<usize> {
    let parts: Vec<&str> = target
        .split("::")
        .filter(|p| !p.is_empty() && !matches!(*p, "crate" | "self" | "super"))
        .collect();
    if parts.is_empty() {
        return Vec::new();
    }
    let rel = parts.join("/");
    corpus.suffix_match(&[format!("{rel}.rs"), format!("{rel}/mod.rs")])
}

/// Java `import com.foo.Bar` names file `com/foo/Bar.java`, one public class per file.
fn java_resolve(target: &str, _: &str, corpus: &CorpusPaths) -> Vec<usize> {
    corpus.suffix_match(&[format!("{}.java", target.replace('.', "/"))])
}

/// PHP `use App\Foo` names file `App/Foo.php`, the PSR-4 convention.
fn php_resolve(target: &str, _: &str, corpus: &CorpusPaths) -> Vec<usize> {
    let rel = target.trim_matches('\\').replace('\\', "/");
    corpus.suffix_match(&[format!("{rel}.php")])
}

/// Zig: `@import("a/b.zig")` names a file relative to the importing one. Any other string
/// names a package, `std` or one a build script maps, which the source does not locate.
#[allow(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "Zig reads an import as a file only when it ends in exactly `.zig`"
)]
fn zig_resolve(target: &str, from: &str, corpus: &CorpusPaths) -> Vec<usize> {
    if target.ends_with(".zig") {
        splice_resolve(target, from, corpus)
    } else {
        Vec::new()
    }
}

/// Package-by-directory models resolve no target string.
fn no_resolve(_: &str, _: &str, _: &CorpusPaths) -> Vec<usize> {
    Vec::new()
}

/// Every corpus file `file`'s declared targets name, each with the 1-based line of the
/// statement naming it. A file whose language has no linkage declares nothing this way.
pub fn resolved_targets(file: &FileDigest, corpus: &CorpusPaths) -> Vec<(usize, usize)> {
    let Some(link) = linkage(file.language()) else {
        return Vec::new();
    };
    let from = to_posix(&file.path().to_string_lossy());
    file.linkage()
        .declared_targets()
        .into_iter()
        .flat_map(|(target, line)| {
            (link.resolve_target)(target, &from, corpus)
                .into_iter()
                .map(move |path| (path, line))
        })
        .collect()
}

/// The files reached from `starts` along `edges`, one step or more.
fn closure(edges: &[Vec<usize>], starts: impl IntoIterator<Item = usize>) -> BTreeSet<usize> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<usize> = starts.into_iter().collect();
    while let Some(i) = stack.pop() {
        for &j in &edges[i] {
            if seen.insert(j) {
                stack.push(j);
            }
        }
    }
    seen
}

/// Every file including `at`, directly or through another include, and the files `at`
/// compiles alongside: whatever `at` and those includers include, by the files each file
/// `includes` and is `included_by`.
pub(crate) fn include_reach(
    includes: &[Vec<usize>],
    included_by: &[Vec<usize>],
    at: usize,
) -> (BTreeSet<usize>, BTreeSet<usize>) {
    let above = closure(included_by, [at]);
    let compiled = closure(includes, above.iter().copied().chain([at]));
    (above, compiled)
}

/// The files a translation-unit file compiles with: those including it, directly or through
/// another include, and what it and they include. Each of `roots`, the file itself or an
/// includer that nothing includes, starts a translation unit.
struct CompiledWith {
    includers: BTreeSet<usize>,
    reach: BTreeSet<usize>,
    roots: Vec<usize>,
}

impl CompiledWith {
    fn holds(&self, file: usize) -> bool {
        self.includers.contains(&file) || self.reach.contains(&file)
    }
}

/// Translation-unit file `at` read against its inclusion component. A definition the linker
/// joins is visible across the component, any other only from the files `at` compiles with.
/// Either kind is named only where [`VisibilityIndex::joins`] holds.
struct TranslationUnit<'i, 'a> {
    index: &'i VisibilityIndex<'a>,
    at: usize,
    link: &'static Linkage,
    linked: fn(&CorpusDef) -> bool,
    compiled: CompiledWith,
}

impl<'a> TranslationUnit<'_, 'a> {
    fn new<'i>(
        index: &'i VisibilityIndex<'a>,
        at: usize,
        link: &'static Linkage,
        linked: fn(&CorpusDef) -> bool,
    ) -> TranslationUnit<'i, 'a> {
        let (includers, reach) = index.reach(at);
        let roots = includers
            .iter()
            .copied()
            .chain([at])
            .filter(|&f| index.included_by[f].is_empty())
            .collect();
        TranslationUnit {
            index,
            at,
            link,
            linked,
            compiled: CompiledWith {
                includers,
                reach,
                roots,
            },
        }
    }

    fn joins(&self, d: &CorpusDef) -> bool {
        self.index.joins(self.link, d, self.index.splice(self.at))
    }

    fn shares(&self, d: &CorpusDef) -> bool {
        self.index.shares(self.link, d, self.index.splice(self.at))
    }

    /// The definitions `name` reaches before a build narrows them.
    fn candidates(&self, name: &str) -> Vec<usize> {
        let index = self.index;
        index
            .by_name
            .get(&(index.components[self.at], name))
            .into_iter()
            .flatten()
            .copied()
            .filter(|&di| {
                let d = &index.defs[di];
                d.file != self.at
                    && (self.shares(d) || (self.compiled.reach.contains(&d.file) && self.joins(d)))
            })
            .collect()
    }

    /// Those of `candidates` a build of the file links.
    fn linked_by(&self, mut candidates: Vec<usize>) -> Vec<usize> {
        if self.link.has(LinkageFlag::OneDefinitionPerName) {
            self.index.keep_one_program(
                &self.index.dirs[self.at],
                &mut candidates,
                Some(&self.compiled),
            );
        }
        candidates
    }

    /// The definitions each name the file reads or declares reaches. Only those are listed,
    /// since a component can join thousands of files.
    fn names(&self) -> Visible {
        let index = self.index;
        let (_, wanted) = looked_up(&index.files[self.at], index.defs, &index.by_file[self.at]);
        let mut names = Visible::new();
        for name in wanted {
            let found = self.candidates(&name);
            if !found.is_empty() {
                names.insert(name, self.linked_by(found));
            }
        }
        names
    }

    /// What the file sees beyond its group's shared linked definitions: its own linked ones
    /// drop out, and each name it narrows itself, [`Self::exact_names`], drops the rivals a
    /// build leaves out and adds the unlinked definitions it keeps.
    fn sight(&self) -> UnitSight<'a> {
        let index = self.index;
        let mut sight = UnitSight::default();
        sight.unseen.extend(
            index.by_file[self.at]
                .iter()
                .copied()
                .filter(|&di| self.shares(&index.defs[di])),
        );
        for (name, rival) in self.exact_names() {
            let found = self.candidates(name);
            let kept = self.linked_by(found.clone());
            for di in found {
                match ((self.linked)(&index.defs[di]), kept.contains(&di)) {
                    (true, false) => sight.unseen.push(di),
                    (false, true) => sight.seen.push(di),
                    _ => {}
                }
            }
            if rival {
                sight.exact.push(name);
            }
        }
        sight
    }

    /// The names whose definitions this file narrows apart from its directory, each with
    /// whether its directory narrows it too: the name of each unlinked definition in a file
    /// it compiles with and, where a build links one definition per name, of each rival that
    /// it or a file it compiles with defines.
    fn exact_names(&self) -> BTreeMap<&'a str, bool> {
        let index = self.index;
        let defs: &'a [CorpusDef] = index.defs;
        let rivals = index
            .rivals
            .get(&index.components[self.at])
            .filter(|_| self.link.has(LinkageFlag::OneDefinitionPerName));
        let is_rival = |name: &str| rivals.is_some_and(|r| r.contains(name));
        let compiled = &self.compiled;
        let mut out = BTreeMap::new();
        for &f in compiled
            .includers
            .iter()
            .chain(&compiled.reach)
            .chain([&self.at])
        {
            for &di in &index.by_file[f] {
                let d = &defs[di];
                let linked = (self.linked)(d);
                let rival = linked && is_rival(&d.name);
                if rival || (!linked && f != self.at && compiled.reach.contains(&f)) {
                    out.insert(d.name.as_str(), is_rival(&d.name));
                }
            }
        }
        out
    }
}

/// The names a file's visibility map answers for: those it reads across the boundary, and
/// with them those its own definitions `own` declare. The first is the read names alone.
pub(crate) fn looked_up(
    file: &FileDigest,
    defs: &[CorpusDef],
    own: &[usize],
) -> (BTreeSet<String>, BTreeSet<String>) {
    let read: BTreeSet<String> = unbound_references(file)
        .into_iter()
        .map(|r| r.name)
        .collect();
    let declared = own.iter().map(|&di| defs[di].name.clone());
    let wanted = read.iter().cloned().chain(declared).collect();
    (read, wanted)
}

/// A file's cross-file candidates: per name, indices into the symbol table's definitions.
pub type Visible = BTreeMap<String, Vec<usize>>;

/// Records that `name` reaches definition `di`.
pub(crate) fn see(names: &mut Visible, name: String, di: usize) {
    names.entry(name).or_default().push(di);
}

/// What a translation-unit file sees beyond the linked definitions its group shares: the
/// shared ones it does not see, its own and the rivals a build of it leaves out, and the
/// unlinked ones its includes reach. `exact` lists the rival names it narrows itself, which
/// the narrowing shared by its directory leaves alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UnitSight<'a> {
    unseen: Vec<usize>,
    seen: Vec<usize>,
    exact: Vec<&'a str>,
}

/// The reach translation-unit files give the definitions they can reference across the
/// boundary, which their [`Visible`] maps list only by the names they read or declare.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UnitReach {
    /// Per file, whether it is a translation-unit file `reach` counts.
    pub files: Vec<bool>,
    /// Per definition, the units of those files that can reference it.
    pub reach: Vec<usize>,
}

/// The corpus-wide lookups the per-file visibility readings share: the symbol table and
/// path set, each file's inclusion component and splice namespace, the definitions per
/// component, file and directory, and each file's exports. All indexed by file.
pub(crate) struct VisibilityIndex<'a> {
    pub defs: &'a [CorpusDef],
    pub corpus: &'a CorpusPaths,
    pub components: &'a [usize],
    /// The module path each file is spliced into; `None` for a file no splice root reaches.
    pub splices: &'a [Option<Vec<String>>],
    /// The files each file includes directly.
    pub includes: &'a [Vec<usize>],
    /// The files including each file directly.
    pub included_by: &'a [Vec<usize>],
    /// The files a translation unit rooted at each file compiles, sorted, read on first use.
    pub compiled: Vec<OnceLock<Vec<usize>>>,
    pub by_component: HashMap<usize, Vec<usize>>,
    /// The definitions of each inclusion component, by name.
    pub by_name: HashMap<(usize, &'a str), Vec<usize>>,
    /// Per inclusion component, the names a linker joins from two or more of its files.
    pub rivals: HashMap<usize, BTreeSet<&'a str>>,
    pub by_file: Vec<Vec<usize>>,
    pub by_dir: HashMap<&'a str, Vec<usize>>,
    /// The directory components of each file's path.
    pub dirs: Vec<Vec<&'a str>>,
    /// The definitions of each module a [`LinkageModel::Module`] language declares, by the
    /// module's name, its module path joined by `.`.
    pub by_module: BTreeMap<String, Vec<usize>>,
    pub namespaces: &'a NamespaceIndex,
    pub files: &'a [FileDigest],
}

impl<'a> VisibilityIndex<'a> {
    fn splice(&self, file: usize) -> &[String] {
        self.splices[file].as_deref().unwrap_or_default()
    }

    /// The name a definition is visible under from a file sharing its namespace, qualified
    /// by the module enclosing it directly: the innermost of its own module path or, at file
    /// scope, of the path its file was spliced into.
    fn qualified_name(&self, d: &CorpusDef, access: Option<&ModuleAccess>) -> Option<String> {
        let access = access?;
        let module = d
            .module_path
            .last()
            .or_else(|| self.splice(d.file).last())?;
        Some(format!("{module}{}{}", access.separator, d.name))
    }

    /// Whether `d` sits in exactly the namespace `here`: its file's splice path, then the
    /// regions enclosing it.
    fn in_namespace(&self, d: &CorpusDef, here: &[String]) -> bool {
        let splice = self.splice(d.file);
        here.len() == splice.len() + d.module_path.len()
            && here[..splice.len()] == *splice
            && here[splice.len()..] == *d.module_path
    }

    /// The corpus definitions file `at` can reference across the boundary, and for a
    /// translation-unit file what it sees beyond the names it reads or declares.
    pub fn file_visible(&self, at: usize) -> (FileCandidates, Option<UnitSight<'a>>) {
        let Some(link) = linkage(self.files[at].language()) else {
            return (FileCandidates::Flat(Visible::new()), None);
        };
        let dir = || {
            self.by_dir
                .get(posix_dirname(self.corpus.path(at)))
                .map_or(&[][..], Vec::as_slice)
        };
        let names = match (link.model, link.external_linkage) {
            (LinkageModel::Splice, Some(linked)) => {
                let (names, sight) = self.unit_visible(at, link, linked);
                return (FileCandidates::Flat(names), Some(sight));
            }
            (LinkageModel::Splice, None) => {
                let members = self
                    .by_component
                    .get(&self.components[at])
                    .map_or(&[][..], Vec::as_slice);
                self.member_visible(at, link, members)
            }
            (LinkageModel::Directory, _) => self.member_visible(at, link, dir()),
            (LinkageModel::Package, _) => merge_visible(
                self.import_visible(at, link),
                self.package_visible(at, dir()),
            ),
            (LinkageModel::Import, _) => self.import_visible(at, link),
            (LinkageModel::Namespace, _) => {
                self.namespaces
                    .visible(self.files, self.defs, &self.by_file[at], at)
            }
            (LinkageModel::Module, _) => {
                return (FileCandidates::Scoped(self.module_visible(at, link)), None);
            }
        };
        (FileCandidates::Flat(names), None)
    }

    /// The reach the translation-unit files of `sights` give each definition. The files of
    /// one inclusion component, language and splice namespace see the same linked
    /// definitions bar their own sight, so those are counted once per group. A rival name
    /// narrows alike for every file of a group and directory that compiles with none of its
    /// definitions, so it is narrowed once per directory, and a file's `exact` names undo
    /// that for the names it narrows itself.
    pub fn unit_reach(&self, sights: &[Option<UnitSight<'a>>]) -> UnitReach {
        let mut reach = vec![0; self.defs.len()];
        let mut lost = vec![0; self.defs.len()];
        let mut groups: HashMap<(usize, &str, &[String]), usize> = HashMap::new();
        let mut group_units: Vec<(usize, usize)> = Vec::new();
        let mut cells: HashMap<(usize, &str), (usize, usize)> = HashMap::new();
        let mut exact = Vec::new();
        for (at, sight) in sights.iter().enumerate() {
            let Some(sight) = sight else {
                continue;
            };
            let units = self.files[at].index().units().len();
            if units == 0 {
                continue;
            }
            let key = (
                self.components[at],
                self.files[at].language(),
                self.splice(at),
            );
            let next = group_units.len();
            let group = *groups.entry(key).or_insert(next);
            if group == next {
                group_units.push((at, 0));
            }
            group_units[group].1 += units;
            let cell = cells
                .entry((group, posix_dirname(self.corpus.path(at))))
                .or_insert((at, 0));
            cell.1 += units;
            for &di in &sight.unseen {
                lost[di] += units;
            }
            for &di in &sight.seen {
                reach[di] += units;
            }
            for &name in &sight.exact {
                exact.push((at, group, name, units));
            }
        }
        let shared = |at: usize, name: Option<&str>| -> Vec<usize> {
            let link = linkage(self.files[at].language()).expect("a sight comes from a linkage");
            let here = self.splice(at);
            let members = match name {
                Some(name) => self.by_name.get(&(self.components[at], name)),
                None => self.by_component.get(&self.components[at]),
            };
            members
                .map_or(&[][..], Vec::as_slice)
                .iter()
                .copied()
                .filter(|&di| self.shares(link, &self.defs[di], here))
                .collect()
        };
        for &(at, units) in &group_units {
            for di in shared(at, None) {
                reach[di] += units;
            }
        }
        let narrowed: HashMap<(usize, &str, &str), (usize, Vec<usize>)> = cells
            .par_iter()
            .flat_map_iter(|(&(group, dir), &(at, units))| {
                let narrows = linkage(self.files[at].language())
                    .is_some_and(|l| l.has(LinkageFlag::OneDefinitionPerName));
                let rivals = self.rivals.get(&self.components[at]).filter(|_| narrows);
                rivals.into_iter().flatten().map(move |&name| {
                    let found = shared(at, Some(name));
                    let mut kept = found.clone();
                    self.keep_one_program(&self.dirs[at], &mut kept, None);
                    let dropped = found.into_iter().filter(|di| !kept.contains(di)).collect();
                    ((group, dir, name), (units, dropped))
                })
            })
            .collect();
        for (units, dropped) in narrowed.values() {
            for &di in dropped {
                lost[di] += units;
            }
        }
        for (at, group, name, units) in exact {
            let dir = posix_dirname(self.corpus.path(at));
            for &di in &narrowed[&(group, dir, name)].1 {
                reach[di] += units;
            }
        }
        for (r, l) in reach.iter_mut().zip(lost) {
            *r -= l;
        }
        UnitReach {
            files: sights.iter().map(Option::is_some).collect(),
            reach,
        }
    }

    /// The cross-file names a file sees from a splice component or package directory. A
    /// member is named bare when the language exports it across the boundary or it shares
    /// the namespace the file was spliced into; where the language qualifies namespaces it
    /// also answers to its qualified name.
    fn member_visible(&self, at: usize, link: &Linkage, members: &[usize]) -> Visible {
        let mut names = Visible::new();
        let here = self.splice(at);
        let none = BTreeSet::new();
        let namespace = link
            .has(LinkageFlag::SplicePerRoot)
            .then(|| self.namespace(at));
        let ancestors = if link.has(LinkageFlag::InheritsMembers) {
            self.ancestors(at, members)
        } else {
            BTreeSet::new()
        };
        let hidden = |d: &CorpusDef| {
            d.file == at || namespace.as_ref().is_some_and(|ns| !ns.contains(&d.file))
        };
        for &di in members {
            let d = &self.defs[di];
            if hidden(d) {
                continue;
            }
            if (link.is_exported)(d, &none) || self.named_bare(d, here, &ancestors) {
                see(&mut names, d.name.clone(), di);
            }
            if let Some(key) = self.qualified_name(d, link.access.as_ref()) {
                see(&mut names, key, di);
            }
        }
        names
    }

    /// What translation-unit file `at` sees of its inclusion component, by the names it
    /// reads or declares, and its [`UnitSight`]. A file without units reaches nothing, so
    /// its sight stays empty.
    fn unit_visible(
        &self,
        at: usize,
        link: &'static Linkage,
        linked: fn(&CorpusDef) -> bool,
    ) -> (Visible, UnitSight<'a>) {
        let unit = TranslationUnit::new(self, at, link, linked);
        let sight = if self.files[at].index().units().is_empty() {
            UnitSight::default()
        } else {
            unit.sight()
        };
        (unit.names(), sight)
    }

    /// Whether a file of `link` spliced into namespace `here` names `d` once it can see it:
    /// the language exports it, or it shares that namespace.
    fn joins(&self, link: &Linkage, d: &CorpusDef, here: &[String]) -> bool {
        (link.is_exported)(d, &BTreeSet::new()) || self.in_namespace(d, here)
    }

    /// Whether every file of `link` spliced into namespace `here` across its inclusion
    /// component names `d`: the linker joins it, and the file [`Self::joins`] it.
    fn shares(&self, link: &Linkage, d: &CorpusDef, here: &[String]) -> bool {
        link.external_linkage.is_some_and(|linked| linked(d)) && self.joins(link, d, here)
    }

    /// Narrows the definitions a name reaches from a file in directory `here` to those a
    /// build of the file links. A build links one definition per name, so several files
    /// defining one mean several programs, as each example's `main`, or several builds, as
    /// each platform's port. Per namespace, a definition in a file `unit` compiles with
    /// stays, as a test's `do_test` for the driver it includes. When those leave some
    /// translation unit holding the file without one, as a header's includers mostly do, or
    /// `unit` is `None` for a file compiling with none of them, the closest of the rest by
    /// directory join them, ties kept: a portable file links whichever platform's port a
    /// build picks.
    fn keep_one_program(
        &self,
        here: &[&str],
        candidates: &mut Vec<usize>,
        unit: Option<&CompiledWith>,
    ) {
        let file = |di: usize| self.defs[di].file;
        if candidates.iter().all(|&di| file(di) == file(candidates[0])) {
            return;
        }
        let mut kept = vec![false; candidates.len()];
        let mut namespaces: Vec<Namespace> = Vec::new();
        for &di in candidates.iter() {
            if !namespaces.contains(&self.defs[di].namespace) {
                namespaces.push(self.defs[di].namespace);
            }
        }
        for namespace in namespaces {
            let rivals = || {
                (0..candidates.len()).filter(|&k| self.defs[candidates[k]].namespace == namespace)
            };
            let own: Vec<usize> = rivals()
                .filter(|&k| unit.is_some_and(|unit| unit.holds(file(candidates[k]))))
                .collect();
            for &k in &own {
                kept[k] = true;
            }
            let own_files: Vec<usize> = own.iter().map(|&k| file(candidates[k])).collect();
            if unit.is_some_and(|unit| !own_files.is_empty() && self.covers(unit, &own_files)) {
                continue;
            }
            let near = |k: usize| closeness(here, &self.dirs[file(candidates[k])]);
            let rest: Vec<usize> = rivals().filter(|k| !own.contains(k)).collect();
            let best = rest.iter().map(|&k| near(k)).max();
            for k in rest {
                kept[k] |= Some(near(k)) == best;
            }
        }
        let mut kept = kept.into_iter();
        candidates.retain(|_| kept.next().unwrap_or(false));
    }

    /// Whether every translation unit holding a file compiles one of `files`.
    fn covers(&self, unit: &CompiledWith, files: &[usize]) -> bool {
        unit.roots.iter().all(|&root| {
            let compiled = self.compiled[root].get_or_init(|| {
                let mut out = closure(self.includes, [root]);
                out.insert(root);
                out.into_iter().collect()
            });
            files.iter().any(|f| compiled.binary_search(f).is_ok())
        })
    }

    /// Whether a file spliced into namespace `here` names `d` bare: `d` shares that namespace,
    /// or sits in one of the `ancestors` the file's classes inherit from.
    fn named_bare(&self, d: &CorpusDef, here: &[String], ancestors: &BTreeSet<&str>) -> bool {
        self.in_namespace(d, here)
            || d.module_path
                .last()
                .is_some_and(|class| ancestors.contains(class.as_str()))
    }

    /// The classes and modules whose members `at` calls bare: those its own classes extend or
    /// mix in, then theirs in turn among the classes of the files defining `members`, each
    /// matched by name.
    fn ancestors(&self, at: usize, members: &[usize]) -> BTreeSet<&str> {
        let regions = |f: usize| self.files[f].linkage().regions();
        let files: BTreeSet<usize> = members.iter().map(|&di| self.defs[di].file).collect();
        let mut parents: HashMap<&str, Vec<&str>> = HashMap::new();
        for r in files.into_iter().flat_map(regions) {
            parents.entry(&r.name).or_default().extend(r.parents());
        }
        let mut out = BTreeSet::new();
        let mut pending: Vec<&str> = regions(at).iter().flat_map(ModuleRegion::parents).collect();
        while let Some(name) = pending.pop() {
            if out.insert(name) {
                pending.extend(parents.get(name).into_iter().flatten());
            }
        }
        out
    }

    /// Every file including `at`, directly or through another include, and the files `at`
    /// compiles alongside: whatever `at` and those includers include. A header compiles
    /// inside each of its includers, so it sees what they included before it.
    fn reach(&self, at: usize) -> (BTreeSet<usize>, BTreeSet<usize>) {
        include_reach(self.includes, self.included_by, at)
    }

    /// The files sharing a namespace with `at`: every file including it, directly or
    /// through another include, and whatever those files and `at` include.
    fn namespace(&self, at: usize) -> BTreeSet<usize> {
        let (mut includers, included) = self.reach(at);
        includers.extend(included);
        includers
    }

    /// The cross-file names an importing file sees: per import statement, the definitions
    /// of each resolved module file the statement names and the module exports, each under
    /// the statement's alias where it binds one.
    fn import_visible(&self, at: usize, link: &Linkage) -> Visible {
        let mut names = Visible::new();
        let from = self.corpus.path(at);
        for statement in self.files[at].linkage().imports() {
            let targets = (link.resolve_target)(&statement.module_name, from, self.corpus);
            for &di in targets.iter().flat_map(|&path| &self.by_file[path]) {
                let d = &self.defs[di];
                let exports = self.files[d.file].linkage().exports();
                if d.file != at
                    && (link.is_exported)(d, exports)
                    && (statement.names.is_empty() || statement.names.contains(&d.name))
                {
                    let name = match (&statement.alias, link.access) {
                        (Some(alias), Some(access)) => {
                            format!("{alias}{}{}", access.separator, d.name)
                        }
                        _ => d.name.clone(),
                    };
                    see(&mut names, name, di);
                }
            }
        }
        names
    }

    /// The cross-file names a file sees under Elixir's module model, each with the part of
    /// the file it holds over: the exported definitions of each module it aliases, under the
    /// name the alias binds, `B.f`, along with the modules nested under it, `B.Inner.f`; those
    /// of each module it imports, bare; and those of each module a reference names in full,
    /// `A.B.f`, which needs no statement and holds over the whole file. Only the full names
    /// the file reads are listed, since every module is in reach of every file.
    fn module_visible(&self, at: usize, link: &Linkage) -> ScopedVisible {
        let none = BTreeSet::new();
        let separator = link.access.map_or(".", |a| a.separator);
        let file = &self.files[at];
        let exported = |module: &str| -> Vec<usize> {
            self.by_module
                .get(module)
                .into_iter()
                .flatten()
                .copied()
                .filter(|&di| {
                    let d = &self.defs[di];
                    d.file != at && (link.is_exported)(d, &none)
                })
                .collect()
        };
        let mut scoped = ScopedVisible {
            separator,
            ..ScopedVisible::default()
        };
        for directive in directives(file, separator) {
            let module = directive.module(&scoped);
            let bound = match directive.binds {
                Binds::Import { only, except } => {
                    let except = excepted(except);
                    for di in exported(&module) {
                        let name = &self.defs[di].name;
                        if only.is_none_or(|only| lists(only, name))
                            && !self.excepts(di, &module, &except)
                        {
                            scoped.see(name.clone(), di, directive.holds.clone(), None);
                        }
                    }
                    continue;
                }
                Binds::Alias(Some(name)) => last_name(name, separator),
                Binds::Alias(None) => last_name(&module, separator),
            }
            .to_owned();
            scoped.bindings.push(Binding {
                name: bound.clone(),
                module: module.clone(),
                holds: directive.holds.clone(),
            });
            let binding = Some(scoped.bindings.len() - 1);
            let nested = format!("{module}{separator}");
            let under = self
                .by_module
                .range(module.clone()..)
                .take_while(|(m, _)| **m == module || m.starts_with(&nested));
            for (m, _) in under {
                let path = &m[module.len()..];
                for di in exported(m) {
                    let name = &self.defs[di].name;
                    let seen = format!("{bound}{path}{separator}{name}");
                    scoped.see(seen, di, directive.holds.clone(), binding);
                }
            }
        }
        let read: BTreeSet<String> = unbound_references(file)
            .into_iter()
            .map(|r| r.name)
            .collect();
        for full in read {
            let Some((module, name)) = full.rsplit_once(separator) else {
                continue;
            };
            for di in exported(module)
                .into_iter()
                .filter(|&di| self.defs[di].name == name)
            {
                scoped.see(full.clone(), di, 0..file.source().len(), None);
            }
        }
        scoped
    }

    /// Whether an `except:` list dropping the arities `except` by name drops definition `di`
    /// of `module`: it drops every arity the definition answers to.
    fn excepts(&self, di: usize, module: &str, except: &BTreeMap<&str, BTreeSet<usize>>) -> bool {
        let d = &self.defs[di];
        let Some(dropped) = except.get(d.name.as_str()) else {
            return false;
        };
        let siblings = self.by_module.get(module).map_or(&[][..], Vec::as_slice);
        arities(d, self.defs, siblings, self.files)
            .is_some_and(|mut answers| answers.all(|a| dropped.contains(&a)))
    }

    /// The same-package type names a file sees: the top-level types its sibling files
    /// declare, which a package-scoped language resolves without an import. Only types: a
    /// method is reached through a receiver.
    fn package_visible(&self, at: usize, members: &[usize]) -> Visible {
        let mut names = Visible::new();
        for &di in members {
            let d = &self.defs[di];
            if d.file != at && is_type_kind(d.kind) {
                see(&mut names, d.name.clone(), di);
            }
        }
        names
    }
}

/// Two visibility maps unioned, each name's candidates concatenated and deduplicated in
/// first-seen order, so a name seen through both an import and the package keeps both.
fn merge_visible(a: Visible, b: Visible) -> Visible {
    let mut out = a;
    for (name, dis) in b {
        out.entry(name).or_default().extend(dis);
    }
    for dis in out.values_mut() {
        let mut seen = BTreeSet::new();
        dis.retain(|&di| seen.insert(di));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus(paths: &[&str]) -> CorpusPaths {
        CorpusPaths::new(paths)
    }

    fn resolved(
        resolve: fn(&str, &str, &CorpusPaths) -> Vec<usize>,
        target: &str,
        from: &str,
        c: &CorpusPaths,
    ) -> Vec<String> {
        resolve(target, from, c)
            .into_iter()
            .map(|i| c.path(i).to_owned())
            .collect()
    }

    #[test]
    fn normpath_folds_dots_like_julia() {
        assert_eq!(normpath("a/./b/../c"), "a/c");
        assert_eq!(normpath("../x"), "../x");
        assert_eq!(normpath("a/.."), ".");
        assert_eq!(normpath("/../x"), "/x");
        assert_eq!(corpus_join("", "a.jl"), "a.jl");
        assert_eq!(corpus_join("src", "../lib/a.jl"), "lib/a.jl");
        assert_eq!(corpus_join("src", "/abs/a.jl"), "/abs/a.jl");
    }

    #[test]
    fn dirname_and_basename_split_on_the_last_separator() {
        assert_eq!(posix_dirname("a.jl"), "");
        assert_eq!(posix_dirname("p/a.go"), "p");
        assert_eq!(posix_dirname("/a.jl"), "/");
        assert_eq!(posix_basename("p/q/a.go"), "a.go");
        assert_eq!(to_posix(r"p\a.go"), "p/a.go");
    }

    #[test]
    fn julia_resolves_a_joinpath_argument_list_relative_to_the_including_file() {
        let c = corpus(&["src/a.jl", "src/sub/b.jl", "c.jl"]);
        assert_eq!(
            resolved(
                julia_resolve,
                "(@__DIR__, \"sub\", \"b.jl\")",
                "src/a.jl",
                &c
            ),
            ["src/sub/b.jl"]
        );
        assert_eq!(
            resolved(julia_resolve, "(\"..\",\n  \"c.jl\")", "src/a.jl", &c),
            ["c.jl"]
        );
        assert_eq!(
            resolved(julia_resolve, "\"sub/b.jl\"", "src/a.jl", &c),
            ["src/sub/b.jl"]
        );
    }

    #[test]
    fn splice_resolves_relative_to_the_including_file() {
        let c = corpus(&["src/a.jl", "src/sub/b.jl", "c.jl"]);
        assert_eq!(
            resolved(splice_resolve, "\"sub/b.jl\"", "src/a.jl", &c),
            ["src/sub/b.jl"]
        );
        assert_eq!(
            resolved(splice_resolve, "\"../c.jl\"", "src/a.jl", &c),
            ["c.jl"]
        );
        assert_eq!(
            resolved(splice_resolve, "\"gone.jl\"", "src/a.jl", &c),
            [] as [std::string::String; 0]
        );
    }

    #[test]
    fn an_include_off_the_relative_path_resolves_to_the_closest_candidate() {
        let c = corpus(&[
            "src/util.h",
            "tests/util.h",
            "lib/x86/arch.h",
            "lib/arm/arch.h",
            "only/once.h",
        ]);
        assert_eq!(
            resolved(include_resolve, "\"util.h\"", "src/a/x.c", &c),
            ["src/util.h"]
        );
        assert_eq!(
            resolved(include_resolve, "\"arch.h\"", "sysdeps/x86/y.c", &c),
            ["lib/x86/arch.h"]
        );
        assert_eq!(
            resolved(include_resolve, "\"once.h\"", "tools/x.c", &c),
            ["only/once.h"]
        );
        assert_eq!(
            resolved(include_resolve, "\"util.h\"", "tools/x.c", &c),
            [] as [std::string::String; 0]
        );
    }

    #[test]
    fn an_angle_include_searches_the_include_roots_the_corpus_implies() {
        let mut c = corpus(&[
            "include/uv.h",
            "include/uv/errno.h",
            "src/catch2/catch_all.hpp",
            "src/c.h",
            "a/catch2/tie.hpp",
            "b/catch2/tie.hpp",
            "top.h",
            "tests/t.cpp",
            "a/x.cpp",
            "b/y.cpp",
        ]);
        c.add_include_roots(
            &[PathBuf::from(".")],
            [
                (0, "\"uv/errno.h\""),
                (7, "<catch2/catch_all.hpp>"),
                (8, "\"catch2/tie.hpp\""),
                (9, "\"catch2/tie.hpp\""),
            ],
        );
        let none = [] as [std::string::String; 0];
        assert_eq!(
            resolved(include_resolve, "<uv.h>", "src/core.c", &c),
            ["include/uv.h"]
        );
        assert_eq!(
            resolved(include_resolve, "<errno.h>", "src/core.c", &c),
            none
        );
        assert_eq!(
            resolved(include_resolve, "<catch2/catch_all.hpp>", "tests/t.cpp", &c),
            ["src/catch2/catch_all.hpp"]
        );
        assert_eq!(
            resolved(include_resolve, "<top.h>", "src/core.c", &c),
            ["top.h"]
        );
        assert_eq!(
            resolved(include_resolve, "<vector>", "tests/t.cpp", &c),
            none
        );
        assert_eq!(
            resolved(include_resolve, "<stdio.h>", "tests/t.cpp", &c),
            none
        );
        assert_eq!(
            resolved(include_resolve, "<catch2/tie.hpp>", "tests/t.cpp", &c),
            none
        );
        assert_eq!(
            resolved(include_resolve, "<catch2/tie.hpp>", "a/z.cpp", &c),
            none
        );
        assert_eq!(c.implied_root("\"../../src/c.h\"", "a/b/x.c"), None);
        assert_eq!(c.implied_root("\"./catch2/tie.hpp\"", "a/x.cpp"), None);
        assert_eq!(
            resolved(include_resolve, "\"../c.h\"", "src/a/x.c", &c),
            ["src/c.h"]
        );
        assert_eq!(resolved(include_resolve, "<../c.h>", "src/a/x.c", &c), none);
    }

    #[test]
    fn a_scan_root_is_an_include_path_even_where_only_the_filesystem_root_is_shared() {
        let mut c = corpus(&["/tmp/a/cfg.h", "/home/x/b.c"]);
        c.add_include_roots(&[PathBuf::from("/tmp/a"), PathBuf::from("/home/x/b.c")], []);
        assert_eq!(
            resolved(include_resolve, "<cfg.h>", "/home/x/b.c", &c),
            ["/tmp/a/cfg.h"]
        );
        assert_eq!(
            resolved(include_resolve, "<b.c>", "/tmp/a/cfg.h", &c),
            ["/home/x/b.c"]
        );
    }

    #[test]
    fn a_root_spelled_with_a_dot_still_resolves() {
        let c = corpus(&["./src/a.jl", "./src/sub/b.jl", "./src/c.ts", "./src/d.ts"]);
        assert_eq!(
            resolved(splice_resolve, "\"sub/b.jl\"", "./src/a.jl", &c),
            ["src/sub/b.jl"]
        );
        assert_eq!(
            resolved(js_resolve, "\"./d\"", "./src/c.ts", &c),
            ["src/d.ts"]
        );
    }

    #[test]
    fn python_resolves_absolute_by_suffix_and_relative_by_level() {
        let c = corpus(&["src/pkg/mod.py", "src/pkg/__init__.py", "src/pkg/sub/x.py"]);
        assert_eq!(
            resolved(python_resolve, "pkg.mod", "src/main.py", &c),
            ["src/pkg/mod.py"]
        );
        assert_eq!(
            resolved(python_resolve, "pkg", "src/main.py", &c),
            ["src/pkg/__init__.py"]
        );
        assert_eq!(
            resolved(python_resolve, ".mod", "src/pkg/y.py", &c),
            ["src/pkg/mod.py"]
        );
        assert_eq!(
            resolved(python_resolve, "..", "src/pkg/sub/x.py", &c),
            ["src/pkg/__init__.py"]
        );
    }

    #[test]
    fn js_tries_extensions_indexes_and_a_dropped_output_extension() {
        let c = corpus(&["src/a.ts", "src/lib/index.js", "src/b.js"]);
        assert_eq!(resolved(js_resolve, "'./a'", "src/m.ts", &c), ["src/a.ts"]);
        assert_eq!(
            resolved(js_resolve, "'./a.js'", "src/m.ts", &c),
            ["src/a.ts"]
        );
        assert_eq!(
            resolved(js_resolve, "\"./lib\"", "src/m.ts", &c),
            ["src/lib/index.js"]
        );
        assert_eq!(
            resolved(js_resolve, "'./b.js'", "src/m.ts", &c),
            ["src/b.js"]
        );
        assert_eq!(
            resolved(js_resolve, "'react'", "src/m.ts", &c),
            [] as [std::string::String; 0]
        );
    }

    #[test]
    fn ruby_adds_the_extension() {
        let c = corpus(&["lib/a.rb"]);
        assert_eq!(resolved(ruby_resolve, "a", "lib/main.rb", &c), ["lib/a.rb"]);
        assert_eq!(
            resolved(ruby_resolve, "a.rb", "lib/main.rb", &c),
            ["lib/a.rb"]
        );
    }

    #[test]
    fn rust_java_and_php_match_a_path_suffix() {
        let c = corpus(&[
            "src/a/b.rs",
            "src/c/mod.rs",
            "xa/b.rs",
            "java/com/foo/Bar.java",
            "app/App/Foo.php",
        ]);
        // `xa/b.rs` ends in `a/b.rs` but not at a component boundary.
        assert_eq!(
            resolved(rust_resolve, "crate::a::b", "src/main.rs", &c),
            ["src/a/b.rs"]
        );
        assert_eq!(
            resolved(rust_resolve, "self::c", "src/main.rs", &c),
            ["src/c/mod.rs"]
        );
        assert_eq!(
            resolved(rust_resolve, "crate", "src/main.rs", &c),
            [] as [std::string::String; 0]
        );
        assert_eq!(
            resolved(java_resolve, "com.foo.Bar", "x.java", &c),
            ["java/com/foo/Bar.java"]
        );
        assert_eq!(
            resolved(php_resolve, "\\App\\Foo", "x.php", &c),
            ["app/App/Foo.php"]
        );
    }

    #[test]
    fn every_linkage_language_is_listed_once() {
        let mut names: Vec<_> = LINKAGES.iter().map(|(n, _)| *n).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), LINKAGES.len());
        assert_eq!(linkage("go").unwrap().model, LinkageModel::Directory);
        assert!(linkage("bash").is_none());
    }
}
