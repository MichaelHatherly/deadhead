# A near-miss pair: the same flat sequence bar one extra statement, clearing the similarity
# threshold without being exact.

defmodule Fixture.NearMiss do
  # deadhead-expect: near_duplicate
  def render_left(node, depth) do
    pad = String.duplicate("  ", depth)
    head = pad <> node.name
    body = pad <> node.summary
    foot = pad <> node.footer
    size = String.length(head) + String.length(body)
    parts = [head, body, foot, Integer.to_string(size)]
    count = length(parts)
    Enum.join(parts, "\n") <> Integer.to_string(count)
  end

  # deadhead-expect: near_duplicate
  def render_right(node, depth) do
    pad = String.duplicate("  ", depth)
    head = pad <> node.name
    body = pad <> node.summary
    foot = pad <> node.footer
    size = String.length(head) + String.length(body)
    parts = [head, body, foot, Integer.to_string(size)]
    count = length(parts)
    parts = Enum.reverse(parts)
    Enum.join(parts, "\n") <> Integer.to_string(count)
  end
end
