-- Cohesive: each function calls the next, so the file is one connected component.

local LO = 0.0
local HI = 1.0

local function clampv(x, lo, hi)
  if x < lo then
    return lo
  end
  if x > hi then
    return hi
  end
  return x
end

local function normalize(x)
  return clampv(x, LO, HI)
end

local function scale(x, k)
  return normalize(x) * k
end

local function accumulate(xs)
  local total = 0.0
  for _, x in ipairs(xs) do
    total = total + scale(x, 2)
  end
  return total
end

return { accumulate = accumulate }
