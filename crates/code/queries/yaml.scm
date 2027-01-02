; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

(block_mapping_pair
  key: (flow_node (plain_scalar (_) @entity.name.tag)))
(block_mapping_pair
  key: (flow_node
    [(double_quote_scalar) (single_quote_scalar)] @entity.name.tag))
(flow_mapping
  (flow_pair key: (flow_node (plain_scalar (_) @entity.name.tag))))
(escape_sequence) @constant.character.escape
[(anchor_name) (alias_name)] @variable
["*" "&"] @punctuation
(tag) @storage.type
