-- duplicate_branches: conditionals with at least two arms whose bodies are all identical
-- after whitespace is collapsed, so the condition decides nothing. A `switch` is not
-- compared: its arms carry their statements directly, with no body block per arm.

local flags = require("deadhead.flags")
local normalized, spans_differ = flags.normalized, flags.spans_differ

local M = { layout = 3 }

-- The span of a body's statements, from its first named child to its end: a keyword the
-- grammar keeps inside the body, Ruby's `else`, is no part of what the arm does.
local function statements(t, body)
  local from, to = t:range(body)
  for c in t:named_children(body) do
    from = t:range(c)
    break
  end
  return from, to
end

-- Whether every body block belonging to the conditional reads the same, with at least two:
-- the blocks under it and its continuation clauses, in pre-order, but not inside a nested
-- construct or callable. A chain a grammar nests rather than flattens (`else if` as an `if`
-- inside an `else`) compares only the reachable arms.
-- The first arm is read only once a second arm exists, since most conditionals have one.
local function duplicated(t, conditional)
  local first_from, first_to, first, count = nil, nil, nil, 0
  local stop = t:subtree_end(conditional)
  local n = conditional + 1
  while n < stop do
    if t:is(n, "body") then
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
    elseif t:is_function(n) or t:is(n, "nesting") then
      n = t:subtree_end(n)
    else
      n = n + 1
    end
  end
  return count >= 2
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
