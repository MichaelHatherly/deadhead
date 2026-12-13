; C++ lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Function,
; struct, and class names hoist to the enclosing scope so a sibling reference
; resolves; a class body is a scope so its methods hoist into it. Parameters are not
; captured: they form no cross-function cohesion edge.
; A compound statement, a `for` header and a lambda are scopes, and a local binds from
; the end of its @binds_after declarator name, so its own initializer sees it: never before
; it or outside its scope.

; --- Scope regions ---
(translation_unit) @scope
(function_definition) @scope
(compound_statement) @scope
(for_statement) @scope
(lambda_expression) @scope
(struct_specifier) @scope
(enum_specifier) @scope
(class_specifier) @scope
(namespace_definition) @scope

; --- Function and method names (hoisted) ---
(function_definition declarator: (function_declarator declarator: [
  (identifier) @definition.function
  (field_identifier) @definition.function
]))

; --- Type names (hoisted) ---
; Only a body defines a type; a forward declaration names one defined elsewhere.
(struct_specifier name: (type_identifier) @definition.struct body: (field_declaration_list))
(class_specifier name: (type_identifier) @definition.class body: (field_declaration_list))

; --- Local bindings ---
(init_declarator declarator: (identifier) @definition.local @binds_after)

; --- References ---
[(identifier) (type_identifier) (field_identifier)] @reference

; --- Fields ---
; A data member binds in the class body, where `this->name` and a bare `name` find it.
(field_declaration declarator: [
  (field_identifier) @definition.field
  (pointer_declarator declarator: (field_identifier) @definition.field)
])

; --- Macro bodies ---
; The grammar leaves a macro body as unparsed text, and a macro's uses cannot be traced, so
; every name in the body is a reference from where the macro is defined.
([(preproc_def value: (preproc_arg) @reference.tokens)
  (preproc_function_def value: (preproc_arg) @reference.tokens)])
