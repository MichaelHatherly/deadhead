; Java node identification. The default switch branch shares the switch_label node,
; so it adds one to @decision.

[(method_declaration) (constructor_declaration)] @function

[(if_statement) (for_statement) (enhanced_for_statement) (while_statement)
 (do_statement) (ternary_expression) (catch_clause)] @decision

; `default` is a switch_label too, and no decision.
((switch_label) @decision (#not-eq? @decision "default"))

; Cognitive complexity charges a multi-way branch once, at its @multiway construct,
; and nothing at the @arm cases cyclomatic counts as @decision paths.
(switch_label) @arm
(switch_expression) @multiway

; A handler nests its body; the `try` around it adds no nesting, after SonarSource.
[(if_statement) (for_statement) (enhanced_for_statement) (while_statement)
 (do_statement) (switch_expression) (catch_clause)] @nesting

; An `else if` is an `if` as the `else` branch, continuing the chain rather than nesting in it.
(if_statement alternative: (if_statement) @continuation)

["&&" "||"] @short_circuit

(formal_parameters) @parameter

; An explicit receiver, `void m(A this)`, is bound by the call.
(receiver_parameter) @receiver

; A parameter's name identifier, plain and spread forms.
(formal_parameters [
  (formal_parameter name: (identifier) @parameter_name)
  (spread_parameter (variable_declarator name: (identifier) @parameter_name))
])

(block) @body

; A switch arm holds its statements directly, with no body node, so a rule reading a
; statement run reads the arm too.
(switch_block_statement_group) @statements

(catch_clause) @catch
(catch_clause (catch_formal_parameter name: (identifier) @catch_name))

; `catch (Throwable t)` swallows errors and interrupts, not just exceptions. A
; multi-catch tags when Throwable is among its types.
(catch_clause (catch_formal_parameter (catch_type (type_identifier) @broad_catch))
  (#eq? @broad_catch "Throwable"))

[(line_comment) (block_comment)] @comment

(identifier) @name

; Name a unit by its declared name, not the first identifier the lexical scan
; reaches: a leading annotation (`@Deprecated`) precedes it.
(method_declaration name: (identifier) @def_name)
(constructor_declaration name: (identifier) @def_name)

(return_statement) @return

(finally_clause) @finally

(method_invocation) @call

; A call's target name.
(method_invocation name: (identifier) @callee)

(binary_expression) @binary_expr

; A switch arm holds statements, an expression or a block, so comparing the block arms
; alone would call two empty arms among different ones duplicates. `npath` reads the
; switch as a @switch.
(if_statement) @conditional

; The statement an `if` arm or a loop runs, a block or a bare statement: `npath` reads it as
; a path, never as condition. The bare `_` matches the empty statement `;`, an anonymous node.
[(if_statement consequence: _ @branch) (if_statement alternative: _ @branch)
 (for_statement body: _ @branch) (enhanced_for_statement body: _ @branch)
 (while_statement body: _ @branch) (do_statement body: _ @branch)]

; NPath construct families. A switch case body is a statement group (colon form) or a
; rule (arrow form).
[(for_statement) (enhanced_for_statement) (while_statement) (do_statement)] @loop
(switch_expression) @switch
[(switch_block_statement_group) (switch_rule)] @case
(ternary_expression) @ternary
(try_statement) @try

[(return_statement) (break_statement) (continue_statement) (throw_statement)] @terminal

; A string's literal text, which a clone reads as part of the one literal node.
[(string_fragment) (multiline_string_fragment) (escape_sequence)] @literal_text

; A write to a variable or place, which changes state rather than yielding a value.
[(assignment_expression) (update_expression)] @assignment
