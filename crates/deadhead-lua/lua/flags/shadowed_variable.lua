-- shadowed_variable: fresh local bindings whose name an enclosing scope already binds,
-- hiding the outer variable. Only a fresh-binding form (`local`) shadows: a Julia assignment
-- in a nested scope rebinds the enclosing local. A parameter is an outer binding too: a local
-- in a scope nested inside its callable's body hides it, while one in the body itself
-- rebinds it, and a nested callable's own parameter of that name is no local at all. An
-- outer name hides only once bound: a `let` in its own initializer, or before it, shadows
-- nothing. Nor does an outer variable declared after the inner one in the same function,
-- unassigned wherever the inner one is: a JavaScript `const` binds throughout its block but
-- reads nothing before its declaration. A closure may run after the outer declaration, and a
-- function declared later is callable before it, so both still hide.
-- A JavaScript `var` is held by its function, past the blocks around it. A name the function
-- declares bound outside it (`outer_name`, Python's `global` and `nonlocal`) is rebound, not
-- hidden. Underscore-prefixed names opt out.

local flags = require("deadhead.flags")
local deliberately_unused, own_parameter = flags.deliberately_unused, flags.own_parameter
local callables, innermost, function_body = flags.callables, flags.innermost, flags.function_body

local M = { layout = 3 }

-- The nearest function around node n, or nil at the top level.
local function enclosing_function(t, n)
  local p = t:parent(n)
  while p ~= nil and not t:is_function(p) do
    p = t:parent(p)
  end
  return p
end

-- The parameter name ids of each callable node, as a set per node.
local function parameters(t)
  local units = callables(t)
  local by = {}
  for i = 0, t:tagged_count("parameter_name") - 1 do
    local p = t:tagged("parameter_name", i)
    local ui = innermost(units, t:range(p))
    if ui ~= nil then
      local node = units.nodes[ui]
      if own_parameter(t, p, node) then
        local names = by[node] or {}
        names[t:node_name(p)] = true
        by[node] = names
      end
    end
  end
  return by
end

-- The names each function node declares bound outside it, as a set per node.
local function outer_names(t)
  local by = {}
  for i = 0, t:tagged_count("outer_name") - 1 do
    local n = t:tagged("outer_name", i)
    local fn = enclosing_function(t, n)
    if fn ~= nil then
      local names = by[fn] or {}
      names[t:node_name(n)] = true
      by[fn] = names
    end
  end
  return by
end

-- Whether scope owner lies inside callable fn deeper than its body: neither fn's own scope
-- nor its body block, nor a scope around fn when fn has none.
local function below_body(t, fn, owner)
  local from, to = t:scope_range(owner)
  local fn_from, fn_to = t:range(fn)
  if from < fn_from or to > fn_to or (from == fn_from and to == fn_to) then
    return false
  end
  local body = function_body(t, fn)
  if body == nil then
    return true
  end
  local body_from, body_to = t:range(body)
  return from ~= body_from or to ~= body_to
end

-- Whether local d, named id and held by scope owner, hides a parameter of a callable around
-- it: an outer callable's from inside a nested one, or its own callable's from a scope
-- nested in the body. The nearest callable naming id decides.
local function hides_parameter(t, params, d, id, owner)
  local fn = enclosing_function(t, d)
  local own = true
  while fn ~= nil do
    local names = params[fn]
    if names ~= nil and names[id] then
      return not own or below_body(t, fn, owner)
    end
    own = false
    fn = enclosing_function(t, fn)
  end
  return false
end

function M.measure(t)
  local out, k = {}, 0
  local params = parameters(t)
  local declared_outer = outer_names(t)
  local is_variable = {}
  for i = 0, t:definition_count() - 1 do
    local d, kind = t:definition(i)
    is_variable[d] = kind == "local" or kind == "assign"
  end
  for i = 0, t:definition_count() - 1 do
    local d, kind, id = t:definition(i)
    if kind == "local" then
      local rebound = declared_outer[enclosing_function(t, d)]
      if not deliberately_unused(t, id) and not (rebound ~= nil and rebound[id]) then
        local from, to = t:range(d)
        -- The scope holding the definition: the innermost around it, or for a `var` the
        -- function past its blocks. Rebinding within one scope is one variable; only the
        -- first can shadow, and a later one is held by no scope.
        local owner = t:innermost_scope(from, to)
        while owner ~= nil and t:scope_definition(owner, id) ~= d do
          owner = t:scope_parent(owner)
        end
        if owner ~= nil and hides_parameter(t, params, d, id, owner) then
          k = k + 1
          out[k] = d
        elseif owner ~= nil then
          local outer = t:scope_parent(owner)
          while outer ~= nil do
            local hidden = t:scope_definition(outer, id, from)
            local unassigned = hidden ~= nil and is_variable[hidden] and t:range(hidden) > from
              and enclosing_function(t, hidden) == enclosing_function(t, d)
            if hidden ~= nil and not unassigned then
              k = k + 1
              out[k] = d
              break
            end
            outer = t:scope_parent(outer)
          end
        end
      end
    end
  end
  return out
end

return M
