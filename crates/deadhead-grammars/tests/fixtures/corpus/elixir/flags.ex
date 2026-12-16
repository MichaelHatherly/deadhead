# Presence flags Elixir supports: a stub marker and a swallowed error. Elixir has no
# `return`, so no unit plants one in an `after` clause. Two units, under the cohesion floor.

defmodule Fixture.Flags do
  @retries 3

  def load_config(path) do
    # deadhead-expect: stub_marker
    # TODO: validate the parsed config before returning
    read_file(path)
  end

  def fetch(url) do
    try do
      request(url, @retries)
    rescue
      # deadhead-expect: empty_catch, swallowed_handler
      _ -> nil
    end
  end
end
