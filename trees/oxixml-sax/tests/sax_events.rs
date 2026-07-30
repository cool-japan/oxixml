//! Integration tests that assert exact SAX callback sequences for
//! representative documents, plus locator-accuracy tests for the
//! [`ErrorHandler`].

use std::cell::RefCell;
use std::rc::Rc;

use oxixml_sax::{
    Attributes, ContentHandler, ErrorHandler, Feature, Handlers, LexicalHandler, SaxParseException,
    XMLReader,
};

/// A shared transcript of formatted event lines. [`ContentHandler`] and
/// [`LexicalHandler`] are separate slots in [`Handlers`] (so that unrelated
/// handler objects never need to alias each other's `&mut` access), so a test
/// that wants callbacks from *both* traits interleaved into one ordered log
/// funnels them through a shared, reference-counted, interior-mutable
/// [`EventLog`] instead of a single object implementing both traits directly.
#[derive(Clone, Default)]
struct EventLog(Rc<RefCell<Vec<String>>>);

impl EventLog {
    fn push(&self, event: String) {
        self.0.borrow_mut().push(event);
    }

    fn snapshot(&self) -> Vec<String> {
        self.0.borrow().clone()
    }
}

struct ContentRecorder(EventLog);

impl ContentHandler for ContentRecorder {
    fn start_document(&mut self) -> Result<(), oxixml_sax::SaxError> {
        self.0.push("StartDocument".to_string());
        Ok(())
    }

    fn end_document(&mut self) -> Result<(), oxixml_sax::SaxError> {
        self.0.push("EndDocument".to_string());
        Ok(())
    }

    fn start_prefix_mapping(
        &mut self,
        prefix: Option<&str>,
        uri: &str,
    ) -> Result<(), oxixml_sax::SaxError> {
        self.0
            .push(format!("StartPrefixMapping({:?}, {uri})", prefix));
        Ok(())
    }

    fn end_prefix_mapping(&mut self, prefix: Option<&str>) -> Result<(), oxixml_sax::SaxError> {
        self.0.push(format!("EndPrefixMapping({:?})", prefix));
        Ok(())
    }

    fn start_element(
        &mut self,
        uri: Option<&str>,
        local_name: &str,
        qname: &str,
        attributes: &Attributes,
    ) -> Result<(), oxixml_sax::SaxError> {
        let attrs: Vec<String> = attributes
            .iter()
            .map(|a| format!("{}={:?}", a.qname, a.value))
            .collect();
        self.0.push(format!(
            "StartElement({:?}, {local_name}, {qname}, [{}])",
            uri,
            attrs.join(", ")
        ));
        Ok(())
    }

    fn end_element(
        &mut self,
        uri: Option<&str>,
        local_name: &str,
        qname: &str,
    ) -> Result<(), oxixml_sax::SaxError> {
        self.0
            .push(format!("EndElement({:?}, {local_name}, {qname})", uri));
        Ok(())
    }

    fn characters(&mut self, text: &str) -> Result<(), oxixml_sax::SaxError> {
        self.0.push(format!("Characters({text:?})"));
        Ok(())
    }

    fn processing_instruction(
        &mut self,
        target: &str,
        data: &str,
    ) -> Result<(), oxixml_sax::SaxError> {
        self.0.push(format!("PI({target}, {data:?})"));
        Ok(())
    }

    fn skipped_entity(&mut self, name: &str) -> Result<(), oxixml_sax::SaxError> {
        self.0.push(format!("SkippedEntity({name})"));
        Ok(())
    }
}

struct LexicalRecorder(EventLog);

impl LexicalHandler for LexicalRecorder {
    fn comment(&mut self, text: &str) -> Result<(), oxixml_sax::SaxError> {
        self.0.push(format!("Comment({text:?})"));
        Ok(())
    }

    fn start_cdata(&mut self) -> Result<(), oxixml_sax::SaxError> {
        self.0.push("StartCData".to_string());
        Ok(())
    }

    fn end_cdata(&mut self) -> Result<(), oxixml_sax::SaxError> {
        self.0.push("EndCData".to_string());
        Ok(())
    }
}

fn record(xml: &str) -> Vec<String> {
    let log = EventLog::default();
    let mut content = ContentRecorder(log.clone());
    let mut lexical = LexicalRecorder(log.clone());
    {
        let mut handlers = Handlers::new()
            .with_content(&mut content)
            .with_lexical(&mut lexical);
        XMLReader::new()
            .parse_str(xml, &mut handlers)
            .expect("well-formed document parses");
    }
    log.snapshot()
}

#[test]
fn simple_element_with_attribute_and_text() {
    let events = record(r#"<greeting lang="en">hello</greeting>"#);
    assert_eq!(
        events,
        vec![
            "StartDocument".to_string(),
            r#"StartElement(None, greeting, greeting, [lang="en"])"#.to_string(),
            r#"Characters("hello")"#.to_string(),
            "EndElement(None, greeting, greeting)".to_string(),
            "EndDocument".to_string(),
        ]
    );
}

#[test]
fn nested_namespaces_and_prefix_mapping_scope() {
    let xml = r#"<a:root xmlns:a="urn:a"><b xmlns="urn:default"><a:leaf/></b></a:root>"#;
    let events = record(xml);
    assert_eq!(
        events,
        vec![
            "StartDocument".to_string(),
            r#"StartPrefixMapping(Some("a"), urn:a)"#.to_string(),
            r#"StartElement(Some("urn:a"), root, a:root, [])"#.to_string(),
            r#"StartPrefixMapping(None, urn:default)"#.to_string(),
            r#"StartElement(Some("urn:default"), b, b, [])"#.to_string(),
            r#"StartElement(Some("urn:a"), leaf, a:leaf, [])"#.to_string(),
            r#"EndElement(Some("urn:a"), leaf, a:leaf)"#.to_string(),
            r#"EndElement(Some("urn:default"), b, b)"#.to_string(),
            "EndPrefixMapping(None)".to_string(),
            r#"EndElement(Some("urn:a"), root, a:root)"#.to_string(),
            r#"EndPrefixMapping(Some("a"))"#.to_string(),
            "EndDocument".to_string(),
        ]
    );
}

#[test]
fn cdata_is_distinguished_from_plain_characters() {
    let xml = "<doc>plain <![CDATA[<raw> & unescaped]]> text</doc>";
    let events = record(xml);
    assert_eq!(
        events,
        vec![
            "StartDocument".to_string(),
            "StartElement(None, doc, doc, [])".to_string(),
            r#"Characters("plain ")"#.to_string(),
            "StartCData".to_string(),
            r#"Characters("<raw> & unescaped")"#.to_string(),
            "EndCData".to_string(),
            r#"Characters(" text")"#.to_string(),
            "EndElement(None, doc, doc)".to_string(),
            "EndDocument".to_string(),
        ]
    );
}

#[test]
fn comments_and_processing_instructions() {
    let xml = "<?xml version=\"1.0\"?>\n<?style href=\"a.css\"?><doc><!--note--></doc>";
    let events = record(xml);
    assert_eq!(
        events,
        vec![
            "StartDocument".to_string(),
            r#"Characters("\n")"#.to_string(),
            r#"PI(style, "href=\"a.css\"")"#.to_string(),
            "StartElement(None, doc, doc, [])".to_string(),
            r#"Comment("note")"#.to_string(),
            "EndElement(None, doc, doc)".to_string(),
            "EndDocument".to_string(),
        ]
    );
}

#[test]
fn mixed_content_interleaves_elements_and_text() {
    let xml = "<p>a<b>bold</b>c</p>";
    let events = record(xml);
    assert_eq!(
        events,
        vec![
            "StartDocument".to_string(),
            "StartElement(None, p, p, [])".to_string(),
            r#"Characters("a")"#.to_string(),
            "StartElement(None, b, b, [])".to_string(),
            r#"Characters("bold")"#.to_string(),
            "EndElement(None, b, b)".to_string(),
            r#"Characters("c")"#.to_string(),
            "EndElement(None, p, p)".to_string(),
            "EndDocument".to_string(),
        ]
    );
}

#[test]
fn predefined_entities_resolve_to_characters_others_are_skipped() {
    let xml = "<p>a &amp; b &#65; &custom; end</p>";
    let events = record(xml);
    assert_eq!(
        events,
        vec![
            "StartDocument".to_string(),
            "StartElement(None, p, p, [])".to_string(),
            r#"Characters("a ")"#.to_string(),
            r#"Characters("&")"#.to_string(),
            r#"Characters(" b ")"#.to_string(),
            r#"Characters("A")"#.to_string(),
            r#"Characters(" ")"#.to_string(),
            "SkippedEntity(custom)".to_string(),
            r#"Characters(" end")"#.to_string(),
            "EndElement(None, p, p)".to_string(),
            "EndDocument".to_string(),
        ]
    );
}

#[test]
fn empty_element_still_gets_matched_start_and_end() {
    let events = record("<a><b/></a>");
    assert_eq!(
        events,
        vec![
            "StartDocument".to_string(),
            "StartElement(None, a, a, [])".to_string(),
            "StartElement(None, b, b, [])".to_string(),
            "EndElement(None, b, b)".to_string(),
            "EndElement(None, a, a)".to_string(),
            "EndDocument".to_string(),
        ]
    );
}

#[test]
fn namespaces_feature_disabled_leaves_names_and_xmlns_attributes_untouched() {
    let log = EventLog::default();
    let mut recorder = ContentRecorder(log.clone());
    {
        let mut reader = XMLReader::new();
        reader.set_feature(Feature::Namespaces, false);
        let mut handlers = Handlers::new().with_content(&mut recorder);
        reader
            .parse_str(r#"<a:tag xmlns:a="urn:a" a:attr="v"/>"#, &mut handlers)
            .expect("parses without namespace processing");
    }
    assert_eq!(
        log.snapshot(),
        vec![
            "StartDocument".to_string(),
            r#"StartElement(None, a:tag, a:tag, [xmlns:a="urn:a", a:attr="v"])"#.to_string(),
            "EndElement(None, a:tag, a:tag)".to_string(),
            "EndDocument".to_string(),
        ]
    );
}

#[test]
fn namespace_prefixes_feature_retains_xmlns_attributes() {
    let log = EventLog::default();
    let mut recorder = ContentRecorder(log.clone());
    {
        let mut reader = XMLReader::new();
        reader.set_feature(Feature::NamespacePrefixes, true);
        let mut handlers = Handlers::new().with_content(&mut recorder);
        reader
            .parse_str(r#"<tag xmlns="urn:d" id="1"/>"#, &mut handlers)
            .expect("valid document");
    }
    assert_eq!(
        log.snapshot(),
        vec![
            "StartDocument".to_string(),
            r#"StartPrefixMapping(None, urn:d)"#.to_string(),
            r#"StartElement(Some("urn:d"), tag, tag, [xmlns="urn:d", id="1"])"#.to_string(),
            r#"EndElement(Some("urn:d"), tag, tag)"#.to_string(),
            "EndPrefixMapping(None)".to_string(),
            "EndDocument".to_string(),
        ]
    );
}

////////////////////////////////////////////////////////////////////////////////////////////////////
// ErrorHandler / Locator accuracy
////////////////////////////////////////////////////////////////////////////////////////////////////

#[derive(Default)]
struct ErrorRecorder {
    fatal_errors: Vec<(String, u64, u64)>,
    errors: Vec<(String, u64, u64)>,
}

impl ErrorHandler for ErrorRecorder {
    fn error(&mut self, exception: &SaxParseException) -> Result<(), oxixml_sax::SaxError> {
        self.errors.push((
            exception.message().to_string(),
            exception.line_number(),
            exception.column_number(),
        ));
        Ok(())
    }

    fn fatal_error(&mut self, exception: &SaxParseException) -> Result<(), oxixml_sax::SaxError> {
        self.fatal_errors.push((
            exception.message().to_string(),
            exception.line_number(),
            exception.column_number(),
        ));
        Ok(())
    }
}

#[test]
fn fatal_error_reports_locator_at_unclosed_tag() {
    // Two lines of content: `<root>` on line 1, then five spaces and an
    // unclosed tag on line 2. Byte offsets on line 2: 5 spaces (columns 1-5),
    // then the `<` that starts the unclosed tag at column 6 — the exact
    // position `oxixml_xml::reader::Reader::error_position` reports for an
    // unclosed-tag `SyntaxError`.
    let xml = "<root>\n     <unclosed";
    let mut error_recorder = ErrorRecorder::default();
    let mut handlers = Handlers::new().with_error(&mut error_recorder);

    let result = XMLReader::new().parse_str(xml, &mut handlers);
    assert!(result.is_err(), "truncated document must fail to parse");

    assert_eq!(error_recorder.fatal_errors.len(), 1);
    let (message, line, column) = &error_recorder.fatal_errors[0];
    assert!(
        message.contains("not closed"),
        "expected an unclosed-tag message, got: {message}"
    );
    assert_eq!(*line, 2);
    assert_eq!(*column, 6);
    assert!(error_recorder.errors.is_empty());
}

/// Runs `parse_str` on a worker thread with a hard time budget, so that a
/// re-introduced non-terminating driver loop fails the test instead of hanging
/// the whole suite. Returns `Err(())` when the budget is exceeded.
fn parse_with_timeout(
    reader: XMLReader,
    xml: &'static str,
) -> std::result::Result<(bool, usize, usize), ()> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let mut error_recorder = ErrorRecorder::default();
        let is_err = {
            let mut handlers = Handlers::new().with_error(&mut error_recorder);
            reader.parse_str(xml, &mut handlers).is_err()
        };
        let _ = sender.send((
            is_err,
            error_recorder.errors.len(),
            error_recorder.fatal_errors.len(),
        ));
    });
    match receiver.recv_timeout(std::time::Duration::from_secs(30)) {
        Ok(outcome) => {
            let _ = worker.join();
            Ok(outcome)
        }
        Err(_) => Err(()),
    }
}

#[test]
fn ill_formed_error_is_fatal_and_aborts_parsing() {
    // XML 1.0 §1.2: a well-formedness violation is a *fatal* error, so a
    // mismatched end tag must stop the parse through `fatal_error`, not be
    // reported as a recoverable `error` while the event stream carries on
    // unbalanced.
    let xml = "<a><b></c></a>";
    let mut error_recorder = ErrorRecorder::default();
    let log = EventLog::default();
    let mut content = ContentRecorder(log.clone());
    let result = {
        let mut handlers = Handlers::new()
            .with_content(&mut content)
            .with_error(&mut error_recorder);
        XMLReader::new().parse_str(xml, &mut handlers)
    };
    assert!(result.is_err(), "a WF violation must abort parsing");
    assert!(error_recorder.errors.is_empty());
    assert_eq!(error_recorder.fatal_errors.len(), 1);
    let events = log.snapshot();
    assert!(events.contains(&"StartDocument".to_string()));
    assert!(
        !events.contains(&"EndDocument".to_string()),
        "endDocument must not be reported for an aborted parse"
    );
}

#[test]
fn mismatched_end_tag_terminates_with_well_formedness_checks() {
    // Regression: with `check_well_formedness` enabled, `oxixml_xml` reports an
    // `IllFormed` error without advancing its parse state, so a driver that
    // treated it as recoverable looped forever on this input.
    let mut reader = XMLReader::new();
    reader.xml_config_mut().check_well_formedness = true;
    let (is_err, errors, fatals) =
        parse_with_timeout(reader, "<a><b></a>").expect("parse must terminate promptly");
    assert!(is_err);
    assert_eq!(errors, 0);
    assert_eq!(fatals, 1);
}

#[test]
fn unclosed_element_terminates_with_well_formedness_checks() {
    let mut reader = XMLReader::new();
    reader.xml_config_mut().check_well_formedness = true;
    let (is_err, errors, fatals) =
        parse_with_timeout(reader, "<a><b>").expect("parse must terminate promptly");
    assert!(is_err);
    assert_eq!(errors, 0);
    assert_eq!(fatals, 1);
}

#[test]
fn unclosed_document_element_is_reported_by_default() {
    // No `check_well_formedness`: the driver's own end-of-entity check must
    // still catch the element left open.
    let mut error_recorder = ErrorRecorder::default();
    let log = EventLog::default();
    let mut content = ContentRecorder(log.clone());
    let result = {
        let mut handlers = Handlers::new()
            .with_content(&mut content)
            .with_error(&mut error_recorder);
        XMLReader::new().parse_str("<a><b/>", &mut handlers)
    };
    assert!(result.is_err(), "an unclosed root element must be reported");
    assert_eq!(error_recorder.fatal_errors.len(), 1);
    assert!(error_recorder.fatal_errors[0].0.contains("not closed"));
    assert!(!log.snapshot().contains(&"EndDocument".to_string()));
}

#[test]
fn character_data_after_the_document_element_is_reported() {
    let mut error_recorder = ErrorRecorder::default();
    let result = {
        let mut handlers = Handlers::new().with_error(&mut error_recorder);
        XMLReader::new().parse_str("<a>text</a> trailing", &mut handlers)
    };
    assert!(result.is_err());
    assert_eq!(error_recorder.fatal_errors.len(), 1);
    assert!(
        error_recorder.fatal_errors[0]
            .0
            .contains("outside the document element")
    );
}

#[test]
fn white_space_around_the_document_element_is_allowed() {
    let mut error_recorder = ErrorRecorder::default();
    let result = {
        let mut handlers = Handlers::new().with_error(&mut error_recorder);
        XMLReader::new().parse_str("\n <a>text</a> \n", &mut handlers)
    };
    assert!(result.is_ok(), "Misc white space is legal around the root");
    assert!(error_recorder.fatal_errors.is_empty());
}
