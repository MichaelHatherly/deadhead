# Script trust

A `.deadhead.toml` can declare Lua scripts: rules, corpus passes and query predicates. deadhead
runs a script inside its own process, and a script can do anything Lua can. deadhead does not
sandbox it. This page explains when deadhead agrees to run a script, why, and what the report
shows when it refuses.

## Why a repository script needs trust

Cloning a repository and scanning it should not run code from that repository. Without a
check, `deadhead check` in a fresh clone, or an editor that starts `deadhead lsp` when it opens
the folder, would run every script the clone's config names. The author of that config may
be a stranger.

deadhead therefore trusts a repository script on first use, by hash. `deadhead trust` records
the blake3 hash of every script the config declares, once you have read them. A scan runs a
script only while its bytes still hash to the recorded value. An edited script, from a pull
or from a colleague's branch, stops running until you read the change and trust it again.

A script in your user-global config, `~/.config/deadhead/config.toml` by default, always runs.
You wrote that file yourself, and no clone can change it.

## What a trust record holds

The trust store is a TOML file, `trust.toml` beside the user-global config, so
`~/.config/deadhead/trust.toml` by default. `DEADHEAD_TRUST_STORE` names another file. Each
table is a root: the canonical directory of the config that declared the scripts. For a
discovered `.deadhead.toml` that is the repository's top level. Each key is a script's path
relative to the root, or its canonical path when it lies outside the root, and each value is
its hash.

```text
["/work/shop"]
"lint/nocommit.lua" = "b7d331a23e307ff16fb86531fef6f2fde72ead3510c806d1984feb2658cc9696"
```

`deadhead trust` replaces everything recorded under the root with the scripts the config
declares now. When the config drops a script, the script loses its trust at the same time.

A config passed with `--config <FILE>` needs trust like a repository's, and its root is the
directory holding `FILE`. A skipped script's message names the command that trusts it:
`deadhead trust <dir>` for a discovered `.deadhead.toml`, `deadhead trust --config <FILE>` for
any other file.

## Trust in practice

This repository declares one flag rule, `nocommit`, which flags any comment holding the word
`nocommit`:

```toml,file=.deadhead.toml
[scripts.nocommit]
script = "lint/nocommit.lua"
severity = "high"
description = "A comment marks code that must not be merged."
```

```lua,file=lint/nocommit.lua
local M = { layout = 3 }

function M.measure(t)
  local hits = {}
  for n in t:nodes("comment") do
    if t:text(n):find("nocommit", 1, true) then
      hits[#hits + 1] = n
    end
  end
  return hits
end

return M
```

```python,file=src/refunds.py
def refund(order):
    # nocommit: check the refund window first
    return order.total
```

Before `deadhead trust`, the scan skips the rule. stderr carries one warning per skipped
script, and the report closes with the list:

```console
$ deadhead check src
warning: rule `nocommit` (script /work/shop/lint/nocommit.lua) did not run: not trusted; run `deadhead trust /work/shop` once you have read it
No findings.
warning: script rule(s) skipped, so they reported nothing:
  `nocommit` (/work/shop/lint/nocommit.lua): not trusted; run `deadhead trust /work/shop` once you have read it
```

Read the script, then record it. `--list` prints every root in the store with its scripts
and hashes:

```console
$ deadhead trust
trusted scripts under /work/shop:
  lint/nocommit.lua
$ deadhead trust --list
/work/shop
  lint/nocommit.lua  b7d331a23e307ff16fb86531fef6f2fde72ead3510c806d1984feb2658cc9696
```

The rule now runs, and its high-severity finding fails the gate:

```console,status=1
$ deadhead check --check src
src/refunds.py:2  nocommit (high)
```

Once the script changes, the scan skips it again, and the reason says so: "changed since it
was trusted; run `deadhead trust /work/shop` once you have read the change". `deadhead untrust`
forgets every script recorded under the repository's root:

```console
$ deadhead untrust
untrusted scripts under /work/shop
```

`deadhead config show` prints the resolved config with one `# skipped:` comment per script a
scan would skip, so the output stays valid TOML.

## Running a repository's scripts for one run

A CI runner starts with an empty trust store, so every repository script would be skipped
there. The job already runs code from the repository it checked out: its build and its
tests. Running the repository's Lua scripts adds nothing to what the job trusts, so deadhead
lets the run opt in without recording anything.

Opt in with the `--trust-repo` flag, which every command that scans takes, or with
`DEADHEAD_TRUST_REPO=1` in the environment. The flag wins when both are present. `0` or an
empty value leaves the decision to the store, and any other value is an error. The opt-in
covers every script in the run's resolved config that would otherwise need trust, a
`--config` file's included, since the same command line names both. It never writes the
store.

deadhead reports each script that ran under the opt-in, so the run's output still says
which code ran unvetted:

```console
$ deadhead check --trust-repo src
warning: rule `nocommit` (script /work/shop/lint/nocommit.lua) ran without recorded trust: trusted for this run by --trust-repo
src/refunds.py:2  nocommit (high)
note: script rule(s) ran without recorded trust, under a run-wide opt-in:
  `nocommit` (/work/shop/lint/nocommit.lua): trusted for this run by --trust-repo
```

[How to gate CI on deadhead](../how-to/gating.md#run-the-projects-scripts-in-ci) puts this in
a workflow.

## What a skipped script looks like

Every output names a skipped or opted-in script. deadhead never drops one silently.

| Output | Skipped script | Opted-in script |
| --- | --- | --- |
| stderr | `warning: rule ... did not run: <reason>` | `warning: rule ... ran without recorded trust: <reason>` |
| `--format text` | closing `warning: script rule(s) skipped` list | closing `note: script rule(s) ran without recorded trust` list |
| `--format github` | one `::warning title=deadhead: skipped script::` command with no file | one `::notice title=deadhead: untrusted script::` command with no file |
| `--format json` | an entry in `skipped_scripts` | an entry in `opted_in_scripts` |
| language server | a warning diagnostic on the `.deadhead.toml` line naming the script, and one `window/showMessage` | an information diagnostic on that line |
| MCP `check` | the closing list in the text, and `skipped_scripts` in the JSON block | the closing list, and `opted_in_scripts` |

Each JSON entry holds the rule's name, the script's path and the reason:

```json
"skipped_scripts": [
  {
    "rule": "nocommit",
    "script": "/work/shop/lint/nocommit.lua",
    "reason": "not trusted; run `deadhead trust /work/shop` once you have read it"
  }
]
```

The language server and the MCP server pick up a `deadhead trust` run while they are running.
The language server watches the trust store file and rescans when it changes. The MCP
server compares the store's bytes before each tool call. Neither needs a restart.

A query predicate is a script too. When an untrusted predicate cannot run, deadhead skips
every pattern rule whose query calls it, in every language, and lists each under its own
name with a reason naming the predicate. Running such a rule partway would make it read as
finding less.

## Why a skipped script does not fail the gate

A skipped script leaves `deadhead check --check` passing. Failing the gate instead would
fail every CI run of a repository that declares scripts until someone opted in, and that
failure would say nothing about the code. The skipped list carries the status. Every format prints
it, so a reviewer can see that a rule did not run.

An unreadable trust store is different. `deadhead check` fails the scan naming the
file, since the policy it would apply is unknown. The language server and the MCP server
keep serving and run no repository script. The language server shows the error as a
message, and the MCP server adds a warning to each `check` result.
