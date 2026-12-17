-- unused_parameter: parameter names nothing in their callable references. A same-named
-- reference anywhere in the unit is a use, inside a nested callable too. Underscore-prefixed
-- names opt out, and so does a method's receiver, which the call binds. A callable holding a
-- call that forwards every argument (`forwards_parameters`, Ruby's bare `super`) uses them
-- all. Only the unit's own signature holds its parameters, so a name in a function type or in
-- a closure that is not a unit is never reported. A parameter whose declaration initializes a
-- field is used by existing. A bodyless or empty callable keeps its parameters: they are its
-- signature, or empty_body already reports it. A name two parameters of one callable share is
-- used: Elixir's `f(x, x)` matches only equal arguments, and other languages reject the
-- repeat. A list holding a parse error is not judged, since a macro standing in for a
-- qualifier parses as the name, nor is the list of a callable error recovery cut short; the
-- report lists those lists. Empty for a language without `parameter_name` or without a scopes
-- query, whose references are the uses.

local flags = require("deadhead.flags")
local callables, innermost = flags.callables, flags.innermost
local reference_positions, used_within = flags.reference_positions, flags.used_within
local function_body, empty_body = flags.function_body, flags.empty_body
local deliberately_unused, own_parameter = flags.deliberately_unused, flags.own_parameter

local M = { layout = 3 }

-- Whether a parameter list or callable lies between `n` and the `list` holding it. A list of
-- `list`'s kind counts untagged too, as a C++ lambda's does.
local function nested_in(t, n, list)
  local kind = t:kind(list)
  local at = t:parent(n)
  while at ~= list do
    if t:is(at, "parameter") or t:kind(at) == kind or t:is_function(at) then
      return true
    end
    at = t:parent(at)
  end
  return false
end

-- Whether the parameter list around `p` holds an ERROR node of its own, outside any nested
-- parameter list or callable, or belongs to callable `ui` of `units` that error recovery cut
-- short: preprocessor branches split its source, so its body may run on past the cut. A cut
-- list is unjudged only when it declares a name, which the list around `p` always does.
local function in_broken_list(t, p, units, ui)
  local _, node_to = t:range(units.nodes[ui])
  if units.to[ui] < node_to then
    return true
  end
  local at = t:parent(p)
  while at ~= nil and not t:is(at, "parameter") do
    at = t:parent(at)
  end
  if at == nil then
    return false
  end
  for c in t:descendants(at) do
    if t:kind(c) == "ERROR" and not nested_in(t, c, at) then
      return true
    end
  end
  return false
end

-- Whether `n`, directly under the call `call`, is that call's callee: the call names no
-- other `@callee`, as `super.merge(...)` names `merge` and leaves `super` its receiver.
local function calls_through(t, n, call)
  for c in t:children(call) do
    if c ~= n and t:is(c, "callee") then
      return false
    end
  end
  return true
end

-- The callables holding a call that forwards every argument, as a set of unit indexes. A
-- forwarding node that is a call's callee leaves the call to decide.
local function forwarding(t, units)
  local out = {}
  for i = 0, t:tagged_count("forwards_parameters") - 1 do
    local n = t:tagged("forwards_parameters", i)
    local parent = t:parent(n)
    local ui = innermost(units, t:range(n))
    if ui ~= nil and not (parent ~= nil and t:is(parent, "call") and calls_through(t, n, parent)) then
      out[ui] = true
    end
  end
  return out
end

-- How many own parameters of each callable carry each name, by unit index then name id.
local function name_counts(t, units, count)
  local by = {}
  for i = 0, count - 1 do
    local p = t:tagged("parameter_name", i)
    local ui = innermost(units, t:range(p))
    if ui ~= nil and own_parameter(t, p, units.nodes[ui]) then
      local names = by[ui] or {}
      local name = t:node_name(p)
      names[name] = (names[name] or 0) + 1
      by[ui] = names
    end
  end
  return by
end

function M.measure(t)
  local out, k = {}, 0
  local count = t:tagged_count("parameter_name")
  if count == 0 or t:reference_count() == 0 then
    return out
  end
  local units = callables(t)
  local uses = reference_positions(t)
  local forwards = forwarding(t, units)
  local named = name_counts(t, units, count)
  for i = 0, count - 1 do
    local p = t:tagged("parameter_name", i)
    local from, to = t:range(p)
    local ui = innermost(units, from, to)
    if ui ~= nil and not forwards[ui] then
      local node = units.nodes[ui]
      local parent = t:parent(p)
      if own_parameter(t, p, node)
        and not (parent ~= nil and t:is(parent, "init"))
        and function_body(t, node) ~= nil
        and not empty_body(t, node)
        and not in_broken_list(t, p, units, ui)
      then
        local name = t:node_name(p)
        if not deliberately_unused(t, name) and named[ui][name] == 1
          and not used_within(uses, name, units.from[ui], units.to[ui])
        then
          k = k + 1
          out[k] = p
        end
      end
    end
  end
  return out
end

return M
