; Highlighting for %Text (ModText), with the capture names tree-sitter's own tools and Neovim use.

(heading) @markup.heading
(heading_marker) @punctuation.special

(comment) @comment @spell
(comment_block) @comment
(comment_block (processor) @comment)

(list_marker) @markup.list

(bold) @markup.strong
(italic) @markup.italic
(underline) @markup.underline
(strike) @markup.strikethrough
(style_delimiter) @punctuation.delimiter

(escape) @string.escape

(literal) @markup.raw
(literal_name) @label
(literal_block) @markup.raw.block
(fence_open) @punctuation.delimiter
(fence_close) @punctuation.delimiter
(info) @label

(processor) @function
(params ["[" "]" ","] @punctuation.bracket)
(named "=" @operator)
(param_name) @property
(string) @string
(number) @number
(symbol) @constant
(body ["{" "}"] @punctuation.bracket)
(raw_block ["{" "}"] @punctuation.bracket)
(raw_text) @markup.raw

; A style written out in full, as %Style[bold]{...}.
((block (processor) @_processor (params (symbol) @_kind) (body) @markup.strong)
 (#eq? @_processor "%Style") (#eq? @_kind "bold"))
((block (processor) @_processor (params (symbol) @_kind) (body) @markup.italic)
 (#eq? @_processor "%Style") (#eq? @_kind "italic"))
((block (processor) @_processor (params (symbol) @_kind) (body) @markup.underline)
 (#eq? @_processor "%Style") (#eq? @_kind "underline"))
((block (processor) @_processor (params (symbol) @_kind) (body) @markup.strikethrough)
 (#eq? @_processor "%Style") (#eq? @_kind "strikethrough"))
