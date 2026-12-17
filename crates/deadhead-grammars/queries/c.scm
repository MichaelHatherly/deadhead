; C node identification. C has no finally construct, so that concept has no pattern.

(function_definition) @function

; The standard defines no function inside a block, nor a linkage specification. One there,
; alone or in a preprocessor conditional up to three deep, is the parse's recovery from
; braces a preprocessor branch leaves unbalanced, which runs the function before it to the
; file's end. A definition counts only with a type and a function declarator: a statement
; macro before a block, `FOREACH(x) {`, parses as a definition without them. A conditional
; or its branch is the node whose text starts with `#`.
(compound_statement
  [(function_definition type: (_) declarator: [(function_declarator) (pointer_declarator)])
   (linkage_specification)] @recovered)
(compound_statement
  (_
    [(function_definition type: (_) declarator: [(function_declarator) (pointer_declarator)])
     (linkage_specification)] @recovered) @_conditional
  (#match? @_conditional "^#"))
(compound_statement
  (_
    (_
      [(function_definition type: (_) declarator: [(function_declarator) (pointer_declarator)])
       (linkage_specification)] @recovered) @_branch) @_conditional
  (#match? @_conditional "^#")
  (#match? @_branch "^#"))
(compound_statement
  (_
    (_
      (_
        [(function_definition type: (_) declarator: [(function_declarator) (pointer_declarator)])
         (linkage_specification)] @recovered) @_inner) @_branch) @_conditional
  (#match? @_conditional "^#")
  (#match? @_branch "^#")
  (#match? @_inner "^#"))

[(if_statement) (for_statement) (while_statement) (do_statement)
 (conditional_expression)] @decision

; `default:` is a case_statement too, and no decision.
((case_statement) @decision (#not-match? @decision "^default"))

; Cognitive complexity charges a multi-way branch once, at its @multiway construct,
; and nothing at the @arm cases cyclomatic counts as @decision paths.
(case_statement) @arm
(switch_statement) @multiway

[(if_statement) (for_statement) (while_statement) (do_statement)
 (switch_statement)] @nesting

; An `else if` is an `if` inside the `else`, continuing the chain rather than nesting in it.
(else_clause (if_statement) @continuation)

["&&" "||"] @short_circuit

; Only a declarator's own list is its signature: a function type in the return type, such
; as `std::function<void(int)>`, carries a list of its own ahead of it.
(function_declarator parameters: (parameter_list) @parameter)

; `(void)` declares that there are no parameters.
((parameter_declaration) @parameter_marker (#eq? @parameter_marker "void"))

; A parameter's name identifier, through one or two pointer levels. A function-pointer
; parameter's inner name is left untagged; its shape carries no simple name. C23's
; `[[maybe_unused]]` or GNU's `__attribute__((unused))` declares a parameter unused on
; purpose, so its name is left untagged. A macro expanding to either is out of reach.
; The attributes are read, not the declaration's text, which holds any comment inside it.
((function_declarator parameters: (parameter_list (parameter_declaration
  [(attribute_declaration) (attribute_specifier)]* @_attribute
  declarator: [
    (identifier) @parameter_name
    (pointer_declarator declarator: (identifier) @parameter_name)
    (pointer_declarator declarator: (pointer_declarator declarator: (identifier) @parameter_name))
  ]
  (attribute_specifier)* @_attribute)))
  (#not-match? @_attribute "^(\\[\\[\\s*(maybe_unused|gnu::(__)?unused(__)?)\\s*\\]\\]|__attribute(__)?\\s*\\(\\(\\s*(__)?unused(__)?\\s*\\)\\))$"))

(compound_statement) @body

; A switch arm holds its statements directly, with no body node, so a rule reading a
; statement run reads the arm too.
(case_statement) @statements

(comment) @comment

(identifier) @name

; Name a unit by the identifier in its declarator, not the first identifier the
; lexical scan reaches: a return-type token or storage-class macro precedes it. The
; pattern matches the function_declarator at any depth, so pointer- and
; parenthesized-return wrappers around it do not hide the name.
(function_declarator declarator: (identifier) @def_name)

(return_statement) @return

(call_expression) @call

; A call's target name: the called identifier, or a member call's field name.
(call_expression function: (identifier) @callee)
(call_expression function: (field_expression field: (field_identifier) @callee))

(binary_expression) @binary_expr

; A switch arm holds its statements directly, so `duplicate_branches` has no arm blocks to
; compare. `npath` reads the switch as a @switch.
(if_statement) @conditional

; The statement an `if` arm or a loop runs, a block or a bare statement: `npath` reads it as
; a path, never as condition.
[(if_statement consequence: (_) @branch) (else_clause (_) @branch)
 (for_statement body: (_) @branch) (while_statement body: (_) @branch)
 (do_statement body: (_) @branch)]

; NPath construct families. C has no try construct.
[(for_statement) (while_statement) (do_statement)] @loop
(switch_statement) @switch
(case_statement) @case
(conditional_expression) @ternary

[(return_statement) (break_statement) (continue_statement)] @terminal
(labeled_statement) @jump_target

; tree-sitter ends a case at a preprocessor line, which can leave the case's last
; statement beside the next case label in the switch body. The switch lands on the label.
(case_statement) @jump_target

; Preprocessor text runs nothing: a directive line, and the condition of a conditional block.
[(preproc_call) (preproc_def) (preproc_function_def) (preproc_include)] @trivial_body
[(preproc_if condition: (_) @trivial_body)
 (preproc_elif condition: (_) @trivial_body)
 (preproc_ifdef name: (_) @trivial_body)
 (preproc_elifdef name: (_) @trivial_body)]

; Code compiled only under a condition; a rule reads through it to the statements inside.
[(preproc_if) (preproc_ifdef) (preproc_elif) (preproc_elifdef) (preproc_else)] @conditional_block

; A string's literal text, which a clone reads as part of the one literal node.
[(string_content) (escape_sequence) (character)] @literal_text

; A write to a variable or place, which changes state rather than yielding a value.
[(assignment_expression) (update_expression)] @assignment
