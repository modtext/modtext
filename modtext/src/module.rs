//! Modules: the one place a processor is defined.
//!
//! A `Processor` value says everything there is to know about a processor: where it may appear,
//! how its body is read, what parameters it takes, which shorthand stands for it, how its
//! blocks are rewritten before anything else sees them, and how it is rendered.  A `Module` is a named group of processors, and a `Language` is the set of modules
//! a document is written in.  The parser, the checker and the renderer all work from the
//! `Language`, so they cannot disagree about a processor.

use crate::check::Checked;
use crate::diagnostics::Diagnostics;
use crate::event::{Event, Param, Tag};
use crate::html::{Context, Handling};
use crate::parser::Parser;
use crate::rewrite::Rewritten;
use std::collections::HashMap;
use std::fmt;
use std::sync::OnceLock;

/// Where a processor's blocks may appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// On its own: a block which begins a line stands outside any paragraph.
    Block,
    /// Within text.
    Inline,
}

/// How the body of a processor's blocks is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
    /// Text with markup in it.
    Markup,
    /// Text taken exactly as written.
    Raw,
    /// Other blocks only; whitespace between them means nothing.
    Blocks,
}

/// What one parameter may be.
#[derive(Debug, Clone, PartialEq)]
pub enum ParamKind {
    /// One of a fixed set of symbols.
    OneOf(&'static [&'static str]),
    /// A whole number in a range.
    Int { min: i64, max: i64 },
    /// A string.
    Str,
    /// A symbol or a string, naming something.
    Name,
    /// A string holding an address which cannot run code where the document is shown.
    Url,
}

impl ParamKind {
    fn accepts(&self, param: &Param) -> bool {
        match (self, param) {
            (ParamKind::OneOf(symbols), Param::Symbol(s)) => symbols.contains(&s.as_ref()),
            (ParamKind::Int { min, max }, Param::Int(i)) => (min..=max).contains(&i),
            (ParamKind::Str, Param::Str(_)) => true,
            (ParamKind::Name, Param::Symbol(_) | Param::Str(_)) => true,
            (ParamKind::Url, Param::Str(url)) => is_safe_url(url),
            _ => false,
        }
    }

    fn describe(&self) -> String {
        match self {
            ParamKind::OneOf(symbols) => format!("one of {}", symbols.join("|")),
            ParamKind::Int { min, max } => format!("a whole number from {min} to {max}"),
            ParamKind::Str => "a string".to_string(),
            ParamKind::Name => "a name".to_string(),
            ParamKind::Url => "an address in a string, which may not be javascript, vbscript or data".to_string(),
        }
    }
}

/// Whether following an address could run code where the document is shown.  Anything else is
/// the reader's to follow or not: a document may link to things only some readers understand.
fn is_safe_url(url: &str) -> bool {
    // Browsers ignore these characters wherever they appear in a scheme.
    let cleaned: String = url
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let cleaned = cleaned.trim_start_matches(|c: char| c.is_ascii_control() || c == ' ');
    match cleaned.split_once(':') {
        Some((scheme, _)) => {
            !matches!(scheme.to_ascii_lowercase().as_str(), "javascript" | "vbscript" | "data")
        }
        None => true,
    }
}

/// The parameters a processor takes: some required, then some optional.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Signature {
    pub required: Vec<ParamKind>,
    pub optional: Vec<ParamKind>,
}

impl Signature {
    pub fn accepts(&self, params: &[Param]) -> bool {
        let kinds = self.required.iter().chain(&self.optional);
        params.len() >= self.required.len()
            && params.len() <= self.required.len() + self.optional.len()
            && kinds.zip(params).all(|(kind, param)| kind.accepts(param))
    }

    pub fn describe(&self) -> String {
        if self.required.is_empty() && self.optional.is_empty() {
            return "no parameters".to_string();
        }
        let required = self.required.iter().map(ParamKind::describe);
        let optional = self.optional.iter().map(|k| format!("optionally {}", k.describe()));
        required.chain(optional).collect::<Vec<_>>().join(", ")
    }
}

/// A shorthand which stands for a block.  Symbols must be ASCII punctuation other than
/// `\`, `%`, `{` and `}`.
#[derive(Debug, Clone, PartialEq)]
pub enum Sugar {
    /// The whole source is a block of this processor.  Exactly one processor must have this.
    Document,
    /// Text not otherwise claimed, up to a blank line.
    Paragraph,
    /// `symbol text symbol` within text, passing these parameters.
    Delimiter {
        symbol: char,
        params: Vec<Param<'static>>,
    },
    /// `symbol raw text symbol` within text.  A leading `[name] ` is passed as a parameter.
    Verbatim { symbol: char },
    /// A line beginning with one to `max` of `symbol` and a space.  The count is passed as a
    /// parameter.
    Prefix { symbol: char, max: usize },
    /// A line beginning with `symbol`, the rest of which is the body.
    Line { symbol: char },
    /// Lines between a line beginning with `fence` and a line consisting of it.  Anything after
    /// the opening fence is passed as a parameter.
    Fence { fence: &'static str },
    /// Lines beginning `marker) `, each of which is a block of the processor named `item`,
    /// passed its marker.
    List { item: &'static str },
}

pub type HtmlFn = Box<dyn Fn(&Tag, &Context) -> Result<Handling, String> + Send + Sync>;

/// Turns the events of one whole block, from its `Start` to its `End`, into the events which
/// replace it.
pub type RewriteFn = Box<dyn for<'a> Fn(Vec<Event<'a>>) -> Vec<Event<'a>> + Send + Sync>;

/// Everything about one processor.
pub struct Processor {
    name: String,
    level: Level,
    body: Body,
    signature: Option<Signature>,
    parent: Option<String>,
    sugar: Vec<Sugar>,
    rewrite: Option<RewriteFn>,
    html: Option<HtmlFn>,
}

impl Processor {
    fn new(name: &str, level: Level) -> Self {
        Processor {
            name: name.to_string(),
            level,
            body: Body::Markup,
            signature: Some(Signature::default()),
            parent: None,
            sugar: Vec::new(),
            rewrite: None,
            html: None,
        }
    }

    /// A processor whose blocks stand on their own.
    pub fn block(name: &str) -> Self {
        Self::new(name, Level::Block)
    }

    /// A processor whose blocks sit within text.
    pub fn inline(name: &str) -> Self {
        Self::new(name, Level::Inline)
    }

    pub fn body(mut self, body: Body) -> Self {
        self.body = body;
        self
    }

    /// The parameters every block must have.  Without this a processor takes none.
    pub fn params(mut self, required: impl Into<Vec<ParamKind>>) -> Self {
        self.signature.get_or_insert_with(Signature::default).required = required.into();
        self
    }

    /// Parameters a block may have after its required ones.
    pub fn optional_params(mut self, optional: impl Into<Vec<ParamKind>>) -> Self {
        self.signature.get_or_insert_with(Signature::default).optional = optional.into();
        self
    }

    /// Accept any parameters at all.
    pub fn any_params(mut self) -> Self {
        self.signature = None;
        self
    }

    /// Only allow blocks directly inside a block of `parent`.
    pub fn inside(mut self, parent: &str) -> Self {
        self.parent = Some(parent.to_string());
        self
    }

    pub fn sugar(mut self, sugar: Sugar) -> Self {
        self.sugar.push(sugar);
        self
    }

    /// Rewrite every block of this processor before it is checked, stored or rendered.  See
    /// the `rewrite` module.
    pub fn rewrite<F>(mut self, rewrite: F) -> Self
    where
        F: for<'a> Fn(Vec<Event<'a>>) -> Vec<Event<'a>> + Send + Sync + 'static,
    {
        self.rewrite = Some(Box::new(rewrite));
        self
    }

    pub fn html<F>(mut self, render: F) -> Self
    where
        F: Fn(&Tag, &Context) -> Result<Handling, String> + Send + Sync + 'static,
    {
        self.html = Some(Box::new(render));
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn level(&self) -> Level {
        self.level
    }

    pub fn body_kind(&self) -> Body {
        self.body
    }

    pub fn signature(&self) -> Option<&Signature> {
        self.signature.as_ref()
    }

    pub fn parent(&self) -> Option<&str> {
        self.parent.as_deref()
    }

    pub fn rewrite_fn(&self) -> Option<&RewriteFn> {
        self.rewrite.as_ref()
    }

    pub fn html_fn(&self) -> Option<&HtmlFn> {
        self.html.as_ref()
    }
}

/// A named group of processors.
pub struct Module {
    pub name: String,
    pub processors: Vec<Processor>,
}

impl Module {
    pub fn new(name: &str) -> Self {
        Module {
            name: name.to_string(),
            processors: Vec::new(),
        }
    }

    pub fn with(mut self, processor: Processor) -> Self {
        self.processors.push(processor);
        self
    }
}

#[derive(Debug, PartialEq)]
pub enum LanguageError {
    /// Two processors share a name.
    DuplicateProcessor(String),
    /// Two processors claim the same shorthand.
    SugarConflict(String),
    /// A shorthand symbol which cannot be used.
    InvalidSymbol(char),
    /// No processor, or more than one, has `Sugar::Document`.
    NoDocument,
}

impl fmt::Display for LanguageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LanguageError::DuplicateProcessor(name) => {
                write!(f, "more than one processor is named `{name}`")
            }
            LanguageError::SugarConflict(what) => {
                write!(f, "more than one processor claims {what}")
            }
            LanguageError::InvalidSymbol(symbol) => {
                write!(f, "`{symbol}` cannot be used as a shorthand symbol")
            }
            LanguageError::NoDocument => {
                f.write_str("exactly one processor must stand for the whole document")
            }
        }
    }
}

impl std::error::Error for LanguageError {}

/// A delimiter's processor and the parameters it passes.
type Delimiter = (String, Vec<Param<'static>>);

/// A set of modules, and the shorthand table they add up to.
pub struct Language {
    processors: HashMap<String, Processor>,
    document: String,
    paragraph: Option<String>,
    delimiters: HashMap<u8, Delimiter>,
    verbatim: Option<(u8, String)>,
    prefix: Option<(u8, usize, String)>,
    line: Option<(u8, String)>,
    fence: Option<(&'static str, String)>,
    list: Option<(String, &'static str)>,
    special: [bool; 256],
}

impl Language {
    pub fn new(modules: impl IntoIterator<Item = Module>) -> Result<Self, LanguageError> {
        let mut language = Language {
            processors: HashMap::new(),
            document: String::new(),
            paragraph: None,
            delimiters: HashMap::new(),
            verbatim: None,
            prefix: None,
            line: None,
            fence: None,
            list: None,
            special: [false; 256],
        };
        for b in [b'\\', b'%', b'{', b'}'] {
            language.special[b as usize] = true;
        }
        let mut documents = 0;
        let mut symbols: Vec<char> = Vec::new();
        let mut claim = |symbol: char| {
            if !symbol.is_ascii_punctuation() || "\\%{}".contains(symbol) {
                return Err(LanguageError::InvalidSymbol(symbol));
            }
            if symbols.contains(&symbol) {
                return Err(LanguageError::SugarConflict(format!("the symbol `{symbol}`")));
            }
            symbols.push(symbol);
            Ok(symbol as u8)
        };
        fn only<T>(slot: &mut Option<T>, value: T, what: &str) -> Result<(), LanguageError> {
            match slot.replace(value) {
                Some(_) => Err(LanguageError::SugarConflict(what.to_string())),
                None => Ok(()),
            }
        }

        for processor in modules.into_iter().flat_map(|module| module.processors) {
            let name = processor.name.clone();
            for sugar in &processor.sugar {
                match sugar {
                    Sugar::Document => {
                        documents += 1;
                        language.document = name.clone();
                    }
                    Sugar::Paragraph => only(&mut language.paragraph, name.clone(), "paragraphs")?,
                    Sugar::Delimiter { symbol, params } => {
                        let symbol = claim(*symbol)?;
                        language.special[symbol as usize] = true;
                        language.delimiters.insert(symbol, (name.clone(), params.clone()));
                    }
                    Sugar::Verbatim { symbol } => {
                        let symbol = claim(*symbol)?;
                        language.special[symbol as usize] = true;
                        only(&mut language.verbatim, (symbol, name.clone()), "verbatim text")?;
                    }
                    Sugar::Prefix { symbol, max } => {
                        let entry = (claim(*symbol)?, *max, name.clone());
                        only(&mut language.prefix, entry, "counted line prefixes")?;
                    }
                    Sugar::Line { symbol } => {
                        let entry = (claim(*symbol)?, name.clone());
                        only(&mut language.line, entry, "line prefixes")?;
                    }
                    Sugar::Fence { fence } => {
                        only(&mut language.fence, (*fence, name.clone()), "fenced lines")?;
                    }
                    Sugar::List { item } => {
                        only(&mut language.list, (name.clone(), *item), "lists")?;
                    }
                }
            }
            if language.processors.insert(name.clone(), processor).is_some() {
                return Err(LanguageError::DuplicateProcessor(name));
            }
        }
        if documents != 1 {
            return Err(LanguageError::NoDocument);
        }
        Ok(language)
    }

    /// The language of the standard modules.
    pub fn standard() -> &'static Language {
        static STANDARD: OnceLock<Language> = OnceLock::new();
        STANDARD.get_or_init(|| {
            Language::new(crate::standard::modules()).expect("the standard modules agree")
        })
    }

    /// Read source as a stream of events, reporting every problem in it to `diagnostics`.
    pub fn parse<'a>(
        &'a self,
        src: &'a str,
        diagnostics: &'a Diagnostics,
    ) -> Checked<'a, Rewritten<'a, Parser<'a>>> {
        self.process(Parser::new(src, self, diagnostics), diagnostics)
    }

    /// Run events through this language's passes: its processors' rewrites, then a check which
    /// reports uses of processors the language does not allow.
    pub fn process<'a, I>(
        &'a self,
        events: I,
        diagnostics: &'a Diagnostics,
    ) -> Checked<'a, Rewritten<'a, I>>
    where
        I: Iterator<Item = Event<'a>>,
    {
        Checked::new(Rewritten::new(events, self), self, diagnostics)
    }

    pub fn get(&self, name: &str) -> Option<&Processor> {
        self.processors.get(name)
    }

    /// How a processor's body is read.  An unknown processor's body is read as markup.
    pub fn body(&self, name: &str) -> Body {
        self.get(name).map_or(Body::Markup, |p| p.body)
    }

    /// Where a processor's blocks appear.  An unknown processor is taken to be block level.
    pub fn level(&self, name: &str) -> Level {
        self.get(name).map_or(Level::Block, |p| p.level)
    }

    pub fn document(&self) -> &str {
        &self.document
    }

    pub fn paragraph(&self) -> Option<&str> {
        self.paragraph.as_deref()
    }

    pub fn delimiter(&self, symbol: u8) -> Option<(&str, &[Param<'static>])> {
        let (name, params) = self.delimiters.get(&symbol)?;
        Some((name, params))
    }

    /// The symbol which stands for a block of this processor with these parameters, if any.
    pub fn delimiter_for(&self, name: &str, params: &[Param]) -> Option<char> {
        let found = self.delimiters.iter().find(|(_, (n, p))| n == name && p.as_slice() == params);
        found.map(|(symbol, _)| *symbol as char)
    }

    pub fn verbatim(&self) -> Option<(u8, &str)> {
        self.verbatim.as_ref().map(|(symbol, name)| (*symbol, name.as_str()))
    }

    pub fn prefix(&self) -> Option<(u8, usize, &str)> {
        let (symbol, max, name) = self.prefix.as_ref()?;
        Some((*symbol, *max, name))
    }

    pub fn line(&self) -> Option<(u8, &str)> {
        self.line.as_ref().map(|(symbol, name)| (*symbol, name.as_str()))
    }

    pub fn fence(&self) -> Option<(&'static str, &str)> {
        self.fence.as_ref().map(|(fence, name)| (*fence, name.as_str()))
    }

    /// The list processor and its item processor.
    pub fn list(&self) -> Option<(&str, &'static str)> {
        self.list.as_ref().map(|(name, item)| (name.as_str(), *item))
    }

    /// Whether a byte can mean something within text.
    pub fn is_special(&self, byte: u8) -> bool {
        self.special[byte as usize]
    }
}
