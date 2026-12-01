//! The event stream every phase speaks.
//!
//! A document is a stream of `Start`, `Text` and `End` events.  Sources (the parser, a stored
//! IR document) produce them; sinks (the IR builder, formatters, the long-form printer) consume
//! them.  Events borrow from whatever produced them, so a pipeline can run without copying text
//! or materialising a tree.
//!
//! A text run may arrive as several consecutive `Text` events.

use std::borrow::Cow;

#[derive(Debug, Clone, PartialEq)]
pub enum Param<'a> {
    Symbol(Cow<'a, str>),
    Str(Cow<'a, str>),
    Int(i64),
    Float(f64),
}

/// The opening of a block: a processor name and the parameters passed to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag<'a> {
    pub processor: Cow<'a, str>,
    pub params: Vec<Param<'a>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event<'a> {
    Start(Tag<'a>),
    Text(Cow<'a, str>),
    End,
}

impl<'a> Event<'a> {
    pub(crate) fn start(processor: &'a str, params: Vec<Param<'a>>) -> Self {
        Event::Start(Tag {
            processor: Cow::Borrowed(processor),
            params,
        })
    }
}
