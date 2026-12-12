# Command line

```text
deadhead <COMMAND>
```

| Command | Does |
| --- | --- |
| [`check`](#deadhead-check) | analyze paths and print the findings |
| [`config show`](#deadhead-config-show) | print the resolved config as `.deadhead.toml` text |
| [`cache info`, `cache clear`](#deadhead-cache) | inspect or empty the digest cache |
| [`graph`](#deadhead-graph) | print one of the scan's graphs as a mermaid flowchart |
| [`patterns test`](#deadhead-patterns-test) | check every pattern rule against its fixtures |
| [`trust`](#deadhead-trust) | record the hashes of the scripts a repository's config declares |
| [`untrust`](#deadhead-untrust) | forget the scripts `trust` recorded for a repository |
| [`lsp`](#deadhead-lsp) | serve the Language Server Protocol on stdin and stdout |
| [`mcp`](#deadhead-mcp) | serve the Model Context Protocol on stdin and stdout |
| [`hook claude-code`](#deadhead-hook-claude-code) | answer a Claude Code hook event read on stdin |

`deadhead --help` and `deadhead <COMMAND> --help` print the same options. `deadhead --version`
prints the version.

## Exit status

| Status | Meaning |
| --- | --- |
| 0 | the command ran, and any `--check` gate passed |
| 1 | a usage error, an input error, a failed `--check`, or a `patterns test` disagreement |

A usage error prints clap's usage text. Any other error prints one line starting
`error:` on stderr. A bad flag, a missing value, or a path or library that does not exist
is an error, never a silent clean run.

## `deadhead check`

```text
deadhead check [OPTIONS] <PATHS>...
```

Analyzes the files and directories in `PATHS` as one corpus and prints the findings. The
baseline, duplicate detection and every cross-file reading span all of them.

A directory is walked for the files a grammar claims. The walk skips dot-directories and any
directory below a named one that holds a `.git` entry: a git submodule or a nested clone
belongs to another repository, and the base revision `--base` and `--since` read never holds
its files either. A directory named in `PATHS` is read even when it is a repository itself.
Inside a repository the walk also skips what git ignores, so `node_modules/` and build
output stay out. Git's own rules decide: each `.gitignore`, `.git/info/exclude` and the
global excludes file, and a file the index tracks is read even when a pattern matches it.
`scan_gitignored = true` in the [configuration](configuration.md#top-level-keys) reads the
ignored paths too.

```console,excerpt
$ deadhead check examples/functions
examples/functions/complexity.py:1  shipping_band  cyclomatic 13 (warn)
examples/functions/complexity.py:29  first_fragile  cognitive_complexity 21 (warn)
examples/functions/complexity.py:29  first_fragile  nesting_depth 6 (high)
```

| Option | Value | Effect |
| --- | --- | --- |
| `--base <REF>` | a git revision | report only findings an edit since `REF` touched |
| `--since <REF>` | a git revision | report only error-severity findings `REF` did not already have |
| `--check` | | exit 1 on any error-severity finding |
| `--all` | | list the findings their percentile alone fired in the text report too |
| `--cut <FLOAT>` | 0 or more, default `0.95` | percentile cutoff for corpus-relative flags; above 1 none fires |
| `--format <FORMAT>` | `text`, `github`, `json`; default `text` | output format |
| `--timings` | | print each scan phase's wall time to stderr when the run ends; see [Profiling](../maintaining/profiling.md) |
| `--threads <N>` | 1 or more, default one per core | worker threads |
| `--no-cache` | | digest every file afresh, reading and writing no digest cache |
| `--trust-repo` | | run the repository's scripts for this run without recording trust |
| `--config <FILE>` | a path | read `FILE` instead of a discovered `.deadhead.toml` |
| `--no-config` | | ignore every config file and score against the built-in defaults |
| `--library <[NAME=]PATH>` | repeatable | index `PATH` as a library to report duplication against |

Constraints:

- `--base` and `--since` cannot be given together.
- `--config` and `--no-config` cannot be given together.
- `--cut` overrides the config's `cut`.
- `--library` adds to the libraries the config declares. A `NAME` sets the display name
  the findings use. `deadhead` rejects a `PATH` that is not a directory. [How to compare
  against a library](../how-to/libraries.md) covers libraries.

### `--check` and `--since`

`--check` keeps the error floor: every finding at the `high` absolute band, after inline
directives. It prints those findings and exits 1 when any remain.

```console
$ deadhead check --check src
No findings.
```

`--since <REF>` narrows the output to the ratchet: the floor of the working tree minus
the floor at `REF`. deadhead scores both sides under the working tree's config. Add
`--check` to exit 1 when the ratchet reports anything.

```console
$ deadhead check --check --since origin/main src
No findings.
```

deadhead reads `REF` from the repository's object database through libgit2. It writes the
base revision's files to a temporary directory and touches neither the worktree nor the
index. A `REF` that names no commit is an error. [How to gate CI on
deadhead](../how-to/gating.md) covers how the ratchet matches findings across revisions.

### `--base`

`--base <REF>` keeps the findings an edit touched, reading the lines that differ between
`REF` and the working tree as `git diff <REF>` reads them: staged and unstaged edits count.
Which changed line keeps a finding depends on its kind:

| Finding | Kept when |
| --- | --- |
| a function's metric, such as `cyclomatic` | any line of the function changed, not only the line it is reported at |
| a flag, such as `empty_catch` | the flagged line changed |
| a finding with several sites, such as `duplicate` | any one of its sites sits on a changed line |
| a file or directory finding, such as `low_cohesion` | any one of its sites sits on a changed line; its sites are the functions it names, not every line of the file |

An untracked file that `.gitignore` does not exclude counts too, every line of it, so a new
file is in scope before `git add` stages it. deadhead still scores every finding against the
whole corpus.

```console
$ deadhead check --base origin/main src
No findings.
```

### Output formats

| Format | Prints |
| --- | --- |
| `text` | one line per unsuppressed finding an absolute band fired, `file:line  unit  [label]  metric value (band; percentile)`, then `also at` lines for extra locations; with `--all`, the findings their percentile alone fired too |
| `github` | one GitHub Actions `::error` (high band) or `::warning` workflow command per unsuppressed finding, then an unanchored `::warning` naming the pattern rules that matched nothing and one per skipped script |
| `json` | the [findings JSON schema](json-schema.md), suppressed findings included |

The text report prints `No findings.` when it has nothing to show. Without `--all`, it
counts the findings it left out because only their percentile fired them, at the `ok`
band, as the language server, the agent hooks and the MCP server leave them out. `--all`
changes nothing in the `github` and `json` formats, which always carry those findings,
or under `--check` and `--since`, whose findings all sit at the `high` band. The report
closes with a warning line naming any pattern rule that matched nothing anywhere in the
corpus, and a line for each repository script that did not run or ran only under
`--trust-repo`.

```console,excerpt
$ deadhead check --format github examples/functions
::warning file=examples/functions/complexity.py,line=1,title=deadhead%3A cyclomatic::shipping_band: cyclomatic 13 (warn)
::warning file=examples/functions/complexity.py,line=29,title=deadhead%3A cognitive_complexity::first_fragile: cognitive_complexity 21 (warn)
::error file=examples/functions/complexity.py,line=29,title=deadhead%3A nesting_depth::first_fragile: nesting_depth 6 (high)
```

Warnings go to stderr, one per line. They name unknown config keys and unknown directive
names. For each file extension deadhead skipped, a warning gives the reason and lists every
file it left out. A file skipped as generated, vendored or too large is part of the report instead:
the text report closes with a note listing each one and why, the JSON lists them under
`skipped_files`, and `--format github` writes a notice per file. [Generated, vendored and
oversized files](configuration.md#generated-vendored-and-oversized-files) says which files
those are.

### Threads

`--threads` sets the size of the worker pool every pass of the scan shares. Each pass falls back to serial below a small size floor, so a
small diff pays little overhead. The findings are identical at any thread count.

```console
$ deadhead check --threads 1 src
```

### The digest cache

`deadhead check` and `deadhead graph` keep each file's digest on disk, everything deadhead reads
from that file alone, from the parsed tree to the rule readings. A later scan reads an unchanged file's digest
back and skips the parse.

`deadhead check` also keeps the near-clone pairs each language's functions confirmed, in an
entry named by a hash of those functions and the `[clones]` settings. When every function in
a language matches an earlier scan's, the scan reads that language's pairs back and skips
the near-clone search. Once an edit changes any function's shape, the next scan searches
that language afresh.
The other corpus-wide passes always run in full.

An entry's name is a hash of everything the digest read:

- the file's bytes and language, and the language's queries;
- the config, the active rules and the scripts;
- the deadhead version.

Any change to those misses, so the cache never serves a stale digest.

The cache also keeps whether each walked file carries a [generated
marker](configuration.md#generated-vendored-and-oversized-files), so a later walk of an unchanged file reads none
of its bytes. That entry's name is a hash of the file's path, size and modification time,
and on Unix its inode and change time, which any write to the file moves. It never reads the
file's bytes, so the walk stays a directory listing and a metadata call per file.

The cache holds at
most 1 GiB. Past that, it evicts the least recently read entries first, down to three
quarters of the cap. `--no-cache` bypasses it for one run, and [`deadhead cache`](#deadhead-cache)
inspects and empties it.

Entries sit in pack files, named by one index, so a warm scan opens a few files rather than
one per entry. Each run appends what it writes to a pack of its own. When the run ends,
deadhead renames the pack into place and merges its entries into the index under a lock file.
`check`, `graph`, the language server, the MCP server and the Claude Code hooks can
therefore share one cache at once without losing each other's entries. An entry that does
not read back whole, because its checksum fails or its pack ends early, is a miss, and the
scan digests the file afresh.

```console
$ deadhead check --no-cache src
```

## `deadhead config show`

```text
deadhead config show [OPTIONS] [PATHS]...
```

Resolves the config `deadhead check` would use for `PATHS` (default `.`) and prints it as
`.deadhead.toml` text. It fills in every band and every per-unit rule's on/off state, defaults
included. A corpus-pass toggle, a pattern rule's band and `patterns_dir` appear only where a
config sets them. The config options
(`--config`, `--no-config`, `--library`) and `--trust-repo` work as for `check`.

```console
$ deadhead config show
```

The output is itself a valid `.deadhead.toml`. [Configuration file](configuration.md)
documents every key.

## `deadhead cache`

```text
deadhead cache info
deadhead cache clear
```

`info` prints the digest cache's directory, then its entry count, the size of its files and
its cap, then how many of the entries are file digests, near-clone pair sets and
generated-marker verdicts. A verdict is kept for a file in the working tree, never for the base
revision `--since` and `graph --base` read from a fresh checkout. `clear` removes every entry of each kind, the packs and the index, and prints what it
removed. It leaves the empty lock file. Both count the one-file-per-entry layout that
earlier builds wrote; nothing reads those files, and eviction or `clear` removes them.

```console
$ deadhead cache info
$ deadhead cache clear
```

The digest cache lives under `deadhead/digests` in the platform's user cache directory:
`~/Library/Caches` on macOS, `$XDG_CACHE_HOME` or `~/.cache` elsewhere, `%LOCALAPPDATA%`
on Windows. `DEADHEAD_CACHE_DIR` replaces that location, and the cache then lives in its
`digests` subdirectory. The library reference cache sits beside it, under
`deadhead/references`, and `deadhead cache` leaves it alone.

## `deadhead graph`

```text
deadhead graph [OPTIONS] <VIEW> <PATHS>...
```

Scans `PATHS` as `check` does and prints one of the scan's graphs as a mermaid
flowchart on stdout. [How to draw a diagram](../how-to/diagrams.md) shows each view.

| View | Draws |
| --- | --- |
| `coupling` | the corpus reference graph behind `misplaced` and `scattered` |
| `reachability` | the dead-code graph behind `unreferenced` |
| `clones` | the duplicate clusters |
| `change` | the edges whose weight moved since `--base` |

| Option | Value | Effect |
| --- | --- | --- |
| `--base <REF>` | a git revision | the revision the `change` view compares against; required for `change` |
| `--granularity <G>` | `file`, `unit`; default `file` | one node per file, or one per unit |
| `--focus <F>` | `auto`, `all`, `findings`; default `auto` | keep every node, or only the findings and their neighbours; `auto` keeps findings at unit granularity and every node at file granularity |
| `--context <N>` | default `1` | how many hops of neighbours a focused diagram keeps around a finding |

The config options, `--threads`, `--no-cache` and `--trust-repo` work as for `check`.

A diagram longer than 50,000 characters or with more than 500 links passes mermaid's default
renderer limits. `deadhead graph` prints it all the same and warns on stderr. [Render a large
diagram](../how-to/diagrams.md#render-a-large-diagram) gives the ways round it.

```console
$ deadhead graph coupling src
flowchart LR
  classDef misplaced fill:#ffe0e0,stroke:#d33;
  classDef scattered fill:#ffe6f5,stroke:#a3a;
  subgraph community_1["community 1 (mostly orders.py)"]
    orders_py["orders.py"]
  end
  subgraph community_3["community 3 (mostly shipping.py)"]
    shipping_py["shipping.py"]
  end
$ deadhead graph change --base origin/main --granularity unit src
flowchart LR
```

## `deadhead patterns test`

```text
deadhead patterns test [OPTIONS] [PATHS]...
```

Checks every pattern rule the config for `PATHS` (default `.`) declares against the
fixtures in its pattern directory's `tests/` folder. Exits 1 on any disagreement. The config
options and `--trust-repo` work as for `check`. [Pattern query
syntax](pattern-syntax.md#fixtures) gives the fixture layout.

```console
$ deadhead patterns test
No pattern rules declared.
```

## `deadhead trust`

```text
deadhead trust [OPTIONS] [PATH]
```

A repository's config can declare Lua scripts, which run arbitrary code. deadhead runs a
repository script only once `deadhead trust` has recorded its hash, and only while the
script still hashes the same. `trust` records the hash of every script the config for
`PATH` (default `.`) declares. Scripts a user-global config declares always run.

| Option | Effect |
| --- | --- |
| `--config <FILE>` | trust the scripts `FILE` declares instead of a discovered `.deadhead.toml` |
| `--list` | print every recorded script instead of recording any; cannot be given with `--config` |

```console
$ deadhead trust
no repository scripts to trust for .
$ deadhead trust --list
```

The trust store is `trust.toml` beside the user-global config, so
`~/.config/deadhead/trust.toml` by default. `DEADHEAD_TRUST_STORE` names another file.

To run a repository's scripts for one run without recording anything, pass `--trust-repo`
to any command that scans, or set `DEADHEAD_TRUST_REPO=1`. The report then lists every script that ran that way. A scan
skips an untrusted or changed script, and the report lists it as skipped. [Script
trust](../explanation/trust.md) explains the model.

## `deadhead untrust`

```text
deadhead untrust [OPTIONS] [PATH]
```

Forgets every script `trust` recorded for the repository holding `PATH` (default `.`).
`--config <FILE>` forgets what `trust --config <FILE>` recorded, the scripts recorded for
`FILE`'s directory, instead.

```console
$ deadhead untrust
```

## `deadhead lsp`

```text
deadhead lsp [--trust-repo]
```

Serves the Language Server Protocol on stdin and stdout until the client exits. An editor
starts it as a language server; it publishes each open file's findings as diagnostics.
`--trust-repo` runs the repository's scripts as it does for `check`. [How to run deadhead in
your editor](../how-to/editor.md) sets it up, and [Language server](lsp.md) documents the
protocol.

## `deadhead mcp`

```text
deadhead mcp [--root <DIR>] [--trust-repo]
```

Serves the Model Context Protocol on stdin and stdout, for coding agents, until the client
disconnects. Its tools take paths relative to `--root`, by default the working directory.
`--trust-repo` runs the repository's scripts, and each tool result lists every script that
ran that way. [How to give a coding agent deadhead](../how-to/coding-agent.md) sets it up, and
[MCP tools](mcp.md) documents the tools.

## `deadhead hook claude-code`

```text
deadhead hook claude-code post-tool-use
deadhead hook claude-code stop
```

Answers one of Claude Code's hook events: reads the event's JSON on stdin and prints the
reply Claude Code reads on stdout, or nothing. The [Claude Code
plugin](../how-to/claude-code.md) runs both.

`post-tool-use` reads `tool_input.file_path`, relative to `cwd` when it is not absolute,
and scans the project the file belongs to: its repository's top level, else `cwd` when the
file sits under it, else the file's directory. It replies with the file's findings as
`hookSpecificOutput.additionalContext`, one line per finding as the language server
publishes it by default, or a line saying the file has none. It prints nothing for an
event naming no file, a file that does not exist, or one no language claims.

`stop` blocks the stop, `{"decision": "block", "reason": ...}`, when the repository
holding `cwd` has error findings `HEAD` does not, the findings `check --since HEAD` reports.
It prints nothing when `stop_hook_active` is true, outside a repository, or when the working
tree adds no error finding.

Both read the digest cache and resolve the config as `check` does. When the input is not
JSON or the scan fails, the hook exits 1 and prints the error on stderr. Claude Code shows
it to the user and does not block on it.

## Environment

| Variable | Effect |
| --- | --- |
| `XDG_CONFIG_HOME` | the user-global config is `$XDG_CONFIG_HOME/deadhead/config.toml`; unset or empty, `~/.config/deadhead/config.toml` |
| `DEADHEAD_CACHE_DIR` | the directory holding the digest and reference caches |
| `DEADHEAD_TRUST_STORE` | the trust store file |
| `DEADHEAD_TRUST_REPO` | `1` runs the repository's scripts in every scan, as `--trust-repo` does; `0` leaves them to the trust store; any other value is an error |
| `DEADHEAD_SCRIPT_TIMEOUT` | seconds: the time limit on every Lua script callback, in place of 60 s for a per-file callback and 600 s for a corpus pass; see [Lua scripting API](lua.md#time-limit) |
| `DEADHEAD_BIN` | read by the [Claude Code plugin](../how-to/claude-code.md), not by `deadhead`: the binary its hooks and MCP server run; unset, `deadhead` on `PATH` |
| `DEADHEAD_DEBUG` | set and non-empty, report each digest cache entry a scan could not read back or write |
| `DEADHEAD_TRACE` | a file path: write a Chrome trace of the run's phases there; see [Profiling](../maintaining/profiling.md) |

## Differences from Dendro.jl

Dendro.jl's command is one command taking `[options] <path>...`. The port's scan is
`deadhead check`, and every other subcommand on this page is new.
[Differences from Dendro.jl](divergences.md#the-command-line-takes-subcommands) lists the
details.
