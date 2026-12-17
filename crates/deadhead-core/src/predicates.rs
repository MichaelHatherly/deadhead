//! The query predicates tree-sitter hands back to its caller, evaluated against the flat
//! tree. tree-sitter checks the text predicates (`#eq?`, `#match?`, `#any-of?` and their
//! negations) itself and records `#is?`, `#is-not?` and `#set!` as properties; every other
//! predicate arrives as a general predicate, and one left unevaluated passes every match. A
//! [`PredicateRegistry`] maps each general predicate's name to the code that evaluates it,
//! so an outside crate can add its own by name. The `any-` text predicates are read back
//! from the compiled query and evaluated here too, since the crate keeps every match of them.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use regex::Regex;
use tree_sitter::{
    Language, Node, Query, QueryError, QueryMatch, QueryPredicate, QueryPredicateArg,
    QueryProperty, ffi,
};

use crate::flat_tree::{FlatTree, NodeId};
use crate::query_index::{QueryIndex, QueryIndexError};
use crate::units::FileView;

/// The predicates tree-sitter evaluates or records itself, which never reach a registry.
pub const NATIVE_PREDICATES: [&str; 9] = [
    "eq?",
    "not-eq?",
    "match?",
    "not-match?",
    "any-of?",
    "not-any-of?",
    "is?",
    "is-not?",
    "set!",
];

/// One argument of a predicate call: a capture by its index in the query, or a literal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PredicateArg {
    Capture(u32),
    String(Box<str>),
}

/// What a predicate reads when it tests one match: the flat tree, the source, the nodes
/// the match captured, in capture order, and in a pattern query the file's concept index.
pub struct PredicateCx<'a> {
    flat: &'a FlatTree,
    source: &'a str,
    captures: &'a [(u32, NodeId)],
    file: Option<FileRun<'a>>,
}

/// A number no other run over a file shares: the pattern queries' over one file, or the
/// rules' over one view. A script host keeps what it built for the file across the run.
// deadhead-ignore: low_cohesion -- the predicate registry and its built-ins, independent by design
pub(crate) fn next_run() -> u64 {
    static NEXT_RUN: AtomicU64 = AtomicU64::new(1);
    NEXT_RUN.fetch_add(1, Ordering::Relaxed)
}

/// The file a pattern query runs over: its concept index, and a number no other run of the
/// pattern queries over any file shares, so a predicate can keep what it built for the file
/// across the run's matches.
#[derive(Clone, Copy)]
pub struct FileRun<'a> {
    pub index: &'a QueryIndex,
    pub run: u64,
}

impl<'a> PredicateCx<'a> {
    pub fn new(flat: &'a FlatTree, source: &'a str, captures: &'a [(u32, NodeId)]) -> Self {
        Self {
            flat,
            source,
            captures,
            file: None,
        }
    }

    /// This context over a pattern query's run on one indexed file.
    #[must_use]
    pub fn with_file(mut self, file: Option<FileRun<'a>>) -> Self {
        self.file = file;
        self
    }

    pub fn flat(&self) -> &'a FlatTree {
        self.flat
    }

    /// The whole file with its run number, in a pattern query. The scopes and imports
    /// queries run while the index is still being built, so they have none.
    pub fn file(&self) -> Option<(FileView<'a>, u64)> {
        self.file
            .map(|f| (FileView::new(self.flat, f.index, self.source), f.run))
    }

    pub fn source(&self) -> &'a str {
        self.source
    }

    /// Every node the match bound to `capture`, in capture order.
    pub fn nodes(&self, capture: u32) -> impl Iterator<Item = NodeId> + '_ {
        self.captures
            .iter()
            .filter(move |(c, _)| *c == capture)
            .map(|&(_, n)| n)
    }

    /// The first node the match bound to `capture`, the one a single-node predicate reads.
    pub fn node(&self, capture: u32) -> Option<NodeId> {
        self.nodes(capture).next()
    }

    pub fn text(&self, n: NodeId) -> &'a str {
        self.flat.text(n, self.source)
    }
}

/// The test one compiled predicate call applies to each match. A predicate that cannot
/// answer, a script that raised say, fails with the reason, and the scan fails with it.
pub type MatchTest = Box<dyn Fn(&PredicateCx<'_>) -> Result<bool, PredicateError> + Send + Sync>;

/// Why a predicate could not test a match. The message names the predicate and whatever
/// ran it; the file is named by the caller.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PredicateError(pub String);

/// A predicate a script declares that its host declined to run: the script, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declined {
    pub script: PathBuf,
    pub reason: String,
}

/// A general predicate, registered by name. `compile` reads one call's arguments once,
/// when the query compiles, and refuses arguments it cannot use with the reason, so a
/// malformed call is an error at load rather than a rule that never fires.
pub trait Predicate: Send + Sync {
    fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String>;
}

/// The general predicates a query may call, by name. [`PredicateRegistry::builtin`] holds
/// the tree predicates deadhead implements; [`PredicateRegistry::register`] adds more.
#[derive(Clone, Default)]
pub struct PredicateRegistry {
    by_name: BTreeMap<String, Arc<dyn Predicate>>,
    declined: BTreeMap<String, Declined>,
}

impl fmt::Debug for PredicateRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set()
            .entries(self.by_name.keys().chain(self.declined.keys()))
            .finish()
    }
}

static BUILTIN: LazyLock<Arc<PredicateRegistry>> = LazyLock::new(|| {
    let mut r = PredicateRegistry::default();
    for negate in [false, true] {
        let not = if negate { "not-" } else { "" };
        r.register(format!("{not}has-ancestor?"), HasAncestor { negate });
        r.register(format!("{not}has-parent?"), HasParent { negate });
        r.register(
            format!("{not}has-previous-sibling?"),
            HasPreviousSibling { negate },
        );
        r.register(format!("{not}has-descendant?"), HasDescendant { negate });
        r.register(format!("{not}has-between?"), HasBetween { negate });
        r.register(format!("{not}ancestor-match?"), AncestorMatch { negate });
        r.register(format!("{not}structure-eq?"), StructureEq { negate });
        r.register(
            format!("{not}nearest-ancestor?"),
            NearestAncestor { negate },
        );
    }
    r.register("any-eq?".to_owned(), AnyEq { negate: false });
    r.register("any-not-eq?".to_owned(), AnyEq { negate: true });
    r.register("any-match?".to_owned(), AnyMatch { negate: false });
    r.register("any-not-match?".to_owned(), AnyMatch { negate: true });
    Arc::new(r)
});

impl PredicateRegistry {
    /// The tree predicates, the ancestor, parent, sibling, descendant and subtree-comparison
    /// families, and the `any-` text predicates.
    pub fn builtin() -> Arc<Self> {
        Arc::clone(&BUILTIN)
    }

    /// Adds `predicate` under `name`, replacing any predicate registered there before.
    pub fn register(&mut self, name: String, predicate: impl Predicate + 'static) {
        self.insert(name, Arc::new(predicate));
    }

    /// [`Self::register`] for a predicate already shared.
    // deadhead-ignore: duplicate -- mirror operations on the same two maps
    pub fn insert(&mut self, name: String, predicate: Arc<dyn Predicate>) {
        self.declined.remove(&name);
        self.by_name.insert(name, predicate);
    }

    /// Marks `name` as a predicate a script declares and its host would not run. A query
    /// calling it still compiles, but the rules its pattern reports are declined with it:
    /// a predicate that never ran cannot say which matches hold.
    // deadhead-ignore: duplicate -- mirror operations on the same two maps
    pub fn decline(&mut self, name: String, declined: Declined) {
        self.by_name.remove(&name);
        self.declined.insert(name, declined);
    }

    pub fn get(&self, name: &str) -> Option<&dyn Predicate> {
        self.by_name.get(name).map(|p| &**p)
    }

    /// The declined predicates by name, each with why it did not run.
    pub fn declined(&self) -> &BTreeMap<String, Declined> {
        &self.declined
    }

    /// Every predicate name a query may use, registered, declined and native, sorted.
    pub fn names(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self
            .by_name
            .keys()
            .chain(self.declined.keys())
            .map(String::as_str)
            .chain(NATIVE_PREDICATES)
            .collect();
        out.sort_unstable();
        out
    }

    /// Whether a query may call `name`.
    pub fn knows(&self, name: &str) -> bool {
        NATIVE_PREDICATES.contains(&name)
            || self.by_name.contains_key(name)
            || self.declined.contains_key(name)
    }
}

/// The capture a node-reading predicate tests, which must be its first argument, and the
/// literals after it.
fn capture_then_strings(args: &[PredicateArg]) -> Result<(u32, Vec<Box<str>>), String> {
    let [PredicateArg::Capture(capture), rest @ ..] = args else {
        return Err("the first argument must be a capture".to_owned());
    };
    let strings = rest
        .iter()
        .map(|a| match a {
            PredicateArg::String(s) => Ok(s.clone()),
            PredicateArg::Capture(_) => Err("only the first argument may be a capture".to_owned()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((*capture, strings))
}

/// [`capture_then_strings`] for a predicate naming at least `min` node kinds.
fn capture_and_kinds(args: &[PredicateArg], min: usize) -> Result<(u32, Vec<Box<str>>), String> {
    let (capture, kinds) = capture_then_strings(args)?;
    if kinds.len() < min {
        return Err(format!(
            "expected a capture and at least {min} node kind{}",
            if min == 1 { "" } else { "s" }
        ));
    }
    Ok((capture, kinds))
}

fn is_one_of(kinds: &[Box<str>], kind: &str) -> bool {
    kinds.iter().any(|k| **k == *kind)
}

/// `#has-ancestor? @capture kind...`: some strict ancestor of the captured node is one of
/// the named kinds, or with `negate` none is.
struct HasAncestor {
    negate: bool,
}

impl Predicate for HasAncestor {
    // deadhead-ignore: duplicate -- sibling predicates that differ in the relation they read
    fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String> {
        let (capture, kinds) = capture_and_kinds(args, 1)?;
        let negate = self.negate;
        Ok(Box::new(move |cx| {
            Ok(cx.node(capture).is_some_and(|node| {
                let flat = cx.flat();
                flat.ancestors(node)
                    .any(|a| is_one_of(&kinds, flat.kind_name(a)))
                    != negate
            }))
        }))
    }
}

/// `#has-parent? @capture kind...`: the captured node's parent is one of the named kinds,
/// or with `negate` it is not. A node with no parent passes only the negation.
struct HasParent {
    negate: bool,
}

impl Predicate for HasParent {
    // deadhead-ignore: duplicate -- sibling predicates that differ in the relation they read
    fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String> {
        let (capture, kinds) = capture_and_kinds(args, 1)?;
        let negate = self.negate;
        Ok(Box::new(move |cx| {
            Ok(cx.node(capture).is_some_and(|node| {
                let flat = cx.flat();
                flat.parent(node)
                    .is_some_and(|p| is_one_of(&kinds, flat.kind_name(p)))
                    != negate
            }))
        }))
    }
}

/// `#has-previous-sibling? @capture kind...`: the sibling just before the captured node,
/// named or anonymous, is one of the named kinds, or with `negate` it is not. A first child
/// passes only the negation.
struct HasPreviousSibling {
    negate: bool,
}

impl Predicate for HasPreviousSibling {
    fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String> {
        let (capture, kinds) = capture_and_kinds(args, 1)?;
        let negate = self.negate;
        Ok(Box::new(move |cx| {
            Ok(cx.node(capture).is_some_and(|node| {
                let flat = cx.flat();
                let previous = flat
                    .parent(node)
                    .and_then(|p| flat.children(p).take_while(|&c| c != node).last());
                previous.is_some_and(|s| is_one_of(&kinds, flat.kind_name(s))) != negate
            }))
        }))
    }
}

/// `#has-descendant? @capture kind...`: some node strictly below the captured one, named
/// or anonymous, is one of the named kinds, or with `negate` none is.
struct HasDescendant {
    negate: bool,
}

impl Predicate for HasDescendant {
    fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String> {
        let (capture, kinds) = capture_and_kinds(args, 1)?;
        let negate = self.negate;
        Ok(Box::new(move |cx| {
            Ok(cx.node(capture).is_some_and(|node| {
                let flat = cx.flat();
                let mut below = flat.descendants(node).skip(1);
                below.any(|d| is_one_of(&kinds, flat.kind_name(d))) != negate
            }))
        }))
    }
}

/// `#has-between? @first @second kind...`: some node lying after the first captured one
/// ends and before the second starts, below the nearest node holding both, is one of the
/// named kinds, or with `negate` none is.
struct HasBetween {
    negate: bool,
}

impl Predicate for HasBetween {
    fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String> {
        let expected = || "expected two captures and at least 1 node kind".to_owned();
        let [PredicateArg::Capture(first), ref rest @ ..] = *args else {
            return Err(expected());
        };
        let (second, kinds) = capture_and_kinds(rest, 1).map_err(|_| expected())?;
        let negate = self.negate;
        Ok(Box::new(move |cx| {
            let (Some(first), Some(second)) = (cx.node(first), cx.node(second)) else {
                return Ok(false);
            };
            let flat = cx.flat();
            let gap = flat.byte_range(first).end..flat.byte_range(second).start;
            let holder = flat
                .ancestors(first)
                .find(|&a| flat.byte_range(a).end >= gap.end);
            let found = holder.is_some_and(|h| {
                flat.descendants(h).any(|d| {
                    let span = flat.byte_range(d);
                    gap.start <= span.start
                        && span.end <= gap.end
                        && is_one_of(&kinds, flat.kind_name(d))
                })
            });
            Ok(found != negate)
        }))
    }
}

/// `#nearest-ancestor? @capture wanted other...`: walking up from the captured node, the
/// first ancestor of any listed kind is of the kind listed first. A node with none of them
/// above it fails, and with `negate` passes: the nearest is another kind, or there is none.
struct NearestAncestor {
    negate: bool,
}

impl Predicate for NearestAncestor {
    fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String> {
        let (capture, kinds) = capture_and_kinds(args, 2)?;
        let negate = self.negate;
        Ok(Box::new(move |cx| {
            let Some(node) = cx.node(capture) else {
                return Ok(false);
            };
            let flat = cx.flat();
            Ok(flat
                .ancestors(node)
                .map(|a| flat.kind_name(a))
                .find(|kind| is_one_of(&kinds, kind))
                .is_some_and(|kind| *kinds[0] == *kind)
                != negate)
        }))
    }
}

/// `#ancestor-match? @capture kind regex`: some strict ancestor of the named kind has
/// source text the regex finds a match in, or with `negate` none has.
struct AncestorMatch {
    negate: bool,
}

impl Predicate for AncestorMatch {
    fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String> {
        let (capture, strings) = capture_then_strings(args)?;
        let [kind, pattern] = &strings[..] else {
            return Err("expected a capture, a node kind and a regex".to_owned());
        };
        let regex = Regex::new(pattern).map_err(|e| format!("invalid regex: {e}"))?;
        let kind = kind.clone();
        let negate = self.negate;
        Ok(Box::new(move |cx| {
            Ok(cx.node(capture).is_some_and(|node| {
                let flat = cx.flat();
                let found = flat
                    .ancestors(node)
                    .any(|a| *flat.kind_name(a) == *kind && regex.is_match(cx.text(a)));
                found != negate
            }))
        }))
    }
}

/// `#structure-eq? @a @b`: the two captured subtrees are the same code. Kinds agree, the
/// children correspond one for one with anonymous ones included, and leaves carry the same
/// text, so spacing between tokens drops out while a renamed operand does not.
struct StructureEq {
    negate: bool,
}

impl Predicate for StructureEq {
    fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String> {
        let [PredicateArg::Capture(a), PredicateArg::Capture(b)] = *args else {
            return Err("expected two captures".to_owned());
        };
        let negate = self.negate;
        Ok(Box::new(move |cx| {
            Ok(match (cx.node(a), cx.node(b)) {
                (Some(a), Some(b)) => structurally_equal(cx, a, b) != negate,
                _ => false,
            })
        }))
    }
}

/// `#any-eq? @capture text`: some node the capture bound has exactly that text, or with
/// `negate` (`#any-not-eq?`) some node does not. Against a second capture the two captures'
/// nodes pair up in order, as tree-sitter pairs them for `#eq?`, and some pair must pass.
struct AnyEq {
    negate: bool,
}

impl Predicate for AnyEq {
    fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String> {
        let negate = self.negate;
        match *args {
            [PredicateArg::Capture(a), PredicateArg::Capture(b)] => Ok(Box::new(move |cx| {
                Ok(cx
                    .nodes(a)
                    .zip(cx.nodes(b))
                    .any(|(x, y)| (cx.text(x) == cx.text(y)) != negate))
            })),
            [
                PredicateArg::Capture(capture),
                PredicateArg::String(ref text),
            ] => {
                let text = text.clone();
                Ok(Box::new(move |cx| {
                    Ok(cx.nodes(capture).any(|n| (*cx.text(n) == *text) != negate))
                }))
            }
            _ => Err("expected a capture, then a string or a capture".to_owned()),
        }
    }
}

/// `#any-match? @capture regex`: the regex finds a match in the text of some node the
/// capture bound, or with `negate` (`#any-not-match?`) finds none in some node's text.
struct AnyMatch {
    negate: bool,
}

impl Predicate for AnyMatch {
    fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String> {
        let (capture, strings) = capture_then_strings(args)?;
        let [pattern] = &strings[..] else {
            return Err("expected a capture and a regex".to_owned());
        };
        let regex = Regex::new(pattern).map_err(|e| format!("invalid regex: {e}"))?;
        let negate = self.negate;
        Ok(Box::new(move |cx| {
            Ok(cx
                .nodes(capture)
                .any(|n| regex.is_match(cx.text(n)) != negate))
        }))
    }
}

/// Walks both subtrees in lockstep, iteratively, so a deep expression cannot overflow the
/// stack.
fn structurally_equal(cx: &PredicateCx<'_>, a: NodeId, b: NodeId) -> bool {
    let flat = cx.flat();
    let mut stack = vec![(a, b)];
    while let Some((a, b)) = stack.pop() {
        if flat.kind(a) != flat.kind(b) {
            return false;
        }
        let (mut left, mut right) = (flat.children(a), flat.children(b));
        let mut leaf = true;
        loop {
            match (left.next(), right.next()) {
                (Some(x), Some(y)) => {
                    leaf = false;
                    stack.push((x, y));
                }
                (None, None) => break,
                _ => return false,
            }
        }
        if leaf && cx.text(a) != cx.text(b) {
            return false;
        }
    }
    true
}

/// The node properties `#is?` reads. Any other name, `local` from a locals query say, is a
/// no-op that keeps the match.
#[derive(Clone, Copy, Debug)]
enum Property {
    Named,
    Missing,
    Extra,
    Other,
}

impl Property {
    fn of(p: &QueryProperty) -> Self {
        match &*p.key {
            "named" => Self::Named,
            "missing" => Self::Missing,
            "extra" => Self::Extra,
            _ => Self::Other,
        }
    }

    fn held(self, node: Node<'_>) -> Option<bool> {
        match self {
            Self::Named => Some(node.is_named()),
            Self::Missing => Some(node.is_missing()),
            Self::Extra => Some(node.is_extra()),
            Self::Other => None,
        }
    }
}

/// `#is?` (`positive`) or `#is-not?`: the node holds the property. `capture` `None` tests
/// the match's first capture. Read off the native node, since the flat tree keeps no
/// missing or extra flag.
#[derive(Debug)]
struct PropertyCall {
    capture: Option<u32>,
    property: Property,
    positive: bool,
}

impl PropertyCall {
    fn holds(&self, m: &QueryMatch<'_, '_>) -> bool {
        let node = match self.capture {
            Some(c) => m.nodes_for_capture_index(c).next(),
            None => m.captures().first().map(|c| c.node),
        };
        node.is_some_and(|n| self.property.held(n).is_none_or(|h| h == self.positive))
    }
}

/// One pattern's calls: the registered predicates' tests, the property checks, and the
/// first declined predicate it calls, which keeps every match of it out.
#[derive(Default)]
struct PatternCalls {
    general: Vec<MatchTest>,
    properties: Vec<PropertyCall>,
    declined: Option<String>,
}

impl fmt::Debug for PatternCalls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PatternCalls")
            .field("general", &self.general.len())
            .field("properties", &self.properties)
            .field("declined", &self.declined)
            .finish()
    }
}

/// Per pattern, the predicate calls a match of it must pass.
#[derive(Debug, Default)]
pub(crate) struct TreePredicates {
    per_pattern: Vec<PatternCalls>,
}

impl TreePredicates {
    /// Reads `query`'s general and property predicates, and the `any-` text calls
    /// [`compile_query`] read back, compiling each general and `any-` one through
    /// `registry` and refusing any it does not hold or cannot read.
    pub(crate) fn new(
        query: &Query,
        any_text: &[Vec<QueryPredicate>],
        registry: &PredicateRegistry,
    ) -> Result<Self, QueryIndexError> {
        let per_pattern = (0..query.pattern_count())
            .map(|i| {
                let mut calls = PatternCalls::default();
                for p in query.general_predicates(i).iter().chain(&any_text[i]) {
                    if registry.declined.contains_key(&*p.operator) {
                        calls.declined.get_or_insert_with(|| p.operator.to_string());
                    } else {
                        calls.general.push(compile(p, registry)?);
                    }
                }
                calls.properties = query
                    .property_predicates(i)
                    .iter()
                    .map(|(p, positive)| PropertyCall {
                        capture: p.capture_id.and_then(|c| u32::try_from(c).ok()),
                        property: Property::of(p),
                        positive: *positive,
                    })
                    .collect();
                Ok(calls)
            })
            .collect::<Result<_, QueryIndexError>>()?;
        Ok(Self { per_pattern })
    }

    /// Each pattern calling a declined predicate, by index, with the first one it calls.
    pub(crate) fn declined(&self) -> impl Iterator<Item = (usize, &str)> {
        self.per_pattern
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.declined.as_deref().map(|name| (i, name)))
    }

    /// Whether match `m` passes its pattern's calls. A pattern calling a declined predicate
    /// passes nothing.
    pub(crate) fn holds(
        &self,
        m: &QueryMatch<'_, '_>,
        flat: &FlatTree,
        source: &str,
        file: Option<FileRun<'_>>,
    ) -> Result<bool, PredicateError> {
        let calls = &self.per_pattern[m.pattern_index];
        if calls.declined.is_some() || !calls.properties.iter().all(|p| p.holds(m)) {
            return Ok(false);
        }
        if calls.general.is_empty() {
            return Ok(true);
        }
        let captures: Vec<(u32, NodeId)> = m
            .captures()
            .iter()
            .map(|c| (c.index, flat.id_of(c.node)))
            .collect();
        let cx = PredicateCx::new(flat, source, &captures).with_file(file);
        for test in &calls.general {
            if !test(&cx)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// [`Self::holds`] for a query compiled against [`PredicateRegistry::builtin`], whose
    /// predicates never fail.
    pub(crate) fn builtin_holds(
        &self,
        m: &QueryMatch<'_, '_>,
        flat: &FlatTree,
        source: &str,
    ) -> bool {
        self.holds(m, flat, source, None)
            .expect("the built-in predicates never fail")
    }
}

/// The text predicates the `tree-sitter` crate parses and then keeps on every match: past
/// its node loop it returns true whether or not some node passed. They reach the registry.
const ANY_TEXT_PREDICATES: [&str; 4] = ["any-eq?", "any-not-eq?", "any-match?", "any-not-match?"];

/// Compiles a query each capture of which `role` must name, with the predicates deadhead
/// evaluates. The scopes and imports queries are both read this way.
pub(crate) fn compile_roles<R>(
    language: &Language,
    source: &str,
    role: fn(&str) -> Option<R>,
) -> Result<(Query, Vec<R>, TreePredicates), QueryIndexError> {
    let (query, any_text) = compile_query(language, source)?;
    let roles = query
        .capture_names()
        .iter()
        .map(|&name| role(name).ok_or_else(|| QueryIndexError::UnknownCapture(name.to_owned())))
        .collect::<Result<_, _>>()?;
    let predicates = TreePredicates::new(&query, &any_text, &PredicateRegistry::builtin())?;
    Ok((query, roles, predicates))
}

/// Compiles `source` and reads back, per pattern, its `any-` text predicate calls. The crate
/// files those among its own text predicates, which it never exposes, so they are read off
/// the C query the same way the crate reads them.
pub(crate) fn compile_query(
    language: &Language,
    source: &str,
) -> Result<(Query, Vec<Vec<QueryPredicate>>), QueryError> {
    let query = Query::new(language, source)?;
    let patterns = query.pattern_count();
    let raw = query.into_raw();
    let any_text = (0..patterns)
        // SAFETY: `raw` is live: it was taken from a query above and is rebuilt below.
        .map(|i| unsafe { any_text_calls(raw, i) })
        .collect();
    // SAFETY: `raw` came from `into_raw` and nothing else owns it.
    let query = unsafe { Query::from_raw(raw, source) }
        .expect("a query that compiled once reads its predicates again");
    Ok((query, any_text))
}

/// Pattern `pattern`'s `any-` text predicate calls, read off the C query's predicate steps.
///
/// # Safety
///
/// `raw` must point to a live query with more than `pattern` patterns.
unsafe fn any_text_calls(raw: *const ffi::TSQuery, pattern: usize) -> Vec<QueryPredicate> {
    let string = |id: u32| -> Box<str> {
        let mut len = 0u32;
        // SAFETY: the caller guarantees `raw` is live, and `id` is a step's string id.
        let bytes = unsafe {
            let ptr = ffi::ts_query_string_value_for_id(raw, id, &raw mut len);
            std::slice::from_raw_parts(ptr.cast::<u8>(), len as usize)
        };
        String::from_utf8_lossy(bytes).into()
    };
    let mut len = 0u32;
    let pattern = u32::try_from(pattern).expect("a pattern index fits the C API's u32");
    // SAFETY: as above; the steps live as long as the query.
    let steps = unsafe {
        let ptr = ffi::ts_query_predicates_for_pattern(raw, pattern, &raw mut len);
        if len == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(ptr, len as usize)
        }
    };
    steps
        .split(|s| s.type_ == ffi::TSQueryPredicateStepTypeDone)
        .filter_map(|call| {
            let (head, args) = call.split_first()?;
            if head.type_ != ffi::TSQueryPredicateStepTypeString {
                return None;
            }
            let operator = string(head.value_id);
            if !ANY_TEXT_PREDICATES.contains(&&*operator) {
                return None;
            }
            let args = args
                .iter()
                .map(|a| {
                    if a.type_ == ffi::TSQueryPredicateStepTypeCapture {
                        QueryPredicateArg::Capture(a.value_id)
                    } else {
                        QueryPredicateArg::String(string(a.value_id))
                    }
                })
                .collect();
            Some(QueryPredicate { operator, args })
        })
        .collect()
}

fn compile(p: &QueryPredicate, registry: &PredicateRegistry) -> Result<MatchTest, QueryIndexError> {
    let name = &*p.operator;
    let predicate = registry
        .get(name)
        .ok_or_else(|| QueryIndexError::UnsupportedPredicate(name.to_owned()))?;
    let args: Vec<PredicateArg> = p
        .args
        .iter()
        .map(|a| match a {
            QueryPredicateArg::Capture(c) => PredicateArg::Capture(*c),
            QueryPredicateArg::String(s) => PredicateArg::String(s.clone()),
        })
        .collect();
    predicate
        .compile(&args)
        .map_err(|reason| QueryIndexError::MalformedPredicate {
            name: name.to_owned(),
            reason,
        })
}
