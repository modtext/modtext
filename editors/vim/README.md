# %Text for Vim and Neovim

Syntax highlighting, filetype detection and editing settings for %Text (`.mt`) documents.

- `syntax/modtext.vim` highlights headings, comments, list markers, styles, literals and
  literal blocks, and blocks written `%Name[parameters]{body}`, following the syntax reference
  in the project's README.
- `ftdetect/modtext.vim` gives `*.mt` files the `modtext` filetype.
- `ftplugin/modtext.vim` sets the comment string, list formatting and indentation.

## Installing

The repository is itself a plugin: `plugin/modtext.vim` at its root puts this directory on the
runtime path and recognises `*.mt` files. So a plugin manager needs only the repository's name.

With [lazy.nvim](https://github.com/folke/lazy.nvim):

```lua
{ "modtext/modtext", lazy = false }
```

It has to load at startup, which is what `lazy = false` says, or a `.mt` file opened first
would not be recognised. There is very little to load.

With [vim-plug](https://github.com/junegunn/vim-plug):

```vim
Plug 'modtext/modtext'
```

As a package, with no plugin manager:

```sh
git clone https://github.com/modtext/modtext ~/.vim/pack/modtext/start/modtext                      # Vim
git clone https://github.com/modtext/modtext ~/.local/share/nvim/site/pack/modtext/start/modtext    # Neovim
```

From a checkout you are working in, add either the repository or this directory to the runtime
path:

```vim
set runtimepath+=/path/to/modtext
```

## Highlighting code in literal blocks

A literal block which names a language can be highlighted as that language. List the languages
you want before a document is opened:

```vim
let g:modtext_fenced_languages = ['rust', 'sh', 'viml=vim']
```

The form `name=filetype` is for a name which is not the filetype's own.
