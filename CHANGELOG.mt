# Changelog

## 0.1.0

Not yet published.  The first version.

-) The %Text language: styles, headings, lists, comments, literals, blocks with
parameters given in order or by name, and blocks which hold blocks.
-) Modules: a processor declares its shorthand, how its body is read, the
parameters it takes, how it is rewritten, and how it is written as HTML and as
MarkDown.  The standard modules are built from the same parts a module of your
own would be.
-) A parser which never fails: problems are reported with their line and
column, and the document is read to its end regardless.
-) Output as HTML, as %Text in shorthand and in long form, and as MarkDown.
-) A stored form, versioned `MTX1`, which is read as readily as source.
-) MarkDown is read into the same blocks as %Text, and is held to another
reader's account of each file.
-) The `modtext` command: `render`, `format`, `expand`, `markdown`, `compile`,
`events` and `check`.
-) Syntax highlighting for Vim and Neovim, Helix and Visual Studio Code, and a
tree-sitter grammar.
