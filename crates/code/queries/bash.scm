; After the grammar's own query, so what is said here counts.
; The names are those of the scopes in code-colors.json.

(command argument: [(word) (concatenation (word))] @string)
(command argument: (number) @constant.numeric)
((command argument: (word) @constant)
 (#match? @constant "^-"))
((command argument: (concatenation (word) @constant))
 (#match? @constant "^-"))
(file_redirect destination: (word) @string)
(file_redirect destination: (number) @constant.numeric)
(expansion (word) @string)
(variable_assignment value: [(word) (number) (concatenation (word))] @string)
(array (word) @string)
(for_statement (word) @string)
(regex) @string.regexp
(test_operator) @keyword.operator
(case_item value: (word) @string)

((command_name (word) @keyword)
 (#match? @keyword "^(break|continue|exec|exit|return|shift|trap)$"))
["declare" "typeset" "readonly" "local" "unsetenv"] @keyword
[(special_variable_name) (variable_name)] @variable

["||" "&&" "=" "+=" "==" "=~" "!=" "|" "|&" "&" ">&" "&>" "&>>" "<<<" "<<" "<<-"] @keyword.operator
["(" ")" "((" "))" "[" "]" "[[" "]]" "{" "}" ";" ";;" "$" "${" "$(" "<(" ">(" "`"] @punctuation
(expansion ":" @punctuation)
