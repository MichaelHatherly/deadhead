; Swift node identification. Each pattern tags a construct deadhead measures with a capture
; naming the concept.

; A computed property, or one with observers, is one unit named by the property. A closure
; stays part of the member holding it, as in Java.
[(function_declaration) (init_declaration) (deinit_declaration) (subscript_declaration)
 (protocol_function_declaration)] @function
(property_declaration computed_value: (computed_property)) @function
(property_declaration (willset_didset_block)) @function

[(if_statement) (guard_statement) (for_statement) (while_statement)
 (repeat_while_statement) (ternary_expression) (catch_block)] @decision

; A `default` entry is no decision. An entry listing several patterns counts once.
((switch_entry) @decision (#match? @decision "^case"))

; Cognitive complexity charges a multi-way branch once, at its @multiway construct, and
; nothing at the @arm cases cyclomatic counts as @decision paths.
(switch_entry) @arm
(switch_statement) @multiway

; A handler nests its body; the `do` around it adds no nesting, after SonarSource.
[(if_statement) (guard_statement) (for_statement) (while_statement)
 (repeat_while_statement) (switch_statement) (catch_block)] @nesting

; An `else if` is an `if` as the `else` branch, continuing the chain rather than nesting in it.
(if_statement (else) . (if_statement) @continuation)

(conjunction_expression op: _ @short_circuit)
(disjunction_expression op: _ @short_circuit)
(nil_coalescing_expression "??" @short_circuit)

; A callable holds its parameters directly, with no list around them.
(parameter) @bare_parameter
(parameter name: (simple_identifier) @parameter_name)

; A function's statements sit in a `statements` node inside its braces, as Go's statement
; list sits in its block; a branch's sit in it directly. Empty braces hold no `statements`.
(function_body) @body
(computed_property) @body
(willset_didset_block) @body
[(function_body (statements) @body) (computed_property (statements) @body)
 (computed_getter (statements) @body) (computed_setter (statements) @body)
 (willset_clause (statements) @body) (didset_clause (statements) @body)
 (if_statement (statements) @body) (guard_statement (statements) @body)
 (for_statement (statements) @body) (while_statement (statements) @body)
 (repeat_while_statement (statements) @body) (do_statement (statements) @body)
 (catch_block (statements) @body) (lambda_literal (statements) @body)]

; A switch entry holds its statements without a body of its own, so a rule reading a
; statement run reads the entry's too.
(switch_entry (statements) @statements)

; An empty initializer taking no parameters sets who may construct the type, `private` to
; forbid it.
(init_declaration "(" @init . ")")

(catch_block) @catch
(catch_block error: (pattern bound_identifier: (simple_identifier) @catch_name))
(catch_block error: (pattern (pattern bound_identifier: (simple_identifier) @catch_name)))

[(comment) (multiline_comment)] @comment

[(simple_identifier) (type_identifier)] @name

; A unit is named by its declared name: the name after `func`, an operator's symbol among
; them, or the keyword an initializer or subscript is declared by. A function's return type
; is a `name` too, so the field alone does not tell them apart.
(function_declaration "func" . _ @def_name)
(protocol_function_declaration "func" . _ @def_name)
(init_declaration "init" @def_name)
(deinit_declaration "deinit" @def_name)
(subscript_declaration "subscript" @def_name)
(property_declaration name: (pattern) @def_name)

((control_transfer_statement) @return (#match? @return "^return"))

; `defer { ... }` parses as a call to `defer` with a trailing closure. A call to an
; initializer, `Point(x: 0)`, reads as any other call.
((call_expression) @call (#not-match? @call "^defer\\s*\\{"))

; A call's target name: the called identifier, or a member call's name.
((call_expression . (simple_identifier) @callee) (#not-eq? @callee "defer"))
(call_expression
  . (navigation_expression suffix: (navigation_suffix suffix: (simple_identifier) @callee)))

[(additive_expression) (multiplicative_expression) (comparison_expression)
 (equality_expression) (conjunction_expression) (disjunction_expression)
 (nil_coalescing_expression) (bitwise_operation) (infix_expression)] @binary_expr

[(if_statement) (guard_statement)] @conditional

; NPath construct families.
[(for_statement) (while_statement) (repeat_while_statement)] @loop
(switch_statement) @switch
(switch_entry) @case
(ternary_expression) @ternary
(do_statement (catch_block)) @try

; `return`, `break`, `continue` and `throw`, and a call that never returns.
(control_transfer_statement) @terminal
((call_expression . (simple_identifier) @_callee) @terminal
  (#any-of? @_callee "fatalError" "preconditionFailure"))

; `#if`, `#else` and `#endif` sit among the statements they guard rather than around them,
; so the code after a directive may run though a jump before it ends one branch.
(directive) @jump_target

; A string's literal text, which a clone reads as part of the one literal node.
[(line_str_text) (multi_line_str_text) (str_escaped_char) (raw_str_part)
 (raw_str_end_part) (raw_str_continuing_indicator)] @literal_text

; A write to a variable or place, which changes state rather than yielding a value.
(assignment) @assignment
