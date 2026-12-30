//! Integration tests for `oxixml canon`.

mod support;

use support::{Directory, TempFile, run, run_no_stdin};

#[test]
fn help_is_rendered() {
    let (status, stdout, stderr) = run_no_stdin(&["canon", "--help"]);
    assert_eq!(status, 0);
    assert!(stdout.contains("oxixml canon"));
    assert!(stderr.is_empty());
}

#[test]
fn happy_path_c14n_of_an_xml_file() {
    let input = TempFile::new("canon-c14n", "xml", "<a  ><b/></a>");
    let (status, stdout, stderr) = run_no_stdin(&["canon", "--algorithm", "c14n", input.path()]);
    assert_eq!(status, 0, "{stderr}");
    // Canonical XML normalizes attribute whitespace and expands an empty element to a matched
    // start/end tag pair.
    assert_eq!(stdout, "<a><b></b></a>");
}

#[test]
fn stdin_input_is_read_when_the_path_is_a_dash() {
    let (status, stdout, stderr) = run(&["canon", "--algorithm", "c14n", "-"], b"<a><b/></a>");
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(stdout, "<a><b></b></a>");
}

#[test]
fn exclusive_c14n_is_selectable() {
    let (status, stdout, stderr) = run(&["canon", "--algorithm", "exc-c14n", "-"], b"<a><b/></a>");
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(stdout, "<a><b></b></a>");
}

#[test]
fn c14n_1_1_is_selectable() {
    let (status, stdout, stderr) = run(&["canon", "--algorithm", "c14n11", "-"], b"<a><b/></a>");
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(stdout, "<a><b></b></a>");
}

#[test]
fn with_comments_keeps_comments_in_the_output() {
    let (status, stdout, stderr) = run(
        &["canon", "--algorithm", "c14n", "--with-comments", "-"],
        b"<a><!--hi--></a>",
    );
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("<!--hi-->"), "{stdout}");
}

#[test]
fn happy_path_rdfc10_canonicalizes_a_dataset() {
    let (status, stdout, stderr) = run(
        &["canon", "--algorithm", "rdfc10", "--from", "ntriples", "-"],
        b"<http://example.com/s> <http://example.com/p> <http://example.com/o> .\n",
    );
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("http://example.com/s"), "{stdout}");
    assert!(stdout.contains("http://example.com/p"), "{stdout}");
    assert!(stdout.contains("http://example.com/o"), "{stdout}");
}

#[test]
fn rdfc10_relabels_blank_nodes_deterministically() {
    let (status, stdout, stderr) = run(
        &["canon", "--algorithm", "rdfc10", "--from", "ntriples", "-"],
        b"_:b1 <http://example.com/p> <http://example.com/o> .\n",
    );
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("_:c14n0"), "{stdout}");
}

#[test]
fn missing_algorithm_is_a_usage_error() {
    let (status, stdout, stderr) = run_no_stdin(&["canon", "a.xml"]);
    assert_eq!(status, 1);
    assert!(stdout.is_empty());
    assert!(stderr.contains("--algorithm"));
}

#[test]
fn an_unknown_algorithm_is_a_usage_error() {
    let (status, _stdout, stderr) = run_no_stdin(&["canon", "--algorithm", "bogus", "a.xml"]);
    assert_eq!(status, 1);
    assert!(stderr.contains("bogus"));
}

#[test]
fn with_comments_together_with_rdfc10_is_a_usage_error() {
    let (status, _stdout, stderr) =
        run_no_stdin(&["canon", "--algorithm", "rdfc10", "--with-comments", "a.nt"]);
    assert_eq!(status, 1);
    assert!(stderr.contains("--with-comments"));
}

#[test]
fn from_together_with_an_xml_algorithm_is_a_usage_error() {
    let (status, _stdout, stderr) = run_no_stdin(&[
        "canon",
        "--algorithm",
        "c14n",
        "--from",
        "ntriples",
        "a.xml",
    ]);
    assert_eq!(status, 1);
    assert!(stderr.contains("--from"));
}

#[test]
fn xinclude_together_with_rdfc10_is_a_usage_error() {
    let (status, _stdout, stderr) =
        run_no_stdin(&["canon", "--algorithm", "rdfc10", "--xinclude", "a.nt"]);
    assert_eq!(status, 1);
    assert!(stderr.contains("--xinclude"));
}

#[test]
fn a_not_well_formed_input_is_a_processing_error() {
    let (status, stdout, stderr) = run(&["canon", "--algorithm", "c14n", "-"], b"<a><b></a>");
    assert_eq!(status, 2);
    assert!(stdout.is_empty());
    assert!(!stderr.is_empty());
}

/// The canonical form of `document` by `algorithm`, for which nothing is to be said on stderr.
fn canonical(algorithm: &str, document: &str) -> String {
    let (status, stdout, stderr) = run(
        &["canon", "--algorithm", algorithm, "-"],
        document.as_bytes(),
    );
    assert_eq!((status, stderr.as_str()), (0, ""), "{document}");
    stdout
}

/// Canonical XML 1.0 §3.3: default attributes, and the order of attributes and namespaces.
#[test]
fn the_example_on_start_and_end_tags_of_the_recommendation() {
    let document = r#"<!DOCTYPE doc [<!ATTLIST e9 attr CDATA "default">]>
<doc>
   <e1   />
   <e2   ></e2>
   <e3   name = "elem3"   id="elem3"   />
   <e4   name="elem4"   id="elem4"   ></e4>
   <e5 a:attr="out" b:attr="sorted" attr2="all" attr="I'm"
      xmlns:b="http://www.ietf.org"
      xmlns:a="http://www.w3.org"
      xmlns="http://example.org"/>
   <e6 xmlns="" xmlns:a="http://www.w3.org">
      <e7 xmlns="http://www.ietf.org">
         <e8 xmlns="" xmlns:a="http://www.w3.org">
            <e9 xmlns="" xmlns:a="http://www.ietf.org"/>
         </e8>
      </e7>
   </e6>
</doc>"#;
    let expected = r#"<doc>
   <e1></e1>
   <e2></e2>
   <e3 id="elem3" name="elem3"></e3>
   <e4 id="elem4" name="elem4"></e4>
   <e5 xmlns="http://example.org" xmlns:a="http://www.w3.org" xmlns:b="http://www.ietf.org" attr="I'm" attr2="all" b:attr="sorted" a:attr="out"></e5>
   <e6 xmlns:a="http://www.w3.org">
      <e7 xmlns="http://www.ietf.org">
         <e8 xmlns="">
            <e9 xmlns:a="http://www.ietf.org" attr="default"></e9>
         </e8>
      </e7>
   </e6>
</doc>"#;
    assert_eq!(canonical("c14n", document), expected);
}

/// Canonical XML 1.0 §3.4: attribute values are normalized by their type.
#[test]
fn the_example_on_character_modifications_of_the_recommendation() {
    let document = "<!DOCTYPE doc [\n<!ATTLIST normId id ID #IMPLIED>\n\
         <!ATTLIST normNames attr NMTOKENS #IMPLIED>\n]>\n<doc>\n   \
         <text>First line&#x0d;&#10;Second line</text>\n   <value>&#x32;</value>\n   \
         <compute><![CDATA[value>\"0\" && value<\"10\" ?\"valid\":\"error\"]]></compute>\n   \
         <compute expr='value>\"0\" &amp;&amp; value&lt;\"10\" ?\"valid\":\"error\"'>valid</compute>\n   \
         <norm attr=' &apos;   &#x20;&#13;&#xa;&#9;   &apos; '/>\n   \
         <normNames attr='   A   &#x20;&#13;&#xa;&#9;   B   '/>\n   \
         <normId id=' &apos;   &#x20;&#13;&#xa;&#9;   &apos; '/>\n</doc>";
    let expected = "<doc>\n   <text>First line&#xD;\nSecond line</text>\n   <value>2</value>\n   \
         <compute>value&gt;\"0\" &amp;&amp; value&lt;\"10\" ?\"valid\":\"error\"</compute>\n   \
         <compute expr=\"value>&quot;0&quot; &amp;&amp; value&lt;&quot;10&quot; ?&quot;valid&quot;:&quot;error&quot;\">valid</compute>\n   \
         <norm attr=\" '    &#xD;&#xA;&#x9;   ' \"></norm>\n   \
         <normNames attr=\"A &#xD;&#xA;&#x9; B\"></normNames>\n   \
         <normId id=\"' &#xD;&#xA;&#x9; '\"></normId>\n</doc>";
    assert_eq!(canonical("c14n", document), expected);
}

/// What `xmllint --c14n` and `--exc-c14n` of libxml2 write for the same documents.
#[test]
fn what_the_internal_subset_declares_is_part_of_the_canonical_form() {
    for (document, inclusive, exclusive) in [
        (
            "<!DOCTYPE a [<!ATTLIST a t NMTOKENS #IMPLIED xmlns:p CDATA 'urn:p' p:q CDATA 'v'>
             <!ATTLIST a xml:space (default|preserve) 'preserve'>]><a t='  x   y '/>",
            "<a xmlns:p=\"urn:p\" t=\"x y\" xml:space=\"preserve\" p:q=\"v\"></a>",
            "<a xmlns:p=\"urn:p\" t=\"x y\" xml:space=\"preserve\" p:q=\"v\"></a>",
        ),
        (
            "<!DOCTYPE a [<!ENTITY % d \"<!ATTLIST a pe CDATA 'by a parameter entity'>\"> %d;]><a/>",
            "<a pe=\"by a parameter entity\"></a>",
            "<a pe=\"by a parameter entity\"></a>",
        ),
        (
            "<!DOCTYPE a [<!ENTITY e 'one &f; two'><!ENTITY f '<b/>'>
             <!ATTLIST b xmlns CDATA 'urn:b' xmlns:u CDATA 'urn:u'>]><a>&e;</a>",
            "<a>one <b xmlns=\"urn:b\" xmlns:u=\"urn:u\"></b> two</a>",
            "<a>one <b xmlns=\"urn:b\"></b> two</a>",
        ),
    ] {
        assert_eq!(canonical("c14n", document), inclusive);
        assert_eq!(canonical("c14n11", document), inclusive);
        assert_eq!(canonical("exc-c14n", document), exclusive);
    }
}

const CATALOG: &str = r#"<catalog xmlns="urn:oasis:names:tc:entity:xmlns:xml:catalog">
  <public publicId="-//Example//DTD A//EN" uri="dtd/a.dtd"/>
  <systemSuffix systemIdSuffix="text.ent" uri="text.ent"/>
</catalog>"#;

/// `a.dtd` refers to a file beside it, which the catalog need not name.
fn external_files(label: &str) -> (Directory, String) {
    let files = Directory::new(label);
    files.file(
        "dtd/a.dtd",
        "<!ENTITY % common SYSTEM 'common.ent'> %common;\n<!ENTITY e 'from the external subset'>",
    );
    files.file(
        "dtd/common.ent",
        "<!ATTLIST a b CDATA 'ext' t NMTOKENS #IMPLIED id ID #IMPLIED>",
    );
    files.file("text.ent", "<?xml encoding='UTF-8'?><a>text</a>");
    let catalog = files.file("catalog.xml", CATALOG);
    (files, catalog)
}

const EXTERNAL: &str = "PUBLIC '-//Example//DTD A//EN' 'a.dtd'";

#[test]
fn an_external_dtd_that_the_catalog_names_is_read() {
    let (files, catalog) = external_files("canon-catalog");
    let input = files.file(
        "in.xml",
        &format!("<!DOCTYPE a {EXTERNAL} [<!ENTITY x SYSTEM 'text.ent'>]><a t=' x  y '>&e;&x;</a>"),
    );
    let arguments = [
        "canon",
        "--algorithm",
        "c14n",
        "--catalog",
        &catalog,
        &input,
    ];
    let (status, stdout, stderr) = run_no_stdin(&arguments);
    assert_eq!((status, stderr.as_str()), (0, ""));
    assert_eq!(
        stdout,
        "<a b=\"ext\" t=\"x y\">from the external subset<a b=\"ext\">text</a></a>"
    );
}

/// Without it the canonical form may lack something. A document that says that it does not need it
/// (XML 1.0 §2.9) may be wrong, and then another program gets another hash from it.
#[test]
fn an_external_dtd_that_is_not_read_is_a_warning() {
    let (files, _) = external_files("canon-no-catalog");
    let document = format!("<!DOCTYPE a {EXTERNAL}><a/>");
    // The DTD beside the document is not read either.
    files.file("a.dtd", "<!ATTLIST a b CDATA 'beside'>");
    let input = files.file("in.xml", &document);
    let (status, stdout, stderr) = run_no_stdin(&["canon", "--algorithm", "c14n", &input]);
    assert_eq!((status, stdout.as_str()), (0, "<a></a>"));
    assert_eq!(
        stderr,
        format!(
            "oxixml canon: warning: {input}: the external subset `a.dtd` is not read (no --catalog \
             names a file for it), so attributes that it gives a default value are missing\n"
        )
    );
    let (status, _, stderr) = run_no_stdin(&["canon", "--quiet", "--algorithm", "c14n", &input]);
    assert_eq!((status, stderr.as_str()), (0, ""));

    let standalone = "<?xml version='1.0' standalone='yes'?>";
    let external = "<!DOCTYPE a [<!ENTITY % x SYSTEM 'x.ent'>%x;<!ATTLIST a b CDATA 'c'>]><a/>";
    for (document, canonical, warning) in [
        (
            format!("{standalone}{document}"),
            "<a></a>",
            "the external subset `a.dtd` is not read (no --catalog names a file for it), but a \
             document with standalone=\"yes\" should not need it",
        ),
        (
            external.to_owned(),
            "<a></a>",
            "the external parameter entity `x.ent` is not read (no --catalog names a file for it), \
             so attributes that it, or a declaration after it, gives a default value are missing",
        ),
        (
            format!("{standalone}{external}"),
            "<a b=\"c\"></a>",
            "the external parameter entity `x.ent` is not read (no --catalog names a file for it), \
             but a document with standalone=\"yes\" should not need it",
        ),
        (
            "<!DOCTYPE a [%x;<!ATTLIST a b CDATA 'c'>]><a/>".to_owned(),
            "<a></a>",
            "the parameter entity `%x;` is not declared, so the attributes and entities declared \
             after it are not used",
        ),
    ] {
        let (status, stdout, stderr) =
            run(&["canon", "--algorithm", "c14n", "-"], document.as_bytes());
        assert_eq!((status, stdout.as_str()), (0, canonical), "{document}");
        assert_eq!(
            stderr,
            format!("oxixml canon: warning: <stdin>: {warning}\n")
        );
    }
}

/// A reference within the external subset may be to an entity that nothing declares, whatever the
/// document says about itself (XML 1.0 §4.1, VC: Entity Declared).
#[test]
fn a_parameter_entity_that_is_not_declared_is_a_warning_in_a_standalone_document_as_well() {
    let files = Directory::new("canon-undeclared");
    files.file("a.dtd", "%x;<!ATTLIST a b CDATA 'c'>");
    let catalog = files.file(
        "catalog.xml",
        &CATALOG.replace("uri=\"dtd/a.dtd\"", "uri=\"a.dtd\""),
    );
    let input = files.file(
        "in.xml",
        &format!("<?xml version='1.0' standalone='yes'?><!DOCTYPE a {EXTERNAL}><a/>"),
    );
    let arguments = [
        "canon",
        "--algorithm",
        "c14n",
        "--catalog",
        &catalog,
        &input,
    ];
    let (status, stdout, stderr) = run_no_stdin(&arguments);
    assert_eq!((status, stdout.as_str()), (0, "<a b=\"c\"></a>"));
    assert_eq!(
        stderr,
        format!(
            "oxixml canon: warning: {input}: the parameter entity `%x;` is not declared, but a \
             document with standalone=\"yes\" should not need it\n"
        )
    );
}

/// A default value is written out at each element. Three thousand elements that take six
/// characters each make 60 MB of this document.
#[test]
fn a_document_that_its_dtd_makes_very_much_longer_is_refused() {
    let document = |value: usize, elements: usize| {
        let value = "v".repeat(value);
        let elements = "<a/>".repeat(elements);
        format!("<!DOCTYPE d [<!ATTLIST a b CDATA '{value}'>]><d>{elements}</d>")
    };
    let canon = |document: &str| run(&["canon", "--algorithm", "c14n", "-"], document.as_bytes());
    let bomb = document(20_000, 3_000);
    let (status, stdout, stderr) = canon(&bomb);
    assert_eq!((status, stdout.as_str()), (2, ""));
    let limit = 10 * 1024 * 1024 + 100 * bomb.len();
    let message =
        format!("<stdin>: total expansion size limit of {limit} characters exceeded (at line 1");
    assert!(stderr.contains(&message), "{stderr}");

    // An attribute of 300 characters at each of many small elements is nothing unusual: there are
    // DTDs that declare the namespaces of a document so.
    let elements = 50_000;
    let (status, stdout, stderr) = canon(&document(300, elements));
    assert_eq!((status, stderr.as_str()), (0, ""));
    let length = "<d></d>".len() + elements * ("<a b=\"\"></a>".len() + 300);
    assert_eq!(stdout.len(), length);
}

#[test]
fn an_entity_that_is_not_known_is_an_error() {
    for (document, message) in [
        (
            format!("<!DOCTYPE a {EXTERNAL}><a>&e;</a>"),
            "<stdin>: general entity `&e;` is not declared (at line 1, column 55)",
        ),
        (
            "<!DOCTYPE a [<!ENTITY e SYSTEM 'e.ent'>]><a>&e;</a>".to_owned(),
            "external entity `e.ent` could not be read: no --catalog names a file for it",
        ),
    ] {
        let (status, stdout, stderr) =
            run(&["canon", "--algorithm", "c14n", "-"], document.as_bytes());
        assert_eq!((status, stdout.as_str()), (2, ""), "{stderr}");
        assert!(stderr.contains(message), "{stderr}");
    }
}

/// The line and column are those of the document, not those of what its entities make of it.
#[test]
fn a_document_with_a_dtd_that_is_not_well_formed_is_an_error_with_its_place() {
    for (document, message) in [
        (
            "<!DOCTYPE a [<!ENTITY e 'long text'>]>\n<a>&e;<b></a>",
            "error: <stdin>:2:10: XML parse error: ill-formed document: expected `</b>`",
        ),
        (
            "<!DOCTYPE a [<!ENTITY e 'long text'>]>\n<a>&e;<p:b/></a>",
            "<stdin>:2:7: XML parse error: unknown namespace prefix",
        ),
        (
            "<!DOCTYPE a [<!ENTITY e '<p:b/>'>]>\n<a>&e;</a>",
            "error: <stdin>: XML parse error: unknown namespace prefix",
        ),
    ] {
        let (status, stdout, stderr) =
            run(&["canon", "--algorithm", "c14n", "-"], document.as_bytes());
        assert_eq!((status, stdout.as_str()), (2, ""), "{document}: {stderr}");
        assert!(stderr.contains(message), "{document}: {stderr}");
    }
}

/// XInclude 1.0 §4.2: a document that is included is parsed with its own DTD.
#[test]
fn a_document_that_is_included_has_what_its_dtd_declares() {
    let (files, catalog) = external_files("canon-xinclude");
    let include = "xmlns:xi='http://www.w3.org/2001/XInclude'";
    files.file(
        "part.xml",
        &format!("<!DOCTYPE a {EXTERNAL}><a><a id=' i '>&e;</a></a>"),
    );
    let input = files.file(
        "in.xml",
        &format!("<d {include}><xi:include href='part.xml' xpointer='i'/></d>"),
    );
    let arguments = [
        "canon",
        "--algorithm",
        "exc-c14n",
        "--xinclude",
        "--catalog",
        &catalog,
        &input,
    ];
    let (status, stdout, stderr) = run_no_stdin(&arguments);
    assert_eq!((status, stderr.as_str()), (0, ""));
    assert!(
        stdout.starts_with("<d><a b=\"ext\" id=\"i\" xml:base=")
            && stdout.ends_with(">from the external subset</a></d>"),
        "{stdout}"
    );

    // Neither is the entity unknown nor its fallback taken: the document cannot be read.
    files.file("part.xml", "<!DOCTYPE a [%x;]><a>&unknown;</a>");
    let input = files.file(
        "in.xml",
        &format!("<d {include}><xi:include href='part.xml'><xi:fallback/></xi:include></d>"),
    );
    let (status, stdout, stderr) =
        run_no_stdin(&["canon", "--algorithm", "c14n", "--xinclude", &input]);
    assert_eq!((status, stdout.as_str()), (2, ""));
    assert!(
        stderr.contains("part.xml: general entity `&unknown;` is not declared"),
        "{stderr}"
    );
}

/// The `href` is relative to the entity, whose place is not known any more when it is resolved.
#[test]
fn an_include_in_an_external_entity_is_refused_rather_than_resolved_elsewhere() {
    let (files, catalog) = external_files("canon-xinclude-entity");
    files.file(
        "text.ent",
        "<i:include xmlns:i='http://www.w3.org/2001/XInclude' href='part.xml'/>",
    );
    let input = files.file(
        "in.xml",
        "<!DOCTYPE a [<!ENTITY x SYSTEM 'text.ent'>]><a>&x;</a>",
    );
    let arguments = [
        "canon",
        "--algorithm",
        "c14n",
        "--catalog",
        &catalog,
        &input,
    ];
    assert_eq!(run_no_stdin(&arguments).0, 0, "without --xinclude");
    let arguments = [&arguments[..5], &["--xinclude", &input]].concat();
    let (status, stdout, stderr) = run_no_stdin(&arguments);
    assert_eq!((status, stdout.as_str()), (2, ""));
    assert!(stderr.contains("an `include` element"), "{stderr}");
}

/// Ten thousand references are the limit of the other commands.
#[test]
fn a_document_may_refer_to_an_entity_as_often_as_it_likes() {
    let document = format!(
        "<!DOCTYPE a [<!ENTITY e 'x'>]><a>{}</a>",
        "&e;".repeat(30_000)
    );
    assert_eq!(
        canonical("c14n", &document),
        format!("<a>{}</a>", "x".repeat(30_000))
    );
}
