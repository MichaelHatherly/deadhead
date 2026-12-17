-- duplicate_branches: conditionals with at least two arms whose bodies are all identical
-- after whitespace is collapsed, so the condition decides nothing. A `switch` is not
-- compared: its arms carry their statements directly, with no body block per arm.

local flags = require("deadhead.flags")
local normalized, spans_differ = flags.normalized, flags.spans_differ

local M = { layout = 3 }

-- The span of a body's statements, from its first named child: a keyword the grammar keeps
-- inside the body, Ruby's `else`, is no part of what the arm does. A body opened by a token,
-- a brace or a keyword, ends at its last named child, so a braced arm and a bare one compare.
local function statements(t, body)
  local from, to = t:range(body)
  local last
  for c in t:named_children(body) do
    if last == nil then
      from = t:range(c)
    end
    last = c
  end
  local opener = t:first_child(body)
  if last ~= nil and not t:named(opener) then
    local _
    _, to = t:range(last)
  end
  return from, to
end

-- The node after `n` in pre-order at `n`'s level: past `n`'s subtree when it is a callable or
-- a nested construct, whose arms are its own.
local function next_at_level(t, n)
  if t:is_function(n) or t:is(n, "nesting") then
    return t:subtree_end(n)
  end
  return n + 1
end

-- Whether a node in `[from, stop)` at the level of `from` carries any of `concepts`.
local function holds(t, from, stop, concepts)
  local n = from
  while n < stop do
    for _, concept in ipairs(concepts) do
      if t:is(n, concept) then
        return true
      end
    end
    n = next_at_level(t, n)
  end
  return false
end

local BODY = { "body" }
local ARMS = { "arm", "default_arm" }

-- Whether every body block belonging to the conditional reads the same, with at least two:
-- the blocks under it and its continuation clauses, in pre-order, but not inside a nested
-- construct or callable. A body that holds the arms, as a Python `match` holds its cases, is
-- read through to them. A chain a grammar nests rather than flattens (`else if` as an `if`
-- inside an `else`) compares only the reachable arms. A flat chain or `case` compares only
-- with a default arm and a body in every arm, the head included, since otherwise some value
-- runs nothing.
-- The first arm is read only once a second arm exists, since most conditionals have one.
local function duplicated(t, conditional)
  local first_from, first_to, first, count = nil, nil, nil, 0
  local guarded, defaulted = false, false
  local stop = t:subtree_end(conditional)
  local n = conditional + 1
  while n < stop do
    local arm = t:is(n, "default_arm") or t:is(n, "arm") or t:is(n, "continuation")
    if arm and not t:is_function(n) and not t:is(n, "nesting") then
      if not holds(t, n, t:subtree_end(n), BODY) or (t:is(n, "continuation") and count == 0) then
        return false
      end
      if t:is(n, "default_arm") then
        defaulted = true
      else
        guarded = true
      end
    end
    if t:is(n, "body") and not holds(t, n + 1, t:subtree_end(n), ARMS) then
      count = count + 1
      local from, to = statements(t, n)
      if count == 1 then
        first_from, first_to = from, to
      else
        if spans_differ(t, first_from, first_to, from, to) then
          return false
        end
        if first == nil then
          first = normalized(t:slice(first_from, first_to))
        end
        if normalized(t:slice(from, to)) ~= first then
          return false
        end
      end
      n = t:subtree_end(n)
    else
      n = next_at_level(t, n)
    end
  end
  return count >= 2 and (defaulted or not guarded)
end

function M.measure(t)
  local out, k = {}, 0
  for i = 0, t:tagged_count("conditional") - 1 do
    local n = t:tagged("conditional", i)
    if duplicated(t, n) then
      k = k + 1
      out[k] = n
    end
  end
  return out
end

return M
