; Syntax categories for the Darcula palette. Method calls use the method
; color; ordinary function calls keep the text color. PHPDoc and variables are
; distinguished without requiring a language server.
[(php_tag) (php_end_tag)] @preproc

[
  "and" "as" "break" "case" "catch" "class" "clone" "const" "continue"
  "declare" "default" "do" "echo" "else" "elseif" "enddeclare" "endfor"
  "endforeach" "endif" "endswitch" "endwhile" "enum" "exit" "extends"
  "finally" "fn" "for" "foreach" "function" "global" "goto" "if"
  "implements" "include" "include_once" "instanceof" "insteadof" "interface"
  "match" "namespace" "new" "or" "print" "require" "require_once" "return"
  "switch" "throw" "trait" "try" "use" "while" "xor" "yield" "yield from"
  (abstract_modifier) (final_modifier) (readonly_modifier) (static_modifier)
  (visibility_modifier) (primitive_type) (cast_type) (relative_scope)
  (boolean) (null)
] @keyword
(function_static_declaration "static" @keyword)

; Capture the whole variable, including its dollar sign.
(variable_name) @variable

(class_declaration name: (name) @type)
(interface_declaration name: (name) @type)
(trait_declaration name: (name) @type)
(enum_declaration name: (name) @type)
(named_type) @type
(object_creation_expression [(name) (qualified_name) (relative_name)] @type)

(function_definition name: (name) @function)
(method_declaration name: (name) @function)
(function_call_expression function: [(name) (qualified_name) (relative_name)] @primary)
(member_call_expression name: (name) @function.method)
(nullsafe_member_call_expression name: (name) @function.method)
(scoped_call_expression name: (name) @function.method)

(property_element (variable_name) @property)
(member_access_expression name: (name) @property)
(nullsafe_member_access_expression name: (name) @property)
(const_element (name) @constant)
(class_constant_access_expression (name) @constant .)
((name) @constant (#match? @constant "^__[A-Z][A-Z_]+__$"))
(attribute [(name) (qualified_name)] @attribute)

[(integer) (float)] @number
[(string) (encapsed_string) (heredoc) (nowdoc)] @string
(escape_sequence) @string.escape

((comment) @comment.doc (#match? @comment.doc "^/\\*\\*"))
((comment) @comment (#not-match? @comment "^/\\*\\*"))

[";" ","] @punctuation.delimiter
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
