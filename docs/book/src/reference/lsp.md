# Language server

```text
deadhead lsp [--trust-repo]
```

`deadhead lsp` serves the Language Server Protocol over stdin and stdout until the client
sends `exit` or closes the stream. It publishes findings as diagnostics and answers one
custom request, `deadhead/graph`. [How to run deadhead in your editor](../how-to/editor.md)
configures VS Code, Neovim and Helix.

## Initialization

The server answers `initialize` with these capabilities:

```json
{
  "capabilities": {
    "textDocumentSync": { "openClose": true, "change": 1, "save": { "includeText": false } }
  },
  "serverInfo": { "name": "deadhead", "version": "0.4.0" }
}
```

Document sync is full text (`change: 1`). The server declares no other capability.

The workspace roots are the `workspaceFolders`, else the `rootUri`. The server analyses each
root as one corpus with its own engine. It resolves each root's config as `deadhead check`
does: the user-global config, then the `.deadhead.toml` at the repository's top level, re-read
on every update.

### `initializationOptions`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `debounceMs` | integer | `300` | quiet time after the last edit before an update runs |
| `watch` | boolean | `true` | whether the server watches the workspace for file changes itself |
| `cache` | boolean | `true` | whether updates read and write the on-disk digest cache |
| `threads` | integer | one per core | analysis threads |
| `percentileOnly` | boolean | `false` | whether findings fired by their corpus percentile alone, at the `ok` band, are published |
| `suppressed` | boolean | `false` | whether findings a `deadhead-ignore` directive accepted are published, at Hint |

When edits keep arriving with no pause, the server still runs an update `10 × debounceMs`
after the first of them.

## Documents and files

| Notification | Effect |
| --- | --- |
| `textDocument/didOpen` | the document's text replaces the file on disk in the analysis |
| `textDocument/didChange` | the new full text replaces it |
| `textDocument/didClose` | the file on disk is read again |
| `textDocument/didSave` | the file is re-read from disk |
| `workspace/didChangeWatchedFiles` | each named path is re-read, added or removed |

The server analyses unsaved text. It never stores a digest of unsaved text in the on-disk
cache, and never reads one from it. After each update it publishes the digests it wrote, so a
`deadhead check` run alongside reads them back.

With `watch` on, the server watches each root recursively. It also watches the directories
holding the trust store and the user-global config. It ignores everything under `.git`. It
passes on a change to a file a grammar parses, a `.toml`, `.scm` or `.lua` file, or a path
with no extension. A change to the trust store reloads trust and rescans every root.

The server answers any other request with `MethodNotFound` (`-32601`).

## Diagnostics

After each update the server publishes diagnostics for every file whose list changed, in
every root, and an empty list for each file that had diagnostics and has none now. One edit
can move a percentile, so a file the client never opened can gain or lose a diagnostic.

Each file's list is sorted by range, then code, then message, and a file whose list is
unchanged is not published again. A finding an absolute band fires carries no percentile in
its message, since any edit anywhere can move it. Some clients, Claude Code among them,
report a diagnostic as new whenever its message or range differs from one they have already
shown, so an unchanged finding in an untouched file stays quiet. `deadhead check` prints the
percentile.

| Field | Value |
| --- | --- |
| `severity` | `1` Error for a `high` finding, `2` Warning for `warn`, `3` Information for a finding fired by its percentile alone (with `percentileOnly`), `4` Hint for a suppressed finding (with `suppressed`) |
| `code` | the metric name |
| `source` | `deadhead` |
| `message` | `unit: metric value (band ≥ N)` for a measurement, with `, pNN` in place of `≥ N` for a finding fired by its percentile alone, then `, <label>` when the site carries one; `unit: metric subject (band)` for a flag, naming the callable holding it and what it is about, such as `scale: unused_parameter offset (high)`; then a clone cluster's spread, such as `, copies in the same directory`, then `; also at <path> <unit> (<label>)` for each other site |
| `range` | the site in UTF-16 code units: a named binding, such as the parameter `unused_parameter` reports; else from the column a flag's node starts at to the end of its line; else the line from its first non-blank character |
| `relatedInformation` | every other site of the finding, with its label, `also at <unit>`, or `also here` |
| `data` | `{"suppressed": true}` on a suppressed finding, published with `suppressed`; absent otherwise |

By default the server publishes only findings an absolute band fires, `warn` or `high`. A
finding fired by its corpus percentile alone, which `deadhead check --all` prints as
`function_length 16 (ok; p100)`, is published only with `percentileOnly` on. Such a finding
says a unit is among the corpus's longest or most complex, not that it breaches a standard.
That is a review question rather than an edit-time one. `deadhead check` leaves them out of its
text report by the same rule, and the JSON report lists them whatever this option says.

Every message reads the same way, so an agent reading one line per finding can act on any
of them: the unit, then the metric, then what it measured or names, then the band. A flag
on a node that is not itself a callable names the callable holding it, and its subject is
the site's label read as a phrase: the parameter or local a binding flag reports, or, for a
handler `empty_catch` reports, `discards` and the variable it binds.

```text
classify: cognitive_complexity 42 (high ≥ 25)
tryParseJson: empty_catch discards err (high)
scale: unused_parameter offset (high)
```

A finding a band fired states the limit it reached: the band's `high` bound for a `high`
finding, its `warn` bound for a `warn` one, read from the config the scan resolved, so a
`.deadhead.toml` override shows. A unit's limit comes from the band its file is judged by,
the [`[bands.<name>]` table](configuration.md#language-and-dialect-bands) of its dialect or
language where one sets the metric. `(warn ≥ 4)` reads as the band the finding is in, which starts
at 4: both bounds are inclusive, so a value of 4 is already `warn`. A metric with no configurable band, such as a flag or
`duplicate`, states none, nor does a finding reported below the band its value reaches, such
as a back edge spread over many files. `deadhead check` prints no limit, as Dendro.jl's report
does not.

A label sits in parentheses, never brackets, since a client such as Claude Code shows the
code in brackets after the message.

The message names the other sites itself, as the text report's `also at` lines do, since
some clients show only the message: Claude Code drops `relatedInformation`. A path is
relative to the workspace folder, and a site in the same file drops it. A site is named by
its unit, without a line number, so an edit that only moves lines leaves every message as it
was; the range and `relatedInformation` carry the lines. A site keeps `:<line>` (`line <n>`
in the same file) only when its unit does not tell it apart: it has no name, or another site
of the finding in that file has the same one. After five sites the message counts the rest,
`; and 3 more sites`; `relatedInformation` lists them all.

An Error is a finding [`deadhead check --check`](cli.md) fails on: the gate floor, every
unsuppressed finding at the `high` band. Every built-in flag sits there, so `unused_local`
is an Error as `nesting_depth 8` is. The server does not grade flags down to Warning, since
an editor would then show as a warning something the gate rejects. To quieten a rule, turn
it off in `.deadhead.toml` or suppress the finding, and the gate agrees. A Warning never fails
the gate.

A finding about a whole file, such as `low_cohesion`, `scattered` or `hub`, speaks for the
file rather than the unit it sits on, then lists its sites. A `low_cohesion` finding's sites
lead one group each:

```text
src/util.ts: low_cohesion 4 (warn ≥ 4) for the whole file: 4 groups of units that share no file-local name, led by parsePort, readJson, double, clamp
```

A finding about a directory, such as `incoherent_package`, speaks for the directory the same
way.

A finding sits on its anchor, the site the text report prints it at. A clone cluster sits on
every copy, since no copy is more its home than the others. A `duplicate` reads how many
copies there are and how far apart they sit, where `deadhead check` prints
`duplicate 2 (high) within one directory`:

```text
formatInvoice: duplicated in 2 places (high), copies in the same directory; also at src/format.ts formatInvoice
```

The spread reads `copies in the same file`, `the same directory`, `neighbouring directories`
(one community of directories that reference one another) or `distant parts of the
codebase`.

By default the server leaves out a finding a `deadhead-ignore` directive accepted, as the text
report prints only their count. The finding stays in the JSON report and in `deadhead check`'s
count of suppressed findings. With `suppressed` on, it is published at Hint, with
`(suppressed by deadhead-ignore)` appended to its message and `data` set. The server sets no
diagnostic tag on it. The default suits an agent's client: Claude Code reports every
diagnostic of a file it has just edited as new, so a suppressed finding would come back
after each edit and invite another fix.

Scan warnings that name a file are diagnostics too, with `source` `deadhead` and no `code`:

| Warning | Sits on | Severity |
| --- | --- | --- |
| a repository script skipped as untrusted | the line of the root's `.deadhead.toml` naming the script's file | Warning |
| a script run under `--trust-repo` | that line | Information |
| an unknown config key | the line of the config file naming the key | Warning |
| a `deadhead-ignore` naming no metric | the directive's line | Warning |

The server also sends `window/showMessage`:

- a Warning for each skipped script, once until the script stops being skipped;
- an Error for an update that failed, once per distinct error text, while the previous
  diagnostics stay published;
- an Error when the trust store cannot be read, after which no repository script runs;
- a Warning when the file watcher cannot start.

## `deadhead/graph`

This request draws one of the scan's graphs as a mermaid flowchart, the same text
[`deadhead graph`](cli.md#deadhead-graph) prints. The server first runs any edits still waiting
on the debounce, so the drawing reflects every edit sent before the request.

| Param | Type | Default | Meaning |
| --- | --- | --- | --- |
| `view` | `"coupling"`, `"reachability"`, `"clones"`, `"change"` | required | which graph |
| `base` | string | none | the git revision the `change` view compares against; required for `change` |
| `granularity` | `"file"`, `"unit"` | `"file"` | one node per file, or per unit |
| `focus` | `"auto"`, `"all"`, `"findings"` | `"auto"` | which nodes to keep |
| `context` | integer | `1` | hops of neighbours a focused diagram keeps |
| `root` | URI | the first workspace folder | the folder to draw |

```json
{ "jsonrpc": "2.0", "id": 7, "method": "deadhead/graph",
  "params": { "view": "change", "base": "origin/main", "granularity": "unit" } }
```

The result is the mermaid text as a JSON string. These are `InvalidParams` errors
(`-32602`):

- an unknown parameter or value;
- the `change` view without `base`;
- a `root` outside every workspace folder.

The server answers with a `RequestFailed` error (`-32803`) when the drawing itself fails,
for example on a `base` that names no commit.

## `deadhead/updated`

The server sends this notification after every update, once it has published the
diagnostics:

```json
{ "jsonrpc": "2.0", "method": "deadhead/updated",
  "params": { "millis": 328, "scans": 2, "digests": 1 } }
```

| Field | Meaning |
| --- | --- |
| `millis` | how long the update took, in milliseconds |
| `scans` | updates so far that ran the corpus-wide passes, summed over every root |
| `digests` | files parsed and digested so far, summed over every root; digests read back from the cache are not counted |

A client can ignore it. Tests and scripted clients wait on it.

## Performance

These figures come from a release build on a machine busy with other builds, so they vary by
up to a factor of two between runs. Each cell gives
the range over two runs. A scripted client started the server with the default 300 ms
debounce and its own file watcher on.

- First diagnostics is the time from `initialized` to the first `deadhead/updated`, with an
  empty digest cache, then with the cache the first run filled.
- An edit is a `didChange` that appends a blank line to one open file, timed by the server
  (`millis`). The time an editor waits adds the 300 ms debounce.

| Corpus | Language | Files | First, empty cache | First, warm cache | One-file edit |
| --- | --- | --- | --- | --- | --- |
| clap | Rust | 363 | 1.08-1.99 s | 0.50-0.61 s | 0.31-0.39 s |
| caddy | Go | 434 | 1.43-1.77 s | 0.87-2.71 s | 0.58-1.20 s |
| rich | Python | 211 | 0.65-1.91 s | 0.11-0.42 s | 0.05-0.25 s |
| zod | TypeScript | 520 | 2.15-3.89 s | 1.34-1.53 s | 0.75-0.98 s |
| Catch2 | C++ | 451 | 1.86-2.04 s | 1.32-1.68 s | 1.14-1.20 s |
| libuv | C | 385 | 0.92-1.07 s | 0.41-3.50 s | 0.31-0.84 s |
| jackson-core | Java | 479 | 1.52-4.27 s | 0.49-0.51 s | 0.29-0.31 s |
| Flux.jl | Julia | 131 | 0.58-0.84 s | 0.42-0.54 s | 0.36-0.43 s |
| monolog | PHP | 230 | 0.60-0.64 s | 0.11-0.15 s | 0.05-0.10 s |
| puma | Ruby | 215 | 0.47-0.51 s | 0.17-0.45 s | 0.13-0.14 s |
| bash-it | Bash | 345 | 0.50-1.20 s | 0.12-0.14 s | 0.04-0.05 s |
| axios | JavaScript | 281 | 0.62-1.28 s | 0.39-0.40 s | 0.27-0.42 s |
| all twelve, best run each | | 4045 | 12.4 s | 6.3 s | 4.3 s |

The files column counts what the scan digested. An edit re-digests one file and reruns
the corpus-wide passes, which take most of the edit's time: duplicate detection, the
naturalness models and the reference graphs all read the whole corpus.
