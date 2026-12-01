//! Problems found in a document, reported alongside the event stream.
//!
//! Parsing never stops at a problem: it reports it here and carries on with a well-formed
//! stream, so that every problem in a document can be found in one pass.  Whoever runs a
//! pipeline decides what to do once it has finished and there is something in here.

use crate::event::Span;
use std::cell::RefCell;

#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    /// Where the problem is, when it came from source.
    pub span: Option<Span>,
    pub message: String,
}

impl Diagnostic {
    /// `file:line:column: error: message`, given the lines of the source the span refers to.
    pub fn display(&self, file: &str, lines: Option<&Lines>) -> String {
        match (self.span, lines) {
            (Some(span), Some(lines)) => {
                let (line, column) = lines.line_and_column(span.start);
                format!("{file}:{line}:{column}: error: {}", self.message)
            }
            _ => format!("{file}: error: {}", self.message),
        }
    }
}

/// Where the lines of a source begin, for turning offsets into positions.
pub struct Lines<'a> {
    src: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub fn new(src: &'a str) -> Self {
        let breaks = src.bytes().enumerate().filter(|&(_, b)| b == b'\n');
        let starts = std::iter::once(0)
            .chain(breaks.map(|(i, _)| i + 1))
            .collect();
        Lines { src, starts }
    }

    /// The one-based line and column (in characters) of a byte offset.
    pub fn line_and_column(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.src.len());
        let line = self.starts.partition_point(|&start| start <= offset) - 1;
        let column = self.src[self.starts[line]..offset].chars().count();
        (line + 1, column + 1)
    }
}

/// Collects diagnostics from every stage of a pipeline sharing a reference to it.
#[derive(Default)]
pub struct Diagnostics {
    items: RefCell<Vec<Diagnostic>>,
}

impl Diagnostics {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn report(&self, span: Option<Span>, message: impl Into<String>) {
        self.items.borrow_mut().push(Diagnostic {
            span,
            message: message.into(),
        });
    }

    pub fn is_empty(&self) -> bool {
        self.items.borrow().is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.borrow().len()
    }

    /// Remove and return everything reported so far, in source order where known.
    pub fn take(&self) -> Vec<Diagnostic> {
        let mut items = std::mem::take(&mut *self.items.borrow_mut());
        items.sort_by_key(|d| d.span.map_or(usize::MAX, |s| s.start));
        items
    }
}
