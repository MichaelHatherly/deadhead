; TypeScript node identification. The default switch branch has its own node type
; and is excluded from @decision.

[(function_declaration) (function_expression) (arrow_function)
 (method_definition) (generator_function_declaration)] @function

; A concise arrow `x => expr` has an expression body, not a statement block. Marking
; the arrow short-form routes `function_body` to that expression, which always does
; work, so a concise arrow never reads as an empty body. A block-bodied arrow keeps
; its `@body` block and is unaffected.
(arrow_function) @short_function

[(if_statement) (for_statement) (for_in_statement) (while_statement)
 (do_statement) (switch_case) (ternary_expression) (catch_clause)] @decision

; Cognitive complexity charges a multi-way branch once, at its @multiway construct,
; and nothing at the @arm cases cyclomatic counts as @decision paths.
(switch_case) @arm
(switch_statement) @multiway

; A handler nests its body; the `try` around it adds no nesting, after SonarSource.
[(if_statement) (for_statement) (for_in_statement) (while_statement)
 (do_statement) (switch_statement) (catch_clause)] @nesting

; An `else if` is an `if` inside the `else`, continuing the chain rather than nesting in it.
(else_clause (if_statement) @continuation)

["&&" "||" "??"] @short_circuit

; Only a callable's own list is its signature: a function type in a generic bound, and a
; nested callable inside a bare `x => ...`, carry lists of their own. A bare arrow's
; lone parameter is its list.
(function_declaration parameters: (formal_parameters) @parameter)
(function_expression parameters: (formal_parameters) @parameter)
(arrow_function parameters: (formal_parameters) @parameter)
(method_definition parameters: (formal_parameters) @parameter)
(generator_function_declaration parameters: (formal_parameters) @parameter)
(arrow_function parameter: (identifier) @parameter)

; A `this` parameter types the receiver the call binds and takes no argument.
(formal_parameters . (required_parameter pattern: (this)) @receiver)

; A parameter's name identifier: required, optional, and rest forms, plus the bare
; single-parameter arrow that carries no parameter list. A destructuring pattern
; introduces no single name and is not tagged. Only a callable's own list is read: a
; function type or signature in a return annotation names nothing the code binds.
(function_declaration
  parameters: (formal_parameters [
    (required_parameter pattern: (identifier) @parameter_name)
    (optional_parameter pattern: (identifier) @parameter_name)
    (required_parameter pattern: (rest_pattern (identifier) @parameter_name))]))
(function_expression
  parameters: (formal_parameters [
    (required_parameter pattern: (identifier) @parameter_name)
    (optional_parameter pattern: (identifier) @parameter_name)
    (required_parameter pattern: (rest_pattern (identifier) @parameter_name))]))
(arrow_function
  parameters: (formal_parameters [
    (required_parameter pattern: (identifier) @parameter_name)
    (optional_parameter pattern: (identifier) @parameter_name)
    (required_parameter pattern: (rest_pattern (identifier) @parameter_name))]))
(method_definition
  parameters: (formal_parameters [
    (required_parameter pattern: (identifier) @parameter_name)
    (optional_parameter pattern: (identifier) @parameter_name)
    (required_parameter pattern: (rest_pattern (identifier) @parameter_name))]))
(generator_function_declaration
  parameters: (formal_parameters [
    (required_parameter pattern: (identifier) @parameter_name)
    (optional_parameter pattern: (identifier) @parameter_name)
    (required_parameter pattern: (rest_pattern (identifier) @parameter_name))]))
(generator_function
  parameters: (formal_parameters [
    (required_parameter pattern: (identifier) @parameter_name)
    (optional_parameter pattern: (identifier) @parameter_name)
    (required_parameter pattern: (rest_pattern (identifier) @parameter_name))]))
(arrow_function parameter: (identifier) @parameter_name)

; A parameter property (`private readonly x: T`) declares and assigns a field by
; existing. A constructor holding one does its work in the signature, so an empty
; body is not an empty implementation, and the name is never an unused parameter.
[
  (required_parameter (accessibility_modifier))
  (required_parameter (override_modifier))
  (required_parameter "readonly")
  (optional_parameter (accessibility_modifier))
  (optional_parameter (override_modifier))
  (optional_parameter "readonly")
] @init

(statement_block) @body

; A switch arm holds its statements directly, with no body node, so a rule reading a
; statement run reads the arm too.
[(switch_case) (switch_default)] @statements

(catch_clause) @catch
(catch_clause parameter: (identifier) @catch_name)

(comment) @comment

(identifier) @name

; Name a unit by its defining name, not the first identifier the lexical scan
; reaches: an arrow callback or function expression is otherwise labelled by its first
; parameter. A bare anonymous arrow stays unnamed. A bound name sits in the declarator,
; outside the callable, and the binding passes read it as the definition of that unit.
(function_declaration name: (identifier) @def_name)
(method_definition name: (property_identifier) @def_name)
(variable_declarator name: (identifier) @def_name
  value: [(arrow_function) (function_expression)])

; A name bound to a value. Cohesion reads what the value holds as the name's, since the
; value is no unit of its own.
(variable_declarator name: (identifier) value: (_)) @binder

(return_statement) @return

(finally_clause) @finally

(call_expression) @call

; A call's target name: the called identifier, or a member call's property name.
(call_expression function: (identifier) @callee)
(call_expression function: (member_expression property: (property_identifier) @callee))

(binary_expression) @binary_expr

; A switch arm holds its statements directly, a block only sometimes, so comparing the
; block arms alone would call two empty arms among different ones duplicates. `npath`
; reads the switch as a @switch.
(if_statement) @conditional

; The statement an `if` arm or a loop runs, a block or a bare statement: `npath` reads it as
; a path, never as condition.
[(if_statement consequence: (_) @branch) (else_clause (_) @branch)
 (for_statement body: (_) @branch) (for_in_statement body: (_) @branch)
 (while_statement body: (_) @branch) (do_statement body: (_) @branch)]

; NPath construct families.
[(for_statement) (for_in_statement) (while_statement) (do_statement)] @loop
(switch_statement) @switch
[(switch_case) (switch_default)] @case
(ternary_expression) @ternary
(try_statement) @try

[(return_statement) (break_statement) (continue_statement) (throw_statement)] @terminal

; A string's literal text, which a clone reads as part of the one literal node.
[(string_fragment) (escape_sequence)] @literal_text

; A write to a variable or place, which changes state rather than yielding a value.
[(assignment_expression) (augmented_assignment_expression) (update_expression)] @assignment
