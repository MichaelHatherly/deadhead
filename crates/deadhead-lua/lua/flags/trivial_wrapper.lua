-- trivial_wrapper: unit nodes whose body is one delegating call, an indirection adding no
-- behaviour. Empty for a language with no `call` concept.

local flags = require("deadhead.flags")
local function_body = flags.function_body

local M = { layout = 3 }

-- n read through any node whose one child is named and stands for it alone, such as Go's
-- one-element expression list.
local function unwrapped(t, n)
  local c = t:first_child(n)
  while c ~= nil and t:named(c) and t:next_sibling(c) == nil and not t:is(n, "call") do
    n = c
    c = t:first_child(n)
  end
  return n
end

-- The only named child of n, or nil when it has none or several.
local function only_named(t, n)
  local only, count = nil, 0
  local c = t:first_child(n)
  while c ~= nil do
    if t:named(c) then
      count = count + 1
      only = c
    end
    c = t:next_sibling(c)
  end
  if count == 1 then
    return only
  end
  return nil
end

-- The single call a statement is or directly wraps, or nil: a bare call, or a return or
-- expression statement whose only named child is a call. A return an expression statement
-- wraps, as Rust's `return g(x);` is, is read through. A terminal other than a return, such
-- as `raise E(x)`, `panic(x)` or Bash's `exit`, leaves the block and delegates nothing.
local function single_call(t, stmt)
  local only = only_named(t, stmt)
  local wraps_return = only ~= nil and t:is(only, "return")
  if t:is(stmt, "terminal") and not t:is(stmt, "return") and not wraps_return then
    return nil
  end
  if t:is(stmt, "call") then
    return stmt
  end
  if wraps_return then
    only = only_named(t, only)
  end
  if only == nil then
    return nil
  end
  only = unwrapped(t, only)
  if t:is(only, "call") then
    return only
  end
  return nil
end

-- Whether call n carries control flow, a branch, loop or handler: a block or closure passed
-- to it that does, as `xs.each do ... end` or `forEach((k) => { if ... })` can, is the
-- function's logic rather than a delegation. A conditional value, `g(a || b)` or a ternary,
-- nests nothing and still delegates.
local function carries_control(t, n)
  for i = n + 1, t:subtree_end(n) - 1 do
    if t:is(i, "nesting") then
      return true
    end
  end
  return false
end

-- Whether a statement is one delegating call.
local function delegates(t, stmt)
  local call = single_call(t, stmt)
  return call ~= nil and not carries_control(t, call)
end

-- The body's only statement doing real work, or nil when it has none or several.
local function sole_statement(t, body)
  local only, count = nil, 0
  local c = t:first_child(body)
  while c ~= nil do
    if t:named(c) and not t:is(c, "trivial_body") then
      count = count + 1
      only = c
    end
    c = t:next_sibling(c)
  end
  if count == 1 then
    return only
  end
  return nil
end

-- sole_statement, reading through a body holding only another body, such as Go's statement
-- list in its block. Not recursive: a recursive call aborts the trace.
local function only_statement(t, body)
  local only = sole_statement(t, body)
  if only ~= nil and t:is(only, "body") then
    return sole_statement(t, only)
  end
  return only
end

function M.measure(t)
  local out, k = {}, 0
  if t:tagged_count("call") == 0 then
    return out
  end
  for u = 0, t:unit_count() - 1 do
    local node = t:unit_node(u)
    local b = function_body(t, node)
    local hit = false
    if b ~= nil then
      if t:is(b, "body") then
        local only = only_statement(t, b)
        hit = only ~= nil and delegates(t, only)
      else
        hit = delegates(t, b)
      end
    end
    if hit then
      k = k + 1
      out[k] = node
    end
  end
  return out
end

return M
