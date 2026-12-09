-- empty_body: unit nodes with no body, or a body that does no real work; see
-- deadhead.flags.empty_body. Every unit is asked, top-level code by its first node.

local flags = require("deadhead.flags")
local empty_body = flags.empty_body

local M = { layout = 3 }

function M.measure(t)
  local out, k = {}, 0
  for u = 0, t:unit_count() - 1 do
    local node = t:unit_node(u)
    if empty_body(t, node) then
      k = k + 1
      out[k] = node
    end
  end
  return out
end

return M
