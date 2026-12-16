; Swift lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. A type body or
; extension is a scope its members bind in, each in scope across the body. A simple name
; finds a local, then a member of any kind, so a method binds among the values as a property
; does: a local of the same name hides it. Parameters are not captured: they form no
; cross-function cohesion edge.

; --- Scope regions ---
; A conditional binding, `if let v = o`, scopes `v` to the statement and its branches. A
; `guard let` binds in the scope around it instead, after the guard.
(source_file) @scope
[(class_declaration) (protocol_declaration)] @scope
[(function_declaration) (init_declaration) (deinit_declaration) (subscript_declaration)
 (computed_getter) (computed_setter) (willset_clause) (didset_clause) (lambda_literal)] @scope
[(statements) (if_statement) (while_statement) (for_statement) (switch_entry)
 (catch_block)] @scope

; --- Types (hoisted) ---
; An extension adds to a type and declares none.
[(class_declaration name: (type_identifier) @definition.class)
 (protocol_declaration name: (type_identifier) @definition.class)
 (typealias_declaration name: (type_identifier) @definition.class)]

; --- Functions (hoisted) ---
; A local function is in scope across its block, before its declaration too.
[(function_declaration "func" . (simple_identifier) @definition.function)
 (protocol_function_declaration "func" . (simple_identifier) @definition.function)]

; --- Properties ---
; A stored or computed property binds in its type's body, where `self.name` and a bare
; `name` both find it. An enum case is named after a dot, `.done`, so it binds among the
; members and a bare name finds a method sharing it. A top-level `let` or `var` binds
; across its file, and its module reaches it.
(class_body (property_declaration name: (pattern bound_identifier: (simple_identifier) @definition.field)))
(protocol_body (protocol_property_declaration name: (pattern bound_identifier: (simple_identifier) @definition.field)))
(enum_entry name: (simple_identifier) @definition.member.field)
(source_file (property_declaration name: (pattern bound_identifier: (simple_identifier) @definition.const)))

; --- Locals ---
; A local binds after its statement: never in its own initializer. A tuple pattern,
; `let (a, b) = t`, binds each element.
((property_declaration name: (pattern bound_identifier: (simple_identifier) @definition.local)) @binds_after
  (#has-parent? @binds_after statements))
((property_declaration name: (pattern (pattern . (simple_identifier) @definition.local))) @binds_after
  (#has-parent? @binds_after statements))
; An optional binding naming the value it unwraps, `if let x`, `if let x = x` or
; `if let x = self.x`, keeps reading that name, so it declares nothing: a reference finds
; the outer variable, holding the same value.
([(if_statement bound_identifier: (simple_identifier) @definition.local . "=" . condition: (_) @_value)
  (while_statement bound_identifier: (simple_identifier) @definition.local . "=" . condition: (_) @_value)]
  (#not-match? @_value "^(self\\.)?[A-Za-z_][A-Za-z0-9_]*$"))
([(if_statement bound_identifier: (simple_identifier) @definition.local . "=" . condition: (simple_identifier) @_value)
  (while_statement bound_identifier: (simple_identifier) @definition.local . "=" . condition: (simple_identifier) @_value)]
  (#not-eq? @definition.local @_value))
([(if_statement bound_identifier: (simple_identifier) @definition.local . "=" . condition: (navigation_expression target: (self_expression) suffix: (navigation_suffix suffix: (_) @_value)))
  (while_statement bound_identifier: (simple_identifier) @definition.local . "=" . condition: (navigation_expression target: (self_expression) suffix: (navigation_suffix suffix: (_) @_value)))]
  (#not-eq? @definition.local @_value))
[(if_statement condition: (pattern bound_identifier: (simple_identifier) @definition.local))
 (while_statement condition: (pattern bound_identifier: (simple_identifier) @definition.local))]
((guard_statement bound_identifier: (simple_identifier) @definition.local . "=" . condition: (_) @_value) @binds_after
  (#not-match? @_value "^(self\\.)?[A-Za-z_][A-Za-z0-9_]*$"))
((guard_statement bound_identifier: (simple_identifier) @definition.local . "=" . condition: (simple_identifier) @_value) @binds_after
  (#not-eq? @definition.local @_value))
((guard_statement bound_identifier: (simple_identifier) @definition.local . "=" . condition: (navigation_expression target: (self_expression) suffix: (navigation_suffix suffix: (_) @_value))) @binds_after
  (#not-eq? @definition.local @_value))
((guard_statement condition: (pattern bound_identifier: (simple_identifier) @definition.local)) @binds_after)
(for_statement item: (pattern bound_identifier: (simple_identifier) @definition.local))
(for_statement item: (pattern (pattern . (simple_identifier) @definition.local)))
; `case let z`, `case .b(let x)` and `case let .c(y, z)` bind in the entry. A leading `let`
; binds each name standing alone in a pattern beneath it, so the case name `.s` in
; `case let (.s(l), .s(r))`, beside its own patterns, binds nothing.
((pattern (value_binding_pattern) bound_identifier: (simple_identifier) @definition.local) @_pattern
  (#has-ancestor? @_pattern switch_pattern))
(switch_pattern (pattern (value_binding_pattern) (pattern . (simple_identifier) @definition.local .)))
(switch_pattern (pattern (value_binding_pattern) (pattern (pattern . (simple_identifier) @definition.local .))))
(catch_block error: (pattern bound_identifier: (simple_identifier) @definition.local))
(catch_block error: (pattern (pattern bound_identifier: (simple_identifier) @definition.local)))

; --- References ---
; A name after `.` reads the members: a property, a method or a nested type reached through
; a value or a type, or an implicit member, `.make()`, through the type the context expects.
; An argument label and a parameter's own names read nothing, and an import names a module.
((simple_identifier) @reference
  (#not-has-parent? @reference navigation_suffix value_argument_label parameter identifier
    prefix_expression))
((prefix_expression target: (simple_identifier) @reference.member)
  (#has-previous-sibling? @reference.member "."))
((prefix_expression target: (simple_identifier) @reference)
  (#not-has-previous-sibling? @reference "."))
(type_identifier) @reference
(navigation_suffix suffix: (simple_identifier) @reference.member)
