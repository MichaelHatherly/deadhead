//! Query-driven node identification. A language's `.scm` query tags every construct deadhead
//! measures with a capture naming the concept. Running it once over a tree yields a
//! [`QueryIndex`]: the measured units, plus per concept the nodes the query tagged. Metric
//! code only asks whether a node was tagged, never which node type it is.

use std::collections::{HashMap, HashSet};
use std::ops::Index;

use fixedbitset::FixedBitSet;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use tracing::info_span;
use tree_sitter::{Language, Query, QueryCapture, QueryCursor, QueryPredicate, StreamingIterator};

use crate::bindings::{ScopeCaptures, ScopesQuery};
use crate::flat_tree::{FlatTree, NodeId, ParsedFile};
use crate::patterns::PatternIndex;
use crate::predicates::compile_query;

/// Why a concept query cannot index a tree.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum QueryIndexError {
    #[error(transparent)]
    Query(#[from] tree_sitter::QueryError),
    /// A capture with no concept to record into: a typo in the query, caught when it
    /// compiles even if it never matches a node.
    #[error("unknown capture name @{0}")]
    UnknownCapture(String),
    /// A predicate tree-sitter does not evaluate itself would be silently ignored, so every
    /// match would pass it.
    #[error("unsupported predicate #{0} in a concept query")]
    UnsupportedPredicate(String),
    /// A supported predicate given arguments it cannot read.
    #[error("malformed arguments to predicate #{name}: {reason}")]
    MalformedPredicate { name: String, reason: String },
}

macro_rules! concept_names {
    ($($variant:ident => $capture:literal,)+) => {
        /// The concepts a language query may capture, the contract between a `.scm` and
        /// [`QueryIndex`]. `@function` is not one: it marks a unit.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum ConceptName {
            $($variant,)+
        }

        impl ConceptName {
            /// Every concept, in declaration order.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            /// The capture name a query tags this concept with.
            pub const fn capture(self) -> &'static str {
                match self {
                    $(Self::$variant => $capture,)+
                }
            }

            pub fn from_capture(name: &str) -> Option<Self> {
                match name {
                    $($capture => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

concept_names! {
    ShortFunction => "short_function",
    Decision => "decision",
    Continuation => "continuation",
    // One arm of a multi-way branch, co-tagged `@decision`: cyclomatic counts each arm as a
    // path, cognitive complexity charges the enclosing `Multiway` once instead.
    Arm => "arm",
    Multiway => "multiway",
    Nesting => "nesting",
    ShortCircuit => "short_circuit",
    Parameter => "parameter",
    // A parameter its callable holds directly, with no list around it, as Swift's are: the
    // callable's own such parameters are its list.
    BareParameter => "bare_parameter",
    // A parameter-list child opening the keyword-argument region, or the marker an
    // annotated splat wraps as its first named child: Julia's `;`, Python's `*args`,
    // `**kwargs` and bare `*`. Parameters past it are named at the call site.
    KeywordBoundary => "keyword_boundary",
    // A parameter-list child that marks the list and names no parameter: Python's `/`, C's
    // `(void)`.
    ParameterMarker => "parameter_marker",
    // A method's receiver written in its parameter list, Python's `self` or Rust's `&self`:
    // bound by the call, so neither counted nor reported unused.
    Receiver => "receiver",
    Body => "body",
    // The statement an `if` arm or a loop runs where the grammar allows a bare statement
    // as well as a block: `npath` reads it as a path, never as condition.
    Branch => "branch",
    // A node whose children run in sequence and that is no `@body`: a switch arm holding its
    // statements directly. Rules reading a statement run read it; rules comparing bodies do
    // not.
    Statements => "statements",
    Catch => "catch",
    // The variable a `@catch` handler binds the caught exception to, which a flag on the
    // handler names.
    CatchName => "catch_name",
    Comment => "comment",
    // The literal text inside a string: its content and escapes, never an interpolation. A
    // clone's hash and size leave it out, so a literal's value drops out of the clone.
    LiteralText => "literal_text",
    Name => "name",
    TrivialBody => "trivial_body",
    Return => "return",
    Finally => "finally",
    Call => "call",
    BinaryExpr => "binary_expr",
    Conditional => "conditional",
    Terminal => "terminal",
    // A statement a `goto` can land on, so the code after it runs even past a terminal.
    JumpTarget => "jump_target",
    // A statement label's name where a label can also name a loop, as Go's can: the
    // statement is a jump target only when a `@goto` in the same callable names it.
    Label => "label",
    // The label name a `goto` jumps to.
    Goto => "goto",
    // Code compiled only under a condition, such as a C `#if` block; a rule looking for
    // the next statement reads through it to the statements inside.
    ConditionalBlock => "conditional_block",
    // An attribute that may compile the statement after it out, such as Rust's `#[cfg(...)]`;
    // a jump it precedes ends nothing for certain.
    ConditionalAttribute => "conditional_attribute",
    Operator => "operator",
    Loop => "loop",
    Switch => "switch",
    Ternary => "ternary",
    // A name a conditional expression binds for an arm, Zig's `|v|`: `npath` reads it as
    // neither arm nor condition.
    Payload => "payload",
    Try => "try",
    Case => "case",
    // The arm a conditional takes when no other arm's condition holds: an `else`, or a `case`
    // arm that matches anything. Without one, a value no arm takes runs nothing.
    DefaultArm => "default_arm",
    // A callable's defining name, captured only where the first `@name` would mislabel it,
    // such as the final component of a qualified method `Module.method`.
    DefName => "def_name",
    // A node after a `@def_name` that leaves the name ending its parent, Lua's `<const>`.
    NameAttribute => "name_attribute",
    // Work a callable does in its signature, so an empty body with one is not empty: a PHP
    // promoted parameter, a C++ member-initializer list, a bound on an argument-free Rust fn.
    Init => "init",
    // A callable whose construct delimits its body, so an absent block is an empty
    // implementation rather than a declaration.
    RequiresBody => "requires_body",
    // A body that only spells a declaration, such as Python's lone `...`, so the callable
    // reads as bodyless.
    StubBody => "stub_body",
    // A name a statement declares bound outside its function, Python's `global` and
    // `nonlocal`: an assignment to it in that function rebinds rather than shadows.
    OuterName => "outer_name",
    // A call passing on every argument of its callable without naming them, Ruby's bare
    // `super`: every parameter is used.
    ForwardsParameters => "forwards_parameters",
    // A parameter's name, anchored to a signature so a call's arguments never match.
    ParameterName => "parameter_name",
    // A handler broad enough to swallow interrupts and exits; the query decides broadness.
    BroadCatch => "broad_catch",
    // A call's target name, the final name of a member or qualified call.
    Callee => "callee",
    // A container whose direct named children are top-level code.
    Toplevel => "toplevel",
    // A top-level form that declares rather than executes; it breaks a top-level run.
    Declaration => "declaration",
    // A declaration binding a name to a value, such as `const SHAPE = {...}`.
    Binder => "binder",
    // A write to a variable or place, including a compound or increment form.
    Assignment => "assignment",
    // A callable the parse nested in a body where the language defines none: error recovery
    // ran the callable holding it past its own end, which falls just before it.
    Recovered => "recovered",
}

const FUNCTION_CAPTURE: &str = "function";

/// Nodes one query tagged for one concept: sorted in pre-order, each once, with a bitset
/// over the tree's nodes for constant-time membership.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Concept {
    nodes: Vec<NodeId>,
    members: FixedBitSet,
}

impl Concept {
    fn from_nodes(mut nodes: Vec<NodeId>, node_count: usize) -> Self {
        nodes.sort_unstable();
        nodes.dedup();
        let mut members = FixedBitSet::with_capacity(node_count);
        for n in &nodes {
            members.insert(n.index());
        }
        Self { nodes, members }
    }

    pub fn nodes(&self) -> &[NodeId] {
        &self.nodes
    }

    /// Membership as a bitset over the tree's nodes, as long as the tree has nodes.
    pub fn members(&self) -> &FixedBitSet {
        &self.members
    }

    pub fn contains(&self, n: NodeId) -> bool {
        self.members.contains(n.index())
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

/// A concept is written as its nodes alone; the membership bitset follows from them, sized
/// to the tree by [`QueryIndex::restore`].
impl Serialize for Concept {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.nodes.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Concept {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let nodes = Vec::<NodeId>::deserialize(deserializer)?;
        let extent = nodes.iter().map(|n| n.index() + 1).max().unwrap_or(0);
        Ok(Self::from_nodes(nodes, extent))
    }
}

/// A language's node-identification query, compiled once and checked against the concept
/// contract: every capture is `@function`, a [`ConceptName`] or a `_`-prefixed helper, and
/// every predicate is one tree-sitter evaluates itself.
#[derive(Debug)]
pub struct ConceptQuery {
    query: Query,
    /// Per capture index, what it records into.
    slots: Vec<Slot>,
}

impl ConceptQuery {
    pub fn new(language: &Language, source: &str) -> Result<Self, QueryIndexError> {
        let (query, any_text) = compile_query(language, source)?;
        let slots = query
            .capture_names()
            .iter()
            .map(|&name| {
                concept_role(name).ok_or_else(|| QueryIndexError::UnknownCapture(name.to_owned()))
            })
            .collect::<Result<_, _>>()?;
        let patterns = 0..query.pattern_count();
        if let Some(name) = unsupported_concept_predicate(&query, &any_text, patterns) {
            return Err(QueryIndexError::UnsupportedPredicate(name));
        }
        Ok(Self { query, slots })
    }
}

/// What a concept query files a capture's node under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Concept(ConceptName),
    Function,
    /// A `_`-prefixed capture, there for a text predicate to read; it files nothing.
    Helper,
}

/// How a concept query reads the capture `name`, or `None` for a name outside the contract.
pub(crate) fn concept_role(name: &str) -> Option<Slot> {
    match ConceptName::from_capture(name) {
        Some(c) => Some(Slot::Concept(c)),
        None if name == FUNCTION_CAPTURE => Some(Slot::Function),
        None if name.starts_with('_') => Some(Slot::Helper),
        None => None,
    }
}

/// The first predicate any of `patterns` of `query` calls that tree-sitter does not evaluate
/// itself, which a concept query may not call: `any_text` holds each pattern's `any-` text
/// calls, as [`compile_query`] reads them.
pub(crate) fn unsupported_concept_predicate(
    query: &Query,
    any_text: &[Vec<QueryPredicate>],
    patterns: impl IntoIterator<Item = usize>,
) -> Option<String> {
    patterns
        .into_iter()
        .find_map(|i| query.general_predicates(i).first().or(any_text[i].first()))
        .map(|p| p.operator.to_string())
}

/// A callable error recovery ran past its own end: it starts at `start`, holds a
/// `@recovered` definition from `cut`, and its own code ends at `end`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Recovery {
    pub(crate) start: usize,
    pub(crate) cut: usize,
    pub(crate) end: usize,
}

/// What a concept query's matches tagged, gathered match by match: per [`ConceptName`] the
/// nodes it tagged, and the `@function` nodes, each in match order.
#[derive(Clone, Debug)]
pub(crate) struct ConceptTags {
    tagged: Vec<Vec<NodeId>>,
    functions: Vec<NodeId>,
}

impl Default for ConceptTags {
    fn default() -> Self {
        Self {
            tagged: vec![Vec::new(); ConceptName::ALL.len()],
            functions: Vec::new(),
        }
    }
}

impl ConceptTags {
    /// The byte extents of the callables a `@recovered` definition cuts short.
    pub(crate) fn recoveries(&self, flat: &FlatTree) -> Vec<Recovery> {
        let mut recovered = self.tagged[ConceptName::Recovered as usize].clone();
        if recovered.is_empty() {
            return Vec::new();
        }
        recovered.sort_unstable();
        self.functions
            .iter()
            .filter_map(|&f| {
                let cut = recovery_cut(flat, &recovered, f)?;
                Some(Recovery {
                    start: flat.byte_range(f).start,
                    cut: flat.byte_range(cut).start,
                    end: flat.byte_range(last_before(cut)).end,
                })
            })
            .collect()
    }

    /// Files each of a match's `captures` under the concept `slots` gives its capture index.
    pub(crate) fn add(&mut self, captures: &[QueryCapture<'_>], slots: &[Slot], flat: &FlatTree) {
        for cap in captures {
            let id = flat.id_of(cap.node);
            match slots[cap.index as usize] {
                Slot::Concept(c) => self.tagged[c as usize].push(id),
                Slot::Function => self.functions.push(id),
                Slot::Helper => {}
            }
        }
    }
}

/// One measured unit: a run of sibling nodes and its 1-based first and last source line. A
/// callable definition is a run of one node; a run of several is top-level code, where no
/// single node spans the region. Never empty, and its nodes share a parent in source order.
/// A callable error recovery ran past its own end holds its `cut`, the `@recovered`
/// definition its own code ends before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unit {
    nodes: Vec<NodeId>,
    firstline: usize,
    lastline: usize,
    cut: Option<NodeId>,
}

impl Unit {
    pub fn nodes(&self) -> &[NodeId] {
        &self.nodes
    }

    /// The first node, the whole unit for a callable.
    pub fn node(&self) -> NodeId {
        self.nodes[0]
    }

    pub fn firstline(&self) -> usize {
        self.firstline
    }

    pub fn lastline(&self) -> usize {
        self.lastline
    }

    /// The `@recovered` definition a callable's own code ends before, if error recovery ran
    /// it past its end.
    pub fn cut(&self) -> Option<NodeId> {
        self.cut
    }

    /// The unit of the callable `f`, ending before the first of the pre-order sorted
    /// `recovered` definitions inside it.
    fn callable(f: NodeId, tree: &FlatTree, recovered: &[NodeId]) -> Self {
        let mut unit = Self::spanning(vec![f], tree);
        unit.cut = recovery_cut(tree, recovered, f);
        if let Some(cut) = unit.cut {
            // A preprocessor line's node ends with its newline, at the start of the next line.
            let end = tree.end_point(last_before(cut));
            unit.lastline = end.row + usize::from(end.column > 0);
        }
        unit
    }

    fn spanning(nodes: Vec<NodeId>, tree: &FlatTree) -> Self {
        let first = *nodes.first().expect("a unit has a node");
        let last = *nodes.last().expect("a unit has a node");
        Self {
            firstline: tree.start_point(first).row + 1,
            lastline: tree.end_point(last).row + 1,
            nodes,
            cut: None,
        }
    }
}

/// One tree's identified nodes: its units, the callable nodes among them, and per
/// [`ConceptName`] the [`Concept`] the query tagged, reached by indexing with the name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryIndex {
    units: Vec<Unit>,
    /// Each callable with a [`Unit::cut`] paired with the cut, sorted by callable.
    cuts: Vec<(NodeId, NodeId)>,
    function_ids: FixedBitSet,
    concepts: Vec<Concept>,
    /// The `@def_name` capture each node holds as a direct child, earliest first, so a
    /// lookup from a unit's parent reads a map instead of scanning every sibling.
    def_name_parents: HashMap<NodeId, NodeId>,
    /// What the scopes query tagged, shared by every reader of scopes so the capture walk
    /// runs once per file.
    scopes: ScopeCaptures,
    /// Each reference paired with its in-file definition, sorted by reference.
    bindings: Vec<(NodeId, NodeId)>,
    /// Each reference whose in-file binding a language's own lookup decided over the scope
    /// walk's, sorted.
    decided: Vec<NodeId>,
    /// Each reference paired with the import naming it, a definition in another file,
    /// sorted by reference. Kept apart from `bindings` so only cohesion reads it.
    imports: Vec<(NodeId, NodeId)>,
    /// What the pattern-rule queries captured, by rule.
    patterns: PatternIndex,
}

impl QueryIndex {
    /// Runs `query` once over `file`. `@function` captures become units; every other capture
    /// files its node under its concept. Top-level code between definitions then becomes
    /// units too. With a `scopes` query, a second pass binds each reference to its in-file
    /// definition.
    pub fn build(file: ParsedFile<'_>, query: &ConceptQuery, scopes: Option<&ScopesQuery>) -> Self {
        Self::build_with(file, query, scopes, true)
    }

    /// [`Self::build`] without the binding pass: the scopes query's captures are kept, so
    /// definitions and scope regions read as usual, but no reference is resolved. For a
    /// file that is read and never scored, whose definitions matter and references do not.
    pub fn build_unbound(
        file: ParsedFile<'_>,
        query: &ConceptQuery,
        scopes: Option<&ScopesQuery>,
    ) -> Self {
        Self::build_with(file, query, scopes, false)
    }

    fn build_with(
        file: ParsedFile<'_>,
        query: &ConceptQuery,
        scopes: Option<&ScopesQuery>,
        bindings: bool,
    ) -> Self {
        let mut tags = ConceptTags::default();
        let mut cursor = QueryCursor::new();
        let mut matches =
            cursor.matches(&query.query, file.tree.root_node(), file.source.as_bytes());
        while let Some(m) = matches.next() {
            tags.add(m.captures(), &query.slots, file.flat);
        }
        let scopes = scopes.map(|q| ScopeCaptures::collect(file, q, &tags.recoveries(file.flat)));
        Self::from_captures(file, tags, scopes, bindings)
    }

    /// The index of `file` from what its concept query tagged and, for a language with a
    /// scopes query, what that captured. `@function` captures become units; every other
    /// capture files its node under its concept. Top-level code between definitions then
    /// becomes units too. With `bindings`, each reference is bound to its in-file definition.
    pub(crate) fn from_captures(
        file: ParsedFile<'_>,
        tags: ConceptTags,
        scopes: Option<ScopeCaptures>,
        bindings: bool,
    ) -> Self {
        let (flat, source) = (file.flat, file.source);
        let n = flat.node_count();
        let ConceptTags {
            tagged,
            mut functions,
        } = tags;
        let concepts: Vec<Concept> = tagged
            .into_iter()
            .map(|nodes| Concept::from_nodes(nodes, n))
            .collect();
        let recovered = concepts[ConceptName::Recovered as usize].nodes();
        functions.sort_unstable();
        functions.dedup();
        let mut function_ids = FixedBitSet::with_capacity(n);
        for f in &functions {
            function_ids.insert(f.index());
        }
        let units: Vec<Unit> = functions
            .into_iter()
            .map(|f| Unit::callable(f, flat, recovered))
            .collect();
        let cuts = units
            .iter()
            .filter_map(|u| Some((u.node(), u.cut?)))
            .collect();
        let mut index = Self {
            units,
            cuts,
            function_ids,
            concepts,
            def_name_parents: HashMap::new(),
            scopes: ScopeCaptures::default(),
            bindings: Vec::new(),
            decided: Vec::new(),
            imports: Vec::new(),
            patterns: PatternIndex::default(),
        };
        index.append_toplevel_units(flat);
        index.index_def_name_parents(flat);
        if let Some(scopes) = scopes {
            index.scopes = scopes;
            if bindings {
                (index.bindings, index.imports) =
                    info_span!("bindings").in_scope(|| index.scopes.resolve(source));
            }
        }
        index
    }

    /// What each pattern rule's query captured in this file.
    pub fn patterns(&self) -> &PatternIndex {
        &self.patterns
    }

    pub(crate) fn set_patterns(&mut self, patterns: PatternIndex) {
        self.patterns = patterns;
    }

    /// Adds in-file `pairs` the scope walk could not make, keeping [`Self::bindings`] sorted.
    pub(crate) fn add_bindings(&mut self, pairs: Vec<(NodeId, NodeId)>) {
        self.bindings.extend(pairs);
        self.bindings.sort_unstable();
    }

    /// Binds each reference of `pairs` to its in-file definition, or to nothing, in place of
    /// what the scope walk bound it to: a language's own lookup decides them.
    pub(crate) fn decide(&mut self, pairs: Vec<(NodeId, Option<NodeId>)>) {
        let decided: HashSet<NodeId> = pairs.iter().map(|&(r, _)| r).collect();
        self.bindings.retain(|(r, _)| !decided.contains(r));
        self.decided = decided.into_iter().collect();
        self.decided.sort_unstable();
        self.add_bindings(
            pairs
                .into_iter()
                .filter_map(|(r, d)| Some((r, d?)))
                .collect(),
        );
    }

    /// The units in source order: by first line, then last.
    /// Sizes the bitsets a decoded index rebuilt from its concepts' nodes to the tree's
    /// `node_count` nodes, as a freshly built index has them. False when a node lies past
    /// the tree, an index written for another tree.
    pub(crate) fn restore(&mut self, node_count: usize) -> bool {
        if self.function_ids.len() != node_count
            || self.concepts.len() != ConceptName::ALL.len()
            || self.concepts.iter().any(|c| c.members.len() > node_count)
        {
            return false;
        }
        for concept in &mut self.concepts {
            concept.members.grow(node_count);
        }
        true
    }

    pub fn units(&self) -> &[Unit] {
        &self.units
    }

    /// The `@function` nodes as a bitset over the tree's nodes, [`Self::is_function`] for
    /// every node at once.
    pub fn functions(&self) -> &FixedBitSet {
        &self.function_ids
    }

    /// Whether `n` is a callable definition, the boundary unit-scoped metrics stop at.
    pub fn is_function(&self, n: NodeId) -> bool {
        self.function_ids.contains(n.index())
    }

    /// The [`Unit::cut`] in `n`'s subtree when `n` is the callable it cuts or an ancestor of
    /// the cut inside that callable, where `n`'s own code ends.
    pub(crate) fn cut_below(&self, flat: &FlatTree, n: NodeId) -> Option<NodeId> {
        let from = self.cuts.partition_point(|&(f, _)| f <= n);
        self.cuts[..from]
            .iter()
            .map(|&(_, c)| c)
            .find(|&c| n < c && c.get() < flat.subtree_end(n))
    }

    /// The earliest `@def_name` capture among `n`'s children.
    pub fn def_name_held_by(&self, n: NodeId) -> Option<NodeId> {
        self.def_name_parents.get(&n).copied()
    }

    /// The scope regions, definitions and references the scopes query tagged.
    pub fn scope_captures(&self) -> &ScopeCaptures {
        &self.scopes
    }

    /// Every reference paired with its in-file definition, sorted by reference.
    pub fn bindings(&self) -> &[(NodeId, NodeId)] {
        &self.bindings
    }

    /// Every reference paired with the import it resolves to, sorted by reference.
    pub fn imports(&self) -> &[(NodeId, NodeId)] {
        &self.imports
    }

    /// The in-file definition the reference `n` resolves to.
    pub fn binding(&self, n: NodeId) -> Option<NodeId> {
        lookup(&self.bindings, n)
    }

    /// Whether a language's own lookup decided the in-file binding of the reference `n`.
    pub fn decides(&self, n: NodeId) -> bool {
        self.decided.binary_search(&n).is_ok()
    }

    /// The import the reference `n` resolves to.
    pub fn import(&self, n: NodeId) -> Option<NodeId> {
        lookup(&self.imports, n)
    }

    /// Adds a unit for each maximal run of named children of a `@toplevel` container that
    /// are neither callables nor `@declaration`s, skipping comments, then re-sorts the units
    /// into source order. Runs stay contiguous so a diff touching a definition never scopes
    /// in the code around it. A language whose query names no container grows none.
    fn append_toplevel_units(&mut self, flat: &FlatTree) {
        let mut runs = Vec::new();
        for &container in self[ConceptName::Toplevel].nodes() {
            let mut run = Vec::new();
            for c in flat.named_children(container) {
                if self[ConceptName::Comment].contains(c) {
                    continue;
                }
                if self.is_function(c) || self[ConceptName::Declaration].contains(c) {
                    runs.extend((!run.is_empty()).then(|| std::mem::take(&mut run)));
                } else {
                    run.push(c);
                }
            }
            runs.extend((!run.is_empty()).then_some(run));
        }
        if runs.is_empty() {
            return;
        }
        self.units
            .extend(runs.into_iter().map(|r| Unit::spanning(r, flat)));
        self.units.sort_by_key(|u| (u.firstline, u.lastline));
    }

    /// Each `@def_name` under its parent, and under each further ancestor it ends: Lua
    /// wraps an assignment's targets in a list, so `f` in `M.f = function` ends the
    /// `M.f` and the list, and the statement holding them holds it. A `@name_attribute`
    /// after a node leaves it ending its parent.
    fn index_def_name_parents(&mut self, flat: &FlatTree) {
        let attributes = &self.concepts[ConceptName::NameAttribute as usize];
        for &n in self.concepts[ConceptName::DefName as usize].nodes() {
            let mut child = n;
            while let Some(p) = flat.parent(child) {
                self.def_name_parents.entry(p).or_insert(n);
                let last = flat
                    .named_children(p)
                    .filter(|&c| !attributes.contains(c))
                    .last();
                if last != Some(child) {
                    break;
                }
                child = p;
            }
        }
    }
}

/// The first of the pre-order sorted `recovered` definitions inside `node`'s subtree, where
/// the code of a callable `node` ends.
fn recovery_cut(flat: &FlatTree, recovered: &[NodeId], node: NodeId) -> Option<NodeId> {
    let first = *recovered.get(recovered.partition_point(|&r| r <= node))?;
    (first.get() < flat.subtree_end(node)).then_some(first)
}

/// The last node before `cut` in pre-order, which ends where the code before `cut` does: a
/// node ends with its last child.
pub(crate) fn last_before(cut: NodeId) -> NodeId {
    NodeId::new(cut.get() - 1)
}

fn lookup(pairs: &[(NodeId, NodeId)], n: NodeId) -> Option<NodeId> {
    pairs
        .binary_search_by_key(&n, |&(r, _)| r)
        .ok()
        .map(|i| pairs[i].1)
}

impl Index<ConceptName> for QueryIndex {
    type Output = Concept;

    fn index(&self, name: ConceptName) -> &Concept {
        &self.concepts[name as usize]
    }
}
