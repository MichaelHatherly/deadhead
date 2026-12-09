//! The two within-file edges a file's bindings imply, both read from the lexical bindings
//! [`crate::bindings`] resolves, and both syntactic and within one file.
//!
//! [`binding_groups`] is the undirected one: units link when they reference a common
//! file-local binding, and a nested callable links to the one enclosing it. It answers which
//! units belong together, so it drops a cross-cutting binding and has no direction.
//! [`binding_reference_edges`] is the directed one: one edge per reference, from the unit
//! that named a definition to the unit holding it, over every unit and with no cut.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use crate::flat_tree::NodeId;
use crate::query_index::ConceptName;
use crate::units::FileView;

/// A binding referenced by more than this fraction of a file's units is cross-cutting and
/// links nothing. Binding resolution already drops imported values and global names, so the
/// default keeps every file-local binding (1.0 never drops).
pub const COHESION_UBIQUITY: f64 = 1.0;

/// Byte spans that nest or are disjoint, as tree nodes and runs of sibling nodes are, with a
/// lookup for the innermost span containing a range.
///
/// The spans form a forest by containment, ordered by start with an outer span before an
/// inner one. The innermost span containing a range is then an ancestor of the last span
/// starting at or before it, so a lookup is a binary search and a short walk up instead of
/// a scan. Equal spans chain with the lowest index deepest, so it wins, as a scan keeping
/// the first strictly smaller span would pick it.
#[derive(Clone, Debug)]
pub struct NestedSpans {
    spans: Vec<Range<usize>>,
    /// Span indices by start ascending, then end descending, then index descending.
    order: Vec<usize>,
    /// Per span index, the innermost span enclosing it.
    parent: Vec<Option<usize>>,
}

impl NestedSpans {
    pub fn new(spans: Vec<Range<usize>>) -> Self {
        let mut order: Vec<usize> = (0..spans.len()).collect();
        order.sort_by(|&a, &b| {
            (spans[a].start, spans[b].end, b).cmp(&(spans[b].start, spans[a].end, a))
        });
        let mut parent = vec![None; spans.len()];
        let mut stack: Vec<usize> = Vec::new();
        for &i in &order {
            while stack
                .last()
                .is_some_and(|&top| spans[top].end < spans[i].end)
            {
                stack.pop();
            }
            parent[i] = stack.last().copied();
            stack.push(i);
        }
        Self {
            spans,
            order,
            parent,
        }
    }

    pub fn spans(&self) -> &[Range<usize>] {
        &self.spans
    }

    /// The index of the innermost span containing `range`, passing over `skip`, so a span's
    /// own range finds the span enclosing it.
    pub fn innermost(&self, range: &Range<usize>, skip: Option<usize>) -> Option<usize> {
        let k = self
            .order
            .partition_point(|&i| self.spans[i].start <= range.start);
        let mut at = self.order.get(k.checked_sub(1)?).copied();
        while let Some(i) = at {
            let s = &self.spans[i];
            if Some(i) != skip && s.start <= range.start && range.end <= s.end {
                return Some(i);
            }
            at = self.parent[i];
        }
        None
    }
}

/// Which unit owns a position or a definition in one file. Top-level code owns nothing for
/// the callable lookups: a run of statements has no name to resolve and cannot be moved the
/// way a definition can.
#[derive(Clone, Debug)]
pub struct UnitLookup<'a> {
    view: FileView<'a>,
    units: NestedSpans,
    /// Each callable named from outside its own span, keyed by the name node: a binder
    /// such as `const f = () => ...` holds `f` beside the arrow.
    bound: HashMap<NodeId, usize>,
}

impl<'a> UnitLookup<'a> {
    pub fn new(view: FileView<'a>) -> Self {
        let units = NestedSpans::new(view.units().iter().map(|u| view.unit_span(u)).collect());
        let mut bound = HashMap::new();
        for (ui, u) in view.units().iter().enumerate() {
            if view.is_callable(u)
                && let Some(name) = view.binder_name(u.node())
            {
                bound.insert(name, ui);
            }
        }
        Self { view, units, bound }
    }

    /// The unit spans, indexed as [`FileView::units`].
    pub fn unit_spans(&self) -> &NestedSpans {
        &self.units
    }

    /// The innermost unit whose span contains `range`, passing over `skip`.
    pub fn containing_unit(&self, range: &Range<usize>, skip: Option<usize>) -> Option<usize> {
        self.units.innermost(range, skip)
    }

    /// The innermost unit containing `range`, when it is a callable.
    pub fn containing_callable(&self, range: &Range<usize>, skip: Option<usize>) -> Option<usize> {
        self.containing_unit(range, skip)
            .filter(|&ui| self.is_callable(ui))
    }

    fn is_callable(&self, ui: usize) -> bool {
        self.view.is_callable(&self.view.units()[ui])
    }

    /// The callable a definition belongs to: the one it names, or else the one holding it.
    /// Every unit `bound` names is a callable, so this is [`Self::definition_unit`] when that
    /// unit is one.
    pub fn definition_owner(&self, def: NodeId) -> Option<usize> {
        let ui = self.definition_unit(def)?;
        self.is_callable(ui).then_some(ui)
    }

    /// The unit a definition belongs to for a reference edge: the callable it names, or
    /// else whichever unit holds it, top-level code included.
    fn definition_unit(&self, def: NodeId) -> Option<usize> {
        self.bound
            .get(&def)
            .copied()
            .or_else(|| self.containing_unit(&self.range(def), None))
    }

    fn range(&self, n: NodeId) -> Range<usize> {
        self.view.flat.byte_range(n)
    }

    /// Each callable unit with the callable enclosing it, if any.
    fn nesting(&self) -> impl Iterator<Item = (usize, Option<usize>)> + '_ {
        let spans = self.units.spans();
        (0..spans.len())
            .filter(|&ui| self.is_callable(ui))
            .map(move |ui| (ui, self.containing_callable(&spans[ui], Some(ui))))
    }
}

/// What each top-level `@binder`'s value holds: the callables directly inside it and the
/// owners of the definitions it reads outside any of them (`held`), each binder's index
/// keyed by its name node (`held_by`), and the binders each one names (`reads`). `const
/// SHAPE = { a: isNames, b: v => ... }` is no unit, so without this the arrow, `isNames`
/// and the function reading `SHAPE` share no binding.
struct Binders {
    held: Vec<Vec<usize>>,
    held_by: HashMap<NodeId, usize>,
    reads: Vec<Vec<usize>>,
}

impl Binders {
    fn new(lookup: &UnitLookup<'_>) -> Self {
        let view = lookup.view;
        let spans = NestedSpans::new(
            view.index[ConceptName::Binder]
                .nodes()
                .iter()
                .map(|&b| lookup.range(b))
                .filter(|r| lookup.containing_callable(r, None).is_none())
                .collect(),
        );
        let mut held = vec![Vec::new(); spans.spans().len()];
        for (ui, from_unit) in lookup.nesting() {
            if from_unit.is_none()
                && let Some(bi) = spans.innermost(&lookup.units.spans()[ui], None)
            {
                held[bi].push(ui);
            }
        }
        let held_by = Self::held_by(lookup, &spans);
        let mut reads = vec![Vec::new(); held.len()];
        for &(r, d) in view.index.bindings() {
            let r = lookup.range(r);
            if lookup.containing_callable(&r, None).is_some() {
                continue;
            }
            let Some(bi) = spans.innermost(&r, None) else {
                continue;
            };
            held[bi].extend(lookup.definition_owner(d));
            if let Some(&bj) = held_by.get(&d)
                && bj != bi
            {
                reads[bi].push(bj);
            }
        }
        Self {
            held,
            held_by,
            reads,
        }
    }

    /// Each binder's name, a definition some reference resolves to whose parent is the
    /// binder, mapped to that binder's index.
    fn held_by(lookup: &UnitLookup<'_>, spans: &NestedSpans) -> HashMap<NodeId, usize> {
        let view = lookup.view;
        let defs: BTreeSet<NodeId> = view.index.bindings().iter().map(|&(_, d)| d).collect();
        let mut first: HashMap<&Range<usize>, usize> = HashMap::new();
        for (bi, span) in spans.spans().iter().enumerate() {
            first.entry(span).or_insert(bi);
        }
        let mut out = HashMap::new();
        for &name in view.index[ConceptName::Name].nodes() {
            if !defs.contains(&name) {
                continue;
            }
            let Some(parent) = view.flat.parent(name) else {
                continue;
            };
            if let Some(&bi) = first.get(&lookup.range(parent)) {
                out.insert(name, bi);
            }
        }
        out
    }

    /// The groups a chain of binders adds, as `const ALL = [RULES]` with `RULES` holding
    /// arrows: a function reading `ALL` belongs with what every binder `ALL` reaches holds.
    /// `roots` pairs each binder a unit reads with one of its readers, the anchor that
    /// unit's own group already joins to the binder's direct contents. Each binder further
    /// along adds one group of the anchor and its contents; one an earlier walk reached adds
    /// a pair of the two anchors and ends the walk, keeping the edges linear in the chain.
    fn chained_groups(&self, roots: &[(usize, usize)]) -> Vec<Vec<usize>> {
        let reaching = self.holds_any();
        let mut anchor: Vec<Option<usize>> = vec![None; self.held.len()];
        let mut out = Vec::new();
        for &(root, a) in roots {
            if !reaching[root] {
                continue;
            }
            let mut stack = vec![root];
            while let Some(bi) = stack.pop() {
                if let Some(prev) = anchor[bi] {
                    if prev != a {
                        out.push(vec![a, prev]);
                    }
                    continue;
                }
                anchor[bi] = Some(a);
                if bi != root && !self.held[bi].is_empty() {
                    let mut group = vec![a];
                    group.extend_from_slice(&self.held[bi]);
                    out.push(group);
                }
                stack.extend(self.reads[bi].iter().copied().filter(|&bj| reaching[bj]));
            }
        }
        out
    }

    /// Whether each binder holds a callable or names a binder that reaches one. A walk stops
    /// at the others, so two readers that meet only at an empty table stay apart.
    fn holds_any(&self) -> Vec<bool> {
        let mut readers = vec![Vec::new(); self.held.len()];
        for (bi, named) in self.reads.iter().enumerate() {
            for &bj in named {
                readers[bj].push(bi);
            }
        }
        let mut reaching: Vec<bool> = self.held.iter().map(|h| !h.is_empty()).collect();
        let mut stack: Vec<usize> = (0..reaching.len()).filter(|&i| reaching[i]).collect();
        while let Some(bj) = stack.pop() {
            for &bi in &readers[bj] {
                if !reaching[bi] {
                    reaching[bi] = true;
                    stack.push(bi);
                }
            }
        }
        reaching
    }
}

/// The within-file links a file's bindings imply, each a sorted list of distinct unit
/// indices that share one definition: the callables referencing it plus its owner. A
/// definition referenced by more than `ubiquity` of the file's units links nothing. A
/// nested callable also pairs with the callable enclosing it, and what a top-level binder's
/// value holds joins the units that read its name. Groups come in definition order, then
/// the binder chains, then the nesting pairs.
pub fn binding_groups(view: &FileView<'_>, ubiquity: f64) -> Vec<Vec<usize>> {
    let lookup = UnitLookup::new(*view);
    let mut groups: BTreeMap<NodeId, Vec<usize>> = BTreeMap::new();
    for &(r, d) in view.index.bindings().iter().chain(view.index.imports()) {
        if let Some(ui) = lookup.containing_callable(&lookup.range(r), None) {
            groups.entry(d).or_default().push(ui);
        }
    }
    let binders = Binders::new(&lookup);
    let threshold = ubiquity * as_f64(view.units().len());
    let mut roots = Vec::new();
    let mut out = Vec::new();
    for (d, members) in groups {
        let distinct: BTreeSet<usize> = members.iter().copied().collect();
        if as_f64(distinct.len()) > threshold {
            continue;
        }
        let mut group = members.clone();
        group.extend(lookup.definition_owner(d));
        if let Some(&bi) = binders.held_by.get(&d) {
            group.extend_from_slice(&binders.held[bi]);
            roots.push((bi, members[0]));
        }
        out.push(group);
    }
    out.extend(binders.chained_groups(&roots));
    out.extend(
        lookup
            .nesting()
            .filter_map(|(ui, parent)| parent.map(|p| vec![ui, p])),
    );
    for group in &mut out {
        group.sort_unstable();
        group.dedup();
    }
    out
}

/// The within-file links a file's bindings imply, read as references: each key is a
/// `(referrer, definition)` pair of unit indices and the value how many times the referrer
/// named it. A definition belongs to the callable it names or else the unit holding it. A
/// reference outside any unit, a definition in none, and a unit naming its own definition
/// draw nothing. Every unit is a node, so a file-scope constant its functions read is the
/// node they point at, and no ubiquity cut applies: an edit rewiring a widely-read name is
/// still a rewiring.
pub fn binding_reference_edges(view: &FileView<'_>) -> BTreeMap<(usize, usize), usize> {
    let lookup = UnitLookup::new(*view);
    let mut out = BTreeMap::new();
    for &(r, d) in view.index.bindings() {
        let Some(src) = lookup.containing_unit(&lookup.range(r), None) else {
            continue;
        };
        match lookup.definition_unit(d) {
            Some(dst) if dst != src => *out.entry((src, dst)).or_insert(0) += 1,
            _ => {}
        }
    }
    out
}

/// Each unit's distinct `@callee` names, indexed as [`FileView::units`]: a call belongs to
/// its innermost unit, and a unit's own name never counts, which drops both recursion and
/// Julia's call-shaped signature. Empty sets for a language with no `@callee` capture.
pub fn callees_by_unit<'a>(view: &FileView<'a>) -> Vec<BTreeSet<&'a str>> {
    let units = view.units();
    let mut out = vec![BTreeSet::new(); units.len()];
    let callees = view.index[ConceptName::Callee].nodes();
    if callees.is_empty() {
        return out;
    }
    let spans = NestedSpans::new(units.iter().map(|u| view.unit_span(u)).collect());
    for &n in callees {
        let Some(ui) = spans.innermost(&view.flat.byte_range(n), None) else {
            continue;
        };
        let name = view.flat.text(n, view.source).trim();
        if !name.is_empty() {
            out[ui].insert(name);
        }
    }
    for (set, u) in out.iter_mut().zip(units) {
        set.remove(view.unit_name(u));
    }
    out
}

/// A count as a float, for comparing against a fractional threshold.
#[allow(
    clippy::cast_precision_loss,
    reason = "unit counts stay far below 2^52"
)]
fn as_f64(n: usize) -> f64 {
    n as f64
}
