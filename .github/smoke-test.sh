#!/bin/sh
# Usage: smoke-test.sh COMMAND...
# Runs `COMMAND check` over a fixture that one Rust rule and one Lua rule report, and fails
# unless both do, so a binary whose LuaJIT is broken fails here.
set -eu

fixture=smoke-fixture
mkdir -p "$fixture"
cat > "$fixture/m.py" <<'EOF'
def _dead():
    return 1


def used(x):
    return 2


print(used(3))
EOF

output=$("$@" check --no-cache --all "$fixture")
printf '%s\n' "$output"
for rule in unreferenced unused_parameter; do
  if ! printf '%s\n' "$output" | grep -q "$rule"; then
    echo "::error::$rule reported nothing"
    exit 1
  fi
done
