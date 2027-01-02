; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

(jsx_opening_element name: (identifier) @support.class
 (#match? @support.class "^[A-Z]"))
(jsx_closing_element name: (identifier) @support.class
 (#match? @support.class "^[A-Z]"))
(jsx_self_closing_element name: (identifier) @support.class
 (#match? @support.class "^[A-Z]"))
(jsx_opening_element
  name: (member_expression (property_identifier) @support.class))
(jsx_closing_element
  name: (member_expression (property_identifier) @support.class))
(jsx_self_closing_element
  name: (member_expression (property_identifier) @support.class))
(jsx_attribute "=" @keyword.operator)
(jsx_expression ["{" "}"] @punctuation)
