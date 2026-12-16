-- Scalar-metric smells, each planted well past its band. Three units, under the
-- cohesion floor.

local SCALE = 100

-- deadhead-expect: cyclomatic, cognitive_complexity, function_length, nesting_depth
function classify(grid, x, y, mode)
  local score = 0
  if x > 0 then
    if y > 0 then
      if mode == 1 then
        if grid[1] > SCALE then
          if grid[2] > SCALE then
            if grid[3] > SCALE then
              if grid[4] > SCALE then
                score = score + 8
              else
                score = score + 7
              end
            else
              score = score + 6
            end
          else
            score = score + 5
          end
        elseif grid[1] < SCALE then
          score = score + 4
        else
          score = score + 3
        end
      elseif mode == 2 then
        score = score + 2
      elseif mode == 3 then
        score = score + 1
      else
        score = 0
      end
    elseif y < 0 then
      if mode == 1 then
        score = score - 1
      elseif mode == 2 then
        score = score - 2
      else
        score = score - 3
      end
    else
      score = 0
    end
  elseif x < 0 then
    if y > 0 then
      if mode == 1 then
        score = score - 4
      elseif mode == 2 then
        score = score - 5
      elseif mode == 3 then
        score = score - 6
      else
        score = score - 7
      end
    elseif y < 0 then
      if mode == 1 then
        score = score - 8
      else
        score = score - 9
      end
    else
      score = score - 10
    end
  else
    score = score + y
    score = score - mode
  end
  local k = 1
  while k <= #grid do
    if grid[k] > SCALE then
      score = score + 1
    elseif grid[k] < 0 then
      score = score - 1
    end
    k = k + 1
  end
  while score > SCALE do
    score = score - SCALE
  end
  while score < -SCALE do
    score = score + SCALE
  end
  return score
end

-- deadhead-expect: parameter_count
function configure(a, b, c, d, e, f, g, h, i)
  return a + b + c + d + e + f + g + h + i + SCALE
end

-- deadhead-expect: boolean_complexity
function eligible(a, b, c, d)
  return a > 0 and b > 0 and c > 0 and d > 0 and a < SCALE and b < SCALE and c < SCALE
end
