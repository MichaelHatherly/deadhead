-- unreachable_after_jump: statements following an unconditional terminator (`return`,
-- `break`, `throw`) in the same block, which can never run. A jump target, a label a `goto`
-- lands on, makes the code after it reachable again; a label that can also name a loop
-- does so only when a `goto` in its callable names it. A jump under a conditional attribute
-- may be compiled out, so it ends nothing. A conditional-compilation block is
-- read through: its directives run nothing, and the code inside is dead whenever compiled.
-- A switch arm holds its statements without a body node and is read the same way, except
-- that a jump closing the arm right after a jump runs nothing and is no finding. One per
-- block or arm, the first dead statement.

local flags = require("deadhead.flags")

local M = { layout = 3 }

-- Whether the named sibling before c, comments aside, is a conditional attribute.
local function compiled_conditionally(t, c)
  local prev = nil
  local s = t:first_child(t:parent(c))
  while s ~= c do
    if t:named(s) and not t:is(s, "comment") then
      prev = s
    end
    s = t:next_sibling(s)
  end
  return prev ~= nil and t:is(prev, "conditional_attribute")
end

local function terminal(t, c)
  return t:named(c) and t:is(c, "terminal") and not t:is(c, "comment")
    and not compiled_conditionally(t, c)
end

local function statement(t, c)
  return t:named(c) and not t:is(c, "comment") and not t:is(c, "trivial_body")
end

-- The first statement from c on through its later siblings, reading into each
-- conditional block on the way, and the sibling of c holding it; nil when none follows.
local function first_statement(t, c)
  while c ~= nil do
    if t:is(c, "conditional_block") then
      local inner = first_statement(t, t:first_child(c))
      if inner ~= nil then
        return inner, c
      end
    elseif statement(t, c) then
      return c, c
    end
    c = t:next_sibling(c)
  end
  return nil, nil
end

-- Whether a `goto` in the callable holding node n names the label `name`.
local function goto_names(t, n, name)
  local spans = flags.callables(t)
  local lo, hi = t:range(n)
  local at = flags.innermost(spans, lo, hi)
  if at == nil then
    return false
  end
  local from, to = spans.from[at], spans.to[at]
  local text = t:text(name)
  for i = 0, t:tagged_count("goto") - 1 do
    local g = t:tagged("goto", i)
    local g_from, g_to = t:range(g)
    if from <= g_from and g_to <= to and t:text(g) == text then
      return true
    end
  end
  return false
end

-- Whether code can land on statement n: it is a jump target, or a label a `goto` names.
local function landed_on(t, n)
  if t:is(n, "jump_target") then
    return true
  end
  local c = t:first_child(n)
  while c ~= nil and not t:named(c) do
    c = t:next_sibling(c)
  end
  return c ~= nil and t:is(c, "label") and goto_names(t, n, c)
end

-- Whether dead, in a switch arm, is a jump that closes it: `return x; break;` is the C
-- idiom, and a second jump out of an arm runs nothing the first did not.
local function closing_jump(t, dead, holder)
  return terminal(t, dead) and first_statement(t, t:next_sibling(holder)) == nil
end

-- The first dead statement in the run of block's children, or nil. In a switch arm a jump
-- closing it after a jump is no finding.
local function dead_in(t, block, arm)
  local c = t:first_child(block)
  while c ~= nil do
    while c ~= nil and not terminal(t, c) do
      c = t:next_sibling(c)
    end
    if c ~= nil then
      c = t:next_sibling(c)
    end
    local dead, holder = first_statement(t, c)
    if dead ~= nil and not landed_on(t, dead) then
      if arm and closing_jump(t, dead, holder) then
        return nil
      end
      return dead
    end
    c = holder
  end
  return nil
end

function M.measure(t)
  local out, k = {}, 0
  for _, concept in ipairs({ "body", "statements" }) do
    for i = 0, t:tagged_count(concept) - 1 do
      local dead = dead_in(t, t:tagged(concept, i), concept == "statements")
      if dead ~= nil then
        k = k + 1
        out[k] = dead
      end
    end
  end
  return out
end

return M
