; Go linkage. A package's files share one namespace, so Go needs no import patterns; the
; directory model links them. Node types match tree-sitter-go.

; --- Entry points ---
; The runtime calls every package's `init` and package `main`'s `main`.
(source_file (function_declaration name: (identifier) @external_root (#eq? @external_root "init")))
(source_file
  (package_clause (package_identifier) @_package)
  (function_declaration name: (identifier) @external_root)
  (#eq? @_package "main")
  (#eq? @external_root "main"))
