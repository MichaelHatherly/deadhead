# How to gate CI on deadhead

This guide sets up a CI job that fails when a change makes the code worse, and annotates
the pull request with what it found. It assumes `deadhead` runs on the CI machine and the
repository is a git checkout.

## Choose the floor or the ratchet

`deadhead check --check` is the error floor. It keeps only the error-severity findings,
every finding at the `high` absolute band, and exits 1 when any remain. Nothing in it
depends on the corpus percentile, so a clean codebase passes and stays passing whatever
else it is scanned beside.

```console
$ deadhead check --check src
No findings.
```

If the codebase is clean today, gate on the floor and stop here.

If it is not, the floor fails from the first run. Gate on the ratchet instead: add
`--since` with the branch the change will merge into.

```console
$ deadhead check --check --since origin/main src
No findings.
```

`--since` reports the floor of the working tree minus the floor at that revision, so only
the error-severity findings the change introduced fail the build. deadhead scores both sides
under the working tree's config, so retuning a band in `.deadhead.toml` never reads as a
regression on its own. A finding that predates the revision is not reported, even on a line
the change touched. A file the change moved or renamed keeps its findings, since deadhead pairs
renames as `git diff` does, untracked files included, and reads the base under the old path.

`--since` and `--base` ask different questions, and naming both is a usage error. `--base`
scopes the report to the lines a change touched; `--since` asks which error-severity
findings are new.

## Annotate the pull request

Add `--format github` to print each finding as a GitHub Actions workflow command. GitHub
records each one as a check annotation: a `high` finding as an error, any other as a
warning. An annotation shows inline on the diff when its line is part of the change, and
in the run's Checks tab otherwise.

```console
$ deadhead check --check --since origin/main --format github src
```

A failing run prints lines like this one:

```text
::error file=src/receipts.py,line=7,title=deadhead%3A empty_catch::empty_catch (high)
```

One command now gates and annotates. To annotate warnings as well, without failing on
them, run a second step with `--base` and no `--check`:

```console
$ deadhead check --base origin/main --format github src
```

## Write the workflow

The ratchet reads the base revision from the git object database, so the checkout needs
the history behind it. Fetch the whole history:

```yaml
name: deadhead

on:
  pull_request:

jobs:
  deadhead:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0
      - name: Install deadhead
        run: cargo install --locked --git https://github.com/MichaelHatherly/deadhead deadhead
      - name: Gate
        run: deadhead check --check --since origin/${{ github.base_ref }} --format github src
```

Replace `src` with the paths your project scans. List several to scan them as one corpus.

deadhead reads git through libgit2, so the job needs no `git` binary on the runner, and the
ratchet touches neither the worktree nor the index. deadhead reads the base revision's tree
directly, so `export-ignore` attributes do not apply: the base corpus is the same set of
files as the working tree's.

## Run the project's scripts in CI

A repository's `.deadhead.toml` can declare Lua scripts. On a developer's machine they run
only once `deadhead trust` has recorded their hashes. A CI runner has no trust store, so a
scan there skips every repository script and lists it in the report.

The CI job runs code from the repository it checked out anyway, so opt in for the run:
pass `--trust-repo`, or set `DEADHEAD_TRUST_REPO=1` in the job's environment. The report then
lists every script that ran under the opt-in. [Command line](../reference/cli.md#deadhead-trust)
documents `deadhead trust`, and [Script trust](../explanation/trust.md) explains what the
opt-in vouches for.

## Know what counts as new

The ratchet matches a finding against the base by what the finding is about, never by line,
so an unrelated edit above a function does not make its findings new.

| Metrics | The ratchet matches on | New when |
| --- | --- | --- |
| any per-function scalar or flag | metric, file and unit | the base has no match |
| `low_cohesion`, `scattered`, `split_audience`, `hub` | the file | its value rises |
| `incoherent_package` | the directory | its value rises |
| `misplaced`, `distant_definition` | the owning unit | its value rises |
| `duplicate`, `near_duplicate`, `reimplementation` | the cluster's members | it gains a copy |
| `back_edge`, `dependency_cycle`, `divisible_package` | the exact set of sites | it gains a site |

The ratchet passes a clone cluster that lost a copy. For a proposed edit such as a back
edge, one more reference to cut is a new finding. The base also keeps the exact clones a
larger clone or a near pair hid there, so a block shared by two near-duplicate functions is
not new when an edit pulls the functions apart and the block reports on its own.

## Accept a finding the gate reports

When the gate reports something that is fine in context, accept it in the code with a
`deadhead-ignore` directive. A suppressed finding lifts the gate. [How to suppress a
finding](suppression.md) covers the directives and path ignores.
