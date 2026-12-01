<!-- README.md is this file written as MarkDown: modtext markdown README.mt -o README.md -->

# %Text for Helix

Syntax highlighting for %Text (`.mt`) documents in
[Helix](https://helix-editor.com), using the tree-sitter grammar in
`editors/tree-sitter-modtext`.

- `languages.toml` tells Helix about the language and where its grammar is.
- `queries/modtext` holds the highlighting, with the scope names Helix's themes
  use.

## Installing

1. Add what is in `languages.toml` to your own, which is
   `~/.config/helix/languages.toml`.

2. Have Helix fetch and build the grammar:

   ```sh
   hx --grammar fetch
   hx --grammar build
   ```

3. Copy the queries to where Helix looks for them:

   ```sh
   mkdir -p ~/.config/helix/runtime/queries
   cp -r queries/modtext ~/.config/helix/runtime/queries/
   ```

`hx --health modtext` then says whether Helix has found the grammar and the
queries.

The grammar's source names the `main` branch.  Name a commit in its place to
stay on one version.

## What to expect

Helix's themes have no color for underlined text, so underline is the one style
which is not shown.  A literal block which names a language is highlighted as
that language, if Helix knows it.

These queries are checked against the grammar, and have not yet been tried in
Helix itself.
