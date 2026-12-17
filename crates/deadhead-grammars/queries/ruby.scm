; Ruby node identification. The default `when` branch is excluded from @decision.

; A `rescue` holds its statements in a `then`, absent when the handler is empty.
(rescue) @catch
(rescue (then) @body)
; A handler whose only statement is `nil` returns what an empty one does, so it swallows
; the error the same way.
(rescue (then (nil) @trivial_body))

; `rescue Exception` swallows interrupts and exits; a bare `rescue` catches
; StandardError, the idiomatic default, and is not tagged.
(rescue exceptions: (exceptions (constant) @broad_catch)
  (#eq? @broad_catch "Exception"))
; A branch holds its statements in a `then` or `else` node and a loop in a `do`, so those
; are the bodies NPath, duplicate_branches and the block clone anchors read. An `else` node
; holds its keyword, so an arm is compared from its first statement. A `begin` holds its
; protected statements directly, with no body node, so @try is not wired: a `rescue` adds
; its paths only through the decision it is.
(if consequence: (then) @body)
(if alternative: (else) @body)
(unless consequence: (then) @body)
(unless alternative: (else) @body)
(elsif consequence: (then) @body)
(elsif alternative: (else) @body)
(when body: (then) @body)
(in_clause body: (then) @body)
(case (else) @body)
(case_match else: (else) @body)
[(while body: (do) @body) (until body: (do) @body) (for body: (do) @body)]

[(while) (until) (for)] @loop
[(case) (case_match)] @switch
; A `case`'s `else` is its default arm, a path as C's `default:` is.
[(when) (in_clause)] @case
(case (else) @case)
(case_match else: (else) @case)
(conditional) @ternary

; A `def … end` delimits its body with the construct, so an empty one is an empty body,
; not a declaration; @requires_body marks that for `empty_body`.
[(method) (singleton_method)] @function @requires_body

; An operator method `def ==(other)` or a setter `def x=(v)` is named by its whole name,
; not the first identifier the lexical scan reaches, a parameter or the setter's stem.
(method name: [(operator) (setter)] @def_name)
(singleton_method name: [(operator) (setter)] @def_name)

; A modifier form, `return 0 unless a`, branches like its block form.
[(if) (elsif) (unless) (while) (until) (for) (when) (rescue)
 (conditional) (if_modifier) (unless_modifier) (while_modifier) (until_modifier)
 (rescue_modifier)] @decision

; A pattern-matching `case ... in` arm is a path like a `when`; a bare `in _` is the
; default, as Python's `case _:` is, and no decision.
((in_clause) @decision (#not-match? @decision "^in\\s+_\\s*(then\\b|;|\\n|$)"))

; Cognitive complexity charges a multi-way branch once, at its @multiway construct,
; and nothing at the @arm cases cyclomatic counts as @decision paths.
[(when) (in_clause)] @arm
[(case) (case_match)] @multiway

; An `elsif` nests the rest of its chain, as C's `else if` does, so it is a conditional of
; its own and stops the outer one's arm comparison, at its chain's level.
(elsif) @continuation
(elsif) @nesting

; A handler nests its body; the `try` around it adds no nesting, after SonarSource.
[(if) (unless) (while) (until) (for) (case) (case_match) (rescue) (if_modifier)
 (unless_modifier) (while_modifier) (until_modifier)] @nesting

["&&" "||" "and" "or"] @short_circuit

(method_parameters) @parameter

; As at Python's `*args`, the positional parameters end at a splat, keyword, hash-splat,
; block or forwarding parameter: each is passed by name or outside the positional list.
[(splat_parameter) (keyword_parameter) (hash_splat_parameter) (hash_splat_nil)
 (block_parameter) (forward_parameter)] @keyword_boundary

; A parameter's name identifier: plain, optional, splat, keyword, hash-splat, and
; block forms. Block-argument parameters (`do |x|`) are not tagged; a block is not
; a unit.
(method_parameters [
  (identifier) @parameter_name
  (optional_parameter name: (identifier) @parameter_name)
  (splat_parameter name: (identifier) @parameter_name)
  (keyword_parameter name: (identifier) @parameter_name)
  (hash_splat_parameter name: (identifier) @parameter_name)
  (block_parameter name: (identifier) @parameter_name)
])

(body_statement) @body
; A brace block holds its statements in a `block_body`, where `do ... end` has a
; `body_statement`.
(block_body) @body

(comment) @comment

; A bare `super`, with no argument list, passes the method's every argument on; `super()`
; and `super(a)` pass only what they name. A `super` that is a call's callee is that call's
; to decide, so a block after a bare one is read through its call.
(super) @forwards_parameters
(call method: (super) !arguments) @forwards_parameters

(identifier) @name

(return) @return

(ensure) @finally

(call) @call

; A call's target name. A bare identifier is ambiguous between a variable read and
; a zero-argument call, so only explicit call nodes count.
(call method: (identifier) @callee)

(binary) @binary_expr

[(if) (unless) (elsif) (case)] @conditional
(case (else) @default_arm)

[(return) (break) (next)] @terminal

; A string's literal text, which a clone reads as part of the one literal node.
[(string_content) (escape_sequence) (heredoc_content)] @literal_text

; A write to a variable or place, which changes state rather than yielding a value.
[(assignment) (operator_assignment)] @assignment
