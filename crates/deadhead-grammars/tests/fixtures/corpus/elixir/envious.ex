# `combine` uses only Home's functions and none of its own module's, so its whole coupling
# lands in home.ex: feature envy. It belongs there, where its neighbourhood lives.
defmodule Fixture.Envious do
  alias Fixture.Home

  # deadhead-expect: misplaced
  def combine(x) do
    Home.base(x) + Home.scale(x) + Home.shift(x)
  end
end
