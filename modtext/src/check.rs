//! Checks a stream of events against a language as it passes through.
//!
//! Nothing is changed or held back: problems are reported to the diagnostics, with the span of
//! the block they are in when it has one.

use crate::diagnostics::Diagnostics;
use crate::event::{Event, Span, Tag};
use crate::module::{Body, Language};
use std::borrow::Cow;

pub struct Checked<'a, I> {
    events: I,
    language: &'a Language,
    diagnostics: &'a Diagnostics,
    /// The processor and span of each open block.
    open: Vec<(Cow<'a, str>, Option<Span>)>,
}

impl<'a, I> Checked<'a, I> {
    pub(crate) fn new(events: I, language: &'a Language, diagnostics: &'a Diagnostics) -> Self {
        Checked {
            events,
            language,
            diagnostics,
            open: Vec::new(),
        }
    }

    fn check(&self, tag: &Tag) {
        let name = &tag.processor;
        let Some(processor) = self.language.get(name) else {
            let message = format!("`%{name}` is not a known processor");
            return self.diagnostics.report(tag.span, message);
        };
        if let Some(signature) = processor.signature() {
            if !signature.accepts(&tag.params, &tag.named) {
                let message = format!("`%{name}` expects {}", signature.describe());
                self.diagnostics.report(tag.span, message);
            }
        }
        if let Some(parent) = processor.parent() {
            if self.open.last().map(|(open, _)| open.as_ref()) != Some(parent) {
                let message = format!("`%{name}` may only appear directly inside `%{parent}`");
                self.diagnostics.report(tag.span, message);
            }
        }
    }
}

impl<'a, I: Iterator<Item = Event<'a>>> Iterator for Checked<'a, I> {
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Event<'a>> {
        let event = self.events.next()?;
        match &event {
            Event::Start(tag) => {
                self.check(tag);
                self.open.push((tag.processor.clone(), tag.span));
            }
            Event::Text(text) => {
                if let Some((parent, span)) = self.open.last() {
                    if self.language.body(parent) == Body::Blocks && !text.trim().is_empty() {
                        let message = format!("text is not allowed directly inside `%{parent}`");
                        self.diagnostics.report(*span, message);
                    }
                }
            }
            Event::End => {
                self.open.pop();
            }
        }
        Some(event)
    }
}
