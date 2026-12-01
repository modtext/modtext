<!-- .github/README.md is this file written as MarkDown, for where MarkDown is all that is shown: -->

<!-- modtext markdown README.mt -o .github/README.md -->

# The %Text (ModText) Modular Text Modification System

%Text (pronounced "mod text") is a text-based markup system.  The tenets of %Text
are as follows:

1. Be readable
2. Be intuitive
3. Be extensible

In that order.

The %Text name represents two things: a modular text modification system and a
default set of modules which define a markup language.  This file was written in
the %Text markup system.  Other markup systems can be read into %Text and
written from it, as MarkDown is.

%Text markup is a bit of throwback to old "colloquial" bulletin board (BB)
markup systems.  Unlike the hard to remember and visually indistinct nesting of
the same symbols in systems like MarkDown (i.e. \**italicized*\*,
\*\***bolded**\*\*, \*\*\****bold and italic***\*\*\*), %Text delineates each simple
format type with a unique symbol set.  All symbols may be escaped with a
backslash ("\\").  This also allows for emphasis using formatting not supported
in other systems... like underlining (😱).

## Standard text formatting:

- \\) Italics: /*italicize text by surrounding it in forward slashes.  This
  visually represents the right-ward tilt of the text under format.*/
- Bold: \***bold text by surrounding it in asterisks.  This is meant to add
  weight to the text.**\*
- \_) Underline: \_<u>underline text by surrounding it in underscores.  This
  visually hints to the line under the text being marked up.</u>\_
- \~) Strikethrough: \~~~strikethrough text by surrounding it in tildes.  This
  visually hints to the line through the text being marked up.~~\~

This means that when you have text that's bolded and italicized, you *see* both
those annotations in the markup.

## Headings

Headings have a level denoted by the number of prefixed octothorpes.  I.e. "#
Heading" is a first level heading, "## Sub-heading" is a second level, etc. up
through a default styling of six sub-headings (###### Sub-sub-sub-sub-sub-sub
Heading).

## Lists

Lists have a single representation.  The distinction in other systems between
ordered and unordered lists is provided via a symbol-generator concept.
Unordered lists just provide the same symbol for every element, while ordered
lists may either explicitly state the text/symbols used or may use a processor
to replace symbols with a desired (often-related) set as in incrementing numeric
lists.

An item is a marker, a closing parenthesis and a space.  The marker is whatever
you want the reader to see: the list of tenets at the top of this file uses
numbers, and the list of styles uses the style symbols themselves.

If you would rather not count, use an octothorpe as the marker and each item is
given its number for you.  A list whose numbers count up one at a time, however
they got there, is an ordered list.  A list whose markers are all the same
symbol is an unordered list, and is shown with bullets.  Any other list shows
its markers exactly as you wrote them.

## Blockquote

There is no shorthand for a quotation yet.  Use the long form:
`%Quote{the quoted text}`.

## Comments

So, you want to include information for the editor but not the viewer?  Crazy
thought, isn't it.  Some markup systems might make you think so.  %Text supports
how you want to work.

; Simple one-line comments are lines prefixed with a semicolon.

%Comment{
If you want a block comment, it goes in a mod-block with the Comment
processor.
}

## Literal/Processed Blocks

Text between a pair of backticks is literal: nothing inside it is markup.  A
line of three backticks opens a literal block, which runs to the next such line.
Either form may name a processor to hand the text to.  If that processor takes
literals, the text becomes its body, exactly as written; `escape` is one which
does.  Any other name is only a name, as a language is on a listing of code.
The text of a literal block is its lines, each with its line ending.

`Monospace literal default processor`

```
Monospace literal default processed block
```

`some text to process w/ "processor"`

```processor
```

## Links

There is no shorthand for a link yet.  Use the long form:
`%Link["https://example.com"]{the linked text}`.

## Escaping text for future processing

When processing text in a pipeline such as that used for the book publication
process or academic paper submission, it can be desirable to side-step the basic
text markup pass for sections of input.  This is provided by using the default
**`escape`** processor.  The resulting formatted block will be left be and
explicitly annotated as having been escaped.

# Syntax reference

This section states the rules exactly.  Where it and an implementation disagree,
the implementation is wrong.

## Blocks

Everything in a document is either text or a block.  A block is written
`%Name[parameters]{body}`.  The parameters and the body are each optional, but
one of them must be present, so a bare %Name in prose is just text.

- A name starts with a letter and continues with letters, digits, hyphens and
  underscores.
- Parameters are separated by commas.  A parameter is a symbol (`bold`), a
  string (`"some text"`, in which a backslash makes the next character literal),
  an integer (`3`) or a decimal number (`1.5`).  A parameter list which cannot be
  read is an error.
- After the parameters given in order may come parameters given by name, each
  written as a name, an equals sign and a value: `%Link["/there", title="Where"]`.
  Which names a processor has is for the processor to say.
- A body runs to its matching closing brace.  Braces inside a body must balance
  or be escaped.
- A block which stands alone, with nothing after its opening brace on that
  line, holds blocks: everything up to a line which is just the closing brace is
  read as a document is.  What it holds may be indented as far as you like.  Any
  other body is text.
- A block which is never closed is an error.  So that the rest of the document
  can still be checked, it is taken to end where the text around it ends.  Nothing
  inside it is shown as text.
- Blocks and styles may nest 128 deep.  Nesting any deeper is an error.

## Structure

A document is read a line at a time into a sequence of top-level blocks.  Blank
lines separate them.  In order of precedence:

- A line beginning with three or more backticks opens a literal block, which
  runs to the next line consisting of at least as many.  So a literal block which
  itself holds a line of three backticks is written with four.  A literal block
  which is never closed is an error.
- A line beginning with one to six octothorpes and a space is a heading.
- A line beginning with a semicolon is a comment.
- A line beginning with a block stands alone, outside any paragraph, unless the
  block's processor is an inline one such as `Style`.  Its body may span blank
  lines.  Text following its close on the same line begins a new paragraph.
- A line beginning with a list marker starts a list, but only at the top of a
  paragraph: a wrapped line which happens to begin with a marker carries on the
  paragraph it is in.
- Anything else is a paragraph, which runs until a blank line, a heading, a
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

- A backslash makes the next character literal.
- Text between a pair of backticks on the same top-level block is literal.  If
  it begins with a name in square brackets and a space, that name is the processor
  the rest is handed to.
- A style symbol **opens** when it follows the start of the text, whitespace or
  punctuation, and is followed by something other than whitespace.
- A style symbol **closes** when it follows something other than whitespace, and
  is followed by the end of the text, whitespace or punctuation.
- A closing symbol pairs with the nearest earlier unpaired opening of the same
  symbol in the same body, provided there is something between them.  Openings
  left unpaired between the two are plain text.
- A symbol which neither opens nor closes anything is plain text, and is not an
  error.  So and/or, snake_case and 2 \* 3 need no escaping.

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

- `render` writes HTML.  With `--fragment` it leaves out the page around it.
- `check` reports what is wrong with a document, with the line and column of
  each problem, and writes nothing.
- `format` writes the document as %Text, as a person would write it.
- `expand` writes it in the long form shown below.
- `compile` writes its stored form, which every command reads as readily as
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

- MarkDown has no underline.  It is written as the HTML MarkDown allows in its
  place, and a comment is written as an HTML comment.
- MarkDown lists are numbered or bulleted and nothing else.  A list with
  markers of your own keeps them, as the first thing in each item.
- A processor which MarkDown has no form for is written as its contents alone,
  with a warning.

%Text has no shorthand yet for links, images, rules, tables, footnotes or
quotations of several paragraphs.  They are written in the long form.

# Peeking behind the curtain

Most editors of %Text documents will only ever interact with the high-level
syntactic sugar provided to achieve tenets #1 and #2.  Tenet #3, however, is
fulfilled by the low-level structural model which provides all the functionality
in a %Text document.

Every piece of formatting sugar desugars to a registered processor with optional
arguments and body.  One can think of any given %Text document having three
"canonical" representations: 1) the human-readable sugarized form, 2) the
tree-structured representation, 3) the expanded "human understandable"
long-form.  This long-form provides a self-consistent mental model and makes it
simpler to debug complex interactions with the processor system.

A simple example of this is to show the long-form of \*/***bold and italicized
text***/\*.

Short form: \*/***bold and italicized text***/\*
Long form: ***bold and italicized text***

In this case we see that **bold** and *italics* are both processed by the `Style`
processor, just with a different parameter.  Note that `bold` and `italic` here,
passed to the `Style` processor are both symbols, not strings.  They have a
unique singleton type which makes processing fast, simple, and allows for
straightfoward error generation.  The single-argument form of the Style
processor takes an enum of bold|italic|underline|strikethrough.

# Status

This is version 0.1.  It does what this file says, and these things are not
settled:

- How blocks nest, and what makes an item of a list hold paragraphs, are new
  rules and may change.
- The stored form says which version of it wrote a document, and makes no
  promise yet that a later version will read an earlier one's.
- Links, images, tables and quotations have no shorthand yet.
- Modules are written in Rust and built into the program.

# License

%Text is yours to use under either the MIT license or the Apache license,
version 2.0, as you prefer.  They are in `LICENSE-MIT` and `LICENSE-APACHE`.
