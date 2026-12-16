# Scalar-metric smells, each planted well past its band. Three units, under the cohesion
# floor.

defmodule Fixture.Complexity do
  @scale 100

  # deadhead-expect: cyclomatic, cognitive_complexity, function_length, nesting_depth
  def classify(grid, x, y, mode) do
    score =
      if x > 0 do
        if y > 0 do
          case mode do
            1 ->
              if Enum.at(grid, 0) > @scale do
                if Enum.at(grid, 1) > @scale do
                  if Enum.at(grid, 2) > @scale do
                    if Enum.at(grid, 3) > @scale do
                      8
                    else
                      7
                    end
                  else
                    6
                  end
                else
                  5
                end
              else
                cond do
                  Enum.at(grid, 0) < @scale -> 4
                  true -> 3
                end
              end

            2 ->
              2

            3 ->
              1

            _ ->
              0
          end
        else
          cond do
            y < 0 and mode == 1 -> -1
            y < 0 and mode == 2 -> -2
            y < 0 -> -3
            true -> 0
          end
        end
      else
        cond do
          x < 0 and y > 0 and mode == 1 -> -4
          x < 0 and y > 0 and mode == 2 -> -5
          x < 0 and y > 0 and mode == 3 -> -6
          x < 0 and y > 0 -> -7
          x < 0 and y < 0 and mode == 1 -> -8
          x < 0 and y < 0 -> -9
          x < 0 -> -10
          true -> y - mode
        end
      end

    adjusted =
      Enum.reduce(grid, score, fn cell, acc ->
        cond do
          cell > @scale -> acc + 1
          cell < 0 -> acc - 1
          true -> acc
        end
      end)

    cond do
      adjusted > @scale -> rem(adjusted, @scale)
      adjusted < -@scale -> -rem(-adjusted, @scale)
      true -> adjusted
    end
  end

  # deadhead-expect: parameter_count
  def configure(a, b, c, d, e, f, g, h, i) do
    a + b + c + d + e + f + g + h + i + @scale
  end

  # deadhead-expect: boolean_complexity
  def eligible(a, b, c, d) do
    a > 0 and b > 0 and c > 0 and d > 0 and a < @scale and b < @scale and c < @scale
  end
end
