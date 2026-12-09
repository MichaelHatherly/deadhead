; Go lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Function,
; method, and type names hoist to the enclosing scope so a sibling reference
; resolves. A method is a member, reached only through a selector: a field name reads the
; members first, and a bare name reads only the values, so it never reaches a method.
; Parameters are not captured: they form no cross-function cohesion edge.
; A block, a closure, an `if`, `for` or `switch` header and a case clause are scopes, and a
; `:=` binds from the end of its @binds_after statement: never before it, in its own
; right-hand side, or outside its scope.

; --- Scope regions ---
(source_file) @scope
(function_declaration) @scope
(method_declaration) @scope
(func_literal) @scope
(block) @scope
(if_statement) @scope
(for_statement) @scope
(expression_switch_statement) @scope
(type_switch_statement) @scope
(select_statement) @scope
(expression_case) @scope
(type_case) @scope
(default_case) @scope
(communication_case) @scope

; --- Function and method names (hoisted) ---
(function_declaration name: (identifier) @definition.function)
(method_declaration name: (field_identifier) @definition.member.function)

; --- Type names (hoisted) ---
(type_spec name: (type_identifier) @definition.struct)

; --- Local bindings ---
(const_spec name: (identifier) @definition.const)
; `err` is filed as an assignment, still a variable but no fresh local: re-declaring the
; error in each `if err := ...` is Go's idiom, so shadowed_variable leaves it alone.
((short_var_declaration left: (expression_list (identifier) @definition.local)) @binds_after
  (#not-eq? @definition.local "err"))
((short_var_declaration left: (expression_list (identifier) @definition.assign)) @binds_after
  (#eq? @definition.assign "err"))

; --- References ---
[(identifier) (type_identifier)] @reference
(field_identifier) @reference.member
