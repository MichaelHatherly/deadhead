//! Unit access. A unit is the granularity metrics are reported at: a run of sibling nodes,
//! which for a callable is the run of one node the language query tagged `@function`. This
//! layer reads units against their file: the span a run covers, whether it is a
//! definition, the name it is labelled by, and the nodes a unit-scoped reading walks, which
//! stop at a nested callable.

use std::ops::Range;

use crate::flat_tree::{FlatTree, NodeId};
use crate::graph_edges::NestedSpans;
use crate::query_index::{ConceptName, QueryIndex, Unit, last_before};

/// One file's flat tree, concept index and source text, borrowed together: every reading
/// of a unit needs all three.
#[derive(Clone, Copy, Debug)]
pub struct FileView<'a> {
    pub flat: &'a FlatTree,
    pub index: &'a QueryIndex,
    pub source: &'a str,
}

impl<'a> FileView<'a> {
    pub fn new(flat: &'a FlatTree, index: &'a QueryIndex, source: &'a str) -> Self {
        Self {
            flat,
            index,
            source,
        }
    }

    /// Every unit the language query found, in source order.
    pub fn units(&self) -> &'a [Unit] {
        self.index.units()
    }

    /// The byte range a unit covers, the start of its first node to the end of its last, or
    /// for a callable to the end of its own code.
    pub fn unit_span(&self, unit: &Unit) -> Range<usize> {
        let nodes = unit.nodes();
        let last = unit.cut().map_or(nodes[nodes.len() - 1], last_before);
        self.flat.byte_range(nodes[0]).start..self.flat.byte_range(last).end
    }

    /// Whether a unit is a definition rather than top-level code: a run of one node the
    /// query tagged `@function`. A run of several has no signature and no boundary an
    /// author drew.
    pub fn is_callable(&self, unit: &Unit) -> bool {
        unit.nodes().len() == 1 && self.index.is_function(unit.node())
    }

    /// A function's body: its `@body` child, or the right-hand side of a short form
    /// `f(x) = expr`. A short form's right-hand side is its last named child, or the `@body`
    /// ending the function down that child's own last named children, as Elixir's
    /// `def f(x), do: x` holds its body inside its arguments. `None` for a bodyless
    /// declaration, such as an abstract method.
    pub fn function_body(&self, node: NodeId) -> Option<NodeId> {
        let body = &self.index[ConceptName::Body];
        if let Some(block) = self.flat.children(node).find(|&c| body.contains(c)) {
            return Some(block);
        }
        if !self.index[ConceptName::ShortFunction].contains(node) {
            return None;
        }
        let last = self.flat.named_children(node).last()?;
        let end = self.flat.byte_range(node).end;
        let mut at = Some(last);
        while let Some(n) = at.filter(|&n| !self.index.is_function(n)) {
            if body.contains(n) && self.flat.byte_range(n).end == end {
                return Some(n);
            }
            at = self.flat.named_children(n).last();
        }
        Some(last)
    }

    /// The `@def_name` held by `node`'s binder, outside its subtree: an anonymous callable
    /// bound to a name (`const f = () => ...`) carries its name on its binder. The binder is
    /// `node`'s parent, past any that holds `node` alone, as Lua's list of assigned values
    /// does in `local f = function`. A binding sits inside one statement, so the walk stops
    /// at a body or a callable: a returned closure takes no name from its function.
    pub fn binder_name(&self, node: NodeId) -> Option<NodeId> {
        let mut binder = self.flat.parent(node)?;
        while self.flat.named_children(binder).nth(1).is_none()
            && !self.index[ConceptName::Body].contains(binder)
            && !self.index.is_function(binder)
        {
            binder = self.flat.parent(binder)?;
        }
        self.index.def_name_held_by(binder)
    }

    /// The name a unit is labelled by; see [`Self::node_name`].
    pub fn unit_name(&self, unit: &Unit) -> &'a str {
        self.node_name(unit.node())
    }

    /// The name `node` is labelled by, or `""`. A `@def_name` wins, the final component of
    /// a qualified `Module.method`; then a binder's name for an anonymous callable bound to
    /// one; then the first `@name` in pre-order. A function's body is never read: every
    /// identifier there is a use, so a callback would take the name of a variable it reads.
    /// A `@def_name` names the callable holding it: a callable takes its own, never one
    /// from a callable nested in it, and top-level code takes the first definition's in it.
    pub fn node_name(&self, node: NodeId) -> &'a str {
        let names = &self.index[ConceptName::Name];
        let defs = &self.index[ConceptName::DefName];
        let mut name = "";
        for (n, own) in self.label_nodes(node) {
            if own && defs.contains(n) {
                let def = self.trimmed(n);
                if !def.is_empty() {
                    return def;
                }
            }
            if name.is_empty() && names.contains(n) {
                name = self.trimmed(n);
            }
        }
        match self.binder_name(node).map(|b| self.trimmed(b)) {
            Some(binder) if !binder.is_empty() => binder,
            _ => name,
        }
    }

    /// The nodes [`Self::node_name`] reads, `node`'s subtree in pre-order less a callable's
    /// body, each paired with whether a `@def_name` there names `node`: outside every nested
    /// callable for a callable, inside one for top-level code.
    fn label_nodes(&self, node: NodeId) -> impl Iterator<Item = (NodeId, bool)> + use<'a, '_> {
        let callable = self.index.is_function(node);
        let skip = callable
            .then(|| self.function_body(node))
            .flatten()
            .map(|b| self.flat.byte_range(b));
        let end = self.flat.subtree_end(node);
        let mut at = node.get();
        let mut nested_end = at;
        std::iter::from_fn(move || {
            while at < end {
                let n = NodeId::new(at);
                if n != node && at >= nested_end && self.index.is_function(n) {
                    nested_end = self.flat.subtree_end(n);
                }
                let range = self.flat.byte_range(n);
                if skip
                    .as_ref()
                    .is_some_and(|s| s.start <= range.start && range.end <= s.end)
                {
                    at = self.flat.subtree_end(n);
                    continue;
                }
                let own = callable == (at >= nested_end);
                at += 1;
                return Some((n, own));
            }
            None
        })
    }

    /// `node`'s subtree in pre-order without the subtrees of callables nested in it, the
    /// nodes a unit-scoped reading counts, up to the end of a callable's own code. `node`
    /// itself is always yielded.
    pub fn own_nodes(&self, node: NodeId) -> OwnNodes<'a> {
        OwnNodes {
            flat: self.flat,
            index: self.index,
            root: node,
            at: node.get(),
            end: self
                .index
                .cut_below(self.flat, node)
                .map_or_else(|| self.flat.subtree_end(node), NodeId::get),
        }
    }

    /// [`Self::own_nodes`] over every node of a unit's run.
    pub fn unit_own_nodes(&self, unit: &'a Unit) -> impl Iterator<Item = NodeId> + 'a {
        let view = *self;
        unit.nodes().iter().flat_map(move |&n| view.own_nodes(n))
    }

    /// The callable units, for asking which definition holds a position. Top-level code
    /// is left out: a binding there is visible across files, not local to a unit.
    pub fn callables(&self) -> Callables<'a> {
        let units: Vec<&'a Unit> = self
            .units()
            .iter()
            .filter(|u| self.is_callable(u))
            .collect();
        let spans = NestedSpans::new(units.iter().map(|u| self.unit_span(u)).collect());
        Callables { units, spans }
    }

    /// The text of `n` with surrounding whitespace dropped, as a name is read.
    pub(crate) fn trimmed(&self, n: NodeId) -> &'a str {
        self.flat.text(n, self.source).trim()
    }
}

/// A file's callable units with their spans, which [`FileView::callables`] returns.
#[derive(Clone, Debug)]
pub struct Callables<'a> {
    units: Vec<&'a Unit>,
    spans: NestedSpans,
}

impl<'a> Callables<'a> {
    /// The index of the innermost callable whose span contains `range`.
    pub fn innermost(&self, range: &Range<usize>) -> Option<usize> {
        self.spans.innermost(range, None)
    }

    pub fn unit(&self, i: usize) -> &'a Unit {
        self.units[i]
    }

    pub fn span(&self, i: usize) -> &Range<usize> {
        &self.spans.spans()[i]
    }
}

/// The iterator [`FileView::own_nodes`] returns. Pre-order ids make a subtree a contiguous
/// range, so skipping a nested callable is one jump past its subtree.
#[derive(Clone, Debug)]
pub struct OwnNodes<'a> {
    flat: &'a FlatTree,
    index: &'a QueryIndex,
    root: NodeId,
    at: u32,
    end: u32,
}

impl Iterator for OwnNodes<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        while self.at < self.end {
            let n = NodeId::new(self.at);
            if n != self.root && self.index.is_function(n) {
                self.at = self.flat.subtree_end(n);
                continue;
            }
            self.at += 1;
            return Some(n);
        }
        None
    }
}
