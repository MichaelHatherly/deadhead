-- Six unrelated helpers that share no file-local binding and never call one another,
-- so the file splits into six independent concerns. Each has a distinct body shape.

-- deadhead-expect-file: low_cohesion
function celsius_to_fahrenheit(c)
  return c * 9 / 5 + 32
end

function is_weekend(day)
  return day == 6 or day == 7
end

function canonical(text)
  return to_lower(trim(text))
end

function label(n)
  if n == 0 then
    return "zero"
  end
  return "other"
end

function checksum(xs, n)
  local total = 0
  local i = 1
  while i <= n do
    total = total + xs[i]
    i = i + 1
  end
  return total
end

function byte_count(s)
  return string_length(s) + 1
end
