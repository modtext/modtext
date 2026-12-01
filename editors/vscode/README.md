<!-- README.md is this file written as MarkDown: modtext markdown README.mt -o README.md -->

# %Text for Visual Studio Code

Syntax highlighting and editing settings for %Text (`.mt`) documents.

- `syntaxes/modtext.tmLanguage.json` is the grammar: headings, comments, list
  markers, styles in their shorthand and written out in full, literals and
  literal blocks, and blocks with their parameters and bodies.
- `language-configuration.json` sets the comment character, brackets, and the
  pairs which close themselves or surround a selection.

## Installing

The extension is not in the marketplace yet.  From a checkout of the
repository, package it and install what that makes:

```sh
cd editors/vscode
npx @vscode/vsce package
code --install-extension modtext-0.1.0.vsix
```

Or, to try it without packaging, link this directory into your extensions and
restart:

```sh
ln -s "$PWD/editors/vscode" ~/.vscode/extensions/modtext
```

## What to expect

A style within a style is given both scopes, and it is the theme which decides
whether text that is bold and italic is drawn as both.

A style or a literal has to open and close on one line to be seen.  The
processors whose bodies are taken as written, such as `Literal` and `Html`, are
named in the grammar; a module's own are not known to it.

The grammar's patterns have been checked one by one, and the grammar as a whole
has not yet been tried in Visual Studio Code itself.
