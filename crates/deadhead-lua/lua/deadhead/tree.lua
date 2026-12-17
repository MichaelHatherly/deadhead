-- deadhead.tree: bounds-checked walkers over one file's flattened tree, read through the
-- FFI so inner loops compile. Node ids are the Rust NodeIds, 0-based in pre-order, so a
-- node's subtree is the id range [n, subtree_end(n)). Unit indices are 0-based too.
--
-- The host calls this chunk once per Lua state with the address of a struct it owns for
-- the state's lifetime, and refills that struct for each callback. A tree object holds
-- only the callback's generation; once the callback returns the host clears the struct,
-- so every reader checks the generation and a kept tree errors instead of reading memory
-- the host has freed.

local abi_address, layout, concept_names, def_kind_names = ...

local ffi = require("ffi")
local bit = require("bit")

local band, lshift, rshift, tobit = bit.band, bit.lshift, bit.rshift, bit.tobit
local type, error, tostring, setmetatable = type, error, tostring, setmetatable

ffi.cdef([[
typedef struct {
  const uint32_t *nodes;
  const uint8_t *members;
  uint32_t len;
} deadhead_concept;

typedef struct {
  uint32_t layout;
  uint32_t node_count;
  double generation;
  const uint16_t *kind;
  const uint32_t *parent;
  const uint32_t *first_child;
  const uint32_t *next_sibling;
  const uint8_t *named;
  const uint32_t *start_byte;
  const uint32_t *end_byte;
  const uint32_t *start_row;
  const uint32_t *start_col;
  const uint32_t *end_row;
  const uint32_t *end_col;
  const uint8_t *source;
  uint32_t source_len;
  uint32_t kind_count;
  const uint8_t *const *kind_name;
  const uint32_t *kind_name_len;
  uint32_t kind_table;
  uint32_t concept_count;
  const deadhead_concept *concepts;
  const uint8_t *functions;
  uint32_t unit_count;
  uint32_t binding_count;
  const uint32_t *unit_offsets;
  const uint32_t *unit_nodes;
  const uint32_t *unit_from;
  const uint32_t *unit_to;
  const uint32_t *binding_ref;
  const uint32_t *binding_def;
  uint32_t scope_count;
  const uint32_t *scope_from;
  const uint32_t *scope_to;
  const uint32_t *scope_parent;
  const uint32_t *scope_def_offsets;
  const uint32_t *scope_def_nodes;
  const uint32_t *scope_def_from;
  const uint32_t *scope_def_to;
  const uint32_t *scope_def_bound;
  uint32_t definition_count;
  const uint32_t *definition_node;
  const uint8_t *definition_kind;
  uint32_t reference_count;
  const uint32_t *reference_node;
  const uint32_t *reference_from;
  const uint32_t *reference_to;
  const uint8_t *definitions;
  uint32_t name_count;
  const uint32_t *name_offsets;
  const uint8_t *name_bytes;
  const uint32_t *definition_name;
  const uint32_t *reference_name;
  const uint32_t *scope_def_name;
  const uint32_t *node_name;
} deadhead_tree;
]])

local P = ffi.cast("const deadhead_tree *", abi_address)
assert(P.layout == layout, "deadhead.tree: host and module disagree on the struct layout")

local NONE = 0xFFFFFFFF
-- Tree-sitter's error node, numbered past every grammar's kinds. The host stores its name
-- after the grammar's, at index kind_count.
local ERROR_KIND = 0xFFFF
local STALE = "deadhead.tree: tree used after its callback returned"

local concept_index = {}
for i, name in ipairs(concept_names) do
  concept_index[name] = i - 1
end

-- Kind names per language, filled on first read. The host numbers each language it has
-- seen, and the number is stable for the state's lifetime.
local kind_names = {}

local Tree = {}
Tree.__index = Tree

local function live(t)
  if t.gen ~= P.generation then
    error(STALE, 3)
  end
end

-- level names the caller to blame: the script calling the method that checks.
local function bounds(what, i, len, level)
  if type(i) ~= "number" or tobit(i) ~= i or i < 0 or i >= len then
    error("deadhead.tree: " .. what .. " " .. tostring(i) .. " out of bounds [0, " .. len .. ")", level)
  end
end

local function node(t, n)
  if t.gen ~= P.generation then
    error(STALE, 3)
  end
  bounds("node", n, P.node_count, 4)
end

local function concept(name)
  local i = concept_index[name]
  if i == nil then
    error("deadhead.tree: unknown concept " .. tostring(name), 3)
  end
  return P.concepts[i]
end

local function link(v)
  if v == NONE then
    return nil
  end
  return v
end

local function bit_set(bytes, n)
  return band(bytes[rshift(n, 3)], lshift(1, band(n, 7))) ~= 0
end

function Tree:root()
  live(self)
  return 0
end

function Tree:count()
  live(self)
  return P.node_count
end

function Tree:kind_id(n)
  node(self, n)
  return P.kind[n]
end

local function kind_name(id)
  local count = P.kind_count
  local slot = id
  if id == ERROR_KIND then
    slot = count
  elseif id >= count then
    error("deadhead.tree: kind id " .. id .. " out of bounds [0, " .. count .. ")", 3)
  end
  return ffi.string(P.kind_name[slot], P.kind_name_len[slot])
end

function Tree:kind(n)
  node(self, n)
  local id = P.kind[n]
  local names = self.names
  local name = names[id]
  if name == nil then
    name = kind_name(id)
    names[id] = name
  end
  return name
end

function Tree:named(n)
  node(self, n)
  return bit_set(P.named, n)
end

function Tree:parent(n)
  node(self, n)
  return link(P.parent[n])
end

function Tree:first_child(n)
  node(self, n)
  return link(P.first_child[n])
end

function Tree:next_sibling(n)
  node(self, n)
  return link(P.next_sibling[n])
end

local function subtree_end(n)
  while true do
    local s = P.next_sibling[n]
    if s ~= NONE then
      return s
    end
    n = P.parent[n]
    if n == NONE then
      return P.node_count
    end
  end
end

-- One past the last id in n's subtree.
function Tree:subtree_end(n)
  node(self, n)
  return subtree_end(n)
end

-- Byte range, 0-based with an exclusive end.
function Tree:range(n)
  node(self, n)
  return P.start_byte[n], P.end_byte[n]
end

-- Row and column, 0-based.
function Tree:start_point(n)
  node(self, n)
  return P.start_row[n], P.start_col[n]
end

function Tree:end_point(n)
  node(self, n)
  return P.end_row[n], P.end_col[n]
end

function Tree:text(n)
  node(self, n)
  local s = P.start_byte[n]
  return ffi.string(P.source + s, P.end_byte[n] - s)
end

-- Whether the language query tagged n with the concept named by its capture.
function Tree:is(n, name)
  node(self, n)
  return bit_set(concept(name).members, n)
end

function Tree:is_function(n)
  node(self, n)
  return bit_set(P.functions, n)
end

-- The in-file definition a reference binds to, or nil.
function Tree:binding(n)
  node(self, n)
  local lo, hi = 0, P.binding_count - 1
  local refs = P.binding_ref
  while lo <= hi do
    local mid = rshift(lo + hi, 1)
    local r = refs[mid]
    if r == n then
      return P.binding_def[mid]
    elseif r < n then
      lo = mid + 1
    else
      hi = mid - 1
    end
  end
  return nil
end

-- Iterators keep their state in the control variable or a small table: creating a closure
-- per call would stop the trace compiler. Both are the script's to write, so each step
-- checks what it reads against the struct.

-- A child cursor is a node id, or -1 - n before n's first child.
local function cursor(c)
  local count = P.node_count
  if not (c >= -count and c < count and tobit(c) == c) then
    error("deadhead.tree: child cursor " .. tostring(c) .. " out of bounds [" .. -count .. ", " .. count .. ")", 3)
  end
end

local function next_child(t, c)
  live(t)
  cursor(c)
  local v
  if c < 0 then
    v = P.first_child[-1 - c]
  else
    v = P.next_sibling[c]
  end
  if v == NONE then
    return nil
  end
  return v
end

function Tree:children(n)
  node(self, n)
  return next_child, self, -1 - n
end

local function next_named_child(t, c)
  live(t)
  cursor(c)
  local v
  if c < 0 then
    v = P.first_child[-1 - c]
  else
    v = P.next_sibling[c]
  end
  while v ~= NONE and not bit_set(P.named, v) do
    v = P.next_sibling[v]
  end
  if v == NONE then
    return nil
  end
  return v
end

function Tree:named_children(n)
  node(self, n)
  return next_named_child, self, -1 - n
end

-- Reads no memory, so it needs no generation check: every reader of the ids it yields has one.
local function next_in_range(stop, i)
  i = i + 1
  if i >= stop then
    return nil
  end
  return i
end

-- n and everything below it, in pre-order.
function Tree:descendants(n)
  node(self, n)
  return next_in_range, subtree_end(n), n - 1
end

-- The next of ids[lo, hi), from position s.i.
local function step(s, ids, lo, hi)
  local i = s.i
  if not (i >= lo and i <= hi and tobit(i) == i) then
    error("deadhead.tree: iterator position " .. tostring(i) .. " out of bounds [" .. lo .. ", " .. hi .. "]", 3)
  end
  if i == hi then
    return nil
  end
  s.i = i + 1
  return ids[i]
end

local function next_concept_node(s, _)
  live(s.tree)
  local c = concept(s.name)
  return step(s, c.nodes, 0, c.len)
end

-- The nodes tagged with a concept, in pre-order.
function Tree:nodes(name)
  live(self)
  concept(name)
  return next_concept_node, { tree = self, name = name, i = 0 }, nil
end

-- How many nodes carry a concept. With Tree:tagged it walks them in a numeric loop, which
-- reads no iterator state:
--   for i = 0, t:tagged_count("call") - 1 do local n = t:tagged("call", i) ... end
function Tree:tagged_count(name)
  live(self)
  return concept(name).len
end

-- The i-th node carrying a concept, 0-based in pre-order.
function Tree:tagged(name, i)
  live(self)
  local c = concept(name)
  bounds("position", i, c.len, 3)
  return c.nodes[i]
end

function Tree:unit_count()
  live(self)
  return P.unit_count
end

-- A unit's first node, the callable itself for a definition.
function Tree:unit_node(i)
  live(self)
  bounds("unit", i, P.unit_count, 3)
  return P.unit_nodes[P.unit_offsets[i]]
end

-- How many sibling nodes a unit's run holds, one for a callable.
function Tree:unit_len(i)
  live(self)
  bounds("unit", i, P.unit_count, 3)
  return P.unit_offsets[i + 1] - P.unit_offsets[i]
end

local function next_unit_node(s, _)
  live(s.tree)
  local u = s.unit
  bounds("unit", u, P.unit_count, 3)
  local offsets = P.unit_offsets
  return step(s, P.unit_nodes, offsets[u], offsets[u + 1])
end

-- A unit's run of sibling nodes, one node for a callable.
function Tree:unit_nodes(i)
  live(self)
  bounds("unit", i, P.unit_count, 3)
  return next_unit_node, { tree = self, unit = i, i = P.unit_offsets[i] }, nil
end

-- A unit's byte range, 0-based with an exclusive end: its run's, or a callable's own code
-- where error recovery ran its node past its end.
function Tree:unit_range(i)
  live(self)
  bounds("unit", i, P.unit_count, 3)
  return P.unit_from[i], P.unit_to[i]
end

-- The scopes query's captures: definitions in capture order, references with the byte range
-- naming each, and the scope regions in pre-order.

function Tree:definition_count()
  live(self)
  return P.definition_count
end

-- The i-th definition's node, its kind, the suffix of its `@definition.<kind>` capture, and
-- its name id.
function Tree:definition(i)
  live(self)
  bounds("definition", i, P.definition_count, 3)
  return P.definition_node[i], def_kind_names[P.definition_kind[i] + 1], P.definition_name[i]
end

-- Whether n is a definition site, which is never also a use.
function Tree:is_definition(n)
  node(self, n)
  return bit_set(P.definitions, n)
end

function Tree:reference_count()
  live(self)
  return P.reference_count
end

-- The i-th reference's node, the byte range naming it, 0-based with an exclusive end, and
-- its name id. A placeholder inside a template names part of its node.
function Tree:reference(i)
  live(self)
  bounds("reference", i, P.reference_count, 3)
  return P.reference_node[i], P.reference_from[i], P.reference_to[i], P.reference_name[i]
end

-- Names. Each distinct name a definition, reference or parameter name reads is held once,
-- its surrounding whitespace trimmed as the host trims it, and numbered from 0 by first
-- occurrence: definitions, then references, then parameter names in pre-order. An id is
-- this file's: the same text in another file may carry another id.

function Tree:name_count()
  live(self)
  return P.name_count
end

-- The name's text, built once per tree.
function Tree:name(id)
  live(self)
  bounds("name", id, P.name_count, 3)
  local texts = self.name_texts
  if texts == nil then
    texts = {}
    self.name_texts = texts
  end
  local s = texts[id]
  if s == nil then
    local from = P.name_offsets[id]
    s = ffi.string(P.name_bytes + from, P.name_offsets[id + 1] - from)
    texts[id] = s
  end
  return s
end

-- The name's length in bytes.
function Tree:name_len(id)
  live(self)
  bounds("name", id, P.name_count, 3)
  return P.name_offsets[id + 1] - P.name_offsets[id]
end

-- Byte k of the name, 0-based, as a number: a test on a name's spelling with no string.
function Tree:name_byte(id, k)
  live(self)
  bounds("name", id, P.name_count, 3)
  local from = P.name_offsets[id]
  bounds("name byte", k, P.name_offsets[id + 1] - from, 3)
  return P.name_bytes[from + k]
end

-- The id of the name spelled s, or nil when nothing in the file reads it.
function Tree:name_id(s)
  live(self)
  local ids = self.name_ids
  if ids == nil then
    ids = {}
    local offsets, bytes = P.name_offsets, P.name_bytes
    for id = 0, P.name_count - 1 do
      local from = offsets[id]
      ids[ffi.string(bytes + from, offsets[id + 1] - from)] = id
    end
    self.name_ids = ids
  end
  return ids[s]
end

-- The name id n carries, or nil. A definition, a reference spanning its whole node and a
-- parameter name carry one; a template naming placeholders does not.
function Tree:node_name(n)
  node(self, n)
  return link(P.node_name[n])
end

-- The source bytes [from, to).
function Tree:slice(from, to)
  live(self)
  local len = P.source_len
  if type(from) ~= "number" or type(to) ~= "number" or tobit(from) ~= from or tobit(to) ~= to
    or from < 0 or to < from or to > len
  then
    error("deadhead.tree: slice [" .. tostring(from) .. ", " .. tostring(to) .. ") out of bounds [0, " .. len .. "]", 2)
  end
  return ffi.string(P.source + from, to - from)
end

function Tree:scope_count()
  live(self)
  return P.scope_count
end

function Tree:scope_range(i)
  live(self)
  bounds("scope", i, P.scope_count, 3)
  return P.scope_from[i], P.scope_to[i]
end

-- The smallest scope strictly enclosing scope i, or nil.
function Tree:scope_parent(i)
  live(self)
  bounds("scope", i, P.scope_count, 3)
  return link(P.scope_parent[i])
end

-- The innermost scope containing the byte range [from, to), or nil. The last scope starting
-- at or before it is nested in every scope containing it, so the answer is on its chain of
-- parents.
function Tree:innermost_scope(from, to)
  live(self)
  local lo, hi = 0, P.scope_count
  while lo < hi do
    local mid = rshift(lo + hi, 1)
    if P.scope_from[mid] <= from then
      lo = mid + 1
    else
      hi = mid
    end
  end
  local i = lo - 1
  while i >= 0 and i ~= NONE do
    if P.scope_from[i] <= from and to <= P.scope_to[i] then
      return i
    end
    i = P.scope_parent[i]
  end
  return nil
end

-- The definition of the name with id `name` introduced directly in scope i, or nil. Without
-- `at` the first one wins. With it, the one bound at byte `at`: of those whose binding starts
-- at or before it, the latest to start, the first of those on a tie. A name bound throughout
-- its scope starts at 0; a `let` starts where its statement ends.
function Tree:scope_definition(i, name, at)
  live(self)
  bounds("scope", i, P.scope_count, 3)
  local lo, hi = P.scope_def_offsets[i], P.scope_def_offsets[i + 1]
  local scopes = self.scopes
  if scopes == nil then
    scopes = {}
    self.scopes = scopes
  end
  local names = scopes[i]
  if names == nil then
    names = {}
    for k = lo, hi - 1 do
      local id = P.scope_def_name[k]
      local entries = names[id]
      if entries == nil then
        entries = {}
        names[id] = entries
      end
      entries[#entries + 1] = k
    end
    scopes[i] = names
  end
  local entries = names[name]
  if entries == nil then
    return nil
  end
  -- The lookup sits on the tree object, where a script can write it.
  local best, best_bound = nil, -1
  for j = 1, #entries do
    local k = entries[j]
    if type(k) ~= "number" or tobit(k) ~= k or k < lo or k >= hi then
      error("deadhead.tree: scope binding " .. tostring(k) .. " out of bounds [" .. lo .. ", " .. hi .. ")", 2)
    end
    if at == nil then
      return P.scope_def_nodes[k]
    end
    local bound = P.scope_def_bound[k]
    if bound <= at and bound > best_bound then
      best, best_bound = P.scope_def_nodes[k], bound
    end
  end
  return best
end

local M = { LAYOUT = layout }

-- A tree object for the callback numbered `generation`, the struct already pointing at its
-- file. Kept off the module table so scripts cannot open a tree.
local function wrap(generation)
  local names = kind_names[P.kind_table]
  if names == nil then
    names = {}
    kind_names[P.kind_table] = names
  end
  return setmetatable({ gen = generation, names = names }, Tree)
end

-- The tree the last callback of a run got, so the run's next callback gets it again and with
-- it whatever was built for the file.
local last_run, last_tree = nil, nil

-- The host's entry point for a per-file callback. `run`, when given, names the file's view
-- and no other: every callback of one run reads one file.
local function call(f, generation, run, ...)
  local t
  if run ~= nil and run == last_run then
    t = last_tree
    t.gen = generation
  else
    t = wrap(generation)
    last_run, last_tree = run, t
  end
  return f(t, ...)
end

return M, call, wrap
