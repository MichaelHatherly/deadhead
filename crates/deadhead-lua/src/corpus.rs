//! The struct a corpus pass reads through LuaJIT's FFI, and the columns it points into.
//! `lua/deadhead/corpus.lua` declares the same layout in `ffi.cdef`; the two change together,
//! and [`LAYOUT_VERSION`] with them.
//!
//! Only the file columns are filled when a pass starts. Every other part is filled the
//! first time the pass reads it, so a pass that never touches the graphs never makes the
//! scan build them.

use std::collections::BTreeMap;
use std::ptr;

use deadhead_core::{CorpusCx, Measure, RuleKind, line_of};

use crate::ffi::{LAYOUT_VERSION, narrow};

/// The id a column stores for an absent link, a unit outside the graph or a definition
/// outside any unit.
const NONE: u32 = u32::MAX;

/// One rule's readings: a scalar's value per corpus unit, or a flag's hits per file.
#[repr(C)]
struct MeasureAbi {
    scalar: u32,
    values: *const f64,
    hit_offsets: *const u32,
    hits: *const u32,
}

/// `deadhead_corpus` in `corpus.lua`. Each pointer is valid for its count while a pass runs
/// (offset columns for one more), and null with every count zero otherwise or until the
/// pass first reads its part.
#[repr(C)]
pub(crate) struct CorpusAbi {
    layout: u32,
    file_count: u32,
    generation: f64,
    path_offsets: *const u32,
    paths: *const u8,
    language: *const u32,
    language_offsets: *const u32,
    language_names: *const u8,
    unit_count: u32,
    unit_offsets: *const u32,
    unit_file: *const u32,
    unit_line: *const u32,
    unit_callable: *const u8,
    unit_name_offsets: *const u32,
    unit_names: *const u8,
    rule_count: u32,
    measures: *const MeasureAbi,
    node_count: u32,
    node_unit: *const u32,
    unit_node: *const u32,
    edge_count: u32,
    edge_src: *const u32,
    edge_dst: *const u32,
    edge_weight: *const f64,
    within_count: u32,
    within_src: *const u32,
    within_dst: *const u32,
    within_weight: *const f64,
    community_count: u32,
    community: *const u32,
    file_edge_count: u32,
    file_edge_src: *const u32,
    file_edge_dst: *const u32,
    file_edge_weight: *const u32,
    def_count: u32,
    def_file: *const u32,
    def_node: *const u32,
    def_line: *const u32,
    def_unit: *const u32,
    def_name_offsets: *const u32,
    def_names: *const u8,
    ref_count: u32,
    ref_file: *const u32,
    ref_node: *const u32,
    ref_unit: *const u32,
    candidate_offsets: *const u32,
    candidates: *const u32,
}

impl CorpusAbi {
    // deadhead-ignore: near_duplicate, function_length -- zeroed FFI layouts of two different C structs, one line per member
    pub(crate) const fn closed() -> Self {
        Self {
            layout: LAYOUT_VERSION,
            file_count: 0,
            generation: 0.0,
            path_offsets: ptr::null(),
            paths: ptr::null(),
            language: ptr::null(),
            language_offsets: ptr::null(),
            language_names: ptr::null(),
            unit_count: 0,
            unit_offsets: ptr::null(),
            unit_file: ptr::null(),
            unit_line: ptr::null(),
            unit_callable: ptr::null(),
            unit_name_offsets: ptr::null(),
            unit_names: ptr::null(),
            rule_count: 0,
            measures: ptr::null(),
            node_count: 0,
            node_unit: ptr::null(),
            unit_node: ptr::null(),
            edge_count: 0,
            edge_src: ptr::null(),
            edge_dst: ptr::null(),
            edge_weight: ptr::null(),
            within_count: 0,
            within_src: ptr::null(),
            within_dst: ptr::null(),
            within_weight: ptr::null(),
            community_count: 0,
            community: ptr::null(),
            file_edge_count: 0,
            file_edge_src: ptr::null(),
            file_edge_dst: ptr::null(),
            file_edge_weight: ptr::null(),
            def_count: 0,
            def_file: ptr::null(),
            def_node: ptr::null(),
            def_line: ptr::null(),
            def_unit: ptr::null(),
            def_name_offsets: ptr::null(),
            def_names: ptr::null(),
            ref_count: 0,
            ref_file: ptr::null(),
            ref_node: ptr::null(),
            ref_unit: ptr::null(),
            candidate_offsets: ptr::null(),
            candidates: ptr::null(),
        }
    }
}

/// Strings as one byte buffer and the offset each starts at, plus the end.
#[derive(Default)]
struct Strings {
    offsets: Vec<u32>,
    bytes: Vec<u8>,
}

impl Strings {
    fn new(items: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        let mut out = Self {
            offsets: vec![0],
            bytes: Vec::new(),
        };
        for s in items {
            out.bytes.extend_from_slice(s.as_ref().as_bytes());
            out.offsets.push(narrow(out.bytes.len()));
        }
        out
    }
}

/// Every column a pass can read, owned for the pass's lifetime. Each part is built once,
/// and a column never moves once the struct points at it.
#[derive(Default)]
pub(crate) struct CorpusMarshal {
    paths: Strings,
    language: Vec<u32>,
    languages: Strings,
    /// Where each file's units start in the corpus numbering, and the total at the end.
    unit_offsets: Vec<u32>,
    units: Option<Units>,
    measures: Option<(Vec<MeasureColumn>, Vec<MeasureAbi>)>,
    unit_graph: Option<UnitGraph>,
    communities: Option<Vec<u32>>,
    file_graph: Option<[Vec<u32>; 3]>,
    resolution: Option<Resolution>,
}

struct Units {
    file: Vec<u32>,
    line: Vec<u32>,
    callable: Vec<u8>,
    names: Strings,
}

enum MeasureColumn {
    Values(Vec<f64>),
    Hits { offsets: Vec<u32>, hits: Vec<u32> },
}

struct UnitGraph {
    node_unit: Vec<u32>,
    unit_node: Vec<u32>,
    edges: Edges,
    within: Edges,
}

#[derive(Default)]
struct Edges {
    src: Vec<u32>,
    dst: Vec<u32>,
    weight: Vec<f64>,
}

struct Resolution {
    def_file: Vec<u32>,
    def_node: Vec<u32>,
    def_line: Vec<u32>,
    def_unit: Vec<u32>,
    def_names: Strings,
    ref_file: Vec<u32>,
    ref_node: Vec<u32>,
    ref_unit: Vec<u32>,
    candidate_offsets: Vec<u32>,
    candidates: Vec<u32>,
}

/// A part of the corpus a pass reads, filled on first touch.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Part {
    Units,
    Measures,
    UnitGraph,
    Communities,
    FileGraph,
    Resolution,
}

impl Part {
    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "units" => Self::Units,
            "measures" => Self::Measures,
            "unit_graph" => Self::UnitGraph,
            "communities" => Self::Communities,
            "file_graph" => Self::FileGraph,
            "resolution" => Self::Resolution,
            _ => return None,
        })
    }
}

impl CorpusMarshal {
    /// Points `abi` at `cx`'s files for a pass numbered `generation`.
    ///
    /// # Safety
    ///
    /// `abi` must be writable, and `cx` and `self` must stay alive and unmoved until
    /// [`Self::close`] runs on `abi`, `self` changing only through [`Self::load`].
    pub(crate) unsafe fn open(&mut self, abi: *mut CorpusAbi, cx: &CorpusCx<'_>, generation: f64) {
        self.paths = Strings::new(cx.files.iter().map(|f| f.path().to_string_lossy()));
        let mut names: Vec<&str> = Vec::new();
        self.language = cx
            .files
            .iter()
            .map(|f| {
                let i = names
                    .iter()
                    .position(|&n| n == f.language())
                    .unwrap_or_else(|| {
                        names.push(f.language());
                        names.len() - 1
                    });
                narrow(i)
            })
            .collect();
        self.languages = Strings::new(names);
        self.unit_offsets = vec![0];
        for f in cx.files {
            let total = self.unit_offsets[self.unit_offsets.len() - 1];
            self.unit_offsets
                .push(total + narrow(f.view().units().len()));
        }
        let mut filled = CorpusAbi::closed();
        filled.file_count = narrow(cx.files.len());
        filled.generation = generation;
        filled.path_offsets = self.paths.offsets.as_ptr();
        filled.paths = self.paths.bytes.as_ptr();
        filled.language = self.language.as_ptr();
        filled.language_offsets = self.languages.offsets.as_ptr();
        filled.language_names = self.languages.bytes.as_ptr();
        // SAFETY: the caller guarantees `abi` is writable.
        unsafe { abi.write(filled) };
    }

    /// Fills `part` and points `abi` at it, a part already filled left as it is.
    ///
    /// # Safety
    ///
    /// As [`Self::open`], which must have run on `abi` with this `cx`.
    pub(crate) unsafe fn load(&mut self, abi: *mut CorpusAbi, cx: &CorpusCx<'_>, part: Part) {
        // SAFETY: the caller guarantees `abi` is writable and opened.
        let abi = unsafe { &mut *abi };
        match part {
            Part::Units => self.units(abi, cx),
            Part::Measures => self.measures(abi, cx),
            Part::UnitGraph => self.unit_graph(abi, cx),
            Part::Communities => self.communities(abi, cx),
            Part::FileGraph => self.file_graph(abi, cx),
            Part::Resolution => self.resolution(abi, cx),
        }
    }

    /// Detaches `abi`, so a corpus kept past its pass reads a generation that no longer
    /// matches and a file count of zero.
    ///
    /// # Safety
    ///
    /// `abi` must be writable.
    pub(crate) unsafe fn close(abi: *mut CorpusAbi) {
        // SAFETY: the caller guarantees `abi` is writable.
        unsafe { abi.write(CorpusAbi::closed()) };
    }

    fn units(&mut self, abi: &mut CorpusAbi, cx: &CorpusCx<'_>) {
        let units = self.units.get_or_insert_with(|| {
            let (mut file, mut line, mut callable) = (Vec::new(), Vec::new(), Vec::new());
            let mut names = Vec::new();
            for (i, f) in cx.files.iter().enumerate() {
                let view = f.view();
                for unit in view.units() {
                    file.push(narrow(i));
                    line.push(narrow(line_of(view.flat, unit.node())));
                    callable.push(u8::from(view.is_callable(unit)));
                    names.push(view.unit_name(unit));
                }
            }
            Units {
                file,
                line,
                callable,
                names: Strings::new(names),
            }
        });
        abi.unit_count = narrow(units.file.len());
        abi.unit_offsets = self.unit_offsets.as_ptr();
        abi.unit_file = units.file.as_ptr();
        abi.unit_line = units.line.as_ptr();
        abi.unit_callable = units.callable.as_ptr();
        abi.unit_name_offsets = units.names.offsets.as_ptr();
        abi.unit_names = units.names.bytes.as_ptr();
    }

    /// The corpus number of `file`'s `unit`-th unit.
    fn unit_id(&self, file: usize, unit: usize) -> u32 {
        self.unit_offsets[file] + narrow(unit)
    }

    fn measures(&mut self, abi: &mut CorpusAbi, cx: &CorpusCx<'_>) {
        self.units(abi, cx);
        let unit_count = abi.unit_count as usize;
        let (_, structs) = self.measures.get_or_insert_with(|| {
            let columns: Vec<MeasureColumn> =
                (0..cx.rules.len()).map(|k| measure_column(cx, k)).collect();
            for column in &columns {
                if let MeasureColumn::Values(values) = column {
                    assert_eq!(values.len(), unit_count, "a scalar reads every unit");
                }
            }
            let structs = columns
                .iter()
                .map(|c| match c {
                    MeasureColumn::Values(values) => MeasureAbi {
                        scalar: 1,
                        values: values.as_ptr(),
                        hit_offsets: ptr::null(),
                        hits: ptr::null(),
                    },
                    MeasureColumn::Hits { offsets, hits } => MeasureAbi {
                        scalar: 0,
                        values: ptr::null(),
                        hit_offsets: offsets.as_ptr(),
                        hits: hits.as_ptr(),
                    },
                })
                .collect();
            (columns, structs)
        });
        abi.rule_count = narrow(structs.len());
        abi.measures = structs.as_ptr();
    }

    fn unit_graph(&mut self, abi: &mut CorpusAbi, cx: &CorpusCx<'_>) {
        if self.unit_graph.is_none() {
            let graph = cx.unit_graph();
            let node_unit: Vec<u32> = graph
                .units
                .iter()
                .map(|u| self.unit_id(u.file, u.unit))
                .collect();
            let total = self.unit_offsets[self.unit_offsets.len() - 1];
            let mut unit_node = vec![NONE; total as usize];
            for (n, &u) in node_unit.iter().enumerate() {
                unit_node[u as usize] = narrow(n);
            }
            self.unit_graph = Some(UnitGraph {
                node_unit,
                unit_node,
                edges: edges(&graph.edges),
                within: edges(&graph.within_edges),
            });
        }
        let g = self.unit_graph.as_ref().expect("filled above");
        abi.node_count = narrow(g.node_unit.len());
        abi.node_unit = g.node_unit.as_ptr();
        abi.unit_node = g.unit_node.as_ptr();
        abi.edge_count = narrow(g.edges.src.len());
        abi.edge_src = g.edges.src.as_ptr();
        abi.edge_dst = g.edges.dst.as_ptr();
        abi.edge_weight = g.edges.weight.as_ptr();
        abi.within_count = narrow(g.within.src.len());
        abi.within_src = g.within.src.as_ptr();
        abi.within_dst = g.within.dst.as_ptr();
        abi.within_weight = g.within.weight.as_ptr();
    }

    fn communities(&mut self, abi: &mut CorpusAbi, cx: &CorpusCx<'_>) {
        let labels = self
            .communities
            .get_or_insert_with(|| cx.communities().iter().map(|&c| narrow(c)).collect());
        abi.community_count = narrow(labels.len());
        abi.community = labels.as_ptr();
    }

    fn file_graph(&mut self, abi: &mut CorpusAbi, cx: &CorpusCx<'_>) {
        let [src, dst, weight] = self.file_graph.get_or_insert_with(|| {
            let fg = cx.file_graph();
            let mut out: [Vec<u32>; 3] = Default::default();
            for (&(a, b), e) in &fg.edges {
                out[0].push(narrow(a));
                out[1].push(narrow(b));
                out[2].push(narrow(e.weight));
            }
            out
        });
        abi.file_edge_count = narrow(src.len());
        abi.file_edge_src = src.as_ptr();
        abi.file_edge_dst = dst.as_ptr();
        abi.file_edge_weight = weight.as_ptr();
    }

    fn resolution(&mut self, abi: &mut CorpusAbi, cx: &CorpusCx<'_>) {
        if self.resolution.is_none() {
            let defs = &cx.symbols().defs;
            let refs = &cx.linkage().references;
            let unit =
                |file: usize, unit: Option<usize>| unit.map_or(NONE, |u| self.unit_id(file, u));
            let mut candidate_offsets = vec![0];
            let mut candidates = Vec::new();
            for r in refs {
                candidates.extend(r.candidates.iter().map(|&d| narrow(d)));
                candidate_offsets.push(narrow(candidates.len()));
            }
            self.resolution = Some(Resolution {
                def_file: defs.iter().map(|d| narrow(d.file)).collect(),
                def_node: defs.iter().map(|d| d.id.get()).collect(),
                def_line: defs.iter().map(|d| narrow(d.line)).collect(),
                def_unit: defs.iter().map(|d| unit(d.file, d.unit)).collect(),
                def_names: Strings::new(defs.iter().map(|d| d.name.as_str())),
                ref_file: refs.iter().map(|r| narrow(r.file)).collect(),
                ref_node: refs.iter().map(|r| r.reference.id.get()).collect(),
                ref_unit: refs
                    .iter()
                    .map(|r| unit(r.file, r.reference.unit))
                    .collect(),
                candidate_offsets,
                candidates,
            });
        }
        let r = self.resolution.as_ref().expect("filled above");
        abi.def_count = narrow(r.def_file.len());
        abi.def_file = r.def_file.as_ptr();
        abi.def_node = r.def_node.as_ptr();
        abi.def_line = r.def_line.as_ptr();
        abi.def_unit = r.def_unit.as_ptr();
        abi.def_name_offsets = r.def_names.offsets.as_ptr();
        abi.def_names = r.def_names.bytes.as_ptr();
        abi.ref_count = narrow(r.ref_file.len());
        abi.ref_file = r.ref_file.as_ptr();
        abi.ref_node = r.ref_node.as_ptr();
        abi.ref_unit = r.ref_unit.as_ptr();
        abi.candidate_offsets = r.candidate_offsets.as_ptr();
        abi.candidates = r.candidates.as_ptr();
    }
}

/// Rule `k`'s readings across the corpus as one column. A digest's measures match its rules'
/// kinds, which the per-file stage checks, so a reading of the other kind cannot occur.
#[allow(
    clippy::cast_precision_loss,
    reason = "a measured value is a count, far below 2^52"
)]
fn measure_column(cx: &CorpusCx<'_>, k: usize) -> MeasureColumn {
    let measures = cx.files.iter().map(|f| &f.measures()[k]);
    match cx.rules[k].kind() {
        RuleKind::Scalar { .. } => MeasureColumn::Values(
            measures
                .flat_map(|m| match m {
                    Measure::Units(v) => v.as_slice(),
                    Measure::Hits(_) => &[],
                })
                .map(|&x| x as f64)
                .collect(),
        ),
        RuleKind::Flag { .. } => {
            let mut offsets = vec![0];
            let mut hits = Vec::new();
            for m in measures {
                if let Measure::Hits(h) = m {
                    hits.extend(h.iter().map(|n| n.get()));
                }
                offsets.push(narrow(hits.len()));
            }
            MeasureColumn::Hits { offsets, hits }
        }
    }
}

fn edges(map: &BTreeMap<(usize, usize), f64>) -> Edges {
    let mut out = Edges::default();
    for (&(a, b), &w) in map {
        out.src.push(narrow(a));
        out.dst.push(narrow(b));
        out.weight.push(w);
    }
    out
}
