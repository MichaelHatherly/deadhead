; Java lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Method
; and class names hoist to the enclosing scope so a sibling reference resolves; a
; class body is a scope so its methods hoist into it. Methods and variables are separate
; namespaces (JLS 6.5): a method is a member, which only a call or a method reference
; reads, and a local of the same name never hides it. A type use is a `type_identifier`,
; so it is captured too: a same-package class reference resolves against the package.
; Parameters are not captured: they form no cross-function cohesion edge. A block, a
; lambda, a `for` header and a switch body are scopes, and a local binds from the end of its
; @binds_after declarator: never before it, in its own initializer, or outside its scope.

; --- Scope regions ---
(program) @scope
(class_declaration) @scope
(interface_declaration) @scope
(method_declaration) @scope
(constructor_declaration) @scope
(block) @scope
(lambda_expression) @scope
(for_statement) @scope
(switch_block) @scope

; --- Method names (hoisted) ---
(method_declaration name: (identifier) @definition.member.function)

; --- Class names (hoisted) ---
(class_declaration name: (identifier) @definition.class)

; --- Local bindings ---
(local_variable_declaration
  declarator: (variable_declarator name: (identifier) @definition.local) @binds_after)

; --- References ---
; A call's name and a method reference's name, bare, after any receiver or after type
; arguments, read the members first; every other name reads only the values.
((identifier) @reference
  (#not-has-parent? @reference method_invocation method_reference))
(type_identifier) @reference
(method_invocation object: (identifier) @reference)
(method_invocation name: (identifier) @reference.member)
((method_reference (identifier) @reference)
  (#not-has-previous-sibling? @reference "::" type_arguments))
((method_reference (identifier) @reference.member)
  (#has-previous-sibling? @reference.member "::" type_arguments))

; --- Fields ---
; A field binds in the class body, where `this.name` and a bare `name` both find it.
(field_declaration declarator: (variable_declarator name: (identifier) @definition.field))

; --- Factory names in strings ---
; JUnit calls a `@MethodSource` factory by the name its string spells, so a bare name there
; reads the members as a call does. A `Class#method` name reaches outside the file.
((annotation
   name: [(identifier) @_source (scoped_identifier name: (identifier) @_source)]
   arguments: (annotation_argument_list
     [(string_literal (string_fragment) @reference.member)
      (element_value_array_initializer (string_literal (string_fragment) @reference.member))]))
 (#eq? @_source "MethodSource")
 (#match? @reference.member "^[A-Za-z_$][A-Za-z0-9_$]*$"))
