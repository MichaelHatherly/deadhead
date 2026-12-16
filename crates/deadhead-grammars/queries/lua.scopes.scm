; Lua lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Parameters are
; not captured: they form no cross-function cohesion edge. A plain assignment binds
; nothing: it writes an enclosing local, or a global when none is in reach.

; --- Scope regions ---
; Every block scopes the locals declared in it. A `for` scopes its loop variables, which sit
; in its clause outside the block. A `repeat` body's locals reach its `until` condition, so
; the statement is the scope and its block none.
(chunk) @scope
(function_declaration) @scope
(function_definition) @scope
(for_statement) @scope
(repeat_statement) @scope
((block) @scope (#not-has-parent? @scope repeat_statement))

; --- Functions (hoisted) ---
(function_declaration name: (identifier) @definition.function)
; A function stored in a table, `function M.f()`, `function M:f()`, `M.f = function` or a
; table field, is a member: a caller reaches it as `M.f`, never by bare name.
(function_declaration name: (dot_index_expression field: (identifier) @definition.member.function))
(function_declaration name: (method_index_expression method: (identifier) @definition.member.function))
(assignment_statement
  (variable_list . name: (dot_index_expression field: (identifier) @definition.member.function) .)
  (expression_list . value: (function_definition) .))
(field name: (identifier) @definition.member.function value: (function_definition))

; --- Locals ---
; `local x = x` reads the enclosing `x` on its right, so a local binds after its statement.
; A module-level `local` is a definition of the file, as a function is: nothing outside the
; file reaches it, so an unused one is dead. A name starting `_` opts out: `_` discards a
; value, and every global access reads `_ENV`. A `<close>` local binds nothing: its scope's
; end runs its `__close`, so it is used without being read.
((variable_declaration
  [(variable_list name: (identifier) @definition.const . (attribute (identifier) @_attribute)?)
   (assignment_statement
     (variable_list name: (identifier) @definition.const . (attribute (identifier) @_attribute)?))]) @binds_after
  (#has-parent? @binds_after chunk)
  (#not-match? @definition.const "^_")
  (#not-eq? @_attribute "close"))
((variable_declaration
  [(variable_list name: (identifier) @definition.local . (attribute (identifier) @_attribute)?)
   (assignment_statement
     (variable_list name: (identifier) @definition.local . (attribute (identifier) @_attribute)?))]) @binds_after
  (#not-has-parent? @binds_after chunk)
  (#not-eq? @_attribute "close"))
(for_numeric_clause name: (identifier) @definition.local)
(for_generic_clause (variable_list name: (identifier) @definition.local))

; --- References ---
; A field's name after `.` or `:` reads the members; the table before it is a bare name. A
; table constructor's `name = value` key and a label name no variable.
((identifier) @reference
  (#not-has-parent? @reference dot_index_expression method_index_expression field
    label_statement goto_statement attribute parameters))
(dot_index_expression table: (identifier) @reference)
(method_index_expression table: (identifier) @reference)
(dot_index_expression field: (identifier) @reference.member)
(method_index_expression method: (identifier) @reference.member)
(field value: (identifier) @reference)
(field "[" name: (identifier) @reference)
