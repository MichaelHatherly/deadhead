# Redundant-logic flags: a self comparison, an if whose arms are identical and an empty
# body. Three units, under the cohesion floor.

defmodule Fixture.Redundant do
  @floor 0

  def valid?(x) do
    # deadhead-expect: identical_operands
    x == x
  end

  def pick(flag, a, b) do
    # deadhead-expect: duplicate_branches
    if flag > @floor, do: a + b, else: a + b
  end

  # deadhead-expect: empty_body
  def reset(state) do
  end
end
