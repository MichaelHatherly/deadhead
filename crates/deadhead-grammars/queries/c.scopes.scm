; C lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Function
; and struct names hoist to the enclosing scope so a sibling reference resolves.
; Parameters are not captured: they form no cross-function cohesion edge.
; A compound statement and a `for` header are scopes, and a local binds from the end of its
; @binds_after declarator name, so its own initializer sees it: never before it or outside
; its scope.

; --- Scope regions ---
(translation_unit) @scope
(function_definition) @scope
(compound_statement) @scope
(for_statement) @scope
(struct_specifier) @scope
(enum_specifier) @scope

; --- Function names (hoisted) ---
(function_definition declarator: (function_declarator declarator: (identifier) @definition.function))

; --- Type names (hoisted) ---
; Only a body defines a type; a forward declaration names one defined elsewhere. A tag binds
; in the types, apart from the variables: `struct ctx *ctx` names two things.
(struct_specifier name: (type_identifier) @definition.type.struct body: (field_declaration_list))

; --- Local bindings ---
(init_declarator declarator: (identifier) @definition.local @binds_after)

; --- References ---
(identifier) @reference
(type_identifier) @reference.type

; --- Macro bodies ---
; The grammar leaves a macro body as unparsed text, and a macro's uses cannot be traced, so
; every name in the body is a reference from where the macro is defined. A name there may
; follow `struct`, so it reads the types, then the values.
([(preproc_def value: (preproc_arg) @reference.type.tokens)
  (preproc_function_def value: (preproc_arg) @reference.type.tokens)])
