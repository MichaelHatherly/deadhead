; Zig linkage. A file is a struct, and `const m = @import("a/b.zig")` binds it to `m`, so the
; importing file reaches the file's `pub` declarations as `m.f`. @import marks the binding,
; @import.from the path and @import.alias the name it binds. `const f = @import("b.zig").f`
; brings the one declaration under its own name, @import.name. A package such as `std`
; names no file in the corpus.
(variable_declaration
  .
  (identifier) @import.alias
  .
  (builtin_function
    (builtin_identifier) @_import
    (arguments . (string (string_content) @import.from) .))
  (#eq? @_import "@import")) @import

(variable_declaration
  .
  (identifier) @_local
  .
  (field_expression
    object: (builtin_function
      (builtin_identifier) @_import
      (arguments . (string (string_content) @import.from) .))
    member: (identifier) @import.name)
  (#eq? @_import "@import")
  (#eq? @_local @import.name)) @import

; --- Entry points ---
; The linker hands an `export` declaration to code outside the program, and the runtime
; calls the root file's `main`.
(function_declaration "export" name: (identifier) @external_root)
(variable_declaration "export" . (identifier) @external_root)
(source_file (function_declaration name: (identifier) @external_root (#eq? @external_root "main")))
