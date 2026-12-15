-- Home module: three helpers that form one concern, each building on the last. The
-- destination an envious unit in another file should move to.
local M = {}

function M.base(x)
  return x + 1
end

function M.scale(x)
  return M.base(x) * 2
end

function M.shift(x)
  return M.scale(x) + M.base(x)
end

return M
