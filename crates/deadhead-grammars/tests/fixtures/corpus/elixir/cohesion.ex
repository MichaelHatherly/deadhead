# Six unrelated helpers that share no module-local binding and never call one another, so
# the module splits into six independent concerns. Each has a distinct body shape.

# deadhead-expect-file: low_cohesion
defmodule Fixture.Cohesion do
  def celsius_to_fahrenheit(c) do
    c * 9 / 5 + 32
  end

  def weekend?(day) do
    day == 6 or day == 7
  end

  def canonical(text) do
    to_lower(trim(text))
  end

  def label(n) do
    if n == 0 do
      "zero"
    else
      "other"
    end
  end

  def checksum(xs, n) do
    for x <- Enum.take(xs, n), reduce: 0 do
      total -> total + x
    end
  end

  def byte_count(s) do
    string_length(s) + 1
  end
end
