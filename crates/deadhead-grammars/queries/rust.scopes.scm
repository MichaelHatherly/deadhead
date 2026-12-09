; Rust lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Function
; and named-type names hoist to the enclosing scope so a sibling reference resolves;
; an impl body is a scope so its methods hoist into it, in the member namespace: a bare
; name never reaches a method or an associated const, only `self.name()` or a path
; `Self::name` does, and those read the members first. Parameters are not captured:
; they form no cross-function cohesion edge. A block is a scope, and a `let` binds from
; the end of its @binds_after: never before it, in its own initializer, or outside the block.

; --- Scope regions ---
(source_file) @scope
(function_item) @scope
(impl_item) @scope
(mod_item) @scope
(trait_item) @scope
(block) @scope

; --- Function names (hoisted) ---
; A `declaration_list` is the body of a mod, an impl, a trait or an extern block, and only
; a mod's holds items a bare name reaches.
((function_item name: (identifier) @definition.function) @_item
  (#not-has-parent? @_item declaration_list))
(mod_item body: (declaration_list (function_item name: (identifier) @definition.function)))
([(impl_item body: (declaration_list (function_item name: (identifier) @definition.member.function)))
  (trait_item body: (declaration_list (function_item name: (identifier) @definition.member.function)))])

; --- Type names (hoisted) ---
(struct_item name: (type_identifier) @definition.struct)
(enum_item name: (type_identifier) @definition.struct)
; An impl's associated type is named through its trait, never bare, so it defines nothing
; here; hoisted, it would otherwise surface as a top-level type.
((type_item name: (type_identifier) @definition.struct)
  (#not-has-ancestor? @definition.struct impl_item trait_item))

; --- Local bindings ---
((const_item name: (identifier) @definition.const) @_item
  (#not-has-parent? @_item declaration_list))
(mod_item body: (declaration_list (const_item name: (identifier) @definition.const)))
([(impl_item body: (declaration_list (const_item name: (identifier) @definition.member.const)))
  (trait_item body: (declaration_list (const_item name: (identifier) @definition.member.const)))])
(let_declaration pattern: (identifier) @definition.local) @binds_after

; --- References ---
; A shorthand initializer's name is read below, with the fields. A path's last segment,
; `Self::name` or `module::name`, reads the members first, so an associated function is
; found through its type; any other segment is a bare use.
((type_identifier) @reference
  (#not-has-parent? @reference shorthand_field_initializer))
((identifier) @reference
  (#not-has-parent? @reference shorthand_field_initializer scoped_identifier token_tree))
(scoped_identifier path: (identifier) @reference)
(scoped_identifier name: (identifier) @reference.member)
; A macro's arguments are loose tokens, read as the same code reads outside one: a token
; after `self.` or a path's `::` reads the members, one after another receiver's `.` is no
; use, and any other is a bare use.
((token_tree (identifier) @reference)
  (#not-has-previous-sibling? @reference "." "::"))
(token_tree (self) . "." . (identifier) @reference.member)
(token_tree "::" . (identifier) @reference.member)
; A token tree reads the contextual keyword `default` as a keyword token, a variable too.
(token_tree "default" @reference)

; --- Fields ---
; A struct field binds at the scope holding the struct, and `self.name` is a use, so
; methods sharing a field, or calling one another through `self`, link. Only a `self`
; access reads as a use: `other.name` on another value says nothing about this type.
; A bare name never reaches a field, so fields sit in the second namespace, which only
; a `self.name` access reads first; a call `self.name()` reads the members, where the
; methods are, with or without a turbofish.
(field_declaration name: (field_identifier) @definition.type.field)
(call_expression
  function: [(field_expression value: (self) field: (field_identifier) @reference.member)
    (generic_function
      function: (field_expression value: (self) field: (field_identifier) @reference.member))])
((field_expression value: (self) field: (field_identifier) @reference.type) @_access
  (#not-has-parent? @_access call_expression generic_function))
; A struct expression initializes the fields it names. A shorthand `name` is also the
; local it reads, which the values find when no field of that name is in scope.
(field_initializer field: (field_identifier) @reference.type)
(shorthand_field_initializer (identifier) @reference.type)

; --- Format strings ---
; A macro's arguments are an opaque token tree. An identifier token in it is a use through
; the pattern above, but a format string names its inline arguments inside the literal:
; `{name}`, `{name:spec}`, a `name$` width. @reference.braced reads each as a use. Every
; string directly in a format-family macro's arguments counts, a non-template one included:
; reading a stray placeholder as a use can only hide an unused name, never invent one. A
; macro nested in another's arguments is tokens too: its name, `!`, then its own tree.
([(macro_invocation
    macro: [(identifier) @_format (scoped_identifier name: (identifier) @_format)]
    (token_tree [(string_literal) (raw_string_literal)] @reference.braced))
  (token_tree
    (identifier) @_format
    .
    "!"
    .
    (token_tree [(string_literal) (raw_string_literal)] @reference.braced))]
  (#any-of? @_format
    "format" "format_args" "print" "println" "eprint" "eprintln" "write" "writeln"
    "panic" "assert" "assert_eq" "assert_ne" "debug_assert" "debug_assert_eq"
    "debug_assert_ne" "unreachable" "todo" "unimplemented"
    "trace" "debug" "info" "warn" "error"
    "anyhow" "bail" "ensure" "eyre"))
