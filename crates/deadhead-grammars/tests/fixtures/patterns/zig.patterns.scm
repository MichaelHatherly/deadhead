; A handler that calls nothing has dropped the error it caught. The guarded call sits
; before `catch`, so only the handler's block is read.
((catch_expression (block) @swallowed_handler) (#not-has-descendant? @swallowed_handler "call_expression"))
