; Bash node identification. Bash has no return-statement node (`return` is a
; command) and no finally construct, so those concepts have no patterns.
; A loop holds its commands in a `do_group`, which is its body, and a `case` arm holds its
; own, so loops and case statements are wired for NPath. An `if` arm's commands sit
; directly in the `if`, `elif` or `else` node beside its condition, with no node of their
; own, so an `if` adds no NPath path and has no arms to compare.

(do_group) @body
[(for_statement) (c_style_for_statement) (while_statement)] @loop
(case_statement) @switch
(case_item) @case

(function_definition) @function

[(if_statement) (elif_clause) (for_statement) (c_style_for_statement) (while_statement)] @decision

; The `*)` default item is no decision, like a `default:` case elsewhere.
((case_item) @decision (#not-match? @decision "^\\*\\s*\\)"))

; Cognitive complexity charges a multi-way branch once, at its @multiway construct,
; and nothing at the @arm cases cyclomatic counts as @decision paths.
(case_item) @arm
(case_statement) @multiway

(elif_clause) @continuation

[(if_statement) (for_statement) (c_style_for_statement) (while_statement) (case_statement)] @nesting

["&&" "||"] @short_circuit

; A `{ }` group is a body. tree-sitter-bash parses an arithmetic command `(( ))` as a
; compound statement too, but it is a command.
(compound_statement "{") @body

(comment) @comment

(word) @name

(command) @call

; A call's target name: the command word.
(command name: (command_name (word) @callee))

; A `case` arm holds its commands directly, a group only sometimes, so comparing the
; group arms alone would call two empty arms among different ones duplicates. `npath`
; reads the `case` as a @switch.
(if_statement) @conditional
(if_statement (else_clause) @default_arm)

; `:` with no argument runs nothing, Bash's `pass`; one with an argument expands it.
((command) @trivial_body
  (#eq? @trivial_body ":"))

; Bash jumps with a command: `return`, `exit`, `break` or `continue`.
((command) @terminal
  (#match? @terminal "^(return|exit|break|continue)([ \t]|$)"))

; A comparison in a `[[ ]]` or `(( ))` test; its operator is an anonymous token.
(binary_expression) @binary_expr

; A string's literal text, which a clone reads as part of the one literal node.
(string (string_content) @literal_text)
(heredoc_content) @literal_text

; A write to a variable or place, which changes state rather than yielding a value.
[(variable_assignment) (postfix_expression)] @assignment
