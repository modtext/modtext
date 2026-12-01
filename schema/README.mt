; README.md is this file written as MarkDown: modtext markdown README.mt -o README.md

# The stored form of a %Text document

This crate is the flatbuffer in which
%Link["https://github.com/modtext/modtext"]{%Text} stores a document: the schema,
in `flatbuffers/storage.fbs`, and the Rust code generated from it.  It is used
through the `modtext` crate, which reads and writes documents with it.

The generated code is kept in the repository, so building needs neither `flatc`
nor a particular version of it.  After changing the schema, run
`./regenerate.sh` with the `flatc` whose version matches the `flatbuffers` crate.
