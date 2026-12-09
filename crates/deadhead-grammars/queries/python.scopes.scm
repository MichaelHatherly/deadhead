; Python lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Function
; and class names hoist to the enclosing scope so a sibling reference resolves.
; Parameters are not captured: they form no cross-function cohesion edge.
; A function nested in a class body never sees the class's names by bare name, so a
; definition whose nearest enclosing class or function is a class is a member: a method,
; a nested class, a class attribute or a field `__init__` assigns. Only an attribute
; (`self.name`, `cls.name`, `S.name`, any receiver) or the class body itself reads the
; members first; a bare name elsewhere reads the values.

; --- Scope regions ---
(module) @scope
(function_definition) @scope
(class_definition) @scope
(lambda) @scope

; --- Function names (hoisted) ---
((function_definition name: (identifier) @definition.function) @_def
  (#not-nearest-ancestor? @_def class_definition function_definition))
((function_definition name: (identifier) @definition.member.function) @_def
  (#nearest-ancestor? @_def class_definition function_definition))

; --- Class names (hoisted) ---
((class_definition name: (identifier) @definition.class) @_def
  (#not-nearest-ancestor? @_def class_definition function_definition))
((class_definition name: (identifier) @definition.member.class) @_def
  (#nearest-ancestor? @_def class_definition function_definition))

; --- Local bindings and class attributes ---
((assignment left: (identifier) @definition.local)
  (#not-nearest-ancestor? @definition.local class_definition function_definition))
((assignment left: (identifier) @definition.member.field)
  (#nearest-ancestor? @definition.member.field class_definition function_definition))

; --- References ---
; An attribute's name reads the members; its receiver, like any other bare name, reads them
; only in a class body or a function's header. A header, the defaults and annotations, runs
; where its function is defined, so a method's reads the class body's members first; with no
; class in reach the lookup falls back to the values. A function nested in a method reaches
; the class's members from its header too, which Python would not. A parameter's own name is
; a bare use. A header's nearest function, block, lambda or class is its function.
((identifier) @reference
  (#not-has-parent? @reference attribute)
  (#not-nearest-ancestor? @reference class_definition function_definition lambda)
  (#not-nearest-ancestor? @reference function_definition block lambda class_definition))
((identifier) @reference.member
  (#not-has-parent? @reference.member attribute)
  (#nearest-ancestor? @reference.member class_definition function_definition lambda))
((attribute object: (identifier) @reference)
  (#not-nearest-ancestor? @reference class_definition function_definition lambda)
  (#not-nearest-ancestor? @reference function_definition block lambda class_definition))
((attribute object: (identifier) @reference.member)
  (#nearest-ancestor? @reference.member class_definition function_definition lambda))
(attribute attribute: (identifier) @reference.member)
([(parameters (identifier) @reference)
  (typed_parameter (identifier) @reference)
  (list_splat_pattern (identifier) @reference)
  (dictionary_splat_pattern (identifier) @reference)
  (default_parameter name: (identifier) @reference)
  (typed_default_parameter name: (identifier) @reference)]
  (#nearest-ancestor? @reference function_definition block lambda class_definition))
((identifier) @reference.member
  (#not-has-parent? @reference.member attribute parameters typed_parameter list_splat_pattern
    dictionary_splat_pattern default_parameter typed_default_parameter)
  (#nearest-ancestor? @reference.member function_definition block lambda class_definition))
([(default_parameter value: (identifier) @reference.member)
  (typed_default_parameter value: (identifier) @reference.member)
  (attribute object: (identifier) @reference.member)]
  (#nearest-ancestor? @reference.member function_definition block lambda class_definition))

; --- Fields ---
; A field `__init__` assigns through `self` hoists into the class body enclosing
; `__init__`, so methods reading or writing `self.name` link. Only `__init__` declares
; one: an assignment in another method is a use of the field, not a second definition.
(function_definition
  name: (identifier) @_init
  body: (block
    (expression_statement
      (assignment left: (attribute object: (identifier) @_self attribute: (identifier) @definition.member.property))))
  (#eq? @_init "__init__")
  (#eq? @_self "self"))

; --- Quoted annotations ---
; A quoted annotation (`x: "Node"`) names a type the file cannot spell yet. Only a bare
; name is read; a quoted expression (`"list[Node]"`) is left unparsed.
((string_content) @reference
  (#has-ancestor? @reference type)
  (#match? @reference "^[A-Za-z_][A-Za-z0-9_]*$"))
