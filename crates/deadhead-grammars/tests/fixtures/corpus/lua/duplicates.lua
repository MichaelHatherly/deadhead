-- An exact clone pair: identical up to renamed identifiers, above the clone size
-- floor.

-- deadhead-expect: duplicate
function total_price(items, tax)
  local subtotal = 0
  local i = 1
  while i <= #items do
    subtotal = subtotal + items[i]
    i = i + 1
  end
  local grand = subtotal + subtotal * tax
  local rounded = round_value(grand)
  return rounded
end

-- deadhead-expect: duplicate
function final_amount(rows, rate)
  local accum = 0
  local i = 1
  while i <= #rows do
    accum = accum + rows[i]
    i = i + 1
  end
  local whole = accum + accum * rate
  local snapped = round_value(whole)
  return snapped
end
