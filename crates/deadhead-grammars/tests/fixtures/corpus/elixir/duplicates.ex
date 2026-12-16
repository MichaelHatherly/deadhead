# An exact clone pair: identical up to renamed identifiers, above the clone size floor.

defmodule Fixture.Duplicates do
  # deadhead-expect: duplicate
  def total_price(items, tax) do
    subtotal = Enum.reduce(items, 0, fn item, acc -> acc + item end)
    grand = subtotal + subtotal * tax
    rounded = round_value(grand)
    capped = min(rounded, length(items) * 100)
    {capped, rounded}
  end

  # deadhead-expect: duplicate
  def final_amount(rows, rate) do
    accum = Enum.reduce(rows, 0, fn row, sum -> sum + row end)
    whole = accum + accum * rate
    snapped = round_value(whole)
    limited = min(snapped, length(rows) * 100)
    {limited, snapped}
  end
end
