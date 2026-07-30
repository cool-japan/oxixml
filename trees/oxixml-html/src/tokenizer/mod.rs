//! The HTML tokenizer of
//! [HTML § 13.2.5](https://html.spec.whatwg.org/multipage/parsing.html#tokenization).
//!
//! The tokenizer is a pull parser: [`Tokenizer::next_token`] runs the state
//! machine until at least one token is ready and returns it. That shape is what
//! the standard's parser needs, because tree construction feeds information back
//! into tokenization — a `<title>` start tag switches the tokenizer to RCDATA, a
//! `<script>` start tag to script data, and `<![CDATA[` is only recognised while
//! the adjusted current node is a foreign element.
//!
//! # Input preprocessing
//!
//! [`Tokenizer::new`] applies the preprocessing of
//! [HTML § 13.2.3.5](https://html.spec.whatwg.org/multipage/parsing.html#preprocessing-the-input-stream):
//! every `CRLF` pair and every lone `CR` becomes a single `LF`. U+0000 is *not*
//! removed — the standard handles it state by state — and neither are
//! noncharacters, which are only parse errors.
//!
//! # Example
//!
//! ```
//! use oxixml_html::{Token, Tokenizer};
//!
//! let mut tokenizer = Tokenizer::new("<p class=greeting>hi &amp; bye");
//! assert!(matches!(tokenizer.next_token(), Token::StartTag(tag)
//!     if tag.name == "p" && tag.attribute("class") == Some("greeting")));
//! assert_eq!(tokenizer.next_token(), Token::Characters("hi ".into()));
//! assert_eq!(tokenizer.next_token(), Token::Characters("&".into()));
//! assert_eq!(tokenizer.next_token(), Token::Characters(" bye".into()));
//! assert_eq!(tokenizer.next_token(), Token::Eof);
//! ```

mod attribute;
mod charref;
mod comment;
mod data;
mod doctype;
mod pi;
mod script;

use std::collections::VecDeque;

use oxixml_support::pos::TextPosition;

use crate::error::{ParseError, codes};
use crate::token::{Attribute, Doctype, ProcessingInstruction, Tag, Token};

/// Which "content model" the tokenizer is reading.
///
/// The tree construction stage switches the tokenizer between these as it
/// encounters the start tags that change how the following text is read; see
/// the "generic raw text element parsing algorithm" and the "generic RCDATA
/// element parsing algorithm" of
/// [HTML § 13.2.6.2](https://html.spec.whatwg.org/multipage/parsing.html#parsing-elements-that-contain-only-text).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ContentModel {
    /// Ordinary markup: tags, comments and character references are recognised.
    #[default]
    Data,
    /// `<title>`, `<textarea>`: character references are recognised, other
    /// markup is not, and only the matching end tag closes the element.
    Rcdata,
    /// `<style>`, `<xmp>`, `<iframe>`, `<noembed>`, `<noframes>`: neither
    /// character references nor markup are recognised.
    RawText,
    /// `<script>`: like raw text, but with the extra `<!--` / `<script>`
    /// escaping states the standard defines for it.
    ScriptData,
    /// `<plaintext>`: everything to the end of the file is text.
    PlainText,
    /// The interior of a `<![CDATA[…]]>` section, which
    /// [HTML § 13.2.5.69](https://html.spec.whatwg.org/multipage/parsing.html#cdata-section-state)
    /// only reaches while the adjusted current node is a foreign element.
    ///
    /// It is not a content model an element selects; it is exposed so that a
    /// caller resuming a tokenizer *inside* a CDATA section — which is what the
    /// html5lib tokenizer suite's `CDATA section state` initial state does —
    /// can name it.
    CdataSection,
}

/// The tokenizer states of
/// [HTML § 13.2.5](https://html.spec.whatwg.org/multipage/parsing.html#tokenization).
///
/// Kept private: callers steer the tokenizer through
/// [`Tokenizer::set_content_model`] rather than by naming states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Data,
    Rcdata,
    RawText,
    ScriptData,
    PlainText,
    TagOpen,
    EndTagOpen,
    TagName,
    RcdataLessThanSign,
    RcdataEndTagOpen,
    RcdataEndTagName,
    RawTextLessThanSign,
    RawTextEndTagOpen,
    RawTextEndTagName,
    ScriptDataLessThanSign,
    ScriptDataEndTagOpen,
    ScriptDataEndTagName,
    ScriptDataEscapeStart,
    ScriptDataEscapeStartDash,
    ScriptDataEscaped,
    ScriptDataEscapedDash,
    ScriptDataEscapedDashDash,
    ScriptDataEscapedLessThanSign,
    ScriptDataEscapedEndTagOpen,
    ScriptDataEscapedEndTagName,
    ScriptDataDoubleEscapeStart,
    ScriptDataDoubleEscaped,
    ScriptDataDoubleEscapedDash,
    ScriptDataDoubleEscapedDashDash,
    ScriptDataDoubleEscapedLessThanSign,
    ScriptDataDoubleEscapeEnd,
    BeforeAttributeName,
    AttributeName,
    AfterAttributeName,
    BeforeAttributeValue,
    AttributeValueDoubleQuoted,
    AttributeValueSingleQuoted,
    AttributeValueUnquoted,
    AfterAttributeValueQuoted,
    SelfClosingStartTag,
    BogusComment,
    MarkupDeclarationOpen,
    CommentStart,
    CommentStartDash,
    Comment,
    CommentLessThanSign,
    CommentLessThanSignBang,
    CommentLessThanSignBangDash,
    CommentLessThanSignBangDashDash,
    CommentEndDash,
    CommentEnd,
    CommentEndBang,
    Doctype,
    BeforeDoctypeName,
    DoctypeName,
    AfterDoctypeName,
    AfterDoctypePublicKeyword,
    BeforeDoctypePublicIdentifier,
    DoctypePublicIdentifierDoubleQuoted,
    DoctypePublicIdentifierSingleQuoted,
    AfterDoctypePublicIdentifier,
    BetweenDoctypePublicAndSystemIdentifiers,
    AfterDoctypeSystemKeyword,
    BeforeDoctypeSystemIdentifier,
    DoctypeSystemIdentifierDoubleQuoted,
    DoctypeSystemIdentifierSingleQuoted,
    AfterDoctypeSystemIdentifier,
    BogusDoctype,
    CdataSection,
    CdataSectionBracket,
    CdataSectionEnd,
    ProcessingInstructionOpen,
    ProcessingInstructionTarget,
    AfterProcessingInstructionTarget,
    ProcessingInstructionData,
    ProcessingInstructionQuestionable,
    CharacterReference,
    NamedCharacterReference,
    AmbiguousAmpersand,
    NumericCharacterReference,
    HexadecimalCharacterReferenceStart,
    DecimalCharacterReferenceStart,
    HexadecimalCharacterReference,
    DecimalCharacterReference,
    NumericCharacterReferenceEnd,
}

impl State {
    /// The three states in which a character reference is expanded into an
    /// attribute value rather than into character tokens.
    const fn is_attribute_value(self) -> bool {
        matches!(
            self,
            Self::AttributeValueDoubleQuoted
                | Self::AttributeValueSingleQuoted
                | Self::AttributeValueUnquoted
        )
    }
}

/// Whether the tag under construction is a start or an end tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagKind {
    Start,
    End,
}

/// The HTML tokenizer.
///
/// See the [crate documentation](crate) for the overall shape and an example.
#[derive(Debug)]
pub struct Tokenizer<'a> {
    /// The preprocessed input, owned when preprocessing had to rewrite it.
    source: Source<'a>,
    /// The byte offset of the next character to consume.
    pos: usize,
    /// The byte offsets at which each line starts, for position reporting.
    line_starts: Vec<usize>,
    state: State,
    return_state: State,
    queue: VecDeque<Token>,
    tag_kind: TagKind,
    tag: Tag,
    attribute: Option<Attribute>,
    comment: String,
    doctype: Doctype,
    processing_instruction: ProcessingInstruction,
    temp_buffer: String,
    character_reference_code: u32,
    last_start_tag: Option<String>,
    in_foreign_content: bool,
    /// Whether the non-standard `<?…?>` extension is enabled; see
    /// [`Tokenizer::set_processing_instructions`].
    processing_instructions: bool,
    errors: Vec<ParseError>,
    at_eof: bool,
}

/// The preprocessed input: borrowed when newline normalisation was a no-op,
/// which is the common case for documents that use `LF` line breaks.
#[derive(Debug)]
enum Source<'a> {
    Borrowed(&'a str),
    Owned(String),
}

impl Source<'_> {
    fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(text) => text,
            Self::Owned(text) => text.as_str(),
        }
    }
}

/// Normalises `CRLF` and lone `CR` to `LF`, borrowing when there is nothing to
/// do.
fn preprocess(input: &str) -> Source<'_> {
    if !input.contains('\r') {
        return Source::Borrowed(input);
    }
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    Source::Owned(out)
}

fn line_starts_of(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(
        text.bytes()
            .enumerate()
            .filter(|&(_, byte)| byte == b'\n')
            .map(|(index, _)| index + 1),
    );
    starts
}

impl<'a> Tokenizer<'a> {
    /// Creates a tokenizer over `input`, applying the newline preprocessing of
    /// [HTML § 13.2.3.5](https://html.spec.whatwg.org/multipage/parsing.html#preprocessing-the-input-stream).
    #[must_use]
    pub fn new(input: &'a str) -> Self {
        let source = preprocess(input);
        let line_starts = line_starts_of(source.as_str());
        Self {
            source,
            pos: 0,
            line_starts,
            state: State::Data,
            return_state: State::Data,
            queue: VecDeque::new(),
            tag_kind: TagKind::Start,
            tag: Tag::default(),
            attribute: None,
            comment: String::new(),
            doctype: Doctype::default(),
            processing_instruction: ProcessingInstruction::default(),
            temp_buffer: String::new(),
            character_reference_code: 0,
            last_start_tag: None,
            in_foreign_content: false,
            processing_instructions: false,
            errors: Vec::new(),
            at_eof: false,
        }
    }

    /// Switches the tokenizer to a different content model.
    ///
    /// The tree construction stage calls this after emitting the start tag of an
    /// element whose content is not ordinary markup.
    pub fn set_content_model(&mut self, model: ContentModel) {
        self.state = match model {
            ContentModel::Data => State::Data,
            ContentModel::Rcdata => State::Rcdata,
            ContentModel::RawText => State::RawText,
            ContentModel::ScriptData => State::ScriptData,
            ContentModel::PlainText => State::PlainText,
            ContentModel::CdataSection => State::CdataSection,
        };
    }

    /// Enables this crate's non-standard `<?…?>` processing instruction
    /// extension, which is **off** by default.
    ///
    /// [HTML § 13.2.5.6](https://html.spec.whatwg.org/multipage/parsing.html#tag-open-state)
    /// makes `<?` an `unexpected-question-mark-instead-of-tag-name` parse error
    /// that is reconsumed in the bogus comment state, so `<?php ?>` in an HTML
    /// document is a comment whose data is `?php ?`. That is what this
    /// tokenizer does by default, and what the html5lib tokenizer and tree
    /// construction suites assert.
    ///
    /// Turning the extension on instead tokenizes a restricted XML-style
    /// processing instruction — the target must match `[A-Za-z_][A-Za-z0-9_-]*`
    /// and must be neither `xml` nor `xml-stylesheet` — so that a template
    /// pipeline that round-trips `<?php … ?>` through this parser keeps it as a
    /// [`Token::ProcessingInstruction`] rather than flattening it to a comment.
    /// Anything the restrictions reject falls back to the bogus comment state
    /// with the leading `?` restored, exactly as the standard would have done.
    pub const fn set_processing_instructions(&mut self, enabled: bool) {
        self.processing_instructions = enabled;
    }

    /// Sets the name of the "most recently emitted start tag", which is what
    /// decides whether an end tag inside RCDATA, RAWTEXT or script data closes
    /// the element or is just text.
    ///
    /// The tokenizer maintains this itself while it runs; a caller only needs
    /// it when starting a tokenizer *in* one of those content models, as the
    /// fragment parsing algorithm does.
    pub fn set_last_start_tag(&mut self, name: &str) {
        self.last_start_tag = Some(name.to_owned());
    }

    /// Tells the tokenizer whether the adjusted current node is a foreign
    /// (MathML or SVG) element, which is the only situation in which
    /// `<![CDATA[` starts a CDATA section rather than a bogus comment.
    pub const fn set_in_foreign_content(&mut self, foreign: bool) {
        self.in_foreign_content = foreign;
    }

    /// The parse errors recorded so far.
    #[must_use]
    pub fn errors(&self) -> &[ParseError] {
        &self.errors
    }

    /// Takes ownership of the parse errors recorded so far, leaving the
    /// tokenizer's list empty.
    #[must_use]
    pub fn take_errors(&mut self) -> Vec<ParseError> {
        std::mem::take(&mut self.errors)
    }

    /// The current position in the preprocessed input stream.
    #[must_use]
    pub fn position(&self) -> TextPosition {
        self.position_at(self.pos)
    }

    /// Runs the state machine until a token is ready, and returns it.
    ///
    /// Once [`Token::Eof`] has been returned every further call returns
    /// [`Token::Eof`] again.
    pub fn next_token(&mut self) -> Token {
        loop {
            if let Some(token) = self.queue.pop_front() {
                return token;
            }
            if self.at_eof {
                return Token::Eof;
            }
            self.step();
        }
    }

    // ------------------------------------------------------------- internals

    /// The whole preprocessed input.
    fn input(&self) -> &str {
        self.source.as_str()
    }

    /// The not-yet-consumed part of the input.
    fn rest(&self) -> &str {
        &self.input()[self.pos..]
    }

    fn position_at(&self, offset: usize) -> TextPosition {
        let line_index = self.line_starts.partition_point(|&start| start <= offset) - 1;
        let line_start = self.line_starts[line_index];
        // `TextPosition` is 0-based (see `oxixml_support::pos`); the 1-based rendering is applied
        // by `Display` alone.
        let column = self.input()[line_start..offset].chars().count();
        TextPosition {
            line: line_index as u64,
            column: column as u64,
            offset: offset as u64,
        }
    }

    fn error(&mut self, code: &'static str) {
        let position = self.position();
        self.errors.push(ParseError::new(position, code));
    }

    /// Consumes and returns the next input character, or `None` at end of file.
    fn consume(&mut self) -> Option<char> {
        let ch = self.rest().chars().next()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    /// Puts back the character most recently returned by [`Self::consume`].
    fn unconsume(&mut self, ch: char) {
        self.pos -= ch.len_utf8();
    }

    /// Consumes the longest run of characters that contains none of `stops`.
    fn take_run(&mut self, stops: &[char]) -> Option<String> {
        let rest = self.rest();
        let end = rest
            .find(|ch: char| stops.contains(&ch))
            .unwrap_or(rest.len());
        if end == 0 {
            return None;
        }
        let run = rest[..end].to_owned();
        self.pos += end;
        Some(run)
    }

    /// Consumes `text` if the input continues with it, matching ASCII
    /// case-insensitively when `ignore_case` is set.
    fn consume_if_match(&mut self, text: &str, ignore_case: bool) -> bool {
        let rest = self.rest();
        let matched = if ignore_case {
            rest.len() >= text.len()
                && rest.is_char_boundary(text.len())
                && rest[..text.len()].eq_ignore_ascii_case(text)
        } else {
            rest.starts_with(text)
        };
        if matched {
            self.pos += text.len();
        }
        matched
    }

    fn emit(&mut self, token: Token) {
        if let Token::StartTag(tag) = &token {
            self.last_start_tag = Some(tag.name.clone());
        }
        self.queue.push_back(token);
    }

    /// Emits a character token, merging it into the previous one when the
    /// previous queued token is also a character token.
    fn emit_char(&mut self, ch: char) {
        match self.queue.back_mut() {
            Some(Token::Characters(text)) => text.push(ch),
            _ => self.queue.push_back(Token::Characters(ch.to_string())),
        }
    }

    fn emit_str(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.queue.back_mut() {
            Some(Token::Characters(buffer)) => buffer.push_str(text),
            _ => self.queue.push_back(Token::Characters(text.to_owned())),
        }
    }

    fn emit_eof(&mut self) {
        self.at_eof = true;
        self.queue.push_back(Token::Eof);
    }

    // ------------------------------------------------------------------ tags

    fn start_tag(&mut self, kind: TagKind, first: char) {
        self.tag_kind = kind;
        self.tag = Tag::default();
        self.tag.name.push(first);
        self.attribute = None;
    }

    /// Finishes the attribute under construction, dropping it when its name
    /// duplicates one already on the tag.
    fn finish_attribute(&mut self) {
        if let Some(attribute) = self.attribute.take() {
            if self.tag.has_attribute(&attribute.name) {
                self.error(codes::DUPLICATE_ATTRIBUTE);
            } else {
                self.tag.attributes.push(attribute);
            }
        }
    }

    fn attribute_value_mut(&mut self) -> &mut String {
        &mut self.attribute.get_or_insert_with(Attribute::default).value
    }

    fn emit_current_tag(&mut self) {
        self.finish_attribute();
        let tag = std::mem::take(&mut self.tag);
        match self.tag_kind {
            TagKind::Start => self.emit(Token::StartTag(tag)),
            TagKind::End => {
                if !tag.attributes.is_empty() {
                    self.error(codes::END_TAG_WITH_ATTRIBUTES);
                }
                if tag.self_closing {
                    self.error(codes::END_TAG_WITH_TRAILING_SOLIDUS);
                }
                self.emit(Token::EndTag(tag));
            }
        }
    }

    /// The "appropriate end tag token" test: an end tag whose name matches the
    /// most recently emitted start tag.
    fn is_appropriate_end_tag(&self) -> bool {
        self.tag_kind == TagKind::End
            && self
                .last_start_tag
                .as_ref()
                .is_some_and(|name| *name == self.tag.name)
    }

    fn emit_comment(&mut self) {
        let data = std::mem::take(&mut self.comment);
        self.emit(Token::Comment(data));
    }

    fn emit_processing_instruction(&mut self) {
        let pi = std::mem::take(&mut self.processing_instruction);
        self.emit(Token::ProcessingInstruction(pi));
    }

    /// "Convert the temporary buffer to a comment": a processing instruction
    /// with an invalid target becomes a bogus comment whose data is `?`
    /// followed by whatever had been consumed as the target.
    fn temp_buffer_to_comment(&mut self) {
        self.comment.clear();
        self.comment.push('?');
        let buffer = std::mem::take(&mut self.temp_buffer);
        self.comment.push_str(&buffer);
    }

    fn emit_doctype(&mut self) {
        let doctype = std::mem::take(&mut self.doctype);
        self.emit(Token::Doctype(doctype));
    }

    /// Runs exactly one state handler.
    fn step(&mut self) {
        match self.state {
            State::Data
            | State::Rcdata
            | State::RawText
            | State::ScriptData
            | State::PlainText
            | State::TagOpen
            | State::EndTagOpen
            | State::TagName
            | State::RcdataLessThanSign
            | State::RcdataEndTagOpen
            | State::RcdataEndTagName
            | State::RawTextLessThanSign
            | State::RawTextEndTagOpen
            | State::RawTextEndTagName
            | State::ScriptDataLessThanSign
            | State::ScriptDataEndTagOpen
            | State::ScriptDataEndTagName => self.step_data(),
            State::ScriptDataEscapeStart
            | State::ScriptDataEscapeStartDash
            | State::ScriptDataEscaped
            | State::ScriptDataEscapedDash
            | State::ScriptDataEscapedDashDash
            | State::ScriptDataEscapedLessThanSign
            | State::ScriptDataEscapedEndTagOpen
            | State::ScriptDataEscapedEndTagName
            | State::ScriptDataDoubleEscapeStart
            | State::ScriptDataDoubleEscaped
            | State::ScriptDataDoubleEscapedDash
            | State::ScriptDataDoubleEscapedDashDash
            | State::ScriptDataDoubleEscapedLessThanSign
            | State::ScriptDataDoubleEscapeEnd => self.step_script(),
            State::BeforeAttributeName
            | State::AttributeName
            | State::AfterAttributeName
            | State::BeforeAttributeValue
            | State::AttributeValueDoubleQuoted
            | State::AttributeValueSingleQuoted
            | State::AttributeValueUnquoted
            | State::AfterAttributeValueQuoted
            | State::SelfClosingStartTag => self.step_attribute(),
            State::BogusComment
            | State::MarkupDeclarationOpen
            | State::CommentStart
            | State::CommentStartDash
            | State::Comment
            | State::CommentLessThanSign
            | State::CommentLessThanSignBang
            | State::CommentLessThanSignBangDash
            | State::CommentLessThanSignBangDashDash
            | State::CommentEndDash
            | State::CommentEnd
            | State::CommentEndBang
            | State::CdataSection
            | State::CdataSectionBracket
            | State::CdataSectionEnd => self.step_comment(),
            State::ProcessingInstructionOpen
            | State::ProcessingInstructionTarget
            | State::AfterProcessingInstructionTarget
            | State::ProcessingInstructionData
            | State::ProcessingInstructionQuestionable => self.step_processing_instruction(),
            State::Doctype
            | State::BeforeDoctypeName
            | State::DoctypeName
            | State::AfterDoctypeName
            | State::AfterDoctypePublicKeyword
            | State::BeforeDoctypePublicIdentifier
            | State::DoctypePublicIdentifierDoubleQuoted
            | State::DoctypePublicIdentifierSingleQuoted
            | State::AfterDoctypePublicIdentifier
            | State::BetweenDoctypePublicAndSystemIdentifiers
            | State::AfterDoctypeSystemKeyword
            | State::BeforeDoctypeSystemIdentifier
            | State::DoctypeSystemIdentifierDoubleQuoted
            | State::DoctypeSystemIdentifierSingleQuoted
            | State::AfterDoctypeSystemIdentifier
            | State::BogusDoctype => self.step_doctype(),
            State::CharacterReference
            | State::NamedCharacterReference
            | State::AmbiguousAmpersand
            | State::NumericCharacterReference
            | State::HexadecimalCharacterReferenceStart
            | State::DecimalCharacterReferenceStart
            | State::HexadecimalCharacterReference
            | State::DecimalCharacterReference
            | State::NumericCharacterReferenceEnd => self.step_charref(),
        }
    }
}

/// The white space characters the tokenizer treats as such: tab, line feed,
/// form feed and space.
pub(crate) const fn is_html_whitespace(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\u{c}' | ' ')
}

#[cfg(test)]
mod tests {
    use super::{ContentModel, Tokenizer};
    use crate::token::Token;

    fn tokens(input: &str) -> Vec<Token> {
        let mut tokenizer = Tokenizer::new(input);
        let mut out = Vec::new();
        loop {
            let token = tokenizer.next_token();
            let stop = token == Token::Eof;
            out.push(token);
            if stop {
                return out;
            }
        }
    }

    #[test]
    fn newlines_are_normalised() {
        let collected = tokens("a\r\nb\rc");
        assert_eq!(collected[0], Token::Characters("a\nb\nc".into()));
    }

    #[test]
    fn plain_text_swallows_everything() {
        let mut tokenizer = Tokenizer::new("<a>&amp;");
        tokenizer.set_content_model(ContentModel::PlainText);
        assert_eq!(tokenizer.next_token(), Token::Characters("<a>&amp;".into()));
        assert_eq!(tokenizer.next_token(), Token::Eof);
    }

    #[test]
    fn positions_track_lines() {
        let mut tokenizer = Tokenizer::new("a\nb");
        let _ = tokenizer.next_token();
        // 0-based: the second line is line 1.
        assert_eq!(tokenizer.position().line, 1);
    }
}
