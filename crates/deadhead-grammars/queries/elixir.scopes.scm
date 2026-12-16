; Elixir lexical scopes. Feeds deadhead's binding resolver: @scope marks a region,
; @definition.<kind> a name-introducing identifier, @reference a name use. Parameters are not
; captured: they form no cross-function cohesion edge.
;
; A pattern binds the variables it names, fresh: `x = x + 1` reads the `x` before it and binds
; a new one after it. Bindings made inside an `if`, `case`, `fn` or any other block stay in it.
; A pattern binds the names up to four nodes inside it, which reaches `{:ok, x}`, `[h | t]`
; and `%{key: v}`; a name nested deeper binds nothing and reads as a use.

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
; a parameter, which no definition captures. A pinned `^x` reads `x` and binds nothing.
((binary_operator left: [(identifier) @definition.local
          (_ [(identifier) @definition.local
              (_ (identifier) @definition.local)
              (_ (_ (identifier) @definition.local))
              (_ (_ (_ (identifier) @definition.local)))])] operator: "=") @binds_after
 (#has-parent? @binds_after source do_block body else_block after_block)
 (#not-has-parent? @definition.local unary_operator))
((call
   target: (identifier) @_k
   (arguments (binary_operator left: [(identifier) @definition.local
          (_ [(identifier) @definition.local
              (_ (identifier) @definition.local)
              (_ (_ (identifier) @definition.local))
              (_ (_ (_ (identifier) @definition.local)))])] operator: ["=" "<-"]) @binds_after))
 (#any-of? @_k "for" "with")
 (#not-has-parent? @definition.local unary_operator))

; An arm's, handler's or `fn` clause's pattern binds for its body, a guard aside. A `cond`
; arm's condition is an expression and binds nothing.
((stab_clause
   left: [(arguments [(identifier) @definition.local
             (_ [(identifier) @definition.local
                 (_ (identifier) @definition.local)
                 (_ (_ (identifier) @definition.local))
                 (_ (_ (_ (identifier) @definition.local)))])])
          (binary_operator left: (arguments [(identifier) @definition.local
             (_ [(identifier) @definition.local
                 (_ (identifier) @definition.local)
                 (_ (_ (identifier) @definition.local))
                 (_ (_ (_ (identifier) @definition.local)))])]) operator: "when")]) @_arm
 (#not-has-parent? @_arm do_block)
 (#not-has-parent? @definition.local unary_operator))
((call
   target: (identifier) @_k
   (do_block
     (stab_clause
       left: [(arguments [(identifier) @definition.local
             (_ [(identifier) @definition.local
                 (_ (identifier) @definition.local)
                 (_ (_ (identifier) @definition.local))
                 (_ (_ (_ (identifier) @definition.local)))])])
              (binary_operator left: (arguments [(identifier) @definition.local
             (_ [(identifier) @definition.local
                 (_ (identifier) @definition.local)
                 (_ (_ (identifier) @definition.local))
                 (_ (_ (_ (identifier) @definition.local)))])]) operator: "when")])))
 (#any-of? @_k "case" "receive")
 (#not-has-parent? @definition.local unary_operator))

; --- References ---
; A remote call's name after `.` reads the module's or value's members; the module or value
; before it is a bare name. A pinned `^x` reads `x`. A module attribute's name and a
; construct's own name read nothing.
((identifier) @reference
 (#not-has-parent? @reference dot)
 (#not-any-of? @reference
   "def" "defp" "defmacro" "defmacrop" "defguard" "defguardp" "defdelegate" "defmodule"
   "defprotocol" "defimpl" "defstruct" "defexception" "defoverridable" "if" "unless" "case"
   "cond" "with" "for" "receive" "try" "quote" "unquote" "unquote_splicing" "import" "alias"
   "require" "use")
 (#not-ancestor-match? @reference "unary_operator" "^@"))
((dot left: (identifier) @reference)
 (#not-ancestor-match? @reference "unary_operator" "^@"))
((dot right: (identifier) @reference.member)
 (#not-ancestor-match? @reference.member "unary_operator" "^@"))
