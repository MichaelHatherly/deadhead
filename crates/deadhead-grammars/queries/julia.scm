; Julia node identification. Each pattern tags a construct deadhead measures with a
; capture naming the concept. A short-form `f(x) = expr` is an assignment whose
; left side resolves to a call signature, possibly through `::T` / `where` wrappers,
; so each wrapper combination is an explicit alternative anchored to the assignment's
; first child. The combinations share one root pattern because tree-sitter analyses a
; pattern's steps at compile time once per occurrence, and Julia's expression steps
; cost about a millisecond each on every scan.

; A `function … end` whose signature is a call delimits its own body, so an empty one is
; an empty implementation; @requires_body marks that for `empty_body`. A bare `function f
; end` has a name but no call signature: a forward declaration of a zero-method generic
; function, a contract, not flagged. The call may be wrapped in `::`/`where`, the same
; signature shapes the short-form and qualified-name patterns enumerate.
(function_definition) @function
(function_definition (signature [
  (call_expression)
  (typed_expression [(call_expression) (where_expression (call_expression))])
  (where_expression [(call_expression) (typed_expression (call_expression))])
])) @requires_body
(assignment . [
  (call_expression)
  (typed_expression . [(call_expression) (where_expression . (call_expression))])
  (where_expression . [(call_expression) (typed_expression . (call_expression))])
]) @function @short_function

; A qualified definition `Module.method(...)` names the unit by its final
; component, not the module the lexical scan would reach first. Capture the field
; identifier of the call target's `field_expression`, across the same signature and
; short-form shapes the `@function` patterns enumerate.
(function_definition (signature (call_expression . (field_expression (_) (identifier) @def_name))))
(function_definition (signature (where_expression (call_expression . (field_expression (_) (identifier) @def_name)))))
(assignment . [
  (call_expression . (field_expression (_) (identifier) @def_name))
  (typed_expression . [
    (call_expression . (field_expression (_) (identifier) @def_name))
    (where_expression . (call_expression . (field_expression (_) (identifier) @def_name)))
  ])
  (where_expression . [
    (call_expression . (field_expression (_) (identifier) @def_name))
    (typed_expression . (call_expression . (field_expression (_) (identifier) @def_name)))
  ])
])

; A functor definition `(o::Foo)(x)` makes the type `Foo` callable and is named by it, not
; by the instance variable the lexical scan reaches first. One pattern on the call head
; covers every signature shape above: a callable's name is never read from its body, and
; enumerating the shapes would add a fifth to Julia's query compile time on every scan.
(call_expression . (parenthesized_expression [(typed_expression (_) [(identifier) @def_name (parametrized_type_expression . (identifier) @def_name)]) (unary_typed_expression [(identifier) @def_name (parametrized_type_expression . (identifier) @def_name)])]))

; An operator method `+(a, b)`, `Base.:(==)(a, b)` or `(+)(a, b)` is named by the operator,
; not by its first parameter. One pattern on the call head, as for a functor.
(call_expression . [
  (operator) @def_name
  (parenthesized_expression . (operator) @def_name)
  (field_expression (_) (quote_expression [(operator) @def_name (parenthesized_expression . (operator) @def_name)]))
])

[(if_statement) (elseif_clause) (for_statement) (while_statement)
 (ternary_expression) (catch_clause)] @decision

(elseif_clause) @continuation

; A handler nests its body; the `try` around it adds no nesting, after SonarSource.
[(if_statement) (for_statement) (while_statement) (catch_clause)] @nesting

; `&&` and `||` are named (operator) nodes, distinguished only by text.
((operator) @short_circuit (#any-of? @short_circuit "&&" "||"))

(argument_list) @parameter

; The `;` separating positional from keyword parameters.
(argument_list ";" @keyword_boundary)

; A parameter's name, anchored to a definition's signature so a call site's
; arguments never match. Julia reuses `argument_list` for both, so each signature
; wrapper (`::T`, `where`) repeats the same parameter shapes: a plain name, a typed
; name, a default (an inner assignment), a typed default, and a slurp. An unnamed
; dispatch-only parameter (`::Int`, a `unary_typed_expression`) has no name to tag.
;
; The list is written `(_ …)`, the call's second named child, where `(argument_list …)`
; would name it. The grammar makes the two the same node: a call is its callee, an
; immediately following `(`, then the list. `argument_list` is an alias of
; `tuple_expression`, so tree-sitter's compile-time analysis of each step under it walks
; every tuple's parse states, about 8 ms a time, and the ten here cost 70 ms a scan.
(function_definition (signature [
  (call_expression . (_) . (_ [
    (identifier) @parameter_name
    (typed_expression . (identifier) @parameter_name)
    (assignment . [(identifier) @parameter_name (typed_expression . (identifier) @parameter_name)])
    (splat_expression (identifier) @parameter_name)
  ]))
  (typed_expression (call_expression . (_) . (_ [
    (identifier) @parameter_name
    (typed_expression . (identifier) @parameter_name)
    (assignment . [(identifier) @parameter_name (typed_expression . (identifier) @parameter_name)])
    (splat_expression (identifier) @parameter_name)
  ])))
  (where_expression (call_expression . (_) . (_ [
    (identifier) @parameter_name
    (typed_expression . (identifier) @parameter_name)
    (assignment . [(identifier) @parameter_name (typed_expression . (identifier) @parameter_name)])
    (splat_expression (identifier) @parameter_name)
  ])))
  (where_expression (typed_expression (call_expression . (_) . (_ [
    (identifier) @parameter_name
    (typed_expression . (identifier) @parameter_name)
    (assignment . [(identifier) @parameter_name (typed_expression . (identifier) @parameter_name)])
    (splat_expression (identifier) @parameter_name)
  ]))))
  (typed_expression (where_expression (call_expression . (_) . (_ [
    (identifier) @parameter_name
    (typed_expression . (identifier) @parameter_name)
    (assignment . [(identifier) @parameter_name (typed_expression . (identifier) @parameter_name)])
    (splat_expression (identifier) @parameter_name)
  ]))))
]))
(assignment . [
  (call_expression . (_) . (_ [
    (identifier) @parameter_name
    (typed_expression . (identifier) @parameter_name)
    (assignment . [(identifier) @parameter_name (typed_expression . (identifier) @parameter_name)])
    (splat_expression (identifier) @parameter_name)
  ]))
  (typed_expression . (call_expression . (_) . (_ [
    (identifier) @parameter_name
    (typed_expression . (identifier) @parameter_name)
    (assignment . [(identifier) @parameter_name (typed_expression . (identifier) @parameter_name)])
    (splat_expression (identifier) @parameter_name)
  ])))
  (where_expression . (call_expression . (_) . (_ [
    (identifier) @parameter_name
    (typed_expression . (identifier) @parameter_name)
    (assignment . [(identifier) @parameter_name (typed_expression . (identifier) @parameter_name)])
    (splat_expression (identifier) @parameter_name)
  ])))
  (where_expression . (typed_expression . (call_expression . (_) . (_ [
    (identifier) @parameter_name
    (typed_expression . (identifier) @parameter_name)
    (assignment . [(identifier) @parameter_name (typed_expression . (identifier) @parameter_name)])
    (splat_expression (identifier) @parameter_name)
  ]))))
  (typed_expression . (where_expression . (call_expression . (_) . (_ [
    (identifier) @parameter_name
    (typed_expression . (identifier) @parameter_name)
    (assignment . [(identifier) @parameter_name (typed_expression . (identifier) @parameter_name)])
    (splat_expression (identifier) @parameter_name)
  ]))))
])

(block) @body

(catch_clause) @catch
; A handler whose only statement is `nothing` returns what an empty one does, so it
; swallows the error the same way.
(catch_clause (block (identifier) @trivial_body (#eq? @trivial_body "nothing")))
(catch_clause . (identifier) @catch_name)

[(line_comment) (block_comment)] @comment

(identifier) @name

(return_statement) @return

(finally_clause) @finally

(call_expression) @call

; A call's target name: the called identifier, or a qualified call's final name
; (`Base.push!` counts as `push!`). Feeds the `fan_out` scalar; the signature's own
; call shape is excluded there by name.
(call_expression . (identifier) @callee)
(call_expression . (field_expression (_) (identifier) @callee))

(binary_expression) @binary_expr

; Julia spells a binary operator as a named child of the expression, unlike the
; other grammars where it is anonymous. Tag it so operand-counting can exclude it.
(binary_expression (operator) @operator)

(if_statement) @conditional

; NPath dispatches on construct family. Julia has no switch.
[(for_statement) (while_statement)] @loop
(ternary_expression) @ternary
(try_statement) @try

[(return_statement) (break_statement) (continue_statement)] @terminal

; Where top-level code lives: the file, and a module's body. A module body holds
; statements the same way the file does, so a package's main file is read rather than
; skipped as one large declaration.
(source_file) @toplevel
(module_definition (block) @toplevel)

; A top-level form that declares rather than executes. A run of top-level code breaks
; at one, so a type or a macro is never folded into the code around it.
[(struct_definition) (abstract_definition) (macro_definition) (module_definition)] @declaration

; A string's literal text, which a clone reads as part of the one literal node.
([(string_literal) (command_literal) (prefixed_string_literal) (prefixed_command_literal)]
  [(content) (escape_sequence)] @literal_text)

; A write to a variable or place, which changes state rather than yielding a value. Julia's
; `assignment` node also holds a keyword argument and a named-tuple field.
[(assignment) (compound_assignment_expression)] @assignment
