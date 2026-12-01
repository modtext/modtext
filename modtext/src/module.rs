//! Modules: the one place a processor is defined.
//!
//! A `Processor` value says everything there is to know about a processor: where it may appear,
//! how its body is read, what parameters it takes, which shorthand stands for it, how its
//! blocks are rewritten before anything else sees them, and how it is rendered.  A `Module` is
//! a named group of processors, and a `Language` is the set of modules a document is written
//! in.  The parser, the checker and the renderer all work from the `Language`, so they cannot
//! disagree about a processor.
//!
//! Shorthand is defined here too, not in the parser.  A processor describes each of its
//! shorthands as a `Pattern`: the literal text, where the body goes and where parameters are
//! written.  The parser reads whatever patterns the language holds, and the shorthand printer
//! writes from the same ones.

use crate::check::Checked;
use crate::diagnostics::Diagnostics;
use crate::event::{Event, Param, Tag};
use crate::html::{Context, Handling};
use crate::markdown::Role;
use crate::parser::{is_ident, Parser};
use crate::rewrite::{Pass, PassFactory, Passed, Rewritten};
use std::borrow::Cow;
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
}

impl ParamKind {
    fn accepts(&self, param: &Param) -> bool {
        match (self, param) {
            (ParamKind::OneOf(symbols), Param::Symbol(s)) => symbols.contains(&s.as_ref()),
            (ParamKind::Int { min, max }, Param::Int(i)) => (min..=max).contains(&i),
            (ParamKind::Str, Param::Str(_)) => true,
            (ParamKind::Name, Param::Symbol(_) | Param::Str(_)) => true,
            _ => false,
        }
    }

    fn describe(&self) -> String {
        match self {
            ParamKind::OneOf(symbols) => format!("one of {}", symbols.join("|")),
            ParamKind::Int { min, max } => format!("a whole number from {min} to {max}"),
            ParamKind::Str => "a string".to_string(),
            ParamKind::Name => "a name".to_string(),
        }
    }
}

/// The parameters a processor takes: some required, then some optional.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Signature {
    pub required: Vec<ParamKind>,
    pub optional: Vec<ParamKind>,
    /// Parameters which may be given by name, in any order.
    pub named: Vec<(&'static str, ParamKind)>,
}

impl Signature {
    pub fn accepts(&self, params: &[Param], named: &[(Cow<str>, Param)]) -> bool {
        let kinds = self.required.iter().chain(&self.optional);
        let known = |(name, param): &(Cow<str>, Param)| {
            let kind = self.named.iter().find(|(known, _)| known == name);
            kind.is_some_and(|(_, kind)| kind.accepts(param))
        };
        let once = |(index, (name, _)): (usize, &(Cow<str>, Param))| {
            !named[..index].iter().any(|(earlier, _)| earlier == name)
        };
        params.len() >= self.required.len()
            && params.len() <= self.required.len() + self.optional.len()
            && kinds.zip(params).all(|(kind, param)| kind.accepts(param))
            && named.iter().all(known)
            && named.iter().enumerate().all(once)
    }

    pub fn describe(&self) -> String {
        if self.required.is_empty() && self.optional.is_empty() && self.named.is_empty() {
            return "no parameters".to_string();
        }
        let required = self.required.iter().map(ParamKind::describe);
        let optional = self
            .optional
            .iter()
            .map(|k| format!("optionally {}", k.describe()));
        let named = self
            .named
            .iter()
            .map(|(name, k)| format!("optionally {name}= {}", k.describe()));
        required
            .chain(optional)
            .chain(named)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// How a parameter written in a shorthand is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    /// Any text, as a string.
    Str,
    /// A name, as a symbol.  Text which is not a name does not match.
    Symbol,
    /// A symbol if the text is a name, and a string otherwise.
    Name,
    /// A whole number.
    Int,
}

impl Capture {
    /// The parameter some text stands for, if it can stand for one.
    pub fn read<'a>(&self, text: Cow<'a, str>) -> Option<Param<'a>> {
        match self {
            Capture::Str => Some(Param::Str(text)),
            Capture::Symbol => is_ident(&text).then_some(Param::Symbol(text)),
            Capture::Name if is_ident(&text) => Some(Param::Symbol(text)),
            Capture::Name => Some(Param::Str(text)),
            Capture::Int => text.parse().ok().map(Param::Int),
        }
    }

    /// The text which would be read as a parameter, if any would.
    pub fn write(&self, param: &Param) -> Option<String> {
        match (self, param) {
            (Capture::Str, Param::Str(text)) => Some(text.to_string()),
            (Capture::Symbol | Capture::Name, Param::Symbol(name)) if is_ident(name) => {
                Some(name.to_string())
            }
            (Capture::Name, Param::Str(text)) if !is_ident(text) => Some(text.to_string()),
            (Capture::Int, Param::Int(number)) => Some(number.to_string()),
            _ => None,
        }
    }
}

/// One piece of a shorthand.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// Text which is written exactly.
    Lit(&'static str),
    /// Where the block's body is written.
    Body,
    /// Where a parameter is written, up to the literal which follows.
    Param(Capture),
    /// A parameter which is not written: every block written this way has it.
    Given(Param<'static>),
    /// One to `max` of a symbol, at the start of a line.  How many is a parameter.
    Count { symbol: char, max: usize },
}

/// What a shorthand looks like: its parts in the order they are written, which is also the
/// order its parameters are passed in.
#[derive(Debug, Clone, PartialEq)]
pub struct Pattern {
    pub parts: Vec<Part>,
    /// Whether the shorthand only opens where a word could begin and only closes where one
    /// could end, so that its symbols can be used freely elsewhere.
    pub flanking: bool,
}

/// The parameters a shorthand passes, given the ones which were written.
pub fn params_of<'a>(
    parts: &[Part],
    written: impl IntoIterator<Item = Param<'a>>,
) -> Vec<Param<'a>> {
    let mut written = written.into_iter();
    let mut params = Vec::new();
    for part in parts {
        match part {
            Part::Given(param) => params.push(param.clone()),
            Part::Param(_) | Part::Count { .. } => params.extend(written.next()),
            Part::Lit(_) | Part::Body => {}
        }
    }
    params
}

/// A shorthand which stands for a block.
#[derive(Debug, Clone, PartialEq)]
pub enum Sugar {
    /// The whole source is a block of this processor.  Exactly one processor must have this.
    Document,
    /// Text not otherwise claimed, up to a blank line.
    Paragraph,
    /// A pattern within text.  It must begin with a literal.  If the processor's body is
    /// markup, the body comes straight after that literal and is closed by the next one;
    /// everything else in a pattern is read as it is written, without markup.
    Text(Pattern),
    /// A pattern which is a whole line.  A body, if there is one, is the rest of the line.
    Line(Pattern),
    /// Lines between a line beginning with at least `min` of `symbol` and a line of nothing
    /// but at least as many.  Anything after the opening run is passed as a parameter.
    Fence { symbol: char, min: usize },
    /// Lines beginning `marker) `, each of which is a block of the processor named `item`,
    /// passed its marker.
    List { item: &'static str },
}

impl Sugar {
    /// A pattern within text.
    pub fn text(parts: impl Into<Vec<Part>>) -> Self {
        Sugar::Text(Pattern {
            parts: parts.into(),
            flanking: false,
        })
    }

    /// A pattern which is a whole line.
    pub fn line(parts: impl Into<Vec<Part>>) -> Self {
        Sugar::Line(Pattern {
            parts: parts.into(),
            flanking: false,
        })
    }

    /// A symbol written either side of the body, which only counts where a word could begin
    /// and end.  Every block written this way has the given parameters.
    pub fn delimiter(
        symbol: &'static str,
        params: impl IntoIterator<Item = Param<'static>>,
    ) -> Self {
        let mut parts = vec![Part::Lit(symbol)];
        parts.extend(params.into_iter().map(Part::Given));
        parts.extend([Part::Body, Part::Lit(symbol)]);
        Sugar::Text(Pattern {
            parts,
            flanking: true,
        })
    }
}

pub type HtmlFn = Box<dyn Fn(&Tag, &Context) -> Result<Handling, String> + Send + Sync>;

/// Turns the events of one whole block, from its `Start` to its `End`, into the events which
/// replace it.
pub type RewriteFn = Box<dyn for<'a> Fn(Vec<Event<'a>>, &Language) -> Vec<Event<'a>> + Send + Sync>;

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
    /// What its blocks are to MarkDown, for blocks which begin with given parameters.
    markdown: Vec<(Vec<Param<'static>>, Role)>,
    takes_literals: bool,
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
            markdown: Vec::new(),
            takes_literals: false,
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
        self.signature
            .get_or_insert_with(Signature::default)
            .required = required.into();
        self
    }

    /// Parameters a block may have after its required ones.
    pub fn optional_params(mut self, optional: impl Into<Vec<ParamKind>>) -> Self {
        self.signature
            .get_or_insert_with(Signature::default)
            .optional = optional.into();
        self
    }

    /// A parameter a block may be given by name, written `name=value` after the others.
    pub fn named_param(mut self, name: &'static str, kind: ParamKind) -> Self {
        self.signature
            .get_or_insert_with(Signature::default)
            .named
            .push((name, kind));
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

    /// Take the text of a literal which names this processor, as its body.  With this, text
    /// written `` `[name] like this` `` or in a literal block named for the processor is a
    /// block of the processor instead of a literal.
    pub fn takes_literals(mut self) -> Self {
        self.takes_literals = true;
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
        F: for<'a> Fn(Vec<Event<'a>>, &Language) -> Vec<Event<'a>> + Send + Sync + 'static,
    {
        self.rewrite = Some(Box::new(rewrite));
        self
    }

    /// Say what this processor's blocks are to MarkDown, which is how they are written as
    /// MarkDown and what MarkDown is read as.
    pub fn markdown(self, role: Role) -> Self {
        self.markdown_with([], role)
    }

    /// The same, for blocks whose parameters begin with these.  MarkDown read as this role is
    /// given them.
    pub fn markdown_with(
        mut self,
        params: impl IntoIterator<Item = Param<'static>>,
        role: Role,
    ) -> Self {
        self.markdown.push((params.into_iter().collect(), role));
        // The most particular first.
        self.markdown
            .sort_by_key(|(params, _)| std::cmp::Reverse(params.len()));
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

    pub fn is_given_literals(&self) -> bool {
        self.takes_literals
    }

    pub fn rewrite_fn(&self) -> Option<&RewriteFn> {
        self.rewrite.as_ref()
    }

    pub fn html_fn(&self) -> Option<&HtmlFn> {
        self.html.as_ref()
    }
}

/// A named group of processors, and the passes they need over a whole document.
pub struct Module {
    pub name: String,
    pub processors: Vec<Processor>,
    pub passes: Vec<PassFactory>,
}

impl Module {
    pub fn new(name: &str) -> Self {
        Module {
            name: name.to_string(),
            processors: Vec::new(),
            passes: Vec::new(),
        }
    }

    /// Run a pass over every document, after rewrites and before the check.  `make` is called
    /// for each document, so that a pass starts each one knowing nothing.
    pub fn pass<P: Pass + 'static>(mut self, make: impl Fn() -> P + Send + Sync + 'static) -> Self {
        self.passes.push(Box::new(move || Box::new(make())));
        self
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
    /// A shorthand which cannot be read: the processor, and what is wrong with it.
    BadShorthand(String, String),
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
            LanguageError::BadShorthand(processor, why) => {
                write!(f, "a shorthand for `{processor}` cannot be used: {why}")
            }
            LanguageError::NoDocument => {
                f.write_str("exactly one processor must stand for the whole document")
            }
        }
    }
}

impl std::error::Error for LanguageError {}

/// A shorthand within text, as the parser and the printer use it.
pub struct TextRule {
    pub processor: String,
    /// The literal it begins with.
    pub open: &'static str,
    /// The literal which ends its body, when its body is markup.
    pub close: Option<&'static str>,
    /// What follows `close`, or `open` when there is no `close`.  None of it is markup.
    pub rest: Vec<Part>,
    /// The whole pattern.
    pub parts: Vec<Part>,
    pub flanking: bool,
}

/// A shorthand which is a whole line.
pub struct LineRule {
    pub processor: String,
    pub parts: Vec<Part>,
    /// Whether the body is taken as it is written.
    pub raw: bool,
}

/// A line read as a shorthand.
pub struct LineMatch<'a> {
    pub rule: &'a LineRule,
    pub params: Vec<Param<'a>>,
    /// The part of the line which is the body, if the shorthand has one.
    pub body: Option<&'a str>,
}

/// The literal which ends whatever is being read at a part of a pattern.
pub(crate) fn literal_after(parts: &[Part]) -> Option<&'static str> {
    parts.iter().find_map(|part| match part {
        Part::Lit(literal) => Some(*literal),
        _ => None,
    })
}

/// A quick hash for names.  Every block looks its processor up, more than once, and names are
/// short and come from the language's author, so there is nothing to defend against.
#[derive(Default, Clone, Copy)]
pub struct NameHasher(u64);

impl std::hash::Hasher for NameHasher {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

type ByName<T> = HashMap<String, T, std::hash::BuildHasherDefault<NameHasher>>;

/// A set of modules, and the shorthand they add up to.
pub struct Language {
    processors: ByName<Processor>,
    document: String,
    paragraph: Option<String>,
    text_rules: Vec<TextRule>,
    line_rules: Vec<LineRule>,
    /// The text rules which open with a literal beginning with each byte, longest first.
    openers: Vec<Vec<usize>>,
    /// The literals which close a body, by the byte they begin with, longest first.
    closers: Vec<Vec<&'static str>>,
    fences: Vec<(char, usize, String)>,
    list: Option<(String, &'static str)>,
    /// The first processor to say it is each thing to MarkDown.
    markdown_roles: HashMap<Role, (String, Vec<Param<'static>>)>,
    passes: Vec<PassFactory>,
}

fn only<T>(slot: &mut Option<T>, value: T, what: &str) -> Result<(), LanguageError> {
    match slot.replace(value) {
        Some(_) => Err(LanguageError::SugarConflict(what.to_string())),
        None => Ok(()),
    }
}

/// Check a literal which begins or ends a shorthand within text.
fn check_literal(literal: &str) -> Result<(), String> {
    let first = literal.chars().next();
    if !first.is_some_and(|c| c.is_ascii_punctuation() && !"\\%{}".contains(c)) {
        return Err(format!(
            "`{literal}` must begin with a symbol other than \\, %, {{ or }}"
        ));
    }
    if literal.contains(['\\', '\n']) {
        return Err(format!(
            "`{literal}` may not hold a backslash or a line ending"
        ));
    }
    Ok(())
}

/// Check the parts of a pattern which are read without markup: each parameter and body must be
/// followed by a literal, which is how its end is found.
fn check_rest(rest: &[Part], body_allowed: bool) -> Result<(), String> {
    let mut bodies = 0;
    for (index, part) in rest.iter().enumerate() {
        match part {
            Part::Lit(literal) if literal.is_empty() || literal.contains(['\\', '\n']) => {
                return Err(format!("the literal `{literal}` cannot be used"));
            }
            Part::Count { .. } => return Err("a count may only be used in a line".to_string()),
            Part::Body if !body_allowed => {
                return Err(
                    "a body which is markup must come straight after the opening literal"
                        .to_string(),
                );
            }
            Part::Body | Part::Param(_) => {
                bodies += usize::from(*part == Part::Body);
                if literal_after(&rest[index + 1..]).is_none() {
                    return Err("a parameter or body must be followed by a literal".to_string());
                }
                let next = rest[index + 1..]
                    .iter()
                    .find(|p| !matches!(p, Part::Given(_)));
                if !matches!(next, Some(Part::Lit(_))) {
                    return Err("a parameter or body must be followed by a literal".to_string());
                }
            }
            Part::Lit(_) | Part::Given(_) => {}
        }
    }
    if bodies > 1 {
        return Err("there may be only one body".to_string());
    }
    Ok(())
}

impl Language {
    pub fn new(modules: impl IntoIterator<Item = Module>) -> Result<Self, LanguageError> {
        let mut language = Language {
            processors: ByName::default(),
            document: String::new(),
            paragraph: None,
            text_rules: Vec::new(),
            line_rules: Vec::new(),
            openers: vec![Vec::new(); 256],
            closers: vec![Vec::new(); 256],
            fences: Vec::new(),
            list: None,
            markdown_roles: HashMap::new(),
            passes: Vec::new(),
        };
        let mut documents = 0;
        let mut processors = Vec::new();
        for module in modules {
            processors.extend(module.processors);
            language.passes.extend(module.passes);
        }
        for processor in processors {
            let name = processor.name.clone();
            let bad = |why: String| LanguageError::BadShorthand(name.clone(), why);
            for sugar in &processor.sugar {
                match sugar {
                    Sugar::Document => {
                        documents += 1;
                        language.document = name.clone();
                    }
                    Sugar::Paragraph => only(&mut language.paragraph, name.clone(), "paragraphs")?,
                    Sugar::Text(pattern) => {
                        let rule = text_rule(&processor, pattern).map_err(bad)?;
                        let same = |other: &TextRule| {
                            other.open == rule.open
                                && other.close == rule.close
                                && other.rest == rule.rest
                        };
                        if language.text_rules.iter().any(same) {
                            let what = match rule.close {
                                Some(close) => format!("the shorthand `{}`...`{close}`", rule.open),
                                None => format!("the shorthand `{}`", rule.open),
                            };
                            return Err(LanguageError::SugarConflict(what));
                        }
                        language.text_rules.push(rule);
                    }
                    Sugar::Line(pattern) => {
                        let rule = line_rule(&processor, pattern).map_err(bad)?;
                        if language
                            .line_rules
                            .iter()
                            .any(|other| other.parts == rule.parts)
                        {
                            return Err(LanguageError::SugarConflict(
                                "a line shorthand".to_string(),
                            ));
                        }
                        language.line_rules.push(rule);
                    }
                    Sugar::Fence { symbol, min } => {
                        if !symbol.is_ascii_punctuation() || *min == 0 {
                            return Err(bad(format!("`{symbol}` cannot be a fence")));
                        }
                        if language.fences.iter().any(|(other, ..)| other == symbol) {
                            return Err(LanguageError::SugarConflict(format!(
                                "fences of `{symbol}`"
                            )));
                        }
                        language.fences.push((*symbol, *min, name.clone()));
                    }
                    Sugar::List { item } => {
                        only(&mut language.list, (name.clone(), *item), "lists")?;
                    }
                }
            }
            for (params, role) in &processor.markdown {
                language
                    .markdown_roles
                    .entry(*role)
                    .or_insert_with(|| (name.clone(), params.clone()));
            }
            if language
                .processors
                .insert(name.clone(), processor)
                .is_some()
            {
                return Err(LanguageError::DuplicateProcessor(name));
            }
        }
        if documents != 1 {
            return Err(LanguageError::NoDocument);
        }
        for (index, rule) in language.text_rules.iter().enumerate() {
            language.openers[rule.open.as_bytes()[0] as usize].push(index);
            if let Some(close) = rule.close {
                let closers = &mut language.closers[close.as_bytes()[0] as usize];
                if !closers.contains(&close) {
                    closers.push(close);
                }
            }
        }
        let rules = &language.text_rules;
        for openers in &mut language.openers {
            openers.sort_by_key(|&index| std::cmp::Reverse(rules[index].open.len()));
        }
        for closers in &mut language.closers {
            closers.sort_by_key(|close| std::cmp::Reverse(close.len()));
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
    ) -> Checked<'a, Passed<'a, Rewritten<'a, Parser<'a>>>> {
        self.process(Parser::new(src, self, diagnostics), diagnostics)
    }

    /// Run events through this language's passes: its processors' rewrites, its modules'
    /// passes, then a check which reports uses of processors the language does not allow.
    pub fn process<'a, I>(
        &'a self,
        events: I,
        diagnostics: &'a Diagnostics,
    ) -> Checked<'a, Passed<'a, Rewritten<'a, I>>>
    where
        I: Iterator<Item = Event<'a>>,
    {
        Checked::new(
            Passed::new(Rewritten::new(events, self), self),
            self,
            diagnostics,
        )
    }

    pub(crate) fn passes(&self) -> &[PassFactory] {
        &self.passes
    }

    pub fn get(&self, name: &str) -> Option<&Processor> {
        self.processors.get(name)
    }

    /// What a block is to MarkDown, if it is anything.
    pub fn markdown_role(&self, tag: &Tag) -> Option<Role> {
        let roles = &self.get(&tag.processor)?.markdown;
        let found = roles
            .iter()
            .find(|(params, _)| tag.params.starts_with(params));
        found.map(|(_, role)| *role)
    }

    /// The processor which is something to MarkDown, and the parameters which make it so.
    pub fn markdown_processor(&self, role: Role) -> Option<(&str, &[Param<'static>])> {
        self.markdown_roles
            .get(&role)
            .map(|(name, params)| (name.as_str(), params.as_slice()))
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

    /// Every shorthand within text.
    pub fn text_rules(&self) -> &[TextRule] {
        &self.text_rules
    }

    /// Every shorthand which is a whole line, in the order they are tried.
    pub fn line_rules(&self) -> &[LineRule] {
        &self.line_rules
    }

    /// The shorthands within text which open with a literal beginning with this byte, the
    /// longest literal first.
    pub fn openers(&self, byte: u8) -> impl Iterator<Item = &TextRule> {
        self.openers[byte as usize]
            .iter()
            .map(|&index| &self.text_rules[index])
    }

    /// The literals beginning with this byte which close a body, longest first.
    pub fn closers(&self, byte: u8) -> &[&'static str] {
        &self.closers[byte as usize]
    }

    /// The shorthand whose body is opened and closed by these literals.
    pub fn wrapping(&self, open: &str, close: &str) -> Option<&TextRule> {
        // The literals are nearly always the very ones in the rules, which is quick to see.
        let same = |a: &str, b: &str| std::ptr::eq(a, b) || a == b;
        self.text_rules
            .iter()
            .find(|rule| same(rule.open, open) && rule.close.is_some_and(|c| same(c, close)))
    }

    /// Read a line as a shorthand, if it is one.
    pub fn match_line<'a>(&'a self, line: &'a str) -> Option<LineMatch<'a>> {
        self.line_rules
            .iter()
            .find_map(|rule| match_line(rule, line))
    }

    /// The fences there are: the symbol, how many of it open one, and the processor.
    pub fn fences(&self) -> impl Iterator<Item = (char, usize, &str)> {
        self.fences
            .iter()
            .map(|(symbol, min, name)| (*symbol, *min, name.as_str()))
    }

    /// The list processor and its item processor.
    pub fn list(&self) -> Option<(&str, &'static str)> {
        self.list
            .as_ref()
            .map(|(name, item)| (name.as_str(), *item))
    }

    /// Whether a byte can mean something within text.
    pub fn is_special(&self, byte: u8) -> bool {
        matches!(byte, b'\\' | b'%' | b'{' | b'}')
            || !self.openers[byte as usize].is_empty()
            || !self.closers[byte as usize].is_empty()
    }
}

fn text_rule(processor: &Processor, pattern: &Pattern) -> Result<TextRule, String> {
    if processor.body == Body::Blocks {
        return Err("a processor which holds blocks cannot be written within text".to_string());
    }
    let parts = &pattern.parts;
    let is_given = |part: &Part| matches!(part, Part::Given(_));
    let first = parts.iter().position(|part| !is_given(part));
    let Some((at, Part::Lit(open))) = first.map(|at| (at, &parts[at])) else {
        return Err("it must begin with a literal".to_string());
    };
    check_literal(open)?;
    let after = &parts[at + 1..];
    let body_at = after.iter().position(|part| !is_given(part));
    let markup_body =
        processor.body == Body::Markup && matches!(body_at.map(|i| &after[i]), Some(Part::Body));
    let (close, rest) = if markup_body {
        let after_body = &after[body_at.unwrap() + 1..];
        let close_at = after_body.iter().position(|part| !is_given(part));
        let Some((at, Part::Lit(close))) = close_at.map(|at| (at, &after_body[at])) else {
            return Err("a body must be followed by a literal which closes it".to_string());
        };
        check_literal(close)?;
        (Some(*close), after_body[at + 1..].to_vec())
    } else {
        (None, after.to_vec())
    };
    check_rest(&rest, close.is_none() && processor.body == Body::Raw)?;
    Ok(TextRule {
        processor: processor.name.clone(),
        open,
        close,
        rest,
        parts: parts.clone(),
        flanking: pattern.flanking,
    })
}

fn line_rule(processor: &Processor, pattern: &Pattern) -> Result<LineRule, String> {
    if processor.body == Body::Blocks {
        return Err("a processor which holds blocks cannot be written as a line".to_string());
    }
    let parts = &pattern.parts;
    let first = parts.iter().find(|part| !matches!(part, Part::Given(_)));
    if !matches!(first, Some(Part::Lit(_) | Part::Count { .. })) {
        return Err("a line must begin with a literal or a count".to_string());
    }
    for (index, part) in parts.iter().enumerate() {
        let after = &parts[index + 1..];
        let last = after.iter().all(|part| matches!(part, Part::Given(_)));
        match part {
            Part::Lit(literal) if literal.is_empty() || literal.contains('\n') => {
                return Err(format!("the literal `{literal}` cannot be used"));
            }
            Part::Count { symbol, max } if !symbol.is_ascii_punctuation() || *max == 0 => {
                return Err(format!("`{symbol}` cannot be counted"));
            }
            Part::Body if !last => {
                return Err("a body must be the last thing in a line".to_string())
            }
            Part::Param(_)
                if !last
                    && !matches!(
                        after.iter().find(|p| !matches!(p, Part::Given(_))),
                        Some(Part::Lit(_))
                    ) =>
            {
                return Err("a parameter must be followed by a literal or end the line".to_string());
            }
            _ => {}
        }
    }
    Ok(LineRule {
        processor: processor.name.clone(),
        parts: parts.clone(),
        raw: processor.body == Body::Raw,
    })
}

fn match_line<'a>(rule: &'a LineRule, line: &'a str) -> Option<LineMatch<'a>> {
    let mut at = 0;
    let mut written = Vec::new();
    let mut body = None;
    for (index, part) in rule.parts.iter().enumerate() {
        let rest = &line[at..];
        match part {
            Part::Lit(literal) => at += rest.strip_prefix(literal).map(|_| literal.len())?,
            Part::Count { symbol, max } => {
                let count = rest.chars().take_while(|c| c == symbol).count();
                if count == 0 || count > *max {
                    return None;
                }
                written.push(Param::Int(count as i64));
                at += count * symbol.len_utf8();
            }
            Part::Given(_) => {}
            Part::Param(capture) => {
                let end = literal_after(&rule.parts[index + 1..])
                    .map_or(Some(rest.len()), |l| rest.find(l))?;
                written.push(capture.read(Cow::Borrowed(&rest[..end]))?);
                at += end;
            }
            Part::Body => {
                // A space sets a body apart from what is before it, and is not part of it.
                body = Some(if rule.raw {
                    rest.strip_prefix(' ').unwrap_or(rest)
                } else {
                    rest.trim()
                });
                at = line.len();
            }
        }
    }
    (at == line.len()).then(|| LineMatch {
        rule,
        params: params_of(&rule.parts, written),
        body,
    })
}
