; A handler that calls nothing has dropped the exception it caught.
((catch_clause) @swallowed_handler (#not-has-descendant? @swallowed_handler "invocation_expression" "object_creation_expression"))
