; A handler that calls nothing has dropped the error it caught.
((catch_clause) @swallowed_handler (#not-has-descendant? @swallowed_handler "function_call_expression" "member_call_expression" "scoped_call_expression"))
