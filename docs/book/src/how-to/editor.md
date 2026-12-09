# How to run deadhead in your editor

This guide connects `deadhead lsp` to an editor, so findings show as diagnostics while you
type. It assumes `deadhead` is on your `PATH`; check with `deadhead --version` in the shell your
editor starts from.

The server analyses the whole workspace folder, whatever file you open. It reads unsaved
text from the buffers you have open and the files on disk for the rest. One edit can change
a finding in a file you never opened, so read the editor's workspace-wide problem list as
well as the current buffer. [Language server](../reference/lsp.md) documents what the server
sends.

## Neovim

Neovim 0.11 and later configure a language server with `vim.lsp.config` and start it with
`vim.lsp.enable`. Add this to your `init.lua`:

```lua
vim.lsp.config('deadhead', {
  cmd = { 'deadhead', 'lsp' },
  filetypes = {
    'c', 'cpp', 'go', 'java', 'javascript', 'julia', 'lua',
    'php', 'python', 'ruby', 'rust', 'sh', 'typescript',
  },
  root_markers = { '.deadhead.toml', '.git' },
})
vim.lsp.enable('deadhead')
```

Neovim starts the server when you open a file of one of the listed types, rooted at the
nearest directory holding `.deadhead.toml` or `.git`. Drop any filetype you don't want deadhead
on. Run `:checkhealth vim.lsp` to see the client attached, and `:lua vim.diagnostic.setqflist()`
to list every file's findings.

To pass options, add `init_options`:

```lua
vim.lsp.config('deadhead', {
  init_options = { debounceMs = 500 },
})
```

## Helix

Helix runs every language server a language lists. Declare the server once, then add it to
each language you want it on, in `~/.config/helix/languages.toml` or the project's
`.helix/languages.toml`:

```text
[language-server.deadhead]
command = "deadhead"
args = ["lsp"]

[[language]]
name = "python"
language-servers = ["ty", "ruff", "jedi", "pylsp", "deadhead"]
```

`language-servers` replaces the language's default list, so copy the defaults in front of
`deadhead`. `hx --health python` prints the current list, and marks each server it finds on
`PATH`. Repeat the `[[language]]` table for each language. Helix lists diagnostics for the
whole workspace with `space` `D`.

To pass options, add a `config` table to the server. Helix sends it as the
`initializationOptions`:

```text
[language-server.deadhead]
command = "deadhead"
args = ["lsp"]
config = { debounceMs = 500 }
```

## VS Code

VS Code needs an extension to start a language server. deadhead ships none, so use a generic
client. [Generic LSP Client](https://marketplace.visualstudio.com/items?itemName=llllvvuu.llllvvuu-glspc)
(`llllvvuu.llllvvuu-glspc`) starts one server for one language. Install it, then set it in
the workspace's `.vscode/settings.json`:

```json
{
  "glspc.serverCommand": "deadhead",
  "glspc.serverCommandArguments": ["lsp"],
  "glspc.languageId": "python"
}
```

The extension starts the server when VS Code starts and sends it the documents of
`languageId`. The server scans the whole folder whatever that setting says, so the Problems
panel lists findings in every language. Only files of that language have their unsaved text
analysed; the others are read from disk when you save them.

The extension starts the server from the environment VS Code was started with. If VS Code
cannot find `deadhead`, set `glspc.environmentVariables` to
`{ "PATH": "/path/to/deadhead/dir:$PATH" }`. `glspc.initializationOptions` passes the server's
options.

## Let the repository's scripts run

When the repository's `.deadhead.toml` declares Lua scripts, the server skips each one until
you trust it. A warning sits on the config line naming the script. Read the scripts, then
run this from the repository:

```console
$ deadhead trust
no repository scripts to trust for .
```

The server watches the trust store and rescans when it changes, so you don't need to restart
the editor. To run the scripts without recording trust, start the server as
`deadhead lsp --trust-repo`. [Script trust](../explanation/trust.md) explains the policy.

## Choose the debounce

The server waits `debounceMs` after the last edit before it analyses, 300 ms by default.
On a large corpus, raise it so updates run less often during typing. Lower it, down to 0, to
see findings sooner on a small one. [Language
server](../reference/lsp.md#performance) lists update times for twelve open-source
projects.
