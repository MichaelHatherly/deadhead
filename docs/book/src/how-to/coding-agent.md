# How to give a coding agent deadhead

This guide gives a coding agent deadhead's findings through the Model Context Protocol, so it
can check its own edits as it makes them. `deadhead mcp` serves three tools over stdio:
`check`, `explain` and `graph`. [MCP tools](../reference/mcp.md) documents them. The steps
use Claude Code. Any other MCP client takes the same command for a stdio server.

In Claude Code, the plugin in [How to use deadhead with Claude Code](claude-code.md) registers
this server for you and adds hooks that report findings after each edit.

## Add the server

From the repository's top level, register `deadhead mcp` with Claude Code:

```sh
claude mcp add deadhead -- deadhead mcp
```

Everything after `--` is the command Claude Code runs. `deadhead mcp` serves the directory it
starts in, and Claude Code starts it in the project directory. To serve another directory,
name it: `-- deadhead mcp --root /path/to/repo`.

The default scope, `local`, keeps the server to you in this project. To share it with
everyone who clones the repository, add `-s project`, which writes `.mcp.json` at the top
level for you to commit. Claude Code asks each user to approve a project server before it
first starts it.

Check that Claude Code reaches it:

```sh
claude mcp get deadhead
```

`Status: ✔ Connected` means the server started and answered. `claude mcp remove deadhead`
removes it again.

## Tell the agent when to call it

The server's own instructions tell the agent to call `check` after an edit and `explain`
before acting on a finding. To make it part of the project's routine, add a line to the
project's `CLAUDE.md`:

```markdown
After editing code, call the deadhead `check` tool with `base` set to `origin/main` and
paths set to the files you changed. Judge each finding against the code before acting.
```

With `base`, `check` keeps only findings an edit since that revision touched, by the rule
[`deadhead check --base`](../reference/cli.md#--base) follows. Those are
the findings the agent's edit could have caused. Without it, the agent sees every finding in
the paths it named, old ones included.

The server keeps its analysis between calls. Each call hashes every file again and parses
only those whose bytes changed, so calling `check` after every edit stays cheap.

## Decide how the repository's scripts run

When the repository's `.deadhead.toml` declares Lua scripts, the server skips each one nobody
has trusted. Every `check` result says which scripts it skipped and names the command that
would let them run. Choose one of two ways to let them run.

To run the scripts you have read, trust them from a shell:

```console
$ deadhead trust
no repository scripts to trust for .
```

The server rereads the trust store before each call, so the next `check` runs them, with no
restart. An edited script stops running until you trust it again.

To run every repository script without recording trust, register the server with the
opt-in:

```sh
claude mcp add deadhead -- deadhead mcp --trust-repo
```

Use the opt-in only where you would run the repository's code anyway. An agent with write
access can edit a script, and under `--trust-repo` the next `check` runs the edit unread.
Each `check` result lists the scripts that ran this way. [Script
trust](../explanation/trust.md) explains the policy.

## Accept a finding

The server has no tool to suppress a finding. To accept one, the agent adds a
`deadhead-ignore` directive to the source, where the diff shows it to a reviewer. [How to
suppress a finding](suppression.md) covers the directives.
