; README.md is this file written as MarkDown: modtext markdown README.mt -o README.md

# %Text for Vim and Neovim

Syntax highlighting, filetype detection and editing settings for %Text (`.mt`)
documents.

-) `syntax/modtext.vim` highlights headings, comments, list markers, styles,
literals and literal blocks, and blocks written `%Name[parameters]{body}`,
following the syntax reference in the project's `REFERENCE.mt`.
-) `ftdetect/modtext.vim` gives `*.mt` files the `modtext` filetype.
-) `ftplugin/modtext.vim` sets the comment string, list formatting and
indentation.
-) `queries/modtext` holds the tree-sitter queries, for Neovim's tree-sitter
highlighting.

## Installing

The repository is itself a plugin: `plugin/modtext.vim` at its root puts this
directory on the runtime path and recognizes `*.mt` files.  So a plugin manager
needs only the repository's name.

With %Link["https://github.com/folke/lazy.nvim"]{lazy.nvim}:

```lua
{ "modtext/modtext", lazy = false }
```

It has to load at startup, which is what `lazy = false` says, or a `.mt` file
opened first would not be recognized.  There is very little to load.

With %Link["https://github.com/junegunn/vim-plug"]{vim-plug}:

```vim
Plug 'modtext/modtext'
```

As a package, with no plugin manager, for Vim and then for Neovim:

```sh
git clone https://github.com/modtext/modtext ~/.vim/pack/modtext/start/modtext
git clone https://github.com/modtext/modtext ~/.local/share/nvim/site/pack/modtext/start/modtext
```

From a checkout you are working in, add either the repository or this directory
to the runtime path:

```vim
set runtimepath+=/path/to/modtext
```

## Highlighting code in literal blocks

A literal block which names a language can be highlighted as that language.
List the languages you want before a document is opened:

```vim
let g:modtext_fenced_languages = ['rust', 'sh', 'viml=vim']
```

The form `name=filetype` is for a name which is not the filetype's own.

## Highlighting with tree-sitter in Neovim

Neovim can highlight with the tree-sitter grammar in
`editors/tree-sitter-modtext` in place of the syntax file.  Build the parser
where Neovim looks for parsers, from a checkout of the repository:

```sh
tree-sitter build -o ~/.local/share/nvim/site/parser/modtext.so editors/tree-sitter-modtext
```

Then start it for %Text documents:

```lua
vim.api.nvim_create_autocmd("FileType", {
  pattern = "modtext",
  callback = function() vim.treesitter.start() end,
})
```

The queries it needs come with this plugin.
