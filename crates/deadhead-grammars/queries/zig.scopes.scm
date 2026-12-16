; Zig lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Parameters are
; not captured: they form no cross-function cohesion edge.
;
; A file is a struct, and a container's declarations are order-independent: each is in
; scope across the container, as a function is. A container's functions stay bare names,
; since its own code calls them unqualified; `self.f()` and `T.f()` read the members first,
; then the values, so they reach them too. A container's fields are members, which only an
; access after `.` reaches.

; --- Scope regions ---
; A block scopes the locals declared in it. A capture, `|x|`, binds nothing: its scope runs
; from the capture to the end of the body after it, which no node spans, and the compiler
; already rejects an unused capture and any name shadowing another, so leaving it out
; binds no use elsewhere.
(source_file) @scope
[(struct_declaration) (enum_declaration) (union_declaration) (opaque_declaration)] @scope
(function_declaration) @scope
(test_declaration) @scope
(block) @scope

; --- Functions (hoisted) ---
(function_declaration name: (identifier) @definition.function)

; --- Container declarations ---
; The grammar parses an assignment statement as a `variable_declaration` too, without the
; `const` or `var` keyword, so only a name after the keyword is declared. A
; container-level declaration nothing outside the file reaches is dead when unused, as a
; module-level `const` is in JavaScript.
((variable_declaration (identifier) @definition.const) @_declaration
  (#has-previous-sibling? @definition.const "const" "var")
  (#not-has-parent? @_declaration block comptime_statement))

; --- Locals ---
; `const x = x` reads an enclosing `x` on its right, so a local binds after its statement.
; A predicate reads the keyword before each name: a pattern anchoring the name to the
; keyword token matches only the first of `const a, const b`.
((variable_declaration (identifier) @definition.local) @binds_after
  (#has-previous-sibling? @definition.local "const" "var")
  (#has-parent? @binds_after block comptime_statement))

; --- Fields ---
(container_field name: (identifier) @definition.member.field)

; --- References ---
; A name after `.` reads the members: a field, a declaration reached through its container,
; or an enum literal `.a`. A label, an error name and the name of a field or a parameter
; read no variable; the type after it is a use, as a comptime parameter is often a type,
; and so is a field's default value.
((identifier) @reference
  (#not-has-parent? @reference field_expression field_initializer container_field
    block_label break_label parameter error_type error_set_declaration))
(parameter type: (identifier) @reference)
(container_field type: (identifier) @reference)
(container_field "=" . (identifier) @reference)
(field_expression object: (identifier) @reference)
(field_expression member: (identifier) @reference.member)
(field_initializer . (identifier) @reference.member)
(field_initializer (identifier) . (identifier) @reference .)
