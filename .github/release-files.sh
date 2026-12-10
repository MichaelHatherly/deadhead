#!/usr/bin/env bash
# Usage: release-files.sh VERSION ARCHIVE_DIR OUT_DIR
# Writes a .sha256 beside each archive and a sha256.sum over all of them, then the release
# title and notes, taken from VERSION's section of CHANGELOG.md, into OUT_DIR.
set -euo pipefail
version=$1 archives=$2 out=$3

(
  cd "$archives"
  files=(deadhead-*.tar.xz deadhead-*.zip)
  for f in "${files[@]}"; do sha256sum --binary "$f" > "$f.sha256"; done
  sha256sum "${files[@]}" > sha256.sum
)

heading="## [$version]"
section=$(awk -v h="$heading" '
  index($0, h) == 1 { found = 1; next }
  found && /^## / { exit }
  found { print }
' CHANGELOG.md)
if [ -z "$(printf '%s' "$section" | tr -d '[:space:]')" ]; then
  echo "CHANGELOG.md has no $heading section" >&2
  exit 1
fi

grep -m1 -F "$heading" CHANGELOG.md | sed 's/^## \[\(.*\)\]/\1/' | tr -d '\n' > "$out/title.txt"
{
  # shellcheck disable=SC2016 # the backticks are Markdown
  printf '## Install deadhead %s\n\n```sh\nuv tool install deadhead\n```\n\nor download an archive below.\n' "$version"
  printf '%s\n' "$section"
} > "$out/notes.md"
