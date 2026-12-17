; C++ node identification. A `for (auto x : v)` parses as for_range_loop, tagged as
; a decision and a nesting construct like any loop. C++ try has no finally clause,
; so that concept has no pattern.

(function_definition) @function

; The standard defines no function inside a block, nor a template, namespace or linkage
; specification. One there, alone or in a preprocessor conditional up to three deep, is the
; parse's recovery from braces a preprocessor branch leaves unbalanced, which runs the
; function before it to the file's end. A definition counts only with a type and a function
; declarator: a statement macro before a block, `FOREACH(x) {`, parses as a definition
; without them. A conditional or its branch is the node whose text starts with `#`.
(compound_statement
  [(function_definition type: (_) declarator: [(function_declarator) (pointer_declarator) (reference_declarator)])
   (template_declaration)
   (namespace_definition)
   (linkage_specification)] @recovered)
(compound_statement
  (_
    [(function_definition type: (_) declarator: [(function_declarator) (pointer_declarator) (reference_declarator)])
     (template_declaration)
     (namespace_definition)
     (linkage_specification)] @recovered) @_conditional
  (#match? @_conditional "^#"))
(compound_statement
  (_
    (_
      [(function_definition type: (_) declarator: [(function_declarator) (pointer_declarator) (reference_declarator)])
       (template_declaration)
       (namespace_definition)
       (linkage_specification)] @recovered) @_branch) @_conditional
  (#match? @_conditional "^#")
  (#match? @_branch "^#"))
(compound_statement
  (_
    (_
      (_
        [(function_definition type: (_) declarator: [(function_declarator) (pointer_declarator) (reference_declarator)])
         (template_declaration)
         (namespace_definition)
         (linkage_specification)] @recovered) @_inner) @_branch) @_conditional
  (#match? @_conditional "^#")
  (#match? @_branch "^#")
  (#match? @_inner "^#"))

[(if_statement) (for_statement) (for_range_loop) (while_statement) (do_statement)
 (conditional_expression) (catch_clause)] @decision

; `default:` is a case_statement too, and no decision.
((case_statement) @decision (#not-match? @decision "^default"))

; Cognitive complexity charges a multi-way branch once, at its @multiway construct,
; and nothing at the @arm cases cyclomatic counts as @decision paths.
(case_statement) @arm
(switch_statement) @multiway

; A handler nests its body; the `try` around it adds no nesting, after SonarSource.
[(if_statement) (for_statement) (for_range_loop) (while_statement) (do_statement)
 (switch_statement) (catch_clause)] @nesting

; An `else if` is an `if` inside the `else`, continuing the chain rather than nesting in it.
(else_clause (if_statement) @continuation)

; `and` and `or` are the alternative spellings of `&&` and `||`. Only a binary operator
; short-circuits: a declarator's `T&&` (or `T and`) is an rvalue reference.
(binary_expression operator: ["&&" "||" "and" "or"] @short_circuit)

; Only a declarator's own list is its signature: a function type in the return type, such
; as `std::function<void(int)>`, carries a list of its own ahead of it.
(function_declarator parameters: (parameter_list) @parameter)

; `(void)` declares that there are no parameters.
((parameter_declaration) @parameter_marker (#eq? @parameter_marker "void"))

; A parameter's name identifier: plain, pointer, reference, and defaulted forms. A
; function-pointer parameter's inner name is left untagged; its shape carries no
; simple name. `[[maybe_unused]]` or GNU's `__attribute__((unused))` declares a parameter
; unused on purpose, as a leading underscore does, so its name is left untagged. The attributes are read, not the
; declaration's text, which holds any comment inside it.
((function_declarator parameters: (parameter_list [
  (parameter_declaration
    [(attribute_declaration) (attribute_specifier)]* @_attribute
    declarator: [
      (identifier) @parameter_name
      (pointer_declarator declarator: (identifier) @parameter_name)
      (pointer_declarator declarator: (pointer_declarator declarator: (identifier) @parameter_name))
      (reference_declarator (identifier) @parameter_name)
    ]
    (attribute_specifier)* @_attribute)
  (optional_parameter_declaration
    [(attribute_declaration) (attribute_specifier)]* @_attribute
    declarator: [
      (identifier) @parameter_name
      (pointer_declarator declarator: (identifier) @parameter_name)
      (reference_declarator (identifier) @parameter_name)
    ])
]))
  (#not-match? @_attribute "^(\\[\\[\\s*(maybe_unused|gnu::(__)?unused(__)?)\\s*\\]\\]|__attribute(__)?\\s*\\(\\(\\s*(__)?unused(__)?\\s*\\)\\))$"))

; A member-initializer list does the constructor's work before the body, so an empty
; body is not an empty implementation. A project macro between the return type and the
; name (`FMT_INLINE T(int x) : x_(x) {}`) defeats the parse, leaving the initializer
; list as a `bitfield_clause`; a bitfield never appears in a real function body, so
; inside a unit it is always a misparsed initializer list and marks init too.
(field_initializer_list) @init
(bitfield_clause) @init

(compound_statement) @body

; A switch arm holds its statements directly, with no body node, so a rule reading a
; statement run reads the arm too.
(case_statement) @statements

(catch_clause) @catch
(catch_clause
  parameters: (parameter_list
    (parameter_declaration
      declarator: [
        (identifier) @catch_name
        (reference_declarator (identifier) @catch_name)
        (pointer_declarator declarator: (identifier) @catch_name)])))

; `catch (...)` handles every exception with no way to inspect it.
((catch_clause parameters: (parameter_list "...")) @broad_catch)

(comment) @comment

(identifier) @name

; Name a unit by the name in its declarator, not the first identifier the lexical
; scan reaches: a return-type token, storage-class macro, or template parameter
; precedes it. The declarator may be a free or member name, a qualified
; `Class::method` (named by its final component), a destructor, or an operator.
(function_declarator declarator: [
  (identifier) @def_name
  (field_identifier) @def_name
  (qualified_identifier name: (identifier) @def_name)
  (destructor_name) @def_name
  (operator_name) @def_name
])

(return_statement) @return

(call_expression) @call

; A call's target name: the called identifier, a member call's field name, or a
; qualified call's final name (`std::h` counts as `h`).
(call_expression function: [
  (identifier) @callee
  (field_expression field: (field_identifier) @callee)
  (qualified_identifier name: (identifier) @callee)
])

(binary_expression) @binary_expr

; A switch arm holds its statements directly, so `duplicate_branches` has no arm blocks to
; compare. `npath` reads the switch as a @switch.
(if_statement) @conditional

; The statement an `if` arm or a loop runs, a block or a bare statement: `npath` reads it as
; a path, never as condition.
[(if_statement consequence: (_) @branch) (else_clause (_) @branch)
 (for_statement body: (_) @branch) (for_range_loop body: (_) @branch)
 (while_statement body: (_) @branch) (do_statement body: (_) @branch)]

; NPath construct families.
[(for_statement) (for_range_loop) (while_statement) (do_statement)] @loop
(switch_statement) @switch
(case_statement) @case
(conditional_expression) @ternary
(try_statement) @try

[(return_statement) (break_statement) (continue_statement) (throw_statement)] @terminal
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
[(string_content) (escape_sequence) (character) (raw_string_content) (raw_string_delimiter)] @literal_text

; A write to a variable or place, which changes state rather than yielding a value.
[(assignment_expression) (update_expression)] @assignment
