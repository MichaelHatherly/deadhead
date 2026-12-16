# MCP tools

```text
deadhead mcp [--root <DIR>] [--trust-repo]
```

`deadhead mcp` serves the Model Context Protocol over stdin and stdout, one JSON message per
line, until the client disconnects. It serves one root, `--root` or else the working
directory, and offers three tools: `check`, `explain` and `graph`. [How to give a coding
agent deadhead](../how-to/coding-agent.md) registers it with Claude Code.

## The server

The server answers `initialize` as `deadhead` with the `tools` capability. Its instructions
tell the agent to call `check` after an edit and `explain` before acting on a finding.

It keeps one engine over the root for the whole session and runs tool calls one at a time,
in the order they arrive. It resolves the config as `deadhead check` does, with the
repository's top level as the place a `.deadhead.toml` is found, or the root outside a
repository. The server runs no file watcher. Before each `check` and `graph` call it rereads
every file under the root, parses only the files whose bytes changed, and skips the
corpus-wide passes when nothing they read has changed. Before each call it also rereads the
trust store, and reloads trust when the store's bytes changed.

Paths in arguments are relative to the root. The server answers with an error naming the
path when it does not exist or resolves outside the root. An argument a tool does not take
is an error too, naming it and the arguments the tool does take, so a misspelt `base` is
never read as no base at all.

## `check`

Scans the root and returns the findings with a site under one of `paths`. By default these
are the findings the [language server](lsp.md) and the [Claude Code
hooks](../how-to/claude-code.md) show: those an absolute band fires, without the ones a
`deadhead-ignore` directive accepts. `all` returns the rest as well.

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `paths` | array of strings | yes | files or directories to report findings in; `["."]` for the whole root |
| `base` | string or null | no | a git revision; keep only findings an edit since it touched, by the rule [`deadhead check --base`](cli.md#--base) follows |
| `all` | boolean | no | `true` adds the findings ranked by percentile alone and the suppressed ones; `false` by default |

The server always scores the whole root, so percentiles rank against the whole codebase
whatever `paths` names. A `percentile` is the fraction of the codebase's readings of the
metric at or below this one, so `1` is the highest; the [findings
schema](json-schema.md#finding) says when it is `null`, as it is for a metric with fewer than 20
readings in a language. A percentile-only finding says a unit is among the codebase's
longest or most complex, not that it breaches a standard, which is why the default leaves
them out.
`base` works as `deadhead check --base` does. It applies to this call
and to the `explain` calls after it.

The result holds two text blocks. The first is for the agent to read, and holds, in order:

1. a count by band, `N findings under <paths>: H high, W warn, P by percentile alone`, or
   `No findings under <paths>.` (`No unsuppressed findings` when only `hint` lines follow).
   `<paths>` is `the root` for `["."]`, and past five paths names the first five and
   `and K more paths`, followed by a note for each path under which the scan read no
   file, saying why. The walk leaves out nested repositories, hidden directories, the
   paths git ignores and the paths `ignore` matches. It reads no file that no language
   claims, so an empty answer for such a path says nothing about the code. A git-ignored
   path reads `git ignores <path>`. When ignore patterns leave out every source
   file in a directory, the note reads `the ignore patterns and .gitignore files left
   nothing to read`. A submodule reads `vendor/oniguruma holds no file the scan
   read: it is inside vendor/oniguruma, another repository, which the walk leaves out.`,
   with each path in backticks;
2. one line per site of each selected finding, the lines the [Claude Code
   hooks](../how-to/claude-code.md) print and the [language server](lsp.md) publishes,
   `path:line:col: severity: unit: metric value (scores) [metric]`, each followed by
   `explain: path:line:metric`, the identifier `explain` takes. The lines go most severe
   first: errors, the findings in the error floor, then warnings, then the percentile-only
   `info` lines and the suppressed `hint` lines that `all` adds, file by file within each;
3. when the lines pass 8000 bytes, the server stops at the last whole line and says how
   many it left out;
4. with `all`, an `Also listed:` line counting the suppressed findings among the `hint`
   lines, which the count by band leaves out; without it, a `Left out:` line counting the
   percentile-only and suppressed findings the default dropped, when there are any;
5. the script notes the [text report](cli.md#output-formats) closes with;
6. a `warning:` line for each unknown config key, unknown directive name, unreadable trust
   store, and file extension no grammar parses.

Without `all`, a `check` of a file whose findings are all ranked by percentile alone reads:

```text
No findings under hashing.py.
Left out: 3 findings ranked by percentile alone, 0 accepted by deadhead-ignore directives. Pass `all: true` to see them.
```

With `all: true`:

```text
3 findings under hashing.py: 0 high, 0 warn, 3 by percentile alone. One line per site, most severe first, each ending in the path:line:metric `explain` takes. The findings JSON follows in a second block.
hashing.py:1:1: info: checksum: cyclomatic 4 (ok, p100) [cyclomatic]  explain: hashing.py:1:cyclomatic
hashing.py:1:1: info: checksum: function_length 6 (ok, p100) [function_length]  explain: hashing.py:1:function_length
hashing.py:1:1: info: checksum: unnatural 349 (ok, p100) [unnatural]  explain: hashing.py:1:unnatural
```

The second text block is the [findings JSON schema](json-schema.md) document for the
selected findings, [most severe first](json-schema.md#order) in the same order as the lines, with every finding path relative to the root. Under `all`, suppressed
findings are included and marked. It holds every selected finding, however long the first block is.
Script paths in `skipped_scripts` and `opted_in_scripts` stay absolute. The files left out
as generated, vendored or too large under the selected paths close the first block, each
with its reason, and appear in `skipped_files` relative to the root, as does the
`.gitattributes` that marks one generated or vendored.

## `explain`

Explains the findings one identifier names.

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `finding` | string | yes | `path:line:metric`, as `check` lists it |

The identifier splits at its last two colons, so a path may hold colons. It names every
finding of that metric with a site at that line, so any site of a multi-site finding works.
`explain` reads the findings of the last update, including the last `check`'s `base`, and
every one of them, whatever `all` left out of the `check` result. It scans only when no call has scanned yet.

The first text block gives, for each finding named, its lines as `check` prints them, value, where the value sits against the
metric's limits, band, percentile, whether a directive suppressed it, and every site with its
evidence label. Then come what the metric measures, its `warn` and `high` limits as the
project's resolved config sets them, so a `.deadhead.toml` override shows, and a
`deadhead-ignore` directive accepting the finding, written in the file's line comment. The description is
the text the [metric reference](metrics.md) opens each built-in's section with, and the
limits line gives the band its table states, so `explain` names no page: a path into
deadhead's source tree is not one an agent in another project can open.

```text
hashing.py:1:1: info: checksum: cyclomatic 4 (ok, p100) [cyclomatic]  explain: hashing.py:1:cyclomatic
value: 4
meaning: 4 is 7 short of the warn limit of 11
band: ok: within the absolute band, reported because its percentile reaches the corpus cut
percentile: 1.00 (p100), the fraction of this codebase's cyclomatic readings in the same language at or below this one, so 1 is the highest reading
sites:
  hashing.py:1  checksum

What cyclomatic measures: Decision points in a unit plus one: each branch, loop and short-circuit operator adds a path to test. Split the unit or flatten its conditionals.
limits: warn from 11, high from 21, both inclusive, as the project's resolved config sets them
accept it with a directive a reviewer will see, such as `# deadhead-ignore: cyclomatic` on its line or the line above
```

A site's evidence is the label its pass gave it: the caught variable of an empty handler,
the unused name, the unit of a duplicate's other copy. A scalar metric records one number
per unit, so for two metrics `explain` reads the unit again from the scan's parse of the
file, with the walk the metric itself runs:

- `nesting_depth` adds `deepest nesting at line 5, depth 4`: the line of the innermost
  construct where nesting peaks, the first in source order among ties. The depth is the
  reported value.
- `cognitive_complexity` adds `costliest lines: 5 (+4), 4 (+3), 3 (+2)`: the lines that add
  to the score, costliest first, five at most. A decision costs one plus the nesting it
  sits under, so the deepest decision usually leads. In the JSON the lines sum to the value.

The JSON carries this as `evidence`, an array with one object per finding: `unit`, `line`
(the unit's first line), and `deepest` (`line`, `depth`) or `costliest` (an array of `line`,
`cost`, every line that adds to the score). The field is absent for every other metric,
which says nothing about where inside a unit its reading comes from. Read the unit for that.

A reading with no percentile says which of five reasons applies, from what the scan
recorded. A per-unit metric with fewer than 20 readings in that language is not ranked, and
the line gives the count: `this codebase has only 2 python parameter_count readings, under
the 20 a rank needs`. A per-unit metric whose readings in that language are mostly 0 or 1 is not ranked,
since a single occurrence would already reach the cut, and the line gives the counts: `20 of
the 21 julia parameter_count readings are 0 or 1, so a reading of 1 already ranks at p95, at
or above the cut of p95`. A per-unit metric whose readings tie so heavily at the top that
the cut leaves out under half the readings it is set to is not ranked either, and the line
gives the counts: `21 of the 26 julia parameter_count readings rank at or above the cut of
p95, so the cut leaves out 5 where it is set to leave out 25`. A corpus pass ranks only once it has scored a floor of entries, and
the line names the floor: `the low_cohesion pass ranks a reading once it has scored 5 files,
and this codebase gave it fewer`. A corpus pass withholds a tied or crowded rank on the
per-unit rule, and the line counts the pass's own readings across every language, so it
names none: `20 of the 21 low_cohesion readings are 0 or 1`. A metric that is never ranked says
so, and a flag carries no rank. The JSON gives the same reason as `unranked`, an object with
a `reason` of `thin`, `tied`, `crowded`, `floor` or `never`, present only when a reading lacks a percentile.

A flag has no limits, and the line says its presence is the finding. `duplicate` reads as a
flag here, as its `kind` in the JSON does, although its value counts the copies. A value with
no limits to read it against, such as a duplicate's, takes its `meaning` line from the
metric's description: `meaning: 2 is the number of copies`. A finding reported below the band
its value reaches, such as a wide `back_edge`, says so on its `meaning` line.

The description is deadhead's own for a built-in metric, the `message` of a pattern rule, and
the `description` key of a script. For a script with no `description`, the line says none is
declared.

The second text block is the JSON `{metric, description, limits, unranked, directive,
findings}`. `limits` is the metric's configured `[warn, high]` pair, the pair the text's
`limits:` line reads, or null for a flag. Each finding's `absolute` is the band it reached.
`unranked` is described above,
`directive` is the example directive, and `findings` in the findings schema's finding shape with paths
relative to the root.

## `graph`

Draws one of the scan's graphs as a mermaid flowchart.

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `kind` | `"coupling"`, `"reachability"`, `"clones"`, `"change"` | yes | which graph |
| `paths` | array of strings or null | no | the files or directories to draw; the whole root by default |
| `base` | string or null | no | the git revision the `change` graph compares against; required for `change`, ignored otherwise |
| `granularity` | `"file"`, `"unit"`, or null | no | one node per file (the default), or one per unit |

The one text block is the mermaid source, with the root's prefix stripped from every path. Focus and context take [`deadhead
graph`](cli.md#deadhead-graph)'s defaults.

A path the root's scan reads no file under is not drawn, so `graph` and `check` agree on
what the scan covers: a second text block holds the same note `check` gives for it. When no
named path was read, that note is the whole answer and nothing is drawn. Under a path it
reads, `graph` draws the files `check` reads there: the root's `ignore` patterns and
`.gitattributes` apply, and the `change` graph reads the base revision the same way.
`deadhead graph` on the command line reads a path it is given whatever the walk from the root
would do.

## Why no structured content

No result carries `structuredContent`. Claude Code hands the model a result's
`structuredContent` in place of its text blocks when a server sends both, so an agent
would read only the JSON and never the lines. The JSON travels as the second text block
instead, which every client shows.

## Input schemas

`tools/list` returns these input schemas, descriptions omitted here:

```json
{
  "check": {
    "type": "object",
    "properties": {
      "paths": { "type": "array", "items": { "type": "string" } },
      "base": { "type": ["string", "null"], "default": null },
      "all": { "type": "boolean", "default": false }
    },
    "required": ["paths"],
    "additionalProperties": false
  },
  "explain": {
    "type": "object",
    "properties": { "finding": { "type": "string" } },
    "required": ["finding"],
    "additionalProperties": false
  },
  "graph": {
    "type": "object",
    "properties": {
      "kind": { "type": "string", "enum": ["coupling", "reachability", "clones", "change"] },
      "paths": { "type": ["array", "null"], "items": { "type": "string" }, "default": null },
      "base": { "type": ["string", "null"], "default": null },
      "granularity": { "type": ["string", "null"], "enum": ["file", "unit"], "default": null }
    },
    "required": ["kind"],
    "additionalProperties": false
  }
}
```

Each schema declares the JSON Schema 2020-12 dialect.

## Errors

Every failure comes back as a tool result with `isError: true` and one text block that
says what went wrong, so the agent can read it and correct the call. Examples:

| Call | Text |
| --- | --- |
| `check` without `paths` | ``failed to deserialize parameters: missing field `paths` `` |
| any tool with an argument it does not take | ``failed to deserialize parameters: unknown field `bse`, expected one of `paths`, `base`, `all` `` |
| `check` with `paths: []` | `` `paths` is empty: name files or directories under the root, or ["."] for all of it `` |
| `check` naming a missing path | `` no file or directory `nope` under the root /work/shop `` |
| `check` with a `base` that names no commit | the git error, prefixed `deadhead:` |
| `explain` with a bad identifier | `` `x` is not a finding identifier: expected path:line:metric, ... `` |
| `explain` with no match at that line | `no cyclomatic finding at src/shipping.py:99. Findings at src/shipping.py in the last scan: ...` |
| `graph` with an unknown kind | ``unknown graph kind `bogus`: choose coupling, reachability, clones or change`` |
| `graph` with `kind: "change"` and no `base` | ``the change view needs a `base` git ref to compare against`` |

A `check` with a bad `base` resets the base, so the next call scans without one.

## No suppression tool

The server offers no tool to suppress a finding. A suppression is a decision to accept code
a reviewer would otherwise look at, so it belongs in the source as a `deadhead-ignore`
directive, where the diff shows it and a reviewer can question it. With a suppression
tool, an agent could clear its own report out of band, and nobody would see it happen. To
accept a finding, the agent edits the directive into the file like any other change. [How to
suppress a finding](../how-to/suppression.md) covers the directives.
