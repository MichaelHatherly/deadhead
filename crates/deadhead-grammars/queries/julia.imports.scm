; Julia linkage. A third per-language query feeding the corpus binding graph:
; @module marks a namespace region and @module.name its name, so a nested `module`
; is told apart from an ordinary scope (both are @scope in the scopes query).
; @include.path is the literal path of an `include(...)` call, the splice edge that
; joins two files into one module. @export marks each name an `export` or `public`
; statement lists, the module's public surface a dead-code search roots from. Node types
; match tree-sitter-julia.

; --- Namespace regions ---
(module_definition name: (identifier) @module.name) @module

; --- Public surface: `export` and `public` statements name the module's API ---
(export_statement (identifier) @export)
(public_statement (identifier) @export)

; --- include("path") splice ---
(call_expression
  (identifier) @_inc
  (argument_list (string_literal) @include.path)
  (#eq? @_inc "include"))

; --- include(joinpath(@__DIR__, "a", "b.jl")) splice: the argument list, when every
; argument is a plain literal after an optional leading @__DIR__ ---
(call_expression
  (identifier) @_inc
  (argument_list
    (call_expression
      (identifier) @_join
      (argument_list) @include.path))
  (#eq? @_inc "include")
  (#eq? @_join "joinpath")
  (#match? @include.path "^\\((@__DIR__\\s*,\\s*)?(\"[^\"$\\\\,]*\"\\s*,\\s*)*\"[^\"$\\\\,]*\"\\s*\\)$"))
