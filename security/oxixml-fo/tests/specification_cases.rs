//! Computed values, each expected from the section of
//! [XSL 1.1](https://www.w3.org/TR/xsl11/) named beside it. Cases marked
//! *extension* are not in XSL 1.1 but are common in stylesheets.

use oxixml_fo::property::{Color, Conditionality, Measure};
use oxixml_fo::{FO_NAMESPACE, FoDocument, FoError, FoTree, ParseOptions, PropertyId, Value};

/// Parses `content` without validation, so that a case shows only what it is
/// about.
fn parse(content: &str) -> Result<FoTree, FoError> {
    let mut options = ParseOptions {
        validate_content_model: false,
        ..ParseOptions::default()
    };
    options.refine.validate_applicability = false;
    let source = format!(
        r#"<fo:root xmlns:fo="{FO_NAMESPACE}"><fo:page-sequence><fo:flow>{content}</fo:flow></fo:page-sequence></fo:root>"#
    );
    FoDocument::parse_with(&source, &options)
}

fn number(value: f64) -> String {
    format!("{}", (value * 1000.0).round() / 1000.0)
}

fn measure(value: Measure) -> String {
    match value {
        Measure::Length(length) => number(length.points()),
        other => other.to_string(),
    }
}

fn retained(conditionality: Conditionality) -> &'static str {
    match conditionality {
        Conditionality::Retain => " retain",
        Conditionality::Discard => "",
    }
}

fn render(value: &Value) -> String {
    match value {
        Value::Length(length) => number(length.points()),
        Value::Space(space) => format!(
            "{}/{}/{}{}",
            measure(space.minimum),
            measure(space.optimum),
            measure(space.maximum),
            retained(space.conditionality)
        ),
        Value::LengthRange(range) => format!(
            "{}/{}/{}",
            measure(range.minimum),
            measure(range.optimum),
            measure(range.maximum)
        ),
        Value::LengthConditional(value) => measure(value.length) + retained(value.conditionality),
        Value::Color(Color::RgbIcc {
            profile,
            components,
            ..
        }) => format!("{value} {profile} {components:?}"),
        Value::List(items) => items.iter().map(render).collect::<Vec<_>>().join(","),
        other => other.to_string(),
    }
}

/// The value of `property` on the object with the id `x`, else on the last one
/// of the document, or the error.
fn computed(content: &str, property: &str) -> String {
    let tree = match parse(content) {
        Ok(tree) => tree,
        Err(error) => return format!("error: {error}"),
    };
    let property = PropertyId::parse(property).expect("a property name");
    tree.elements()
        .iter()
        .map(|id| tree.properties(*id))
        .find(|properties| properties.value(PropertyId::Id).as_str() == Some("x"))
        // `id` does not apply to an fo:table-column; such a case has it last.
        .or_else(|| tree.elements().last().map(|id| tree.properties(*id)))
        .map(|properties| render(properties.value(property)))
        .expect("a document with an element")
}

/// `(section and subject, content, property, expected value)`
type Case<'a> = (&'a str, &'a str, &'a str, &'a str);

#[track_caller]
fn check(cases: &[Case<'_>]) {
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|(subject, content, property, expected)| {
            let got = computed(content, property);
            (got != *expected)
                .then(|| format!("{subject}: {property} is `{got}`, expected `{expected}`"))
        })
        .collect();
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn margins_and_indents() {
    check(&[
        // "If the corresponding absolute margin property is specified on the
        // formatting object ..." comes first and does not ask about the indent.
        (
            "5.3.2 margin beats indent",
            r#"<fo:block id="x" margin-left="10pt" start-indent="5pt"/>"#,
            "start-indent",
            "10",
        ),
        (
            "5.3.2 margin beats indent, end",
            r#"<fo:block id="x" margin-right="10pt" end-indent="5pt"/>"#,
            "end-indent",
            "10",
        ),
        // "... or if the corresponding relative property is specified and the
        // absolute property only specified by the expansion of a shorthand".
        (
            "5.3.2 indent beats shorthand",
            r#"<fo:block id="x" margin="10pt" start-indent="5pt"/>"#,
            "start-indent",
            "5",
        ),
        (
            "5.3.2 and sets the margin",
            r#"<fo:block id="x" margin="10pt" start-indent="5pt" padding-left="2pt"/>"#,
            "margin-left",
            "3",
        ),
        // 6.7.3: a table generates "normal block-areas"; 6.7.10: a cell
        // generates "normal reference-areas".
        (
            "6.7.3 table adds to the indent",
            r#"<fo:block start-indent="20pt"><fo:table id="x" margin-left="10pt"/></fo:block>"#,
            "start-indent",
            "30",
        ),
        (
            "6.5.3 block-container does not",
            r#"<fo:block start-indent="20pt"><fo:block-container id="x" margin-left="10pt"/></fo:block>"#,
            "start-indent",
            "10",
        ),
        (
            "7.11.3 percentage of the containing block",
            r#"<fo:block start-indent="20pt"><fo:block id="x" margin-left="10%"/></fo:block>"#,
            "start-indent",
            "20pt + 10% of ContainingBlockWidth",
        ),
        (
            "7.11.1 percentage of the width in space-before",
            r#"<fo:block id="x" margin-top="10%"/>"#,
            "space-before",
            "0pt + 10% of ContainingBlockWidth/0pt + 10% of ContainingBlockWidth/0pt + 10% of ContainingBlockWidth retain",
        ),
        // An inherited indent cancels, so only one reference value remains.
        (
            "5.3.2 percentages cancel",
            r#"<fo:block start-indent="10%"><fo:block id="x" padding-left="5%"/></fo:block>"#,
            "margin-left",
            "0pt + -5% of ContainingBlockWidth",
        ),
    ]);
}

#[test]
fn borders() {
    check(&[
        // 5.1.2: the width is zero where the style is none, whichever spelling
        // either of them has.
        (
            "5.3.1 relative style, absolute width",
            r#"<fo:block id="x" border-end-style="solid" border-right-width="5pt"/>"#,
            "border-end-width",
            "5",
        ),
        (
            "5.3.1 shorthand style, relative width",
            r#"<fo:block id="x" border-style="solid" border-start-width="5pt"/>"#,
            "border-left-width",
            "5",
        ),
        (
            "5.1.2 no style",
            r#"<fo:block id="x" border-start-width="5pt"/>"#,
            "border-start-width",
            "0",
        ),
        (
            "5.3.2 border in the indent",
            r#"<fo:block id="x" margin-left="1pt" border-start-style="solid" border-left-width="5pt"/>"#,
            "start-indent",
            "6",
        ),
        (
            "5.11 conditionality with a shorthand",
            r#"<fo:block id="x" border="2pt solid" border-before-width.conditionality="retain"/>"#,
            "border-before-width",
            "2 retain",
        ),
        // 5.11: from the absolute property, "the latter is used in determining
        // all the components of the former".
        (
            "5.11 absolute width decides all components",
            r#"<fo:block id="x" border-top-style="solid" border-top-width="5pt" border-before-width.conditionality="retain"/>"#,
            "border-before-width",
            "5",
        ),
        (
            "5.11 note, margin and a component",
            r#"<fo:block id="x" margin-top="10pt" space-before.minimum="4pt" space-before.conditionality="discard"/>"#,
            "space-before",
            "10/10/10 retain",
        ),
    ]);
}

#[test]
fn compound_values() {
    check(&[
        // 5.11: "If maximum is less than optimum, it will be treated as if it
        // had been set to optimum"; the initial maximum is 0pt.
        (
            "5.11 optimum alone",
            r#"<fo:block id="x" space-before.optimum="4pt"/>"#,
            "space-before",
            "0/4/4",
        ),
        (
            "5.11 minimum above optimum",
            r#"<fo:block id="x" space-before="4pt" space-before.minimum="9pt"/>"#,
            "space-before",
            "4/4/4",
        ),
        (
            "5.11 all three",
            r#"<fo:block id="x" space-before.maximum="6pt" space-before.optimum="4pt" space-before.minimum="1pt"/>"#,
            "space-before",
            "1/4/6",
        ),
        (
            "5.10.4 function for all components",
            r#"<fo:block space-before="1pt" space-before.maximum="3pt"><fo:block id="x" space-before="from-parent()"/></fo:block>"#,
            "space-before",
            "1/1/3",
        ),
        (
            "5.10.4 function on a border width",
            r#"<fo:block border-before-style="solid" border-before-width="3pt"><fo:block id="x" border-before-style="solid" border-before-width="from-parent()"/></fo:block>"#,
            "border-before-width",
            "3",
        ),
        (
            "5.10.4 function on a shorthand",
            r#"<fo:block padding="1pt 2pt"><fo:block id="x" padding="from-parent()"/></fo:block>"#,
            "padding-right",
            "2",
        ),
    ]);
}

#[test]
fn expressions_only_layout_can_finish() {
    check(&[
        (
            "5.9.7 percentage and length",
            r#"<fo:block id="x" start-indent="100% - 32pt"/>"#,
            "start-indent",
            "-32pt + 100% of InlineProgressionDimension",
        ),
        (
            "5.9.5 scaled percentage",
            r#"<fo:block id="x" start-indent="(100% - 30pt) div 4 + 10pt"/>"#,
            "start-indent",
            "2.5pt + 25% of InlineProgressionDimension",
        ),
        (
            "5.9.5 plain percentage",
            r#"<fo:block id="x" start-indent="25% * 2"/>"#,
            "start-indent",
            "50%",
        ),
        (
            "5.10.4 column width",
            r#"<fo:table-column id="x" column-width="1in + proportional-column-width(2)"/>"#,
            "column-width",
            "72pt + 0% + 2 shares",
        ),
        (
            "5.10.4 shares only",
            r#"<fo:table-column id="x" column-width="proportional-column-width(1) * 3"/>"#,
            "column-width",
            "proportional-column-width(3)",
        ),
        // 7.30.11: the width of the reference area
        //          - (distance + start-indent - separation)
        (
            "7.30.11 label-end()",
            r#"<fo:list-block start-indent="5pt" provisional-distance-between-starts="30pt" provisional-label-separation="6pt"><fo:list-item-label id="x" end-indent="label-end()"/></fo:list-block>"#,
            "end-indent",
            "-29pt + 100% of InlineProgressionDimension",
        ),
        (
            "7.30.11 inherited",
            r#"<fo:list-block provisional-distance-between-starts="30pt"><fo:list-item-label end-indent="label-end()"><fo:block id="x" margin-right="2pt"/></fo:list-item-label></fo:list-block>"#,
            "end-indent",
            "-22pt + 100% of InlineProgressionDimension",
        ),
        (
            "7.30.12 body-start() in percent",
            r#"<fo:list-block provisional-distance-between-starts="20%" start-indent="5pt"><fo:list-item-body id="x" start-indent="body-start()"/></fo:list-block>"#,
            "start-indent",
            "5pt + 20% of InlineProgressionDimension",
        ),
        (
            "5.2 spaces inside an expression",
            r#"<fo:block id="x" padding="3pt + 1pt 7pt"/>"#,
            "padding-top",
            "4",
        ),
        (
            "5.2 the next value",
            r#"<fo:block id="x" padding="3pt + 1pt 7pt"/>"#,
            "padding-right",
            "7",
        ),
        (
            "5.2 a negative value is no operator",
            r#"<fo:block id="x" margin="3pt -1pt"/>"#,
            "margin-right",
            "-1",
        ),
        (
            "5.2 border width expression",
            r#"<fo:block id="x" border-top="rgb(1,2,3) 1pt * 2 dashed"/>"#,
            "border-top-width",
            "2",
        ),
    ]);
}

#[test]
fn table_columns() {
    let table = |cells: &str| {
        format!(
            r#"<fo:table><fo:table-column number-columns-repeated="2" text-align="center"/><fo:table-column text-align="end" border-before-style="solid" border-before-width="3pt"/><fo:table-column column-number="1" number-columns-spanned="2" text-align="justify"/><fo:table-body><fo:table-row>{cells}</fo:table-row></fo:table-body></fo:table>"#
        )
    };
    let own = |before: &str, attributes: &str| {
        table(&format!(
            r#"{before}<fo:table-cell id="x" text-align="from-table-column()" {attributes}/>"#
        ))
    };
    let inside = table(
        r#"<fo:table-cell/><fo:table-cell/><fo:table-cell><fo:block><fo:block id="x" text-align="from-table-column()"/></fo:block></fo:table-cell>"#,
    );
    let border = table(
        r#"<fo:table-cell column-number="3" id="x" border-before-style="solid" border-before-width="from-table-column()"/>"#,
    );
    let shorthand =
        table(r#"<fo:table-cell column-number="3" id="x" border="from-table-column()"/>"#);
    let after = table(r#"<fo:table-cell column-number="2"/><fo:table-cell id="x"/>"#);
    let rows = |second: &str| {
        format!(
            r#"<fo:table><fo:table-body><fo:table-cell/><fo:table-cell {second}/></fo:table-body></fo:table>"#
        )
    };
    check(&[
        ("5.10.4 inside a cell", &inside, "text-align", "end"),
        (
            "5.10.4 on the cell",
            &own("<fo:table-cell/><fo:table-cell/>", ""),
            "text-align",
            "end",
        ),
        (
            "5.10.4 given column-number",
            &own("", r#"column-number="1 + 2""#),
            "text-align",
            "end",
        ),
        (
            "7.28.12 repeated column",
            &own("<fo:table-cell/>", ""),
            "text-align",
            "center",
        ),
        (
            "5.10.4 matching span",
            &own("", r#"number-columns-spanned="2""#),
            "text-align",
            "justify",
        ),
        // "If there is no match for the number-columns-spanned, it is matched
        // against a span of 1. If there is still no match, the initial value".
        (
            "5.10.4 span of 1",
            &own("", r#"number-columns-spanned="3""#),
            "text-align",
            "center",
        ),
        (
            "5.10.4 no column",
            &own("", r#"column-number="9""#),
            "text-align",
            "start",
        ),
        (
            "5.10.4 compound property",
            &border,
            "border-before-width",
            "3",
        ),
        ("5.10.4 shorthand", &shorthand, "border-top-width", "3"),
        // 7.28.8: "the column-number of the previous table-cell in the row
        // plus the number of columns spanned by that previous cell".
        ("7.28.8 after a given number", &after, "column-number", "3"),
        ("7.28.8 same row", &rows(r#"id="x""#), "column-number", "2"),
        (
            "7.28.15 starts-row",
            &rows(r#"id="x" starts-row="true""#),
            "column-number",
            "1",
        ),
    ]);
}

#[test]
fn fonts_and_decorations() {
    check(&[
        // 7.9.9: heavier than bold, lighter than bold, and 900 stays 900.
        (
            "7.9.9 bolder than bold",
            r#"<fo:block font-weight="bold"><fo:block id="x" font-weight="bolder"/></fo:block>"#,
            "font-weight",
            "900",
        ),
        (
            "7.9.9 bolder than normal",
            r#"<fo:block id="x" font-weight="bolder"/>"#,
            "font-weight",
            "700",
        ),
        (
            "7.9.9 bolder than 900",
            r#"<fo:block font-weight="900"><fo:block id="x" font-weight="bolder"/></fo:block>"#,
            "font-weight",
            "900",
        ),
        (
            "7.9.9 lighter than bold",
            r#"<fo:block font-weight="700"><fo:block id="x" font-weight="lighter"/></fo:block>"#,
            "font-weight",
            "400",
        ),
        (
            "7.9.9 computed value inherits",
            r#"<fo:block font-weight="bolder"><fo:block id="x"/></fo:block>"#,
            "font-weight",
            "700",
        ),
        (
            "7.17.4 several decorations",
            r#"<fo:inline id="x" text-decoration="underline overline"/>"#,
            "text-decoration",
            "underline,overline",
        ),
        (
            "7.17.1 a space",
            r#"<fo:character id="x" character=" "/>"#,
            "character",
            " ",
        ),
    ]);
}

#[test]
fn merge_property_values_falls_back_to_the_parent() {
    // 5.10.4: "If there is no such value, the computed value of the parent
    // fo:multi-properties is returned."
    check(&[(
        "5.10.4 merge-property-values()",
        r#"<fo:multi-properties color="red"><fo:multi-property-set active-state="link"/><fo:wrapper id="x" color="merge-property-values()"/></fo:multi-properties>"#,
        "color",
        "#ff0000",
    )]);
}

#[test]
fn colours() {
    check(&[
        (
            "extension: SVG name",
            r#"<fo:block id="x" border="1pt solid orange"/>"#,
            "border-top-color",
            "#ffa500",
        ),
        (
            "extension: percentages in rgb()",
            r#"<fo:block id="x" color="rgb(100%, 0%, 50%)"/>"#,
            "color",
            "#ff0080",
        ),
        (
            "extension: cmyk()",
            r#"<fo:block id="x" color="cmyk(0, 0.5, 100%, 0.2)"/>"#,
            "color",
            "#cc6600 #CMYK [0.0, 0.5, 1.0, 0.2]",
        ),
        (
            "extension: cmyk() in a shorthand",
            r#"<fo:block id="x" border="1pt solid cmyk(1, 0, 0, 0)"/>"#,
            "border-top-color",
            "#00ffff #CMYK [1.0, 0.0, 0.0, 0.0]",
        ),
        (
            "extension: #CMYK",
            r##"<fo:block id="x" color="rgb-icc(10, 20, 30, #CMYK, 0, 0, 0, 1)"/>"##,
            "color",
            "#0a141e #CMYK [0.0, 0.0, 0.0, 1.0]",
        ),
    ]);
    for (color, reason) in [
        ("cmyk(0, 0, 0)", "takes 4 argument"),
        ("cmyk(0, 0, 0, 2)", "not between 0 and 1"),
        ("rgb-icc(0, 0, 0, #CMYK, 0, 0)", "takes 4 argument"),
        ("rgb-icc(0, 0, 0, #ABC, 0, 0)", "colour profile name"),
        ("#CMYK", "is not an RGB colour"),
    ] {
        let got = computed(&format!(r#"<fo:block id="x" color="{color}"/>"#), "color");
        assert!(
            got.starts_with("error") && got.contains(reason),
            "{color}: {got}"
        );
    }
}

#[test]
fn unquoted_uris() {
    let src = |uri: &str| {
        computed(
            &format!(r#"<fo:external-graphic id="x" src="{uri}"/>"#),
            "src",
        )
    };
    for uri in [
        "../a/b.png",
        "http://a.example/c?d=e#f",
        "img (1).png",
        "photo(1).png",
        "orange",
    ] {
        assert_eq!(src(uri), format!("url(\"{uri}\")"));
    }
    assert_eq!(src("url('a b.png')"), "url(\"a b.png\")");
    assert_eq!(src("'a.png'"), "url(\"a.png\")");
    assert!(src("url(a.png").starts_with("error"));
    check(&[(
        "extension: external-destination",
        r##"<fo:basic-link id="x" external-destination="http://a.example/#b"/>"##,
        "external-destination",
        "url(\"http://a.example/#b\")",
    )]);
}

#[test]
fn errors_name_the_attribute_that_was_written() {
    for (attribute, value) in [
        ("margin", "1pt foo"),
        ("padding", "1pt 2pt 3pt 4pt 5pt"),
        ("border-width", "1pt + 2"),
        ("margin-left", "foo"),
        ("space-before.maximum", "foo"),
        ("border", "1pt solid foo"),
    ] {
        let got = computed(
            &format!(r#"<fo:block id="x" {attribute}="{value}"/>"#),
            "id",
        );
        assert!(
            got.contains(&format!("for `{attribute}`")),
            "{attribute}: {got}"
        );
    }
    let got = computed(r#"<fo:block id="x" margin="1pt foo"/>"#, "id");
    assert!(
        got.contains("invalid value `1pt foo` for `margin`"),
        "{got}"
    );
    assert!(got.contains("(in `foo`)"), "{got}");
}
