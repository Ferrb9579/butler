; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

; Names of variables and fields keep the color of the text around them.
(field_identifier) @source
(call_expression
  function: (field_expression
    field: (field_identifier) @entity.name.function))
(generic_function
  function: (field_expression
    field: (field_identifier) @entity.name.function))

((identifier) @constant
 (#match? @constant "^[A-Z][A-Z0-9_]+$"))

((type_identifier) @storage.type
 (#eq? @storage.type "Self"))
((identifier) @storage.type
 (#eq? @storage.type "Self"))
(primitive_type) @storage.type
(self) @variable.language.rust
(self_parameter (self) @variable.language.rust)
(lifetime) @storage.modifier.lifetime.rust
(lifetime (identifier) @storage.modifier.lifetime.rust)
(enum_variant name: (identifier) @entity.name.type)
(char_literal) @string

; The code in a macro's brackets is only words and brackets to the grammar.
((token_tree (identifier) @entity.name.function . (token_tree "("))
 (#match? @entity.name.function "^[a-z_]"))

(attribute_item) @punctuation
(inner_attribute_item) @punctuation
(attribute) @source
(attribute . (identifier) @variable.annotation)
(attribute . (scoped_identifier name: (identifier) @variable.annotation))

["=>" "->"] @punctuation
[
  "=" "==" "!=" "<=" ">=" "&&" "||" "!" "+" "-" "/" "%" "^" "|" "<<" ">>"
  "+=" "-=" "*=" "/=" "%=" "^=" "&=" "|=" "<<=" ">>=" ".." "..=" "..." "?" "@"
] @keyword.operator
(binary_expression ["<" ">"] @keyword.operator)

(field_declaration name: (field_identifier) @variable)
(outer_doc_comment_marker "/" @comment)
(inner_doc_comment_marker "!" @comment)
(macro_invocation "!" @support.function)
(lifetime "'" @storage.modifier.lifetime.rust)
