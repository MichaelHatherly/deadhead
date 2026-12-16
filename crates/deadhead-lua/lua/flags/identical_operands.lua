-- identical_operands: binary expressions whose two operands are identical after whitespace
-- is collapsed, like `x == x` or `a && a`, almost always a mistake. Operators where equal
-- operands are ordinary are left alone. A chained comparison (`a == b == c`) has three
-- operands, never two, so it never matches.

local flags = require("deadhead.flags")
local normalized_text, ends_differ = flags.normalized_text, flags.ends_differ

local M = { layout = 3 }

-- Operators where two equal operands are ordinary, not a mistake: doubling (`x + x`, Lua's
-- `s .. s`, Elixir's `s <> s` and `l ++ l`), scaling (`x * x`, `x ^ x` as a power), shifts,
-- the `x != x` NaN check (Lua's `~=`), `x / x`, `x // x`, `x - x` and Elixir's `l -- l`
-- NaN, identity or zero construction, `x ^ x` as a zeroing xor, and `=>` pair
-- construction, where an identity entry is a canonicalisation table.
local IDEMPOTENT = {
  ["+"] = true, ["*"] = true, ["**"] = true, ["^"] = true, ["<<"] = true, [">>"] = true,
  ["/"] = true, ["//"] = true, ["-"] = true, [".."] = true, ["<>"] = true, ["++"] = true,
  ["--"] = true, ["!="] = true, ["!=="] = true, ["~="] = true, ["=>"] = true,
}

local function identical(t, n)
  -- Julia carries the operator as a named child; leaving tagged operators out leaves the
  -- operands.
  local left, right, count = nil, nil, 0
  local c = t:first_child(n)
  while c ~= nil do
    if t:named(c) and not t:is(c, "operator") then
      count = count + 1
      if count == 1 then
        left = c
      else
        right = c
      end
    end
    c = t:next_sibling(c)
  end
  if count ~= 2 or ends_differ(t, left, right) then
    return false
  end
  local operand = normalized_text(t, left)
  if operand ~= normalized_text(t, right) or IDEMPOTENT[operand] then
    return false
  end
  -- The operands read the same as each other, so only the remaining children need reading.
  c = t:first_child(n)
  while c ~= nil do
    if c ~= left and c ~= right and IDEMPOTENT[normalized_text(t, c)] then
      return false
    end
    c = t:next_sibling(c)
  end
  return true
end

function M.measure(t)
  local out, k = {}, 0
  for i = 0, t:tagged_count("binary_expr") - 1 do
    local n = t:tagged("binary_expr", i)
    if identical(t, n) then
      k = k + 1
      out[k] = n
    end
  end
  return out
end

return M
