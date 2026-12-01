//! The document IR: the flatbuffer defined in `schema/flatbuffers/storage.fbs`.
//!
//! That schema is the one definition of a document's structure.  `DocBuilder` writes it from an
//! event stream; `Doc` reads it back as the same event stream, borrowing straight from the
//! buffer.

use crate::event::{Event, Param, StreamError, Tag};
use flatbuffers::{FlatBufferBuilder, ForwardsUOffset, Vector, VerifierOptions, WIPOffset};
use schema::mod_text as fb;
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

/// Assigns each distinct name the next index, in order of first use.
#[derive(Default)]
struct Interner {
    indices: HashMap<String, u32>,
    names: Vec<String>,
}

impl Interner {
    fn intern(&mut self, name: &str) -> u32 {
        if let Some(&index) = self.indices.get(name) {
            return index;
        }
        let index = self.names.len() as u32;
        self.indices.insert(name.to_string(), index);
        self.names.push(name.to_string());
        index
    }
}

struct Frame {
    processor: u32,
    params: Vec<WIPOffset<fb::Parameter<'static>>>,
    body: Vec<WIPOffset<fb::Fragment<'static>>>,
}

/// Builds a document flatbuffer from a stream of events.
///
/// Flatbuffers are written children-first, so the builder keeps the finished children of each
/// open block on a stack and writes a block when it ends.  Processor names and symbols are
/// interned into the document's lookup tables.
pub struct DocBuilder {
    builder: FlatBufferBuilder<'static>,
    processors: Interner,
    symbols: Interner,
    stack: Vec<Frame>,
    /// Text not yet written; consecutive text events become one span.
    text: String,
    root: Option<WIPOffset<fb::Block<'static>>>,
}

impl Default for DocBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl DocBuilder {
    pub fn new() -> Self {
        DocBuilder {
            builder: FlatBufferBuilder::with_capacity(4096),
            processors: Interner::default(),
            symbols: Interner::default(),
            stack: Vec::new(),
            text: String::new(),
            root: None,
        }
    }

    /// Start a block with parameters given in order.
    pub fn start(&mut self, processor: &str, params: &[Param]) -> Result<(), StreamError> {
        self.start_with(processor, params, &[])
    }

    /// Start a block with parameters given in order and then by name.
    pub fn start_with(
        &mut self,
        processor: &str,
        params: &[Param],
        named: &[(Cow<str>, Param)],
    ) -> Result<(), StreamError> {
        if self.root.is_some() {
            return Err(StreamError::OutsideRoot);
        }
        self.flush_text();
        let mut written = Vec::with_capacity(params.len() + named.len());
        let in_order = params.iter().map(|param| (None, param));
        let by_name = named.iter().map(|(name, param)| (Some(name), param));
        for (name, param) in in_order.chain(by_name) {
            let name = name.map(|name| self.builder.create_string(name));
            let b = &mut self.builder;
            let (value_type, value) = match param {
                Param::Symbol(name) => {
                    let value = self.symbols.intern(name);
                    let table = fb::SymbolParameter::create(b, &fb::SymbolParameterArgs { value });
                    (fb::ParameterType::symbol, table.as_union_value())
                }
                Param::Str(text) => {
                    let value = Some(b.create_string(text));
                    let table = fb::StringParameter::create(b, &fb::StringParameterArgs { value });
                    (fb::ParameterType::string, table.as_union_value())
                }
                Param::Int(value) => {
                    let args = fb::IntegerParameterArgs { value: *value };
                    let table = fb::IntegerParameter::create(b, &args);
                    (fb::ParameterType::int, table.as_union_value())
                }
                Param::Float(value) => {
                    let args = fb::FloatParameterArgs { value: *value };
                    let table = fb::FloatParameter::create(b, &args);
                    (fb::ParameterType::float, table.as_union_value())
                }
            };
            let args = fb::ParameterArgs {
                value_type,
                value: Some(value),
                name,
            };
            written.push(fb::Parameter::create(b, &args));
        }
        self.stack.push(Frame {
            processor: self.processors.intern(processor),
            params: written,
            body: Vec::new(),
        });
        Ok(())
    }

    pub fn text(&mut self, text: &str) -> Result<(), StreamError> {
        if self.stack.is_empty() {
            return Err(StreamError::OutsideRoot);
        }
        self.text.push_str(text);
        Ok(())
    }

    pub fn end(&mut self) -> Result<(), StreamError> {
        self.flush_text();
        let frame = self.stack.pop().ok_or(StreamError::UnmatchedEnd)?;
        let parameters = Some(self.builder.create_vector(&frame.params));
        let body = Some(self.builder.create_vector(&frame.body));
        let args = fb::BlockArgs {
            processor: frame.processor,
            parameters,
            body,
        };
        let block = fb::Block::create(&mut self.builder, &args);
        match self.stack.last_mut() {
            Some(parent) => {
                let args = fb::FragmentArgs {
                    value_type: fb::FragmentType::Block,
                    value: Some(block.as_union_value()),
                };
                parent
                    .body
                    .push(fb::Fragment::create(&mut self.builder, &args));
            }
            None => self.root = Some(block),
        }
        Ok(())
    }

    pub fn event(&mut self, event: &Event) -> Result<(), StreamError> {
        match event {
            Event::Start(tag) => self.start_with(&tag.processor, &tag.params, &tag.named),
            Event::Text(text) => self.text(text),
            Event::End => self.end(),
        }
    }

    fn flush_text(&mut self) {
        if self.text.is_empty() {
            return;
        }
        let Some(frame) = self.stack.last_mut() else {
            return;
        };
        let value = Some(self.builder.create_string(&self.text));
        let span = fb::DocumentSpan::create(&mut self.builder, &fb::DocumentSpanArgs { value });
        let args = fb::FragmentArgs {
            value_type: fb::FragmentType::DocumentSpan,
            value: Some(span.as_union_value()),
        };
        frame
            .body
            .push(fb::Fragment::create(&mut self.builder, &args));
        self.text.clear();
    }

    /// Finish the document and return its bytes.
    pub fn finish(mut self) -> Result<Vec<u8>, StreamError> {
        let root = match self.root {
            Some(root) if self.stack.is_empty() => root,
            _ => return Err(StreamError::Incomplete),
        };
        let b = &mut self.builder;
        let processors: Vec<_> = self
            .processors
            .names
            .iter()
            .map(|name| {
                let name = Some(b.create_string(name));
                fb::Processor::create(b, &fb::ProcessorArgs { name })
            })
            .collect();
        let processors = Some(b.create_vector(&processors));
        let symbols: Vec<_> = self
            .symbols
            .names
            .iter()
            .map(|s| b.create_string(s))
            .collect();
        let symbols = Some(b.create_vector(&symbols));
        let args = fb::DocumentArgs {
            processors,
            symbols,
            root: Some(root),
        };
        let document = fb::Document::create(b, &args);
        fb::finish_document_buffer(b, document);
        Ok(b.finished_data().to_vec())
    }
}

/// Build a document from a complete event stream.
pub fn build<'a>(events: impl IntoIterator<Item = Event<'a>>) -> Result<Vec<u8>, StreamError> {
    let mut builder = DocBuilder::new();
    for event in events {
        builder.event(&event)?;
    }
    builder.finish()
}

/// Whether some bytes say they are a stored document.
pub fn is_document(bytes: &[u8]) -> bool {
    bytes.len() >= 8 && fb::document_buffer_has_identifier(bytes)
}

/// Why some bytes could not be read as a stored document.
#[derive(Debug, Clone, PartialEq)]
pub enum ReadError {
    /// They do not begin as a stored document does.  One written by a different version of
    /// the format begins differently.
    NotADocument,
    /// They are not laid out as the format requires.
    Malformed(String),
    /// The document has no root block.
    NoRoot,
    /// A block names a processor the document does not list.
    UnknownProcessor(u32),
    /// A parameter names a symbol the document does not list.
    UnknownSymbol(u32),
    /// A parameter or a piece of a block's body holds nothing.
    Empty,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::NotADocument => {
                f.write_str("not a stored document, or one from another version")
            }
            ReadError::Malformed(why) => write!(f, "not laid out as a stored document: {why}"),
            ReadError::NoRoot => f.write_str("the document has no root block"),
            ReadError::UnknownProcessor(index) => {
                write!(f, "processor {index} is not in the document's list")
            }
            ReadError::UnknownSymbol(index) => {
                write!(f, "symbol {index} is not in the document's list")
            }
            ReadError::Empty => f.write_str("a parameter or part of a body holds nothing"),
        }
    }
}

impl std::error::Error for ReadError {}

type Fragments<'a> = Vector<'a, ForwardsUOffset<fb::Fragment<'a>>>;

/// A verified document, read in place from its bytes.
pub struct Doc<'a> {
    root: fb::Block<'a>,
    processors: Vec<&'a str>,
    symbols: Vec<&'a str>,
}

impl<'a> Doc<'a> {
    /// Verify `bytes` as a document.  Everything `events` relies on is checked here, so reading
    /// the events afterward cannot fail.
    pub fn from_bytes(bytes: &'a [u8]) -> Result<Self, ReadError> {
        if !is_document(bytes) {
            return Err(ReadError::NotADocument);
        }
        // The defaults (64 levels, a million tables) are too small for real documents.
        let options = VerifierOptions {
            max_depth: 1024,
            max_tables: usize::MAX,
            max_apparent_size: usize::MAX,
            ..Default::default()
        };
        let document = flatbuffers::root_with_opts::<fb::Document>(&options, bytes)
            .map_err(|e| ReadError::Malformed(e.to_string()))?;
        let processors: Vec<&str> = document
            .processors()
            .map(|v| v.iter().map(|p| p.name().unwrap_or("")).collect())
            .unwrap_or_default();
        let symbols: Vec<&str> = document
            .symbols()
            .map(|v| v.iter().collect())
            .unwrap_or_default();
        let root = document.root().ok_or(ReadError::NoRoot)?;
        let doc = Doc {
            root,
            processors,
            symbols,
        };
        doc.check(root)?;
        Ok(doc)
    }

    fn check(&self, block: fb::Block<'a>) -> Result<(), ReadError> {
        if block.processor() as usize >= self.processors.len() {
            return Err(ReadError::UnknownProcessor(block.processor()));
        }
        for param in block.parameters().iter().flatten() {
            match param.value_as_symbol() {
                Some(symbol) if symbol.value() as usize >= self.symbols.len() => {
                    return Err(ReadError::UnknownSymbol(symbol.value()));
                }
                Some(_) => {}
                None if param.value().is_none() => return Err(ReadError::Empty),
                None => {}
            }
        }
        for fragment in block.body().iter().flatten() {
            if let Some(child) = fragment.value_as_block() {
                self.check(child)?;
            } else if fragment.value_as_document_span().is_none() {
                return Err(ReadError::Empty);
            }
        }
        Ok(())
    }

    /// The document as a stream of events borrowing from the underlying bytes.
    pub fn events(&self) -> Events<'_, 'a> {
        Events {
            doc: self,
            root: Some(self.root),
            stack: Vec::new(),
        }
    }
}

pub struct Events<'d, 'a> {
    doc: &'d Doc<'a>,
    root: Option<fb::Block<'a>>,
    /// The body of each open block and how far through it we are.
    stack: Vec<(Option<Fragments<'a>>, usize)>,
}

impl<'a> Events<'_, 'a> {
    fn enter(&mut self, block: fb::Block<'a>) -> Event<'a> {
        let doc = self.doc;
        let mut params = Vec::new();
        let mut named = Vec::new();
        for param in block.parameters().iter().flatten() {
            let value = if let Some(p) = param.value_as_symbol() {
                Param::Symbol(Cow::Borrowed(doc.symbols[p.value() as usize]))
            } else if let Some(p) = param.value_as_string() {
                Param::Str(Cow::Borrowed(p.value().unwrap_or("")))
            } else if let Some(p) = param.value_as_int() {
                Param::Int(p.value())
            } else if let Some(p) = param.value_as_float() {
                Param::Float(p.value())
            } else {
                continue;
            };
            match param.name() {
                Some(name) => named.push((Cow::Borrowed(name), value)),
                None => params.push(value),
            }
        }
        self.stack.push((block.body(), 0));
        Event::Start(Tag {
            processor: Cow::Borrowed(doc.processors[block.processor() as usize]),
            params,
            named,
            span: None,
        })
    }
}

impl<'a> Iterator for Events<'_, 'a> {
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Event<'a>> {
        if let Some(root) = self.root.take() {
            return Some(self.enter(root));
        }
        let (body, index) = self.stack.last_mut()?;
        let fragment = body.filter(|b| *index < b.len()).map(|b| b.get(*index));
        let Some(fragment) = fragment else {
            self.stack.pop();
            return Some(Event::End);
        };
        *index += 1;
        if let Some(child) = fragment.value_as_block() {
            return Some(self.enter(child));
        }
        let text = fragment
            .value_as_document_span()
            .and_then(|span| span.value());
        Some(Event::Text(Cow::Borrowed(text.unwrap_or(""))))
    }
}
