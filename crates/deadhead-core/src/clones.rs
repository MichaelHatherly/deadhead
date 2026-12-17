//! Duplicate detection over tree-sitter structure. Two functions duplicated across the
//! corpus, or two identical blocks inside different functions, are one question asked at
//! different scales: does this shape appear more than once. It stays inside the syntactic
//! bargain, node types and tree shape with no symbol resolved, and always within one
//! language.
//!
//! Every named node's structural hash is taken once, when a file is digested, so the corpus
//! passes read hashes and never walk a tree to build them.

mod near;
mod pair_cache;
mod prefix_filter;
mod rank;
#[cfg(test)]
pub(crate) mod test_corpus;

use std::collections::{BTreeSet, HashMap};
use std::ops::RangeInclusive;

use rayon::prelude::*;
use tree_sitter::Language;

use crate::corpus_cx::{CorpusCx, CorpusPass};
use crate::digest::FileDigest;
use crate::flat_tree::{FlatTree, NodeId};
use crate::metrics::has_control;
use crate::query_index::{ConceptName, QueryIndex, Unit};
use crate::report::{Band, Finding, FindingKind, Location};
use crate::rules::relational;
use crate::suppress::{accept_every, is_suppressed};
use crate::units::FileView;

pub use near::{
    BandedScan, BandedSide, CloneUnit, DEFAULT_RADIUS_FACTOR, DEFAULT_THRESHOLD, Histogram,
    LCS_CAP, NearClones, NearSettings, clone_similarity, clone_units, cluster_near_duplicates,
    histogram_of, lcs_length, multiset_overlap, pair_similarity, sorted_prefix,
};
pub(crate) use near::{
    capped_length, cluster_near_duplicates_in, ratio, type_overlap, unit_digest,
};
pub use pair_cache::PairCache;
pub(crate) use pair_cache::PairStores;
pub use rank::{ModulePlacement, clone_distance, rank_clones};

/// The default minimum size, in named nodes, for a subtree to count as a possible clone.
/// Below it a fragment is too small to be a meaningful duplicate: a one-line getter or a
/// lone call is a handful of nodes, a real function or block clears it.
pub const DEFAULT_MIN_SIZE: usize = 10;

/// Every named node's structural hash and named-node count, indexed by [`NodeId`]. A hash
/// folds a node's type with its named children's hashes in order, so identifier names and
/// literal values drop out (Type-2 clones) while shape is kept. A callable nested in a node
/// is its own unit and is left out of that node's hash and count.
///
/// A unit's pre-order sequence of these hashes, read through [`unit_subtrees`], is the
/// order-aware form a near-miss comparison reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubtreeHashes {
    hash: Box<[u64]>,
    size: Box<[u32]>,
}

impl SubtreeHashes {
    /// Hashes every named node of `tree` bottom-up. `kinds` holds a hash per grammar symbol
    /// id, from [`kind_hashes`].
    pub(crate) fn compute(tree: &FlatTree, index: &QueryIndex, kinds: &[u64]) -> Self {
        let n = tree.node_count();
        let mut hash = vec![0; n].into_boxed_slice();
        let mut size = vec![0; n].into_boxed_slice();
        // Pre-order ids put every child after its parent, so a reverse sweep sees each
        // node's children finished before the node itself.
        for i in (0..n).rev() {
            let node = NodeId::new(u32::try_from(i).expect("node ids fit in u32"));
            if !tree.is_named(node) {
                continue;
            }
            // The error symbol sits past the grammar's symbol table.
            let mut h = kinds
                .get(usize::from(tree.kind(node)))
                .copied()
                .unwrap_or_else(|| name_hash(tree.kind_name(node)));
            let mut s = 1u32;
            let cut = index.cut_below(tree, node);
            for c in tree.named_children(node) {
                if outside_clone(index, c) || cut.is_some_and(|cut| c >= cut) {
                    continue;
                }
                h = fold(h, hash[c.index()]);
                s += size[c.index()];
            }
            hash[i] = h;
            size[i] = s;
        }
        Self { hash, size }
    }

    /// The structural hash of the named node `n`.
    pub fn hash(&self, n: NodeId) -> u64 {
        self.hash[n.index()]
    }

    /// The named nodes in `n`'s subtree, nested callables left out.
    pub fn size(&self, n: NodeId) -> usize {
        self.size[n.index()] as usize
    }
}

/// Whether a clone leaves `node` and its subtree out of its hash, size and sequence: a
/// nested callable, its own unit; a string's literal text, so the literal's value drops
/// out; or a comment, which is no code. A node's children past the [`Unit::cut`] below it
/// are left out too.
fn outside_clone(index: &QueryIndex, node: NodeId) -> bool {
    index.is_function(node)
        || index[ConceptName::LiteralText].contains(node)
        || index[ConceptName::Comment].contains(node)
}

/// A hash per grammar symbol id, of the symbol's name. Two ids a grammar gives one name
/// (an alias) hash alike, so a shape reads the same whichever production made it.
pub(crate) fn kind_hashes(language: &Language) -> Box<[u64]> {
    (0..language.node_kind_count())
        .map(|id| {
            let id = u16::try_from(id).expect("grammar symbol ids are u16");
            language.node_kind_for_id(id).map_or(0, name_hash)
        })
        .collect()
}

/// FNV-1a over the name's bytes, then mixed: stable across runs and platforms, which a
/// digest cache keyed on content needs.
fn name_hash(name: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    mix(h)
}

/// The splitmix64 finaliser.
fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Folds `child` into `acc`, order-sensitive: folding `a` then `b` differs from `b` then `a`.
fn fold(acc: u64, child: u64) -> u64 {
    mix(acc.rotate_left(17) ^ child.wrapping_mul(0x9e37_79b9_7f4a_7c15))
}

/// A unit's named subtrees in pre-order: every named node reached through named children
/// from the unit's nodes, stopping at nested callables, each its own unit. For a callable,
/// the first entry is the callable itself.
pub fn unit_subtrees(view: &FileView<'_>, unit: &Unit) -> Vec<NodeId> {
    subtree_nodes(view, unit.nodes())
}

/// The named subtrees under `roots` in pre-order, stopping at nested callables, the walk
/// [`unit_subtrees`] takes from a unit's nodes and a block anchor takes from its own node.
pub fn subtree_nodes(view: &FileView<'_>, roots: &[NodeId]) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for &root in roots {
        stack.push(root);
        while let Some(n) = stack.pop() {
            out.push(n);
            let first = stack.len();
            let cut = view.index.cut_below(view.flat, n);
            stack.extend(
                view.flat
                    .named_children(n)
                    .filter(|&c| !outside_clone(view.index, c) && cut.is_none_or(|cut| c < cut)),
            );
            stack[first..].reverse();
        }
    }
    out
}

/// The size floor for a whole function to anchor a clone, or `None` if it never anchors. A
/// function with no control flow is boilerplate that coincides across unrelated code, a
/// dispatch stub or a forwarding overload rather than a meaningful unit, so its body clears
/// the block floor instead of the function floor: the floor adds the signature's named
/// nodes, which grow with the parameter and return types rather than with the logic. A
/// control-free body of one statement is a lone statement and never anchors, nor does a
/// body that is one lookup table.
pub fn unit_floor(view: &FileView<'_>, node: NodeId, min_size: usize) -> Option<usize> {
    if view
        .function_body(node)
        .is_some_and(|b| is_lookup_table(view, b))
    {
        None
    } else if has_control(view, node) {
        Some(min_size)
    } else if view
        .function_body(node)
        .is_some_and(|b| holds_one_statement(view, b))
    {
        None
    } else {
        Some(2 * min_size + signature_size(view, node))
    }
}

/// Whether `body` is one lookup table: a lone multiway branch that maps each case to a
/// value. Two such tables with as many rows share their shape and none of their logic.
fn is_lookup_table(view: &FileView<'_>, body: NodeId) -> bool {
    holds_one_statement(view, body) && maps_cases_to_values(view, body)
}

/// Whether `block` holds a lookup table or its rows, as Python's `match` holds its cases.
fn in_lookup_table(view: &FileView<'_>, block: NodeId) -> bool {
    is_lookup_table(view, block)
        || view.flat.parent(block).is_some_and(|p| {
            view.index[ConceptName::Multiway].contains(p) && maps_cases_to_values(view, p)
        })
}

/// Whether `node` holds one multiway branch and no call, operator, assignment or control
/// besides the branch and its arms.
fn maps_cases_to_values(view: &FileView<'_>, node: NodeId) -> bool {
    let ix = view.index;
    let logic = [
        ConceptName::Decision,
        ConceptName::Nesting,
        ConceptName::ShortCircuit,
        ConceptName::Call,
        ConceptName::BinaryExpr,
        ConceptName::Assignment,
    ];
    let mut branches = 0;
    view.own_nodes(node).all(|n| {
        if ix[ConceptName::Multiway].contains(n) {
            branches += 1;
            true
        } else {
            ix[ConceptName::Arm].contains(n) || !logic.iter().any(|&c| ix[c].contains(n))
        }
    }) && branches == 1
}

/// Whether `body` is one statement: an expression, a short function's body, or a body
/// whose sole statement, comments aside, is that statement. Go's block holding its
/// statement list is read through to the list.
fn holds_one_statement(view: &FileView<'_>, body: NodeId) -> bool {
    if !view.index[ConceptName::Body].contains(body) {
        return true;
    }
    let comment = &view.index[ConceptName::Comment];
    let mut statements = view
        .flat
        .named_children(body)
        .filter(|&c| !comment.contains(c));
    match (statements.next(), statements.next()) {
        (Some(only), None) if view.index[ConceptName::Body].contains(only) => {
            holds_one_statement(view, only)
        }
        (_, None) => true,
        _ => false,
    }
}

/// The named nodes of a function outside its body, nested callables left out. Zero for a
/// function with no body to set apart.
fn signature_size(view: &FileView<'_>, node: NodeId) -> usize {
    view.function_body(node).map_or(0, |body| {
        let inside = body.get()..view.flat.subtree_end(body);
        subtree_nodes(view, &[node])
            .into_iter()
            .filter(|n| !inside.contains(&n.get()))
            .count()
    })
}

/// The size floor for a subtree to anchor a clone, or `None` if it is neither a function
/// nor a block. A block must clear twice the function floor: a short block of boilerplate
/// coincides across unrelated code, while a whole function with control flow is already a
/// meaningful unit. Expressions and lone statements never anchor, so a recurring call
/// shape is not a finding. Neither does a function or block that is one statement without
/// control flow, or a block that is one lookup table. A body that is all its enclosing body
/// holds, such as Go's statement list in its block, is the same block and does not anchor
/// twice.
pub fn anchor_floor(view: &FileView<'_>, node: NodeId, min_size: usize) -> Option<usize> {
    if view.index.is_function(node) {
        unit_floor(view, node, min_size)
    } else if view.index[ConceptName::Body].contains(node)
        && !fills_enclosing_body(view, node)
        && carries_logic(view, node)
    {
        Some(2 * min_size)
    } else {
        None
    }
}

/// Whether `block` holds control flow or more than one statement, and no lookup table.
fn carries_logic(view: &FileView<'_>, block: NodeId) -> bool {
    !in_lookup_table(view, block) && (has_control(view, block) || !holds_one_statement(view, block))
}

/// Whether `node`'s parent is a body holding nothing else but comments.
fn fills_enclosing_body(view: &FileView<'_>, node: NodeId) -> bool {
    let (body, comment) = (
        &view.index[ConceptName::Body],
        &view.index[ConceptName::Comment],
    );
    view.flat.parent(node).is_some_and(|p| {
        body.contains(p)
            && view
                .flat
                .named_children(p)
                .all(|c| c == node || comment.contains(c))
    })
}

/// What an exact clone buckets on: its language and structural hash.
type ShapeKey<'a> = (&'a str, u64);

/// One indexed anchor: a function- or block-shaped subtree large enough to count, with the
/// structural hash it buckets on and the site it reports.
struct Anchor<'a> {
    language: &'a str,
    hash: u64,
    file: usize,
    node: NodeId,
    location: Location,
    suppressed: bool,
}

/// The `:duplicate` pass, always on.
pub struct ExactClones;

impl CorpusPass for ExactClones {
    /// The exact clusters, less any cluster that yields to a clone the scan still reports:
    /// a larger exact clone around it, or a near pair holding one copy in each member.
    /// A yield is decided against the diff scope, so a clone the scope drops covers
    /// nothing and the region inside it reports in its place.
    fn run(&self, cx: &CorpusCx<'_>) -> Vec<Finding> {
        exact_yields(cx).0
    }
}

/// The exact clusters that yield to a clone the scan reports, the complement of what
/// [`ExactClones`] reports. A gate's base revision keeps them, so a block its cover hid
/// there is not new once an edit breaks the cover and it reports.
pub(crate) fn covered_clones(cx: &CorpusCx<'_>) -> Vec<Finding> {
    exact_yields(cx).1
}

/// The exact clusters split into those reporting and those yielding, as [`ExactClones`]
/// decides it.
fn exact_yields(cx: &CorpusCx<'_>) -> (Vec<Finding>, Vec<Finding>) {
    let near_found = cx.near_clones();
    let near = NearSpans::new(near_found, cx.files);
    cx.exact_clusters().split(
        &|f| near.covering(f).any(|c| cx.in_scope(&near_found[c])),
        &|f| cx.in_scope(f),
    )
}

/// Every exact clone cluster, each with the larger cluster around it, if any. A cluster
/// with no cover is maximal; a covered one reports only when the clone covering it does
/// not.
pub(crate) struct ExactClusters {
    findings: Vec<Finding>,
    cover: Vec<Option<usize>>,
}

impl ExactClusters {
    /// Each `(finding, shape, cover's shape)`, larger clusters first, then by sites, each
    /// cover resolved to its cluster's position.
    fn sorted(mut clusters: Vec<(Finding, ShapeKey<'_>, Option<ShapeKey<'_>>)>) -> Self {
        clusters.sort_by(|(a, ..), (b, ..)| {
            b.locations
                .len()
                .cmp(&a.locations.len())
                .then_with(|| a.locations.cmp(&b.locations))
        });
        let at: HashMap<ShapeKey<'_>, usize> = clusters
            .iter()
            .enumerate()
            .map(|(i, &(_, k, _))| (k, i))
            .collect();
        let cover = clusters.iter().map(|(.., c)| c.map(|k| at[&k])).collect();
        let findings = clusters.into_iter().map(|(f, ..)| f).collect();
        Self { findings, cover }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.findings.is_empty()
    }

    /// The clusters no larger exact clone covers.
    pub(crate) fn maximal(&self) -> impl Iterator<Item = &Finding> {
        let covers = self.cover.iter();
        self.findings
            .iter()
            .zip(covers)
            .filter_map(|(f, c)| c.is_none().then_some(f))
    }

    /// These clusters ranked by [`rank_clones`], each keeping its cover.
    pub(crate) fn ranked(self, placement: &ModulePlacement) -> Self {
        let Self {
            mut findings,
            cover,
        } = self;
        for f in &mut findings {
            f.distance = Some(clone_distance(f, placement));
        }
        let mut order: Vec<usize> = (0..findings.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(findings[i].distance));
        let mut at = vec![0; order.len()];
        for (new, &old) in order.iter().enumerate() {
            at[old] = new;
        }
        let cover = order.iter().map(|&i| cover[i].map(|c| at[c])).collect();
        let mut slots: Vec<Option<Finding>> = findings.into_iter().map(Some).collect();
        let findings = order
            .iter()
            .map(|&i| slots[i].take().expect("a permutation takes each slot once"))
            .collect();
        Self { findings, cover }
    }

    /// The clusters that report, then those that yield: a cluster reports when it yields
    /// neither to a near pair (`near`) nor to a cover that itself reports, a cover reporting
    /// when `kept` holds or it yields in turn.
    pub(crate) fn split(
        &self,
        near: &dyn Fn(&Finding) -> bool,
        kept: &dyn Fn(&Finding) -> bool,
    ) -> (Vec<Finding>, Vec<Finding>) {
        let mut memo = vec![None; self.findings.len()];
        let (reported, yielded): (Vec<usize>, Vec<usize>) =
            (0..self.findings.len()).partition(|&i| !self.yields(i, &mut memo, near, kept));
        let take = |idx: Vec<usize>| idx.into_iter().map(|i| self.findings[i].clone()).collect();
        (take(reported), take(yielded))
    }

    fn yields(
        &self,
        i: usize,
        memo: &mut [Option<bool>],
        near: &dyn Fn(&Finding) -> bool,
        kept: &dyn Fn(&Finding) -> bool,
    ) -> bool {
        if let Some(y) = memo[i] {
            return y;
        }
        let y = near(&self.findings[i])
            || self.cover[i]
                .is_some_and(|c| kept(&self.findings[c]) || self.yields(c, memo, near, kept));
        memo[i] = Some(y);
        y
    }
}

/// One member of a near-duplicate cluster as the line span of its unit.
struct MemberSpan {
    cluster: usize,
    member: usize,
    lines: RangeInclusive<usize>,
}

/// Every near-duplicate cluster's members as line spans, by file: what decides whether an
/// exact cluster sits wholly inside one near cluster.
struct NearSpans<'a> {
    by_file: HashMap<&'a str, Vec<MemberSpan>>,
    sizes: Vec<usize>,
}

impl<'a> NearSpans<'a> {
    fn new(near: &'a [Finding], files: &[FileDigest]) -> Self {
        let index: HashMap<String, &FileDigest> = files
            .iter()
            .map(|f| (f.path().to_string_lossy().into_owned(), f))
            .collect();
        let mut by_file: HashMap<&str, Vec<MemberSpan>> = HashMap::new();
        for (cluster, f) in near.iter().enumerate() {
            for (member, l) in f.locations.iter().enumerate() {
                let Some(file) = index.get(&l.file) else {
                    continue;
                };
                let view = file.view();
                let unit = view
                    .units()
                    .iter()
                    .find(|u| u.firstline() == l.line && view.unit_name(u) == l.unit);
                if let Some(u) = unit {
                    by_file
                        .entry(l.file.as_str())
                        .or_default()
                        .push(MemberSpan {
                            cluster,
                            member,
                            lines: u.firstline()..=u.lastline(),
                        });
                }
            }
        }
        let sizes = near.iter().map(|f| f.locations.len()).collect();
        Self { by_file, sizes }
    }

    /// The `(cluster, member)` of each near member whose unit holds `l`.
    fn holding(&self, l: &Location) -> impl Iterator<Item = (usize, usize)> + '_ {
        let line = l.line;
        self.by_file
            .get(l.file.as_str())
            .into_iter()
            .flatten()
            .filter(move |s| s.lines.contains(&line))
            .map(|s| (s.cluster, s.member))
    }

    /// Each near cluster `exact` names one copy inside each member of, and nothing else:
    /// the pair already reports that redundancy. A block repeated within one member says
    /// something the pair does not, so it is never covered.
    fn covering<'s>(&'s self, exact: &'s Finding) -> impl Iterator<Item = usize> + 's {
        let n = exact.locations.len();
        let first = exact.locations.first();
        first
            .into_iter()
            .flat_map(|l| self.holding(l))
            .map(|(cluster, _)| cluster)
            .filter(move |&cluster| {
                self.sizes[cluster] == n && {
                    let members: BTreeSet<usize> = exact
                        .locations
                        .iter()
                        .filter_map(|l| self.holding(l).find(|&(c, _)| c == cluster))
                        .map(|(_, m)| m)
                        .collect();
                    members.len() == n
                }
            })
    }
}

/// Exact clones across `files`, keyed by language so shapes never collide across grammars.
/// Every function- or block-shaped subtree large enough to matter is indexed by its
/// structural hash, and each bucket of two or more is one `:duplicate` at the `High` band,
/// its value the member count. A function with control flow clears `min_size` named nodes;
/// a control-free function and a block clear twice that.
///
/// Only the maximal clone is kept, so a duplicated function is reported once, not again for
/// every block inside it. A finding is suppressed only when every member carries a
/// `deadhead-ignore: duplicate` directive. Larger clusters come first, then by first site.
pub fn cluster_duplicates(files: &[FileDigest], min_size: usize) -> Vec<Finding> {
    exact_clusters(files, min_size).maximal().cloned().collect()
}

/// Every cluster [`cluster_duplicates`] finds, the covered ones too, each with its cover.
pub(crate) fn exact_clusters(files: &[FileDigest], min_size: usize) -> ExactClusters {
    let anchors: Vec<Anchor<'_>> = files
        .par_iter()
        .enumerate()
        .map(|(i, f)| file_anchors(i, f, min_size))
        .collect::<Vec<_>>()
        .into_iter()
        .flatten()
        .collect();
    let mut buckets: HashMap<ShapeKey<'_>, Vec<usize>> = HashMap::new();
    let mut anchor_at: HashMap<(usize, NodeId), usize> = HashMap::new();
    for (i, a) in anchors.iter().enumerate() {
        buckets.entry((a.language, a.hash)).or_default().push(i);
        anchor_at.insert((a.file, a.node), i);
    }
    let key = |i: usize| (anchors[i].language, anchors[i].hash);
    let enclosing = |i: usize| {
        let a = &anchors[i];
        let tree = files[a.file].tree();
        std::iter::successors(tree.parent(a.node), |&p| tree.parent(p))
            .find_map(|p| anchor_at.get(&(a.file, p)).copied())
    };
    // A cluster is covered when every member sits directly inside a copy of one larger
    // clone with at least as many copies. Equal multiplicity alone does not say so: a
    // callable's hash leaves its nested callables out, so two copies of it can hold
    // different nested callables.
    let cover_of = |members: &[usize]| {
        let mut outer = members.iter().map(|&i| enclosing(i).map(key));
        let Some(Some(first)) = outer.next() else {
            return None;
        };
        (outer.all(|k| k == Some(first)) && buckets[&first].len() >= members.len()).then_some(first)
    };
    let clusters: Vec<(Finding, ShapeKey<'_>, Option<ShapeKey<'_>>)> = buckets
        .iter()
        .filter(|(_, members)| members.len() > 1)
        .map(|(&k, members)| (clone_finding(&anchors, members), k, cover_of(members)))
        .collect();
    ExactClusters::sorted(clusters)
}

fn clone_finding(anchors: &[Anchor<'_>], members: &[usize]) -> Finding {
    let mut locations: Vec<Location> = members
        .iter()
        .map(|&i| anchors[i].location.clone())
        .collect();
    let accepted: Vec<bool> = members.iter().map(|&i| anchors[i].suppressed).collect();
    let suppressed = accept_every(&mut locations, &accepted);
    Finding {
        metric: relational::DUPLICATE.to_owned(),
        kind: FindingKind::Flag,
        value: Some(i64::try_from(locations.len()).expect("a clone count fits in i64")),
        absolute: Band::High,
        percentile: None,
        suppressed,
        locations,
        distance: None,
    }
}

/// The anchors of one file, unit by unit in source order and each unit's in pre-order.
fn file_anchors(file: usize, f: &FileDigest, min_size: usize) -> Vec<Anchor<'_>> {
    let view = f.view();
    let path = f.path().to_string_lossy();
    let directives = &f.suppressions().directives;
    let mut out = Vec::new();
    for unit in view.units() {
        let name = view.unit_name(unit);
        for node in unit_subtrees(&view, unit) {
            let size = f.subtrees().size(node);
            if anchor_floor(&view, node, min_size).is_none_or(|floor| size < floor) {
                continue;
            }
            let line = view.flat.start_point(node).row + 1;
            out.push(Anchor {
                language: f.language(),
                hash: f.subtrees().hash(node),
                file,
                node,
                location: Location::new(path.as_ref(), line, name),
                suppressed: is_suppressed(directives, line, relational::DUPLICATE),
            });
        }
    }
    out
}
