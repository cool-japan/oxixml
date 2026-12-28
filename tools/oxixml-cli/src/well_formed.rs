//! Checking that a document is well-formed, as `lint` reports it and as `validate` needs it to be.

use std::collections::{HashMap, HashSet};

use oxixml_dtd::{Budget, Dtd, DtdParser, ExpansionLimits};
use oxixml_xml::XmlVersion;
use oxixml_xml::events::{BytesStart, Event};
use oxixml_xml::reader::NsReader;

/// The first problem of a document, at a 1-based line and column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub line: u64,
    pub column: u64,
    pub message: String,
}

/// The first violation in `text` of a constraint of XML 1.0/1.1 or of Namespaces in XML, where the
/// construct the parser was reading begins, or `None` when `text` is well-formed.
///
/// That includes a content model whose groups nest deeper than the parser reads
/// ([`MAX_CONTENT_MODEL_DEPTH`](oxixml_xml::reader::MAX_CONTENT_MODEL_DEPTH)).
///
/// Like any processor that does not validate, this reads no external entity. A reference to an
/// entity that only such an entity can declare is therefore no problem, in content or in an attribute
/// value (XML 1.0 §4.1, WFC: Entity Declared).
pub fn first_problem(text: &str) -> Option<Problem> {
    let mut reader = NsReader::from_str(text);
    let config = reader.config_mut();
    config.check_well_formedness = true;
    config.check_comments = true;
    let mut version = XmlVersion::Implicit1_0;
    let mut declared: Option<DeclaredTypes> = None;
    loop {
        let offset = reader.buffer_position();
        let at = |message: String| {
            let (line, column) = line_and_column(text, offset);
            Some(Problem {
                line,
                column,
                message,
            })
        };
        match reader.read_event() {
            Ok(Event::Eof) => return None,
            Ok(Event::Decl(declaration)) => {
                version = declaration.xml_version().unwrap_or(version);
            }
            Ok(Event::DocType(_)) => {
                let end = reader.buffer_position();
                declared = slice(text, offset, end)
                    .and_then(|declaration| DeclaredTypes::read(declaration, version));
            }
            Ok(Event::Start(start)) => {
                if let Some(message) = declared.as_mut().and_then(|types| types.open(&start)) {
                    return at(message);
                }
            }
            Ok(Event::Empty(start)) => {
                if let Some(types) = &mut declared {
                    if let Some(message) = types.open(&start) {
                        return at(message);
                    }
                    types.close();
                }
            }
            Ok(Event::End(_)) => {
                if let Some(types) = &mut declared {
                    types.close();
                }
            }
            Ok(_) => {}
            Err(error) => {
                let mut problem = at(error.to_string())?;
                // Where in the event the problem lies, when the parser says; it counts lines and
                // columns from 0, and a diagnostic from 1.
                if let Some(within) = error.position_in_event() {
                    let (line, column) = within.from_event_start(
                        problem.line.saturating_sub(1),
                        problem.column.saturating_sub(1),
                    );
                    problem.line = line.saturating_add(1);
                    problem.column = column.saturating_add(1);
                }
                return Some(problem);
            }
        }
    }
}

/// The text between two offsets of the reader, which do not count a byte order mark.
fn slice(text: &str, start: u64, end: u64) -> Option<&str> {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    body.get(usize::try_from(start).ok()?..usize::try_from(end).ok()?)
}

/// The 1-based line and column of `offset`, a byte offset the parser reports into `text`: one
/// that does not count a byte order mark at the start, which no line or column counts either.
/// `CRLF`, `CR` and `LF` each end a line, as everywhere else positions are reported.
fn line_and_column(text: &str, offset: u64) -> (u64, u64) {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let end = usize::try_from(offset).map_or(body.len(), |offset| offset.min(body.len()));
    let mut line = 1_u64;
    let mut column = 1_u64;
    let mut characters = body.get(..end).unwrap_or(body).chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\r' && characters.peek() == Some(&'\n') {
            continue;
        }
        if matches!(character, '\r' | '\n') {
            line = line.saturating_add(1);
            column = 1;
        } else {
            column = column.saturating_add(1);
        }
    }
    (line, column)
}

/// Where, in `declaration`, a whole well-formed document type declaration, the `[` and the `]`
/// around its internal subset are, if it has one:
///
/// ```text
/// doctypedecl ::= '<!DOCTYPE' S Name (S ExternalID)? S? ('[' intSubset ']' S?)? '>'
/// ExternalID  ::= 'SYSTEM' S SystemLiteral | 'PUBLIC' S PubidLiteral S SystemLiteral
/// ```
pub fn internal_subset(declaration: &str) -> Option<(usize, usize)> {
    let is_space = |character: char| matches!(character, ' ' | '\t' | '\r' | '\n');
    let skip_space = |at: usize| {
        declaration.get(at..).map_or(at, |rest| {
            at + rest.len() - rest.trim_start_matches(is_space).len()
        })
    };
    // A literal, whose quotes may enclose a `[`.
    let skip_literal = |at: usize| {
        let rest = declaration.get(at..)?;
        let quote = rest
            .chars()
            .next()
            .filter(|quote| matches!(quote, '"' | '\''))?;
        let end = rest.get(1..)?.find(quote)?;
        Some(at + end + 2)
    };
    declaration.strip_prefix("<!DOCTYPE")?;
    let mut at = skip_space("<!DOCTYPE".len());
    let name_length = declaration
        .get(at..)?
        .find(|character: char| is_space(character) || matches!(character, '[' | '>'))?;
    at = skip_space(at + name_length);
    let rest = declaration.get(at..)?;
    if rest.starts_with("SYSTEM") {
        at = skip_literal(skip_space(at + "SYSTEM".len()))?;
    } else if rest.starts_with("PUBLIC") {
        at = skip_literal(skip_space(at + "PUBLIC".len()))?;
        at = skip_literal(skip_space(at))?;
    }
    at = skip_space(at);
    if !declaration.get(at..)?.starts_with('[') {
        return None;
    }
    let close = declaration.rfind(']').filter(|close| *close > at)?;
    Some((at, close))
}

/// The attributes the internal subset of a document declares, and the namespaces its open elements
/// declare, for the one constraint that depends on both: two attributes of an element must not have
/// the same expanded name (Namespaces in XML 1.0 §6.3), which are compared as the declarations leave
/// them.
///
/// XML 1.0 §5.1 asks every processor to normalize the values of attributes, and to supply default
/// values, by what the internal subset declares; the parser compares namespace names as written.
struct DeclaredTypes {
    dtd: Dtd,
    budget: Budget,
    /// The namespace names each prefix stands for, those of inner elements after those of outer.
    bound: HashMap<String, Vec<String>>,
    /// The prefixes each open element declares.
    scopes: Vec<Vec<String>>,
}

impl DeclaredTypes {
    /// What the internal subset of `declaration` declares, or `None` when nothing in it bears on
    /// namespaces: it declares no namespace whose name is a token or has a default.
    ///
    /// A subset that refers to an external parameter entity is not used: §5.1 forbids a processor
    /// that has not read that entity to process the declarations after the reference.
    fn read(declaration: &str, version: XmlVersion) -> Option<Self> {
        let (open, close) = internal_subset(declaration)?;
        let limits = ExpansionLimits::DEFAULT;
        let dtd = DtdParser::new()
            .with_limits(limits)
            .with_xml_version(version)
            .parse_internal_subset(declaration.get(open + 1..close)?)
            .ok()?;
        let relevant = dtd.attribute_lists().any(|list| {
            list.iter().any(|attribute| {
                declared_prefix(attribute.name()).is_some()
                    && (attribute.att_type().is_tokenized()
                        || attribute.default().value().is_some())
            })
        });
        relevant.then(|| Self {
            dtd,
            budget: limits.budget(),
            bound: HashMap::new(),
            scopes: Vec::new(),
        })
    }

    /// Opens the element `start` begins, and says so when two of its attributes have one name.
    fn open(&mut self, start: &BytesStart<'_>) -> Option<String> {
        let element = std::str::from_utf8(start.name().as_ref()).ok()?.to_owned();
        let list = self.dtd.attributes(&element);
        let mut names: Vec<String> = Vec::new();
        let mut scope: Vec<String> = Vec::new();
        for attribute in start.attributes().flatten() {
            let (Ok(name), Ok(value)) = (
                std::str::from_utf8(attribute.key.as_ref()),
                std::str::from_utf8(&attribute.value),
            ) else {
                continue;
            };
            if let Some(prefix) = declared_prefix(name) {
                let tokenized = list
                    .and_then(|list| list.get(name))
                    .is_some_and(|declared| declared.att_type().is_tokenized());
                // An entity that is not declared here leaves the value unknown, and equal to none.
                let value = self
                    .dtd
                    .normalize_attribute_value(value, tokenized, &mut self.budget)
                    .unwrap_or_else(|_| format!("{value}\0{prefix}"));
                scope.push(prefix.to_owned());
                self.bound.entry(prefix.to_owned()).or_default().push(value);
            }
            names.push(name.to_owned());
        }
        let specified: HashSet<String> = names.iter().cloned().collect();
        for declared in list.into_iter().flat_map(|list| list.defaults()) {
            let (name, Some(value)) = (declared.name(), declared.default().value()) else {
                continue;
            };
            // A name without a prefix is in no namespace, and the parser compares those.
            if !name.contains(':') || specified.contains(name) {
                continue;
            }
            if let Some(prefix) = declared_prefix(name) {
                scope.push(prefix.to_owned());
                self.bound
                    .entry(prefix.to_owned())
                    .or_default()
                    .push(value.to_owned());
            }
            names.push(name.to_owned());
        }
        self.scopes.push(scope);

        let mut seen: HashMap<(&str, &str), &str> = HashMap::new();
        for name in &names {
            let Some((prefix, local)) = name.split_once(':') else {
                continue;
            };
            let Some(namespace) = self.namespace(prefix) else {
                continue;
            };
            if let Some(first) = seen.insert((namespace, local), name) {
                return Some(format!(
                    "the attributes `{first}` and `{name}` of `{element}` have the same expanded \
                     name, `{local}` in the namespace `{namespace}`"
                ));
            }
        }
        None
    }

    /// Closes the innermost open element.
    fn close(&mut self) {
        for prefix in self.scopes.pop().into_iter().flatten() {
            if let Some(names) = self.bound.get_mut(&prefix) {
                names.pop();
            }
        }
    }

    /// The namespace `prefix` stands for, unless none is declared: the parser reports that.
    fn namespace(&self, prefix: &str) -> Option<&str> {
        self.bound.get(prefix)?.last().map(String::as_str)
    }
}

/// The prefix the attribute `name` declares, when it declares one. The default namespace does not
/// apply to attributes.
fn declared_prefix(name: &str) -> Option<&str> {
    name.strip_prefix("xmlns:")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(text: &str) -> Option<(u64, u64, String)> {
        first_problem(text).map(|problem| (problem.line, problem.column, problem.message))
    }

    #[test]
    fn lines_and_columns_are_counted_past_a_byte_order_mark_and_any_line_break() {
        assert_eq!(line_and_column("<a>\n  <b/>", 6), (2, 3));
        assert_eq!(line_and_column("<a>\r\n<b/>\r<c/>", 10), (3, 1));
        // A byte order mark is not counted in the offset, and `é` is two bytes but one column.
        assert_eq!(line_and_column("\u{feff}<a>\u{e9}<b/>", 5), (1, 5));
        assert_eq!(line_and_column("<a/>", 99), (1, 5));
    }

    /// WFC: Entity Declared. In a document without an external subset, or with `standalone="yes"`, an
    /// entity must be declared; in any other the reference may be to an entity that was not read.
    #[test]
    fn a_reference_to_an_entity_of_an_external_dtd_is_well_formed() {
        for text in [
            "<!DOCTYPE a SYSTEM 'a.dtd'><a b='&e;'>&e;</a>",
            "<!DOCTYPE a [<!ENTITY % p SYSTEM 'a.dtd'> %p;]><a b='&e;'>&e;</a>",
        ] {
            assert_eq!(problem(text), None, "{text}");
        }
        for text in [
            "<!DOCTYPE a>\n<a b='&e;'/>",
            "<?xml version='1.0' standalone='yes'?><!DOCTYPE a SYSTEM 'a.dtd'>\n<a b='&e;'/>",
        ] {
            let (line, _, message) = problem(text).expect(text);
            assert_eq!(line, 2, "{text}");
            assert!(message.contains("undeclared entity `e`"), "{message}");
        }
    }

    /// `rmt-ns10-012` of the W3C XML Conformance Test Suite and its relatives: Namespaces in XML 1.0
    /// §6.3 on names, XML 1.0 §3.3.3 on the normalization of values and §5.1 on who does it.
    #[test]
    fn attributes_are_compared_as_the_declarations_leave_them() {
        let document = |declarations: &str, attributes: &str| {
            format!("<!DOCTYPE r [{declarations}]>\n<r {attributes}><e a:x='' b:x=''/></r>")
        };
        for (declarations, attributes) in [
            (
                "<!ATTLIST r xmlns:b NMTOKEN #IMPLIED>",
                "xmlns:a='u' xmlns:b=' u '",
            ),
            (
                "<!ATTLIST r xmlns:a NMTOKENS #IMPLIED xmlns:b NMTOKEN #IMPLIED>",
                "xmlns:a='u  v' xmlns:b=' u v'",
            ),
            (
                "<!ENTITY e 'u'><!ATTLIST r xmlns:b NMTOKEN #IMPLIED>",
                "xmlns:a='&e;' xmlns:b='&#117; '",
            ),
        ] {
            let text = document(declarations, attributes);
            let (line, column, message) = problem(&text).expect(&text);
            assert_eq!(
                (line, column),
                (2, u64::try_from(attributes.len()).unwrap_or(0) + 5)
            );
            assert!(
                message.starts_with("the attributes `a:x` and `b:x` of `e` have the same"),
                "{message}"
            );
        }
        // Attributes that are only in the declarations count as well.
        for text in [
            "<!DOCTYPE r [<!ATTLIST r xmlns:a CDATA #FIXED 'u' xmlns:b CDATA 'u' b:x CDATA ''>]>\
             <r a:x=''/>",
            &document("<!ATTLIST r xmlns:b NMTOKEN ' u '>", "xmlns:a='u'"),
            &document(
                "<!ATTLIST r xmlns:a NMTOKEN #IMPLIED xmlns:b CDATA 'u'>",
                "xmlns:a=' u'",
            ),
        ] {
            assert!(problem(text).is_some(), "{text}");
        }

        for (declarations, attributes) in [
            // Of the type CDATA, so that the spaces are part of the name.
            (
                "<!ATTLIST r xmlns:b CDATA #IMPLIED>",
                "xmlns:a='u' xmlns:b=' u '",
            ),
            (
                "<!ATTLIST r xmlns:b NMTOKEN #IMPLIED>",
                "xmlns:a='u' xmlns:b='v'",
            ),
            // The value that is written counts, not the default.
            ("<!ATTLIST r xmlns:b CDATA 'u'>", "xmlns:a='u' xmlns:b='v'"),
            // Nothing after a reference to an entity that is not read is processed.
            (
                "<!ENTITY % p SYSTEM 'p'>%p;<!ATTLIST r xmlns:b NMTOKEN #IMPLIED>",
                "xmlns:a='u' xmlns:b=' u '",
            ),
        ] {
            let text = document(declarations, attributes);
            assert_eq!(problem(&text), None, "{text}");
        }
        // A scope ends with its element.
        let text = "<!DOCTYPE r [<!ATTLIST e xmlns:b NMTOKEN #IMPLIED>]>\
                    <r xmlns:a='u' xmlns:b='v'><e xmlns:b=' u'/><f a:x='' b:x=''/></r>";
        assert_eq!(problem(text), None);
    }
}
