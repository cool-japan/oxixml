//! A map constructor refuses a key it has already been given, however the key is spelled, and
//! takes every other key.

use oxixml_xpath::{XPath, XPathError, XPathVersion};

/// The size of the map `expression` constructs, or the error it raises.
fn map_size(expression: &str) -> Result<String, XPathError> {
    let compiled = XPath::compile(
        &format!("map:size({expression})"),
        XPathVersion::XPath31,
        oxixml_xpath::StaticContext::new(),
    )?;
    let result = compiled.evaluate_without_context()?;
    Ok(result.first().map(ToString::to_string).unwrap_or_default())
}

#[test]
fn a_repeated_key_is_refused_however_it_is_spelled() {
    for expression in [
        "map { 1: 'a', 1: 'b' }",
        "map { 1: 'a', 1.0: 'b' }",
        "map { 1: 'a', 2: 'b', 1.0e0: 'c' }",
        "map { 'x': 1, xs:anyURI('x'): 2 }",
        "map { xs:double('NaN'): 1, xs:float('NaN'): 2 }",
    ] {
        let error = map_size(expression).expect_err(expression);
        assert!(
            error.to_string().contains("XQDY0137"),
            "{expression}: {error}"
        );
    }
}

#[test]
fn distinct_keys_are_all_kept() {
    assert_eq!(
        map_size("map { 1: 'a', 2: 'b', '1': 'c' }").ok(),
        Some("3".to_owned())
    );
    let entries: Vec<String> = (0..2_000).map(|i| format!("{i}: {i}")).collect();
    let expression = format!("map {{ {} }}", entries.join(", "));
    assert_eq!(map_size(&expression).ok(), Some("2000".to_owned()));
}
