-- deadhead.corpus: bounds-checked readers over a scan's whole corpus, for a corpus pass.
-- Files, units, the unit graph's nodes and edges, the file graph's edges, and the
-- resolution's definitions and references are numbered from 0, and each is read through
-- the FFI so a loop over them compiles. A unit is numbered across the corpus: file f's
-- units are [file_units(f)).
--
-- The host fills the parts a pass reads on first touch: a count, or an index past the
-- part's current count, asks the host for the part, so a pass that never reads the graphs
-- never pays to build them. A corpus object holds its pass's generation, and the host
-- clears the struct once the pass returns, so a kept corpus errors instead of reading
-- memory the host has freed. What decides where a reader looks, the host's callbacks, the
-- rule numbering and the parts loaded, stays in this module, out of a script's reach.

local abi_address, layout, open_tree = ...

local ffi = require("ffi")
local bit = require("bit")

local tobit = bit.tobit
local type, error, tostring, setmetatable = type, error, tostring, setmetatable

ffi.cdef([[
typedef struct {
  uint32_t scalar;
  const double *values;
  const uint32_t *hit_offsets;
  const uint32_t *hits;
} deadhead_measure;

typedef struct {
  uint32_t layout;
  uint32_t file_count;
  double generation;
  const uint32_t *path_offsets;
  const uint8_t *paths;
  const uint32_t *language;
  const uint32_t *language_offsets;
  const uint8_t *language_names;
  uint32_t unit_count;
  const uint32_t *unit_offsets;
  const uint32_t *unit_file;
  const uint32_t *unit_line;
  const uint8_t *unit_callable;
  const uint32_t *unit_name_offsets;
  const uint8_t *unit_names;
  uint32_t rule_count;
  const deadhead_measure *measures;
  uint32_t node_count;
  const uint32_t *node_unit;
  const uint32_t *unit_node;
  uint32_t edge_count;
  const uint32_t *edge_src;
  const uint32_t *edge_dst;
  const double *edge_weight;
  uint32_t within_count;
  const uint32_t *within_src;
  const uint32_t *within_dst;
  const double *within_weight;
  uint32_t community_count;
  const uint32_t *community;
  uint32_t file_edge_count;
  const uint32_t *file_edge_src;
  const uint32_t *file_edge_dst;
  const uint32_t *file_edge_weight;
  uint32_t def_count;
  const uint32_t *def_file;
  const uint32_t *def_node;
  const uint32_t *def_line;
  const uint32_t *def_unit;
  const uint32_t *def_name_offsets;
  const uint8_t *def_names;
  uint32_t ref_count;
  const uint32_t *ref_file;
  const uint32_t *ref_node;
  const uint32_t *ref_unit;
  const uint32_t *candidate_offsets;
  const uint32_t *candidates;
} deadhead_corpus;
]])

local P = ffi.cast("const deadhead_corpus *", abi_address)
assert(P.layout == layout, "deadhead.corpus: host and module disagree on the struct layout")

local NONE = 0xFFFFFFFF
local STALE = "deadhead.corpus: corpus used after its callback returned"

local Corpus = {}
Corpus.__index = Corpus

-- The running pass's host callbacks, rule numbers and loaded parts. One pass runs at a time
-- in a state, and a corpus from an earlier pass fails its generation check before it reads
-- this.
local pass = { open = nil, load = nil, rules = nil, loaded = nil }

local function live(c)
  if c.gen ~= P.generation then
    error(STALE, 3)
  end
end

local function fits(i, len)
  return type(i) == "number" and tobit(i) == i and i >= 0 and i < len
end

-- Asks the host for `part` once per pass.
local function load(_, part)
  local loaded = pass.loaded
  if not loaded[part] then
    pass.load(part)
    loaded[part] = true
  end
end

-- The slow path of an index check: load the part the index reads, then check again.
local function need(c, part, what, i, field)
  load(c, part)
  local len = P[field]
  if not fits(i, len) then
    error("deadhead.corpus: " .. what .. " " .. tostring(i) .. " out of bounds [0, " .. len .. ")", 3)
  end
end

local function count(c, part, field)
  live(c)
  load(c, part)
  return P[field]
end

local function link(v)
  if v == NONE then
    return nil
  end
  return v
end

-- String i of an offsets-and-bytes column, cached per corpus object.
local function str(cache, offsets, bytes, i)
  local s = cache[i]
  if s == nil then
    local a = offsets[i]
    s = ffi.string(bytes + a, offsets[i + 1] - a)
    cache[i] = s
  end
  return s
end

-- Files.

function Corpus:file_count()
  live(self)
  return P.file_count
end

local function file(c, f)
  live(c)
  if not fits(f, P.file_count) then
    error("deadhead.corpus: file " .. tostring(f) .. " out of bounds [0, " .. P.file_count .. ")", 3)
  end
end

-- The path the scan collected the file under, which its findings report.
function Corpus:path(f)
  file(self, f)
  return str(self.paths, P.path_offsets, P.paths, f)
end

function Corpus:language(f)
  file(self, f)
  return str(self.languages, P.language_offsets, P.language_names, P.language[f])
end

-- File f's tree, as deadhead.tree reads it. One tree is open at a time: opening another
-- makes this one stale.
function Corpus:tree(f)
  file(self, f)
  return open_tree(pass.open(f))
end

-- Units.

function Corpus:unit_count()
  return count(self, "units", "unit_count")
end

-- File f's units, as the range [first, stop) of corpus unit numbers.
function Corpus:file_units(f)
  file(self, f)
  load(self, "units")
  return P.unit_offsets[f], P.unit_offsets[f + 1]
end

local function unit(c, u)
  live(c)
  if not fits(u, P.unit_count) then
    need(c, "units", "unit", u, "unit_count")
  end
end

function Corpus:unit_file(u)
  unit(self, u)
  return P.unit_file[u]
end

-- The 1-based line the unit starts on.
function Corpus:unit_line(u)
  unit(self, u)
  return P.unit_line[u]
end

function Corpus:unit_name(u)
  unit(self, u)
  return str(self.unit_names, P.unit_name_offsets, P.unit_names, u)
end

-- Whether the unit is a definition rather than a run of top-level code.
function Corpus:is_callable(u)
  unit(self, u)
  return P.unit_callable[u] ~= 0
end

-- The unit's node in the unit graph, or nil for a unit the graph holds no node for.
function Corpus:unit_node(u)
  unit(self, u)
  load(self, "unit_graph")
  return link(P.unit_node[u])
end

-- Measures: each active rule's reading, by the rule's name.

local function rule(c, name, scalar)
  live(c)
  load(c, "measures")
  local r = pass.rules[name]
  if r == nil then
    error("deadhead.corpus: no active rule " .. tostring(name), 3)
  end
  local m = P.measures[r]
  if (m.scalar ~= 0) ~= scalar then
    error("deadhead.corpus: rule " .. name .. " is not a " .. (scalar and "scalar" or "flag"), 3)
  end
  return m
end

-- A scalar rule's value for unit u.
function Corpus:value(name, u)
  local m = rule(self, name, true)
  if not fits(u, P.unit_count) then
    error("deadhead.corpus: unit " .. tostring(u) .. " out of bounds [0, " .. P.unit_count .. ")", 2)
  end
  return m.values[u]
end

-- A hit iterator's state is the script's to write, so each step reads the rule and file
-- it names afresh and checks its position against them.
local function next_hit(s, _)
  local c = s.corpus
  local m = rule(c, s.name, false)
  file(c, s.file)
  local lo, hi = m.hit_offsets[s.file], m.hit_offsets[s.file + 1]
  local i = s.i
  if not (i >= lo and i <= hi and tobit(i) == i) then
    error("deadhead.corpus: hit position " .. tostring(i) .. " out of bounds [" .. lo .. ", " .. hi .. "]", 2)
  end
  if i == hi then
    return nil
  end
  s.i = i + 1
  return m.hits[i]
end

-- The node ids a flag rule fires at in file f, in the order the rule returned them.
function Corpus:hits(name, f)
  local m = rule(self, name, false)
  file(self, f)
  return next_hit, { corpus = self, name = name, file = f, i = m.hit_offsets[f] }, nil
end

-- The unit graph: a node per callable unit, a directed edge per cross-file reference
-- weight, and an undirected within-file edge per shared file-local definition.

function Corpus:node_count()
  return count(self, "unit_graph", "node_count")
end

-- The corpus unit a node stands for.
function Corpus:node_unit(n)
  live(self)
  if not fits(n, P.node_count) then
    need(self, "unit_graph", "node", n, "node_count")
  end
  return P.node_unit[n]
end

function Corpus:edge_count()
  return count(self, "unit_graph", "edge_count")
end

-- Edge k as source node, target node and weight.
function Corpus:edge(k)
  live(self)
  if not fits(k, P.edge_count) then
    need(self, "unit_graph", "edge", k, "edge_count")
  end
  return P.edge_src[k], P.edge_dst[k], P.edge_weight[k]
end

function Corpus:within_count()
  return count(self, "unit_graph", "within_count")
end

-- Within-file edge k as its lower node, its higher node and weight.
function Corpus:within_edge(k)
  live(self)
  if not fits(k, P.within_count) then
    need(self, "unit_graph", "within edge", k, "within_count")
  end
  return P.within_src[k], P.within_dst[k], P.within_weight[k]
end

-- The community of node n over the cross-file edges.
function Corpus:community(n)
  live(self)
  if not fits(n, P.community_count) then
    need(self, "communities", "node", n, "community_count")
  end
  return P.community[n]
end

-- The file graph: an edge per pair of files a reference crosses, weighted by how many do.

function Corpus:file_edge_count()
  return count(self, "file_graph", "file_edge_count")
end

-- File edge k as source file, target file and weight.
function Corpus:file_edge(k)
  live(self)
  if not fits(k, P.file_edge_count) then
    need(self, "file_graph", "file edge", k, "file_edge_count")
  end
  return P.file_edge_src[k], P.file_edge_dst[k], P.file_edge_weight[k]
end

-- The resolution: every top-level definition, and every reference that leaves its file
-- with the definitions it may name.

function Corpus:def_count()
  return count(self, "resolution", "def_count")
end

-- Definition k as file, node id, line, and corpus unit or nil.
function Corpus:def(k)
  live(self)
  if not fits(k, P.def_count) then
    need(self, "resolution", "definition", k, "def_count")
  end
  return P.def_file[k], P.def_node[k], P.def_line[k], link(P.def_unit[k])
end

function Corpus:def_name(k)
  live(self)
  if not fits(k, P.def_count) then
    need(self, "resolution", "definition", k, "def_count")
  end
  return str(self.def_names, P.def_name_offsets, P.def_names, k)
end

function Corpus:ref_count()
  return count(self, "resolution", "ref_count")
end

-- Reference k as file, node id, and corpus unit or nil.
function Corpus:ref(k)
  live(self)
  if not fits(k, P.ref_count) then
    need(self, "resolution", "reference", k, "ref_count")
  end
  return P.ref_file[k], P.ref_node[k], link(P.ref_unit[k])
end

-- How many definitions reference k may name; each takes an equal share of it.
function Corpus:candidate_count(k)
  live(self)
  if not fits(k, P.ref_count) then
    need(self, "resolution", "reference", k, "ref_count")
  end
  return P.candidate_offsets[k + 1] - P.candidate_offsets[k]
end

-- The j-th definition reference k may name.
function Corpus:candidate(k, j)
  live(self)
  if not fits(k, P.ref_count) then
    need(self, "resolution", "reference", k, "ref_count")
  end
  local a = P.candidate_offsets[k]
  local n = P.candidate_offsets[k + 1] - a
  if not fits(j, n) then
    error("deadhead.corpus: candidate " .. tostring(j) .. " out of bounds [0, " .. n .. ")", 2)
  end
  return P.candidates[a + j]
end

local M = { LAYOUT = layout }

-- The host's entry point, kept off the module table so scripts cannot open a corpus.
local function call(f, generation, open, load_part, rules)
  pass.open, pass.load, pass.rules, pass.loaded = open, load_part, rules, {}
  local c = setmetatable({
    gen = generation,
    paths = {},
    languages = {},
    unit_names = {},
    def_names = {},
  }, Corpus)
  return f(c)
end

return M, call
