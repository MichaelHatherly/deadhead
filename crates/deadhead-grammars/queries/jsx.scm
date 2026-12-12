; JSX markup, shared by the grammars that parse it: JavaScript (`.jsx`, and any `.js` file
; holding markup) and TypeScript's TSX variant. Appended to each one's concept query. An
; element name is an `identifier` in both, so the scopes queries already read
; `<Panel />` as a reference to `Panel`.

; Rendering a JSX component calls it. A capitalised element name is a component; a
; lowercase one is an intrinsic host tag no corpus defines.
([(jsx_opening_element name: (identifier) @callee)
  (jsx_self_closing_element name: (identifier) @callee)
  (jsx_opening_element name: (member_expression property: (property_identifier) @callee))
  (jsx_self_closing_element name: (member_expression property: (property_identifier) @callee))]
 (#match? @callee "^[A-Z]"))

; A string's literal text, which a clone reads as part of the one literal node.
(html_character_reference) @literal_text
