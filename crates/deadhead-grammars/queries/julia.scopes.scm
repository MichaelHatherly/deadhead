; Julia lexical scopes. A second query feeding deadhead's binding resolver: @scope
; marks a region, @definition.<kind> a name-introducing identifier, @reference a
; name use. Function, type, and macro names (@definition.function/struct/macro)
; bind in the enclosing scope so a sibling reference resolves; the resolver hoists
; them. Parameters are not captured: a function's parameters are never shared
; across functions, so they form no cohesion edge, and an unbound parameter
; reference is the correct outcome. Node types match tree-sitter-julia.

; --- Scope regions ---
(source_file) @scope
(module_definition) @scope
(function_definition) @scope
(macro_definition) @scope
(struct_definition) @scope
(abstract_definition) @scope
(for_statement) @scope
(while_statement) @scope
(let_statement) @scope
(do_clause) @scope
(comprehension_expression) @scope
(generator) @scope
; A short-form `f(x) = ...` is a function too, so its name hoists out of it to the
; enclosing module, as a long-form definition's does.
(assignment . [
  (call_expression . (identifier))
  (typed_expression . [
    (call_expression . (identifier))
    (where_expression . (call_expression . (identifier)))
  ])
  (where_expression . [
    (call_expression . (identifier))
    (typed_expression . (call_expression . (identifier)))
  ])
]) @scope

; --- Function and macro names (hoisted to the enclosing scope) ---
; Each signature shape is an alternative under one root: tree-sitter analyses a parent
; step at compile time once per occurrence, which costs Julia about a millisecond each.
(function_definition (signature [
  (call_expression . (identifier) @definition.function)
  (where_expression [
    (call_expression . (identifier) @definition.function)
    (typed_expression (call_expression . (identifier) @definition.function))
  ])
  (typed_expression [
    (call_expression . (identifier) @definition.function)
    (where_expression (call_expression . (identifier) @definition.function))
  ])
]))
; A macro is called only as `@name`, a name its sigil sets apart from every other, so it
; binds among the variables, which only a `@name` reference reads.
(macro_definition (signature (call_expression . (identifier) @definition.variable.macro)))

; Short-form `f(x) = ...`: the name is the first identifier of the signature call,
; anchored to the assignment's first child so a plain `z = ...` never matches here.
(assignment . [
  (call_expression . (identifier) @definition.function)
  (typed_expression . [
    (call_expression . (identifier) @definition.function)
    (where_expression . (call_expression . (identifier) @definition.function))
  ])
  (where_expression . [
    (call_expression . (identifier) @definition.function)
    (typed_expression . (call_expression . (identifier) @definition.function))
  ])
])

; --- Type names (hoisted), across plain, parametric, and subtype heads ---
(struct_definition (type_head . [
  (identifier) @definition.struct
  (parametrized_type_expression . (identifier) @definition.struct)
  (binary_expression . [
    (identifier) @definition.struct
    (parametrized_type_expression . (identifier) @definition.struct)
  ])
]))
(abstract_definition (type_head . [
  (identifier) @definition.struct
  (parametrized_type_expression . (identifier) @definition.struct)
  (binary_expression . [
    (identifier) @definition.struct
    (parametrized_type_expression . (identifier) @definition.struct)
  ])
]))

; --- const and local bindings ---
; Two binding kinds mirror Julia's scope rule. A `for`/`let` head always binds a
; fresh variable, `definition.local`; a statement assignment binds a fresh
; variable only when no enclosing local carries the name, otherwise it rebinds
; that one, `definition.assign`. The resolver treats both as definitions;
; `shadowed_variable` reads the split, since only a fresh-binding form can hide
; an enclosing name.
(const_statement (assignment . (identifier) @definition.const))
(for_binding . (identifier) @definition.local)
(let_statement (assignment . (identifier) @definition.local))
; A statement-position assignment: one directly under a source file or a block.
; Its first child is the bound identifier; short-form defs have a call_expression
; first, so they never match here. The statement anchor keeps a call-site keyword
; argument (`sort!(xs; by = f)`) and a NamedTuple field (`(added = true,)`) from
; reading as bindings: both are assignment-shaped, neither binds a name.
(source_file (assignment . (identifier) @definition.assign))
(block (assignment . (identifier) @definition.assign))

; --- References: every identifier use ---
((identifier) @reference
  (#not-has-ancestor? @reference macro_identifier))
; A macro call names the macro among the variables. `@M.N.m` spells its qualifier inside
; the macro name, as one flat access whose last identifier is the macro and whose others
; name modules.
(macro_identifier (identifier) @reference.variable)
(macro_identifier (field_expression (identifier) @reference.variable .))
(macro_identifier (field_expression (identifier) @reference . (identifier)))
