# %Text reference

This is the detail behind README.mt: the rules of the language as the program
reads them, how to use the `modtext` command, and what state the project is in.

# Notes on the language

## Lists

An item is a marker, a closing parenthesis and a space.  The marker is whatever
you want the reader to see: the list of tenets at the top of this file uses
numbers, and the list of styles uses the style symbols themselves.

If you would rather not count, use an octothorpe as the marker and each item is
given its number for you.  A list whose numbers count up one at a time, however
they got there, is an ordered list.  A list whose markers are all the same
symbol is an unordered list, and is shown with bullets.  Any other list shows
its markers exactly as you wrote them.

## Quotations and links

There is no shorthand for a quotation or for a link yet.  Use the long form:
`%Quote{the quoted text}` and `%Link["https://example.com"]{the linked text}`.

## Literal blocks

Text between a pair of backticks is literal: nothing inside it is markup.  A
line of three backticks opens a literal block, which runs to the next such line.
Either form may name a processor to hand the text to.  If that processor takes
literals, the text becomes its body, exactly as written; `escape` is one which
does.  Any other name is only a name, as a language is on a listing of code.
The text of a literal block is its lines, each with its line ending.

# Syntax reference

This section states the rules exactly.  Where it and an implementation disagree,
the implementation is wrong.

## Blocks

Everything in a document is either text or a block.  A block is written
`%Name[parameters]{body}`.  The parameters and the body are each optional, but
one of them must be present, so a bare \%Name in prose is just text.

-) A name starts with a letter and continues with letters, digits, hyphens and
underscores.
-) Parameters are separated by commas.  A parameter is a symbol (`bold`), a
string (`"some text"`, in which a backslash makes the next character literal),
an integer (`3`) or a decimal number (`1.5`).  A parameter list which cannot be
read is an error.
-) After the parameters given in order may come parameters given by name, each
written as a name, an equals sign and a value: `%Link["/there", title="Where"]`.
Which names a processor has is for the processor to say.
-) A body runs to its matching closing brace.  Braces inside a body must balance
or be escaped.
-) A block which stands alone, with nothing after its opening brace on that
line, holds blocks: everything up to a line which is just the closing brace is
read as a document is.  What it holds may be indented as far as you like.  Any
other body is text.
-) A block which is never closed is an error.  So that the rest of the document
can still be checked, it is taken to end where the text around it ends.  Nothing
inside it is shown as text.
-) Blocks and styles may nest 128 deep.  Nesting any deeper is an error.

## Structure

A document is read a line at a time into a sequence of top-level blocks.  Blank
lines separate them.  In order of precedence:

-) A line beginning with three or more backticks opens a literal block, which
runs to the next line consisting of at least as many.  So a literal block which
itself holds a line of three backticks is written with four.  A literal block
which is never closed is an error.
-) A line beginning with one to six octothorpes and a space is a heading.
-) A line beginning with a semicolon is a comment.
-) A line beginning with a block stands alone, outside any paragraph, unless the
block's processor is an inline one such as `Style`.  Its body may span blank
lines.  Text following its close on the same line begins a new paragraph.
-) A line beginning with a list marker starts a list, but only at the top of a
paragraph: a wrapped line which happens to begin with a marker carries on the
paragraph it is in.
-) Anything else is a paragraph, which runs until a blank line, a heading, a
comment or a literal block.

How far a line is indented is not part of its text.

## Lists

A list marker is a number, a single letter, or up to three symbols, followed by
a closing parenthesis and then a space or the end of the line.  Symbols in a
marker may be escaped.  An item runs until the next line beginning with a marker
or the end of the list.  A list ends where a paragraph would.

Lines indented under an item belong to it, and so do blank lines with an
indented line after them.  What an item holds is read as a document is, so an
item may hold paragraphs, literal blocks and other lists.  Within an item a
line beginning with a marker starts a list, even straight after text.  An item
with no blank line in it holds its text as it is; an item with one holds
paragraphs.

A marker which is a single octothorpe is replaced by the item's position in the
list, counting from one.  A list whose markers are then whole numbers each one
greater than the last is ordered.  Otherwise, a list whose markers are all the
same and made only of symbols is unordered.

## Text

-) A backslash makes the next character literal.
-) Text between a pair of backticks on the same top-level block is literal.  If
it begins with a name in square brackets and a space, that name is the processor
the rest is handed to.
-) A style symbol *opens* when it follows the start of the text, whitespace or
punctuation, and is followed by something other than whitespace.
-) A style symbol *closes* when it follows something other than whitespace, and
is followed by the end of the text, whitespace or punctuation.
-) A closing symbol pairs with the nearest earlier unpaired opening of the same
symbol in the same body, provided there is something between them.  Openings
left unpaired between the two are plain text.
-) A symbol which neither opens nor closes anything is plain text, and is not an
error.  So and/or, snake\_case and 2 * 3 need no escaping.

# Using %Text

%Text is written in Rust, and needs nothing else to build.

```
cargo install --path modtext
```

That gives you the `modtext` command.

```
modtext render notes.mt -o notes.html
modtext check notes.mt
modtext format notes.mt
modtext expand notes.mt
modtext compile notes.mt -o notes.mtb
```

-) `render` writes HTML.  With `--fragment` it leaves out the page around it.
-) `check` reports what is wrong with a document, with the line and column of
each problem, and writes nothing.
-) `format` writes the document as %Text, as a person would write it.
-) `expand` writes it in the long form, with every block written out in full.
-) `compile` writes its stored form, which every command reads as readily as
source.

A document with problems makes the command fail, and nothing is written for it.

HTML held in a document is written into the page as it is, so that MarkDown
which carries HTML renders as MarkDown does.  When rendering documents from
people who should not be able to run scripts in a reader's browser, pass
`--no-raw-html`, and that HTML is shown as text.

Syntax highlighting for Vim and Neovim, Helix and Visual Studio Code is in
`editors`, each with how to install it, along with the tree-sitter grammar which
Helix and Neovim use.

# Working with MarkDown

%Text reads MarkDown and writes it.  A MarkDown file becomes the same document
that the equivalent %Text would, so it can be checked, stored and rendered like
any other, or written back out as %Text with all its shorthand.

```
modtext format notes.md
modtext markdown README.mt
```

Everything MarkDown says is read: headings, lists, tables, footnotes, tasks,
links and images with their titles, and the HTML it carries.  It is read into
the same blocks %Text is, and nothing about the result records that it was once
MarkDown.  This is checked against another reader of MarkDown, over every
MarkDown file there is to hand.

How MarkDown was spelled is not kept where two spellings say the same thing: an
underscore or an asterisk for emphasis, a link written out or by reference, a
heading underlined or prefixed.  Writing MarkDown gives one spelling of what the
document says, not the one it arrived in.

Going the other way, the two languages do not say all the same things, and where
MarkDown falls short the conversion does the nearest thing:

-) MarkDown has no underline.  It is written as the HTML MarkDown allows in its
place, and a comment is written as an HTML comment.
-) MarkDown lists are numbered or bulleted and nothing else.  A list with
markers of your own keeps them, as the first thing in each item.
-) A processor which MarkDown has no form for is written as its contents alone,
with a warning.

%Text has no shorthand yet for links, images, rules, tables, footnotes or
quotations of several paragraphs.  They are written in the long form.

# Status

This is version 0.1.  It does what this file says, and these things are not
settled:

-) How blocks nest, and what makes an item of a list hold paragraphs, are new
rules and may change.
-) The stored form says which version of it wrote a document, and makes no
promise yet that a later version will read an earlier one's.
-) Links, images, tables and quotations have no shorthand yet.
-) Modules are written in Rust and built into the program.

# License

%Text is yours to use under either the MIT license or the Apache license,
version 2.0, as you prefer.  They are in `LICENSE-MIT` and `LICENSE-APACHE`.
