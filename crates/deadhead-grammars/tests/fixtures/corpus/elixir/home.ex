# Home module: three helpers that form one concern, each building on the last. The
# destination an envious unit in another file should move to.
defmodule Fixture.Home do
  def base(x) do
    x + 1
  end

  def scale(x) do
    base(x) * 2
  end

  def shift(x) do
    scale(x) + base(x)
  end
end
