; PHP node identification. The default switch branch has its own node type and is
; excluded from @decision.

[(function_definition) (method_declaration)] @function

[(if_statement) (else_if_clause) (for_statement) (foreach_statement)
 (while_statement) (do_statement) (case_statement) (conditional_expression)
 (catch_clause)] @decision

; Cognitive complexity charges a multi-way branch once, at its @multiway construct,
; and nothing at the @arm cases cyclomatic counts as @decision paths.
(case_statement) @arm
(switch_statement) @multiway

; A `match` arm is a decision like a `case`; `default` has its own node and is none.
(match_conditional_expression) @decision @arm
(match_expression) @multiway

(else_if_clause) @continuation

; A handler nests its body; the `try` around it adds no nesting, after SonarSource.
[(if_statement) (for_statement) (foreach_statement) (while_statement)
 (do_statement) (switch_statement) (match_expression) (catch_clause)] @nesting

; `else if` is an `if` inside the `else`, continuing the chain like `elseif` rather than
; nesting in it.
(else_clause body: (if_statement) @continuation)

["&&" "||" "??" "and" "or"] @short_circuit

(formal_parameters) @parameter

; A parameter's name, plain and variadic forms. A promoted parameter initializes a
; property by existing, so its name is never unused and is not tagged.
(formal_parameters [
  (simple_parameter name: (variable_name (name) @parameter_name))
  (variadic_parameter name: (variable_name (name) @parameter_name))
])

; A promoted constructor parameter does the constructor's work in the signature, so an
; empty body is not an empty implementation.
(property_promotion_parameter) @init

(compound_statement) @body
; An `if` arm may be a bare statement or a `:` block, which is the arm's body as a block is.
; An arm that is itself an `if` stays a conditional of its own, an `else if` its chain's.
([(if_statement body: (_) @body) (else_if_clause body: (_) @body)
  (else_clause body: (_) @body)]
 (#not-match? @body "^(?i:if)\\b"))

; A switch arm holds its statements directly, with no body node, so a rule reading a
; statement run reads the arm too.
[(case_statement) (default_statement)] @statements

(catch_clause) @catch
(catch_clause name: (variable_name) @catch_name)

; `catch (Throwable)` swallows errors as well as exceptions, plain or
; namespace-qualified. `catch (Exception)` is merely wide and not tagged.
(catch_clause type: (type_list (named_type (name) @broad_catch))
  (#eq? @broad_catch "Throwable"))
(catch_clause type: (type_list (named_type (qualified_name (name) @broad_catch)))
  (#eq? @broad_catch "Throwable"))

(comment) @comment

(name) @name

; Name a unit by its declared name, not the first name the lexical scan reaches: an
; attribute such as `#[Attr(1)]` precedes it.
(function_definition name: (name) @def_name)
(method_declaration name: (name) @def_name)

(return_statement) @return

(finally_clause) @finally

(function_call_expression) @call

; A call's target name: the called name, a namespaced call's final name, or a
; member call's method name.
(function_call_expression function: (name) @callee)
(function_call_expression function: (qualified_name (name) @callee))
(member_call_expression name: (name) @callee)

(binary_expression) @binary_expr

; A switch arm holds its statements directly, a block only sometimes, so comparing the
; block arms alone would call two empty arms among different ones duplicates. `npath`
; reads the switch as a @switch.
(if_statement) @conditional
(if_statement (else_clause) @default_arm)

; The statement an `if` arm or a loop runs, a block or a bare statement: `npath` reads it as
; a path, never as condition.
[(if_statement body: (_) @branch) (else_if_clause body: (_) @branch)
 (else_clause body: (_) @branch) (for_statement body: (_) @branch)
 (foreach_statement body: (_) @branch) (while_statement body: (_) @branch)
 (do_statement body: (_) @branch)]

; NPath construct families.
[(for_statement) (foreach_statement) (while_statement) (do_statement)] @loop
[(switch_statement) (match_expression)] @switch
[(case_statement) (default_statement) (match_conditional_expression)
 (match_default_expression)] @case
(conditional_expression) @ternary
(try_statement) @try

[(return_statement) (break_statement) (continue_statement)] @terminal

; `throw` is an expression wrapped in a statement; tag the statement so code after
; it in the same block reads as unreachable.
(expression_statement (throw_expression)) @terminal
(named_label_statement) @jump_target

; A string's literal text, which a clone reads as part of the one literal node.
[(string_content) (escape_sequence)] @literal_text

; A write to a variable or place, which changes state rather than yielding a value.
[(assignment_expression) (augmented_assignment_expression) (reference_assignment_expression) (update_expression)] @assignment
