; A handler that calls nothing has dropped the error it caught.
([(rescue_block (stab_clause) @swallowed_handler)
  (catch_block (stab_clause) @swallowed_handler)]
 (#not-has-descendant? @swallowed_handler "call"))
