; Elixir lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Parameters are not
; captured: they form no cross-function cohesion edge.
;
; A pattern binds the variables it names, and naming one again rebinds it: `x = x + 1` reads
; the `x` before it and binds a new one after it. Every binding is `definition.assign`, since
; Elixir has no form that binds fresh where a match would rebind, so none hides another.
; Bindings made inside an `if`, `case`, `fn` or any other block stay in it.
;
; A pattern binds the names up to four nodes inside it, which reaches `{:ok, x}`, `[h | t]`
; and `%{key: v}`; a name nested deeper binds nothing and reads as a use. Inside a pattern,
; a pinned `^x`, a call such as `unquote(x)`, its name and arguments both, and a bitstring
; segment's type after `::`, `binary-size(n)`, bind nothing. A `-` appears in a pattern only
; in such a type.

; --- Scope regions ---
; A module holds its functions, and each function its clauses' bindings. Every other `do`
; block, and each arm, handler and `fn` clause, scopes what it binds. A `for` or `with` binds
; in its generators and reads them in its body, so the whole call is its scope.
(source) @scope
((call target: (identifier) @_k) @scope
 (#any-of? @_k "defmodule" "defprotocol" "defimpl" "def" "defp" "defmacro" "defmacrop"
   "defguard" "defguardp" "for" "with"))
((call target: (identifier) @_k (do_block) @scope)
 (#not-any-of? @_k "defmodule" "defprotocol" "defimpl" "def" "defp" "defmacro" "defmacrop"
   "defguard" "defguardp"))
[(else_block) (after_block) (stab_clause)] @scope

; --- Functions (hoisted) ---
((call
   target: (identifier) @_def
   (arguments
     .
     [(call target: (identifier) @definition.function)
      (identifier) @definition.function
      (binary_operator
        left: [(call target: (identifier) @definition.function) (identifier) @definition.function]
        operator: "when")]))
 (#any-of? @_def "def" "defp" "defmacro" "defmacrop" "defguard" "defguardp" "defdelegate"))

; --- Pattern bindings ---
; A match binds after its right side runs, and a generator after its source does. A match is
; a statement, or a clause of a `for` or `with`; one written as a function's parameter binds
; a parameter, which no definition captures.
((binary_operator left: [(identifier) @definition.assign
          (_ [(identifier) @definition.assign
              (_ (identifier) @definition.assign)
              (_ (_ (identifier) @definition.assign))
              (_ (_ (_ (identifier) @definition.assign)))])] operator: "=") @binds_after
 (#has-parent? @binds_after source do_block body else_block after_block)
 (#not-has-parent? @definition.assign unary_operator arguments call)
 (#not-has-previous-sibling? @definition.assign "::" "-")
 (#not-ancestor-match? @definition.assign "binary_operator" "^[A-Za-z0-9_]+-"))
((call
   target: (identifier) @_k
   (arguments (binary_operator left: [(identifier) @definition.assign
          (_ [(identifier) @definition.assign
              (_ (identifier) @definition.assign)
              (_ (_ (identifier) @definition.assign))
              (_ (_ (_ (identifier) @definition.assign)))])] operator: ["=" "<-"]) @binds_after))
 (#any-of? @_k "for" "with")
 (#not-has-parent? @definition.assign unary_operator arguments call)
 (#not-has-previous-sibling? @definition.assign "::" "-")
 (#not-ancestor-match? @definition.assign "binary_operator" "^[A-Za-z0-9_]+-"))

; An arm's, handler's or `fn` clause's pattern binds for its body, a guard aside. A `cond`
; arm's condition is an expression and binds nothing. A bare name is an argument of the arm
; itself, so it takes no predicate on its parent.
((stab_clause
   left: [(arguments (identifier) @definition.assign)
          (binary_operator left: (arguments (identifier) @definition.assign) operator: "when")]) @_arm
 (#not-has-parent? @_arm do_block))
((stab_clause
   left: [(arguments (_ [(identifier) @definition.assign
              (_ (identifier) @definition.assign)
              (_ (_ (identifier) @definition.assign))
              (_ (_ (_ (identifier) @definition.assign)))]))
          (binary_operator left: (arguments (_ [(identifier) @definition.assign
              (_ (identifier) @definition.assign)
              (_ (_ (identifier) @definition.assign))
              (_ (_ (_ (identifier) @definition.assign)))])) operator: "when")]) @_arm
 (#not-has-parent? @_arm do_block)
 (#not-has-parent? @definition.assign unary_operator arguments call)
 (#not-has-previous-sibling? @definition.assign "::" "-")
 (#not-ancestor-match? @definition.assign "binary_operator" "^[A-Za-z0-9_]+-"))
((call
   target: (identifier) @_k
   (do_block
     (stab_clause
       left: [(arguments (identifier) @definition.assign)
              (binary_operator left: (arguments (identifier) @definition.assign) operator: "when")])))
 (#any-of? @_k "case" "receive"))
((call
   target: (identifier) @_k
   (do_block
     (stab_clause
       left: [(arguments (_ [(identifier) @definition.assign
              (_ (identifier) @definition.assign)
              (_ (_ (identifier) @definition.assign))
              (_ (_ (_ (identifier) @definition.assign)))]))
              (binary_operator left: (arguments (_ [(identifier) @definition.assign
              (_ (identifier) @definition.assign)
              (_ (_ (identifier) @definition.assign))
              (_ (_ (_ (identifier) @definition.assign)))])) operator: "when")])))
 (#any-of? @_k "case" "receive")
 (#not-has-parent? @definition.assign unary_operator arguments call)
 (#not-has-previous-sibling? @definition.assign "::" "-")
 (#not-ancestor-match? @definition.assign "binary_operator" "^[A-Za-z0-9_]+-"))

; --- References ---
; A remote call's name after `.` reads the module's or value's members; the module or value
; before it is a bare name. A module attribute's own name, `@a` or `@a value`, reads nothing,
; while its value is read, unless it is a typespec, which names functions and types without
; running them. A construct's own name, such as `def` or `case`, is a call's target and
; reads nothing; a variable may carry the same name. An atom passed to a call, `plug :name`,
; may name a function of the module, so it reads that name.
((identifier) @reference
 (#not-has-parent? @reference dot call unary_operator)
 (#not-ancestor-match? @reference "unary_operator" "^@(spec|callback|macrocallback|type|typep|opaque)\\b"))
((unary_operator operand: (identifier) @reference) @_op
 (#not-match? @_op "^@"))
((call target: (identifier) @reference) @_call
 (#not-has-parent? @_call unary_operator)
 (#not-ancestor-match? @reference "unary_operator" "^@(spec|callback|macrocallback|type|typep|opaque)\\b")
 (#not-any-of? @reference
   "def" "defp" "defmacro" "defmacrop" "defguard" "defguardp" "defdelegate" "defmodule"
   "defprotocol" "defimpl" "defstruct" "defexception" "defoverridable" "if" "unless" "case"
   "cond" "with" "for" "receive" "try" "quote" "unquote" "unquote_splicing" "import" "alias"
   "require" "use"))
((unary_operator operand: (call target: (identifier) @reference)) @_op
 (#not-match? @_op "^@"))
((dot left: (identifier) @reference)
 (#not-ancestor-match? @reference "unary_operator" "^@(spec|callback|macrocallback|type|typep|opaque)\\b"))
((dot right: (identifier) @reference.member)
 (#not-ancestor-match? @reference.member "unary_operator" "^@(spec|callback|macrocallback|type|typep|opaque)\\b"))
(call (arguments (atom) @reference.tokens))
