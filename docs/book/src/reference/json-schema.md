# Findings JSON schema

One schema serves every surface that hands findings to another program: `deadhead check
--format json` and the [MCP `check` tool](mcp.md#check). It is the serde form of
`deadhead_core::Findings`. The MCP `check` tool names each location's file relative to the
engine's root, and keeps only the findings with a site under the paths it was asked about.

## Document

```json
{
  "schema": 3,
  "findings": [ /* Finding, in canonical order */ ],
  "unmatched": [ /* pattern rule names, sorted */ ],
  "skipped_scripts": [ /* SkippedScript, sorted by rule */ ],
  "opted_in_scripts": [ /* OptedInScript, sorted by rule */ ],
  "skipped_files": [ /* SkippedFile, sorted by path */ ],
  "unjudged_parameters": [ /* Location, sorted */ ]
}
```

- `schema`: the version, an integer. A reader rejects a version it does not know. It rises
  on any change a reader would notice.
- `findings`: every finding, suppressed ones included.
- `unmatched`: the declared pattern rules that matched nothing anywhere in the corpus. A
  rule naming a node type its grammar never produces would otherwise read as clean code.
- `skipped_scripts`: the scripted rules, corpus passes and query predicates declared in a
  config that did not run, so they measured nothing. A repository script runs only once `deadhead trust` has recorded its
  hash; until then, or after it changes, the scan skips it and lists it here. A pattern rule
  whose query calls a skipped predicate is left out of the scan and listed here too, under
  its own name with the predicate's script, since it can say nothing about which matches
  hold. A producer that runs no scripts may omit the field, and it defaults to empty.
- `opted_in_scripts`: the scripted rules, corpus passes and query predicates that ran without recorded trust,
  because the run opted in with `deadhead check --trust-repo` or `DEADHEAD_TRUST_REPO=1`. A CI
  job uses the opt-in so the repository's own scripts take part in `--check`; the list says
  which unreviewed code ran. The opt-in writes nothing to the trust store. A producer may
  omit the field, and it defaults to empty.
- `skipped_files`: the files the walk left out before parsing, as
  [generated, vendored or too large](configuration.md#generated-vendored-and-oversized-files). They hold no
  findings and add nothing to the baseline. A producer may omit the field, and it defaults
  to empty.
- `unjudged_parameters`: the parameter lists [`unused_parameter`](metrics.md#unused_parameter)
  did not judge because they hold a parse error, each a `Location` at the unit's first line.
  Empty when the rule is off. A producer may omit the field, and it defaults to empty.

## Finding

```json
{
  "metric": "cyclomatic",
  "kind": "scalar",
  "value": 14,
  "absolute": "warn",
  "percentile": 0.97,
  "suppressed": false,
  "locations": [ /* Location, at least one */ ],
  "distance": null
}
```

| Field | Type | Meaning |
| --- | --- | --- |
| `metric` | string | The rule or corpus pass that fired, such as `cyclomatic`, `empty_catch`, `duplicate`, or a pattern's, scripted rule's or scripted corpus pass's name. |
| `kind` | `"scalar"` or `"flag"` | A scalar carries a reading; a flag reports a presence. |
| `value` | integer or `null` | The scalar reading, or the member count of a clone. `null` for a flag. |
| `absolute` | `"ok"`, `"warn"` or `"high"` | The fixed band the value falls in. Every built-in flag is `"high"`. A scalar fired by its percentile alone is `"ok"`. The error floor is every finding at `"high"`. |
| `percentile` | number or `null` | The corpus rank in `[0, 1]`: the fraction of the corpus's readings of this metric, in the same language, at or below this one. `1` is the highest reading, not the first percentile; text output writes it as `p100`. `null` when the reading is not ranked: the metric is never ranked, the scan holds fewer than 20 of its readings in that language, its corpus pass scored fewer entries than it ranks at, most of its readings (or its pass's) are 0 or 1, so a single occurrence would rank at the cut, or so many readings tie at the top that the cut leaves out under half the readings it is set to. The MCP server's `explain` names which. |
| `suppressed` | boolean | Whether an inline `deadhead-ignore` directive accepted the finding. A suppressed finding is kept, never dropped. |
| `locations` | array | Every site the finding covers. The first is the anchor: where a report prints the finding, and the home a file- or unit-identified finding is keyed by. |
| `distance` | integer or `null` | How far apart a clone cluster's copies sit in the module graph: `0` within one file, `1` within one directory, `2` within one community of directories, `3` across communities. `null` for every finding that is not a clone cluster. It orders the report and nothing else: no band, value or gate key reads it. A producer may omit it, and it defaults to `null`. |

## Location

```json
{ "file": "src/report.jl", "line": 42, "unit": "findings_for", "label": "" }
```

| Field | Type | Meaning |
| --- | --- | --- |
| `file` | string | The path relative to the scanned root, `/`-separated. |
| `line` | integer | 1-based. |
| `unit` | string | The enclosing unit's name, `""` when no name node is found. |
| `label` | string | What this site means to its finding, such as the file a unit is pulled toward, the name of the parameter or local a binding flag reports, or the variable a handler flagged by `empty_catch` binds. `""` for every other per-file metric. Evidence, not identity: the ratchet never reads it. A producer may omit it, and it defaults to `""`. |
| `column` | integer | The 1-based byte column within `line` where a flag's node starts. Absent, read as `0`, for a site that is the whole line: every scalar and corpus-pass site. |
| `within` | string | The callable a flag's site sits in, for a flag whose node is not a callable itself. Absent, read as `""`, for every other site and for a flag in top-level code. Evidence, not identity, as `label` is. |
| `accepted` | boolean | Whether a `deadhead-ignore` directive at this site accepts the finding. Present, as `true`, only on the accepted sites of a `duplicate` or `near_duplicate` accepted at some sites but not all, which stays unsuppressed until every site carries one. Absent, read as `false`, everywhere else. Evidence, not identity, as `label` is. |

## SkippedScript

```json
{ "rule": "todo_left", "script": "/repo/lint/todo.lua", "reason": "not trusted; run `deadhead trust /repo` once you have read it" }
```

| Field | Type | Meaning |
| --- | --- | --- |
| `rule` | string | The rule, pass or predicate name the `[scripts.<name>]` table declares, or the name of a pattern rule calling a skipped predicate. |
| `script` | string | The script's path, absolute or as the config resolved it. |
| `reason` | string | Why it did not run, naming the command that would let it. |

## OptedInScript

```json
{ "rule": "todo_left", "script": "/repo/lint/todo.lua", "reason": "trusted for this run by --trust-repo" }
```

| Field | Type | Meaning |
| --- | --- | --- |
| `rule` | string | The rule or pass name the `[scripts.<name>]` table declares. |
| `script` | string | The script's path, absolute or as the config resolved it. |
| `reason` | string | The opt-in it ran under: `--trust-repo` or `DEADHEAD_TRUST_REPO=1`. |

## SkippedFile

```json
{ "path": "src/parser.c", "reason": "generated_marker", "line": 1 }
```

| Field | Type | Meaning |
| --- | --- | --- |
| `path` | string | The file, as the walk found it under the scanned root. |
| `reason` | string | `linguist_generated`, `linguist_vendored`, `generated_marker` or `too_large`. |
| `attributes` | string | With `linguist_generated` or `linguist_vendored`: the `.gitattributes` that marks the file. |
| `line` | integer | With `generated_marker`: the 1-based line of the comment carrying the marker. |
| `bytes`, `limit` | integers | With `too_large`: the file's size and the `max_file_bytes` it exceeds. |

## Order

deadhead sorts the findings, so the same scan prints the same JSON at any thread count. Every
finding without a `distance` comes first, then the clone clusters, widest `distance` first,
so the clusters a reviewer most needs to see lead their group. Within each group the sort
keys, in turn, are:

1. the anchor's file and line,
2. the metric,
3. the full location list,
4. the value,
5. the kind,
6. the band,
7. the `suppressed` flag,
8. the percentile.

A finding's own locations keep the order its pass gave them, since the first one is the
anchor.

The [MCP `check` tool](mcp.md#check) reorders its document most severe first, for an agent
that acts on the first findings: every unsuppressed `"high"` finding, then `"warn"`, then
`"ok"`, then the suppressed ones, each group in the order above. A reader that loads the
document sorts it back.

Dendro.jl does not sort: it emits findings in pass order, the per-file findings file by
file and then each corpus pass in turn, its clone passes ranked by the same distance it
keeps off the finding.
