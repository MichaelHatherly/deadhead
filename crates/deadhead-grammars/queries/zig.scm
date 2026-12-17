; Zig node identification. Each pattern tags a construct deadhead measures with a capture
; naming the concept. Zig has no exception or `finally` syntax: an error is a value, `try`
; forwards it and `catch` handles it.

; A test is a callable the test runner calls, measured as a unit.
[(function_declaration) (test_declaration)] @function

; `catch` and `orelse` each name an alternative value or block, so each adds a path. `try`
; only forwards an error, and idiomatic code writes it on nearly every fallible call, so it
; adds none, as Rust's `?` adds none.
[(if_statement) (if_expression) (for_statement) (for_expression) (while_statement)
 (while_expression) (catch_expression)] @decision
(binary_expression operator: "orelse") @decision

; A switch is exhaustive, so of its cases one is the default and the rest are decisions:
; every case after the first is tagged.
(switch_expression (switch_case) . (switch_case) @decision)
(switch_expression (switch_case) . (comment)+ . (switch_case) @decision)

; Cognitive complexity charges a multi-way branch once, at its @multiway construct, and
; nothing at the @arm cases cyclomatic counts as @decision paths.
(switch_case) @arm
(switch_expression) @multiway

[(if_statement) (if_expression) (for_statement) (for_expression) (while_statement)
 (while_expression) (switch_expression)] @nesting

; An `else if` is an `if` as the `else` branch, continuing the chain rather than nesting in it.
; An `if` expression holds its `else` inline, with no clause around it.
(else_clause alternative: (if_statement) @continuation)
(if_expression "else" . (if_expression) @continuation)

(binary_expression operator: ["and" "or"] @short_circuit)

; Only a function's own list is its signature: a function type names nothing the code binds.
(function_declaration (parameters) @parameter)
(function_declaration (parameters (parameter name: (identifier) @parameter_name)))

; A method's receiver, its first parameter, is bound by a call through a value, `s.get()`.
; Zig marks it by convention alone: the name `self`, or the container's own type.
((function_declaration (parameters . (parameter name: (identifier) @_name) @receiver))
  (#eq? @_name "self"))
((function_declaration (parameters . (parameter type: (_) @_type) @receiver))
  (#match? @_type "^[*]?(const )?(Self|@This[(][)])$"))
; A container is named by the declaration binding it, or by a `@This()` alias in it, as a
; file's own struct is.
((variable_declaration
   (identifier) @_container
   (_ (function_declaration (parameters . (parameter type: [
     (identifier) @_type
     (pointer_type (identifier) @_type)
     (nullable_type (pointer_type (identifier) @_type))]) @receiver))))
  (#eq? @_type @_container))
((_
   (variable_declaration (identifier) @_container (builtin_function (builtin_identifier) @_this))
   (function_declaration (parameters . (parameter type: [
     (identifier) @_type
     (pointer_type (identifier) @_type)
     (nullable_type (pointer_type (identifier) @_type))]) @receiver)))
  (#eq? @_this "@This")
  (#eq? @_type @_container))

(block) @body
; A label names a block or a loop for `break` and `continue`; it runs nothing.
(block_label) @trivial_body

(comment) @comment

(identifier) @name

; A test is named by its string, quotes and escapes as written, or by the declaration its
; identifier names.
(test_declaration (string) @def_name)
(test_declaration (identifier) @def_name)

(return_expression) @return

; A builtin such as `@import` or `@intCast` runs at compile time or lowers to an
; instruction, never calling into the program, so it is no call.
(call_expression) @call

; A call's target name: the called identifier, or a field call's member name.
(call_expression function: (identifier) @callee)
(call_expression function: (field_expression member: (identifier) @callee))

(binary_expression) @binary_expr

; A switch arm's value is an expression, a block only sometimes, so comparing the block arms
; alone would call two empty arms among different ones duplicates. `npath` reads the
; switch as a @switch.
(if_statement) @conditional

; The statement an `if` arm or a loop runs, a block or a bare statement: `npath` reads it as
; a path, never as condition.
[(if_statement body: (_) @branch) (else_clause alternative: (_) @branch)
 (for_statement body: (_) @branch) (while_statement body: (_) @branch)]

; A `catch` with a block handles the error there; one with a value or a jump is an
; expression choosing a fallback.
(catch_expression (block)) @catch
(catch_expression (payload (identifier) @catch_name) (block))

; NPath construct families. An `if` written as an expression with an `else` is Zig's
; conditional expression, as `?:` is C's. One with no `else`, the grammar's reading of a
; bare `if` that is an arm or a loop body, is an `if` with a fall-through path.
[(for_statement) (for_expression) (while_statement) (while_expression)] @loop
(switch_expression) @switch
(switch_case) @case
(if_expression "else") @ternary
(if_expression (payload) @payload)
[(if_expression condition: (_) . (_) @branch .)
 (if_expression condition: (_) . (payload) . (_) @branch .)] @conditional

[(return_expression) (break_expression) (continue_expression)] @terminal
; A jump written as a statement sits in an expression statement, the block's child.
(expression_statement [(return_expression) (break_expression) (continue_expression)]) @terminal
; `unreachable` and `@panic` never return, and a program cannot rebind either.
(expression_statement "unreachable") @terminal
((expression_statement (builtin_function (builtin_identifier) @_builtin)) @terminal
  (#eq? @_builtin "@panic"))

; A string's literal text, which a clone reads as part of the one literal node.
[(string_content) (escape_sequence) (multiline_string) (character_content)] @literal_text

; A write to a variable or place. The grammar parses an assignment statement as a
; `variable_declaration` with no `const` or `var`, so a declaration is told apart by its
; text; a container-level one may open with a modifier.
((variable_declaration) @assignment
  (#not-match? @assignment "^(pub|export|extern|threadlocal|const|var)[^A-Za-z0-9_]"))
; A struct literal's `.x = 1` names a field of the value it builds, and writes nothing.
((assignment_expression) @assignment
  (#not-match? @assignment "^[.]"))
