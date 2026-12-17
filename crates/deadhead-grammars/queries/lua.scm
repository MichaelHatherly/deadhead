; Lua node identification. Each pattern tags a construct deadhead measures with a capture
; naming the concept. Lua has no switch, no ternary and no exception syntax: `pcall` is an
; ordinary call.

[(function_declaration) (function_definition)] @function

; A `function ... end` delimits its body, so an absent block is an empty body.
[(function_declaration) (function_definition)] @requires_body

[(if_statement) (elseif_statement) (for_statement) (while_statement)
 (repeat_statement)] @decision

(elseif_statement) @continuation

[(if_statement) (for_statement) (while_statement) (repeat_statement)] @nesting

; `and` and `or` are anonymous keyword tokens inside a binary expression.
(binary_expression operator: ["and" "or"] @short_circuit)

(parameters) @parameter
(parameters name: (identifier) @parameter_name)

(block) @body

(comment) @comment

(identifier) @name

; A function named through a table, `function M.f()` or `function M:f()`, is named by its
; last component, as a caller writes it.
(function_declaration name: (dot_index_expression field: (identifier) @def_name))
(function_declaration name: (method_index_expression method: (identifier) @def_name))

; An anonymous function bound to a name, by `local f = function`, `M.f = function` or a
; table field, carries its name on its binder. A `<const>` after the name leaves the name
; ending its list.
(assignment_statement
  (variable_list . name: (identifier) @def_name . (attribute)? @name_attribute .)
  (expression_list . value: (function_definition) .))
(assignment_statement
  (variable_list . name: (dot_index_expression field: (identifier) @def_name) .)
  (expression_list . value: (function_definition) .))
(field name: (identifier) @def_name value: (function_definition))

; `;` separates statements and runs nothing.
(empty_statement) @trivial_body

(return_statement) @return

(function_call) @call

; A call's target name: the called identifier, or a field or method call's final name.
(function_call name: (identifier) @callee)
(function_call name: (dot_index_expression field: (identifier) @callee))
(function_call name: (method_index_expression method: (identifier) @callee))

(binary_expression) @binary_expr

(if_statement) @conditional
(if_statement (else_statement) @default_arm)

; NPath construct families.
[(for_statement) (while_statement) (repeat_statement)] @loop

[(return_statement) (break_statement)] @terminal
; A statement calling `error` raises and never returns. A program can rebind the global, as
; Go cannot rebind `panic`, but rarely does. A call inside an expression, `x or error(m)`,
; ends nothing.
([(block (function_call name: (identifier) @_callee) @terminal)
  (chunk (function_call name: (identifier) @_callee) @terminal)]
  (#eq? @_callee "error"))

; A `goto` lands on a label, so the code after a label is reachable.
(label_statement) @jump_target

; A string's literal text, which a clone reads as part of the one literal node.
[(string_content) (escape_sequence)] @literal_text

; A write to a variable or place, which changes state rather than yielding a value. A
; `local` declaration binds a fresh name, as JavaScript's `const` does, and writes nothing.
[(block (assignment_statement) @assignment) (chunk (assignment_statement) @assignment)]
