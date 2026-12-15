-- A near-miss pair: the same flat sequence bar one extra statement, clearing the
-- similarity threshold without being exact.

-- deadhead-expect: near_duplicate
function render_left(node, depth)
  local pad = string.rep("  ", depth)
  local head = pad .. node.name
  local body = pad .. node.summary
  local foot = pad .. node.footer
  local size = #head + #body
  local parts = { head, body, foot }
  local count = #parts
  return table.concat(parts, "\n")
end

-- deadhead-expect: near_duplicate
function render_right(node, depth)
  local pad = string.rep("  ", depth)
  local head = pad .. node.name
  local body = pad .. node.summary
  local foot = pad .. node.footer
  local size = #head + #body
  local parts = { head, body, foot }
  local count = #parts
  reverse(parts)
  return table.concat(parts, "\n")
end
