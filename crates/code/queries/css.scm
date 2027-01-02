; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

(class_name) @entity.other.attribute-name.class.css
(id_name) @entity.other.attribute-name.id
[(property_name) (feature_name)] @support.type.property-name.css
((property_name) @variable
 (#match? @variable "^--"))
(plain_value) @support.constant.property-value.css
((plain_value) @variable
 (#match? @variable "^--"))
(color_value) @constant
(unit) @keyword.other.unit
(pseudo_class_selector (class_name) @entity.other.attribute-name.pseudo-class)
(pseudo_element_selector
  "::" (tag_name) @entity.other.attribute-name.pseudo-element)
"#" @punctuation
(color_value "#" @constant)
