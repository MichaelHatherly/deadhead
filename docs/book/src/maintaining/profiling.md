# Profiling

A scan opens a `tracing` span around each of its phases. With no subscriber installed the
spans cost one disabled check each, so an ordinary run pays nothing for them. Two switches
install one.

## The phase table

`deadhead check --timings` prints one row per phase to stderr once the run is done, and leaves
stdout as it would be without the flag:

```console
$ deadhead check --timings --no-cache --threads 4 src
```

A row holds a phase's wall time in seconds and how many times it ran. Rows appear in the
order their phase first started, indented under the phase that was running at the time.
A row's time includes the rows indented under it. The last row is the whole run.

```text
phase                               wall s  count
prepare_scan                         0.058      1
  config                             0.004      1
  walk                               0.032      1
  compile                            0.022      1
digest                               0.288      1
...
near_duplicate                       0.029      1
  near_clones                        0.029      1
    clone_units                      0.007      1
    near_pairs                       0.021      1
...
render                               0.001      1
total                                0.457
```

The phases, in scan order:

| Phase | What runs |
| --- | --- |
| `prepare_scan` | resolving the config and scripts (`config`), walking the roots (`walk`), compiling each language's queries (`compile`) |
| `digest` | reading every file, then parsing, querying and measuring it, or loading its digest from the cache; one row per step under it: `read`, `cache_load`, `parse`, `flatten`, `queries` (one walk running the concept, scopes and imports queries together), `bindings`, `patterns`, `drop_tree`, `subtrees`, `measure`, `suppressions`, `cache_store` |
| `reference_indices` | indexing the configured libraries |
| `baseline` | the per-language distributions percentiles are read against |
| `file_findings` | every file's per-unit and flag findings |
| one row per corpus pass | `duplicate`, `near_duplicate`, `reimplementation`, `unnatural`, `misplaced` and the rest, named by the metric each reports; a scripted pass by its name |
| `symbols`, `linkage` | the corpus symbol table and cross-file name resolution |
| `unit_graph`, `communities`, `within_adjacency`, `within_communities`, `file_graph`, `module_placement` | the graphs and partitions the placement and layout passes read |
| `exact_clones`, `near_clones` (`clone_units`, `near_pairs`) | the clone clusters, with the near-miss pass split into extracting units and finding pairs; `near_pairs` splits into building the candidate index (`prefix_index`) and deciding the candidates (`verdicts`), once per language |
| `cross_index` | the library near pass's candidate index, under `library_near_duplicate`, once per language |
| `unmatched_patterns`, `sort` | the pattern rules no file matched, and ordering the findings |
| `render`, `cache_publish`, `cache_evict` | writing the report, merging the run's digest cache pack into the index, and trimming the cache to its cap |

The rows under `digest` run once per file on every worker thread, so they sum thread time:
at `--threads 4` they add up to about four times `digest`'s own wall time. Read them as
shares of the work, not as a wall-clock split. A configured library's files add to the same rows.

Several passes share the corpus intermediates, built once by whichever pass reads them first.
A shared intermediate's row therefore sits under that first pass, and its time counts toward
that pass and no other.

Machine load moves these numbers by up to a factor of two. Compare two builds back to back,
at a fixed `--threads`, and read the table for shares and orders of magnitude.

## A Chrome trace

`DEADHEAD_TRACE=<file>` writes every span to `file` in the Chrome trace format, which
[Perfetto](https://ui.perfetto.dev) and `chrome://tracing` open. It works with any
subcommand and alongside `--timings`:

```console
$ DEADHEAD_TRACE=trace.json deadhead check --no-cache src
```

The trace keeps each span with its thread, so it shows what the table sums away: which
phases overlap and how long each one ran.
