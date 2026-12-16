; Lua linkage. A module is the table its file returns, and `local m = require("a.b")` binds
; that table to `m`, so the requiring file reaches the module's members as `m.f`. @import
; marks the binding, @import.from the module string and @import.alias the name it binds.
; A `require` whose result is not bound brings no name into scope.
(assignment_statement
  (variable_list . name: (identifier) @import.alias . (attribute)? .)
  (expression_list . value: (function_call
    name: (identifier) @_require
    arguments: (arguments . (string content: (string_content) @import.from) .)) .)
  (#eq? @_require "require")) @import
