; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

(pair) @source
(pair [(bare_key) (quoted_key)] @entity.name.tag)
(pair (dotted_key [(bare_key) (quoted_key)] @entity.name.tag))
(table [(bare_key) (quoted_key)] @entity.name.type)
(table (dotted_key [(bare_key) (quoted_key)] @entity.name.type))
(table_array_element [(bare_key) (quoted_key)] @entity.name.type)
(table_array_element (dotted_key [(bare_key) (quoted_key)] @entity.name.type))
(escape_sequence) @constant.character.escape
"=" @punctuation
