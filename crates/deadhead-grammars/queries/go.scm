; Go node identification. Go has no finally construct, so that concept has no
; pattern. The default switch branch has its own node type and is excluded from
; @decision.

[(function_declaration) (method_declaration)] @function

[(if_statement) (for_statement) (expression_case) (type_case)
 (communication_case)] @decision

; Cognitive complexity charges a multi-way branch once, at its @multiway construct,
; and nothing at the @arm cases cyclomatic counts as @decision paths.
[(expression_case) (type_case) (communication_case)] @arm
[(expression_switch_statement) (type_switch_statement) (select_statement)] @multiway

[(if_statement) (for_statement) (expression_switch_statement)
 (type_switch_statement) (select_statement)] @nesting

; An `else if` is an `if` as the `else` branch, continuing the chain rather than nesting in it.
(if_statement alternative: (if_statement) @continuation)

["&&" "||"] @short_circuit

; A method's receiver is a parameter_list ahead of its signature's, so only the
; signature's list is tagged for parameter_count to read.
(function_declaration parameters: (parameter_list) @parameter)
(method_declaration parameters: (parameter_list) @parameter)

; A parameter's name identifier, covering a grouped declaration's every name and
; the variadic form. The method receiver is a parameter_list too, so an unused
; receiver name is tagged like any parameter. Only a declaration's own lists are read:
; a function type in the result names nothing the code binds, and a named result is
; an output, not a parameter.
(function_declaration
  parameters: (parameter_list [
    (parameter_declaration name: (identifier) @parameter_name)
    (variadic_parameter_declaration name: (identifier) @parameter_name)]))
(method_declaration
  receiver: (parameter_list [
    (parameter_declaration name: (identifier) @parameter_name)
    (variadic_parameter_declaration name: (identifier) @parameter_name)]))
(method_declaration
  parameters: (parameter_list [
    (parameter_declaration name: (identifier) @parameter_name)
    (variadic_parameter_declaration name: (identifier) @parameter_name)]))

; A block holds its statements in a `statement_list`; that list is a body too, so a rule
; reading a body's statements finds them. The block stays the function's body.
(block) @body
(block (statement_list) @body)

; A switch or select arm holds its statements in a `statement_list` with no block around
; it, so a rule reading a statement run reads that list too.
[
  (expression_case (statement_list) @statements)
  (type_case (statement_list) @statements)
  (communication_case (statement_list) @statements)
  (default_case (statement_list) @statements)
]

(comment) @comment

(identifier) @name

; Name a unit by its defining name, not the first identifier the lexical scan
; reaches: a method's receiver variable precedes its name.
(function_declaration name: (identifier) @def_name)
(method_declaration name: (field_identifier) @def_name)

(return_statement) @return

(call_expression) @call

; A call's target name: the called identifier, or a selector call's field name.
(call_expression function: (identifier) @callee)
(call_expression function: (selector_expression field: (field_identifier) @callee))

(binary_expression) @binary_expr

; A switch arm holds its statements directly, a block only sometimes, so comparing the
; block arms alone would call two empty arms among different ones duplicates. `npath`
; reads the switch as a @switch.
(if_statement) @conditional

; NPath construct families. Go has no ternary or try construct. The default case has
; its own node type, so it joins @case explicitly.
(for_statement) @loop
[(expression_switch_statement) (type_switch_statement) (select_statement)] @switch
[(expression_case) (type_case) (communication_case) (default_case)] @case

[(return_statement) (break_statement) (continue_statement)] @terminal
; The `panic` builtin never returns. A library exit such as `os.Exit` is a name a program
; can rebind, so it ends nothing.
((expression_statement (call_expression function: (identifier) @_callee)) @terminal
  (#eq? @_callee "panic"))
; A Go label names a loop for `break` and `continue` as often as a `goto` target, so its
; statement is a jump target only when a `goto` names it.
(labeled_statement label: (label_name) @label)
(goto_statement (label_name) @goto)

; A string's literal text, which a clone reads as part of the one literal node.
[(interpreted_string_literal_content) (raw_string_literal_content) (escape_sequence)] @literal_text

; A write to a variable or place, which changes state rather than yielding a value.
[(assignment_statement) (short_var_declaration) (inc_statement) (dec_statement)] @assignment
