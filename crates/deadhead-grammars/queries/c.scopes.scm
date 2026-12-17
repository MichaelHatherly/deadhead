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
; A macro with no semicolon before a definition parses as its head: `weak_alias (a, b)` or
; `attribute_hidden` read as the name, leaving a parse error between the name and the
; parameters or after them, or the real head's tokens trailing the parameters, where a
; definition allows only attributes. Such a head defines nothing, nor does a keyword:
; `else if (f (x)) {` under `#ifdef` parses as a function named `if`. An error inside the
; parameters, from `double _Complex x` or a macro there, leaves the name defined.
((function_definition
   declarator: [
     (function_declarator
       declarator: (identifier) @definition.function
       parameters: (_) @_params .)
     (function_declarator
       declarator: (identifier) @definition.function
       parameters: (_) @_params . (attribute_specifier) .)
     (function_declarator
       declarator: (identifier) @definition.function
       parameters: (_) @_params . (attribute_specifier) . (attribute_specifier) .)
   ]
   body: (_) @_body)
 (#not-has-between? @definition.function @_params "ERROR")
 (#not-has-between? @_params @_body "ERROR")
 (#not-any-of? @definition.function
   "auto" "break" "case" "char" "const" "continue" "default" "do" "double" "else" "enum"
   "extern" "float" "for" "goto" "if" "inline" "int" "long" "register" "restrict" "return"
   "short" "signed" "sizeof" "static" "struct" "switch" "typedef" "union" "unsigned" "void"
   "volatile" "while" "_Alignas" "_Alignof" "_Atomic" "_Bool" "_Complex" "_Generic"
   "_Imaginary" "_Noreturn" "_Static_assert" "_Thread_local" "alignas" "alignof" "bool"
   "constexpr" "false" "nullptr" "static_assert" "thread_local" "true" "typeof"
   "typeof_unqual"))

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
