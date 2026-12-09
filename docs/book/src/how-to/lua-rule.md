# How to write a Lua rule

This guide adds a rule of your own to a repository, written in Lua, for a reading the
built-in rules do not make. A script reads each file's syntax tree and returns either a
value per function or the nodes it fires at. From there deadhead treats the findings as it
treats a built-in rule's, suppression and the gate included.

Write a pattern rule first if a tree-sitter query can match what you are after: it needs
no code and no trust. Reach for a script when the reading needs a loop, a count or a
comparison a query cannot express.

## Decide between a flag and a scalar

A flag fires at nodes. Each node it returns is one finding, at the severity you declare.
Choose a flag when any occurrence is worth a look, such as a `return` whose value is a
conditional expression.

A scalar returns a count for each unit, a function or a run of top-level code. deadhead
scores the count against the band you declare and against the corpus percentile, as it
does `cyclomatic`. Choose a scalar when the question is how much, such as how many calls
a function makes.

## Declare the scripts

Add a `[scripts.<name>]` table to the repository's `.deadhead.toml` for each rule. The name
is the metric the findings report under and the name a `deadhead-ignore` directive spells,
so it takes ASCII letters, digits and `_` only.

```toml,file=.deadhead.toml
[scripts.call_count]
script = "lint/call_count.lua"
description = "Calls a function makes."
kind = "scalar"
band = [3, 6]
scope = "callable"

[scripts.returned_ternary]
script = "lint/returned_ternary.lua"
description = "A return whose value is a conditional expression."
```

`script` is resolved against the directory of the file that declares it. A scalar needs
`kind = "scalar"` and a `band`. `scope = "callable"` scores functions alone and leaves
top-level code out. A flag needs neither, and reports at `warn` unless it sets
`severity = "high"`. [Lua scripting API](../reference/lua.md#configuration) lists every
key.

## Write the scalar

A script is a chunk returning a module table. The table declares the tree layout it was
written against, and defines `measure`, which takes the file's tree:

```lua,file=lint/call_count.lua
local M = { layout = 3 }

function M.measure(t)
  local out = {}
  for u = 0, t:unit_count() - 1 do
    local root = t:unit_node(u)
    local calls = 0
    for n = root, t:subtree_end(root) - 1 do
      if t:is(n, "call") then
        calls = calls + 1
      end
    end
    out[u + 1] = calls
  end
  return out
end

return M
```

A scalar returns one non-negative integer per unit, in `t:unit_count()` order. Units and
node ids count from 0, Lua arrays from 1, hence `out[u + 1]`. A node's subtree is the id
range from the node up to `t:subtree_end(n)`, so a numeric `for` walks it.

`t:is(n, "call")` asks whether the language's query tagged the node as a call. Ask about
concepts, never about a grammar's node type names, and the same script reads every
language deadhead parses. [Lua scripting API](../reference/lua.md#concepts) lists the
concepts.

## Write the flag

A flag returns the node ids it fires at:

```lua,file=lint/returned_ternary.lua
local M = { layout = 3 }

function M.measure(t)
  local out = {}
  for i = 0, t:tagged_count("ternary") - 1 do
    local n = t:tagged("ternary", i)
    local parent = t:parent(n)
    if parent ~= nil and t:is(parent, "return") then
      out[#out + 1] = n
    end
  end
  return out
end

return M
```

`t:tagged_count` and `t:tagged` walk only the nodes carrying one concept, which is cheaper
than visiting the whole tree when the concept is rare.

## Trust the scripts and run them

deadhead skips a repository's scripts until you record their hashes, since a script runs
with your user's permissions. A scan before that reports them as skipped and exits 0:

```console
$ deadhead check src
No findings.
warning: script rule(s) skipped, so they reported nothing:
  `call_count` (/path/to/project/lint/call_count.lua): not trusted; run `deadhead trust /path/to/project` once you have read it
  `returned_ternary` (/path/to/project/lint/returned_ternary.lua): not trusted; run `deadhead trust /path/to/project` once you have read it
```

Each skipped script also prints a `warning:` line on stderr.

Read the scripts, then trust them and scan again. `call_count` stays under its band, so
only `--all` lists its readings:

```console
$ deadhead trust
trusted scripts under /path/to/project:
  lint/call_count.lua
  lint/returned_ternary.lua
$ deadhead check src
src/shipping.py:10  returned_ternary (warn)
src/shipping.py:15  returned_ternary (warn)
src/shipping.py:24  returned_ternary (warn)
```

`call_count` stays quiet: no function reaches its band, and four functions are too few for
it to rank one against the others.

Trust follows the bytes. An edit to a script skips it again until you rerun
`deadhead trust`. While you edit your own scripts, pass `--trust-repo` to run them for one
scan without recording anything. [Script trust](../explanation/trust.md) explains the
model, and how CI opts in.

## Read a corpus at once

A per-file rule sees one file. To compare files, declare a corpus pass with
`stage = "corpus"`. Its script defines `run`, which takes the whole corpus and returns a
list of findings:

```toml,file=.deadhead.toml
[scripts.call_count]
script = "lint/call_count.lua"
kind = "scalar"
band = [3, 6]
scope = "callable"

[scripts.returned_ternary]
script = "lint/returned_ternary.lua"

[scripts.crowded_file]
script = "lint/crowded_file.lua"
description = "Definitions in one file."
stage = "corpus"
kind = "scalar"
band = [3, 5]
```

```lua,file=lint/crowded_file.lua
local M = { layout = 3 }

function M.run(c)
  local out = {}
  for f = 0, c:file_count() - 1 do
    local first, stop = c:file_units(f)
    local callables = 0
    for u = first, stop - 1 do
      if c:is_callable(u) then
        callables = callables + 1
      end
    end
    out[#out + 1] = { value = callables, file = f, line = 1 }
  end
  return out
end

return M
```

Each finding names where it sits, here a file and a line, and a scalar's finding carries
its `value`. The corpus also reads the reference graph, the file graph and every active
rule's readings. [Lua scripting API](../reference/lua.md#deadheadcorpus) lists them.

```console,excerpt
$ deadhead trust
$ deadhead check src
src/shipping.py:1  crowded_file 4 (warn)
src/shipping.py:10  returned_ternary (warn)
```

The report goes on as before. `shipping.py` defines four functions, past the band's `warn`
of 3.

## Read a script error

deadhead fails the scan and exits 1 when a script raises an error or returns something it
cannot read. It never skips the file and carries on, since the file would then read clean.
The message names the file being measured, the rule and the script, then Lua's error and
traceback:

```lua,file=lint/call_count.lua
local M = { layout = 3 }

function M.measure(t)
  local out = {}
  for u = 0, t:unit_count() - 1 do
    out[u + 1] = t:is(t:unit_node(u), "calls") and 1 or 0
  end
  return out
end

return M
```

```console,status=1
$ deadhead check --trust-repo src
error: src/orders.py: rule `call_count` (script /path/to/project/lint/call_count.lua): runtime error: .../lint/call_count.lua:6: deadhead.tree: unknown concept calls
stack traceback:
	[C]: in ?
	[C]: in function 'error'
	deadhead/tree.lua:119: in upvalue 'concept'
	deadhead/tree.lua:238: in method 'is'
	.../lint/call_count.lua:6: in function <.../lint/call_count.lua:3>
```

deadhead checks each script before it reads any file. The scan fails there on a chunk
that does not compile, declares another `layout`, or lacks `measure`. [Lua scripting API](../reference/lua.md#errors) lists the
errors and what each one means.

## Accept or retune a finding

A script rule is an ordinary rule from here on. Suppress one finding with
`# deadhead-ignore: returned_ternary` as [How to suppress a finding](suppression.md)
describes. Turn a rule off in `[rules]`, or move a scalar's band in `[bands]`, by its
name, as [Configuration file](../reference/configuration.md) describes.
