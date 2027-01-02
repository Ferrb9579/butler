; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

; Names of variables and attributes keep the color of the text around them.
(identifier) @source
((identifier) @entity.name.type
 (#match? @entity.name.type "^[A-Z]"))
((identifier) @constant
 (#match? @constant "^[A-Z][A-Z0-9_]+$"))
((identifier) @variable.language
 (#match? @variable.language "^(self|cls)$"))

(parameters (identifier) @variable.parameter)
(lambda_parameters (identifier) @variable.parameter)
(default_parameter name: (identifier) @variable.parameter)
(typed_parameter . (identifier) @variable.parameter)
(typed_default_parameter name: (identifier) @variable.parameter)
(list_splat_pattern (identifier) @variable.parameter)
(dictionary_splat_pattern (identifier) @variable.parameter)
(keyword_argument name: (identifier) @variable.parameter)

(type (identifier) @entity.name.type)
((identifier) @support.type.python
 (#match? @support.type.python "^(bool|bytearray|bytes|complex|dict|float|frozenset|int|list|object|set|str|tuple|type)$"))

(function_definition name: (identifier) @entity.name.function)
(call function: (identifier) @entity.name.function)
(call function: (attribute attribute: (identifier) @entity.name.function))
((identifier) @entity.name.type
 (#match? @entity.name.type "^[A-Z][A-Za-z]*(Error|Exception|Warning)$"))
(class_definition name: (identifier) @entity.name.type)

(decorator) @source
(decorator "@" @punctuation.definition.decorator)
(decorator (identifier) @entity.name.function.decorator)
(decorator (attribute) @entity.name.function.decorator)
(decorator (attribute attribute: (identifier) @entity.name.function.decorator))
(decorator (call function: (identifier) @entity.name.function.decorator))
(decorator
  (call
    function: (attribute
      attribute: (identifier) @entity.name.function.decorator)))

; What a module, a class or a function says of itself.
(expression_statement (string) @comment)
(escape_sequence) @constant.character.escape
(format_specifier) @constant.character.format.placeholder.other.python

["(" ")" "[" "]" "{" "}" "," "." ":" ";"] @punctuation
(interpolation ["{" "}"] @constant.character.format.placeholder.other.python)
"->" @punctuation
["and" "in" "is" "not" "or" "is not" "not in"] @keyword.operator.logical.python
