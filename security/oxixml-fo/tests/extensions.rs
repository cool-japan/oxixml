//! Notations that have to be asked for, functions of the caller, system fonts
//! and shadows.

use oxixml_fo::property::{Color, Extensions, Length, StyleScope, refine_element};
use oxixml_fo::{
    FoDocument, FoElement, FoError, ParseOptions, PropertyId as P, PropertyKey, RefineOptions,
    ResolvedProperties, Value,
};

/// A root whose surroundings know some functions.
struct Known;

impl StyleScope for Known {
    fn parent(&self) -> Option<&ResolvedProperties> {
        None
    }

    fn function(&self, name: &str, arguments: &str, property: P) -> Option<Result<Value, String>> {
        match name {
            "linear-gradient" => Some(Ok(Value::Uri(format!("gradient:{arguments}").into()))),
            "brand" => Some(Ok(Value::Color(Color::rgb(1, 2, 3)))),
            "grid" => Some(match arguments.parse::<f64>() {
                Ok(number) => Ok(Value::Length(Length::from_points(number * 6.0))),
                Err(_) => Err(format!("`{arguments}` is no number of lines")),
            }),
            "system-font" => match (arguments, property) {
                ("menu, font-size", P::FontSize) => {
                    Some(Ok(Value::Length(Length::from_points(9.0))))
                }
                ("menu, font-family", P::FontFamily) => Some(Ok(Value::Text("Menu".into()))),
                _ => None,
            },
            _ => None,
        }
    }
}

/// A root whose surroundings know nothing.
struct Unknown;

impl StyleScope for Unknown {
    fn parent(&self) -> Option<&ResolvedProperties> {
        None
    }
}

fn refine(
    scope: &dyn StyleScope,
    options: &RefineOptions,
    list: &[(&str, &str)],
) -> (ResolvedProperties, Vec<FoError>) {
    refine_as(FoElement::Block, scope, options, list)
}

fn refine_as(
    element: FoElement,
    scope: &dyn StyleScope,
    options: &RefineOptions,
    list: &[(&str, &str)],
) -> (ResolvedProperties, Vec<FoError>) {
    let attributes: Vec<_> = list
        .iter()
        .map(|(name, value)| {
            let key = PropertyKey::parse(name).expect("a property");
            (key, (*value).to_owned())
        })
        .collect();
    let mut errors = Vec::new();
    let properties = refine_element(element, &attributes, scope, options, &mut |error| {
        errors.push(error);
        Ok(())
    });
    (properties.expect("errors are collected"), errors)
}

fn with(change: impl FnOnce(&mut Extensions)) -> RefineOptions {
    let mut options = RefineOptions::default();
    change(&mut options.extensions);
    options
}

/// The value of one attribute with an extension. Without the extension it is an
/// error.
fn extended(options: &RefineOptions, name: &str, text: &str, property: P) -> Value {
    let (_, errors) = refine(&Unknown, &RefineOptions::default(), &[(name, text)]);
    assert_eq!(errors.len(), 1, "{name}={text}: {errors:?}");
    assert!(!errors[0].is_warning());
    let (properties, errors) = refine(&Unknown, options, &[(name, text)]);
    assert_eq!(errors, [], "{name}={text}");
    properties.value(property).clone()
}

fn points(value: &Value) -> Option<f64> {
    value.as_length().map(Length::points)
}

// -------------------------------------------------------------------- colours

#[test]
fn further_color_notations_are_an_extension() {
    let options = with(|extensions| extensions.color_notations = true);
    let icc = |components: &[f64]| Color::RgbIcc {
        red: 255,
        green: 128,
        blue: 0,
        profile: "p".to_owned(),
        components: components.to_vec(),
    };
    for (text, expected) in [
        ("Red", Color::rgb(255, 0, 0)),
        ("DarkSlateGray", Color::rgb(0x2f, 0x4f, 0x4f)),
        ("TRANSPARENT", Color::Transparent),
        ("#f003", Color::rgba(255, 0, 0, 0.2)),
        ("#ff000033", Color::rgba(255, 0, 0, 0.2)),
        ("#ff0000ff", Color::rgb(255, 0, 0)),
        ("rgba(255, 0, 0, 0.25)", Color::rgba(255, 0, 0, 0.25)),
        ("rgb(100%, 0%, 0%, 25%)", Color::rgba(255, 0, 0, 0.25)),
        ("rgba(255, 0, 0, 7)", Color::rgb(255, 0, 0)),
        ("rgba(255, 0, 0)", Color::rgb(255, 0, 0)),
        // The URI may be empty.
        (
            "fop-rgb-icc(1, 0.5, 0, p, 'a,b.icc', 0.3, 20%)",
            icc(&[0.3, 0.2]),
        ),
        ("fop-rgb-icc(100%, 50%, 0%, p, , 1)", icc(&[1.0])),
    ] {
        let color = Value::Color(expected);
        assert_eq!(extended(&options, "color", text, P::Color), color, "{text}");
        let border = format!("1pt solid {text}");
        assert_eq!(
            extended(&options, "border", &border, P::BorderTopColor),
            color,
            "{text}"
        );
        assert_eq!(
            extended(&options, "background", text, P::BackgroundColor),
            color,
            "{text}"
        );
    }
    for text in [
        "Redd",
        "#ff00f",
        "rgba(1, 2)",
        "rgba(1, 2, 3, 1 div 0)",
        "rgba(1, 2, 3, 1pt)",
        "fop-rgb-icc(1, 0, 0, p)",
        "fop-rgb-icc(2, 0, 0, p, a.icc)",
        "fop-rgb-icc(1, 0, 0, , a.icc)",
        "fop-rgb-icc(1, 0, 0, p, a.icc, inf)",
    ] {
        let (_, errors) = refine(&Unknown, &options, &[("color", text)]);
        assert_eq!(errors.len(), 1, "{text}");
    }
}

#[test]
fn the_alpha_value_of_a_color() {
    assert_eq!(Color::rgba(1, 2, 3, 0.25).alpha(), 0.25);
    assert_eq!(Color::rgba(1, 2, 3, -1.0).alpha(), 0.0);
    assert_eq!(Color::rgb(1, 2, 3).alpha(), 1.0);
    assert_eq!(Color::cmyk(0.1, 0.0, 0.0, 0.0).alpha(), 1.0);
    assert_eq!(Color::Transparent.alpha(), 0.0);
}

// -------------------------------------------------------------------- lengths

/// CSS2 §4.3.2: "In the cases where it is impossible or impractical to determine
/// the x-height, a value of 0.5em should be used."
#[test]
fn the_unit_ex_is_an_extension() {
    let options = with(|extensions| extensions.unit_ex = true);
    let indent = extended(&options, "text-indent", "3ex", P::TextIndent);
    assert_eq!(points(&indent), Some(18.0));
    // In the font size of the parent for `font-size` itself.
    let size = extended(&options, "font-size", "4ex", P::FontSize);
    assert_eq!(points(&size), Some(24.0));
}

#[test]
fn calc_is_an_extension() {
    let options = with(|extensions| extensions.calc = true);
    let indent = |text| points(&extended(&options, "text-indent", text, P::TextIndent));
    assert_eq!(indent("calc(1pt + 2 * 3pt)"), Some(7.0));
    assert_eq!(indent("calc((10pt - 4pt) / 3)"), Some(2.0));
    assert_eq!(indent("1pt + calc(calc(8pt / 2) / 2)"), Some(3.0));
    // In shorthands too, where a slash can mean something else.
    let width = extended(&options, "border", "calc(4pt / 2) solid", P::BorderTopWidth);
    assert_eq!(points(&width), Some(2.0));
    let font = "calc(20pt / 2)/calc(24pt / 2) serif";
    let (properties, errors) = refine(&Unknown, &options, &[("font", font)]);
    assert_eq!(errors, []);
    assert_eq!(points(properties.value(P::FontSize)), Some(10.0));
    let line = properties.value(P::LineHeight).as_space();
    let line = line.and_then(|line| line.optimum.length());
    assert_eq!(line, Some(Length::from_points(12.0)));
    // A slash outside is still no operator.
    let (_, errors) = refine(&Unknown, &options, &[("text-indent", "calc(4pt) / 2")]);
    assert_eq!(errors.len(), 1);
}

// ------------------------------------------------------------- text-decoration

/// Apache FOP reads `text-decoration` on every object; XSL 1.1 §6 has it on a
/// few inline ones.
#[test]
fn text_decoration_on_blocks_is_an_extension() {
    let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
        <fo:layout-master-set><fo:simple-page-master master-name="a">
            <fo:region-body/></fo:simple-page-master></fo:layout-master-set>
        <fo:page-sequence master-reference="a"><fo:flow flow-name="xsl-region-body">
            <fo:block text-decoration="underline">x</fo:block><fo:block>y</fo:block>
        </fo:flow></fo:page-sequence></fo:root>"#;
    let error = FoDocument::parse(document).expect_err("does not apply");
    assert!(matches!(error, FoError::InapplicableProperty { .. }));

    let mut options = ParseOptions::default();
    options.refine.extensions.text_decoration_everywhere = true;
    let tree = FoDocument::parse_with(document, &options).expect("parses");
    let blocks: Vec<_> = tree
        .elements()
        .iter()
        .filter(|id| tree.element(**id) == Some(FoElement::Block))
        .map(|id| tree.properties(*id))
        .collect();
    let underline = Value::keyword("underline");
    assert_eq!(blocks[0].get(P::TextDecoration), Some(&underline));
    // It is not inherited, §7.17.4.
    assert_eq!(blocks[1].get(P::TextDecoration), None);
    // The other properties are where they were.
    assert_eq!(blocks[0].len(), blocks[1].len() + 1);
    for (id, value) in blocks[1] {
        assert_eq!(blocks[0].get(id), Some(value), "{}", id.name());
    }

    let list = [("text-decoration", "underline")];
    let (properties, errors) = refine(&Unknown, &RefineOptions::default(), &list);
    assert_eq!(errors, []);
    assert_eq!(properties.get(P::TextDecoration), None);
}

// ------------------------------------------------------------------- language

#[test]
fn the_script_of_a_language_tag_is_an_extension() {
    let options = with(|extensions| extensions.script_from_xml_lang = true);
    for (tag, script) in [
        ("zh-Hant-TW", "Hant"),
        ("sr-Latn", "Latn"),
        ("en-GB", "auto"),
    ] {
        let (properties, errors) = refine(&Unknown, &options, &[("xml:lang", tag)]);
        assert_eq!(errors, []);
        assert_eq!(properties.value(P::Script).as_str(), Some(script), "{tag}");
    }
    // As a shorthand it gives way to the property itself (§5.2).
    let list = [("script", "Cyrl"), ("xml:lang", "sr-Latn")];
    let (properties, _) = refine(&Unknown, &options, &list);
    assert_eq!(properties.value(P::Script).as_str(), Some("Cyrl"));
}

#[test]
fn every_extension_is_off_by_default() {
    let extensions = Extensions::default();
    assert_eq!(RefineOptions::default().extensions, extensions);
    let Extensions {
        color_notations,
        unit_ex,
        calc,
        text_decoration_everywhere,
        script_from_xml_lang,
        ..
    } = extensions;
    assert!(!(color_notations || unit_ex || calc));
    assert!(!(text_decoration_everywhere || script_from_xml_lang));
}

// ------------------------------------------------------- functions of a caller

#[test]
fn a_scope_can_supply_functions() {
    let options = RefineOptions::default();
    let value = |name, text, property| {
        let (properties, errors) = refine(&Known, &options, &[(name, text)]);
        assert_eq!(errors, [], "{name}={text}");
        properties.value(property).clone()
    };
    // Its arguments are not an expression of XSL.
    let gradient = "linear-gradient(to right, #f00 0%, rgb(1, 2, 3) 50%)";
    let image = Value::Uri("gradient:to right, #f00 0%, rgb(1, 2, 3) 50%".into());
    assert_eq!(
        value("background-image", gradient, P::BackgroundImage),
        image
    );
    let background = format!("{gradient} no-repeat");
    assert_eq!(value("background", &background, P::BackgroundImage), image);

    let brand = Value::Color(Color::rgb(1, 2, 3));
    assert_eq!(value("color", "brand()", P::Color), brand);
    assert_eq!(value("background", "brand()", P::BackgroundColor), brand);
    let border = "grid(0.5) solid brand()";
    assert_eq!(value("border", border, P::BorderTopColor), brand);
    let width = value("border", border, P::BorderTopWidth);
    assert_eq!(points(&width), Some(3.0));

    // Part of an expression.
    let indent = value("text-indent", "2 * grid(2) + 1pt", P::TextIndent);
    assert_eq!(points(&indent), Some(25.0));

    // The scope says what is wrong, and the range of the property holds.
    for (name, text, expected) in [
        ("text-indent", "grid(x)", "`x` is no number of lines"),
        ("border", "grid(x) solid", "`x` is no number of lines"),
        (
            "padding-top",
            "grid(-1)",
            "a negative value is not allowed here",
        ),
        ("text-indent", "raster(1)", "unknown function `raster()`"),
        (
            "text-indent",
            "linear-gradient(",
            "unexpected end of the expression",
        ),
    ] {
        let (_, errors) = refine(&Known, &options, &[(name, text)]);
        assert_eq!(errors.len(), 1, "{name}={text}");
        let message = errors[0].to_string();
        assert!(message.ends_with(expected), "{message}");
    }

    // What only begins with such a call is not a bare URI.
    for text in [
        "linear-gradient(red)x",
        "linear-gradient(red",
        "linear-gradient(red) y",
    ] {
        let (_, errors) = refine(&Known, &options, &[("background-image", text)]);
        assert_eq!(errors.len(), 1, "{text}");
    }
    let (_, errors) = refine(&Known, &options, &[("background-image", "photo(1).png")]);
    assert_eq!(errors, []);

    // Without the function, a bare URI is what it has always been.
    let (properties, errors) = refine(&Unknown, &options, &[("background-image", gradient)]);
    assert_eq!(errors, []);
    assert_eq!(
        properties.value(P::BackgroundImage),
        &Value::Uri(gradient.into())
    );
}

/// Calls that are never closed take a time in proportion to their number.
#[test]
fn unclosed_calls_are_refused_quickly() {
    let text = "f(".repeat(200_000);
    let list = [("text-indent", text.as_str())];
    let start = std::time::Instant::now();
    let (_, errors) = refine(&Known, &RefineOptions::default(), &list);
    assert_eq!(errors.len(), 1);
    // Looking for the end of each of them would take minutes.
    assert!(start.elapsed().as_secs() < 20);
}

// --------------------------------------------------------------- system fonts

/// CSS2 §15.2.5: "If a desired font is not available … the user agent should
/// substitute". Whoever asked has to learn that this happened.
#[test]
fn a_missing_system_font_is_reported() {
    let options = RefineOptions::default();
    let list = [
        ("font", "caption"),
        ("text-indent", "system-font(icon, font-size)"),
    ];
    let (properties, errors) = refine(&Unknown, &options, &list);
    let unavailable = |property: &str, font: &str| FoError::SystemFontUnavailable {
        property: property.to_owned(),
        font: font.to_owned(),
    };
    // Once for the eight properties of `font`.
    assert_eq!(
        errors,
        [
            unavailable("font", "caption"),
            unavailable("text-indent", "icon")
        ]
    );
    assert!(errors.iter().all(FoError::is_warning));
    assert_eq!(
        errors[0].to_string(),
        "the system font `caption` of `font` is not available; initial values are used instead"
    );
    let (initial, _) = refine(&Unknown, &options, &[]);
    for id in [
        P::FontStyle,
        P::FontVariant,
        P::FontWeight,
        P::FontSize,
        P::LineHeight,
        P::FontFamily,
        P::FontStretch,
        P::FontSizeAdjust,
    ] {
        assert_eq!(properties.value(id), initial.value(id), "{}", id.name());
    }
    assert_eq!(points(properties.value(P::TextIndent)), Some(12.0));

    // A document is still a valid one.
    let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font="menu">
        <fo:layout-master-set><fo:simple-page-master master-name="a">
            <fo:region-body/></fo:simple-page-master></fo:layout-master-set>
        <fo:page-sequence master-reference="a"><fo:flow flow-name="xsl-region-body">
            <fo:block>x</fo:block></fo:flow></fo:page-sequence></fo:root>"#;
    let tree = FoDocument::parse(document).expect("parses");
    assert_eq!(tree.warnings(), [unavailable("font", "menu")]);
}

#[test]
fn a_scope_can_supply_system_fonts() {
    let (properties, errors) = refine(&Known, &RefineOptions::default(), &[("font", "menu")]);
    assert_eq!(points(properties.value(P::FontSize)), Some(9.0));
    assert_eq!(properties.value(P::FontFamily), &Value::Text("Menu".into()));
    // It has not told everything about the font.
    assert!(matches!(
        errors[..],
        [FoError::SystemFontUnavailable { .. }]
    ));
}

// ----------------------------------------------------------------- sheet size

/// §7.31.21: `landscape` and `portrait` turn the target.
#[test]
fn the_sheet_is_an_option() {
    let a4 = RefineOptions {
        sheet_width: Length::from_points(595.0),
        sheet_height: Length::from_points(842.0),
        ..RefineOptions::default()
    };
    let turned = RefineOptions {
        sheet_width: a4.sheet_height,
        sheet_height: a4.sheet_width,
        ..a4
    };
    for options in [a4, turned] {
        for (text, width, height) in [("landscape", 842.0, 595.0), ("portrait", 595.0, 842.0)] {
            let key = PropertyKey::parse("size").expect("a property");
            let properties = refine_element(
                FoElement::SimplePageMaster,
                &[(key, text.to_owned())],
                &Unknown,
                &options,
                &mut Err,
            )
            .expect("no error");
            assert_eq!(points(properties.value(P::PageWidth)), Some(width));
            assert_eq!(points(properties.value(P::PageHeight)), Some(height));
        }
    }
}

// --------------------------------------------------------------- text-shadow

/// §7.17.5: `none | [<color> || <length> <length> <length>? ,]* …`.
#[test]
fn shadows_are_separated_by_commas_and_their_parts_by_spaces() {
    let shadow = |text| {
        let options = RefineOptions::default();
        let list = [("text-shadow", text)];
        let (properties, errors) = refine_as(FoElement::Leader, &Unknown, &options, &list);
        (properties.value(P::TextShadow).clone(), errors)
    };
    let pt = |points| Value::Length(Length::from_points(points));
    let red = Value::Color(Color::rgb(255, 0, 0));
    let one = Value::List(vec![red.clone(), pt(1.0), pt(2.0)]);
    let list = |shadows: &[&Value]| {
        let shadows = shadows.iter().map(|shadow| (*shadow).clone());
        (Value::List(shadows.collect()), vec![])
    };
    assert_eq!(shadow("red 1pt 2pt"), list(&[&one]));
    // The colour may come after the lengths.
    assert_eq!(shadow("1pt 2pt red"), list(&[&one]));
    assert_eq!(
        shadow("red 1pt 2pt, 3pt -4pt 5pt"),
        list(&[&one, &Value::List(vec![pt(3.0), pt(-4.0), pt(5.0)])])
    );
    assert_eq!(shadow("rgb(255, 0, 0) 0.5pt + 0.5pt 2pt"), list(&[&one]));
    assert_eq!(shadow("none"), (Value::keyword("none"), vec![]));
    // What has been read before this notation was.
    let flat = Value::List(vec![red, pt(1.0), pt(2.0)]);
    assert_eq!(shadow("red, 1pt, 2pt"), (flat, vec![]));

    for wrong in [
        "red",
        "1pt",
        "red 1pt",
        "red blue 1pt 2pt",
        "1pt 2pt 3pt 4pt",
        "1pt 10%",
        "1pt 2pt, none",
        "",
        "red 1pt 2pt,",
        ",red 1pt 2pt",
        "1pt 2pt,, 3pt 4pt",
        // "before or after the length values"
        "1pt red 2pt",
        "sunken",
    ] {
        let (value, errors) = shadow(wrong);
        assert_eq!(value, Value::keyword("none"), "{wrong}");
        assert_eq!(errors.len(), 1, "{wrong}");
    }
}
