//! Lexical scope resolution. A second per-language query (`<lang>.scopes.scm`) tags scope
//! regions, name-introducing definitions and references; the resolver binds each reference
//! to the in-file definition it names, the nearest enclosing definition of that name. A
//! definition whose match tags a `@binds_after` node binds only from that node's end, as a
//! Rust `let` does; any other binds throughout its scope. A definition whose match tags
//! `@function_scoped` binds past every `@scope.block` around it, as a JavaScript `var` binds
//! in its function rather than its block. It stays within one file: no
//! cross-file resolution, no types, no dispatch. Scope membership is geometric, read from
//! byte ranges.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use fixedbitset::FixedBitSet;
use serde::{Deserialize, Serialize};
use tree_sitter::{Language, Query, QueryCapture, QueryCursor, StreamingIterator};

use crate::flat_tree::{FlatTree, NodeId, ParsedFile};
use crate::predicates::{TreePredicates, compile_roles};
use crate::query_index::{QueryIndexError, Recovery};

/// References each paired with what they resolve to, sorted by reference.
type ReferencePairs = Vec<(NodeId, NodeId)>;

/// A scope's definitions by name, each with the byte its binding starts at, in the order the
/// scope gained them. A name bound throughout the scope starts at 0, and a lookup takes its
/// first such definition; one bound from its declaration on shadows the last.
type NameTable = HashMap<Box<str>, Vec<(usize, NodeId)>>;

/// What a `@definition.<kind>` capture introduces. The kind decides where the name binds
/// ([`Self::is_hoisted`]) and which later readings count it: locals for the unused and
/// shadowing flags, the rest for the corpus symbol table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DefKind {
    /// A fresh-binding form, such as a `for` or `let` head.
    Local,
    /// A statement assignment, which rebinds an enclosing local carrying the name. Only
    /// Julia splits it from [`Self::Local`].
    Assign,
    Const,
    Field,
    Function,
    Struct,
    Macro,
    Class,
    /// A field a constructor declares, which binds in the class body enclosing it.
    Property,
    /// A name bound here to a definition in another file.
    Import,
}

/// The kinds whose name binds in the enclosing scope rather than their own, so a sibling
/// resolves to it: a function, named type, class or macro, and a property declared by a
/// constructor, which binds in the class body around that constructor.
pub const HOISTED_KINDS: [DefKind; 5] = [
    DefKind::Function,
    DefKind::Struct,
    DefKind::Macro,
    DefKind::Class,
    DefKind::Property,
];

/// Each kind with the capture suffix naming it, `@definition.<suffix>`.
const SUFFIXES: [(&str, DefKind); 10] = [
    ("local", DefKind::Local),
    ("assign", DefKind::Assign),
    ("const", DefKind::Const),
    ("field", DefKind::Field),
    ("function", DefKind::Function),
    ("struct", DefKind::Struct),
    ("macro", DefKind::Macro),
    ("class", DefKind::Class),
    ("property", DefKind::Property),
    ("import", DefKind::Import),
];

impl DefKind {
    /// Every kind, in the order [`Self::index`] numbers them.
    pub fn all() -> impl Iterator<Item = Self> {
        SUFFIXES.iter().map(|&(_, k)| k)
    }

    fn from_suffix(suffix: &str) -> Option<Self> {
        SUFFIXES.iter().find(|(s, _)| *s == suffix).map(|&(_, k)| k)
    }

    /// The capture suffix naming the kind, `local` for `@definition.local`.
    pub fn suffix(self) -> &'static str {
        SUFFIXES[self.index()].0
    }

    /// The kind's position in [`Self::all`].
    pub fn index(self) -> usize {
        SUFFIXES
            .iter()
            .position(|&(_, k)| k == self)
            .expect("every kind has a suffix")
    }

    pub fn is_hoisted(self) -> bool {
        HOISTED_KINDS.contains(&self)
    }

    /// Whether the kind binds a local variable, fresh or rebinding.
    pub fn is_local(self) -> bool {
        matches!(self, Self::Local | Self::Assign)
    }
}

/// Whether a bound name is a discard rather than a variable: empty, or underscore-prefixed.
pub(crate) fn deliberately_unused(name: &str) -> bool {
    name.is_empty() || name.starts_with('_')
}

/// Where a name binds and which names a reference reads first. A bare name reads the
/// values. `@definition.type.<kind>` binds in the types, a language's second namespace, and
/// `@reference.type` marks a type position. `@definition.member.<kind>` binds a name only a
/// qualified access reaches, a Rust method behind `self.` or `Self::`, and `@reference.member`
/// marks such an access. `@definition.variable.<kind>` and `@reference.variable` name a
/// variable a sigil sets apart from every other name, PHP's `$name` or Julia's `@name`
/// macro. A type or member reference reads its own namespace, then falls back to the values;
/// a variable reference reads only the variables. `@reference.value_or_type` reads the values
/// and the types together, scope by scope outward, a value winning within one scope. It suits
/// C++, where a variable or function hides a same-named class of the same or an outer scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Namespace {
    #[default]
    Values,
    Types,
    Members,
    Variables,
    /// Read by a reference only; nothing binds in it.
    ValuesOrTypes,
}

/// Finds the byte ranges of the names in a node's text.
type NameScan = fn(&str) -> Vec<Range<usize>>;

/// How a scopes query capture is read.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Role {
    /// A `@scope` region, or with `block` a `@scope.block`, which a `@function_scoped`
    /// definition binds past.
    Scope {
        block: bool,
    },
    Reference {
        namespace: Namespace,
    },
    /// A node whose text holds names the grammar leaves unparsed, which `scan` finds as byte
    /// ranges: a `@reference.braced` template naming references in braces, or
    /// `@reference.tokens` code whose every identifier token is a reference. Each reads
    /// `namespace` first, as `@reference.type.tokens` reads the types.
    Names {
        scan: NameScan,
        namespace: Namespace,
    },
    Definition {
        kind: DefKind,
        namespace: Namespace,
    },
    /// A `@binds_after` node, whose end is where the definitions of its match start to bind.
    BindsAfter,
    /// A `@function_scoped` node: the definitions of its match bind in the nearest enclosing
    /// scope that is not a block.
    FunctionScoped,
    /// An `@_` capture, which only feeds a predicate.
    Helper,
}

impl Role {
    pub(crate) fn from_capture(name: &str) -> Option<Self> {
        match name {
            "scope" => return Some(Self::Scope { block: false }),
            "scope.block" => return Some(Self::Scope { block: true }),
            "function_scoped" => return Some(Self::FunctionScoped),
            "binds_after" => return Some(Self::BindsAfter),
            _ if name.starts_with('_') => return Some(Self::Helper),
            _ => {}
        }
        match name.strip_prefix("reference") {
            Some(rest) => Self::reference(rest),
            None => Self::definition(name.strip_prefix("definition.")?),
        }
    }

    /// The `@reference<rest>` role: a bare reference, or one in the types or members, of a
    /// node or of the names a `.braced` or `.tokens` suffix scans its text for.
    fn reference(rest: &str) -> Option<Self> {
        let scans: [(&str, NameScan); 2] = [(".braced", braced_names), (".tokens", token_names)];
        for (suffix, scan) in scans {
            if let Some(rest) = rest.strip_suffix(suffix) {
                let namespace = Self::reference_namespace(rest)?;
                return Some(Self::Names { scan, namespace });
            }
        }
        Some(Self::Reference {
            namespace: Self::reference_namespace(rest)?,
        })
    }

    fn reference_namespace(rest: &str) -> Option<Namespace> {
        Some(match rest {
            "" => Namespace::Values,
            ".type" => Namespace::Types,
            ".member" => Namespace::Members,
            ".variable" => Namespace::Variables,
            ".value_or_type" => Namespace::ValuesOrTypes,
            _ => return None,
        })
    }

    /// The `@definition.<rest>` role, its namespace read off a `type.` or `member.` prefix.
    fn definition(rest: &str) -> Option<Self> {
        let (namespace, suffix) = if let Some(kind) = rest.strip_prefix("type.") {
            (Namespace::Types, kind)
        } else if let Some(kind) = rest.strip_prefix("member.") {
            (Namespace::Members, kind)
        } else if let Some(kind) = rest.strip_prefix("variable.") {
            (Namespace::Variables, kind)
        } else {
            (Namespace::Values, rest)
        };
        Some(Self::Definition {
            kind: DefKind::from_suffix(suffix)?,
            namespace,
        })
    }
}

/// A language's scopes query, compiled once and checked: every capture is a scope, a
/// reference, a definition of a known kind or a predicate helper, and every predicate is
/// one deadhead evaluates.
#[derive(Debug)]
pub struct ScopesQuery {
    query: Query,
    roles: Vec<Role>,
    predicates: TreePredicates,
}

impl ScopesQuery {
    pub fn new(language: &Language, source: &str) -> Result<Self, QueryIndexError> {
        let (query, roles, predicates) = compile_roles(language, source, Role::from_capture)?;
        Ok(Self {
            query,
            roles,
            predicates,
        })
    }
}

/// A scope region: its byte span, the scope enclosing it, and the definitions introduced
/// directly in it keyed by name, each from the byte its binding starts at. `types` holds those in a language's second namespace, a
/// TypeScript interface beside a same-named const or a Rust field beside a same-named
/// function, and `members` those only a qualified access reaches, a Rust method; either
/// stays empty where a language has none. Iterating a map yields no particular order, so a reader of
/// [`Self::definitions`] keys what it reads by name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeEntry {
    from: usize,
    to: usize,
    parent: Option<usize>,
    block: bool,
    defs: NameTable,
    types: NameTable,
    members: NameTable,
    variables: NameTable,
}

impl ScopeEntry {
    pub fn byte_range(&self) -> Range<usize> {
        self.from..self.to
    }

    /// The index into [`ScopeCaptures::scopes`] of the smallest scope strictly enclosing this.
    pub fn parent(&self) -> Option<usize> {
        self.parent
    }

    /// The definition of `name` introduced directly in this scope, the first one wins.
    pub fn definition(&self, name: &str) -> Option<NodeId> {
        Some(self.defs.get(name)?.first()?.1)
    }

    /// Each definition introduced directly in this scope with the name it binds, the first
    /// of a name only, in no particular order.
    pub fn definitions(&self) -> impl Iterator<Item = (&str, NodeId)> + '_ {
        self.defs.iter().map(|(name, nodes)| (&**name, nodes[0].1))
    }

    /// Every definition introduced directly in this scope with the name it binds and the
    /// byte its binding starts at, a name's in the order the scope gained them and the names
    /// in no particular order.
    pub fn bindings(&self) -> impl Iterator<Item = (&str, usize, NodeId)> + '_ {
        self.defs
            .iter()
            .flat_map(|(name, nodes)| nodes.iter().map(move |&(from, node)| (&**name, from, node)))
    }

    fn table(&self, namespace: Namespace) -> &NameTable {
        match namespace {
            Namespace::Values => &self.defs,
            Namespace::Types => &self.types,
            Namespace::Members => &self.members,
            Namespace::Variables => &self.variables,
            Namespace::ValuesOrTypes => unreachable!("a reference-only namespace has no table"),
        }
    }

    fn table_mut(&mut self, namespace: Namespace) -> &mut NameTable {
        match namespace {
            Namespace::Values => &mut self.defs,
            Namespace::Types => &mut self.types,
            Namespace::Members => &mut self.members,
            Namespace::Variables => &mut self.variables,
            Namespace::ValuesOrTypes => unreachable!("a reference-only namespace has no table"),
        }
    }

    fn contains(&self, from: usize, to: usize) -> bool {
        self.from <= from && to <= self.to
    }
}

/// One `@definition.<kind>` capture. `binds_from` is the end of the `@binds_after` in its
/// match, the byte its name starts to bind at, or 0 when it binds throughout its scope.
/// `function_scoped` marks a match tagging `@function_scoped`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Definition {
    node: NodeId,
    kind: DefKind,
    namespace: Namespace,
    binds_from: usize,
    function_scoped: bool,
}

impl Definition {
    pub fn node(&self) -> NodeId {
        self.node
    }

    pub fn kind(&self) -> DefKind {
        self.kind
    }

    pub fn namespace(&self) -> Namespace {
        self.namespace
    }
}

/// One use of a name: a `@reference` capture, or one placeholder in a `@reference.braced`
/// template. `from..to` spans the name, the whole node for a capture and the placeholder's
/// name within the template, which is the node. `namespace` is the one it reads first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    node: NodeId,
    from: usize,
    to: usize,
    namespace: Namespace,
}

impl Reference {
    /// A use of the name spanning `span` within `node`, read in `namespace`.
    fn at(node: NodeId, span: Range<usize>, namespace: Namespace) -> Self {
        Self {
            node,
            from: span.start,
            to: span.end,
            namespace,
        }
    }

    pub fn node(&self) -> NodeId {
        self.node
    }

    /// The bytes naming the reference, within its node's span.
    pub fn byte_range(&self) -> Range<usize> {
        self.from..self.to
    }

    /// The name the reference uses, surrounding whitespace dropped.
    pub fn name<'s>(&self, source: &'s str) -> &'s str {
        source[self.from..self.to].trim()
    }

    pub fn namespace(&self) -> Namespace {
        self.namespace
    }
}

/// The scope regions, definitions and references a scopes query tags over one tree, each
/// definition already assigned to its scope. The binding resolver, the corpus symbol table
/// and the unused-binding flags all read it, so the capture walk runs once per file. Empty
/// for a file with no scopes query or no scope regions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeCaptures {
    /// Sorted in pre-order, one entry per distinct byte range. Two nodes with one span
    /// are one region, and the first captured would own every definition anyway.
    scopes: Vec<ScopeEntry>,
    definitions: Vec<Definition>,
    references: Vec<Reference>,
    def_ids: FixedBitSet,
    import_ids: FixedBitSet,
}

/// What a scopes query's matches captured, gathered match by match, before any definition
/// is assigned to its scope.
#[derive(Default)]
pub(crate) struct ScopeCollector {
    spans: Vec<(Range<usize>, bool)>,
    definitions: Vec<Definition>,
    references: Vec<Reference>,
}

impl ScopeCollector {
    /// Reads one match's `captures` by the role `roles` gives each capture index.
    pub(crate) fn add(
        &mut self,
        captures: &[QueryCapture<'_>],
        roles: &[Role],
        flat: &FlatTree,
        source: &str,
    ) {
        let binds_from = captures
            .iter()
            .find(|cap| matches!(roles[cap.index as usize], Role::BindsAfter))
            .map_or(0, |cap| cap.node.end_byte());
        let function_scoped = captures
            .iter()
            .any(|cap| matches!(roles[cap.index as usize], Role::FunctionScoped));
        for cap in captures {
            let node = flat.id_of(cap.node);
            match roles[cap.index as usize] {
                Role::Scope { block } => self.spans.push((flat.byte_range(node), block)),
                Role::Reference { namespace } => {
                    let span = flat.byte_range(node);
                    self.references.push(Reference::at(node, span, namespace));
                }
                Role::Names { scan, namespace } => {
                    let start = flat.byte_range(node).start;
                    let names = scan(&source[flat.byte_range(node)]).into_iter();
                    self.references.extend(names.map(|name| {
                        let span = start + name.start..start + name.end;
                        Reference::at(node, span, namespace)
                    }));
                }
                Role::Definition { kind, namespace } => self.definitions.push(Definition {
                    node,
                    kind,
                    namespace,
                    binds_from,
                    function_scoped,
                }),
                Role::BindsAfter | Role::FunctionScoped | Role::Helper => {}
            }
        }
    }
}

/// A name's text as its node spans it, surrounding whitespace dropped.
pub(crate) fn name_text<'s>(flat: &FlatTree, n: NodeId, source: &'s str) -> &'s str {
    flat.text(n, source).trim()
}

impl ScopeCaptures {
    /// Runs `query` over `file` once and assigns each definition to its owning scope.
    pub(crate) fn collect(
        file: ParsedFile<'_>,
        query: &ScopesQuery,
        recoveries: &[Recovery],
    ) -> Self {
        let ParsedFile { tree, flat, source } = file;
        let mut collector = ScopeCollector::default();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(&query.query, tree.root_node(), source.as_bytes());
        while let Some(m) = matches.next() {
            if query.predicates.builtin_holds(m, flat, source) {
                collector.add(m.captures(), &query.roles, flat, source);
            }
        }
        Self::gathered(collector, recoveries, flat, source)
    }

    /// What `collector` gathered, each definition assigned to its owning scope. A scope inside
    /// a callable of `recoveries` that runs past the callable's own end stops there, so the
    /// code after it reads at the scope around the callable.
    pub(crate) fn gathered(
        collector: ScopeCollector,
        recoveries: &[Recovery],
        flat: &FlatTree,
        source: &str,
    ) -> Self {
        let ScopeCollector {
            mut spans,
            definitions,
            references,
        } = collector;
        for r in recoveries {
            for (span, _) in &mut spans {
                if (r.start..r.cut).contains(&span.start) && span.end > r.cut {
                    span.end = r.end;
                }
            }
        }
        if spans.is_empty() {
            return Self::default();
        }
        let n = flat.node_count();
        let mut def_ids = FixedBitSet::with_capacity(n);
        let mut import_ids = FixedBitSet::with_capacity(n);
        for d in &definitions {
            def_ids.insert(d.node.index());
            if d.kind == DefKind::Import {
                import_ids.insert(d.node.index());
            }
        }
        let mut caps = Self {
            scopes: scope_forest(spans),
            definitions,
            references,
            def_ids,
            import_ids,
        };
        caps.assign_definitions(flat, source);
        caps
    }

    /// Files each definition under its owning scope, hoisted ones in the scope enclosing
    /// it.
    fn assign_definitions(&mut self, flat: &FlatTree, source: &str) {
        for i in 0..self.definitions.len() {
            let d = self.definitions[i];
            let Some(owner) = self.definition_scope(&d, flat.byte_range(d.node)) else {
                continue;
            };
            let scope = &mut self.scopes[owner];
            scope
                .table_mut(d.namespace)
                .entry(name_text(flat, d.node, source).into())
                .or_default()
                .push((d.binds_from, d.node));
        }
    }

    pub fn scopes(&self) -> &[ScopeEntry] {
        &self.scopes
    }

    pub fn definitions(&self) -> &[Definition] {
        &self.definitions
    }

    pub fn references(&self) -> &[Reference] {
        &self.references
    }

    /// Whether `n` is a definition site, which is never also a use.
    pub fn is_definition(&self, n: NodeId) -> bool {
        self.def_ids.contains(n.index())
    }

    /// Whether `n` is an import, a name bound to a definition in another file.
    pub fn is_import(&self, n: NodeId) -> bool {
        self.import_ids.contains(n.index())
    }

    /// The innermost scope containing `range`.
    fn innermost(&self, range: &Range<usize>) -> Option<usize> {
        let mut i = self
            .scopes
            .partition_point(|s| s.from <= range.start)
            .checked_sub(1)?;
        // The last scope starting at or before `range` is nested in every scope containing
        // it, so the innermost container is on its chain of parents.
        loop {
            if self.scopes[i].contains(range.start, range.end) {
                return Some(i);
            }
            i = self.scopes[i].parent?;
        }
    }

    /// The index into [`Self::scopes`] of the scope a definition spanning `range` belongs
    /// to: the innermost containing it or, when `hoist`, the one enclosing that. `None`
    /// when no scope contains it; a hoisted definition with no enclosing scope keeps the
    /// innermost.
    pub fn owning_scope(&self, range: Range<usize>, hoist: bool) -> Option<usize> {
        let inner = self.innermost(&range)?;
        if !hoist {
            return Some(inner);
        }
        Some(self.scopes[inner].parent.unwrap_or(inner))
    }

    /// The index into [`Self::scopes`] of the scope `d`, spanning `range`, binds in: its
    /// [`Self::owning_scope`], or for a `@function_scoped` definition the nearest scope at
    /// or around that which is not a block.
    pub fn definition_scope(&self, d: &Definition, range: Range<usize>) -> Option<usize> {
        let mut owner = self.owning_scope(range, d.kind.is_hoisted())?;
        while d.function_scoped && self.scopes[owner].block {
            let Some(parent) = self.scopes[owner].parent else {
                break;
            };
            owner = parent;
        }
        Some(owner)
    }

    /// The definition a reference spanning `range` resolves to: the nearest enclosing scope
    /// binding `name` where the reference sits, the latest binding there when several
    /// shadow one another, or `None` for a free name (an import from elsewhere, a builtin). A
    /// type or member reference tries its namespace first and falls back to the values, where
    /// a class declares its type and a path names a free function. A value-or-type reference
    /// reads both in each scope, the values first.
    pub fn lookup_definition(
        &self,
        range: Range<usize>,
        name: &str,
        namespace: Namespace,
    ) -> Option<NodeId> {
        let inner = self.innermost(&range)?;
        let nearest = |namespaces: &[Namespace]| {
            let mut s = Some(inner);
            while let Some(i) = s {
                let scope = &self.scopes[i];
                let bound = namespaces.iter().find_map(|&namespace| {
                    let entries = scope.table(namespace).get(name)?;
                    bound_at(entries, range.start)
                });
                if bound.is_some() {
                    return bound;
                }
                s = scope.parent;
            }
            None
        };
        match namespace {
            Namespace::Values | Namespace::Variables => nearest(&[namespace]),
            Namespace::Types | Namespace::Members => {
                nearest(&[namespace]).or_else(|| nearest(&[Namespace::Values]))
            }
            Namespace::ValuesOrTypes => nearest(&[Namespace::Values, Namespace::Types]),
        }
    }

    /// Each reference's definition, split into in-file bindings and imports, both sorted by
    /// reference. A definition site is never bound as a use, and a free name stays unbound.
    /// A template node naming several definitions pairs with each.
    pub(crate) fn resolve(&self, source: &str) -> (ReferencePairs, ReferencePairs) {
        let mut bindings = BTreeMap::new();
        let mut imports = BTreeMap::new();
        for r in &self.references {
            if self.is_definition(r.node) {
                continue;
            }
            let Some(d) = self.lookup_definition(r.byte_range(), r.name(source), r.namespace)
            else {
                continue;
            };
            let table = if self.is_import(d) {
                &mut imports
            } else {
                &mut bindings
            };
            table.insert((r.node, r.from), d);
        }
        let pairs = |table: BTreeMap<(NodeId, usize), NodeId>| {
            table.into_iter().map(|((r, _), d)| (r, d)).collect()
        };
        (pairs(bindings), pairs(imports))
    }
}

/// The definition among a name's `entries` bound at byte `at`: the one whose binding started
/// last, the first of those on a tie.
fn bound_at(entries: &[(usize, NodeId)], at: usize) -> Option<NodeId> {
    entries
        .iter()
        .rev()
        .filter(|&&(from, _)| from <= at)
        .max_by_key(|&&(from, _)| from)
        .map(|&(_, d)| d)
}

/// The byte ranges, within a braced template's `text`, of the names its placeholders use:
/// `{name}`, `{name:spec}`, and a `name$` width or precision in a spec. `{{` is a literal
/// brace, and a positional `{0}` or `{}` names nothing.
fn braced_names(text: &str) -> Vec<Range<usize>> {
    let mut names = Vec::new();
    let mut rest = 0;
    while let Some(open) = text[rest..].find('{').map(|i| rest + i) {
        if text[open + 1..].starts_with('{') {
            rest = open + 2;
            continue;
        }
        let Some(close) = text[open..].find('}').map(|i| open + i) else {
            break;
        };
        let inner = open + 1..close;
        let (arg, spec) = match text[inner.clone()].find(':') {
            Some(colon) => (
                inner.start..inner.start + colon,
                inner.start + colon + 1..close,
            ),
            None => (inner.clone(), close..close),
        };
        names.push(arg);
        for (dollar, _) in text[spec.clone()].match_indices('$') {
            let end = spec.start + dollar;
            let start = text[spec.start..end]
                .rfind(|c: char| !is_identifier_char(c))
                .map_or(spec.start, |i| spec.start + i + 1);
            names.push(start..end);
        }
        rest = close + 1;
    }
    names.retain(|r| is_identifier(&text[r.clone()]));
    names
}

/// The byte ranges, within the unparsed code `text`, of its identifier tokens. A name inside
/// a string or character literal or a comment is none, nor is a number's suffix, nor a
/// member read after `.` or `->`.
fn token_names(text: &str) -> Vec<Range<usize>> {
    let mut names = Vec::new();
    let mut at = 0;
    let mut member = false;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let len = token_len(rest, c);
        if is_identifier_char(c) && !c.is_numeric() && !member {
            names.push(at..at + len);
        }
        let token = &rest[..len];
        if !c.is_whitespace() && !token.starts_with("//") && !token.starts_with("/*") {
            member = token == "." || token == "->";
        }
        at += len;
    }
    names
}

/// The length of the token `rest` opens with, its first character `c`: a comment, a string or
/// character literal, an identifier or number, `--` or `->`, or else that one character.
fn token_len(rest: &str, c: char) -> usize {
    if rest.starts_with("//") {
        rest.find('\n').unwrap_or(rest.len())
    } else if let Some(body) = rest.strip_prefix("/*") {
        body.find("*/").map_or(rest.len(), |end| end + 4)
    } else if c == '"' || c == '\'' {
        quoted_len(rest, c)
    } else if is_identifier_char(c) {
        rest.find(|c| !is_identifier_char(c)).unwrap_or(rest.len())
    } else if rest.starts_with("--") || rest.starts_with("->") {
        2
    } else {
        c.len_utf8()
    }
}

/// The length of the literal `rest` opens with its `quote`, through the closing quote a
/// backslash does not escape, or all of `rest` if none closes it.
fn quoted_len(rest: &str, quote: char) -> usize {
    let mut escaped = false;
    for (i, c) in rest.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            return i + 1;
        }
    }
    rest.len()
}

fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_identifier(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && s.chars().all(is_identifier_char)
}

/// The scope regions in pre-order, one per distinct span, each linked to the smallest
/// strictly larger region containing it. Regions are tree nodes, so any two are nested or
/// disjoint. A span is a block only when every capture of it says so.
fn scope_forest(mut spans: Vec<(Range<usize>, bool)>) -> Vec<ScopeEntry> {
    spans.sort_unstable_by_key(|(r, block)| (r.start, std::cmp::Reverse(r.end), *block));
    spans.dedup_by(|later, kept| later.0 == kept.0);
    let mut scopes: Vec<ScopeEntry> = Vec::with_capacity(spans.len());
    let mut open: Vec<usize> = Vec::new();
    for (r, block) in spans {
        while open.last().is_some_and(|&top| scopes[top].to < r.end) {
            open.pop();
        }
        open.push(scopes.len());
        scopes.push(ScopeEntry {
            from: r.start,
            to: r.end,
            parent: open.iter().rev().nth(1).copied(),
            block,
            defs: HashMap::new(),
            types: HashMap::new(),
            members: HashMap::new(),
            variables: HashMap::new(),
        });
    }
    scopes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(spans: &[Range<usize>]) -> ScopeCaptures {
        ScopeCaptures {
            scopes: scope_forest(spans.iter().map(|r| (r.clone(), false)).collect()),
            ..ScopeCaptures::default()
        }
    }

    fn range_of(c: &ScopeCaptures, i: Option<usize>) -> Option<Range<usize>> {
        i.map(|i| c.scopes[i].byte_range())
    }

    #[test]
    fn owning_scope_is_the_innermost_container_or_its_parent_when_hoisted() {
        // A file holding two functions, the second holding a loop.
        let c = caps(&[0..100, 50..90, 10..40, 60..80]);
        assert_eq!(range_of(&c, c.owning_scope(65..66, false)), Some(60..80));
        assert_eq!(range_of(&c, c.owning_scope(65..66, true)), Some(50..90));
        assert_eq!(range_of(&c, c.owning_scope(45..46, false)), Some(0..100));
        // A hoisted definition with nothing enclosing its scope keeps that scope.
        assert_eq!(range_of(&c, c.owning_scope(45..46, true)), Some(0..100));
        assert_eq!(c.owning_scope(150..151, false), None);
    }

    #[test]
    fn owning_scope_skips_a_disjoint_earlier_sibling() {
        // The last scope starting before 45 is 10..40, which ends before it.
        let c = caps(&[0..100, 10..40, 20..30]);
        assert_eq!(range_of(&c, c.owning_scope(45..46, false)), Some(0..100));
    }

    #[test]
    fn duplicate_spans_are_one_region() {
        let c = caps(&[0..10, 0..10, 2..5]);
        assert_eq!(c.scopes.len(), 2);
        assert_eq!(range_of(&c, c.owning_scope(3..4, true)), Some(0..10));
    }

    #[test]
    fn lookup_prefers_the_nearest_definition_and_types_in_a_type_position() {
        let mut c = caps(&[0..100, 10..50]);
        let outer = NodeId::new(1);
        let inner = NodeId::new(2);
        let ty = NodeId::new(3);
        c.scopes[0].defs.insert("x".into(), vec![(0, outer)]);
        c.scopes[1].defs.insert("x".into(), vec![(0, inner)]);
        c.scopes[0].types.insert("x".into(), vec![(0, ty)]);
        c.scopes[0].defs.insert("y".into(), vec![(0, outer)]);
        assert_eq!(
            c.lookup_definition(20..21, "x", Namespace::Values),
            Some(inner)
        );
        assert_eq!(
            c.lookup_definition(60..61, "x", Namespace::Values),
            Some(outer)
        );
        assert_eq!(c.lookup_definition(20..21, "x", Namespace::Types), Some(ty));
        // No type of the name: a type position falls back to the values.
        assert_eq!(
            c.lookup_definition(20..21, "y", Namespace::Types),
            Some(outer)
        );
        assert_eq!(c.lookup_definition(20..21, "z", Namespace::Values), None);
    }

    #[test]
    fn braced_names_read_placeholders_and_dollar_arguments() {
        fn names(text: &str) -> Vec<&str> {
            braced_names(text).into_iter().map(|r| &text[r]).collect()
        }
        assert_eq!(
            names("\"{a} {b:?} {} {0} {{c}} {d:>w$.p$}\""),
            ["a", "b", "d", "w", "p"]
        );
        assert_eq!(names("{:1$} {x"), Vec::<&str>::new());
        assert_eq!(names("{ünï}"), ["ünï"]);
    }

    #[test]
    fn token_names_read_identifiers_outside_literals_and_comments() {
        assert_eq!(
            token_texts("do { f(x, 0x1f); g(\"h \\\" i\", 'j'); } /* k */ // l\n m##n"),
            ["do", "f", "x", "g", "m", "n"]
        );
    }

    #[test]
    fn token_names_skip_a_member_after_a_dot_or_arrow() {
        assert_eq!(
            token_texts("(p)->count + v . size + ns::helper(q.r->s)"),
            ["p", "v", "ns", "helper", "q"]
        );
    }

    #[test]
    fn token_names_find_an_arrow_as_c_lexes_one() {
        assert_eq!(
            token_texts("x-->count + (p)-> /* c */ size"),
            ["x", "count", "p"]
        );
    }

    fn token_texts(text: &str) -> Vec<&str> {
        token_names(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn capture_names_route_to_roles() {
        assert!(matches!(
            Role::from_capture("definition.type.import"),
            Some(Role::Definition {
                kind: DefKind::Import,
                namespace: Namespace::Types
            })
        ));
        assert!(matches!(
            Role::from_capture("definition.assign"),
            Some(Role::Definition {
                kind: DefKind::Assign,
                namespace: Namespace::Values
            })
        ));
        assert!(matches!(
            Role::from_capture("definition.member.function"),
            Some(Role::Definition {
                kind: DefKind::Function,
                namespace: Namespace::Members
            })
        ));
        assert!(matches!(
            Role::from_capture("reference.member"),
            Some(Role::Reference {
                namespace: Namespace::Members
            })
        ));
        assert!(matches!(Role::from_capture("_self"), Some(Role::Helper)));
        assert!(Role::from_capture("definition.widget").is_none());
        assert!(Role::from_capture("name").is_none());
    }
}
