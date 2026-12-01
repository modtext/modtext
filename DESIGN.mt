# The Design/Architecture of %Text

This document represents an overview for those interested in how %Text works.
You may be interested in using %Text, extending it, or just curious, but this
provides a separate forum than the README, which is intended for any casual
%Text user.

%Text centers around a pulldown parser.  This parser consumes text and outputs a
stream of events.  This core _has no awareness of formatting_ generally: what a
symbol stands for, and what a block means, come from the modules a document is
written in.

## Events

Every phase speaks one protocol.  A document is a stream of three kinds of
event: the start of a block (a processor name, its parameters, and where in the
source it was written), a run of text, and the end of a block.  The stream forms
exactly one root block.

Events borrow their text from whatever produced them, so a document can pass
from source to output without its text being copied and without a tree ever
being built.

## Phases

#) The *parser* turns source into events, one top-level block at a time.  It
never fails: a problem is reported and the stream stays well formed.  Blocks
hold blocks: between a block's braces, and indented under a list item, the same
reading is done again, so whatever shape a document can have, its source can
be written in.
#) The *rewrite* pass hands each block of a processor which asks for it to that
processor, whole, and replaces the block with what comes back.  This is how
lists number their items.  Only those blocks are ever held in memory.
#) A module's *passes* each see every event of the document in order and keep
what they need between them.  This is what takes the whole document: footnotes
are numbered here, in the order they are first met.  A pass holds only what it
chooses to, so numbering holds a number for each name and nothing more.
#) The *check* pass reports processors which are unknown, given the wrong
parameters, or in the wrong place.
#) A *sink* consumes the events: the HTML renderer, the long-form printer, or
the builder for the stored form.

A stored document is read back as the same stream of events, and so is a
MarkDown file, so both go through the same passes and into the same sinks as
source does.  Writing MarkDown, and writing %Text with its shorthand, are sinks
like any other.  The shorthand printer is the parser run backwards from the same
table: it uses shorthand for a block only where reading it back gives exactly
that block.

MarkDown is read into the same blocks as %Text.  Which processors those are is
not written into the MarkDown reader or writer: a processor says, where it is
defined, what it is to MarkDown (a paragraph, strong emphasis, a link), and
reading and writing go by that alone.  A module's processors are written as
MarkDown the same way the standard ones are.  So no sink needs to know where a document
came from: HTML is made from a MarkDown file by the same renderer, from the same
blocks, as from any other document.  The reading is held to another MarkDown
reader's account of each file, and the HTML to what that reader's HTML shows.

## Modules

A processor is defined in exactly one place, by a value which says where its
blocks may appear, how their bodies are read, which parameters they take, which
shorthand stands for them, how they are rewritten and how they are rendered.  A
module is a named group of processors, and a language is a set of modules.

Shorthand is part of that definition, and the parser knows none of its own.  A
processor describes each of its shorthands as a pattern: the text which is
written exactly, where the body goes, and where parameters are written.  A
pattern is either within text or a whole line.  Bold is a pattern, and so is a
heading; a module which wants a link written with brackets and parentheses, or a
line of dashes for a rule, writes a pattern for it in the same way.

The parser reads whatever patterns the language holds, the check pass takes
its rules from the language, and the renderer takes its output from the
language.  They cannot disagree about a processor, and a set of modules which
disagree with each other (two claiming the same symbol, say) is refused before
any document is read.

## The stored form

There is one definition of a document's structure: the flatbuffer schema in
`schema/flatbuffers/storage.fbs`.  The builder writes it from events, interning
processor names and symbols into the document's tables, and the reader walks it
in place.  What is stored is the document after the rewrite pass.  A stored
document begins by saying what it is and which version of the schema wrote it,
and one which does not is not read.

The code which reads and writes that form is generated from the schema and kept
in the repository, so building %Text needs no other tool.

## What a document may hold, and what is made from it

A document may hold anything it has a block for: any address in a link, HTML to
be written as it is.  Whether to act on it belongs to the sink which would be
acting.  The HTML renderer writes HTML blocks as HTML, since that is what they
are, but it only writes an address as something to follow or load when the
address is of a kind known to be harmless.  Otherwise the link's text is written
with the address beside it to be read.

## Problems

Problems are collected, not thrown, so that one pass finds all of them.  Each
carries the place in the source it refers to.  It is for whoever runs a pipeline
to decide what a problem means: the command line tool checks a document in full
before writing anything, and writes nothing for a document which has any.
