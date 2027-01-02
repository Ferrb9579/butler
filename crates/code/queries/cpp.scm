; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

(call_expression
  function: (qualified_identifier name: (identifier) @entity.name.function))
(call_expression
  function: (qualified_identifier
    name: (qualified_identifier name: (identifier) @entity.name.function)))
(template_function name: (identifier) @entity.name.function)
((template_function name: (identifier) @keyword.operator)
 (#match? @keyword.operator "^(const|dynamic|reinterpret|static)_cast$"))
(function_declarator
  declarator: (qualified_identifier name: (identifier) @entity.name.function))
(function_declarator
  declarator: (qualified_identifier
    name: (qualified_identifier name: (identifier) @entity.name.function)))
(function_declarator declarator: (field_identifier) @entity.name.function)
(parameter_declaration
  declarator: (reference_declarator (identifier) @variable.parameter))
(optional_parameter_declaration
  declarator: (identifier) @variable.parameter)
(auto) @storage.type
(this) @variable.language
"::" @punctuation
(namespace_definition name: (namespace_identifier) @entity.name.namespace)
(template_argument_list ["<" ">"] @punctuation)
(template_parameter_list ["<" ">"] @punctuation)
