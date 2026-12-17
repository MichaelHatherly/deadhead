-- deadhead.flags: readings the bundled flag scripts share. Every function taking a tree takes
-- the one a callback received, so none of them can outlive it.
--
-- The host passes the Unicode test Lua lacks: whether a code point is alphanumeric.

local is_alphanumeric = ...

local bit = require("bit")
local band, bor, lshift = bit.band, bit.bor, bit.lshift
local byte, sub = string.byte, string.sub
local new_table = require("table.new")

local M = {}

-- The first direct child of n carrying concept, or nil.
function M.first_child_in(t, n, concept)
  local c = t:first_child(n)
  while c ~= nil do
    if t:is(c, concept) then
      return c
    end
    c = t:next_sibling(c)
  end
  return nil
end

-- The named children of a body doing real work, no-op statements like `pass` aside. A body
-- is effectively empty when this is zero.
function M.nontrivial_count(t, body)
  local count = 0
  local c = t:first_child(body)
  while c ~= nil do
    if t:named(c) and not t:is(c, "trivial_body") then
      count = count + 1
    end
    c = t:next_sibling(c)
  end
  return count
end

-- Whether node c is a comment saying something: a `deadhead-ignore` directive accepts a finding
-- rather than explaining the code.
function M.remark(t, c)
  return t:is(c, "comment") and not t:text(c):find("deadhead-ignore", 1, true)
end

-- Whether a remark is a child of node n. A grammar that ends a block at its last statement
-- leaves the comment in an otherwise empty one outside the block, on the definition or
-- handler holding it (Python, Ruby). One deeper, such as a commented-out parameter name,
-- says nothing about the body.
function M.commented(t, n)
  local c = t:first_child(n)
  while c ~= nil do
    if M.remark(t, c) then
      return true
    end
    c = t:next_sibling(c)
  end
  return false
end

-- The last named child of node, or nil.
local function last_named(t, node)
  local last = nil
  local c = t:first_child(node)
  while c ~= nil do
    if t:named(c) then
      last = c
    end
    c = t:next_sibling(c)
  end
  return last
end

-- A function's body: its `body` child, or the right-hand side of a short form
-- `f(x) = expr`. A short form's right-hand side is its last named child, or the `body`
-- ending the function down that child's own last named children, as Elixir's
-- `def f(x), do: x` holds its body inside its arguments. nil for a bodyless declaration,
-- such as an abstract method, and for a `stub_body` that only spells one.
function M.function_body(t, node)
  local block = M.first_child_in(t, node, "body")
  if block ~= nil and t:is(block, "stub_body") then
    return nil
  end
  if block ~= nil or not t:is(node, "short_function") then
    return block
  end
  local last = last_named(t, node)
  local _, finish = t:range(node)
  local at = last
  while at ~= nil and not t:is_function(at) do
    local _, at_end = t:range(at)
    if t:is(at, "body") and at_end == finish then
      return at
    end
    at = last_named(t, at)
  end
  return last
end

-- Whether a unit is a definition rather than top-level code: a run of one node tagged as a
-- function.
function M.is_callable(t, unit)
  return t:unit_len(unit) == 1 and t:is_function(t:unit_node(unit))
end

-- Whether node's signature carries `init`, initialization doing a constructor's work. A
-- nested callable's init belongs to it.
local function has_init(t, node)
  if t:tagged_count("init") == 0 then
    return false
  end
  local stop = t:subtree_end(node)
  local n = node + 1
  while n < stop do
    if t:is_function(n) then
      n = t:subtree_end(n)
    elseif t:is(n, "init") then
      return true
    else
      n = n + 1
    end
  end
  return false
end

-- Whether the function node has an empty body. For a brace-bodied language an empty body
-- is a present block that does no real work; a bodyless declaration (an interface method,
-- a C++ `= default`) is a contract, not flagged. Where the construct delimits its body
-- (`requires_body`: Julia `function ... end`, Ruby `def ... end`) an absent block is itself
-- the empty body. A short form `f(x) = expr` always does work. A constructor whose work is
-- signature-level initialization (`init`) is not empty though its block is. A comment
-- saying why it is empty explains it.
function M.empty_body(t, node)
  local body = M.function_body(t, node)
  if body == nil then
    return t:is(node, "requires_body") and not M.commented(t, node)
  end
  return t:is(body, "body") and M.nontrivial_count(t, body) == 0 and not has_init(t, node)
    and not M.commented(t, node)
end

-- Unicode White_Space past ASCII, as UTF-8: U+0085, U+00A0, U+1680, U+2000-U+200A,
-- U+2028, U+2029, U+202F, U+205F and U+3000. Lua's %s matches only the ASCII ones.
local WIDE_SPACE = {
  "\194\133", "\194\160", "\225\154\128", "\226\128[\128-\138]", "\226\128[\168\169\175]",
  "\226\129\159", "\227\128\128",
}

-- s with each run of whitespace collapsed to one space and the ends trimmed: equal across
-- reformatting, different across a renamed identifier or literal.
function M.normalized(s)
  if s:find("[\128-\255]") then
    for i = 1, #WIDE_SPACE do
      s = s:gsub(WIDE_SPACE[i], " ")
    end
  end
  s = s:gsub("%s+", " ")
  local first, last = 1, #s
  if byte(s, 1) == 32 then
    first = 2
  end
  if last >= first and byte(s, last) == 32 then
    last = last - 1
  end
  return sub(s, first, last)
end

-- Whether the code point is a word character: alphanumeric, or `_`.
local function is_word(cp)
  if cp < 128 then
    return (cp >= 48 and cp <= 57) or (cp >= 65 and cp <= 90) or (cp >= 97 and cp <= 122) or cp == 95
  end
  return is_alphanumeric(cp)
end

-- The code point of the UTF-8 sequence starting at byte i of s.
local function decode(s, i)
  local b = byte(s, i)
  if b < 0x80 then
    return b
  end
  local len, cp
  if b >= 0xF0 then
    len, cp = 4, band(b, 0x07)
  elseif b >= 0xE0 then
    len, cp = 3, band(b, 0x0F)
  else
    len, cp = 2, band(b, 0x1F)
  end
  for k = i + 1, i + len - 1 do
    cp = bor(lshift(cp, 6), band(byte(s, k), 0x3F))
  end
  return cp
end

-- Whether the character ending just before byte i of s is a word character; false at the
-- start. i must start a character.
function M.word_before(s, i)
  if i <= 1 then
    return false
  end
  local at = i - 1
  while at > 1 and band(byte(s, at), 0xC0) == 0x80 do
    at = at - 1
  end
  return is_word(decode(s, at))
end

-- Whether the character starting at byte i of s is a word character; false past the end.
function M.word_at(s, i)
  if i > #s then
    return false
  end
  return is_word(decode(s, i))
end

-- A node's source text, normalized.
function M.normalized_text(t, n)
  return M.normalized(t:text(n))
end

-- Whether byte b of a node's text survives normalizing as itself: printable ASCII, never
-- whitespace, never part of a wide space.
local function kept(b)
  return b ~= nil and b > 32 and b < 127
end

-- Whether nodes a and b read differently once normalized, judged from their end bytes
-- alone: normalizing touches only whitespace, so a kept first or last byte stays first or
-- last. false means undecided. It slices two bytes a side where normalizing copies the text.
function M.ends_differ(t, a, b)
  local a_from, a_to = t:range(a)
  local b_from, b_to = t:range(b)
  return M.spans_differ(t, a_from, a_to, b_from, b_to)
end

-- ends_differ over two byte spans rather than two nodes.
function M.spans_differ(t, a_from, a_to, b_from, b_to)
  if a_from == a_to or b_from == b_to then
    return false
  end
  local x, y = byte(t:slice(a_from, a_from + 1)), byte(t:slice(b_from, b_from + 1))
  if x ~= y and kept(x) and kept(y) then
    return true
  end
  x, y = byte(t:slice(a_to - 1, a_to)), byte(t:slice(b_to - 1, b_to))
  return x ~= y and kept(x) and kept(y)
end

-- Whether the parameter name p belongs to the callable node. On the way up it may pass one
-- parameter list, its own; a second list, or a body, makes it a parameter of a function type
-- or of a closure that is not a unit. A receiver, p itself or the parameter around it, is
-- none of the callable's parameters either.
function M.own_parameter(t, p, node)
  if t:is(p, "receiver") then
    return false
  end
  local lists = 0
  local at = t:parent(p)
  while at ~= nil and at ~= node do
    if t:is(at, "body") or t:is(at, "receiver") then
      return false
    end
    if t:is(at, "parameter") then
      lists = lists + 1
      if lists > 1 then
        return false
      end
    end
    at = t:parent(at)
  end
  return true
end

-- Whether the name with id `name` is a discard rather than a variable: empty, or
-- underscore-prefixed.
function M.deliberately_unused(t, name)
  return t:name_len(name) == 0 or t:name_byte(name, 0) == 95
end

-- Spans that nest or are disjoint, as source ranges of nodes do, with a lookup for the
-- innermost one containing a range. Spans are sorted by start, then end descending, then
-- index descending, so equal spans chain with the lowest index deepest and it wins.
-- `from` and `to` are 1-based arrays of byte offsets.
-- Whether span a sorts after span b: by start, then end descending, then index descending.
local function span_after(from, to, a, b)
  if from[a] ~= from[b] then
    return from[a] > from[b]
  end
  if to[a] ~= to[b] then
    return to[a] < to[b]
  end
  return a < b
end

function M.nested_spans(from, to)
  local n = #from
  local order = {}
  for i = 1, n do
    order[i] = i
  end
  -- Insertion sort: callables arrive in node order, nearly sorted, and a comparator closure
  -- would stop the trace.
  for k = 2, n do
    local i = order[k]
    local j = k - 1
    while j >= 1 and span_after(from, to, order[j], i) do
      order[j + 1] = order[j]
      j = j - 1
    end
    order[j + 1] = i
  end
  local parent, stack, top = {}, {}, 0
  for k = 1, n do
    local i = order[k]
    while top > 0 and to[stack[top]] < to[i] do
      stack[top] = nil
      top = top - 1
    end
    parent[i] = stack[top] or false
    top = top + 1
    stack[top] = i
  end
  return { from = from, to = to, order = order, parent = parent }
end

-- The index of the innermost span containing [lo, hi), or nil.
function M.innermost(spans, lo, hi)
  local from, to, order = spans.from, spans.to, spans.order
  local a, b = 1, #order + 1
  while a < b do
    local mid = math.floor((a + b) / 2)
    if from[order[mid]] <= lo then
      a = mid + 1
    else
      b = mid
    end
  end
  local at = order[a - 1]
  while at do
    if from[at] <= lo and hi <= to[at] then
      return at
    end
    at = spans.parent[at]
  end
  return nil
end

-- What `callables` and `reference_positions` last built, and the tree they built it for.
-- Every script measuring one file gets one tree, so they build each once per file. The
-- tables are shared between those scripts, so a reader never changes them.
local callables_tree, callables_spans = nil, nil
local positions_tree, positions = nil, nil

-- The callable units: their nodes, the spans they cover and each node's position, with the
-- lookup above. Top-level code is left out, since a binding there is visible across files,
-- not local to a unit.
function M.callables(t)
  if t == callables_tree then
    return callables_spans
  end
  local nodes, from, to, at = {}, {}, {}, {}
  for u = 0, t:unit_count() - 1 do
    if M.is_callable(t, u) then
      local node = t:unit_node(u)
      local k = #nodes + 1
      nodes[k], at[node] = node, k
      from[k], to[k] = t:unit_range(u)
    end
  end
  local spans = M.nested_spans(from, to)
  spans.nodes, spans.at = nodes, at
  callables_tree, callables_spans = t, spans
  return spans
end

-- The nearest callable around node n whose span holds it, or nil at the top level. Error
-- recovery can nest code in a callable past the end of its span.
function M.enclosing_function(t, n)
  local units = M.callables(t)
  local from, to = t:range(n)
  local p = t:parent(n)
  while p ~= nil do
    local k = units.at[p]
    if k ~= nil and units.from[k] <= from and to <= units.to[k] then
      return p
    end
    p = t:parent(p)
  end
  return nil
end

-- The byte ranges of the references to each name, by name id. A definition site or a
-- signature's own parameter name is not a use. Read it with `used_within`: the ranges sit in
-- flat arrays, each name chaining its own, since a table per name costs more than the scan it
-- saves.
function M.reference_positions(t)
  if t == positions_tree then
    return positions
  end
  local count = t:reference_count()
  local head = new_table(t:name_count(), 1)
  local from_at, to_at, next_at = new_table(count, 0), new_table(count, 0), new_table(count, 0)
  local k = 0
  for i = 0, count - 1 do
    local n, from, to, name = t:reference(i)
    if not t:is_definition(n) and not t:is(n, "parameter_name") then
      k = k + 1
      from_at[k], to_at[k], next_at[k] = from, to, head[name] or false
      head[name] = k
    end
  end
  positions_tree = t
  positions = { head = head, from = from_at, to = to_at, next = next_at }
  return positions
end

-- Whether a reference to the name with id `name` lies within [lo, hi).
function M.used_within(uses, name, lo, hi)
  local from, to, next_at = uses.from, uses.to, uses.next
  local k = uses.head[name]
  while k do
    if lo <= from[k] and to[k] <= hi then
      return true
    end
    k = next_at[k]
  end
  return false
end

return M
