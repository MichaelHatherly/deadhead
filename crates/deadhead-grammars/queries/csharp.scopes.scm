; C# lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. A type body is a
; scope its members bind in, each in scope across the body. A simple name finds a local,
; then a member of any kind, so a method binds among the values as a field does: a local of
; the same name hides it, and a method passed as a delegate, `list.Select(Convert)`, reads
; it. Parameters are not captured: they form no cross-function cohesion edge. A namespace
; declares no scope: its types bind in the file, where the linkage finds them by namespace.

; --- Scope regions ---
(compilation_unit) @scope
[(class_declaration) (struct_declaration) (record_declaration) (interface_declaration)
 (enum_declaration)] @scope
[(method_declaration) (constructor_declaration) (destructor_declaration)
 (operator_declaration) (conversion_operator_declaration) (local_function_statement)
 (accessor_declaration) (lambda_expression) (anonymous_method_expression)] @scope
[(block) (for_statement) (foreach_statement) (using_statement) (fixed_statement)
 (catch_clause) (switch_body) (query_expression)] @scope

; --- Types (hoisted) ---
[(class_declaration name: (identifier) @definition.class)
 (struct_declaration name: (identifier) @definition.class)
 (record_declaration name: (identifier) @definition.class)
 (interface_declaration name: (identifier) @definition.class)
 (enum_declaration name: (identifier) @definition.class)
 (delegate_declaration name: (identifier) @definition.class)]

; --- Methods (hoisted) ---
; A local function is in scope across its block, before its declaration too.
(method_declaration name: (identifier) @definition.function)
(local_function_statement name: (identifier) @definition.function)

; --- Fields ---
; A field, property, event or enum member binds in its type's body, where `this.name` and a
; bare `name` both find it.
(field_declaration (variable_declaration (variable_declarator name: (identifier) @definition.field)))
(event_field_declaration (variable_declaration (variable_declarator name: (identifier) @definition.field)))
[(property_declaration name: (identifier) @definition.field)
 (event_declaration name: (identifier) @definition.field)
 (enum_member_declaration name: (identifier) @definition.field)]

; --- Locals ---
; A local binds from the end of its declarator: never before it or in its own initializer.
; A `using` local binds nothing: its scope's end disposes it, so it is used without being
; read.
((local_declaration_statement
   (variable_declaration (variable_declarator name: (identifier) @definition.local) @binds_after)) @_statement
  (#not-match? @_statement "^(await\\s+)?using\\s"))
(local_declaration_statement
  (variable_declaration (variable_declarator (tuple_pattern name: (identifier) @definition.local)) @binds_after))
([(for_statement) (fixed_statement)]
  (variable_declaration (variable_declarator name: (identifier) @definition.local) @binds_after))
(foreach_statement left: (identifier) @definition.local)
(foreach_statement left: (tuple_pattern name: (identifier) @definition.local))
(catch_declaration name: (identifier) @definition.local)
; `out var n` and a pattern's `is T t` bind in the scope around the expression, as the
; compiler reads an `if` condition's variables after the `if`.
[(declaration_expression name: (identifier) @definition.local)
 (declaration_pattern name: (identifier) @definition.local)]
[(from_clause name: (identifier) @definition.local)
 (let_clause . (identifier) @definition.local)]

; --- References ---
; A name after `.` reads the members: a field, a method or a nested type reached through a
; value or a type. A label reads no variable.
((identifier) @reference
  (#not-has-parent? @reference member_access_expression qualified_name labeled_statement
    goto_statement))
(member_access_expression expression: (identifier) @reference)
(member_access_expression name: (identifier) @reference.member)
(qualified_name qualifier: (identifier) @reference)
(qualified_name name: (identifier) @reference.member)
