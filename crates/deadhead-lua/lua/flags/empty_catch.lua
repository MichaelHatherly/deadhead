-- empty_catch: exception-handling clauses with an empty or absent body, which swallow errors.
-- A comment saying why explains the clause.

local flags = require("deadhead.flags")
local first_child_in, nontrivial_count, commented, remark =
  flags.first_child_in, flags.nontrivial_count, flags.commented, flags.remark

local M = { layout = 3 }

-- Whether a comment explains handler n: one inside it, or one after it before the next
-- clause of its construct, where Julia leaves the comment under a bodyless `catch`.
local function explained(t, n)
  if commented(t, n) then
    return true
  end
  local s = t:next_sibling(n)
  while s ~= nil and not (t:named(s) and not t:is(s, "comment")) do
    if remark(t, s) then
      return true
    end
    s = t:next_sibling(s)
  end
  return false
end

function M.measure(t)
  local out, k = {}, 0
  for i = 0, t:tagged_count("catch") - 1 do
    local n = t:tagged("catch", i)
    local body = first_child_in(t, n, "body")
    if (body == nil or nontrivial_count(t, body) == 0) and not explained(t, n) then
      k = k + 1
      out[k] = n
    end
  end
  return out
end

return M
