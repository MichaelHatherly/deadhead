-- Presence flags Lua supports: a stub marker. Lua has no exception syntax, so the
-- handler and finally flags do not apply. One unit, under the cohesion floor.

function load_config(path)
  -- deadhead-expect: stub_marker
  -- TODO: validate the parsed config before returning
  return read_file(path)
end
