-- `combine` uses only home's functions and none of its own file's, so its whole
-- coupling lands in home: feature envy. It belongs in home.lua, where its neighbourhood
-- lives.
local home = require("home")

-- deadhead-expect: misplaced
function combine(x)
  return home.base(x) + home.scale(x) + home.shift(x)
end
