//! Documents written out as ones that need no DTD: what a processor that has read the DTD tells of
//! them (XML 1.0 §3.3.2, §3.3.3, §4.4).

use oxixml_dtd::{
    DocumentExpander, DtdErrorKind, EntityResolver, Error, ExpandedDocument, ExpansionLimits,
    MemoryResolver, ResolveRequest, ResolvedEntity, ResolverError,
};

const FILES: [(&str, &str); 5] = [
    (
        "a.dtd",
        "<!ATTLIST a b CDATA 'ext' t NMTOKENS #IMPLIED>\r\n<!ENTITY e 'from the external subset'>
         <!ENTITY x SYSTEM 'x.ent'>",
    ),
    ("x.ent", "<?xml encoding='UTF-8'?><a/>\r\none"),
    ("unclosed.ent", "<a>"),
    (
        "nested.dtd",
        "<!ENTITY % gone SYSTEM 'gone.ent'> %gone; <!ENTITY late 'late'>",
    ),
    (
        "latin.ent",
        "<?xml version='1.0' encoding='ISO-8859-1'?>\u{e9}",
    ),
];

fn expand(document: &str) -> Result<ExpandedDocument, Error> {
    let mut resolver = MemoryResolver::new();
    for (name, text) in FILES {
        resolver.insert(name, text);
    }
    DocumentExpander::new()
        .with_resolver(Box::new(resolver))
        .expand_str(document)
}

fn text(document: &str) -> String {
    match expand(document) {
        Ok(expanded) => expanded.into_parts().0,
        Err(error) => panic!("{document}: {error}"),
    }
}

fn refused(document: &str) -> Error {
    match expand(document) {
        Ok(expanded) => panic!("{document}: {}", expanded.text()),
        Err(error) => error,
    }
}

#[test]
fn defaults_are_added_and_tokens_separated_by_one_space() {
    assert_eq!(
        text(
            "<!DOCTYPE a [<!ATTLIST a t NMTOKENS #IMPLIED u CDATA #IMPLIED r CDATA #REQUIRED
             xmlns:p CDATA 'urn:p' p:q CDATA #FIXED 'v'>
             <!ATTLIST a xml:space (default|preserve) 'preserve' t CDATA 'later'>]>
             <a t='  x \n  y ' u='  x \n  y '><a p:q=\"v\"/></a>"
        )
        .trim_start(),
        "<a t=\"x y\" u=\"  x    y \" xmlns:p=\"urn:p\" p:q=\"v\" xml:space=\"preserve\">\
         <a p:q=\"v\" xmlns:p=\"urn:p\" xml:space=\"preserve\"></a></a>"
    );
}

/// The `xmlns` of a prefix may have any type (Namespaces in XML does not say otherwise), and the
/// spaces of a tokenized one are gone before it is a name of a namespace.
#[test]
fn a_namespace_declaration_is_an_attribute_like_any_other() {
    assert_eq!(
        text("<!DOCTYPE a [<!ATTLIST a xmlns:p NMTOKEN #IMPLIED>]><a xmlns:p=' urn:p '/>"),
        "<a xmlns:p=\"urn:p\"></a>"
    );
}

#[test]
fn declarations_in_parameter_entities_and_in_the_external_subset_count() {
    assert_eq!(
        text(
            "<!DOCTYPE a [<!ENTITY % d \"<!ATTLIST a pe CDATA 'by a parameter entity'>\"> %d;]><a/>"
        ),
        "<a pe=\"by a parameter entity\"></a>"
    );
    assert_eq!(
        text("<!DOCTYPE a SYSTEM 'a.dtd'><a t=' x  y '>&e;</a>"),
        "<a t=\"x y\" b=\"ext\">from the external subset</a>"
    );
    assert_eq!(
        text("<!DOCTYPE a SYSTEM 'a.dtd' [<!ATTLIST a b CDATA 'int'>]><a/>"),
        "<a b=\"int\"></a>",
        "the internal subset comes first"
    );
}

#[test]
fn the_text_of_an_entity_takes_the_place_of_the_reference() {
    assert_eq!(
        text(
            "<!DOCTYPE a [<!ENTITY e 'one &f; two'><!ENTITY f '<b/>'><!ENTITY g '&h;&#38;lt;'>
             <!ENTITY h 'h '>]><a c='&g;'>&e;</a>"
        ),
        "<a c=\"h &lt;\">one <b></b> two</a>"
    );
}

#[test]
fn an_external_entity_loses_its_text_declaration_and_its_line_ends_become_one() {
    assert_eq!(
        text("<!DOCTYPE c SYSTEM 'a.dtd'><c>&x;&x;</c>"),
        "<c><a b=\"ext\"></a>\none<a b=\"ext\"></a>\none</c>"
    );
    assert_eq!(
        text("<!DOCTYPE c [<!ENTITY l SYSTEM 'latin.ent'>]><c>&l;</c>"),
        "<c>\u{e9}</c>"
    );
}

/// XML 1.0 §2.11 and §3.3.3: what is written as a character reference is no line end, and no white
/// space of the value; written out, it needs a reference again.
#[test]
fn a_character_that_a_reference_stands_for_is_written_as_one_where_it_must() {
    assert_eq!(
        text(
            "<!DOCTYPE a [<!ENTITY cr 'x&#13;y'>]>\r\n<a b='&#9;&#10;&#13;&#34;&#39;&cr;' c='\t\r\n'>\
             \r\n&#13;&cr;\t<![CDATA[<&]]>]]&#62;&#38;</a>"
        ),
        "\n<a b=\"&#9;&#10;&#13;&#34;'x y\" c=\"  \">\n&#13;x&#13;y\t&lt;&amp;]]&gt;&amp;</a>"
    );
}

/// `]]` and `>` may come from different places, where `]]>` could not be written.
#[test]
fn no_end_of_a_cdata_section_comes_about() {
    assert_eq!(
        text("<!DOCTYPE a [<!ENTITY e '> x'>]><a>]]&e;</a>"),
        "<a>]]&gt; x</a>"
    );
}

#[test]
fn comments_and_processing_instructions_stay_where_they_are() {
    assert_eq!(
        text(
            "<?xml version='1.0' encoding='UTF-8'?><!-- a\r\n<b> & --><!DOCTYPE a [<!-- no -->
             <!ENTITY e '<!--in--><?p d ?>'>]><?q?><a>&e;</a><!--end-->"
        ),
        "<!-- a\n<b> & --><?q?><a><!--in--><?p d ?></a><!--end-->"
    );
    // A carriage return would be read as a line feed there, and has no reference.
    for entity in ["<!--a&#13;b-->", "<?p a&#13;b?>"] {
        let error = refused(&format!("<!DOCTYPE a [<!ENTITY e '{entity}'>]><a>&e;</a>"));
        assert!(
            matches!(&error, Error::Xml(message) if message.contains("cannot be written")),
            "{error}"
        );
    }
}

/// XML 1.1 §2.2 and §2.11.
#[test]
fn a_document_of_xml_1_1_stays_one() {
    assert_eq!(
        text(
            "<?xml version='1.1'?><!DOCTYPE a [<!ENTITY e '&#x7;&#x85;&#x2028;'>]>\
             <a b='&#x85;\u{85}'>&e;\u{85}\u{2028}&#x1;</a>"
        ),
        "<?xml version=\"1.1\"?><a b=\"&#133; \">&#7;&#133;&#8232;\n\n&#1;</a>"
    );
}

#[test]
fn a_document_without_a_dtd_is_written_out_all_the_same() {
    let expanded = expand("<a b=' x ' >&lt;<b/></a >").expect("well-formed");
    assert_eq!(expanded.text(), "<a b=\" x \">&lt;<b></b></a>");
    assert!(expanded.dtd().is_empty());
}

/// XML 1.0 §5.1: what a processor that does not validate does without what it has not read.
#[test]
fn what_is_not_there_matters_only_where_the_document_needs_it() {
    let expanded = expand("<!DOCTYPE a SYSTEM 'gone.dtd' [<!ATTLIST a b CDATA 'x'>]><a/>")
        .expect("needs nothing of it");
    assert_eq!(expanded.text(), "<a b=\"x\"></a>");
    assert!(expanded.dtd().has_left_out_entities());

    for (document, entity) in [
        ("<!DOCTYPE a SYSTEM 'gone.dtd'><a>&e;</a>", "e"),
        ("<!DOCTYPE a SYSTEM 'gone.dtd'><a b='&e;'/>", "e"),
        ("<!DOCTYPE a SYSTEM 'nested.dtd'><a>&late;</a>", "late"),
        (
            "<!DOCTYPE a SYSTEM 'gone.dtd' [<!ATTLIST a b CDATA '[&e;]'>]><a/>",
            "e",
        ),
    ] {
        let error = refused(document);
        assert!(
            matches!(&error, Error::Dtd(error)
                if matches!(error.kind(), DtdErrorKind::UndeclaredGeneralEntity(name) if name == entity)),
            "{document}: {error}"
        );
    }
    // The attribute is there: its default does not matter.
    assert_eq!(
        text("<!DOCTYPE a SYSTEM 'gone.dtd' [<!ATTLIST a b CDATA '[&e;]'>]><a b='c'/>"),
        "<a b=\"c\"></a>"
    );
    let error = refused("<!DOCTYPE a [<!ENTITY e SYSTEM 'gone.ent'>]><a>&e;</a>");
    assert!(
        matches!(&error, Error::Dtd(error)
            if matches!(error.kind(), DtdErrorKind::ExternalEntityDenied { system_id } if system_id == "gone.ent")),
        "{error}"
    );
}

#[test]
fn what_is_not_well_formed_is_refused() {
    for document in [
        "<!DOCTYPE a [<!ENTITY e '<b>'>]><a>&e;</b></a>",
        "<!DOCTYPE a [<!ENTITY e SYSTEM 'unclosed.ent'>]><a>&e;</a></a>",
        "<!DOCTYPE a [<!ENTITY e 'x'>]><a>&e;",
        "<a>&e;</a>",
        "<?xml version='1.0' standalone='yes'?><!DOCTYPE a SYSTEM 'a.dtd'><a>&e;</a>",
        "<!DOCTYPE a [<!ENTITY e '&#60;'>]><a b='&e;'/>",
        "<!DOCTYPE a [<!NOTATION n SYSTEM 'n'><!ENTITY e SYSTEM 'e' NDATA n>]><a>&e;</a>",
        "<!DOCTYPE a [<!ENTITY e '&f;'><!ENTITY f '&e;'>]><a>&e;</a>",
    ] {
        refused(document);
    }
}

#[test]
fn an_expansion_bomb_is_refused_and_a_higher_limit_reads_a_long_document() {
    let mut entities = String::from("<!ENTITY e0 'x'>");
    for i in 1..12 {
        let inner = format!("&e{};", i - 1).repeat(10);
        entities.push_str(&format!("<!ENTITY e{i} '{inner}'>"));
    }
    let bomb = refused(&format!("<!DOCTYPE a [{entities}]><a>&e11;</a>"));
    assert!(
        matches!(&bomb, Error::Dtd(error) if error.is_expansion_limit()),
        "{bomb}"
    );

    let references = 20_000;
    let long = format!(
        "<!DOCTYPE a [<!ENTITY e 'x'>]><a>{}</a>",
        "&e;".repeat(references)
    );
    assert!(matches!(&refused(&long), Error::Dtd(error) if error.is_expansion_limit()));
    let mut expander = DocumentExpander::new().with_limits(ExpansionLimits {
        max_expansions: references,
        ..ExpansionLimits::DEFAULT
    });
    let expanded = expander.expand_str(&long).expect("within the limits");
    assert_eq!(expanded.text().len(), references + "<a></a>".len());
    assert_eq!(expander.budget().expansions(), references);
}

/// No entity is needed to make a long document of a short one.
#[test]
fn what_the_attributes_from_the_dtd_add_counts_towards_the_size() {
    let value = "\u{e9}".repeat(99);
    let document = |elements: &str| {
        format!("<!DOCTYPE d [<!ATTLIST a b CDATA '{value}' c CDATA #IMPLIED>]><d>{elements}</d>")
    };
    let mut expander = DocumentExpander::new().with_limits(ExpansionLimits {
        max_expansions: 0,
        max_expanded_size: 1_000,
        ..ExpansionLimits::DEFAULT
    });
    for within in ["<a/>".repeat(10), "<a b='' c='c'/>".repeat(1_000)] {
        expander
            .expand_str(&document(&within))
            .expect("within the limits");
    }
    assert_eq!(expander.budget().expanded_size(), 0, "nothing was added");
    let error = expander
        .expand_str(&document(&"<a/>".repeat(11)))
        .expect_err("1,100 characters, each `b` with 99 of its value");
    assert!(
        matches!(&error, Error::Dtd(error) if error.is_expansion_limit()),
        "{error}"
    );
}

/// Files whose names have a directory, found beside the file that refers to them.
struct Directories;

impl EntityResolver for Directories {
    fn resolve(&mut self, request: &ResolveRequest<'_>) -> Result<ResolvedEntity, ResolverError> {
        let directory = request.base.and_then(|base| base.rsplit_once('/'));
        let path = match directory {
            Some((directory, _)) => format!("{directory}/{}", request.system_id),
            None => request.system_id.to_owned(),
        };
        let text = match path.as_str() {
            "one/a.dtd" => {
                "<!ENTITY % inner \"<!ENTITY e SYSTEM 'e.ent'>\">
                 <!ENTITY % name SYSTEM 'two/name.ent'>
                 <!ENTITY f SYSTEM %name;>
                 <!ENTITY % rest SYSTEM 'two/rest.ent'>
                 <!ENTITY g SYSTEM %rest;"
            }
            "one/two/name.ent" => "'f.ent'",
            "one/two/rest.ent" => "'g.ent'>",
            name if name.ends_with(".ent") => &format!("[{path}]"),
            _ => return Err(ResolverError::Unavailable("no such file".to_owned())),
        };
        Ok(ResolvedEntity {
            text: text.to_owned(),
            base: Some(path),
        })
    }
}

/// XML 1.0 §4.2.2: a system identifier is relative to "the external entity containing the '<' which
/// starts the declaration, at the point when it is parsed as a declaration".
#[test]
fn an_entity_is_looked_for_where_its_declaration_begins() {
    let mut expander = DocumentExpander::new().with_resolver(Box::new(Directories));
    let mut text = |document: &str| match expander.expand_str(document) {
        Ok(expanded) => expanded.into_parts().0,
        Err(error) => panic!("{document}: {error}"),
    };
    // Declared in `one/a.dtd`, `inner` becomes a declaration here.
    assert_eq!(
        text("<!DOCTYPE a [<!ENTITY % dtd SYSTEM 'one/a.dtd'> %dtd; %inner;]><a>&e;</a>"),
        "<a>[e.ent]</a>"
    );
    assert_eq!(
        text("<!DOCTYPE a SYSTEM 'one/a.dtd'><a>&f;&g;</a>"),
        "<a>[one/f.ent][one/g.ent]</a>"
    );
}
