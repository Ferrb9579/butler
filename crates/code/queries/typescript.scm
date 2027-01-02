; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

(type_identifier) @entity.name.type
(class_declaration name: (type_identifier) @entity.name.type)
(class_heritage
  (extends_clause value: (identifier) @entity.other.inherited-class))
(enum_declaration name: (identifier) @entity.name.type)
(internal_module name: (identifier) @entity.name.type)
(nested_type_identifier
  module: (identifier) @entity.name.type.module)
(required_parameter pattern: (identifier) @variable.parameter)
(optional_parameter pattern: (identifier) @variable.parameter)

(function_signature name: (identifier) @entity.name.function)
(method_signature name: (property_identifier) @entity.name.function)
(abstract_method_signature name: (property_identifier) @entity.name.function)

(literal_type [(null) (undefined)] @support.type)
(type_annotation ":" @keyword.operator)
(type_parameters ["<" ">"] @punctuation)
(type_arguments ["<" ">"] @punctuation)
(optional_parameter "?" @keyword.operator.optional)
(property_signature "?" @keyword.operator.optional)
(public_field_definition "?" @keyword.operator.optional)
(union_type "|" @keyword.operator)
(intersection_type "&" @keyword.operator)
[(accessibility_modifier) (override_modifier)] @storage.modifier
"is" @keyword
