//! The walk over the declarations of a document type declaration: which markup declarations take
//! effect, once parameter entities and conditional sections have had their say.
//!
//! What one declaration *means* is [`dtd`](super::dtd)'s business. This module finds them: in the
//! internal subset, in the external subset, and in the replacement text of every parameter entity
//! referenced on the way. [XML 1.0 §4.4](https://www.w3.org/TR/xml/#entproc) gives a parameter
//! entity reference three treatments, by where it stands:
//!
//! * between declarations, the replacement text is itself a sequence of declarations (WFC: PE
//!   Between Declarations) and is scanned where the reference stood;
//! * inside a declaration, or in the header of a conditional section, it is *included as PE*
//!   (§4.4.8): the text is put in the place of the reference with one space on either side;
//! * inside an `EntityValue` it is *included in literal* (§4.4.5): no space is added, and a
//!   quotation mark in the text is data rather than the end of the literal.
//!
//! Only the external subset and external parameter entities may use the second and third (WFC: PEs
//! in Internal Subset), so a reference written there in the internal subset is left alone.
//!
//! # What is read
//!
//! An internal parameter entity is always expanded. An external one is retrieved only through a
//! resolver the caller supplied and authorized; without one, or when the resolver declines, the
//! reference stands for nothing, which [XML 1.0
//! §5.1](https://www.w3.org/TR/xml/#proc-types) allows a non-validating processor. The
//! declarations that follow such a reference are still processed, although §5.1 would have a
//! processor ignore them because the unread entity may have declared the same names first: a
//! document that relies on them is more useful read than refused.
//!
//! # Limits
//!
//! Every inclusion of a parameter entity is charged against the same budget as the general
//! entities of the document ([`entity`](super::entity)), so parameter entities cannot multiply a
//! document past it, and they nest at most [`MAX_ENTITY_DEPTH`] deep.

use std::collections::HashMap;
use std::rc::Rc;

use oxixml_xml::XmlVersion;

use super::builder::resolve_system_id;
use super::dtd::{
    EntityDeclaration, ExternalEntityDeclaration, InternalSubset, NotationDeclaration,
    UnparsedEntityDeclaration, char_len, is_space, parse_attlist, parse_elementdecl, parse_entity,
    parse_notation, read_declaration,
};
use super::entity::{ExpandError, Expander, MAX_ENTITY_DEPTH, char_reference, replacement_text};
use super::external::{
    EXTERNAL_SUBSET_NAME, ExternalEntity, ExternalEntityResolver, resolve_reference,
};
use super::parse::{external_text, malformed};
use crate::error::XdmError;

/// Where a run of declarations was read from.
#[derive(Debug, Clone)]
struct Source {
    /// The URI reference system identifiers declared here are relative to
    /// ([XML 1.0 §4.2.2](https://www.w3.org/TR/xml/#sec-external-ent)): the entity the
    /// declaration was read from, or the document.
    base: Option<Rc<str>>,
    /// Whether this is the external subset or an external parameter entity, or an internal
    /// parameter entity referenced from one, rather than the document's own internal subset.
    external: bool,
}

/// What a declared parameter entity stands for.
#[derive(Debug)]
enum ParameterEntity {
    /// An internal parameter entity, or an external one that was retrieved.
    Text {
        /// The replacement text.
        text: Rc<str>,
        /// The base of the declarations inside it, when the entity is an external one.
        base: Option<Rc<str>>,
    },
    /// An external parameter entity that was not referenced yet.
    External(ExternalEntityDeclaration),
    /// An external parameter entity nothing could, or would, retrieve.
    Unread,
}

/// Scans the subsets of one document type declaration.
pub(super) struct SubsetScanner<'x> {
    items: InternalSubset,
    parameters: HashMap<String, ParameterEntity>,
    version: XmlVersion,
    /// The document's own URI, the base of the internal subset.
    document_uri: Option<Rc<str>>,
    /// The expansion budget of the document.
    expander: &'x mut Expander,
    /// Retrieves external parameter entities, when the caller allowed that.
    resolver: Option<&'x mut dyn ExternalEntityResolver>,
    /// The parameter entities whose replacement text is being processed, innermost last.
    open: Vec<String>,
}

impl<'x> SubsetScanner<'x> {
    pub(super) fn new(
        document_uri: Option<&str>,
        version: XmlVersion,
        expander: &'x mut Expander,
        resolver: Option<&'x mut dyn ExternalEntityResolver>,
    ) -> Self {
        Self {
            items: InternalSubset::default(),
            parameters: HashMap::new(),
            version,
            document_uri: document_uri.map(Rc::from),
            expander,
            resolver,
            open: Vec::new(),
        }
    }

    /// Everything the scanned subsets declared.
    pub(super) fn finish(self) -> InternalSubset {
        self.items
    }

    /// Scans the internal subset, the text between the brackets of a `<!DOCTYPE …>`.
    pub(super) fn scan_internal(&mut self, subset: &str) -> Result<(), XdmError> {
        let source = Source {
            base: self.document_uri.clone(),
            external: false,
        };
        self.scan(subset, &source)
    }

    /// Retrieves the external subset through the resolver, if there is one, and scans it.
    ///
    /// Called after [`scan_internal`](Self::scan_internal): a name the internal subset bound
    /// keeps its first declaration, as [XML 1.0
    /// §2.8](https://www.w3.org/TR/xml/#sec-prolog-dtd) requires.
    pub(super) fn read_external(
        &mut self,
        public_id: Option<&str>,
        system_id: &str,
    ) -> Result<(), XdmError> {
        let document_uri = self.document_uri.as_deref();
        let Some(resolver) = self.resolver.as_mut() else {
            return Ok(());
        };
        let retrieved = resolver
            .resolve(&ExternalEntity {
                name: EXTERNAL_SUBSET_NAME,
                public_id,
                system_id,
                base_uri: document_uri,
                document_uri,
            })
            .map_err(|error| {
                malformed(format!(
                    "the external subset declared with the system identifier {system_id:?} could \
                     not be retrieved: {error}"
                ))
            })?;
        // Declining is not a failure: a non-validating processor is allowed not to read the
        // external subset at all, so a resolver that will not produce it leaves the document
        // exactly as it would have been without the request.
        let Some(text) = retrieved else {
            return Ok(());
        };
        let text = external_text(
            &text,
            self.version,
            "the external subset of the document type declaration",
        )?;
        let source = Source {
            base: Some(Rc::from(resolve_reference(document_uri, system_id))),
            external: true,
        };
        self.scan(&text, &source)
    }

    /// Adds everything `text`, a run of markup declarations read from `source`, declares.
    fn scan(&mut self, text: &str, source: &Source) -> Result<(), XdmError> {
        let bytes = text.as_bytes();
        let mut cursor = 0;
        while cursor < bytes.len() {
            let rest = &text[cursor..];
            cursor = match bytes[cursor] {
                b'<' if rest.starts_with("<!--") => skip_past(text, cursor + "<!--".len(), "-->"),
                b'<' if rest.starts_with("<?") => skip_past(text, cursor + "<?".len(), "?>"),
                b'<' if rest.starts_with("<![") => self.conditional_section(text, cursor)?,
                b'<' if rest.starts_with("<!") => self.declaration(text, cursor, source)?,
                b'%' => match parameter_reference(rest) {
                    Some((name, length)) => {
                        self.include_declarations(name, source)?;
                        cursor + length
                    }
                    None => cursor + 1,
                },
                _ => cursor + char_len(bytes, cursor),
            };
        }
        Ok(())
    }

    /// Reads the markup declaration that begins at `cursor`, and returns where scanning resumes.
    fn declaration(
        &mut self,
        text: &str,
        cursor: usize,
        source: &Source,
    ) -> Result<usize, XdmError> {
        const KEYWORDS: [&str; 4] = ["<!ATTLIST", "<!ENTITY", "<!ELEMENT", "<!NOTATION"];
        let Some(keyword) = KEYWORDS
            .into_iter()
            .find(|keyword| text[cursor..].starts_with(keyword))
        else {
            return Ok(cursor + "<!".len());
        };
        let (body, next) = read_declaration(text, cursor + keyword.len());
        let expanded;
        let body = if source.external && body.contains('%') {
            match self.include_as_pe(body)? {
                Some(text) => {
                    expanded = text;
                    expanded.as_str()
                }
                // A declaration part of which was not read declares nothing that is known.
                None => return Ok(next),
            }
        } else {
            body
        };
        match keyword {
            "<!ATTLIST" => {
                if let Some((element, attributes)) = parse_attlist(body) {
                    for attribute in attributes {
                        self.items.declare_attribute(element, attribute);
                    }
                }
            }
            "<!ELEMENT" => {
                if let Some((element, model)) = parse_elementdecl(body) {
                    // XML 1.0 VC: Unique Element Type Declaration — a second declaration of the
                    // same element type is a validity error, and a non-validating processor
                    // reports it by keeping the first.
                    self.items
                        .content_models
                        .entry(element.to_owned())
                        .or_insert(model);
                }
            }
            "<!NOTATION" => {
                if let Some((name, public_id, system_id)) = parse_notation(body) {
                    // XML 1.0 VC: Unique Notation Name makes a second declaration a validity
                    // error, which a non-validating processor reports by keeping the first, as it
                    // does for entities.
                    self.items
                        .notations
                        .entry(name.to_owned())
                        .or_insert_with(|| NotationDeclaration {
                            public_id: public_id.map(str::to_owned),
                            system_id: system_id.map(str::to_owned),
                            uri: system_id
                                .and_then(|id| resolve_system_id(source.base.as_deref(), id)),
                        });
                }
            }
            _ => {
                if let Some(declaration) = parse_entity(body) {
                    self.declare_entity(declaration, source)?;
                }
            }
        }
        Ok(next)
    }

    /// Records an entity declaration, unless an earlier one bound the name.
    ///
    /// XML 1.0 §4.2: when an entity is declared more than once, the *first* declaration binds —
    /// whichever kind of declaration it was. Parameter entities and general entities have
    /// separate name spaces.
    fn declare_entity(
        &mut self,
        declaration: EntityDeclaration<'_>,
        source: &Source,
    ) -> Result<(), XdmError> {
        let external = |public_id: Option<&str>, system_id: &str| ExternalEntityDeclaration {
            public_id: public_id.map(str::to_owned),
            system_id: system_id.to_owned(),
            base: source.base.clone(),
        };
        match declaration {
            EntityDeclaration::InternalParameter { name, literal } => {
                if !self.parameters.contains_key(name)
                    && let Some(text) = self.entity_value(literal, source.external)?
                {
                    self.parameters.insert(
                        name.to_owned(),
                        ParameterEntity::Text {
                            text: Rc::from(text),
                            base: None,
                        },
                    );
                }
            }
            EntityDeclaration::ExternalParameter {
                name,
                public_id,
                system_id,
            } => {
                self.parameters
                    .entry(name.to_owned())
                    .or_insert_with(|| ParameterEntity::External(external(public_id, system_id)));
            }
            EntityDeclaration::Internal { name, literal } => {
                if !self.items.declares_entity(name)
                    && let Some(text) = self.entity_value(literal, source.external)?
                {
                    self.items.entities.insert(name.to_owned(), text);
                }
            }
            EntityDeclaration::External {
                name,
                public_id,
                system_id,
            } => {
                if !self.items.declares_entity(name) {
                    self.items
                        .external_entities
                        .insert(name.to_owned(), external(public_id, system_id));
                }
            }
            EntityDeclaration::Unparsed {
                name,
                public_id,
                system_id,
                notation,
            } => {
                if !self.items.declares_entity(name) {
                    self.items.unparsed_entities.insert(
                        name.to_owned(),
                        UnparsedEntityDeclaration {
                            public_id: public_id.map(str::to_owned),
                            system_id: system_id.to_owned(),
                            notation: notation.to_owned(),
                            uri: resolve_system_id(source.base.as_deref(), system_id),
                        },
                    );
                }
            }
        }
        Ok(())
    }

    /// Scans the replacement text of the parameter entity `name`, referenced between two
    /// declarations of `source`.
    fn include_declarations(&mut self, name: &str, source: &Source) -> Result<(), XdmError> {
        let Some((text, base)) = self.open_parameter(name)? else {
            return Ok(());
        };
        let inner = match base {
            Some(base) => Source {
                base: Some(base),
                external: true,
            },
            // The text of an internal entity is part of the entity that references it.
            None => source.clone(),
        };
        let result = self.scan(&text, &inner);
        self.open.pop();
        result
    }

    /// `text`, part of a declaration, with the parameter entity references outside its literals
    /// included as PE. `None` when one of them has no replacement text.
    ///
    /// The literals are left alone. In an attribute default or an identifier a `%` is only a
    /// character, and an `EntityValue` is seen to by [`entity_value`](Self::entity_value).
    fn include_as_pe(&mut self, text: &str) -> Result<Option<String>, XdmError> {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(offset) = rest.find(['%', '"', '\'']) {
            out.push_str(&rest[..offset]);
            rest = &rest[offset..];
            if let Some(quote) = rest.chars().next().filter(|&first| first != '%') {
                let end = rest[1..].find(quote).map_or(rest.len(), |end| end + 2);
                out.push_str(&rest[..end]);
                rest = &rest[end..];
                continue;
            }
            let Some((name, length)) = parameter_reference(rest) else {
                // The `%` of `<!ENTITY % name …>`.
                out.push('%');
                rest = &rest[1..];
                continue;
            };
            let Some((replacement, _)) = self.open_parameter(name)? else {
                return Ok(None);
            };
            let included = self.include_as_pe(&replacement);
            self.open.pop();
            let Some(included) = included? else {
                return Ok(None);
            };
            out.push(' ');
            out.push_str(&included);
            out.push(' ');
            rest = &rest[length..];
        }
        out.push_str(rest);
        Ok(Some(out))
    }

    /// The replacement text of an entity whose literal value is `literal`
    /// ([XML 1.0 §4.5](https://www.w3.org/TR/xml/#intern-replacement)): character references are
    /// replaced and, when `parameters` allows them here, parameter entity references are included
    /// in literal. `None` when one of those has no replacement text.
    fn entity_value(
        &mut self,
        literal: &str,
        parameters: bool,
    ) -> Result<Option<String>, XdmError> {
        if !parameters || !literal.contains('%') {
            return Ok(Some(replacement_text(literal, self.version)));
        }
        let mut out = String::with_capacity(literal.len());
        let mut rest = literal;
        while let Some(offset) = rest.find(['%', '&']) {
            out.push_str(&rest[..offset]);
            rest = &rest[offset..];
            if let Some((character, length)) = char_reference(rest, self.version) {
                out.push(character);
                rest = &rest[length..];
                continue;
            }
            let Some((name, length)) = parameter_reference(rest) else {
                out.push_str(&rest[..1]);
                rest = &rest[1..];
                continue;
            };
            let Some((replacement, _)) = self.open_parameter(name)? else {
                return Ok(None);
            };
            let included = self.entity_value(&replacement, true);
            self.open.pop();
            let Some(included) = included? else {
                return Ok(None);
            };
            out.push_str(&included);
            rest = &rest[length..];
        }
        out.push_str(rest);
        Ok(Some(out))
    }

    /// Skips the header of the conditional section that begins at `cursor`, or the whole section
    /// when it is an `IGNORE` one, and returns where scanning resumes.
    ///
    /// The declarations inside an `INCLUDE` section are ordinary declarations, so scanning simply
    /// goes on inside it; the `]]>` that ends it is no declaration and is passed over. A header
    /// that is neither, or that names a parameter entity nothing read, is treated as `INCLUDE`,
    /// which keeps a declaration rather than losing one.
    fn conditional_section(&mut self, text: &str, cursor: usize) -> Result<usize, XdmError> {
        let header_start = cursor + "<![".len();
        let Some(length) = text[header_start..].find(['[', '<', '>']) else {
            return Ok(header_start);
        };
        let content = header_start + length;
        if !text[content..].starts_with('[') {
            return Ok(header_start);
        }
        let header = self.include_as_pe(&text[header_start..content])?;
        let content = content + 1;
        if header.is_none_or(|header| header.trim_matches(is_space) != "IGNORE") {
            return Ok(content);
        }
        let mut depth = 1_usize;
        let mut index = content;
        while let Some(offset) = text[index..].find(['<', ']']) {
            index += offset;
            if text[index..].starts_with("<![") {
                depth += 1;
                index += "<![".len();
            } else if text[index..].starts_with("]]>") {
                index += "]]>".len();
                depth -= 1;
                if depth == 0 {
                    return Ok(index);
                }
            } else {
                index += 1;
            }
        }
        Ok(text.len())
    }

    /// Begins an inclusion of the parameter entity `name`, and returns its replacement text and,
    /// for an external entity, the base of what the text declares. The caller pops
    /// [`open`](Self::open) when it is done.
    ///
    /// `None` — with nothing to pop — when the entity is not declared, which is a validity error
    /// and no more, or was not read.
    fn open_parameter(&mut self, name: &str) -> Result<Option<Inclusion>, XdmError> {
        if self.open.iter().any(|open| open == name) {
            return Err(malformed(format!(
                "the parameter entity `%{name};` refers to itself, which XML 1.0 forbids"
            )));
        }
        let Some((text, base)) = self.parameter_text(name)? else {
            return Ok(None);
        };
        if self.open.len() >= MAX_ENTITY_DEPTH {
            return Err(malformed(format!(
                "expanding the parameter entity `%{name};` would exceed the maximum entity \
                 nesting depth of {MAX_ENTITY_DEPTH}"
            )));
        }
        self.expander
            .charge_spliced_entity(name, text.len())
            .map_err(|error| match error {
                ExpandError::Limit { limit, .. } => malformed(format!(
                    "expanding the parameter entity `%{name};` would exceed {limit}"
                )),
                other => malformed(other.to_string()),
            })?;
        self.open.push(name.to_owned());
        Ok(Some((text, base)))
    }

    /// What the parameter entity `name` stands for, retrieving it the first time an external one
    /// is asked for.
    fn parameter_text(&mut self, name: &str) -> Result<Option<Inclusion>, XdmError> {
        let declaration = match self.parameters.get(name) {
            None | Some(ParameterEntity::Unread) => return Ok(None),
            Some(ParameterEntity::Text { text, base }) => {
                return Ok(Some((Rc::clone(text), base.clone())));
            }
            Some(ParameterEntity::External(declaration)) => declaration,
        };
        let base = resolve_reference(declaration.base.as_deref(), &declaration.system_id);
        let retrieved = match self.resolver.as_mut() {
            None => None,
            Some(resolver) => resolver
                .resolve(&ExternalEntity {
                    name: &format!("%{name}"),
                    public_id: declaration.public_id.as_deref(),
                    system_id: &declaration.system_id,
                    base_uri: declaration.base.as_deref(),
                    document_uri: self.document_uri.as_deref(),
                })
                .map_err(|error| {
                    malformed(format!(
                        "the external parameter entity `%{name};` could not be retrieved: {error}"
                    ))
                })?,
        };
        let Some(retrieved) = retrieved else {
            self.parameters
                .insert(name.to_owned(), ParameterEntity::Unread);
            return Ok(None);
        };
        let text: Rc<str> = Rc::from(external_text(
            &retrieved,
            self.version,
            "the replacement text of an external parameter entity",
        )?);
        let base: Rc<str> = Rc::from(base);
        self.parameters.insert(
            name.to_owned(),
            ParameterEntity::Text {
                text: Rc::clone(&text),
                base: Some(Rc::clone(&base)),
            },
        );
        Ok(Some((text, Some(base))))
    }
}

/// The replacement text of a parameter entity, and the base of what it declares when the entity
/// is an external one.
type Inclusion = (Rc<str>, Option<Rc<str>>);

/// The offset just past the first `end` at or after `cursor`, or the end of `text`.
fn skip_past(text: &str, cursor: usize, end: &str) -> usize {
    text[cursor..]
        .find(end)
        .map_or(text.len(), |offset| cursor + offset + end.len())
}

/// Parses a parameter entity reference (`%name;`) at the start of `text`, returning the name and
/// the length of the reference in bytes.
///
/// As for a general entity, the name is only checked for the characters that could not appear in
/// a `Name`.
fn parameter_reference(text: &str) -> Option<(&str, usize)> {
    let body = text.strip_prefix('%')?;
    let end = body.find(|character: char| {
        is_space(character)
            || matches!(
                character,
                ';' | '%' | '&' | '<' | '>' | '"' | '\'' | '(' | ')' | '|' | ',' | '[' | ']'
            )
    })?;
    (end > 0 && body[end..].starts_with(';')).then(|| (&body[..end], end + 2))
}
