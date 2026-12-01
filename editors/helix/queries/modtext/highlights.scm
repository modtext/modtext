; Highlighting for %Text (ModText), with the scope names Helix's themes use.

(heading) @markup.heading
(heading_marker) @markup.heading.marker

(comment) @comment.line
(comment_block) @comment.block
(comment_block (processor) @comment.block)

(list_marker) @markup.list

(bold) @markup.bold
(italic) @markup.italic
(underline) @markup.underline
(strike) @markup.strikethrough
(style_delimiter) @punctuation.delimiter

(escape) @constant.character.escape

(literal) @markup.raw.inline
(literal_name) @label
(literal_block) @markup.raw.block
(fence_open) @punctuation.delimiter
(fence_close) @punctuation.delimiter
(info) @label

(processor) @function
(params ["[" "]" ","] @punctuation.bracket)
(named "=" @operator)
(param_name) @variable.other.member
(string) @string
(number) @constant.numeric
(symbol) @constant
(body ["{" "}"] @punctuation.bracket)
(raw_block ["{" "}"] @punctuation.bracket)
(raw_text) @markup.raw.inline

; A style written out in full, as %Style[bold]{...}.
((block (processor) @_processor (params (symbol) @_kind) (body) @markup.bold)
 (#eq? @_processor "%Style") (#eq? @_kind "bold"))
((block (processor) @_processor (params (symbol) @_kind) (body) @markup.italic)
 (#eq? @_processor "%Style") (#eq? @_kind "italic"))
((block (processor) @_processor (params (symbol) @_kind) (body) @markup.underline)
 (#eq? @_processor "%Style") (#eq? @_kind "underline"))
((block (processor) @_processor (params (symbol) @_kind) (body) @markup.strikethrough)
 (#eq? @_processor "%Style") (#eq? @_kind "strikethrough"))
