; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

(package_identifier) @variable
(package_clause (package_identifier) @entity.name.package.go)
(field_identifier) @variable
(parameter_declaration name: (identifier) @variable.parameter)
(variadic_parameter_declaration name: (identifier) @variable.parameter)
(const_spec name: (identifier) @variable.other.constant)

(function_declaration name: (identifier) @entity.name.function)
(method_declaration name: (field_identifier) @entity.name.function)
(method_elem name: (field_identifier) @entity.name.function)
(call_expression function: (identifier) @support.function)
(call_expression
  function: (selector_expression
    field: (field_identifier) @entity.name.function))

((call_expression function: (identifier) @support.type)
 (#match? @support.type "^(bool|byte|complex64|complex128|float32|float64|int|int8|int16|int32|int64|rune|string|uint|uint8|uint16|uint32|uint64|uintptr)$"))

[(true) (false) (nil) (iota)] @constant.language
(escape_sequence) @constant.character.escape
[":=" "="] @keyword.operator.assignment.go
["(" ")" "[" "]" "{" "}" "," "." ":" ";"] @punctuation
