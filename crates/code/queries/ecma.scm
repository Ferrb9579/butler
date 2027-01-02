; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

; A name that begins with a capital letter can be anything.
((identifier) @variable
 (#match? @variable "^[A-Z]"))
[
  (private_property_identifier)
  (shorthand_property_identifier)
  (shorthand_property_identifier_pattern)
] @variable
((identifier) @variable.language
 (#match? @variable.language "^(arguments|exports|module|self)$"))
((identifier) @support.type.object.console
 (#eq? @support.type.object.console "console"))

(lexical_declaration
  kind: "const"
  (variable_declarator name: (identifier) @variable.other.constant))
([
  (identifier)
  (shorthand_property_identifier)
  (shorthand_property_identifier_pattern)
 ] @variable.other.constant
 (#match? @variable.other.constant "^[A-Z_][A-Z0-9_]+$"))

(function_expression name: (identifier) @entity.name.function)
(function_declaration name: (identifier) @entity.name.function)
(generator_function_declaration name: (identifier) @entity.name.function)
(variable_declarator
  name: (identifier) @entity.name.function
  value: [(function_expression) (arrow_function)])
(method_definition name: (private_property_identifier) @entity.name.function)
(call_expression function: (identifier) @entity.name.function)
(call_expression
  function: (member_expression
    property: (private_property_identifier) @entity.name.function))
(new_expression constructor: (identifier) @entity.name.function)
(new_expression
  constructor: (member_expression
    property: (property_identifier) @entity.name.function))

(escape_sequence) @constant.character.escape
(regex "/" @string.regexp)
(regex) @string.regexp
(template_substitution ["${" "}"] @punctuation.definition.template-expression.begin)

["," ";" "."] @punctuation
(pair ":" @punctuation)
(pair_pattern ":" @punctuation)
(switch_case ":" @punctuation)
(switch_default ":" @punctuation)
(ternary_expression ["?" ":"] @keyword.operator.ternary)
"=>" @storage.type
"..." @keyword.operator
