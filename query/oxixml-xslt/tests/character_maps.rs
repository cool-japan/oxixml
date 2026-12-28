//! Character maps that use other character maps: XSLT 3.0 §26.1.

use oxixml_infoset::Tree;
use oxixml_xslt::Stylesheet;

fn output(declarations: &[&str]) -> String {
    let text = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:output method="text" use-character-maps="a"/>{}<xsl:template match="/">123</xsl:template></xsl:stylesheet>"#,
        declarations.concat()
    );
    let source = Tree::parse_str("<r/>").expect("well-formed");
    Stylesheet::compile_str(&text)
        .and_then(|compiled| compiled.transform(&source.root()))
        .expect("runs")
        .as_str()
        .to_owned()
}

/// "The expansion is depth-first: each referenced character map is fully expanded before the next
/// one is considered", in whatever order the maps are declared; what a map uses comes before its
/// own characters, and the last mapping of a character counts.
#[test]
fn a_character_map_includes_the_maps_of_the_maps_it_uses() {
    let a = r#"<xsl:character-map name="a" use-character-maps="b d"/>"#;
    let b = r#"<xsl:character-map name="b" use-character-maps="c"><xsl:output-character character="1" string="b"/></xsl:character-map>"#;
    let c = r#"<xsl:character-map name="c"><xsl:output-character character="1" string="c"/><xsl:output-character character="2" string="c"/><xsl:output-character character="3" string="c"/></xsl:character-map>"#;
    let d = r#"<xsl:character-map name="d"><xsl:output-character character="3" string="d"/></xsl:character-map>"#;
    for order in [
        [a, b, c, d],
        [d, c, b, a],
        [b, a, d, c],
        [c, a, d, b],
        [a, d, c, b],
    ] {
        assert_eq!(output(&order), "bcd", "{order:?}");
    }
}
