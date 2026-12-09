-- unused_local: local bindings inside a callable whose name nothing in that callable
-- references. The test is by name over the whole unit, not by resolved binding: Julia
-- rebinds an enclosing local from a nested scope, which reads as a fresh definition.
-- Rebindings of one name in one unit are one variable, reported at the first.
-- Underscore-prefixed names opt out, and a top-level binding is `unreferenced`'s question.
-- Empty for a language whose scopes query captures no locals.

local flags = require("deadhead.flags")
local callables, innermost = flags.callables, flags.innermost
local reference_positions, used_within = flags.reference_positions, flags.used_within
local deliberately_unused = flags.deliberately_unused

local M = { layout = 3 }

function M.measure(t)
  local out, k = {}, 0
  local count = t:definition_count()
  if count == 0 then
    return out
  end
  local units = callables(t)
  local uses = reference_positions(t)
  local seen = {}
  for i = 0, count - 1 do
    local d, kind, name = t:definition(i)
    if kind == "local" or kind == "assign" then
      local from, to = t:range(d)
      local ui = innermost(units, from, to)
      if ui ~= nil then
        local names = seen[ui]
        if names == nil then
          names = {}
          seen[ui] = names
        end
        if not deliberately_unused(t, name) and not names[name] then
          names[name] = true
          if not used_within(uses, name, units.from[ui], units.to[ui]) then
            k = k + 1
            out[k] = d
          end
        end
      end
    end
  end
  return out
end

return M
