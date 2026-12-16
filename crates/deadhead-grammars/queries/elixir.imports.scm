; Elixir linkage. A module is named in its source, `defmodule A.B`, wherever its file sits,
; and any file reaches its public functions by that name, `A.B.f()`. @module marks a module
; and @module.name its name; a module inside another is named by both, `A.B.C` for `C`
; inside `A.B`.
((call target: (identifier) @_k (arguments . (alias) @module.name) (do_block)) @module
 (#any-of? @_k "defmodule" "defprotocol"))

; `alias A.B` binds `B` to the module, `alias A.B, as: C` binds `C`, and `alias A.{B, C}`
; binds each of `B` and `C`. @import marks the statement, @import.from the modules it names
; and @import.alias the name it binds them to, read as its last component.
((call target: (identifier) @_k (arguments . [(alias) (dot)] @import.from @import.alias))
 @import
 (#eq? @_k "alias")
 (#not-match? @import ",\\s*as:"))
((call
   target: (identifier) @_k
   (arguments
     . (alias) @import.from
     (keywords (pair key: (keyword) @_as value: (alias) @import.alias))))
 @import
 (#eq? @_k "alias")
 (#match? @_as "^as:"))

; `import A.B` brings the module's public functions in under their own names.
((call target: (identifier) @_k (arguments . (alias) @import.from)) @import
 (#eq? @_k "import"))
