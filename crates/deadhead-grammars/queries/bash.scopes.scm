; Bash lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Function
; names hoist to the enclosing scope so a sibling reference resolves.

; --- Scope regions ---
(program) @scope
(function_definition) @scope

; --- Function names (hoisted) ---
(function_definition name: (word) @definition.function)

; --- Variable bindings ---
; A top-level assignment binds a global. Bash scopes variables dynamically, so a bare
; assignment or an `export` inside a function writes the global of that name, and only
; `local`, `declare` and `typeset` bind the function's own. One declared without a value
; often exists for a callee to write through dynamic scope, as zsh's `_arguments` writes
; `state` and `line`, so only an assigned one is a binding. A command's environment prefix
; (`IFS=: read`) binds for that command alone.
((variable_assignment name: (variable_name) @definition.local) @_assignment
  (#not-has-ancestor? @_assignment function_definition)
  (#not-has-parent? @_assignment command))
; A variable the shell reads itself, for word splitting, the locale or `getopts`, is set
; locally to change what the function's commands do, never to be expanded.
((declaration_command ["local" "declare" "typeset"]
  (variable_assignment name: (variable_name) @definition.local)) @_declaration
  (#has-ancestor? @_declaration function_definition)
  (#not-match? @definition.local "^(IFS|LANG|LANGUAGE|LC_[A-Z]+|TZ|OPTIND|OPTERR|GLOBIGNORE|TIMEFORMAT|PS4)$"))

; --- References ---
; A variable use is an expansion (`$x`, `${x}`), whose `variable_name` is the
; reference; a `word` covers command names and bare arguments. An assignment's own
; `variable_name` is also a definition, so the resolver skips it as a use; an assignment
; that binds nothing, writing a global from a function, is no use either.
(word) @reference
((variable_name) @reference
  (#not-has-parent? @reference variable_assignment))
