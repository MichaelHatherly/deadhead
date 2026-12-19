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
; An inline or an anonymous namespace binds its members in the scope around it.
((namespace_definition name: (_)) @scope (#not-match? @scope "^inline"))

; --- Function and method names (hoisted) ---
; A function needs a type, except a constructor in its class. A typeless one elsewhere,
; `TEST_CASE() {`, is a macro invocation before a block and defines no name.
(function_definition type: (_) declarator: (function_declarator declarator: [
  (identifier) @definition.function
  (field_identifier) @definition.function
]))
(field_declaration_list [
  (function_definition !type declarator: (function_declarator declarator: (identifier) @definition.function))
  (template_declaration
    (function_definition !type declarator: (function_declarator declarator: (identifier) @definition.function)))
])
; An out-of-line definition, `int Catch::helper(int)` or `void Foo::bar()`, defines its name
; in the namespace or class its qualifier names, which no bare name in its own scope reaches.
(function_definition type: (_) declarator: (function_declarator declarator: [
  (qualified_identifier name: (identifier) @definition.member.function)
  (qualified_identifier name: (qualified_identifier name: (identifier) @definition.member.function))
  (qualified_identifier name: (qualified_identifier name: (qualified_identifier name: (identifier) @definition.member.function)))
  (qualified_identifier name: (qualified_identifier name: (qualified_identifier name: (qualified_identifier name: (identifier) @definition.member.function))))
]))

; --- Type names (hoisted) ---
; Only a body defines a type; a forward declaration names one defined elsewhere. A class
; binds in the types, apart from the variables: a variable or function of its name hides it
; from a bare name in the same or an inner scope, and `struct ctx` still reaches it.
(struct_specifier name: (type_identifier) @definition.type.struct body: (field_declaration_list))
(class_specifier name: (type_identifier) @definition.type.class body: (field_declaration_list))

; --- Local bindings ---
(init_declarator declarator: (identifier) @definition.local @binds_after)

; --- References ---
; A bare name, a call `Foo(x)` or `sizeof(Foo)` among them, finds the nearest value or class.
; `~Foo` names only a class.
((identifier) @reference.value_or_type (#not-has-parent? @reference.value_or_type destructor_name))
(destructor_name (identifier) @reference.type)
(field_identifier) @reference
(type_identifier) @reference.type

; --- Fields ---
; A data member binds in the class body, where `this->name` and a bare `name` find it.
(field_declaration declarator: [
  (field_identifier) @definition.field
  (pointer_declarator declarator: (field_identifier) @definition.field)
])

; --- Macro bodies ---
; The grammar leaves a macro body as unparsed text, and a macro's uses cannot be traced, so
; every name in the body is a reference from where the macro is defined. A name there may
; follow `struct`, so it reads the types, then the values.
([(preproc_def value: (preproc_arg) @reference.type.tokens)
  (preproc_function_def value: (preproc_arg) @reference.type.tokens)])
