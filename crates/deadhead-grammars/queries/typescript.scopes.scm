; TypeScript lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Function,
; method, class, interface, and type alias names hoist to the enclosing scope so a sibling
; reference resolves; a class body or object literal is a scope so its methods hoist
; into it, where `this.name` finds them, and never reach file scope as definitions.
; A field binds in the class body too, so methods sharing `this.field` link. Both are
; members: only a property name reads them, never a bare name. Other
; parameters are not captured: they form no cross-function cohesion edge. Types and
; values are separate namespaces: an interface, alias, or type import is a
; @definition.type.<kind>, and a @reference.type in a type position looks there before
; the values, where a class declares its type.
; Scoping follows a module, which is strict: `let`, `const`, `class` and a function
; declaration bind throughout their block, hoisted with a temporal dead zone, so a nested
; function may read a `const` declared after it and no @binds_after applies. A block, a
; loop or `catch` header and a switch body are @scope.block, and a `var` is
; @function_scoped: it binds past them, in its function.

; --- Scope regions ---
(program) @scope
(function_declaration) @scope
(function_expression) @scope
(generator_function_declaration) @scope
(generator_function) @scope
(method_definition) @scope
(arrow_function) @scope
(class_body) @scope
(object) @scope
(class_declaration) @scope
(class_static_block) @scope
(statement_block) @scope.block
(for_statement) @scope.block
(for_in_statement) @scope.block
(catch_clause) @scope.block
(switch_body) @scope.block
(interface_declaration) @scope
(type_alias_declaration) @scope

; --- Function and method names (hoisted) ---
(function_declaration name: (identifier) @definition.function)
(generator_function_declaration name: (identifier) @definition.function)
(method_definition name: (property_identifier) @definition.member.function)

; --- Type names (hoisted) ---
(class_declaration name: (type_identifier) @definition.class)
(interface_declaration name: (type_identifier) @definition.type.struct)
(type_alias_declaration name: (type_identifier) @definition.type.struct)

; --- Type imports ---
; A type import names a type defined in another file. Units sharing it link within the
; file, and its uses stay cross-file references. A value import is a shared utility, not
; a shared concern, so it binds nothing.
(import_statement "type" (import_clause (identifier) @definition.type.import))
(import_statement "type" (import_clause (named_imports (import_specifier !alias name: (identifier) @definition.type.import))))
(import_statement "type" (import_clause (named_imports (import_specifier alias: (identifier) @definition.type.import))))
(import_specifier "type" !alias name: (identifier) @definition.type.import)
(import_specifier "type" alias: (identifier) @definition.type.import)

; --- Fields ---
; A declared field binds in the class body directly. A parameter property
; (`constructor(private x: T)`) declares a field from inside the constructor's scope,
; so its kind hoists it one level, into the class body.
(public_field_definition name: (property_identifier) @definition.member.field)
(required_parameter (accessibility_modifier) pattern: (identifier) @definition.member.property)
(required_parameter "readonly" pattern: (identifier) @definition.member.property)
(optional_parameter (accessibility_modifier) pattern: (identifier) @definition.member.property)
(optional_parameter "readonly" pattern: (identifier) @definition.member.property)

; --- Local bindings ---
; A module-level `const` is a definition other files import, as a function is; a `let`, or a
; `const` inside a function or block, is a local.
((lexical_declaration kind: "const" (variable_declarator name: (identifier) @definition.const)) @_decl
  (#has-parent? @_decl program export_statement))
((lexical_declaration kind: "const" (variable_declarator name: (identifier) @definition.local)) @_decl
  (#not-has-parent? @_decl program export_statement))
(lexical_declaration kind: "let" (variable_declarator name: (identifier) @definition.local))
(variable_declaration (variable_declarator name: (identifier) @definition.local)) @function_scoped
; A `for (const k of xs)` or `for (let k in o)` header declares its loop variable, and a
; `for (var k ...)` its function's.
(for_in_statement kind: ["let" "const"] left: (identifier) @definition.local)
(for_in_statement kind: "var" left: (identifier) @definition.local) @function_scoped

; --- References ---
; A property name, `this.name` or any receiver's, reads the members first; a bare name
; reads only the values, so it never reaches a method or field.
((identifier) @reference
  (#not-has-parent? @reference import_clause import_specifier export_specifier export_statement))
; An import or export, `export default Row` among them, names a value or a type, so it reads
; the types, then the values.
[(import_clause (identifier) @reference.type)
 (import_specifier (identifier) @reference.type)
 (export_specifier (identifier) @reference.type)
 (export_statement (identifier) @reference.type)]
; An object literal's key and a JSX attribute's name each name the property they set, so
; they read nothing.
((property_identifier) @reference.member
  (#not-has-parent? @reference.member pair jsx_attribute))
(type_identifier) @reference.type

; A shorthand property (`{ name }`) reads the variable it names, so it is a use.
(shorthand_property_identifier) @reference

; The grammar gives a tagged template no type arguments, so `styled.div<P>`...`` parses
; as `(styled.div < P) > `...``. The identifier between the two still names a type.
(binary_expression
  left: (binary_expression operator: "<" right: (identifier) @reference.type)
  operator: ">"
  right: (template_string))
