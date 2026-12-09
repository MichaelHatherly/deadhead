-- stub_marker: comments carrying a stub marker, `TODO`, `FIXME`, `XXX` or `HACK`, as a
-- whole word in any case.

local flags = require("deadhead.flags")
local word_before, word_at = flags.word_before, flags.word_at

local M = { layout = 3 }

local MARKERS = { "todo", "fixme", "xxx", "hack" }

local function has_marker(text)
  local lower = text:lower()
  for m = 1, #MARKERS do
    local marker = MARKERS[m]
    local from = 1
    while true do
      local i = lower:find(marker, from, true)
      if i == nil then
        break
      end
      if not word_before(text, i) and not word_at(text, i + #marker) then
        return true
      end
      from = i + 1
    end
  end
  return false
end

function M.measure(t)
  local out, k = {}, 0
  for i = 0, t:tagged_count("comment") - 1 do
    local n = t:tagged("comment", i)
    if has_marker(t:text(n)) then
      k = k + 1
      out[k] = n
    end
  end
  return out
end

return M
