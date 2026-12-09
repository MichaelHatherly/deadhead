# How to use deadhead with Claude Code

This guide gives Claude Code deadhead's findings while it edits, through the plugin in
`editors/claude-code`. The plugin reports the edited file's findings after every edit and
checks the working tree before the agent finishes. It also registers `deadhead mcp`, so the
agent can ask for findings whenever it wants them. The last section covers the language
server instead, and what it costs in Claude Code.

## Install the plugin

The plugin runs `deadhead` from your `PATH`. Check that the shell Claude Code starts from
finds it, then start Claude Code with the plugin directory from a deadhead checkout:

```sh
claude --plugin-dir /path/to/deadhead/editors/claude-code
```

To run another binary, a release build or a copy outside `PATH`, set `DEADHEAD_BIN` to its
path before you start Claude Code. Every command the plugin runs reads it:

```sh
DEADHEAD_BIN=/opt/deadhead/bin/deadhead claude --plugin-dir /path/to/deadhead/editors/claude-code
```

The hooks run through a shell, `sh` on macOS and Linux and Git Bash on Windows. Claude Code
falls back to PowerShell when Git Bash is missing, and PowerShell does not expand
`${DEADHEAD_BIN:-deadhead}`, so on Windows install Git for Windows first.

## Read what the agent sees after an edit

After each `Edit`, `Write` or `MultiEdit`, the plugin runs `deadhead hook claude-code
post-tool-use`. It scans the project the edited file belongs to, its repository's top
level, and adds the findings on that file to the agent's context. To see what the agent
reads, feed the hook the JSON Claude Code would send. Write a function with an empty
handler:

```python,file=src/config.py
def read_config(path):
    try:
        with open(path) as f:
            return f.read()
    except OSError:
        pass
```

Then run the hook on it:

```console
$ echo '{"cwd": ".", "tool_input": {"file_path": "src/config.py"}}' | deadhead hook claude-code post-tool-use
{"hookSpecificOutput":{"additionalContext":"deadhead: 1 finding in src/config.py after this edit:\nsrc/config.py:5:5: error: read_config: empty_catch (high) [empty_catch]","hookEventName":"PostToolUse"}}
```

Each line reads as the language server's diagnostic for the same finding. It gives the
place as `path:line:column`, then the severity, the message and the metric. The hook lists only what the server
publishes by default: findings an absolute band fires, without the suppressed ones and
without those fired by their percentile alone. Errors come first, then warnings, in both
lists and in the stop hook's. The hook cuts a long list
short of Claude Code's limit on hook context, and ends it with a count of the rest and the
`deadhead check` command that prints them.

From the second report on a file in a session, the hook marks what the edit introduced.
The header counts the new findings, `deadhead: 3 findings in src/util.ts after this edit, 1
new:`, or says `none new`, and each new finding's line comes first with `new: ` before it,
so the agent sees what its own edit caused without comparing lists. The first report on a
file has nothing to compare with, so it marks nothing and says so: `(the first report on it
this session, so none is marked new)`. A Claude Code event with no `session_id`, as in the
example above, keeps no state, so it never marks anything.

A clean file gets a line too, `deadhead: no findings in src/config.py after this edit.`, so
the agent sees a fix confirmed instead of inferring it from silence. The hook stays silent
for a file in no language deadhead reads, such as Markdown.

A finding with a site in another file as well, such as the other copy of a duplicate,
also shows for that file, under `deadhead: findings in other files that share a site with
src/copy.ts:`. Only the findings the edited file shares appear there, not the other file's
own.

After the lists come up to three more kinds of line. The first names what the edit cleared
since the hook last reported on the file, one line per finding, each read as its message was
when it was reported: `deadhead: cleared: double: unused_parameter label (high)`. The agent
sees a fix confirmed by name. A cleared finding that another file shared clears there too,
whichever copy the edit removed, and the hook says so with a line naming that file, read
as the finding was reported there: `deadhead: cleared in src/format.ts: formatRow: duplicated
in 2 places (high), copies in the same directory; also at src/copy.ts formatRow`. The
second names a finding the first time a `deadhead-ignore` directive accepts it in the
session, so the agent sees the directive hit the finding it meant: `deadhead: suppressed:
tryParseJson: empty_catch discards e (high)`. On later edits of the file it only counts them,
`deadhead: 1 suppressed by deadhead-ignore in src/util.ts.`. A directive naming a metric deadhead does not know gets a
warning line with its place, so a typo never passes for an accepted finding:

```text
deadhead: warning: src/util.ts:2: unknown metric `unused_locl` in suppression directive
```

The hook keys new and cleared findings as the ratchet does, by metric and the files and
units of their sites, so a value that moves within its band reads as neither. A flag's sites
carry no unit, so for a flag the key adds each site's enclosing callable and label: a second
unused parameter in a file is new, not the same finding as the first. It remembers
what it reported per Claude Code session, in `hooks/claude-code/<session_id>` under
deadhead's cache directory (`$DEADHEAD_CACHE_DIR`, or `deadhead` in the user cache directory).
Each file it reported on takes one small file there. A session nobody has edited in for a
week is removed on the next hook run.

The scan reads unchanged files from the [digest cache](../reference/cli.md#the-digest-cache),
so after the first edit the hook costs about what a warm `deadhead check` of the project does.
On a 300-file Rust project that is under a fifth of a second.

## Read what stops the agent finishing

When the agent is about to finish, the plugin runs `deadhead hook claude-code stop`. It asks
the ratchet's question, the one `deadhead check --since HEAD` gates on: does the working tree
have error findings that `HEAD` does not? If it does, the hook blocks the stop and hands the
agent the list as the reason:

```console
$ echo '{"cwd": ".", "stop_hook_active": false}' | deadhead hook claude-code stop
{"decision":"block","reason":"deadhead: the working tree adds 1 error that HEAD does not have, one line per site. Fix each one, or accept it with a deadhead-ignore directive a reviewer will see, such as `# deadhead-ignore: empty_catch` on its line or the line above, before you finish:\nsrc/config.py:5:5: error: read_config: empty_catch (high) [empty_catch]"}
```

The example directive names the first finding's metric, in that file's language's line
comment. When the listed files use more than one comment syntax, the reason gives one example
per syntax, each naming a file it applies to, such as `` `# deadhead-ignore: empty_catch` in
src/config.py or `// deadhead-ignore: duplicate` in src/copy.ts ``. A finding with several sites, such as a duplicate, gets a line at each copy, as the
language server publishes it, so the reason counts findings and sites apart: `adds 2 errors
at 4 sites` is two problems, one of them a duplicate listed at three copies.

The hook blocks once. When the agent tries to finish again, Claude Code marks the event
with `stop_hook_active` and the hook lets it go. The hook never traps the agent in a loop
over a finding it cannot or should not fix. Findings that `HEAD` already had never block, so an
agent working in an untidy repository is held only to what it added. Outside a git
repository the hook has no base to compare against and lets the agent finish. In a
repository with no commit yet, `HEAD` names nothing, so the hook fails and Claude Code shows
you the error instead of blocking.

## Ask for findings on demand

The plugin registers `deadhead mcp` as an MCP server named `deadhead`, started in the project
directory. Its `check` tool answers "what is left in this file?" at any point, which the
hooks only answer after an edit. Its text lists the same lines the hooks print, each
followed by the `explain: path:line:metric` identifier that asks the `explain` tool for the
finding's limits and sites. [How to give a coding agent deadhead](coding-agent.md) covers the
tools and how to tell the agent when to call them.

## Accept a finding

The plugin cannot suppress a finding, and neither can the agent through it. To accept one,
add a `deadhead-ignore` directive to the source, where the diff shows it to a reviewer.
[How to suppress a finding](suppression.md) covers the directives. A suppressed finding
leaves both hooks' lists; the post-edit hook names it once on its own line, then counts it.

## Use the language server instead

Claude Code can also run `deadhead lsp` as a plugin language server, and [How to run deadhead
in your editor](editor.md) covers the server. In Claude Code it reaches the agent
worse than the hooks do:

- Claude Code delivers diagnostics one tool call late, so the agent never sees what the
  last edit of a turn did.
- The agent cannot pull a file's current diagnostics, so after a fix it cannot ask which
  findings remain.
- Claude Code drops `relatedInformation`, so the server writes other sites into the message
  instead.

The server's advantage is that it stays warm: it holds every digest in memory and
re-analyses only what an edit changed, where each hook run starts a process and reads the
digest cache. Run the server when you want findings in the editor you read alongside the
agent. Run the plugin when you want the agent to act on them.
