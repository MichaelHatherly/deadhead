; Rust node identification. Rust has no finally construct, so that concept has no
; pattern. A bare trailing expression is the idiomatic return and has no node, so
; @return tags only an explicit `return`.

(function_item) @function

[(if_expression) (while_expression) (for_expression) (loop_expression)] @decision

; A match is exhaustive, so of its arms one is the default and the rest are decisions,
; whether the last is `_`, a binding or a variant: every arm after the first is tagged.
(match_block (match_arm) . (match_arm) @decision)
(match_block (match_arm) . [(line_comment) (block_comment)]+ . (match_arm) @decision)

; Cognitive complexity charges a multi-way branch once, at its @multiway construct,
; and nothing at the @arm cases cyclomatic counts as @decision paths.
(match_arm) @arm
(match_expression) @multiway

[(if_expression) (while_expression) (for_expression) (loop_expression)
 (match_expression)] @nesting

; An `else if` is an `if` inside the `else`, continuing the chain rather than nesting in it.
(else_clause (if_expression) @continuation)

["&&" "||"] @short_circuit

; Only a function's own list is its signature: an `Fn(..)` bound in its generics carries a
; list of its own ahead of it.
(function_item parameters: (parameters) @parameter)

; A method's receiver, `&self` or `self: Box<Self>`, is bound by the call.
(function_item parameters: (parameters . [(self_parameter) (parameter pattern: (self))] @receiver))

; A parameter's name identifier. `self` and destructuring patterns introduce no
; simple name and are not tagged; closure parameters belong to no unit. Only a
; function's own list is read: a function pointer type names nothing the code binds.
; An `#[allow(..unused..)]` or `#[expect(..unused..)]` attribute declares a parameter
; unused on purpose; it sits beside the parameter in the list, so the name is tagged
; when the parameter comes first or follows anything else.
(function_item parameters: (parameters . (parameter pattern: (identifier) @parameter_name)))
(function_item parameters: (parameters (_) @_previous . (parameter pattern: (identifier) @parameter_name))
  (#not-match? @_previous "^#\\[\\s*(allow|expect)\\s*\\([^\\]]*unused"))

; A function taking no arguments does its work in its bounds, which the compiler checks at
; each call: `fn assert_send_sync<T: Send + Sync>() {}` asserts a property of a type, so
; its empty body is not an empty implementation.
(function_item
  type_parameters: (type_parameters (type_parameter bounds: (trait_bounds) @init))
  parameters: (parameters) @_parameters
  (#match? @_parameters "^\\(\\s*\\)$"))
(function_item
  parameters: (parameters) @_parameters
  (where_clause) @init
  (#match? @_parameters "^\\(\\s*\\)$"))

(block) @body
; A block's label and attributes annotate it and its statements; they run nothing.
(block [(label) (attribute_item) (inner_attribute_item)] @trivial_body)

[(line_comment) (block_comment)] @comment

(identifier) @name

(return_expression) @return

(call_expression) @call

; A call's target name: the called identifier, a method call's field name, or a
; path call's final name (`a::b::h` counts as `h`).
(call_expression function: (identifier) @callee)
(call_expression function: (field_expression field: (field_identifier) @callee))
(call_expression function: (scoped_identifier name: (identifier) @callee))

(binary_expression) @binary_expr

; A match arm's value is an expression, a block only sometimes, so comparing the block
; arms alone would call two empty arms among different ones duplicates. `npath` reads the
; match as a @switch.
(if_expression) @conditional

; NPath construct families. Rust has no ternary (an `if` expression fills that role)
; or try construct; a match arm is its case body.
[(while_expression) (for_expression) (loop_expression)] @loop
(match_expression) @switch
(match_arm) @case

[(return_expression) (break_expression) (continue_expression)] @terminal
; A jump written as a statement sits in an expression statement, the block's child.
(expression_statement [(return_expression) (break_expression) (continue_expression)]) @terminal
; A panicking macro never returns, and a program cannot rebind one without notice.
((expression_statement (macro_invocation macro: (identifier) @_macro)) @terminal
  (#any-of? @_macro "panic" "unreachable" "todo" "unimplemented"))

; `#[cfg(...)]` compiles the statement after it in or out, so a jump after one ends nothing
; for certain.
((attribute_item) @conditional_attribute
  (#match? @conditional_attribute "^#\\[cfg\\("))

; A string's literal text, which a clone reads as part of the one literal node.
[(string_content) (escape_sequence)] @literal_text

; A write to a variable or place, which changes state rather than yielding a value.
[(assignment_expression) (compound_assignment_expr)] @assignment
