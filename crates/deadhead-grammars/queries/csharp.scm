; C# node identification. Each pattern tags a construct deadhead measures with a capture
; naming the concept.

; A property or indexer with code in its accessors is one unit, its accessors together its
; body; an auto-property, `{ get; set; }`, runs nothing. A lambda stays part of the member
; holding it, as in Java.
[(method_declaration) (constructor_declaration) (destructor_declaration)
 (operator_declaration) (conversion_operator_declaration) (local_function_statement)] @function
(property_declaration accessors: (accessor_list (accessor_declaration body: (_)))) @function
(indexer_declaration accessors: (accessor_list (accessor_declaration body: (_)))) @function
[(property_declaration value: (arrow_expression_clause))
 (indexer_declaration value: (arrow_expression_clause))] @function

; An expression-bodied member, `int F() => x;`, has the expression as its body.
([(method_declaration) (constructor_declaration) (destructor_declaration)
  (operator_declaration) (conversion_operator_declaration) (local_function_statement)]
  body: (arrow_expression_clause)) @short_function
[(property_declaration value: (arrow_expression_clause))
 (indexer_declaration value: (arrow_expression_clause))] @short_function

[(if_statement) (for_statement) (foreach_statement) (while_statement) (do_statement)
 (conditional_expression) (catch_clause)] @decision

; A `default:` section and a discard arm, `_ =>`, are no decision. A section listing
; several labels counts once.
((switch_section) @decision (#match? @decision "^case"))
((switch_expression_arm) @decision (#not-match? @decision "^_\\s*=>"))

; Cognitive complexity charges a multi-way branch once, at its @multiway construct, and
; nothing at the @arm cases cyclomatic counts as @decision paths.
[(switch_section) (switch_expression_arm)] @arm
[(switch_statement) (switch_expression)] @multiway

; A handler nests its body; the `try` around it adds no nesting, after SonarSource.
[(if_statement) (for_statement) (foreach_statement) (while_statement) (do_statement)
 (switch_statement) (switch_expression) (catch_clause)] @nesting

; An `else if` is an `if` as the `else` branch, continuing the chain rather than nesting in it.
(if_statement alternative: (if_statement) @continuation)

(binary_expression operator: ["&&" "||" "??"] @short_circuit)

[(parameter_list) (bracketed_parameter_list)] @parameter

; A `params` array is written straight into the list, with no parameter node around it.
[(parameter name: (identifier) @parameter_name)
 (parameter_list name: (identifier) @parameter_name)]

; An extension method's first parameter, `this string s`, is bound by a call through a value.
((parameter (modifier) @_this) @receiver (#eq? @_this "this"))

(block) @body
(accessor_list) @body

; A switch section holds its statements directly, with no body node, so a rule reading a
; statement run reads the section too.
(switch_section) @statements

; A base or `this` constructor call runs before the body, so an empty body is no stub. An
; empty constructor taking no parameters sets who may construct the type, `private` to
; forbid it.
(constructor_initializer) @init
(constructor_declaration parameters: (parameter_list "(" . ")") @init)

(catch_clause) @catch
(catch_clause (catch_declaration name: (identifier) @catch_name))

; A `catch` naming no type catches everything thrown, as C++'s `catch (...)` does. A
; `when` filter narrows it.
((catch_clause) @broad_catch (#not-match? @broad_catch "^catch\\s*(\\(|when\\b)"))

(comment) @comment

(identifier) @name

; A unit is named by its declared name, past the attributes and return type before it.
(method_declaration name: (identifier) @def_name)
(constructor_declaration name: (identifier) @def_name)
(destructor_declaration name: (identifier) @def_name)
(local_function_statement name: (identifier) @def_name)
(property_declaration name: (identifier) @def_name)
(operator_declaration operator: _ @def_name)
(conversion_operator_declaration type: (_) @def_name)
(indexer_declaration "this" @def_name)

(return_statement) @return

(finally_clause) @finally

; An object creation, `new T()`, runs a constructor, as Java's does, and is no call.
(invocation_expression) @call

; A call's target name: the called identifier, a member call's name, either generic.
(invocation_expression function: [
  (identifier) @callee
  (generic_name . (identifier) @callee)
  (member_access_expression name: [(identifier) @callee (generic_name . (identifier) @callee)])])

(binary_expression) @binary_expr

; A switch section holds statements rather than a body, so comparing the sections holding a
; block alone would call two among different ones duplicates. `npath` reads the switch as
; a @switch.
(if_statement) @conditional

; The statement an `if` arm or a loop runs, a block or a bare statement: `npath` reads it as
; a path, never as condition.
[(if_statement consequence: (_) @branch) (if_statement alternative: (_) @branch)
 (for_statement body: (_) @branch) (foreach_statement body: (_) @branch)
 (while_statement body: (_) @branch) (do_statement body: (_) @branch)]

; NPath construct families.
[(for_statement) (foreach_statement) (while_statement) (do_statement)] @loop
[(switch_statement) (switch_expression)] @switch
[(switch_section) (switch_expression_arm)] @case
(conditional_expression) @ternary
(try_statement) @try

[(return_statement) (break_statement) (continue_statement) (throw_statement)
 (goto_statement)] @terminal
(yield_statement "break") @terminal
(labeled_statement) @jump_target

; Code compiled only under a symbol, which rules read through.
[(preproc_if) (preproc_elif) (preproc_else)] @conditional_block

; A string's literal text, which a clone reads as part of the one literal node.
[(string_literal_content) (string_content) (escape_sequence) (raw_string_content)
 (character_literal_content) (verbatim_string_literal)] @literal_text

; A write to a variable or place, which changes state rather than yielding a value.
(assignment_expression) @assignment
[(prefix_unary_expression ["++" "--"]) (postfix_unary_expression ["++" "--"])] @assignment
