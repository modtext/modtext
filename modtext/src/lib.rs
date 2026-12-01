//! %Text: a modular text modification system.
//!
//! Every phase speaks one protocol, the `event` stream, and a document has one definition, the
//! flatbuffer IR in `schema`.
//!
//! A `module::Language` is the set of modules a document is written in.  Each module defines
//! processors: their shorthand, how their bodies are read, the parameters they take and how
//! they render.  The standard ones are in `standard`.
//!
//! Sources of events: `parser::Parser` (from %Text source) and `ir::Doc` (from a stored IR).
//! `Language::parse` and `Language::process` pass either through the language's passes:
//! `rewrite`, where processors rewrite their own blocks, then `check`, which reports misuse.
//! `markdown::Source` reads MarkDown as the same events.
//! Sinks for events: `ir::DocBuilder` (to the IR), `html`, `format` (%Text as a person would
//! write it), `longform` (expanded %Text) and `markdown`.
//!
//! Any source can feed any sink, so source can be formatted without ever building the IR, and
//! a stored IR can be formatted or printed without ever seeing source.

pub mod check;
pub mod diagnostics;
pub mod event;
pub mod format;
pub mod html;
pub mod ir;
pub mod longform;
pub mod markdown;
pub mod module;
pub mod parser;
pub mod rewrite;
pub mod standard;

pub use diagnostics::{Diagnostic, Diagnostics};
pub use event::{Event, Param, Span, StreamError, Tag, WriteError};
pub use ir::{Doc, DocBuilder};
pub use module::{Language, Module, Processor};
pub use parser::Parser;
