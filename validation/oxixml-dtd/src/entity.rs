//! General-entity expansion and attribute-value normalization.
//!
//! Both operations follow the references in entity replacement text, however
//! deep they nest, and both are therefore charged against an [`ExpansionLimits`](crate::ExpansionLimits)
//! [`Budget`]: this is where an expansion bomb is stopped.
//!
//! # Examples
//!
//! ```
//! use oxixml_dtd::{DtdParser, ExpansionLimits};
//!
//! let dtd = DtdParser::new().parse_internal_subset(
//!     r#"<!ENTITY inner "world"><!ENTITY outer "hello &inner;">"#,
//! )?;
//!
//! let mut budget = ExpansionLimits::default().budget();
//! assert_eq!(dtd.expand_general_entity("outer", &mut budget)?, "hello world");
//! # Ok::<(), oxixml_dtd::DtdError>(())
//! ```

use oxixml_qname::is_name;
use oxixml_xml::XmlVersion;

use crate::error::{DtdError, DtdErrorKind};
use crate::limits::Budget;
use crate::model::{Dtd, EntityDefinition};
use crate::names::is_xml11;
use crate::open_entities::OpenEntities;

/// Resolves the body of a character reference — the text between `&#` and `;`.
///
/// Accepts `123` (decimal) and `x1F` (hexadecimal), and rejects anything that
/// is not a legal XML `Char`.
///
/// # Examples
///
/// ```
/// use oxixml_dtd::entity::resolve_char_ref;
///
/// assert_eq!(resolve_char_ref("65"), Some('A'));
/// assert_eq!(resolve_char_ref("x1F6A2"), Some('\u{1F6A2}'));
/// assert_eq!(resolve_char_ref("0"), None); // NUL is not a Char
/// assert_eq!(resolve_char_ref("xZZ"), None);
/// ```
#[must_use]
pub fn resolve_char_ref(body: &str) -> Option<char> {
    match body.strip_prefix('X') {
        Some(hex) => resolve_digits(hex, 16, XmlVersion::Implicit1_0),
        None => resolve_char_ref_in(body, XmlVersion::Implicit1_0),
    }
}

/// [`resolve_char_ref`], for a document of `version`: XML 1.1 lets a character reference stand
/// for every character but U+0000, U+FFFE and U+FFFF (XML 1.1 §2.2 `[2]`). `CharRef` (§4.1
/// `[66]`) has no upper-case `X`, which that function takes too.
pub(crate) fn resolve_char_ref_in(body: &str, version: XmlVersion) -> Option<char> {
    match body.strip_prefix('x') {
        Some(hex) => resolve_digits(hex, 16, version),
        None => resolve_digits(body, 10, version),
    }
}

/// The `Char` of `version` that `digits` are the number of.
fn resolve_digits(digits: &str, radix: u32, version: XmlVersion) -> Option<char> {
    // `from_str_radix` takes a sign, too, and refuses no digit at all.
    if !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let c = char::from_u32(u32::from_str_radix(digits, radix).ok()?)?;
    let is_char = is_xml_char(c) || (is_xml11(version) && matches!(c, '\u{1}'..='\u{1F}'));
    is_char.then_some(c)
}

/// The character that `body`, what a reference has between `&` and `;`, refers to by number, or
/// `None` for the name of an entity.
///
/// # Errors
///
/// What is wrong with a reference that matches neither `CharRef` nor `EntityRef` (XML 1.0 §4.1
/// `[66]`, `[68]`).
fn check_reference(body: &str, version: XmlVersion) -> Result<Option<char>, DtdErrorKind> {
    if let Some(number) = body.strip_prefix('#') {
        return resolve_char_ref_in(number, version)
            .map(Some)
            .ok_or_else(|| DtdErrorKind::InvalidCharRef(number.to_owned()));
    }
    if is_name(body) {
        Ok(None)
    } else {
        Err(no_reference())
    }
}

/// A `&` that does not begin a reference.
fn no_reference() -> DtdErrorKind {
    DtdErrorKind::Unexpected {
        expected: "an entity or character reference".to_owned(),
        found: "`&`".to_owned(),
    }
}

/// The names of the entities `value`, an attribute value without its quotes, refers to, but for
/// the predefined ones.
///
/// # Errors
///
/// What is wrong with the first `&` that begins no reference.
pub(crate) fn entities_referred_to(
    value: &str,
    version: XmlVersion,
) -> Result<Vec<&str>, DtdErrorKind> {
    let mut names = Vec::new();
    let mut rest = value;
    while let Some((_, after)) = rest.split_once('&') {
        let (body, after) = after.split_once(';').ok_or_else(no_reference)?;
        if check_reference(body, version)?.is_none() && builtin_entity(body).is_none() {
            names.push(body);
        }
        rest = after;
    }
    Ok(names)
}

/// The five entities every conforming XML processor recognizes without a
/// declaration (XML 1.0 §4.6).
#[must_use]
pub fn builtin_entity(name: &str) -> Option<&'static str> {
    match name {
        "amp" => Some("&"),
        "lt" => Some("<"),
        "gt" => Some(">"),
        "apos" => Some("'"),
        "quot" => Some("\""),
        _ => None,
    }
}

/// The XML 1.0 `Char` production `[2]`, minus the surrogates that a Rust
/// [`char`] cannot represent anyway.
#[must_use]
fn is_xml_char(c: char) -> bool {
    matches!(c,
        '\u{9}' | '\u{A}' | '\u{D}'
        | '\u{20}'..='\u{D7FF}'
        | '\u{E000}'..='\u{FFFD}'
        | '\u{10000}'..='\u{10FFFF}')
}

/// How a general-entity reference met during expansion should be treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Attribute-value normalization (XML 1.0 §3.3.3): literal white space
    /// becomes a space, and external entity references are forbidden.
    AttributeValue,
    /// Plain text expansion: white space is preserved.
    Content,
}

impl Dtd {
    /// Expands an internal general entity's replacement text completely,
    /// resolving every nested general-entity and character reference.
    ///
    /// This is the operation an expansion bomb attacks, so every nested
    /// expansion is charged against `budget`.
    ///
    /// # Errors
    ///
    /// * [`DtdErrorKind::UndeclaredGeneralEntity`] when the entity, or one it
    ///   references, is not declared.
    /// * [`DtdErrorKind::UnparsedEntityReference`] when an unparsed entity is
    ///   referenced.
    /// * [`DtdErrorKind::RecursiveEntity`] when the entity references itself.
    /// * [`DtdErrorKind::EntityExpansionLimit`] when `budget` runs out.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_dtd::{DtdParser, ExpansionLimits};
    ///
    /// let dtd = DtdParser::new()
    ///     .parse_internal_subset(r#"<!ENTITY a "A"><!ENTITY b "&a;&a;">"#)?;
    /// let mut budget = ExpansionLimits::default().budget();
    /// assert_eq!(dtd.expand_general_entity("b", &mut budget)?, "AA");
    /// # Ok::<(), oxixml_dtd::DtdError>(())
    /// ```
    pub fn expand_general_entity(
        &self,
        name: &str,
        budget: &mut Budget,
    ) -> Result<String, DtdError> {
        let mut expansion = Expansion::new(self, budget, Mode::Content);
        if let Some(text) = expansion.open_entity(name, "")? {
            expansion.expand(text)?;
        }
        Ok(expansion.out)
    }

    /// Normalizes an attribute value literal per XML 1.0 §3.3.3.
    ///
    /// `literal` is the text between the quotes, with line ends already
    /// normalized. `tokenized` selects the extra collapsing that applies to
    /// every attribute type except `CDATA`.
    ///
    /// # Errors
    ///
    /// The same errors as [`expand_general_entity`](Self::expand_general_entity),
    /// plus [`DtdErrorKind::InvalidCharRef`] for a malformed character
    /// reference.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_dtd::{Dtd, ExpansionLimits};
    ///
    /// let dtd = Dtd::new();
    /// let mut budget = ExpansionLimits::default().budget();
    ///
    /// // CDATA: white space becomes single spaces but is not collapsed.
    /// assert_eq!(dtd.normalize_attribute_value("  a\tb  ", false, &mut budget)?, "  a b  ");
    /// // Tokenized: runs collapse and the ends are trimmed.
    /// assert_eq!(dtd.normalize_attribute_value("  a\tb  ", true, &mut budget)?, "a b");
    /// // A character reference is not subject to the white-space rule, so a
    /// // referenced tab survives where a literal one would have become a space.
    /// assert_eq!(dtd.normalize_attribute_value("&#9;a", true, &mut budget)?, "\ta");
    /// # Ok::<(), oxixml_dtd::DtdError>(())
    /// ```
    pub fn normalize_attribute_value(
        &self,
        literal: &str,
        tokenized: bool,
        budget: &mut Budget,
    ) -> Result<String, DtdError> {
        let mut expansion = Expansion::new(self, budget, Mode::AttributeValue);
        expansion.expand(literal)?;
        let out = expansion.out;
        if !tokenized {
            return Ok(out);
        }
        let collapsed: Vec<&str> = out.split(' ').filter(|part| !part.is_empty()).collect();
        Ok(collapsed.join(" "))
    }
}

/// One expansion of a text.
///
/// The entities open around the text being read are kept on a list, so that their nesting, which
/// [`ExpansionLimits::max_depth`](crate::ExpansionLimits::max_depth) bounds, does not grow the
/// stack.
struct Expansion<'a, 'b> {
    dtd: &'a Dtd,
    out: String,
    budget: &'b mut Budget,
    mode: Mode,
    /// The entities whose replacement texts are being expanded.
    open: OpenEntities<'a>,
    /// For each of them, what follows the reference to it in the text around it.
    after: Vec<&'a str>,
}

impl<'a, 'b> Expansion<'a, 'b> {
    fn new(dtd: &'a Dtd, budget: &'b mut Budget, mode: Mode) -> Self {
        Self {
            dtd,
            out: String::new(),
            budget,
            mode,
            open: OpenEntities::default(),
            after: Vec::new(),
        }
    }

    /// Appends `literal`, with every reference in it expanded.
    fn expand(&mut self, literal: &'a str) -> Result<(), DtdError> {
        let mut rest = literal;
        loop {
            let Some((text, after)) = rest.split_once('&') else {
                self.append_text(rest)?;
                let Some(after) = self.after.pop() else {
                    return Ok(());
                };
                self.open.close();
                rest = after;
                continue;
            };
            self.append_text(text)?;
            let Some((body, after)) = after.split_once(';') else {
                self.check_ampersand()?;
                // No reference is left in this text, however many `&` are.
                self.out.push('&');
                self.append_text(after)?;
                rest = "";
                continue;
            };
            rest = after;
            if let Some(char_body) = body.strip_prefix('#') {
                let Some(c) = resolve_char_ref_in(char_body, self.dtd.xml_version()) else {
                    return Err(DtdError::detached(DtdErrorKind::InvalidCharRef(
                        char_body.to_owned(),
                    )));
                };
                // Never markup, not even a `<`: WFC: No `<` in Attribute Values (§3.1) is about
                // the replacement text of an entity, in which the character references of its
                // declaration are already resolved (§4.5). One that is still there, as in
                // `<!ENTITY lt "&#38;#60;">` (§4.6), stands for a character of the value.
                self.out.push(c);
            } else if is_name(body) {
                if let Some(text) = self.open_entity(body, after)? {
                    rest = text;
                }
            } else {
                self.check_ampersand()?;
                self.out.push('&');
                self.append_text(body)?;
                self.out.push(';');
            }
        }
    }

    /// Refuses a `&` that begins no reference in an entity referred to in an attribute value: its
    /// replacement text does not match `content`, as that of a well-formed entity does (XML 1.0
    /// §4.3.2). `<!ENTITY e "AT&#38;T">` is the example of §4.4. In the value itself it is left
    /// alone, for the parser of the document to refuse.
    fn check_ampersand(&self) -> Result<(), DtdError> {
        if self.mode == Mode::AttributeValue && !self.open.is_empty() {
            return Err(DtdError::detached(no_reference()));
        }
        Ok(())
    }

    /// Appends literal text, applying the white-space rule of the current mode.
    ///
    /// # Errors
    ///
    /// [`DtdErrorKind::LessThanInAttributeValue`] when a `<` appears in the replacement text of
    /// an entity being expanded into an attribute value.
    fn append_text(&mut self, text: &str) -> Result<(), DtdError> {
        match self.mode {
            Mode::Content => self.out.push_str(text),
            Mode::AttributeValue => {
                if !self.open.is_empty() && text.contains('<') {
                    return Err(DtdError::detached(DtdErrorKind::LessThanInAttributeValue {
                        chain: self.open.chain(),
                    }));
                }
                let mut pieces = text.split(['\t', '\n', '\r']);
                self.out.push_str(pieces.next().unwrap_or_default());
                for piece in pieces {
                    self.out.push(' ');
                    self.out.push_str(piece);
                }
            }
        }
        Ok(())
    }

    /// Opens the entity `name`, referred to before `after`: its replacement text, which is to be
    /// expanded next, or `None` for a predefined entity, whose character is appended.
    fn open_entity(&mut self, name: &str, after: &'a str) -> Result<Option<&'a str>, DtdError> {
        if let Some(builtin) = builtin_entity(name) {
            // The five entities of XML 1.0 §4.6 need no declaration. `&amp;`
            // expands to a literal `&`, which must *not* start a new reference.
            self.out.push_str(builtin);
            return Ok(None);
        }
        if self.open.contains(name) {
            return Err(DtdError::detached(DtdErrorKind::RecursiveEntity {
                name: name.to_owned(),
                chain: self.open.chain(),
            }));
        }
        let Some(entity) = self.dtd.general_entity(name) else {
            return Err(DtdError::detached(DtdErrorKind::UndeclaredGeneralEntity(
                name.to_owned(),
            )));
        };
        let text = match entity.definition() {
            EntityDefinition::Internal(text) => text,
            EntityDefinition::External {
                notation: Some(_), ..
            } => {
                return Err(DtdError::detached(DtdErrorKind::UnparsedEntityReference(
                    name.to_owned(),
                )));
            }
            EntityDefinition::External { id, notation: None } => {
                // WFC: No External Entity References (XML 1.0 §3.1) forbids
                // this in an attribute value; elsewhere the caller must supply
                // the text through a resolver instead of coming through here.
                return Err(DtdError::detached(DtdErrorKind::ExternalEntityDenied {
                    system_id: id.system_id().unwrap_or_default().to_owned(),
                }));
            }
        };
        self.budget.check_depth(self.open.len() + 1)?;
        self.budget.charge_expansion(text.chars().count())?;
        self.open.open(entity.name());
        self.after.push(after);
        Ok(Some(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::ExpansionLimits;
    use crate::model::{EntityDecl, EntityKind};

    fn dtd_with(entities: &[(&str, &str)]) -> Dtd {
        let mut dtd = Dtd::new();
        for (name, text) in entities {
            dtd.add_entity(EntityDecl::new(
                *name,
                EntityKind::General,
                EntityDefinition::Internal((*text).to_owned()),
                false,
            ));
        }
        dtd
    }

    #[test]
    fn character_references_cover_both_radices() {
        assert_eq!(resolve_char_ref("10"), Some('\n'));
        assert_eq!(resolve_char_ref("xA"), Some('\n'));
        assert_eq!(resolve_char_ref("XA"), Some('\n'));
        assert_eq!(resolve_char_ref(""), None);
        assert_eq!(resolve_char_ref("x"), None);
        assert_eq!(resolve_char_ref("1114112"), None);
        assert_eq!(resolve_char_ref("8"), None);
    }

    #[test]
    fn nested_entities_expand_depth_first() {
        let dtd = dtd_with(&[("a", "A"), ("b", "&a;&a;"), ("c", "[&b;]")]);
        let mut budget = ExpansionLimits::default().budget();
        assert_eq!(
            dtd.expand_general_entity("c", &mut budget).as_deref(),
            Ok("[AA]")
        );
    }

    #[test]
    fn self_reference_is_reported_as_recursion() {
        let dtd = dtd_with(&[("a", "&a;")]);
        let mut budget = ExpansionLimits::default().budget();
        let error = dtd
            .expand_general_entity("a", &mut budget)
            .expect_err("recursive");
        assert!(matches!(error.kind(), DtdErrorKind::RecursiveEntity { .. }));
    }

    #[test]
    fn undeclared_entities_are_reported() {
        let dtd = dtd_with(&[]);
        let mut budget = ExpansionLimits::default().budget();
        let error = dtd
            .expand_general_entity("nope", &mut budget)
            .expect_err("undeclared");
        assert!(matches!(
            error.kind(),
            DtdErrorKind::UndeclaredGeneralEntity(_)
        ));
    }

    #[test]
    fn attribute_normalization_collapses_only_for_tokenized_types() {
        let dtd = dtd_with(&[]);
        let mut budget = ExpansionLimits::default().budget();
        assert_eq!(
            dtd.normalize_attribute_value("a\r\n b", false, &mut budget)
                .as_deref(),
            Ok("a   b")
        );
        assert_eq!(
            dtd.normalize_attribute_value("a\r\n b", true, &mut budget)
                .as_deref(),
            Ok("a b")
        );
    }

    #[test]
    fn entity_text_is_normalized_recursively_in_attribute_values() {
        let dtd = dtd_with(&[("ws", "x\ty")]);
        let mut budget = ExpansionLimits::default().budget();
        assert_eq!(
            dtd.normalize_attribute_value("&ws;", false, &mut budget)
                .as_deref(),
            Ok("x y")
        );
    }

    #[test]
    fn an_unresolvable_ampersand_is_left_alone() {
        let dtd = dtd_with(&[]);
        let mut budget = ExpansionLimits::default().budget();
        assert_eq!(
            dtd.normalize_attribute_value("a & b", false, &mut budget)
                .as_deref(),
            Ok("a & b")
        );
    }
}
