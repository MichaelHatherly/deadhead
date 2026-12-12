//! A parsed tree copied into flat columns indexed by pre-order position, so every walk
//! after the parse reads arrays instead of calling into tree-sitter. Building it costs about
//! one native walk and pays for itself by the second.

use std::ops::Range;

use fixedbitset::FixedBitSet;
use serde::{Deserialize, Serialize};
use tree_sitter::{Language, Node, Point, Tree, TreeCursor};

/// A node's pre-order position in its [`FlatTree`]: the root is 0 and a node's descendants
/// follow it contiguously.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
#[repr(transparent)]
pub struct NodeId(u32);

impl NodeId {
    pub const fn new(index: u32) -> Self {
        Self(index)
    }

    pub const fn get(self) -> u32 {
        self.0
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// A file as parsed: the native `tree`, its flattening `flat`, and the `source` both read.
#[derive(Clone, Copy)]
pub struct ParsedFile<'a> {
    pub tree: &'a Tree,
    pub flat: &'a FlatTree,
    pub source: &'a str,
}

const NONE: u32 = u32::MAX;

fn link(raw: u32) -> Option<NodeId> {
    (raw != NONE).then_some(NodeId(raw))
}

/// Tree-sitter keeps byte offsets, rows and columns as `u32`, so the widening it does on the
/// way out of its API narrows back without loss.
// deadhead-ignore: near_duplicate -- one-line checked cast, each with its own invariant message
fn narrow(value: usize) -> u32 {
    u32::try_from(value).expect("tree-sitter positions fit in u32")
}

/// Moves `cursor` from a node with no children to the next sibling of it or of its nearest
/// ancestor that has one, popping each node it leaves from `ancestors`. False once the walk
/// has climbed past the root.
fn next_sibling_above(cursor: &mut TreeCursor<'_>, ancestors: &mut Vec<u32>) -> bool {
    loop {
        ancestors.pop();
        if cursor.goto_next_sibling() {
            return true;
        }
        if !cursor.goto_parent() {
            return false;
        }
    }
}

/// The byte offset each line of `source` starts at, or `None` when one is past `u32`.
fn line_starts(source: &[u8]) -> Option<Vec<u32>> {
    let starts = std::iter::once(0)
        .chain(
            source
                .iter()
                .enumerate()
                .filter(|&(_, &b)| b == b'\n')
                .map(|(i, _)| u32::try_from(i + 1).ok())
                .collect::<Option<Vec<_>>>()?,
        )
        .collect();
    Some(starts)
}

/// A read-only, column-oriented copy of a tree-sitter [`Tree`]. Node kinds are the grammar's
/// symbol ids, resolved to names through the tree's [`Language`].
#[derive(Clone, Debug)]
pub struct FlatTree {
    language: Language,
    kind: Box<[u16]>,
    parent: Box<[u32]>,
    first_child: Box<[u32]>,
    next_sibling: Box<[u32]>,
    named: FixedBitSet,
    start_byte: Box<[u32]>,
    end_byte: Box<[u32]>,
    start_row: Box<[u32]>,
    start_col: Box<[u32]>,
    end_row: Box<[u32]>,
    end_col: Box<[u32]>,
}

impl FlatTree {
    /// Flattens `tree` in pre-order. A tree cursor drives the walk: `Node::child` is faster
    /// on ordinary code but superlinear in a node's width, which a generated table or a long
    /// literal list makes large. The parent stack lives on the heap, so a tree thousands of
    /// levels deep does not overflow the thread's stack.
    pub fn from_tree(tree: &Tree) -> Self {
        let root = tree.root_node();
        let mut builder = Builder::with_capacity(root.descendant_count());
        let mut ancestors = vec![builder.push(root, NONE)];
        let mut cursor = tree.walk();
        loop {
            if !cursor.goto_first_child() && !next_sibling_above(&mut cursor, &mut ancestors) {
                return builder.finish((*tree.language()).clone());
            }
            let parent = *ancestors
                .last()
                .expect("a cursor below the root has a parent");
            ancestors.push(builder.push(cursor.node(), parent));
        }
    }

    pub fn language(&self) -> &Language {
        &self.language
    }

    pub const fn root(&self) -> NodeId {
        NodeId(0)
    }

    /// Every node, anonymous ones included. Never zero: a tree always has its root.
    pub fn node_count(&self) -> usize {
        self.kind.len()
    }

    /// The grammar symbol id, as [`Node::kind_id`] gives it.
    pub fn kind(&self, n: NodeId) -> u16 {
        self.kind[n.index()]
    }

    pub fn kind_name(&self, n: NodeId) -> &str {
        self.language
            .node_kind_for_id(self.kind(n))
            .expect("a kind id read from a tree names a kind of its language")
    }

    pub fn is_named(&self, n: NodeId) -> bool {
        self.named.contains(n.index())
    }

    /// `n`'s ancestors, innermost first.
    pub fn ancestors(&self, n: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.parent(n), |&p| self.parent(p))
    }

    pub fn parent(&self, n: NodeId) -> Option<NodeId> {
        link(self.parent[n.index()])
    }

    pub fn first_child(&self, n: NodeId) -> Option<NodeId> {
        link(self.first_child[n.index()])
    }

    pub fn next_sibling(&self, n: NodeId) -> Option<NodeId> {
        link(self.next_sibling[n.index()])
    }

    pub fn children(&self, n: NodeId) -> Children<'_> {
        Children {
            tree: self,
            next: self.first_child(n),
        }
    }

    pub fn named_children(&self, n: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.children(n).filter(|&c| self.is_named(c))
    }

    /// `n` and everything below it, in pre-order.
    pub fn descendants(&self, n: NodeId) -> impl Iterator<Item = NodeId> + use<> {
        (n.0..self.subtree_end(n)).map(NodeId)
    }

    /// One past the last pre-order position in `n`'s subtree: the next sibling of `n` or of
    /// its nearest ancestor that has one.
    pub(crate) fn subtree_end(&self, n: NodeId) -> u32 {
        let mut at = n;
        loop {
            if let Some(sibling) = self.next_sibling(at) {
                return sibling.0;
            }
            match self.parent(at) {
                Some(up) => at = up,
                None => return narrow(self.node_count()),
            }
        }
    }

    /// The id of `node`, which must belong to the tree this was flattened from. Pre-order
    /// keeps start bytes non-decreasing, so a binary search finds the run of nodes starting
    /// where `node` does, and its end byte and kind pick it out of that run. Depth settles
    /// the rare tie of a node and a same-kind descendant spanning the same bytes. This
    /// costs nothing at flatten time, where a native-id map would tax every node to serve
    /// the few a query captures.
    pub fn id_of(&self, node: Node<'_>) -> NodeId {
        let start = narrow(node.start_byte());
        let end = narrow(node.end_byte());
        let kind = node.kind_id();
        let from = self.start_byte.partition_point(|&s| s < start);
        let mut matches = (from..self.node_count())
            .take_while(|&i| self.start_byte[i] == start)
            .filter(|&i| self.end_byte[i] == end && self.kind[i] == kind)
            .map(|i| NodeId(narrow(i)));
        let first = matches
            .next()
            .expect("a node of the flattened tree has a flat id");
        let Some(second) = matches.next() else {
            return first;
        };
        let depth = std::iter::successors(node.parent(), Node::parent).count();
        [first, second]
            .into_iter()
            .chain(matches)
            .find(|&n| self.depth(n) == depth)
            .expect("a node of the flattened tree has a flat id at its depth")
    }

    /// Edges between `n` and the root.
    fn depth(&self, n: NodeId) -> usize {
        std::iter::successors(self.parent(n), |&p| self.parent(p)).count()
    }

    pub fn byte_range(&self, n: NodeId) -> Range<usize> {
        let i = n.index();
        self.start_byte[i] as usize..self.end_byte[i] as usize
    }

    /// The source text `n` spans. `source` must be the text the tree was parsed from,
    /// whose node boundaries fall on character boundaries.
    pub fn text<'s>(&self, n: NodeId, source: &'s str) -> &'s str {
        &source[self.byte_range(n)]
    }

    // deadhead-ignore: duplicate -- one-line accessor; a Rust signature alone clears the clone floor
    pub fn start_point(&self, n: NodeId) -> Point {
        let i = n.index();
        Point::new(self.start_row[i] as usize, self.start_col[i] as usize)
    }

    // deadhead-ignore: duplicate -- one-line accessor; a Rust signature alone clears the clone floor
    pub fn end_point(&self, n: NodeId) -> Point {
        let i = n.index();
        Point::new(self.end_row[i] as usize, self.end_col[i] as usize)
    }

    /// Every column at once, for a reader that walks them without the accessors, such
    /// as a script reading the tree through a foreign-function interface.
    pub fn columns(&self) -> FlatColumns<'_> {
        FlatColumns {
            kind: &self.kind,
            parent: &self.parent,
            first_child: &self.first_child,
            next_sibling: &self.next_sibling,
            named: &self.named,
            start_byte: &self.start_byte,
            end_byte: &self.end_byte,
            start_row: &self.start_row,
            start_col: &self.start_col,
            end_row: &self.end_row,
            end_col: &self.end_col,
        }
    }

    /// The columns nothing else derives, for writing to disk: [`Self::from_stored`] rebuilds
    /// the links from the parents and the rows and columns from the bytes and the source.
    pub(crate) fn to_stored(&self) -> StoredTree {
        let n = self.node_count();
        let mut parent_gap = Vec::with_capacity(n);
        let mut start_gap = Vec::with_capacity(n);
        let mut len = Vec::with_capacity(n);
        let mut previous_start = 0u32;
        for i in 0..n {
            let id = narrow(i);
            parent_gap.push(match self.parent[i] {
                NONE => 0,
                p => id - p,
            });
            start_gap.push(self.start_byte[i].wrapping_sub(previous_start));
            previous_start = self.start_byte[i];
            len.push(self.end_byte[i] - self.start_byte[i]);
        }
        StoredTree {
            kind: self.kind.to_vec(),
            parent_gap,
            start_gap,
            len,
            named: self.named.clone(),
        }
    }

    /// The tree `stored` was taken from, parsed from `source` by `language`, or `None` when
    /// the columns do not describe a pre-order tree over `source`. Tree-sitter counts a row
    /// per `\n` and a column per byte, so the points follow from the byte offsets.
    pub(crate) fn from_stored(
        language: Language,
        stored: &StoredTree,
        source: &[u8],
    ) -> Option<Self> {
        let n = stored.kind.len();
        let columns = [&stored.parent_gap, &stored.start_gap, &stored.len];
        if n == 0 || columns.iter().any(|c| c.len() != n) || stored.named.len() != n {
            return None;
        }
        let lines = line_starts(source)?;
        let point = |byte: u32| {
            let row = lines.partition_point(|&l| l <= byte) - 1;
            [narrow(row), byte - lines[row]]
        };
        let mut builder = Builder::with_capacity(n);
        let mut start = 0u32;
        for i in 0..n {
            let id = narrow(i);
            let parent = match stored.parent_gap[i] {
                0 if i == 0 => NONE,
                0 => return None,
                gap => id.checked_sub(gap)?,
            };
            start = start.wrapping_add(stored.start_gap[i]);
            let end = start.checked_add(stored.len[i])?;
            if end as usize > source.len() {
                return None;
            }
            builder.push_raw(
                parent,
                NodeColumns {
                    kind: stored.kind[i],
                    named: stored.named.contains(i),
                    bytes: [start, end],
                    start: point(start),
                    end: point(end),
                },
            );
        }
        Some(builder.finish(language))
    }

    /// Heap bytes the columns hold, plus the struct itself.
    pub fn memory_bytes(&self) -> usize {
        let u32_columns = [
            &self.parent,
            &self.first_child,
            &self.next_sibling,
            &self.start_byte,
            &self.end_byte,
            &self.start_row,
            &self.start_col,
            &self.end_row,
            &self.end_col,
        ];
        let words = u32_columns.iter().map(|c| c.len()).sum::<usize>();
        size_of::<Self>()
            + words * size_of::<u32>()
            + self.kind.len() * size_of::<u16>()
            + size_of_val(self.named.as_slice())
    }
}

/// A [`FlatTree`]'s columns, each indexed by [`NodeId::index`]. A missing parent, child or
/// sibling reads `u32::MAX`; rows and columns are 0-based and an end byte is exclusive.
#[derive(Clone, Copy, Debug)]
pub struct FlatColumns<'t> {
    pub kind: &'t [u16],
    pub parent: &'t [u32],
    pub first_child: &'t [u32],
    pub next_sibling: &'t [u32],
    pub named: &'t FixedBitSet,
    pub start_byte: &'t [u32],
    pub end_byte: &'t [u32],
    pub start_row: &'t [u32],
    pub start_col: &'t [u32],
    pub end_row: &'t [u32],
    pub end_col: &'t [u32],
}

/// The children of one node, first to last.
#[derive(Clone, Debug)]
pub struct Children<'t> {
    tree: &'t FlatTree,
    next: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let at = self.next?;
        self.next = self.tree.next_sibling(at);
        Some(at)
    }
}

/// A [`FlatTree`] as it is written to disk: each node's kind, distance back to its parent
/// (0 for the root), start byte less the previous node's, byte length, and namedness. Every
/// gap is small, so a variable-length integer encoding keeps most to a byte.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct StoredTree {
    kind: Vec<u16>,
    parent_gap: Vec<u32>,
    start_gap: Vec<u32>,
    len: Vec<u32>,
    named: FixedBitSet,
}

/// A node's columns apart from its links: its kind, namedness, byte span, and start and end
/// as row and column.
#[derive(Clone, Copy)]
struct NodeColumns {
    kind: u16,
    named: bool,
    bytes: [u32; 2],
    start: [u32; 2],
    end: [u32; 2],
}

/// Columns filled in pre-order. `last_child` remembers each parent's latest child so the
/// next one can be linked in as its sibling.
struct Builder {
    kind: Vec<u16>,
    parent: Vec<u32>,
    first_child: Vec<u32>,
    next_sibling: Vec<u32>,
    last_child: Vec<u32>,
    named: FixedBitSet,
    start_byte: Vec<u32>,
    end_byte: Vec<u32>,
    start_row: Vec<u32>,
    start_col: Vec<u32>,
    end_row: Vec<u32>,
    end_col: Vec<u32>,
}

impl Builder {
    fn with_capacity(n: usize) -> Self {
        Self {
            kind: Vec::with_capacity(n),
            parent: Vec::with_capacity(n),
            first_child: Vec::with_capacity(n),
            next_sibling: Vec::with_capacity(n),
            last_child: Vec::with_capacity(n),
            named: FixedBitSet::with_capacity(n),
            start_byte: Vec::with_capacity(n),
            end_byte: Vec::with_capacity(n),
            start_row: Vec::with_capacity(n),
            start_col: Vec::with_capacity(n),
            end_row: Vec::with_capacity(n),
            end_col: Vec::with_capacity(n),
        }
    }

    /// Appends `node`, which must follow every node pushed so far in pre-order.
    fn push(&mut self, node: Node<'_>, parent: u32) -> u32 {
        let start = node.start_position();
        let end = node.end_position();
        self.push_raw(
            parent,
            NodeColumns {
                kind: node.kind_id(),
                named: node.is_named(),
                bytes: [narrow(node.start_byte()), narrow(node.end_byte())],
                start: [narrow(start.row), narrow(start.column)],
                end: [narrow(end.row), narrow(end.column)],
            },
        )
    }

    /// Appends a node under `parent` from its own columns.
    fn push_raw(&mut self, parent: u32, node: NodeColumns) -> u32 {
        let NodeColumns {
            kind,
            named,
            bytes: [start_byte, end_byte],
            start: [start_row, start_col],
            end: [end_row, end_col],
        } = node;
        let id = narrow(self.kind.len());
        if parent != NONE {
            let p = parent as usize;
            match self.last_child[p] {
                NONE => self.first_child[p] = id,
                prev => self.next_sibling[prev as usize] = id,
            }
            self.last_child[p] = id;
        }
        self.kind.push(kind);
        self.parent.push(parent);
        self.first_child.push(NONE);
        self.next_sibling.push(NONE);
        self.last_child.push(NONE);
        self.named.grow(id as usize + 1);
        self.named.set(id as usize, named);
        self.start_byte.push(start_byte);
        self.end_byte.push(end_byte);
        self.start_row.push(start_row);
        self.start_col.push(start_col);
        self.end_row.push(end_row);
        self.end_col.push(end_col);
        id
    }

    fn finish(self, language: Language) -> FlatTree {
        FlatTree {
            language,
            kind: self.kind.into(),
            parent: self.parent.into(),
            first_child: self.first_child.into(),
            next_sibling: self.next_sibling.into(),
            named: self.named,
            start_byte: self.start_byte.into(),
            end_byte: self.end_byte.into(),
            start_row: self.start_row.into(),
            start_col: self.start_col.into(),
            end_row: self.end_row.into(),
            end_col: self.end_col.into(),
        }
    }
}
