# Cohesive: each function calls the next, so the module is one connected component.
defmodule Fixture.Clean do
  @lo 0.0
  @hi 1.0

  def clampv(x, lo, hi) do
    cond do
      x < lo -> lo
      x > hi -> hi
      true -> x
    end
  end

  def normalize(x) do
    clampv(x, @lo, @hi)
  end

  def scale(x, k) do
    normalize(x) * k
  end

  def accumulate(xs) do
    Enum.reduce(xs, 0.0, fn x, total -> total + scale(x, 2) end)
  end
end
