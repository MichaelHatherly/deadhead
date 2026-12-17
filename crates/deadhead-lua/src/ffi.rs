//! The struct a script's tree reads through LuaJIT's FFI, and the buffers it points into.
//! `lua/deadhead/tree.lua` declares the same layout in `ffi.cdef`, and the two change
//! together. [`LAYOUT_VERSION`] tracks the readers scripts call, not this struct: scripts
//! reach the struct only through `tree.lua`, so a column added for a new reader leaves every
//! script working, while a reader whose meaning changes moves the version.

use std::collections::HashMap;
use std::ptr;

use deadhead_core::{ConceptName, FileView, NodeId, ScopeCaptures};
use tree_sitter::Language;

use crate::runtime::FileRun;

/// The version of the tree readers scripts call. A script declares the version it targets,
/// and a script targeting another is refused rather than left to misread what they return.
pub const LAYOUT_VERSION: u32 = 3;

/// What a script declaring `declared` must change to read [`LAYOUT_VERSION`], appended to
/// the refusal, or nothing for a layout this build has no note for.
pub(crate) fn layout_change(declared: Option<u32>) -> &'static str {
    match declared {
        Some(2) => {
            ". Layout 3 hands a script each name as a per-file name id: `t:scope_definition` \
             takes a name id in place of a string, and `t:definition` and `t:reference` return \
             the name id as one more value. To update, declare `layout = 3` and pass \
             `scope_definition` the id `t:definition`, `t:reference` or `t:node_name` returns, \
             or look a string up with `t:name_id(s)`; `t:name(id)` reads an id's text"
        }
        _ => "",
    }
}

// A bitset is read a byte at a time, which matches its word order only on a little-endian
// target.
#[cfg(not(target_endian = "little"))]
compile_error!("deadhead-lua reads bitset words as bytes and needs a little-endian target");

/// One concept: its nodes in pre-order and its membership bitset.
#[repr(C)]
struct ConceptAbi {
    nodes: *const u32,
    members: *const u8,
    len: u32,
}

/// `deadhead_tree` in `tree.lua`. Every pointer is valid for `node_count` entries (bitsets
/// for `node_count` bits) while a callback runs, and null with every count zero otherwise.
#[repr(C)]
pub(crate) struct TreeAbi {
    layout: u32,
    node_count: u32,
    /// The running callback's generation, 0 when none runs. A double, so a script reads it
    /// as a plain number and it never wraps.
    generation: f64,
    kind: *const u16,
    parent: *const u32,
    first_child: *const u32,
    next_sibling: *const u32,
    named: *const u8,
    start_byte: *const u32,
    end_byte: *const u32,
    start_row: *const u32,
    start_col: *const u32,
    end_row: *const u32,
    end_col: *const u32,
    source: *const u8,
    source_len: u32,
    /// The grammar's kind count. `kind_name` and `kind_name_len` hold one entry more, the
    /// error node's name.
    kind_count: u32,
    kind_name: *const *const u8,
    kind_name_len: *const u32,
    kind_table: u32,
    concept_count: u32,
    concepts: *const ConceptAbi,
    functions: *const u8,
    unit_count: u32,
    binding_count: u32,
    unit_offsets: *const u32,
    unit_nodes: *const u32,
    /// Each unit's byte range, [`FileView::unit_span`].
    unit_from: *const u32,
    unit_to: *const u32,
    binding_ref: *const u32,
    binding_def: *const u32,
    /// The scopes query's regions in pre-order, each with its parent (`u32::MAX` for none)
    /// and the definitions it introduces, as offsets into the `scope_def_*` columns: the
    /// node, the byte range of the name it binds, and the byte its binding starts at.
    scope_count: u32,
    scope_from: *const u32,
    scope_to: *const u32,
    scope_parent: *const u32,
    scope_def_offsets: *const u32,
    scope_def_nodes: *const u32,
    scope_def_from: *const u32,
    scope_def_to: *const u32,
    scope_def_bound: *const u32,
    /// Every definition capture in capture order, its kind numbered as `DefKind::index`.
    definition_count: u32,
    definition_node: *const u32,
    definition_kind: *const u8,
    /// Every reference with the byte range naming it.
    reference_count: u32,
    reference_node: *const u32,
    reference_from: *const u32,
    reference_to: *const u32,
    /// The definition sites as a bitset over nodes.
    definitions: *const u8,
    /// Each distinct name in the file once, trimmed, as offsets into `name_bytes`, and the
    /// id of the name each definition, reference, scope binding and node reads. A node's id
    /// is `u32::MAX` unless it is a definition, a reference spanning the whole node, or a
    /// parameter name.
    name_count: u32,
    name_offsets: *const u32,
    name_bytes: *const u8,
    definition_name: *const u32,
    reference_name: *const u32,
    scope_def_name: *const u32,
    node_name: *const u32,
}

impl TreeAbi {
    // deadhead-ignore: near_duplicate, function_length -- zeroed FFI layouts of two different C structs, one line per member
    pub(crate) const fn closed() -> Self {
        Self {
            layout: LAYOUT_VERSION,
            node_count: 0,
            generation: 0.0,
            kind: ptr::null(),
            parent: ptr::null(),
            first_child: ptr::null(),
            next_sibling: ptr::null(),
            named: ptr::null(),
            start_byte: ptr::null(),
            end_byte: ptr::null(),
            start_row: ptr::null(),
            start_col: ptr::null(),
            end_row: ptr::null(),
            end_col: ptr::null(),
            source: ptr::null(),
            source_len: 0,
            kind_count: 0,
            kind_name: ptr::null(),
            kind_name_len: ptr::null(),
            kind_table: 0,
            concept_count: 0,
            concepts: ptr::null(),
            functions: ptr::null(),
            unit_count: 0,
            binding_count: 0,
            unit_offsets: ptr::null(),
            unit_nodes: ptr::null(),
            unit_from: ptr::null(),
            unit_to: ptr::null(),
            binding_ref: ptr::null(),
            binding_def: ptr::null(),
            scope_count: 0,
            scope_from: ptr::null(),
            scope_to: ptr::null(),
            scope_parent: ptr::null(),
            scope_def_offsets: ptr::null(),
            scope_def_nodes: ptr::null(),
            scope_def_from: ptr::null(),
            scope_def_to: ptr::null(),
            scope_def_bound: ptr::null(),
            definition_count: 0,
            definition_node: ptr::null(),
            definition_kind: ptr::null(),
            reference_count: 0,
            reference_node: ptr::null(),
            reference_from: ptr::null(),
            reference_to: ptr::null(),
            definitions: ptr::null(),
            name_count: 0,
            name_offsets: ptr::null(),
            name_bytes: ptr::null(),
            definition_name: ptr::null(),
            reference_name: ptr::null(),
            scope_def_name: ptr::null(),
            node_name: ptr::null(),
        }
    }
}

#[cfg(test)]
impl TreeAbi {
    /// Points the kind column at `kinds`, which must span the tree.
    pub(crate) fn set_kinds(&mut self, kinds: &[u16]) {
        self.kind = kinds.as_ptr();
    }
}

/// A language's kind names as pointer and length pairs into the grammar's static symbol
/// table, one per grammar kind and then one for tree-sitter's error node, whose id
/// [`ERROR_KIND`] lies past the grammar's. The language is kept so the table outlives every
/// tree that points at it.
struct KindTable {
    language: Language,
    names: Box<[*const u8]>,
    lens: Box<[u32]>,
}

/// The kind id tree-sitter gives the error node it inserts, in every grammar.
const ERROR_KIND: u16 = u16::MAX;

impl KindTable {
    fn new(language: &Language) -> Self {
        let count = language.node_kind_count();
        let (names, lens): (Vec<_>, Vec<_>) = (0..count)
            .map(|id| u16::try_from(id).ok())
            .chain([Some(ERROR_KIND)])
            .map(|id| {
                let name = id
                    .and_then(|id| language.node_kind_for_id(id))
                    .unwrap_or("");
                (name.as_ptr(), narrow(name.len()))
            })
            .unzip();
        Self {
            language: language.clone(),
            names: names.into(),
            lens: lens.into(),
        }
    }

    /// The grammar's kinds, without the error node's trailing entry.
    fn kind_count(&self) -> usize {
        self.names.len() - 1
    }
}

/// Buffers the struct points into for the parts of a file not already stored as flat
/// columns, reused across callbacks so a callback allocates only when a file outgrows
/// every earlier one.
#[derive(Default)]
pub(crate) struct Marshal {
    kinds: Vec<KindTable>,
    concepts: Vec<ConceptAbi>,
    unit_offsets: Vec<u32>,
    unit_nodes: Vec<u32>,
    unit_from: Vec<u32>,
    unit_to: Vec<u32>,
    binding_ref: Vec<u32>,
    binding_def: Vec<u32>,
    scopes: ScopeColumns,
    names: NameColumns,
    /// The run the buffers were last filled for, when the callback named one.
    filled_for: Option<u64>,
}

impl Marshal {
    /// Points `abi` at `file`'s view for a callback numbered `generation`. A run the buffers
    /// were last filled for reuses them rather than copying the file's units and bindings
    /// again.
    ///
    /// # Safety
    ///
    /// `abi` must be writable, and the view and `self` must stay alive and unmoved, with
    /// `self` unchanged, until [`Self::close`] runs on `abi`. A run must name its view
    /// alone: two views opened under one run would leave the second reading the first's
    /// buffers.
    pub(crate) unsafe fn open(
        &mut self,
        abi: *mut TreeAbi,
        file: FileRun<'_, '_>,
        generation: f64,
    ) {
        let FileRun { view, run } = file;
        let flat = view.flat;
        let columns = flat.columns();
        let node_count = flat.node_count();
        let kind_table = self.kind_table(flat.language());
        if run.is_none() || run != self.filled_for {
            self.fill(view);
            self.filled_for = run;
        }
        assert!(
            view.index.functions().len() >= node_count,
            "the function bitset spans its tree"
        );
        assert!(
            columns.named.len() >= node_count,
            "the named bitset spans its tree"
        );
        let filled = self.tree_abi(view, generation, kind_table);
        // SAFETY: the caller guarantees `abi` is writable.
        unsafe { abi.write(filled) };
    }

    /// The struct pointing at `view`, at the buffers last filled and at the kind table
    /// numbered `kind_table`.
    // deadhead-ignore: function_length -- one line per member of the C struct `tree.lua` declares
    fn tree_abi(&self, view: &FileView<'_>, generation: f64, kind_table: usize) -> TreeAbi {
        let flat = view.flat;
        let columns = flat.columns();
        let kinds = &self.kinds[kind_table];
        TreeAbi {
            layout: LAYOUT_VERSION,
            node_count: narrow(flat.node_count()),
            generation,
            kind: columns.kind.as_ptr(),
            parent: columns.parent.as_ptr(),
            first_child: columns.first_child.as_ptr(),
            next_sibling: columns.next_sibling.as_ptr(),
            named: columns.named.as_slice().as_ptr().cast(),
            start_byte: columns.start_byte.as_ptr(),
            end_byte: columns.end_byte.as_ptr(),
            start_row: columns.start_row.as_ptr(),
            start_col: columns.start_col.as_ptr(),
            end_row: columns.end_row.as_ptr(),
            end_col: columns.end_col.as_ptr(),
            source: view.source.as_ptr(),
            source_len: narrow(view.source.len()),
            kind_count: narrow(kinds.kind_count()),
            kind_name: kinds.names.as_ptr(),
            kind_name_len: kinds.lens.as_ptr(),
            kind_table: narrow(kind_table),
            concept_count: narrow(self.concepts.len()),
            concepts: self.concepts.as_ptr(),
            functions: view.index.functions().as_slice().as_ptr().cast(),
            unit_count: narrow(view.units().len()),
            binding_count: narrow(self.binding_ref.len()),
            unit_offsets: self.unit_offsets.as_ptr(),
            unit_nodes: self.unit_nodes.as_ptr(),
            unit_from: self.unit_from.as_ptr(),
            unit_to: self.unit_to.as_ptr(),
            binding_ref: self.binding_ref.as_ptr(),
            binding_def: self.binding_def.as_ptr(),
            scope_count: narrow(self.scopes.from.len()),
            scope_from: self.scopes.from.as_ptr(),
            scope_to: self.scopes.to.as_ptr(),
            scope_parent: self.scopes.parent.as_ptr(),
            scope_def_offsets: self.scopes.def_offsets.as_ptr(),
            scope_def_nodes: self.scopes.def_nodes.as_ptr(),
            scope_def_from: self.scopes.def_from.as_ptr(),
            scope_def_to: self.scopes.def_to.as_ptr(),
            scope_def_bound: self.scopes.def_bound.as_ptr(),
            definition_count: narrow(self.scopes.definition_node.len()),
            definition_node: self.scopes.definition_node.as_ptr(),
            definition_kind: self.scopes.definition_kind.as_ptr(),
            reference_count: narrow(self.scopes.reference_node.len()),
            reference_node: self.scopes.reference_node.as_ptr(),
            reference_from: self.scopes.reference_from.as_ptr(),
            reference_to: self.scopes.reference_to.as_ptr(),
            definitions: self.scopes.definitions.as_ptr(),
            name_count: narrow(self.names.offsets.len() - 1),
            name_offsets: self.names.offsets.as_ptr(),
            name_bytes: self.names.bytes.as_ptr(),
            definition_name: self.names.definition.as_ptr(),
            reference_name: self.names.reference.as_ptr(),
            scope_def_name: self.names.scope_def.as_ptr(),
            node_name: self.names.node.as_ptr(),
        }
    }

    /// Copies `view`'s concepts, units and bindings into the buffers.
    fn fill(&mut self, view: &FileView<'_>) {
        let node_count = view.flat.node_count();
        self.concepts.clear();
        for &name in ConceptName::ALL {
            let concept = &view.index[name];
            assert!(
                concept.members().len() >= node_count,
                "a concept spans its tree"
            );
            self.concepts.push(ConceptAbi {
                nodes: ids(concept.nodes()),
                members: concept.members().as_slice().as_ptr().cast(),
                len: narrow(concept.len()),
            });
        }
        self.unit_offsets.clear();
        self.unit_nodes.clear();
        self.unit_from.clear();
        self.unit_to.clear();
        self.unit_offsets.push(0);
        for unit in view.units() {
            self.unit_nodes.extend(unit.nodes().iter().map(|n| n.get()));
            self.unit_offsets.push(narrow(self.unit_nodes.len()));
            let span = view.unit_span(unit);
            self.unit_from.push(narrow(span.start));
            self.unit_to.push(narrow(span.end));
        }
        self.binding_ref.clear();
        self.binding_def.clear();
        for &(r, d) in view.index.bindings() {
            self.binding_ref.push(r.get());
            self.binding_def.push(d.get());
        }
        self.scopes.fill(view);
        self.names.fill(view, &self.scopes.def_nodes);
    }

    /// Detaches `abi` from the file it pointed at, so a tree kept past its callback reads a
    /// generation that no longer matches and a node count of zero.
    ///
    /// # Safety
    ///
    /// `abi` must be writable.
    pub(crate) unsafe fn close(abi: *mut TreeAbi) {
        // SAFETY: the caller guarantees `abi` is writable.
        unsafe { abi.write(TreeAbi::closed()) };
    }

    /// The index of `language`'s kind table, built on first sight. The index is stable for
    /// this marshal's lifetime, which is what `tree.lua` caches names under.
    fn kind_table(&mut self, language: &Language) -> usize {
        if let Some(i) = self.kinds.iter().position(|k| &k.language == language) {
            return i;
        }
        self.kinds.push(KindTable::new(language));
        self.kinds.len() - 1
    }
}

/// A file's scope captures as columns: regions, definitions and references.
#[derive(Default)]
struct ScopeColumns {
    from: Vec<u32>,
    to: Vec<u32>,
    parent: Vec<u32>,
    def_offsets: Vec<u32>,
    def_nodes: Vec<u32>,
    def_from: Vec<u32>,
    def_to: Vec<u32>,
    def_bound: Vec<u32>,
    definition_node: Vec<u32>,
    definition_kind: Vec<u8>,
    reference_node: Vec<u32>,
    reference_from: Vec<u32>,
    reference_to: Vec<u32>,
    definitions: Vec<u8>,
}

impl ScopeColumns {
    fn fill(&mut self, view: &FileView<'_>) {
        let caps = view.index.scope_captures();
        self.fill_regions(view, caps);
        self.fill_definitions(view.flat.node_count(), caps);
        self.fill_references(caps);
    }

    /// The regions in pre-order, each with its parent and the definitions it introduces.
    fn fill_regions(&mut self, view: &FileView<'_>, caps: &ScopeCaptures) {
        for column in [
            &mut self.from,
            &mut self.to,
            &mut self.parent,
            &mut self.def_offsets,
            &mut self.def_nodes,
            &mut self.def_from,
            &mut self.def_to,
            &mut self.def_bound,
        ] {
            column.clear();
        }
        self.def_offsets.push(0);
        for scope in caps.scopes() {
            let range = scope.byte_range();
            self.from.push(narrow(range.start));
            self.to.push(narrow(range.end));
            self.parent.push(scope.parent().map_or(u32::MAX, narrow));
            for (name, bound, node) in scope.bindings() {
                // The name is the node's text trimmed, so it starts past the leading space.
                let span = view.flat.byte_range(node);
                let text = &view.source[span.clone()];
                let from = span.start + text.len() - text.trim_start().len();
                self.def_nodes.push(node.get());
                self.def_from.push(narrow(from));
                self.def_to.push(narrow(from + name.len()));
                self.def_bound.push(narrow(bound));
            }
            self.def_offsets.push(narrow(self.def_nodes.len()));
        }
    }

    /// Every definition capture with its kind, and the definition sites as a bitset over
    /// `node_count` nodes.
    fn fill_definitions(&mut self, node_count: usize, caps: &ScopeCaptures) {
        self.definition_node.clear();
        self.definition_kind.clear();
        self.definitions.clear();
        self.definitions.resize(node_count.div_ceil(8), 0);
        for d in caps.definitions() {
            let n = d.node().index();
            self.definition_node.push(d.node().get());
            self.definition_kind
                .push(u8::try_from(d.kind().index()).expect("ten definition kinds"));
            self.definitions[n / 8] |= 1 << (n % 8);
        }
    }

    fn fill_references(&mut self, caps: &ScopeCaptures) {
        for column in [
            &mut self.reference_node,
            &mut self.reference_from,
            &mut self.reference_to,
        ] {
            column.clear();
        }
        for r in caps.references() {
            let range = r.byte_range();
            self.reference_node.push(r.node().get());
            self.reference_from.push(narrow(range.start));
            self.reference_to.push(narrow(range.end));
        }
    }
}

/// A file's names, each held once and numbered by first occurrence: definitions in capture
/// order, then references in capture order, then parameter names in pre-order. The numbering
/// reads the file alone, so it is the same however many threads scan the corpus.
#[derive(Default)]
struct NameColumns {
    offsets: Vec<u32>,
    bytes: Vec<u8>,
    definition: Vec<u32>,
    reference: Vec<u32>,
    scope_def: Vec<u32>,
    node: Vec<u32>,
}

impl NameColumns {
    /// Interns `view`'s names, reading a scope binding's name off its definition node in
    /// `scope_def_nodes`.
    fn fill(&mut self, view: &FileView<'_>, scope_def_nodes: &[u32]) {
        let caps = view.index.scope_captures();
        let text = |n: NodeId| view.flat.text(n, view.source).trim();
        for column in [
            &mut self.offsets,
            &mut self.definition,
            &mut self.reference,
            &mut self.scope_def,
        ] {
            column.clear();
        }
        self.bytes.clear();
        self.offsets.push(0);
        self.node.clear();
        self.node.resize(view.flat.node_count(), u32::MAX);
        let mut ids = HashMap::new();
        for d in caps.definitions() {
            let id = self.intern(&mut ids, text(d.node()));
            self.definition.push(id);
            self.node[d.node().index()] = id;
        }
        for r in caps.references() {
            let id = self.intern(&mut ids, r.name(view.source));
            self.reference.push(id);
            if r.byte_range() == view.flat.byte_range(r.node()) {
                self.node[r.node().index()] = id;
            }
        }
        for &p in view.index[ConceptName::ParameterName].nodes() {
            let id = self.intern(&mut ids, text(p));
            self.node[p.index()] = id;
        }
        // A scope binding's name is its definition's, which the loop above has numbered.
        self.scope_def
            .extend(scope_def_nodes.iter().map(|&n| self.node[n as usize]));
    }

    /// The id of `name`, numbered next when `ids` has not seen it. `ids` serves lookups and
    /// never decides an id.
    fn intern<'s>(&mut self, ids: &mut HashMap<&'s str, u32>, name: &'s str) -> u32 {
        *ids.entry(name).or_insert_with(|| {
            self.bytes.extend_from_slice(name.as_bytes());
            self.offsets.push(narrow(self.bytes.len()));
            narrow(self.offsets.len() - 2)
        })
    }
}

fn ids(nodes: &[NodeId]) -> *const u32 {
    // NodeId is a transparent u32.
    nodes.as_ptr().cast()
}

/// Every count and offset here is bounded by a tree-sitter byte offset or node count, which
/// tree-sitter keeps as `u32`.
pub(crate) fn narrow(value: usize) -> u32 {
    u32::try_from(value).expect("tree sizes fit in u32")
}
