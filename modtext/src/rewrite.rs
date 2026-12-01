//! Passes: stages which turn one stream of events into another.
//!
//! There are two kinds, and both are iterators over events which wrap another.
//!
//! A processor's *rewrite* is given each of its blocks whole, and what it returns replaces the
//! block in the stream.  That is how a processor gets to look ahead (a list deciding how to
//! number its items) or to change text (without ever seeing formatted output).  Only the blocks
//! of processors with rewrites are held in memory.
//!
//! A module's `Pass` sees every event of the document in order and keeps whatever it needs to
//! between them, so it can do what takes the whole document: number things as they are met, or
//! hold events back and add to them at the end.  It holds only what it chooses to.

use crate::event::Event;
use crate::module::Language;
use std::collections::VecDeque;

/// A pass over a whole document.  One is made afresh for each document.
pub trait Pass {
    /// Take the next event, and give whatever should stand in its place: itself, something
    /// changed, nothing yet, or several events.
    fn event<'a>(&mut self, event: Event<'a>, out: &mut Vec<Event<'a>>);

    /// Give anything which was being held back, now that there are no more events.
    fn finish<'a>(&mut self, _out: &mut Vec<Event<'a>>) {}
}

/// Makes a pass for one document.
pub type PassFactory = Box<dyn Fn() -> Box<dyn Pass> + Send + Sync>;

/// Runs the passes of a language over a stream of events, each over what the one before it
/// gives.
pub struct Passed<'a, I> {
    events: I,
    passes: Vec<Box<dyn Pass>>,
    ready: VecDeque<Event<'a>>,
    /// What one pass gives and the next takes, kept so that it is not made anew each time.
    held: (Vec<Event<'a>>, Vec<Event<'a>>),
    finished: bool,
}

impl<'a, I> Passed<'a, I> {
    pub(crate) fn new(events: I, language: &'a Language) -> Self {
        Passed {
            events,
            passes: language.passes().iter().map(|make| make()).collect(),
            ready: VecDeque::new(),
            held: (Vec::new(), Vec::new()),
            finished: false,
        }
    }

    /// Run the events in `held.0` through the passes from the one at `from` onwards.
    fn through(&mut self, from: usize) {
        let (events, out) = &mut self.held;
        for pass in &mut self.passes[from..] {
            for event in events.drain(..) {
                pass.event(event, out);
            }
            std::mem::swap(events, out);
        }
        self.ready.extend(events.drain(..));
    }
}

impl<'a, I: Iterator<Item = Event<'a>>> Iterator for Passed<'a, I> {
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Event<'a>> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Some(event);
            }
            if self.finished {
                return None;
            }
            match self.events.next() {
                Some(event) if self.passes.is_empty() => return Some(event),
                Some(event) => {
                    self.held.0.push(event);
                    self.through(0);
                }
                None => {
                    self.finished = true;
                    for index in 0..self.passes.len() {
                        self.passes[index].finish(&mut self.held.0);
                        self.through(index + 1);
                    }
                }
            }
        }
    }
}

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
