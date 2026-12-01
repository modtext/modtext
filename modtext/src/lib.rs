//! %Text: a modular text modification system.
//!
//! Every phase speaks one protocol, the `event` stream, and a document has one definition, the
//! flatbuffer IR in `schema`.
//!
//! Sources of events: `parser::Parser` (from %Text source) and `ir::Doc` (from a stored IR).
//! Sinks for events: `ir::DocBuilder` (to the IR), `html` (formatting through a registry of
//! processors) and `longform` (expanded %Text).
//!
//! Any source can feed any sink, so source can be formatted without ever building the IR, and
//! a stored IR can be formatted or printed without ever seeing source.

pub mod diagnostics;
pub mod event;
pub mod html;
pub mod ir;
pub mod longform;
pub mod parser;

pub use diagnostics::{Diagnostic, Diagnostics};
pub use event::{Event, Param, Span, StreamError, Tag};
pub use ir::{Doc, DocBuilder};
pub use parser::Parser;
