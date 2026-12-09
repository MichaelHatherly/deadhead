# How to compare against a library

This guide points deadhead at a dependency's source, so a scan reports where your code repeats
what the dependency already provides. [Duplication against a
library](../explanation/libraries.md) explains what the two passes read and why only one of
them gates.

## Scan against a library once

Pass the library's source directory with `--library`, as `NAME=PATH` or a bare `PATH`. A bare
path takes its directory's name:

```console,excerpt
$ deadhead check --library money=examples/library examples/clones
examples/clones/invoices.py:1  invoice_total  [money.total_with_tax public, money.py:1]  library_duplicate 100 (high)
examples/clones/invoices.py:14  parse_invoice_header  [money.parse_header public, money.py:14]  library_duplicate 56 (warn)
examples/clones/invoices.py:23  retry_fetch  [money.get_json public, money.py:23]  library_near_duplicate 91 (warn)
```

```console,excerpt
$ deadhead check --library examples/library examples/clones
examples/clones/invoices.py:1  invoice_total  [library.total_with_tax public, money.py:1]  library_duplicate 100 (high)
```

`--library` is repeatable, and the value splits at its first `=`, so a Windows path keeps its
drive letter. deadhead rejects a path that is not a directory, and warns on stderr when a
directory holds no file in a language the scan reads: an empty directory, a library in
another language, or one whose `ignore` patterns drop every file. A library file the scan
also reads as part of your corpus is left out of the index, so no function matches itself,
and a library holding nothing else warns too. Neither pass can report against such a library. With no library given, neither pass runs and the scan costs nothing
extra.

## Declare libraries in the config

Name each library in `.deadhead.toml`, so every scan and every developer reads the same set:

```toml,file=.deadhead.toml
[libraries.money]
path   = "examples/libr*"
ignore = ["test_*.py"]

[clones]
library_gate_coverage = 60

[rules]
library_near_duplicate = false
```

```console,excerpt
$ deadhead check examples/clones
examples/clones/invoices.py:1  invoice_total  [money.total_with_tax public, money.py:1]  library_duplicate 100 (high)
examples/clones/invoices.py:14  parse_invoice_header  [money.parse_header public, money.py:14]  library_duplicate 56 (warn)
```

A table takes `path` or `paths`, and at least one is required. A relative path resolves
against the config file's directory, and `~` expands to your home directory. A `*` in a path
component matches as a glob, which keeps a path such as `~/.julia/packages/IterTools/*/src`
working across a version bump. deadhead refuses `**`, since a recursive glob over a package depot
indexes gigabytes by accident. `ignore` takes gitignore-style patterns for files inside the
library to skip, such as its tests.

deadhead rejects a path that matches no directory, where an unknown key only warns. A library
resolving to nothing would turn its gate off without a word, and the passes exist to prevent
that silence. `--library` adds to the libraries the config declares.

The thresholds live in `[clones]`:

| Key | Default | Effect |
| --- | --- | --- |
| `library_threshold` | `0.9` | the near pass's similarity cutoff |
| `library_gate_coverage` | `50` | the coverage a public whole-function match needs to reach `high` |
| `library_anchor_grain` | `false` | also compare the blocks inside functions in the near pass |

Both passes run once a library is configured. Switch either off under `[rules]`, as the
example does for the near pass.

## Generate the list in CI

Which directories hold your direct dependencies' source is a question for your package
manager, so generate the `--library` flags in the workflow. For a Julia project:

```yaml
- name: Resolve dependency sources
  run: |
    julia --project=. -e '
      using Pkg
      open("deadhead-libs.txt", "w") do io
          for (_, p) in Pkg.dependencies()
              p.is_direct_dep || continue
              src = joinpath(p.source, "src")
              isdir(src) && println(io, "--library=", p.name, "=", src)
          end
      end'

- name: deadhead
  run: |
    mapfile -t LIBS < deadhead-libs.txt
    deadhead check --check --format github "${LIBS[@]}" src
```

Read the file with `mapfile` and expand it quoted. A depot path holding a space would split
under `$(cat deadhead-libs.txt)` into flags naming nothing, and the scan would stop with an
error.

List direct dependencies only. A match against a transitive dependency names a function your
project cannot import without adding a dependency, which is a much weaker finding.

## Gate on what a change adds

Turning the passes on in an existing project will report findings. Gate on the ones a change
introduces, as for every other rule:

```console,excerpt
$ deadhead check --check --since origin/main examples/clones
No findings.
```

The ratchet key mentions no library. Upgrading a dependency never re-reports an unchanged
finding. When an upgrade adds a function you already wrote, the match reports as new, since you
could now import it. deadhead scores the base revision against the libraries as they are on disk now, so
the comparison measures your change alone. [How to gate CI on deadhead](gating.md) sets up the
gate.

## Keep the reference cache warm

deadhead caches each library's parsed index on disk, since indexing the libraries costs the
most in a scan that reads them. The entries live in `deadhead/references` under the user cache
directory:

| Platform | Directory |
| --- | --- |
| macOS | `~/Library/Caches/deadhead/references` |
| Linux and others | `$XDG_CACHE_HOME/deadhead/references`, or `~/.cache/deadhead/references` |
| Windows | `%LOCALAPPDATA%\deadhead\references` |

Set `DEADHEAD_CACHE_DIR` to keep them elsewhere, for instance in a directory a CI cache step
restores. deadhead then writes the entries into that directory itself and the file digests into
its `digests` subdirectory. Point it at a directory deadhead owns: the sweep deletes only files
named like its own hex digests, but it does delete them.

An entry's name hashes everything its index read, so a change to any of these writes a new
entry:

- the index format and the deadhead version;
- `min_size`, the anchor grain and the library's name;
- the name and query text of each language the library holds;
- each indexed file's path, size and modification time.

deadhead deletes an entry no scan has used for a week. The sweep runs when a scan writes a new
entry, at most once a day. A dependency upgrade writes a new entry beside the old one, and the
sweep collects the old one later. An entry deadhead cannot read is a miss, and the scan
rebuilds it. `deadhead cache clear` empties the digest cache and leaves the references alone;
delete the `references` directory to clear them.

## When a finding is wrong

Accept it with a suppression on the line, which keeps the finding counted and visible. The
directive takes the same form as for `duplicate`:

```python
# deadhead-ignore: library_duplicate -- the licence forbids taking the dependency
def chunk_by(xs, n):
    ...
```

The cases that come up:

- Interface boilerplate. Two packages implement one protocol the way the protocol says to.
  The doubled size floor for functions without control flow removes the smallest of these.
- Your project is a fork of the library, or the library a fork of yours. Every function
  matches, so leave that library out of the config.
- Deliberate avoidance: a licence, a heavy dependency being trimmed, a hot path. Suppress
  with the reason in the comment.
- Test helpers. Pointing a library at its `test/` directory finds fixture builders
  everywhere. Point it at the source directory, and `ignore` the rest.
- Generated code built from the same schema on both sides. Add `ignore` patterns.
- Overlap with `duplicate`. Two copies in your code of something a library also has fire
  `duplicate` once and `library_duplicate` at each site. Both stay, since they name
  different edits: merge the copies, or delete both and import.
