<!-- README.md is this file written as MarkDown: modtext markdown README.mt -o README.md -->

# A tree-sitter grammar for %Text

This is what editors which highlight with
[tree-sitter](https://tree-sitter.github.io/tree-sitter/) use for %Text:
Helix, Neovim and others.  How to set each of them up is beside this directory,
in `editors/helix` and `editors/vim`.

- `grammar.js` is the grammar.
- `src/scanner.c` decides what the grammar cannot say for itself: where a line
  begins, how long a fence is, and whether a style symbol opens or closes a style.
- `src/parser.c` and the rest of `src` are written by `tree-sitter generate`,
  and are kept here so that an editor can build the grammar without it.
- `queries` holds the highlighting, with the capture names that tree-sitter's
  own tools and Neovim use.
- `test/corpus` holds its tests.

## Working on it

```sh
tree-sitter generate
tree-sitter test
tree-sitter parse ../../README.mt
```

Run `tree-sitter generate` after changing `grammar.js`, and keep what it writes.

## What it does not see

The grammar reads a line at a time, which is enough to highlight by and less
than the language itself does.

- A style or a literal which runs over the end of a line is not seen as one.
- A style symbol only opens a style if something on the same line closes it.
- The processors whose bodies are taken as written, such as `Literal` and
  `Html`, are named in the grammar.  A module's own are not known to it, and nor
  is a module's own shorthand.
