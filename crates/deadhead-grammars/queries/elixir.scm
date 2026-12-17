; Elixir node identification. Elixir writes every construct as a call: `def`, `if` and `case`
; are calls whose target names the construct, so each pattern below tests that name. A call
; to one of these names is syntax, never a call the program makes. Elixir has no `return`, no
; loop statement besides the `for` comprehension, and no ternary.

; --- Callables ---
; Each clause of a named function is a unit: `def f(0)` and `def f(n)` are two. A head with
; no body, a protocol's `def f(x)` or a default-argument header, declares and runs nothing.
; A function whose body is a `do:` keyword, `def f(x), do: x`, holds it as an argument: the
; keyword list is its body.
((call
   target: (identifier) @_def
   (arguments
     .
     [(call target: (identifier) @def_name)
      (identifier) @def_name
      (binary_operator
        left: [(call target: (identifier) @def_name) (identifier) @def_name]
        operator: "when")])) @function
 (#any-of? @_def "def" "defp" "defmacro" "defmacrop" "defguard" "defguardp"))

((call
   target: (identifier) @_def
   (arguments (keywords . (pair key: (keyword) @_do)) @body)) @short_function
 (#any-of? @_def "def" "defp" "defmacro" "defmacrop" "defguard" "defguardp")
 (#match? @_do "^do:"))

; A function's parameters are its head call's arguments, before any `when` guard.
((call
   target: (identifier) @_def
   (arguments
     .
     [(call (arguments) @parameter)
      (binary_operator left: (call (arguments) @parameter) operator: "when")]))
 (#any-of? @_def "def" "defp" "defmacro" "defmacrop" "defguard" "defguardp"))

; A parameter's name: a bare one, one with a default, `opts \\ []`, or the name a pattern
; binds whole, `%{} = map`. The names inside a destructuring pattern are not its own.
((call
   target: (identifier) @_def
   (arguments
     .
     [(call
        (arguments
          [(identifier) @parameter_name
           (binary_operator left: (identifier) @parameter_name operator: "\\\\")
           (binary_operator operator: "=" right: (identifier) @parameter_name)
           (binary_operator left: (identifier) @parameter_name operator: "=")]))
      (binary_operator
        left: (call
          (arguments
            [(identifier) @parameter_name
             (binary_operator left: (identifier) @parameter_name operator: "\\\\")
             (binary_operator operator: "=" right: (identifier) @parameter_name)
             (binary_operator left: (identifier) @parameter_name operator: "=")]))
        operator: "when")]))
 (#any-of? @_def "def" "defp" "defmacro" "defmacrop" "defguard" "defguardp"))

; --- Bodies ---
; A `do ... end` block is a body, except a `case`, `cond` or `receive` block, which holds
; only its arms: each arm's body is the body there. A branch's `do:` and `else:` keywords
; hold their bodies as values. An `if`'s `else` sits inside its `do` block, so no node holds
; the `do` branch alone.
((call target: (identifier) @_k (do_block) @body)
 (#not-any-of? @_k "case" "cond" "receive"))
[(else_block) (after_block)] @body
[(do_block (stab_clause right: (body) @body))
 (else_block (stab_clause right: (body) @body))
 (after_block (stab_clause right: (body) @body))
 (rescue_block (stab_clause right: (body) @body))
 (catch_block (stab_clause right: (body) @body))]
((call
   target: (identifier) @_k
   (arguments (keywords (pair key: (keyword) @_branch value: (_) @body))))
 (#any-of? @_k "if" "unless" "for" "with")
 (#match? @_branch "^(do|else):"))

; An anonymous function's clauses run in order, but a `fn` is part of the function holding
; it, and no branch of it: its bodies are compared with no branch.
(anonymous_function (stab_clause right: (body) @statements))

; Control lands on an `else`, `rescue`, `catch` or `after` clause after a jump in the `do`
; block before it.
[(else_block) (rescue_block) (catch_block) (after_block)] @jump_target

(comment) @comment

; --- Branching ---
((call target: (identifier) @_k) @decision @nesting @conditional
 (#any-of? @_k "if" "unless"))
((call target: (identifier) @_k) @decision @nesting
 (#eq? @_k "with"))
((call target: (identifier) @_k) @decision @nesting @loop
 (#eq? @_k "for"))

; `case`, `cond` and `receive` choose among arms. Every arm is a path; an arm matching
; anything, `_ ->` or a bare variable in a `case`, or a truthy literal such as `true ->` or
; `:else ->` in a `cond`, is the default and no decision, as a `switch`'s `default` is none.
; A `case` arm on the literal `true`, `false` or `nil` reads like a variable but matches one
; value, and a `cond` arm on `:false` or `:nil` never runs.
; A pattern step holds at most three captures, so a `case` takes its fourth from a second.
((call target: (identifier) @_k) @multiway @switch @nesting
 (#any-of? @_k "case" "cond" "receive"))
; A `receive` takes the message its arm matches out of the mailbox, so identical arms still
; decide which message goes: `duplicate_branches` never compares one.
((call target: (identifier) @_k) @conditional
 (#any-of? @_k "case" "cond"))
((call target: (identifier) @_k (do_block (stab_clause) @arm @case))
 (#any-of? @_k "case" "cond" "receive"))
((call target: (identifier) @_k (do_block (stab_clause) @decision))
 (#any-of? @_k "case" "receive")
 (#not-match? @decision "^[_a-z][A-Za-z0-9_]*\\s*->"))
((call target: (identifier) @_k (do_block (stab_clause) @decision))
 (#any-of? @_k "case" "receive")
 (#match? @decision "^(true|false|nil)\\s*->"))
((call target: (identifier) @_k (do_block (stab_clause) @decision))
 (#eq? @_k "cond")
 (#not-match? @decision "^(true|:[A-Za-z_][A-Za-z0-9_]*[?!]?|-?[0-9][0-9_.]*|\"[^\"]*\")\\s*->"))
((call target: (identifier) @_k (do_block (stab_clause) @decision))
 (#eq? @_k "cond")
 (#match? @decision "^:(false|nil)\\s*->"))
((call target: (identifier) @_k (do_block (stab_clause) @default_arm))
 (#eq? @_k "case")
 (#match? @default_arm "^[_a-z][A-Za-z0-9_]*\\s*->")
 (#not-match? @default_arm "^(true|false|nil)\\s*->"))
((call target: (identifier) @_k (do_block (stab_clause) @default_arm))
 (#eq? @_k "cond")
 (#match? @default_arm "^(true|:[A-Za-z_][A-Za-z0-9_]*[?!]?|-?[0-9][0-9_.]*|\"[^\"]*\")\\s*->")
 (#not-match? @default_arm "^:(false|nil)\\s*->"))
; A `receive` timeout is one more path.
((call target: (identifier) @_k (do_block (after_block (stab_clause) @decision)))
 (#eq? @_k "receive"))

["and" "or" "&&" "||"] @short_circuit

; --- Errors ---
; Each `rescue` or `catch` clause is a handler, and nests its body.
[(rescue_block (stab_clause) @catch @decision @nesting)
 (catch_block (stab_clause) @catch @decision @nesting)]
((call target: (identifier) @_k) @try (#eq? @_k "try"))
((call target: (identifier) @_k (do_block (after_block) @finally)) (#eq? @_k "try"))

; The variable a `rescue` binds the exception to, `e ->` or `e in Error ->`.
(rescue_block
  (stab_clause
    left: (arguments
      .
      [(identifier) @catch_name
       (binary_operator left: (identifier) @catch_name operator: "in")]
      .)))

; A handler whose only expression is `nil` returns what an empty one does.
[(rescue_block (stab_clause right: (body . (nil) @trivial_body .)))
 (catch_block (stab_clause right: (body . (nil) @trivial_body .)))]

; `catch kind, value` catches exits when its kind is a variable, which takes every kind, or
; `:exit`. A bare `rescue` catches exceptions only, and `catch value` only throws.
[(catch_block (stab_clause left: (arguments . (identifier) . (_) .)) @broad_catch)
 ((catch_block (stab_clause left: (arguments . (atom) @_kind . (_) .)) @broad_catch)
  (#eq? @_kind ":exit"))]

; A statement raising, throwing or exiting never returns. A program can rebind none of these
; names short of shadowing a `Kernel` import, which it rarely does.
([(do_block (call target: (identifier) @_t) @terminal)
  (else_block (call target: (identifier) @_t) @terminal)
  (after_block (call target: (identifier) @_t) @terminal)
  (body (call target: (identifier) @_t) @terminal)]
 (#any-of? @_t "raise" "reraise" "throw" "exit"))

; --- Names and calls ---
; A module attribute, `@doc "..."` or `@spec f(t) :: t`, parses as a call under `@`. It sits
; in a module body, outside every unit, so no unit reads it as a call.
((identifier) @name
 (#not-any-of? @name
   "def" "defp" "defmacro" "defmacrop" "defguard" "defguardp" "defdelegate" "defmodule"
   "defprotocol" "defimpl" "defstruct" "defexception" "defoverridable" "if" "unless" "case"
   "cond" "with" "for" "receive" "try" "quote" "unquote" "unquote_splicing" "import" "alias"
   "require" "use"))

((call target: (identifier) @_t) @call
 (#not-any-of? @_t
   "def" "defp" "defmacro" "defmacrop" "defguard" "defguardp" "defdelegate" "defmodule"
   "defprotocol" "defimpl" "defstruct" "defexception" "defoverridable" "if" "unless" "case"
   "cond" "with" "for" "receive" "try" "quote" "unquote" "unquote_splicing" "import" "alias"
   "require" "use")
)
(call target: [(dot) (call)]) @call

; A call's target name: a local call's name, or a remote call's name after the module or
; value, `Mod.f()`. An anonymous function's call, `f.()`, names none.
((call target: (identifier) @callee)
 (#not-any-of? @callee
   "def" "defp" "defmacro" "defmacrop" "defguard" "defguardp" "defdelegate" "defmodule"
   "defprotocol" "defimpl" "defstruct" "defexception" "defoverridable" "if" "unless" "case"
   "cond" "with" "for" "receive" "try" "quote" "unquote" "unquote_splicing" "import" "alias"
   "require" "use"))
(call target: (dot right: (identifier) @callee))

; An operator comparing or combining two values. A match `=`, a pipe `|>`, a guard `when`,
; a typespec `::`, a default `\\`, a generator `<-`, a cons `|` and a capture's `/` each
; build syntax.
(binary_operator
  operator: ["==" "!=" "===" "!==" "<" ">" "<=" ">=" "and" "or" "&&" "||" "+" "-" "*" "/"
             "<>" "++" "--" "in" "not in" "=~"]) @binary_expr

; A string's literal text, which a clone reads as part of the one literal node.
[(quoted_content) (escape_sequence)] @literal_text
