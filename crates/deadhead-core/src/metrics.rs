//! Scalar metrics over a unit. Each reads the concepts the language query tagged, never a
//! node type, and stops at a nested callable, which is scored as its own unit. A unit that
//! is a run of several top-level nodes merges its nodes' readings the way the metric
//! already merges across one subtree's children.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use crate::bindings::deliberately_unused;
use crate::flat_tree::NodeId;
use crate::graph_edges::callees_by_unit;
use crate::query_index::{ConceptName, Unit};
use crate::report::Band;
use crate::suppress::line_of;
use crate::units::FileView;

/// NPath grows multiplicatively and overflows fast; PMD's int version produced false
/// negatives when a huge method wrapped below the threshold. The count saturates here.
pub const NPATH_CAP: usize = 1_000_000_000;

/// Classifies `value` against its `(warn, high)` band: `High` at or above `high`, `Warn`
/// at or above `warn`, else `Ok`.
// deadhead-ignore: low_cohesion -- one function per metric; they share inputs, not each other
pub fn severity(value: usize, (warn, high): (usize, usize)) -> Band {
    if value >= high {
        Band::High
    } else if value >= warn {
        Band::Warn
    } else {
        Band::Ok
    }
}

/// Lines in a definition, from the line its parameter list opens on to its last line, so
/// decoration before the signature (an annotation, attribute or return type on a line of
/// its own) never counts, whether the grammar puts it inside the definition or outside. A
/// definition with no parameter list counts from the line its `@def_name` sits on, else
/// from its first line.
pub fn function_length(view: &FileView<'_>, unit: &Unit) -> usize {
    let line = |n: NodeId| view.flat.start_point(n).row + 1;
    let first = match signature_list(view, unit) {
        Some(list) => line(list),
        None => view
            .index
            .def_name_held_by(unit.node())
            .map_or(unit.firstline(), line),
    };
    unit.lastline() - first.max(unit.firstline()) + 1
}

/// McCabe cyclomatic complexity: one plus the branch points in the unit, the query's
/// decision points plus short-circuit operators (`&&`, `||`), which each add an
/// independent path. Over a run the base path is added once.
pub fn cyclomatic(view: &FileView<'_>, unit: &Unit) -> usize {
    1 + view
        .unit_own_nodes(unit)
        .filter(|&n| is_branch_point(view, n))
        .count()
}

/// Number of return statements in the unit. A language whose idiomatic return is a bare
/// expression counts only explicit returns.
pub fn return_count(view: &FileView<'_>, unit: &Unit) -> usize {
    let returns = &view.index[ConceptName::Return];
    view.unit_own_nodes(unit)
        .filter(|&n| returns.contains(n))
        .count()
}

/// Maximum depth of nested control constructs in the unit; a body with no control flow
/// has depth 0.
pub fn nesting_depth(view: &FileView<'_>, unit: &Unit) -> usize {
    deepest_nesting(view, unit).1
}

/// Where a unit's nesting peaks: the line of the innermost construct at its deepest point,
/// the first in source order among ties, and that depth, which is [`nesting_depth`]'s
/// reading. `None` for a unit with no control flow.
pub fn deepest_nesting_line(view: &FileView<'_>, unit: &Unit) -> Option<(usize, usize)> {
    let (node, depth) = deepest_nesting(view, unit);
    node.map(|n| (line_of(view.flat, n), depth))
}

/// The first nesting construct in pre-order at the unit's greatest depth, and that depth.
fn deepest_nesting(view: &FileView<'_>, unit: &Unit) -> (Option<NodeId>, usize) {
    let mut deepest = (None, 0);
    for &root in unit.nodes() {
        fold_down(view, root, 0, |n, depth| {
            let here = child_depth(view, n, depth);
            if here > deepest.1 {
                deepest = (Some(n), here);
            }
            here
        });
    }
    deepest
}

/// A structural reading of how hard a unit is to follow, after SonarSource's Cognitive
/// Complexity. A decision adds one plus the nesting it sits under; an else-if continuation
/// adds a flat one; a multi-way branch adds one plus its nesting for the whole construct
/// and nothing per arm. Each maximal run of one short-circuit operator adds one.
pub fn cognitive_complexity(view: &FileView<'_>, unit: &Unit) -> usize {
    let mut score = 0;
    cognitive_increments(view, unit, |_, cost| score += cost);
    score
}

/// The lines that add to a unit's [`cognitive_complexity`], each with what it adds, the
/// costliest first and ties in source order. The costs sum to the reading.
pub fn cognitive_complexity_lines(view: &FileView<'_>, unit: &Unit) -> Vec<(usize, usize)> {
    let mut by_line = BTreeMap::new();
    cognitive_increments(view, unit, |n, cost| {
        *by_line.entry(line_of(view.flat, n)).or_insert(0) += cost;
    });
    let mut lines: Vec<(usize, usize)> = by_line.into_iter().collect();
    lines.sort_by_key(|&(line, cost)| (Reverse(cost), line));
    lines
}

/// Hands `add` each node of the unit that adds to its cognitive complexity, with what it
/// adds: decisions and continuations, then the node opening each short-circuit run.
fn cognitive_increments(view: &FileView<'_>, unit: &Unit, mut add: impl FnMut(NodeId, usize)) {
    let ix = view.index;
    let (continuation, arm, decision, multiway) = (
        &ix[ConceptName::Continuation],
        &ix[ConceptName::Arm],
        &ix[ConceptName::Decision],
        &ix[ConceptName::Multiway],
    );
    for &root in unit.nodes() {
        fold_down(view, root, 0, |n, depth| {
            let cost = if continuation.contains(n) {
                1
            } else if arm.contains(n) {
                0
            } else if decision.contains(n) || multiway.contains(n) {
                1 + depth
            } else {
                0
            };
            if cost > 0 {
                add(n, cost);
            }
            child_depth(view, n, depth)
        });
        boolean_runs(view, root, |n| add(n, 1));
    }
}

/// The most short-circuit operators joined into one boolean expression in the unit:
/// `a && b && c` scores 2, and two separate two-operator conditions score 2, not 4.
pub fn boolean_complexity(view: &FileView<'_>, unit: &Unit) -> usize {
    if view.index[ConceptName::ShortCircuit].is_empty() {
        return 0;
    }
    over_run(unit, usize::max, |root| {
        // An expression's top owns every operator node below it, so the outermost of each
        // expression holds the largest count.
        let ops: Vec<NodeId> = view
            .own_nodes(root)
            .filter(|&n| op_child_text(view, n).is_some())
            .collect();
        ops.iter()
            .enumerate()
            .map(|(i, &n)| {
                let end = view.flat.subtree_end(n);
                ops[i..].partition_point(|m| m.get() < end)
            })
            .max()
            .unwrap_or(0)
    })
}

/// Number of positional parameters in a callable's signature: the named children of the
/// first `@parameter` node in pre-order, or the callable's own `@bare_parameter`s where it
/// holds them with no list around them, up to the first `@keyword_boundary` (Julia's `;`,
/// Python's `*args`, `**kwargs` or bare `*`), comments, `@parameter_marker`s and a method's
/// `@receiver` skipped. A child counts each
/// `@parameter_name` it declares, and one when it declares none, so Go's `a, b int` is two
/// while an unnamed or destructured parameter still takes its place. A `@parameter` that is
/// itself a `@parameter_name`, JavaScript's bare `x => x`, is one. Keyword arguments are
/// named at the call site, a different concern than a long positional list. Top-level code
/// has no signature, and reading one there would count a call's arguments.
pub fn parameter_count(view: &FileView<'_>, unit: &Unit) -> usize {
    let Some(container) = signature_list(view, unit) else {
        return bare_parameter_count(view, unit);
    };
    if view.index[ConceptName::ParameterName].contains(container) {
        return 1;
    }
    let skipped = [
        ConceptName::Comment,
        ConceptName::ParameterMarker,
        ConceptName::Receiver,
    ]
    .map(|c| &view.index[c]);
    view.flat
        .children(container)
        .take_while(|&c| !opens_keyword_region(view, c))
        .filter(|&c| view.flat.is_named(c) && !skipped.iter().any(|s| s.contains(c)))
        .map(|c| declared_names(view, c).max(1))
        .sum()
}

/// Number of `@bare_parameter`s a callable unit holds directly ahead of its body, each
/// counting the `@parameter_name`s it declares and one when it declares none. Zero for a
/// unit that is no callable.
fn bare_parameter_count(view: &FileView<'_>, unit: &Unit) -> usize {
    let node = unit.node();
    if !view.index.is_function(node) {
        return 0;
    }
    let bare = &view.index[ConceptName::BareParameter];
    let end = view
        .function_body(node)
        .map_or(view.flat.subtree_end(node), NodeId::get);
    view.flat
        .children(node)
        .filter(|&c| c.get() < end && bare.contains(c))
        .map(|c| declared_names(view, c).max(1))
        .sum()
}

/// A callable unit's own `@parameter` container, the first inside it ahead of its body, or
/// `None` for a unit that is no callable or declares no list. A list at or after the body
/// start belongs to a callable nested in the body, as in a Ruby `def f` written without
/// parentheses.
pub(crate) fn signature_list(view: &FileView<'_>, unit: &Unit) -> Option<NodeId> {
    let node = unit.node();
    if !view.index.is_function(node) {
        return None;
    }
    let params = view.index[ConceptName::Parameter].nodes();
    let first = params.partition_point(|&p| p < node);
    let end = view
        .function_body(node)
        .map_or(view.flat.subtree_end(node), NodeId::get);
    params.get(first).copied().filter(|p| p.get() < end)
}

/// The bundled flag that leaves a parameter list holding a parse error unjudged.
pub(crate) const UNUSED_PARAMETER: &str = "unused_parameter";

/// Whether `unit` has a body and a parameter list holding a parse error, which
/// `unused_parameter` leaves unjudged: a macro standing in for a qualifier, C's
/// `int *RESTRICT p`, parses as the parameter's name and pushes the real one into an
/// `ERROR` node. A macro after the name, `int x ATTR`, leaves that node inside the parameter.
/// An `ERROR` node inside a nested parameter list or callable belongs to that one. A list
/// declaring a name in a callable with a [`Unit::cut`] is unjudged too: preprocessor
/// branches split its source, so its body may run on past the cut.
pub(crate) fn unjudged_parameter_list(view: &FileView<'_>, unit: &Unit) -> bool {
    let names = view.index[ConceptName::ParameterName].nodes();
    view.function_body(unit.node()).is_some()
        && signature_list(view, unit).is_some_and(|list| {
            (unit.cut().is_some() && !within(view, list, names).is_empty())
                || view
                    .flat
                    .descendants(list)
                    .any(|c| view.flat.kind_name(c) == "ERROR" && !nested_in(view, c, list))
        })
}

/// Whether a parameter list or callable lies between `n` and the `list` holding it. A list
/// of `list`'s kind counts untagged too, as a C++ lambda's does.
fn nested_in(view: &FileView<'_>, n: NodeId, list: NodeId) -> bool {
    let params = &view.index[ConceptName::Parameter];
    let kind = view.flat.kind(list);
    view.flat
        .ancestors(n)
        .take_while(|&a| a != list)
        .any(|a| params.contains(a) || view.flat.kind(a) == kind || view.index.is_function(a))
}

/// The `@parameter_name` captures in a parameter-list child's subtree, leaving out those
/// of a parameter list nested inside it, such as a function-typed parameter's own.
fn declared_names(view: &FileView<'_>, child: NodeId) -> usize {
    let nested = within(view, child, view.index[ConceptName::Parameter].nodes());
    within(view, child, view.index[ConceptName::ParameterName].nodes())
        .iter()
        .filter(|&&n| {
            !nested
                .iter()
                .any(|&p| p < n && n.get() < view.flat.subtree_end(p))
        })
        .count()
}

/// The slice of pre-order-sorted `nodes` lying in `root`'s subtree.
fn within<'a>(view: &FileView<'_>, root: NodeId, nodes: &'a [NodeId]) -> &'a [NodeId] {
    let end = view.flat.subtree_end(root);
    let lo = nodes.partition_point(|&n| n < root);
    &nodes[lo..nodes.partition_point(|n| n.get() < end)]
}

/// Number of distinct callables the unit invokes, from the `@callee` capture; see
/// [`callees_by_unit`]. Zero for a language with no `@callee` capture.
pub fn fan_out(view: &FileView<'_>, unit: &Unit) -> usize {
    let span = view.unit_span(unit);
    view.units()
        .iter()
        .position(|u| view.unit_span(u) == span)
        .map_or(0, |i| callees_by_unit(view)[i].len())
}

/// Number of distinct local names bound within a callable, from the scopes query's local
/// definitions: plain locals, loop bindings and locals in nested soft scopes. Rebindings
/// are one variable, a nested callable's bindings belong to it, and underscore-prefixed
/// names are discards. Zero for a language whose scopes query captures no locals.
pub fn local_count(view: &FileView<'_>, unit: &Unit) -> usize {
    let defs = view.index.scope_captures().definitions();
    if defs.is_empty() {
        return 0;
    }
    let callables = view.callables();
    let span = view.unit_span(unit);
    let mut names = BTreeSet::new();
    for d in defs.iter().filter(|d| d.kind().is_local()) {
        let owner = callables.innermost(&view.flat.byte_range(d.node()));
        if owner.is_none_or(|i| *callables.span(i) != span) {
            continue;
        }
        let name = view.trimmed(d.node());
        if !deliberately_unused(name) {
            names.insert(name);
        }
    }
    names.len()
}

/// Whether `node`'s subtree, nested callables aside, holds any control flow: a branch
/// point or a nesting construct. Equivalent to cyclomatic above one or nesting above zero.
pub fn has_control(view: &FileView<'_>, node: NodeId) -> bool {
    let nesting = &view.index[ConceptName::Nesting];
    view.own_nodes(node)
        .any(|n| is_branch_point(view, n) || nesting.contains(n))
}

/// NPath complexity: the number of acyclic execution paths through the unit, after
/// Nejmeh's measure as PMD computes it. Sequences multiply, branches add, and each
/// short-circuit operator in a condition adds one path. Dispatches on the construct family
/// the query tagged, so the arithmetic is the same across languages. Saturates at
/// [`NPATH_CAP`]; a run is a sequence, so its nodes multiply.
pub fn npath(view: &FileView<'_>, unit: &Unit) -> usize {
    over_run(unit, sat_mul, |root| PathTables::build(view, root).np(root))
}

/// The nesting depth of `n`'s children when `n` sits at `depth`. An `else if` written as an
/// `if` inside the `else` is a `@nesting` construct tagged `@continuation` too, and keeps its
/// chain's level.
fn child_depth(view: &FileView<'_>, n: NodeId, depth: usize) -> usize {
    let ix = view.index;
    if ix[ConceptName::Nesting].contains(n) && !ix[ConceptName::Continuation].contains(n) {
        depth + 1
    } else {
        depth
    }
}

fn is_branch_point(view: &FileView<'_>, n: NodeId) -> bool {
    view.index[ConceptName::Decision].contains(n)
        || view.index[ConceptName::ShortCircuit].contains(n)
}

/// A unit's reading: `measure` over each node of its run, merged with `combine`. A callable
/// is a run of one, so this is the node's reading unchanged.
fn over_run(
    unit: &Unit,
    combine: impl Fn(usize, usize) -> usize,
    mut measure: impl FnMut(NodeId) -> usize,
) -> usize {
    let (&first, rest) = unit.nodes().split_first().expect("a unit has a node");
    rest.iter()
        .fold(measure(first), |acc, &n| combine(acc, measure(n)))
}

/// Walks `root`'s own nodes in pre-order, handing `step` each node and the context its
/// parent passed down (`init` for the root); `step` returns the context for its children.
/// Contexts live in a slot per node, so a deep tree costs memory rather than stack.
fn fold_down<C: Copy>(
    view: &FileView<'_>,
    root: NodeId,
    init: C,
    mut step: impl FnMut(NodeId, C) -> C,
) {
    let base = root.index();
    let mut ctx = vec![init; view.flat.subtree_end(root) as usize - base];
    for n in view.own_nodes(root) {
        let inherited = if n == root {
            init
        } else {
            let parent = view
                .flat
                .parent(n)
                .expect("a non-root own node has a parent");
            ctx[parent.index() - base]
        };
        ctx[n.index() - base] = step(n, inherited);
    }
}

/// The text of the first short-circuit operator among `node`'s direct children: the
/// operator joining one link of a boolean expression whose top is `node`.
fn op_child_text<'a>(view: &FileView<'a>, node: NodeId) -> Option<&'a str> {
    let short_circuit = &view.index[ConceptName::ShortCircuit];
    view.flat
        .children(node)
        .find(|&c| short_circuit.contains(c))
        .map(|c| view.flat.text(c, view.source).trim())
}

/// Hands `start` the node opening each maximal same-operator run of short-circuit
/// operators under `root`: `a && b && c` is one run, `a && b || c` two. A node starts a run
/// when its operator differs from the nearest enclosing operator node's.
fn boolean_runs(view: &FileView<'_>, root: NodeId, mut start: impl FnMut(NodeId)) {
    if view.index[ConceptName::ShortCircuit].is_empty() {
        return;
    }
    fold_down(view, root, "", |n, parent_op| {
        match op_child_text(view, n) {
            Some(op) => {
                if op != parent_op {
                    start(n);
                }
                op
            }
            None => parent_op,
        }
    });
}

/// Whether a parameter-list child opens the keyword-argument region: it is a boundary
/// marker, or an annotated splat wrapping one as its first named child.
fn opens_keyword_region(view: &FileView<'_>, c: NodeId) -> bool {
    let boundary = &view.index[ConceptName::KeywordBoundary];
    boundary.contains(c)
        || view
            .flat
            .named_children(c)
            .next()
            .is_some_and(|f| boundary.contains(f))
}

fn sat_mul(a: usize, b: usize) -> usize {
    a.saturating_mul(b).min(NPATH_CAP)
}

fn sat_add(a: usize, b: usize) -> usize {
    a.saturating_add(b).min(NPATH_CAP)
}

/// Per own node of one root, the readings NPath composes, filled children first. Pre-order
/// ids put a node's descendants after it, so a reverse walk sees every child before its
/// parent, and no reading recurses.
struct PathTables<'v, 'a> {
    view: &'v FileView<'a>,
    base: usize,
    /// NPath of the node.
    np: Vec<usize>,
    /// Sum of the NPath of each case reached through the node, stopping at a case or a switch.
    cases: Vec<usize>,
    /// Short-circuit operators in the node's subtree, a condition's `B`.
    short_circuits: Vec<usize>,
    /// Whether the subtree holds a `@body` or `@branch`, the mark of a branch rather than a
    /// condition.
    holds_branch: Vec<bool>,
}

impl<'v, 'a> PathTables<'v, 'a> {
    fn build(view: &'v FileView<'a>, root: NodeId) -> Self {
        let base = root.index();
        let len = view.flat.subtree_end(root) as usize - base;
        let mut t = Self {
            view,
            base,
            np: vec![1; len],
            cases: vec![0; len],
            short_circuits: vec![0; len],
            holds_branch: vec![false; len],
        };
        let own: Vec<NodeId> = view.own_nodes(root).collect();
        for &n in own.iter().rev() {
            t.fill(n);
        }
        t
    }

    fn slot(&self, n: NodeId) -> usize {
        n.index() - self.base
    }

    fn np(&self, n: NodeId) -> usize {
        self.np[self.slot(n)]
    }

    fn kids(&self, n: NodeId) -> impl Iterator<Item = NodeId> + use<'_, 'v, 'a> {
        let index = self.view.index;
        self.view
            .flat
            .children(n)
            .filter(move |&c| !index.is_function(c))
    }

    fn fill(&mut self, n: NodeId) {
        let ix = self.view.index;
        let (switch, case) = (&ix[ConceptName::Switch], &ix[ConceptName::Case]);
        let mut short_circuits = usize::from(ix[ConceptName::ShortCircuit].contains(n));
        let mut holds_branch =
            ix[ConceptName::Body].contains(n) || ix[ConceptName::Branch].contains(n);
        let mut cases = 0;
        for c in self.kids(n) {
            let s = self.slot(c);
            short_circuits += self.short_circuits[s];
            holds_branch |= self.holds_branch[s];
            if !switch.contains(c) {
                cases = sat_add(
                    cases,
                    if case.contains(c) {
                        self.np[s]
                    } else {
                        self.cases[s]
                    },
                );
            }
        }
        let s = self.slot(n);
        self.short_circuits[s] = short_circuits;
        self.holds_branch[s] = holds_branch;
        self.cases[s] = cases;
        self.np[s] = self.dispatch(n);
    }

    fn dispatch(&self, n: NodeId) -> usize {
        let ix = self.view.index;
        if ix[ConceptName::Loop].contains(n) {
            // NP(body) + B(condition) + 1 for the path that skips the loop.
            let (branch, b) = self.fold_branches(n, sat_mul, 1);
            sat_add(sat_add(branch, b), 1)
        } else if ix[ConceptName::Switch].contains(n) {
            // The sum of the case NPaths; a discriminant rarely carries `&&`, so no `B`.
            self.cases[self.slot(n)]
        } else if ix[ConceptName::Ternary].contains(n) {
            self.ternary(n)
        } else if ix[ConceptName::Try].contains(n) {
            // Every body-bearing arm adds its paths; the clauses carry no boolean guard.
            self.fold_branches(n, sat_add, 0).0
        } else if ix[ConceptName::Conditional].contains(n) {
            self.conditional(n)
        } else {
            self.kids(n).fold(1, |p, c| sat_mul(p, self.np(c)))
        }
    }

    /// A control node's children as (branch paths, condition `B`): a child holding a
    /// `@body` or `@branch` is a branch folded with `combine` from `init`, any other is
    /// condition.
    fn fold_branches(
        &self,
        n: NodeId,
        combine: fn(usize, usize) -> usize,
        init: usize,
    ) -> (usize, usize) {
        self.kids(n).fold((init, 0), |(branch, b), c| {
            let s = self.slot(c);
            if self.holds_branch[s] {
                (combine(branch, self.np[s]), b)
            } else {
                (branch, sat_add(b, self.short_circuits[s]))
            }
        })
    }

    /// `c ? a : b`: NP(a) + NP(b) + B(c). Summing every named child but a `@payload` counts
    /// the condition's own single path, so one comes off. Order-agnostic, since Python's
    /// `a if c else b` puts the condition in the middle.
    fn ternary(&self, n: NodeId) -> usize {
        let index = self.view.index;
        let payload = &index[ConceptName::Payload];
        let (total, b) = self
            .view
            .flat
            .named_children(n)
            .filter(|&c| !index.is_function(c) && !payload.contains(c))
            .fold((0, 0), |(total, b), c| {
                let s = self.slot(c);
                (
                    sat_add(total, self.np[s]),
                    sat_add(b, self.short_circuits[s]),
                )
            });
        sat_add(total.saturating_sub(1), b)
    }

    /// `if`: NP(then) + NP(each alternative) + B(conditions), plus one for the
    /// fall-through when no unconditional else closes the chain. An else-if carries its own
    /// fall-through. Handles the flat chain (`elseif` clauses as siblings) and the nested
    /// one (the alternative is itself an `if`, or an else clause wrapping one).
    fn conditional(&self, n: NodeId) -> usize {
        let ix = self.view.index;
        let (continuation, conditional) = (
            &ix[ConceptName::Continuation],
            &ix[ConceptName::Conditional],
        );
        let (mut np, mut b) = (0, 0);
        let (mut seen_then, mut closed) = (false, false);
        for c in self.kids(n) {
            let s = self.slot(c);
            if !self.holds_branch[s] {
                b = sat_add(b, self.short_circuits[s]);
                continue;
            }
            if !seen_then && continuation.contains(c) {
                // A grammar writes no node for an empty `then` arm, yet it is a path.
                np = sat_add(np, 1);
                seen_then = true;
            }
            if seen_then && conditional.contains(c) {
                // Before the continuation test: an `else if` written as a nested `if` is both.
                // An `if` as the first arm is a bare consequence, never an `else if`.
                np = sat_add(np, self.np[s]);
                closed = true;
            } else if continuation.contains(c) {
                let (branch, cb) = self.fold_branches(c, sat_mul, 1);
                np = sat_add(np, sat_add(branch, cb));
            } else if !seen_then {
                np = sat_add(np, self.np[s]);
                seen_then = true;
            } else {
                // Only a direct child counts as `else if`: a Julia `else` whose body merely
                // contains an `if` is an unconditional else.
                let inner = self.kids(c).find(|&k| conditional.contains(k));
                np = sat_add(np, self.np(inner.unwrap_or(c)));
                closed = true;
            }
        }
        np = sat_add(np, b);
        if closed { np } else { sat_add(np, 1) }
    }
}
