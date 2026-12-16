; A handler that calls nothing has dropped the error it caught.
((catch_block) @swallowed_handler (#not-has-descendant? @swallowed_handler "call_expression"))
