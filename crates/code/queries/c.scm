; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

; Names of variables keep the color of the text around them.
(identifier) @source
((identifier) @constant
 (#match? @constant "^[A-Z][A-Z0-9_]+$"))
(preproc_def name: (identifier) @entity.name.function)
(preproc_function_def name: (identifier) @entity.name.function)
(preproc_params (identifier) @variable.parameter)
(call_expression function: (identifier) @entity.name.function)
(function_declarator declarator: (identifier) @entity.name.function)
(call_expression
  function: (field_expression
    field: (field_identifier) @entity.name.function))

(parameter_declaration declarator: (identifier) @variable.parameter)
(parameter_declaration
  declarator: (pointer_declarator
    declarator: (identifier) @variable.parameter))
(parameter_declaration
  declarator: (pointer_declarator
    declarator: (pointer_declarator
      declarator: (identifier) @variable.parameter)))
(parameter_declaration
  declarator: (array_declarator
    declarator: (identifier) @variable.parameter))

[(primitive_type) (sized_type_specifier)] @storage.type
[(null) (true) (false)] @constant.language
(char_literal) @string
(escape_sequence) @constant.character.escape
["(" ")" "[" "]" "{" "}" "," "." ":" ";" "->"] @punctuation
[
  "/" "%" "^" "|" "!" "~" "<<" ">>" "<=" ">=" "?"
  "*=" "/=" "%=" "&=" "|=" "^=" "<<=" ">>="
] @keyword.operator
