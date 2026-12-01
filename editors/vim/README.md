# %Text for Vim and Neovim

Syntax highlighting, filetype detection and editing settings for %Text (`.mt`) documents.

- `syntax/modtext.vim` highlights headings, comments, list markers, styles, literals and
  literal blocks, and blocks written `%Name[parameters]{body}`, following the syntax reference
  in the project's README.
- `ftdetect/modtext.vim` gives `*.mt` files the `modtext` filetype.
- `ftplugin/modtext.vim` sets the comment string, list formatting and indentation.

## Installing

With a plugin manager, point it at this directory of the repository. With
[vim-plug](https://github.com/junegunn/vim-plug):

```vim
Plug 'modtext/modtext', { 'rtp': 'editors/vim' }
```

With [lazy.nvim](https://github.com/folke/lazy.nvim):

```lua
{
  "modtext/modtext",
  config = function(plugin)
    vim.opt.rtp:append(plugin.dir .. "/editors/vim")
  end,
}
```

Or, from a checkout, add the directory to your runtime path:

```vim
set runtimepath+=/path/to/modtext/editors/vim
```

Or copy the three files into the matching directories under `~/.vim` (Vim) or
`~/.config/nvim` (Neovim).

## Highlighting code in literal blocks

A literal block which names a language can be highlighted as that language. List the languages
you want before a document is opened:

```vim
let g:modtext_fenced_languages = ['rust', 'sh', 'viml=vim']
```

The form `name=filetype` is for a name which is not the filetype's own.
