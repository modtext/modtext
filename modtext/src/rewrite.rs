//! Passes: stages which turn one stream of events into another.
//!
//! A pass is an iterator over events which wraps another.  Most events go straight through.
//! When a processor has a rewrite, each of its blocks is gathered whole, handed to the rewrite,
//! and replaced in the stream by whatever comes back.  That is how a processor gets to look
//! ahead (a list deciding how to number its items) or to change text (without ever seeing
//! formatted output).  Only the blocks of processors with rewrites are ever held in memory.

use crate::event::Event;
use crate::module::Language;
use std::collections::VecDeque;

pub struct Rewritten<'a, I> {
    events: I,
    language: &'a Language,
    /// The events of a rewritten block, waiting to be handed on.
    ready: VecDeque<Event<'a>>,
}

impl<'a, I> Rewritten<'a, I> {
    pub(crate) fn new(events: I, language: &'a Language) -> Self {
        Rewritten {
            events,
            language,
            ready: VecDeque::new(),
        }
    }
}

fn has_rewrite(language: &Language, event: &Event) -> bool {
    matches!(event, Event::Start(tag)
        if language.get(&tag.processor).is_some_and(|p| p.rewrite_fn().is_some()))
}

/// Take the rest of a block whose `Start` has just been read.  Returns whether it was complete.
fn gather<'a>(
    events: &mut impl Iterator<Item = Event<'a>>,
    block: &mut Vec<Event<'a>>,
) -> bool {
    let mut depth = 1usize;
    while depth > 0 {
        let Some(event) = events.next() else {
            return false;
        };
        match event {
            Event::Start(_) => depth += 1,
            Event::End => depth -= 1,
            Event::Text(_) => {}
        }
        block.push(event);
    }
    true
}

/// Whether some events are exactly one block.
fn is_one_block(events: &[Event]) -> bool {
    let mut depth = 0usize;
    for (index, event) in events.iter().enumerate() {
        match event {
            Event::Start(_) => depth += 1,
            Event::End if depth > 0 => depth -= 1,
            _ if depth > 0 => {}
            _ => return false,
        }
        if depth == 0 && index + 1 != events.len() {
            return false;
        }
    }
    depth == 0 && !events.is_empty()
}

/// Rewrite one whole block, innermost blocks first.
fn apply<'a>(language: &Language, block: Vec<Event<'a>>) -> Vec<Event<'a>> {
    apply_within(language, block, 8)
}

/// `turns` is how many more times a rewrite may hand its block on to another processor's.
fn apply_within<'a>(language: &Language, block: Vec<Event<'a>>, turns: u8) -> Vec<Event<'a>> {
    let Some(Event::Start(tag)) = block.first() else {
        return block;
    };
    let name = tag.processor.to_string();
    let last = block.len() - 1;
    let mut out = Vec::with_capacity(block.len());
    let mut events = block.into_iter().enumerate();
    while let Some((index, event)) = events.next() {
        if index > 0 && index < last && has_rewrite(language, &event) {
            let mut inner = vec![event];
            gather(&mut events.by_ref().map(|(_, event)| event), &mut inner);
            out.extend(apply_within(language, inner, turns));
        } else {
            out.push(event);
        }
    }
    let Some(rewrite) = language.get(&name).and_then(|p| p.rewrite_fn()) else {
        return out;
    };
    let out = rewrite(out, language);
    // A rewrite may turn its block into a block of another processor, which then has its
    // own rewrite to be given.
    let handed_on = matches!(out.first(), Some(Event::Start(tag)) if tag.processor != name);
    if handed_on && turns > 0 && is_one_block(&out) {
        return apply_within(language, out, turns - 1);
    }
    out
}

impl<'a, I: Iterator<Item = Event<'a>>> Iterator for Rewritten<'a, I> {
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Event<'a>> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Some(event);
            }
            let event = self.events.next()?;
            if !has_rewrite(self.language, &event) {
                return Some(event);
            }
            let mut block = vec![event];
            // A block cut short by the end of the stream is passed on as it is.
            self.ready = if gather(&mut self.events, &mut block) {
                apply(self.language, block).into()
            } else {
                block.into()
            };
        }
    }
}
