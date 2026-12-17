; Python node identification. Each pattern tags a construct deadhead measures with a
; capture naming the concept.

(function_definition) @function

[(if_statement) (elif_clause) (for_statement) (while_statement)
 (except_clause) (conditional_expression)] @decision

(elif_clause) @continuation

; A handler nests its body; the `try` around it adds no nesting, after SonarSource.
[(if_statement) (for_statement) (while_statement) (except_clause)
 (with_statement) (match_statement)] @nesting

; Cognitive complexity charges a `match` once, at its @multiway construct, and nothing at
; the @arm cases cyclomatic counts as @decision paths. `case _:` is the default and no
; decision.
((case_clause) @decision (#not-match? @decision "^case\\s+_\\s*:"))
(case_clause) @arm
(match_statement) @multiway

; `and` and `or` are anonymous keyword tokens.
["and" "or"] @short_circuit

(parameters) @parameter

; `*args`, `**kwargs` and the bare `*` open the keyword region. An annotated splat wraps
; its marker in a `typed_parameter`, read through its first named child.
[(list_splat_pattern) (dictionary_splat_pattern) (keyword_separator)] @keyword_boundary

; `/` ends the positional-only parameters and is none itself.
(positional_separator) @parameter_marker

; A method's first parameter is its receiver, bound by the call whatever its name: `self`,
; or `cls` on a classmethod. A static method has none, nor a function outside a class body.
; A comment may come ahead of it; `(comment)*` would not match the commentless list. The
; decorator is read by its expression, the first named child, since a trailing comment on
; the decorator's line sits inside the decorator node.
(class_definition body: (block (function_definition
  parameters: (parameters . [(identifier) (typed_parameter) (default_parameter)
                             (typed_default_parameter)] @receiver))))
(class_definition body: (block (function_definition
  parameters: (parameters . (comment)+ . [(identifier) (typed_parameter) (default_parameter)
                                          (typed_default_parameter)] @receiver))))
(class_definition body: (block (decorated_definition
  (decorator . (_) @_decorator)+
  definition: (function_definition
    parameters: (parameters . [(identifier) (typed_parameter) (default_parameter)
                               (typed_default_parameter)] @receiver))
  (#not-match? @_decorator "^(builtins\\.)?staticmethod$"))))
(class_definition body: (block (decorated_definition
  (decorator . (_) @_decorator)+
  definition: (function_definition
    parameters: (parameters . (comment)+ . [(identifier) (typed_parameter) (default_parameter)
                                            (typed_default_parameter)] @receiver))
  (#not-match? @_decorator "^(builtins\\.)?staticmethod$"))))

; A parameter's name identifier: plain, typed, defaulted, and splat forms. Lambda
; parameters are not tagged; a lambda is not a unit, so its names belong to no
; measured signature.
(parameters [
  (identifier) @parameter_name
  (typed_parameter . (identifier) @parameter_name)
  (default_parameter name: (identifier) @parameter_name)
  (typed_default_parameter name: (identifier) @parameter_name)
  (list_splat_pattern (identifier) @parameter_name)
  (dictionary_splat_pattern (identifier) @parameter_name)
])

(block) @body

; A body holding only `...`, after an optional docstring, is how Python declares a Protocol
; member or an `@overload` signature, so the function reads as bodyless. A comment on the
; `...` line sits in the block after it.
(function_definition body: [
  (block . (expression_statement (ellipsis)) .)
  (block . (expression_statement (ellipsis)) . (comment) .)
  (block . (expression_statement (string)) . (expression_statement (ellipsis)) .)
  (block . (expression_statement (string)) . (expression_statement (ellipsis)) . (comment) .)
] @stub_body)

(except_clause) @catch
(except_clause value: (as_pattern alias: (as_pattern_target (identifier) @catch_name)))

; A handler broad enough to swallow interrupts and exits: a bare `except:` (no
; value at all), or `except BaseException`, plain or `as`-aliased. `except
; Exception` is merely wide and not tagged.
((except_clause) @broad_catch (#match? @broad_catch "^except\\s*:"))
(except_clause value: (identifier) @broad_catch (#eq? @broad_catch "BaseException"))
(except_clause value: (as_pattern . (identifier) @broad_catch) (#eq? @broad_catch "BaseException"))

(comment) @comment

; `global x` and `nonlocal x` make an assignment to `x` in the function rebind the outer one.
[(global_statement (identifier) @outer_name) (nonlocal_statement (identifier) @outer_name)]

(identifier) @name

(pass_statement) @trivial_body
; A lone `...` is a stub's body, the spelling of a declaration, so it ends nothing elsewhere;
; in a handler it discards the error as `pass` does.
(except_clause (block (expression_statement (ellipsis)) @trivial_body))

(return_statement) @return

(finally_clause) @finally

(call) @call

; A call's target name: the called identifier, or a method call's final name.
(call function: (identifier) @callee)
(call function: (attribute attribute: (identifier) @callee))

[(comparison_operator) (boolean_operator) (binary_operator)] @binary_expr

[(if_statement) (match_statement)] @conditional
(if_statement (else_clause) @default_arm)
((case_clause) @default_arm (#match? @default_arm "^case\\s+(_|[A-Za-z_]\\w*)\\s*:"))

; NPath construct families.
[(for_statement) (while_statement)] @loop
(match_statement) @switch
(case_clause) @case
(conditional_expression) @ternary
(try_statement) @try

[(return_statement) (break_statement) (continue_statement) (raise_statement)] @terminal

; A string's literal text, which a clone reads as part of the one literal node.
[(string_content) (escape_sequence)] @literal_text

; A write to a variable or place, which changes state rather than yielding a value.
[(assignment) (augmented_assignment) (named_expression)] @assignment
