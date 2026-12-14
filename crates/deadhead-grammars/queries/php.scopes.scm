; PHP lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Function,
; method, and class names hoist to the enclosing scope so a sibling reference
; resolves; a class body is a scope so its methods hoist into it. Parameters are not
; captured: they form no cross-function cohesion edge.

; --- Scope regions ---
(program) @scope
(function_definition) @scope
(method_declaration) @scope
(class_declaration) @scope

; --- Function and method names (hoisted) ---
(function_definition name: (name) @definition.function)
(method_declaration name: (name) @definition.function)

; --- Class names (hoisted) ---
(class_declaration name: (name) @definition.class)

; --- Const bindings ---
(const_element (name) @definition.const)

; --- References ---
; A property read names a member, kept apart from the methods and functions a call reads,
; so a method beside a same-named property is reached only by a call. A `$name` local
; names a variable, which no function or method shares.
((name) @reference
  (#not-has-parent? @reference variable_name member_access_expression nullsafe_member_access_expression))
((variable_name (name) @reference.variable) @_variable
  (#not-has-parent? @_variable scoped_property_access_expression))
(member_access_expression name: (name) @reference.member)
(nullsafe_member_access_expression name: (name) @reference.member)
(scoped_property_access_expression name: (variable_name (name) @reference.member))

; --- Properties ---
; A property binds in the class body, where `$this->name` finds it. A promoted
; constructor parameter declares one from inside the constructor's scope, so its kind
; hoists it one level, into the class body.
(property_element name: (variable_name (name) @definition.member.field))
(property_promotion_parameter name: (variable_name (name) @definition.member.property))
