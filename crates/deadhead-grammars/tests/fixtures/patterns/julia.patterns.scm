; A handler that calls nothing has dropped the error it caught.
((catch_clause) @swallowed_handler (#not-has-descendant? @swallowed_handler "call_expression"))
