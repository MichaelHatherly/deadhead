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
     . [(alias) (dot)] @import.from
     (keywords (pair key: (keyword) @_as value: (alias) @import.alias))))
 @import
 (#eq? @_k "alias")
 (#match? @_as "^as:"))

; `require A.B, as: C` binds `C` as an alias does.
((call
   target: (identifier) @_k
   (arguments
     . [(alias) (dot)] @import.from
     (keywords (pair key: (keyword) @_as value: (alias) @import.alias))))
 @import
 (#eq? @_k "require")
 (#match? @_as "^as:"))

; `import A.B` brings the module's public functions in under their own names. An `only:`
; list, @import.listed, keeps those it names as @import.name, none for `only: []`, and an
; `except:` list drops the name and arity each @import.hidden pair, `f: 1`, names.
((call target: (identifier) @_k (arguments . [(alias) (dot)] @import.from)) @import
 (#eq? @_k "import"))
((call
   target: (identifier) @_k
   (arguments
     . [(alias) (dot)]
     (keywords (pair key: (keyword) @import.listed value: (list)))))
 (#eq? @_k "import")
 (#match? @import.listed "^only:"))
((call
   target: (identifier) @_k
   (arguments
     . [(alias) (dot)]
     (keywords
       (pair
         key: (keyword) @_only
         value: (list (keywords (pair key: [(keyword) @import.name
                                            (quoted_keyword (quoted_content) @import.name)])))))))
 (#eq? @_k "import")
 (#match? @_only "^only:"))
((call
   target: (identifier) @_k
   (arguments
     . [(alias) (dot)]
     (keywords
       (pair
         key: (keyword) @_except
         value: (list (keywords (pair) @import.hidden))))))
 (#eq? @_k "import")
 (#match? @_except "^except:"))

; Each part of a call after its `do` starts again from the aliases and imports in force
; before the call, so @import.clause ends the reach of a statement in the `do` part.
[(else_block) (rescue_block) (catch_block) (after_block)] @import.clause
