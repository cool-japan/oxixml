//! The text declaration an external parsed entity may start with (XML 1.0 §4.3.1).

use oxixml_xml::XmlVersion;

use crate::names::{is_whitespace, is_xml11};

/// The byte order mark that may start an external entity (XML 1.0 §4.3.3).
const BYTE_ORDER_MARK: char = '\u{feff}';

/// `text`, the text of an external parsed entity, without the text declaration it starts with,
/// if any, once that has been checked against `TextDecl` (XML 1.0 §4.3.1).
///
/// A byte order mark before it is skipped. Only a declaration at the very start is one: one
/// anywhere else is left in the text, where the check of its content rejects it.
///
/// The declaration may not name a version later than `version`, that of the document (XML 1.1
/// §4.3.4).
pub(crate) fn without_text_declaration(text: &str, version: XmlVersion) -> Result<&str, String> {
    let text = text.strip_prefix(BYTE_ORDER_MARK).unwrap_or(text);
    let Some(rest) = text.strip_prefix("<?xml") else {
        return Ok(text);
    };
    // `<?xml-stylesheet …?>` is an ordinary processing instruction.
    if !rest.starts_with(is_whitespace) {
        return Ok(text);
    }
    let Some(end) = rest.find("?>") else {
        return Err("the text declaration is not closed".to_owned());
    };
    let (declaration, after) = rest.split_at(end);
    check_text_declaration(declaration, version)?;
    Ok(after.get(2..).unwrap_or_default())
}

/// Checks `declaration`, what lies between the `<?xml` and the `?>` of a text declaration:
///
/// ```text
/// TextDecl     ::= '<?xml' VersionInfo? EncodingDecl S? '?>'
/// VersionInfo  ::= S 'version' Eq ("'" VersionNum "'" | '"' VersionNum '"')
/// EncodingDecl ::= S 'encoding' Eq ('"' EncName '"' | "'" EncName "'" )
/// ```
fn check_text_declaration(declaration: &str, document: XmlVersion) -> Result<(), String> {
    let mut rest = declaration;
    if let Some(version) = pseudo_attribute(&mut rest, "version") {
        let digits = version.strip_prefix("1.").unwrap_or_default();
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(format!(
                "malformed text declaration: `{version}` does not match the `VersionNum` production"
            ));
        }
        if version == "1.1" && !is_xml11(document) {
            return Err(
                "the text declaration names version `1.1`, later than that of the document"
                    .to_owned(),
            );
        }
    }
    let Some(encoding) = pseudo_attribute(&mut rest, "encoding") else {
        return Err("malformed text declaration: the encoding declaration is missing".to_owned());
    };
    let mut characters = encoding.chars();
    if !characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        || !characters.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return Err(format!(
            "malformed text declaration: `{encoding}` does not match the `EncName` production"
        ));
    }
    if rest.trim_start_matches(is_whitespace).is_empty() {
        Ok(())
    } else {
        Err(format!(
            "malformed text declaration: `{}` is not allowed in it",
            rest.trim()
        ))
    }
}

/// Reads `S name Eq AttValue` off the front of `rest`, returning the value without its quotes,
/// or `None`, leaving `rest` alone, when `rest` does not start that way.
fn pseudo_attribute<'a>(rest: &mut &'a str, name: &str) -> Option<&'a str> {
    let after_space = rest.trim_start_matches(is_whitespace);
    if after_space.len() == rest.len() {
        return None;
    }
    let value = after_space
        .strip_prefix(name)?
        .trim_start_matches(is_whitespace)
        .strip_prefix('=')?
        .trim_start_matches(is_whitespace);
    let quote = value.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
    let value = value.get(1..)?;
    let end = value.find(quote)?;
    *rest = value.get(end + 1..)?;
    value.get(..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V10: XmlVersion = XmlVersion::Explicit1_0;

    #[test]
    fn a_text_declaration_needs_an_encoding_after_an_optional_version() {
        assert_eq!(check_text_declaration(" encoding=\"UTF-8\"", V10), Ok(()));
        assert_eq!(
            check_text_declaration(" version='1.0' encoding='x-1_a.b' ", V10),
            Ok(())
        );
        for declaration in [
            " encoding=\"UTF8\" version=\"1.0\" ",
            " version=\"1.0\"",
            " version=\"1.0\" standalone=\"yes\"",
            " version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"",
            " version=\"2.0\" encoding=\"UTF-8\"",
            " version=\"1.\" encoding=\"UTF-8\"",
            " encoding=\"8bit\"",
            " encoding=\"UTF-8",
            "encoding=\"UTF-8\"",
            "",
        ] {
            assert!(
                check_text_declaration(declaration, V10).is_err(),
                "{declaration:?}"
            );
        }
    }

    #[test]
    fn only_a_leading_text_declaration_is_taken_off() {
        assert_eq!(
            without_text_declaration("<?xml encoding='a'?>x", V10),
            Ok("x")
        );
        assert_eq!(
            without_text_declaration("\u{feff}<?xml version='1.0' encoding='a'?><b/>", V10),
            Ok("<b/>")
        );
        assert_eq!(
            without_text_declaration("<?xml-stylesheet href='s'?>x", V10),
            Ok("<?xml-stylesheet href='s'?>x")
        );
        assert_eq!(
            without_text_declaration("\n<?xml encoding='a'?>x", V10),
            Ok("\n<?xml encoding='a'?>x")
        );
        assert!(without_text_declaration("<?xml encoding='a'", V10).is_err());
        assert!(without_text_declaration("<?xml version='1.0'?>x", V10).is_err());
    }

    #[test]
    fn an_entity_is_not_of_a_later_version_than_the_document() {
        let entity = "<?xml version='1.1' encoding='UTF-8'?>x";
        assert!(without_text_declaration(entity, V10).is_err());
        assert!(without_text_declaration(entity, XmlVersion::Implicit1_0).is_err());
        for entity in [entity, "<?xml version='1.0' encoding='UTF-8'?>x"] {
            let text = without_text_declaration(entity, XmlVersion::Explicit1_1);
            assert_eq!(text, Ok("x"));
        }
    }
}
