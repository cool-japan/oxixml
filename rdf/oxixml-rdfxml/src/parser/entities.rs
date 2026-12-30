//! The general entities a document declares in its internal DTD subset.

use crate::error::RdfXmlSyntaxError;
use oxixml_xml::encoding::{Decoder, EncodingError};
use oxixml_xml::escape::{resolve_xml_entity, unescape_with};
use oxixml_xml::name::{Namespace, NamespaceResolver};
use oxixml_xml::reader::DEFAULT_MAX_EXPANDED_ENTITY_BYTES;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

/// How many times larger than the input the text of its references may be in a lenient parser. A
/// large ontology that abbreviates its IRIs, `&xsd;string`, does not even double its size.
const MAX_AMPLIFICATION: usize = 10;

/// The text the internal general entities of a document stand for, on top of the five predefined
/// XML entities.
#[derive(Default)]
pub(crate) struct EntityRegistry {
    /// The text of each entity, with every reference in it replaced.
    texts: HashMap<String, String>,
    /// The replacement text of each entity that holds markup, itself or in an entity it refers to.
    markup: HashMap<String, String>,
    /// How many bytes [`expand`](Self::expand) has given. Atomic only so that a parser stays
    /// `Sync`.
    expanded: AtomicUsize,
}

impl EntityRegistry {
    /// Whether the document declares no entity that stands for text.
    pub(crate) fn is_empty(&self) -> bool {
        self.texts.is_empty()
    }

    /// The name and the replacement text of the entity `name` when that text holds markup.
    pub(crate) fn markup(&self, name: &str) -> Option<(&str, &str)> {
        let (name, text) = self.markup.get_key_value(name)?;
        Some((name, text))
    }

    /// Resolves an entity name, preferring the predefined XML entities.
    pub(crate) fn resolve(&self, name: &str) -> Option<&str> {
        resolve_xml_entity(name).or_else(|| self.texts.get(name).map(String::as_str))
    }

    /// The text the content of the document gets for a reference to the entity `name`.
    ///
    /// The well-formedness check of the reader limits how much text the references of a document
    /// stand for. A lenient parser does without that check, but not without a limit: a few
    /// megabytes of input could ask for terabytes. `read` is how many bytes of input a lenient
    /// parser has read, and `None` for one that checks.
    ///
    /// # Errors
    ///
    /// When the entities have given a lenient parser more than
    /// [`DEFAULT_MAX_EXPANDED_ENTITY_BYTES`], and more than [`MAX_AMPLIFICATION`] times what it has
    /// read.
    pub(crate) fn expand(
        &self,
        name: &str,
        read: Option<u64>,
    ) -> Result<Option<&str>, RdfXmlSyntaxError> {
        let text = self.resolve(name);
        if let (Some(text), Some(read)) = (text, read) {
            self.charge(text, read)?;
        }
        Ok(text)
    }

    /// Counts `text`, which a lenient parser that has read `read` bytes includes in the document.
    ///
    /// # Errors
    ///
    /// As [`expand`](Self::expand).
    pub(crate) fn charge(&self, text: &str, read: u64) -> Result<(), RdfXmlSyntaxError> {
        let before = self.expanded.fetch_add(text.len(), Ordering::Relaxed);
        let limit = usize::try_from(read)
            .unwrap_or(usize::MAX)
            .saturating_mul(MAX_AMPLIFICATION)
            .max(DEFAULT_MAX_EXPANDED_ENTITY_BYTES);
        if before.saturating_add(text.len()) > limit {
            return Err(too_large(limit));
        }
        Ok(())
    }

    /// The namespace name that `resolver` has bound as `bound`.
    ///
    /// The resolver binds the normalized value of the declaration, except when it refers to an
    /// entity the document declares: it does not know those, and binds the value as written.
    ///
    /// # Errors
    ///
    /// When the name does not decode.
    pub(crate) fn namespace_name<'a>(
        &self,
        resolver: &NamespaceResolver,
        bound: Namespace<'a>,
        decoder: Decoder,
    ) -> Result<Cow<'a, str>, EncodingError> {
        let name = resolver.decode_namespace(bound, decoder)?;
        if resolver.is_as_written(bound)
            && let Ok(Cow::Owned(replaced)) = unescape_with(&name, |entity| self.resolve(entity))
        {
            return Ok(Cow::Owned(replaced));
        }
        Ok(name)
    }

    /// Reads the entity declarations of `doctype`, the content of a document type declaration.
    ///
    /// # Errors
    ///
    /// When an entity declaration does not follow the grammar, or when the texts of the entities
    /// take more than [`DEFAULT_MAX_EXPANDED_ENTITY_BYTES`].
    pub(crate) fn from_doctype(doctype: &str) -> Result<Self, RdfXmlSyntaxError> {
        let mut replacements = HashMap::new();
        let mut rest = doctype;
        while let Some(start) = rest.find('<') {
            rest = &rest[start..];
            let end = if rest.starts_with("<!--") {
                rest.get(4..)
                    .and_then(|body| body.find("-->"))
                    .map(|at| at + 7)
            } else if rest.starts_with("<?") {
                rest.find("?>").map(|at| at + 2)
            } else {
                end_of_declaration(rest)
            };
            let (markup, after) = rest.split_at(end.unwrap_or(rest.len()));
            rest = after;
            if let Some(declaration) = markup.strip_prefix("<!ENTITY")
                && let Some((name, value)) = internal_general_entity(declaration)?
            {
                // XML 1.0 §4.2: "If the same entity is declared more than once, the first
                // declaration encountered is binding".
                replacements
                    .entry(name.to_owned())
                    .or_insert(replace_character_references(value)?);
            }
        }

        let mut registry = Self {
            markup: holding_markup(&replacements),
            ..Self::default()
        };
        let mut left = DEFAULT_MAX_EXPANDED_ENTITY_BYTES;
        // The entities an entity refers to get their texts before it does. An entity is on the
        // list twice: to reach those first, and then to put its own text together. One that is
        // reached again in between refers to itself, and has no text (WFC No Recursion).
        let mut reached = HashSet::new();
        let mut list: Vec<(&str, bool)> = replacements
            .keys()
            .map(|name| (name.as_str(), false))
            .collect();
        while let Some((name, references_done)) = list.pop() {
            let Some(replacement) = replacements.get(name) else {
                continue;
            };
            if references_done {
                registry.register(name, replacement, &mut left)?;
            } else if reached.insert(name) {
                list.push((name, true));
                list.extend(references(replacement).map(|entity| (entity, false)));
            }
        }
        Ok(registry)
    }

    /// Registers the text of the entity `name`, unless it holds markup. Its replacement text refers
    /// to registered entities only if it has a text. `left` is how many bytes the texts may still
    /// take.
    fn register(
        &mut self,
        name: &str,
        replacement: &str,
        left: &mut usize,
    ) -> Result<(), RdfXmlSyntaxError> {
        if self.markup.contains_key(name) {
            return Ok(());
        }
        let size = references(replacement)
            .filter_map(|entity| self.resolve(entity))
            .fold(replacement.len(), |size, text| {
                size.saturating_add(text.len())
            });
        *left = left
            .checked_sub(size)
            .ok_or_else(|| too_large(DEFAULT_MAX_EXPANDED_ENTITY_BYTES))?;
        if let Ok(text) = unescape_with(replacement, |entity| self.resolve(entity)) {
            let text = text.into_owned();
            self.texts.insert(name.to_owned(), text);
        }
        Ok(())
    }
}

/// The entities of `replacements`, names and replacement texts, that hold markup, themselves or in an
/// entity they refer to.
fn holding_markup(replacements: &HashMap<String, String>) -> HashMap<String, String> {
    let mut found = HashMap::new();
    let mut list: Vec<&str> = replacements
        .iter()
        .filter(|(_, text)| text.contains('<'))
        .map(|(name, _)| name.as_str())
        .collect();
    if list.is_empty() {
        return found;
    }
    let mut referring: HashMap<&str, Vec<&str>> = HashMap::new();
    for (name, text) in replacements {
        for entity in references(text) {
            referring.entry(entity).or_default().push(name);
        }
    }
    while let Some(name) = list.pop() {
        if let Some(text) = replacements.get(name)
            && !found.contains_key(name)
        {
            found.insert(name.to_owned(), text.clone());
            list.extend(referring.get(name).into_iter().flatten());
        }
    }
    found
}

/// The error of a document whose entities stand for too much text.
fn too_large(limit: usize) -> RdfXmlSyntaxError {
    RdfXmlSyntaxError::msg(format!(
        "The entities of the document stand for more than {limit} bytes"
    ))
}

/// The names that the references in `text` refer to.
fn references(text: &str) -> impl Iterator<Item = &str> {
    text.split('&')
        .skip(1)
        .filter_map(|reference| Some(reference.split_once(';')?.0))
}

/// Where the markup declaration that `text` starts with ends: past the first `>` outside of a
/// quoted literal.
fn end_of_declaration(text: &str) -> Option<usize> {
    let mut quote = None;
    for (at, byte) in text.bytes().enumerate() {
        match (quote, byte) {
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'>') => return Some(at + 1),
            (Some(open), _) if open == byte => quote = None,
            _ => {}
        }
    }
    None
}

/// The name and the literal value of the entity that `declaration`, an entity declaration without
/// its `<!ENTITY`, declares: `None` for a parameter entity and for an external one.
fn internal_general_entity(declaration: &str) -> Result<Option<(&str, &str)>, RdfXmlSyntaxError> {
    let declaration = declaration.trim_start();
    if declaration.starts_with('%') {
        return Ok(None);
    }
    let (name, value) = declaration
        .split_once(|c: char| c.is_ascii_whitespace())
        .ok_or_else(|| {
            RdfXmlSyntaxError::msg(
                "<!ENTITY declarations should contain both an entity name and an entity value",
            )
        })?;
    let value = value.trim_start();
    if value.starts_with("SYSTEM") || value.starts_with("PUBLIC") {
        return Ok(None);
    }
    let quote = value
        .chars()
        .next()
        .filter(|quote| matches!(quote, '"' | '\''))
        .ok_or_else(|| RdfXmlSyntaxError::msg("<!ENTITY values should be enclosed in quotes"))?;
    let (value, rest) = value[1..]
        .split_once(quote)
        .ok_or_else(|| RdfXmlSyntaxError::msg("<!ENTITY values should be enclosed in quotes"))?;
    if rest.trim_start().starts_with('>') {
        Ok(Some((name, value)))
    } else {
        Err(RdfXmlSyntaxError::msg(
            "<!ENTITY declarations values should end with >",
        ))
    }
}

/// The replacement text of an entity declared as `value`: character references are replaced and
/// references to general entities are left (XML 1.0 §4.5).
fn replace_character_references(value: &str) -> Result<String, RdfXmlSyntaxError> {
    let mut replacement = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find("&#") {
        let (before, reference) = rest.split_at(start);
        replacement.push_str(before);
        let end = reference.find(';').map_or(reference.len(), |at| at + 1);
        let (reference, after) = reference.split_at(end);
        let character = unescape_with(reference, |_| None).map_err(|_| {
            RdfXmlSyntaxError::msg(format!(
                "`{reference}` is not a valid character reference in an <!ENTITY value"
            ))
        })?;
        replacement.push_str(&character);
        rest = after;
    }
    replacement.push_str(rest);
    Ok(replacement)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predefined_entities_come_first() -> Result<(), RdfXmlSyntaxError> {
        let registry =
            EntityRegistry::from_doctype(r#"r [<!ENTITY amp "NOPE"><!ENTITY custom 'value'>]"#)?;
        assert_eq!(registry.resolve("amp"), Some("&"));
        assert_eq!(registry.resolve("custom"), Some("value"));
        assert_eq!(registry.resolve("missing"), None);
        Ok(())
    }

    /// XML 1.0 §4.2, §4.4 and §4.5, and Appendix D for `&#38;#38;`.
    #[test]
    fn entities_stand_for_their_text() -> Result<(), RdfXmlSyntaxError> {
        let registry = EntityRegistry::from_doctype(
            r#"r SYSTEM "a>b" [
              <!-- <!ENTITY a "in a comment"> --><?p <!ENTITY a "in an instruction"> ?>
              <!ELEMENT r ANY><!ATTLIST r x CDATA "<!ENTITY a 'in a literal'>">
              <!ENTITY a "1&b;2"><!ENTITY b '"&#38;#38;"'>
              <!ENTITY a "the second declaration">
              <!ENTITY % c "a parameter entity"><!ENTITY d SYSTEM "external">
              <!ENTITY e "&f;"><!ENTITY f "<g/>">
              <!ENTITY h "&i;"><!ENTITY i "&h;">
            ]"#,
        )?;
        assert_eq!(registry.resolve("a"), Some("1\"&\"2"));
        assert_eq!(registry.resolve("b"), Some("\"&\""));
        for name in ["c", "d", "e", "f", "h", "i"] {
            assert_eq!(registry.resolve(name), None, "{name}");
        }
        // Reaching every entity once is enough, also for those without a text.
        let mut chain = String::from("r [");
        for level in 1..=1_000 {
            chain.push_str(&format!(
                r#"<!ENTITY e{level} "{}">"#,
                format!("&e{};", level - 1).repeat(10)
            ));
        }
        chain.push(']');
        assert!(EntityRegistry::from_doctype(&chain)?.is_empty());
        assert_eq!(registry.markup("e"), Some(("e", "&f;")));
        assert_eq!(registry.markup("f"), Some(("f", "<g/>")));
        assert_eq!(registry.markup("a"), None);
        Ok(())
    }

    /// Each entity stands for ten times the text of the one before.
    #[test]
    fn the_texts_of_the_entities_are_bounded() {
        let mut doctype = String::from(r#"r [<!ENTITY e0 "0123456789">"#);
        for level in 1..=12 {
            let references = format!("&e{};", level - 1).repeat(10);
            doctype.push_str(&format!(r#"<!ENTITY e{level} "{references}">"#));
        }
        doctype.push(']');
        let error = EntityRegistry::from_doctype(&doctype).err();
        assert_eq!(
            error.map(|error| error.to_string()).as_deref(),
            Some("The entities of the document stand for more than 10485760 bytes")
        );
    }
}
