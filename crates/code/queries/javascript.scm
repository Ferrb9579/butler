; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

; TypeScript's grammar calls this a type, which its own query colors.
(class_declaration name: (identifier) @entity.name.type)
(class name: (identifier) @entity.name.type)
(class_heritage (identifier) @entity.other.inherited-class)
