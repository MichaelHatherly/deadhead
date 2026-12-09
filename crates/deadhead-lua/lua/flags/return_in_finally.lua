-- return_in_finally: return statements inside a finally clause, which discard a pending
-- exception or return value. A return in a callable nested inside the finally belongs to
-- that callable.

local M = { layout = 3 }

function M.measure(t)
  local out, k = {}, 0
  for i = 0, t:tagged_count("return") - 1 do
    local n = t:tagged("return", i)
    local p = t:parent(n)
    while p ~= nil do
      if t:is(p, "finally") then
        k = k + 1
        out[k] = n
        break
      end
      if t:is_function(p) then
        break
      end
      p = t:parent(p)
    end
  end
  return out
end

return M
