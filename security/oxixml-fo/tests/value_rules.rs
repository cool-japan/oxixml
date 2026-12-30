//! Values that depend on a rule of a property definition: what a percentage
//! refers to, what a short form means, and which values are out of range.
//!
//! Expected values are worked out from the clauses that the tests name.

use oxixml_fo::property::{
    Conditionality, KeepValue, Length, LengthRange, Linear, Measure, PercentBase, Precedence,
    Space, StyleScope, refine_element,
};
use oxixml_fo::{
    FoElement, FoError, PropertyId as P, PropertyKey, RefineOptions, ResolvedProperties, Value,
};

struct Parent<'a>(Option<&'a ResolvedProperties>);

impl StyleScope for Parent<'_> {
    fn parent(&self) -> Option<&ResolvedProperties> {
        self.0
    }
}

type Attributes<'a> = &'a [(&'a str, &'a str)];

fn attributes(list: Attributes<'_>) -> Vec<(PropertyKey, String)> {
    let key = |name| PropertyKey::parse(name).expect("a property");
    list.iter()
        .map(|(name, value)| (key(name), (*value).to_owned()))
        .collect()
}

/// The properties of the last of these objects, each the child of the one
/// before, and the errors on it.
fn refine(objects: &[(FoElement, Attributes<'_>)]) -> (ResolvedProperties, Vec<FoError>) {
    let mut parent = None;
    let mut errors = Vec::new();
    for (element, list) in objects {
        errors.clear();
        let properties = refine_element(
            *element,
            &attributes(list),
            &Parent(parent.as_ref()),
            &RefineOptions::default(),
            &mut |error| {
                errors.push(error);
                Ok(())
            },
        )
        .expect("errors are collected");
        parent = Some(properties);
    }
    (parent.expect("an object"), errors)
}

/// The value of `property` on the last object, which has no errors.
fn value(objects: &[(FoElement, Attributes<'_>)], property: P) -> Value {
    let (properties, errors) = refine(objects);
    assert_eq!(errors, [], "{objects:?}");
    properties.value(property).clone()
}

/// The value one attribute gives an object of its own.
fn single(element: FoElement, name: &str, text: &str) -> Value {
    let id = PropertyKey::parse(name).expect("a property").id;
    value(&[(element, &[(name, text)])], id)
}

/// The message about one attribute, which must be an error and leave the
/// object as it is without the attribute.
fn rejected(element: FoElement, name: &str, text: &str) -> String {
    let (properties, errors) = refine(&[(element, &[(name, text)])]);
    let (without, _) = refine(&[(element, &[])]);
    assert_eq!(errors.len(), 1, "{name}={text:?}: {errors:?}");
    assert_eq!(properties, without, "{name}={text:?}");
    errors[0].to_string()
}

fn pt(points: f64) -> Length {
    Length::from_points(points)
}

fn length(points: f64) -> Value {
    Value::Length(pt(points))
}

fn assert_length(value: &Value, points: f64) {
    let found = value.as_length().map(Length::points);
    let is_close = found.is_some_and(|found| (found - points).abs() < 1e-9);
    assert!(is_close, "{value:?} is not {points}pt");
}

// ------------------------------------------------------------ long expressions

/// §5.9 has no limit for the length of an expression. These are far longer than
/// the call stack would be deep.
#[test]
fn long_chains_of_operators_are_evaluated() {
    const TERMS: usize = 100_000;
    let chain = |first: &str, link: &str| format!("{first}{}", link.repeat(TERMS));
    let indent = |text: &str| single(FoElement::Block, "text-indent", text);
    assert_eq!(indent(&chain("1pt", " + 1pt")), length(100_001.0));
    assert_eq!(indent(&chain("100000pt", " - 1pt")), length(0.0));
    assert_eq!(indent(&chain("3pt", " * 1")), length(3.0));
    assert_eq!(indent(&chain("3pt", " div 1")), length(3.0));
    assert_eq!(indent(&chain("3pt", " mod 5pt")), length(3.0));
    assert_eq!(indent(&chain("1pt", " + 2 * 1pt")), length(200_001.0));
    // One that turns out to be wrong only at its end.
    assert!(!rejected(FoElement::Block, "text-indent", &chain("1pt", " + 1pt + x")).is_empty());
}

// ----------------------------------------------------------------- baselines

/// §7.14.3: "The computed value of the property is this percentage multiplied by
/// the computed "line-height" of the parent area."
#[test]
fn baseline_shift_is_a_percentage_of_the_line_height_of_the_parent() {
    let shift = |parent: Attributes<'_>, percent| {
        value(
            &[
                (FoElement::Block, parent),
                // Its own font size and line height do not matter.
                (
                    FoElement::Inline,
                    &[
                        ("font-size", "5pt"),
                        ("line-height", "7pt"),
                        ("baseline-shift", percent),
                    ],
                ),
            ],
            P::BaselineShift,
        )
    };
    let ten = ("font-size", "10pt");
    assert_length(&shift(&[ten, ("line-height", "20pt")], "50%"), 10.0);
    assert_length(&shift(&[ten, ("line-height", "150%")], "20%"), 3.0);
    assert_length(&shift(&[ten, ("line-height", "3")], "-10%"), -3.0);
    let components = [
        ten,
        ("line-height", "20pt"),
        ("line-height.maximum", "30pt"),
    ];
    assert_length(&shift(&components, "10% + 1pt"), 3.0);
    // `normal` is up to the font (§7.16.4).
    assert_eq!(shift(&[ten], "50%"), Value::Percent(50.0));
    assert_eq!(
        shift(&[ten], "50% + 1pt"),
        Value::Linear(Linear {
            length: pt(1.0),
            percent: 50.0,
            base: PercentBase::LineHeight,
        })
    );
}

/// §7.14.1: a percentage refers to the "height" of a graphic, to the
/// "font-size" of a character and to the "line-height" of everything else.
#[test]
fn alignment_adjust_refers_to_the_object_itself() {
    let adjust = |element, list: &[(&str, &str)]| {
        let mut list = list.to_vec();
        list.push(("alignment-adjust", "50%"));
        let parent: Attributes<'_> = &[("font-size", "10pt"), ("line-height", "99pt")];
        let objects = [(FoElement::Block, parent), (element, list.as_slice())];
        value(&objects, P::AlignmentAdjust)
    };
    let inline = FoElement::Inline;
    assert_length(&adjust(inline, &[("line-height", "20pt")]), 10.0);
    assert_length(
        &adjust(inline, &[("font-size", "8pt"), ("line-height", "2")]),
        8.0,
    );
    assert_eq!(
        adjust(inline, &[("line-height", "normal")]),
        Value::Percent(50.0)
    );
    assert_length(&adjust(FoElement::Character, &[]), 5.0);
    for graphic in [FoElement::ExternalGraphic, FoElement::InstreamForeignObject] {
        assert_length(&adjust(graphic, &[("height", "30pt")]), 15.0);
        // §5.3.3: the height of a vertical writing mode is the other dimension.
        let block = ("block-progression-dimension", "40pt");
        assert_length(&adjust(graphic, &[block]), 20.0);
        assert_length(
            &adjust(
                graphic,
                &[
                    ("inline-progression-dimension", "6pt"),
                    ("writing-mode", "tb-rl"),
                ],
            ),
            3.0,
        );
        // The height is known when the picture is.
        assert_eq!(adjust(graphic, &[]), Value::Percent(50.0));
    }
    // §7.31.22 maps a percentage of `vertical-align` to `alignment-adjust`.
    let objects: [(FoElement, Attributes<'_>); 1] = [(
        inline,
        &[("line-height", "20pt"), ("vertical-align", "25%")],
    )];
    assert_length(&value(&objects, P::AlignmentAdjust), 5.0);
}

// --------------------------------------------------------------- line-height

fn line(minimum: f64, optimum: f64, maximum: f64) -> Value {
    Value::Space(Space {
        minimum: Measure::Length(pt(minimum)),
        optimum: Measure::Length(pt(optimum)),
        maximum: Measure::Length(pt(maximum)),
        precedence: Precedence::Force,
        conditionality: Conditionality::Retain,
    })
}

/// §7.16.4: a short form sets `.minimum`, `.optimum` and `.maximum` to the
/// length, `.precedence` to `force` and `.conditionality` to `retain`.
#[test]
fn short_forms_of_line_height_are_forced_and_retained() {
    let height = |list: &[(&str, &str)]| {
        let mut all = vec![("font-size", "10pt")];
        all.extend_from_slice(list);
        value(&[(FoElement::Block, all.as_slice())], P::LineHeight)
    };
    assert_eq!(height(&[("line-height", "12pt")]), line(12.0, 12.0, 12.0));
    assert_eq!(height(&[("line-height", "150%")]), line(15.0, 15.0, 15.0));
    assert_eq!(height(&[("line-height", "2em")]), line(20.0, 20.0, 20.0));
    // The number itself is inherited, not a length.
    assert_eq!(height(&[("line-height", "1.5")]), Value::Number(1.5));

    // A component of a number or of `normal` needs lengths for the others.
    assert_eq!(
        height(&[("line-height", "1.5"), ("line-height.minimum", "11pt")]),
        line(11.0, 15.0, 15.0)
    );
    assert_eq!(
        height(&[("line-height.maximum", "20pt")]),
        line(12.0, 12.0, 20.0)
    );
    // "Negative values … will be interpreted as 0pt."
    assert_eq!(
        height(&[("line-height", "15pt"), ("line-height.minimum", "-1pt")]),
        line(0.0, 15.0, 15.0)
    );
}

// -------------------------------------------------------------- font-stretch

/// §7.9.5: `wider` and `narrower` select the next value after the inherited one.
#[test]
fn relative_font_stretch_is_a_step_from_the_parent() {
    let step = |parent, child| {
        value(
            &[
                (FoElement::Block, &[("font-stretch", parent)]),
                (FoElement::Block, &[("font-stretch", child)]),
            ],
            P::FontStretch,
        )
    };
    for (parent, child, expected) in [
        ("normal", "wider", "semi-expanded"),
        ("normal", "narrower", "semi-condensed"),
        ("semi-condensed", "wider", "normal"),
        ("condensed", "narrower", "extra-condensed"),
        ("ultra-expanded", "wider", "ultra-expanded"),
        ("ultra-condensed", "narrower", "ultra-condensed"),
    ] {
        let found = step(parent, child);
        assert_eq!(found, Value::keyword(expected), "{parent} {child}");
    }
}

// ------------------------------------------------------------ size, xml:lang

/// §7.31.21: "landscape: Overrides the target's orientation. The page box is the
/// same size as the target, and the longer sides are horizontal."
#[test]
fn landscape_and_portrait_turn_the_sheet() {
    let size = |text| {
        let (properties, errors) = refine(&[(FoElement::SimplePageMaster, &[("size", text)])]);
        assert_eq!(errors, []);
        [P::PageWidth, P::PageHeight].map(|id| properties.value(id).clone())
    };
    // The fallback of §7.27.13 and §7.27.15 for a sheet nobody has specified.
    let [width, height] = size("landscape");
    assert_length(&width, 11.0 * 72.0);
    assert_length(&height, 8.26 * 72.0);
    let [width, height] = size("portrait");
    assert_length(&width, 8.26 * 72.0);
    assert_length(&height, 11.0 * 72.0);
    assert_eq!(
        size("auto"),
        [Value::keyword("auto"), Value::keyword("auto")]
    );
}

/// §7.31.24: `xml:lang` sets `language` and `country`. RFC 3066 and its
/// successor BCP 47 say what the other parts of a tag are.
#[test]
fn only_the_region_of_a_language_tag_is_a_country() {
    let parent: Attributes<'_> = &[("xml:lang", "en-GB")];
    for (tag, language, country) in [
        ("de", "de", "none"),
        ("de-CH", "de", "CH"),
        ("zh-Hant", "zh", "none"),
        ("zh-Hant-TW", "zh", "TW"),
        ("zh-yue-HK", "zh", "HK"),
        ("es-419", "es", "419"),
        ("de-CH-1901", "de", "CH"),
        ("en-a-us", "en", "none"),
        ("i-klingon", "none", "none"),
        ("", "none", "none"),
    ] {
        let objects: [(FoElement, Attributes<'_>); 2] = [
            (FoElement::Block, parent),
            (FoElement::Block, &[("xml:lang", tag)]),
        ];
        let (properties, errors) = refine(&objects);
        assert_eq!(errors, [], "{tag}");
        let found = |id| properties.value(id).as_str().map(str::to_owned);
        assert_eq!(found(P::Language).as_deref(), Some(language), "{tag}");
        assert_eq!(found(P::Country).as_deref(), Some(country), "{tag}");
        assert!(properties.value(P::Script).is_keyword("auto"), "{tag}");
    }
}

// -------------------------------------------------------------------- ranges

/// §5.9.5 computes in IEEE 754, but no property has an infinite value.
#[test]
fn results_are_finite() {
    let block = FoElement::Block;
    let huge = format!("1{}", "0".repeat(400));
    for (name, text) in [
        ("text-indent", "1pt div 0"),
        ("text-indent", "0pt div 0"),
        ("text-indent", "(1pt div 0) * 0"),
        ("text-indent", &format!("{huge}pt")),
        ("text-indent", &format!("{huge}%")),
        ("line-height", "1 div 0"),
        ("line-height", "0 div 0"),
        ("orphans", "1 div 0"),
        ("space-before", "-1pt div 0"),
        ("space-before.optimum", "1pt div 0"),
        ("space-before.precedence", "1 div 0"),
        ("keep-together", "1 div 0"),
        ("color", "rgb(0 div 0, 0, 0)"),
        ("color", "rgb-icc(0, 0, 0, p, 1 div 0)"),
    ] {
        rejected(block, name, text);
    }
    let graphic = FoElement::ExternalGraphic;
    rejected(graphic, "glyph-orientation-vertical", "infdeg");
    rejected(
        FoElement::TableColumn,
        "column-width",
        "proportional-column-width(1 div 0)",
    );
    // They are intermediate values like any other.
    assert_eq!(
        single(block, "text-indent", "min(1pt div 0, 3pt)"),
        length(3.0)
    );
}

/// Lengths have a bound, [`i32::MAX`] millipoints, so that sums of them do not
/// overflow.
#[test]
fn lengths_are_bounded() {
    let block = FoElement::Block;
    let largest = f64::from(i32::MAX) / 1000.0;
    let indent = |text: &str| single(block, "text-indent", text);
    assert_eq!(indent("2147483.647pt"), length(largest));
    assert_eq!(indent("-2147483.647pt"), length(-largest));
    rejected(block, "text-indent", "2147483.648pt");
    rejected(block, "text-indent", "-1e9");
    rejected(block, "font-size", "999999in");
    rejected(block, "space-before.maximum", "2147484pt");

    // Values that grow from object to object stop at the bound.
    let mut objects: Vec<(FoElement, Attributes<'_>)> = vec![
        (
            block,
            &[("font-size", "larger"), ("margin-left", "2000000pt")]
        );
        100
    ];
    let (properties, errors) = refine(&objects);
    let size = properties
        .value(P::FontSize)
        .as_length()
        .map(Length::points);
    assert!(size.is_some_and(|size| size <= largest), "{size:?}");
    assert!(matches!(errors[..], [FoError::InvalidPropertyValue { .. }]));
    assert_eq!(properties.value(P::StartIndent), &length(largest));
    objects.push((block, &[]));
    assert_eq!(value(&objects, P::StartIndent), length(largest));

    // So do the integers of keeps, precedences and layers.
    let huge = "99999999999";
    let (properties, _) = refine(&[(
        block,
        &[("keep-together", huge), ("space-before.precedence", huge)],
    )]);
    let keep = properties.value(P::KeepTogether).as_keep();
    let strength = keep.map(|keep| keep.within_page);
    assert_eq!(strength, Some(KeepValue::Strength(i32::MAX)));
    let space = properties.value(P::SpaceBefore).as_space();
    assert_eq!(
        space.map(|space| space.precedence),
        Some(Precedence::Value(i32::MAX))
    );
    let layer: Attributes<'_> = &[("z-index", "9223372036854775807")];
    let container = FoElement::BlockContainer;
    assert_eq!(
        value(&[(container, layer), (container, layer)], P::ZIndex),
        Value::Integer(i64::MAX)
    );
}

/// Negative values are "not permitted" or "illegal" for these: §7.8.9, §7.8.21,
/// §7.8.31, §7.8.35, §7.9.4, §7.15.6, §7.15.14, §7.16.4, §7.30.6 and §7.31.9.
#[test]
fn negative_values_are_errors_where_the_specification_says_so() {
    let container = FoElement::BlockContainer;
    for (element, name) in [
        (container, "padding-top"),
        (container, "padding-before"),
        (container, "padding-start.length"),
        (container, "padding"),
        (container, "border-top-width"),
        (container, "border-before-width.length"),
        (container, "border-width"),
        (container, "border"),
        (container, "font-size"),
        (container, "line-height"),
        (container, "height"),
        (container, "width"),
        (FoElement::Table, "border-separation"),
        (FoElement::Table, "border-spacing"),
        (FoElement::ChangeBarBegin, "change-bar-width"),
    ] {
        let message = rejected(element, name, "-1pt");
        assert!(message.contains("negative"), "{name}: {message}");
        let (_, errors) = refine(&[(element, &[(name, "0pt")])]);
        assert_eq!(errors, [], "{name}");
    }
    rejected(container, "line-height", "-1.2");
    rejected(container, "line-height", "-50%");
    rejected(container, "font-size", "-50%");
    rejected(container, "padding-top", "-10%");
    rejected(container, "padding-top", "-1pt - 1%");
    // What is negative only for some widths is for layout to find out.
    single(container, "padding-top", "10% - 1pt");
    // Everything else may be negative.
    assert_eq!(single(container, "margin-left", "-1pt"), length(-1.0));
    assert_eq!(single(container, "text-indent", "-1pt"), length(-1.0));
}

/// §7.15.3, §7.15.7, §7.27.3 and §7.27.4: a negative value "is treated as if
/// 0pt had been specified".
#[test]
fn negative_values_are_zero_where_the_specification_says_so() {
    let zero = Value::LengthRange(LengthRange::uniform(Measure::ZERO));
    let container = FoElement::BlockContainer;
    for name in [
        "block-progression-dimension",
        "inline-progression-dimension",
    ] {
        assert_eq!(single(container, name, "-1pt"), zero);
        let minimum = single(container, &format!("{name}.minimum"), "-1pt");
        let minimum = minimum.as_length_range().map(|range| range.minimum);
        assert_eq!(minimum, Some(Measure::ZERO));
    }
    // §5.3.3 makes components of the dimensions of these.
    for (name, dimension) in [
        ("min-height", P::BlockProgressionDimension),
        ("max-height", P::BlockProgressionDimension),
        ("min-width", P::InlineProgressionDimension),
        ("max-width", P::InlineProgressionDimension),
    ] {
        assert_eq!(single(container, name, "-1pt"), length(0.0), "{name}");
        let range = value(&[(container, &[(name, "-1pt")])], dimension);
        let range = range.as_length_range().expect("a range");
        let component = if name.starts_with("min") {
            range.minimum
        } else {
            range.maximum
        };
        assert_eq!(component, Measure::ZERO, "{name}");
    }
    assert_eq!(
        single(FoElement::RegionBody, "column-gap", "-1pt"),
        length(0.0)
    );
    assert_eq!(
        single(FoElement::RegionBefore, "extent", "-1pt"),
        length(0.0)
    );
}

/// "If a non-positive or non-integer value is provided, the value will be
/// rounded to the nearest integer value greater than or equal to 1."
#[test]
fn counts_are_rounded() {
    let count = |element, name, text| single(element, name, text).as_number();
    for (element, name) in [
        (FoElement::RegionBody, "column-count"),
        (FoElement::TableColumn, "column-number"),
        (FoElement::TableColumn, "number-columns-repeated"),
        (FoElement::TableCell, "number-columns-spanned"),
        (FoElement::TableCell, "number-rows-spanned"),
        (FoElement::Block, "hyphenation-push-character-count"),
        (FoElement::Block, "hyphenation-remain-character-count"),
        (FoElement::Block, "hyphenation-ladder-count"),
        (FoElement::PageSequence, "initial-page-number"),
    ] {
        for (text, expected) in [
            ("3", 3.0),
            ("2.4", 2.0),
            // `round()` of §5.10.1: "If there are two such numbers, then the
            // one that is closest to positive infinity".
            ("2.5", 3.0),
            ("0", 1.0),
            ("0.2", 1.0),
            ("-7", 1.0),
        ] {
            assert_eq!(count(element, name, text), Some(expected), "{name}={text}");
        }
    }
    // §7.27.10: "… greater than or equal to 0".
    let repeats = |text| {
        count(
            FoElement::RepeatablePageMasterReference,
            "maximum-repeats",
            text,
        )
    };
    assert_eq!(repeats("0"), Some(0.0));
    assert_eq!(repeats("-1"), Some(0.0));
    assert_eq!(repeats("1.6"), Some(2.0));
}

/// §7.20.6 and §7.20.7 take an `<integer>` and, like CSS2 §13.3.3, do not
/// restrict it. A minimum of 0 lines always holds.
#[test]
fn numbers_of_lines_have_no_range() {
    for name in ["orphans", "widows"] {
        for number in [0, 1, 7, -1] {
            let found = single(FoElement::Block, name, &number.to_string());
            assert_eq!(found, Value::Integer(number), "{name}");
        }
    }
}

/// §7.9.9: the weights are 100 to 900.
#[test]
fn font_weights_have_a_range() {
    let block = FoElement::Block;
    for weight in ["0", "99", "901", "1000", "-400"] {
        rejected(block, "font-weight", weight);
    }
    for weight in [100, 400, 900] {
        let found = single(block, "font-weight", &weight.to_string());
        assert_eq!(found, Value::Integer(weight));
    }
}

// ---------------------------------------------------------- strings and names

/// §5.11: a `<string>` "must be a quoted value, an NCName, or a expression that
/// evaluates to a <string>", so `middle` is one to align on (§7.16.9).
#[test]
fn text_align_takes_quoted_strings_and_names() {
    let block = FoElement::Block;
    for (text, string) in [("'.'", "."), ("'middle'", "middle"), ("middle", "middle")] {
        let found = single(block, "text-align", text);
        assert_eq!(found, Value::Text(string.into()), "{text}");
    }
    let parent: Attributes<'_> = &[("text-align", "','")];
    let child: Attributes<'_> = &[("text-align", "from-parent()")];
    assert_eq!(
        value(&[(block, parent), (block, child)], P::TextAlign),
        Value::Text(",".into())
    );
}

/// No shorthand is empty, nor is a name of a font or a country.
#[test]
fn empty_values_are_errors() {
    let block = FoElement::Block;
    for name in [
        "background",
        "border",
        "border-top",
        "border-width",
        "font",
        "margin",
        "padding",
        "vertical-align",
        "white-space",
        "font-family",
        "country",
        "language",
        "script",
        "text-align",
        "font-size",
        "color",
    ] {
        rejected(block, name, "");
        rejected(block, name, "  ");
    }
    // A space is a character.
    let space = single(FoElement::Character, "character", " ");
    assert_eq!(space, Value::Character(' '));
}

/// The computed value of `font-size="medium"` is a length, also for an object
/// that asks for it from outside of the tree (§5.10.4).
#[test]
fn the_initial_font_size_is_a_length() {
    let indent = single(
        FoElement::Block,
        "text-indent",
        "from-parent(font-size) * 2",
    );
    assert_eq!(indent, length(24.0));
}

/// §5.11: `.precedence` is a number or `force`, `.conditionality` is `discard`
/// or `retain`.
#[test]
fn components_take_their_own_values_only() {
    let block = FoElement::Block;
    rejected(block, "space-before.conditionality", "force");
    rejected(block, "space-before.conditionality", "1");
    rejected(block, "space-before.precedence", "retain");
    rejected(block, "border-before-width.conditionality", "2");
}

/// CSS2 allows one width, one style and one colour, §7.31.3.
#[test]
fn a_border_has_one_value_of_each_kind() {
    rejected(FoElement::Block, "border", "1pt 2pt solid");
    rejected(FoElement::Block, "border", "solid dotted");
    let (properties, errors) =
        refine(&[(FoElement::Block, &[("border", "max(1pt, 2pt) solid red")])]);
    assert_eq!(errors, []);
    assert_eq!(properties.value(P::BorderTopWidth), &length(2.0));
}

// ------------------------------------------------- values of other properties

/// §5.9.12: "If the expression value cannot be converted to the necessary type
/// for the property value, it is an error."
#[test]
fn a_function_returns_a_value_of_the_right_type() {
    let block = FoElement::Block;
    for (element, name, text) in [
        (block, "color", "from-parent(font-size)"),
        (block, "font-size", "from-parent(color)"),
        (block, "start-indent", "from-parent(font-family)"),
        (block, "orphans", "from-parent(font-size)"),
        (block, "border-top-color", "from-parent(border-top-width)"),
        // §5.9.12: "Conversions of compound property values are not allowed".
        (block, "margin-top", "from-parent(space-before)"),
        (block, "space-before.optimum", "from-parent(space-before)"),
        // §5.10.4: only on an `fo:table-column`.
        (
            FoElement::BlockContainer,
            "width",
            "proportional-column-width(1)",
        ),
        (block, "font-size", "proportional-column-width(2) + 1pt"),
        // §5.10.4: a shorthand as an argument has to be the property itself.
        (block, "color", "from-parent(border)"),
        (block, "text-indent", "from-parent(text-indnt)"),
    ] {
        rejected(element, name, text);
    }
    // As a part of an expression the type may be another.
    assert_eq!(
        single(block, "orphans", "from-parent(font-size) div 4pt"),
        Value::Integer(3)
    );
    assert_eq!(
        single(block, "background-color", "from-parent(color)"),
        Value::Color(oxixml_fo::property::Color::BLACK)
    );
}

/// §7.9.4 and §7.16.4: the computed value is a length, also if a function takes
/// a percentage from a property that keeps it.
#[test]
fn a_percentage_of_another_property_is_one_of_the_font_size() {
    let block = FoElement::Block;
    let parent: Attributes<'_> = &[("font-size", "20pt"), ("text-indent", "50%")];
    let size: Attributes<'_> = &[("font-size", "from-parent(text-indent)")];
    assert_eq!(
        value(&[(block, parent), (block, size)], P::FontSize),
        length(10.0)
    );
    let height: Attributes<'_> = &[("line-height", "from-parent(text-indent)")];
    assert_eq!(
        value(&[(block, parent), (block, height)], P::LineHeight),
        line(10.0, 10.0, 10.0)
    );
    let mixed: Attributes<'_> = &[("text-indent", "50% + 1pt")];
    let (properties, errors) = refine(&[(block, mixed), (block, size)]);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(properties.value(P::FontSize), &length(12.0));
}

/// `from-parent()` without an argument is right for every property (§5.10.4).
#[test]
fn every_property_can_be_taken_from_the_parent() {
    let mut count = 0;
    for element in FoElement::all() {
        let (initial, _) = refine(&[(*element, &[])]);
        for (id, expected) in &initial {
            if matches!(id, P::ZIndex | P::ColumnNumber) {
                continue; // §5.4.5, §5.4.2: these depend on more.
            }
            let found = value(
                &[(*element, &[]), (*element, &[(id.name(), "from-parent()")])],
                id,
            );
            assert_eq!(&found, expected, "{} on {element:?}", id.name());
            count += 1;
        }
    }
    assert!(count > 5000, "{count}");
}

/// §5.9.12 permits functions that name a component of the same kind, and
/// `inherit` is a value of a component as well.
#[test]
fn components_can_be_taken_from_the_parent() {
    let parent: Attributes<'_> = &[
        ("font-size", "10pt"),
        ("line-height", "1.5"),
        ("space-before", "5pt"),
        ("space-before.maximum", "8pt"),
        ("space-before.precedence", "force"),
        ("space-before.conditionality", "retain"),
        ("keep-with-next.within-page", "always"),
        ("keep-with-next.within-line", "7"),
    ];
    let child = |name: &str, text: &str| {
        let id = PropertyKey::parse(name).expect("a property").id;
        value(
            &[
                (FoElement::Block, parent),
                (FoElement::Block, &[("font-size", "20pt"), (name, text)]),
            ],
            id,
        )
    };
    for form in ["inherit", "from-parent()", "from-parent(NAME)"] {
        let part = |name: &str| child(name, &form.replace("NAME", name));
        let space = |name: &str| part(name).as_space().expect("a space");
        let maximum = space("space-before.maximum");
        assert_eq!(maximum.maximum, Measure::Length(pt(8.0)), "{form}");
        assert_eq!(maximum.optimum, Measure::ZERO, "{form}");
        assert_eq!(maximum.precedence, Precedence::INITIAL, "{form}");
        assert_eq!(
            space("space-before.precedence").precedence,
            Precedence::Force
        );
        assert_eq!(
            space("space-before.conditionality").conditionality,
            Conditionality::Retain
        );
        let keep = |name: &str| part(name).as_keep().expect("a keep");
        assert_eq!(
            keep("keep-with-next.within-page").within_page,
            KeepValue::Always
        );
        assert_eq!(
            keep("keep-with-next.within-line").within_line,
            KeepValue::Strength(7)
        );
        assert_eq!(
            keep("keep-with-next.within-page").within_line,
            KeepValue::Auto
        );
        // The number 1.5 is 15pt on the parent and 30pt here.
        assert_eq!(part("line-height.minimum"), line(15.0, 30.0, 30.0));
    }
    assert_eq!(
        child("text-indent", "from-parent(space-before.maximum) * 2"),
        length(16.0)
    );
}

/// CSS2 §15.2.5: `<font-size> [ / <line-height>]?`, with or without white space.
#[test]
fn the_slash_in_font_may_have_spaces() {
    for text in [
        "10pt/14pt serif",
        "10pt / 14pt serif",
        "10pt/ 14pt serif",
        "10pt /14pt serif",
    ] {
        let (properties, errors) = refine(&[(FoElement::Block, &[("font", text)])]);
        assert_eq!(errors, [], "{text}");
        assert_eq!(properties.value(P::FontSize), &length(10.0), "{text}");
        assert_eq!(
            properties.value(P::LineHeight),
            &line(14.0, 14.0, 14.0),
            "{text}"
        );
        assert_eq!(
            properties.value(P::FontFamily),
            &Value::keyword("serif"),
            "{text}"
        );
    }
    for text in [
        "10pt/",
        "10pt /",
        "10pt / serif",
        "/ 14pt serif",
        "10pt / 14pt",
    ] {
        rejected(FoElement::Block, "font", text);
    }
}

// ------------------------------------------------------------------ messages

/// Messages quote the stylesheet, not the data structures of this crate.
#[test]
fn messages_show_the_source_text() {
    let block = FoElement::Block;
    for (name, text, expected) in [
        ("start-indent", "1pt +", "unexpected end of the expression"),
        ("start-indent", "1pt 2.50pt", "trailing `2.50pt`"),
        ("start-indent", "(1pt solid", "expected `)`, found `solid`"),
        (
            "start-indent",
            "(1pt",
            "expected `)`, found the end of the expression",
        ),
        ("start-indent", "* 2", "unexpected `*`"),
        ("start-indent", "1pt + red", "`red` is not a numeric"),
        ("start-indent", "-auto", "cannot negate `auto`"),
        ("space-before", "2", "expected a length, got `2`"),
        ("space-before", "#abc", "expected a length, got `#aabbcc`"),
        ("space-before", "'x'", "expected a length, got `'x'`"),
        (
            "space-before",
            "1pt * 2pt",
            "expected a length, got `2` of unit power 2",
        ),
        (
            "space-before.precedence",
            "x",
            "expected an integer, got `x`",
        ),
        ("hyphenate", "yes", "`yes` is not one of [false, true]"),
        ("color", "redd", "`redd` is not a colour"),
        ("orphans", "many", "`many` is not an integer"),
        (
            "border-top-color",
            "redd",
            "`redd` is not a colour, and it is not one of [transparent]",
        ),
    ] {
        let message = rejected(block, name, text);
        assert!(message.ends_with(expected), "{name}={text}: {message}");
    }
}

/// Of several values for a property the last one counts, as documented.
#[test]
fn later_pairs_win() {
    let pairs = vec![
        (P::Color, Value::Integer(1)),
        (P::Orphans, Value::Integer(2)),
        (P::Color, Value::Integer(3)),
    ];
    let properties = ResolvedProperties::from_pairs(pairs);
    assert_eq!(properties.len(), 2);
    assert_eq!(properties.value(P::Color), &Value::Integer(3));
}

// ------------------------------------------------------------ change bars

/// §7.30.3 and §7.30.6: "Relative lengths (i.e., percentage values and lengths
/// with units of "em") are not permitted for the value of this property."
#[test]
fn the_offset_and_the_width_of_a_change_bar_are_not_relative() {
    for name in ["change-bar-offset", "change-bar-width"] {
        for relative in [
            "1em",
            "50%",
            "3pt + 0.5em",
            "2 * 1em",
            "4pt - 1%",
            "max(1pt, 1em)",
        ] {
            let message = rejected(FoElement::ChangeBarBegin, name, relative);
            assert!(message.contains("is not allowed here"), "{name}: {message}");
        }
        assert_eq!(
            single(FoElement::ChangeBarBegin, name, "3pt + 1mm * 0"),
            length(3.0)
        );
        // The computed value of a font size is an absolute length.
        let absolute = value(
            &[
                (FoElement::Block, &[("font-size", "9pt")]),
                (
                    FoElement::ChangeBarBegin,
                    &[(name, "from-parent(font-size)")],
                ),
            ],
            PropertyKey::parse(name).expect("a property").id,
        );
        assert_eq!(absolute, length(9.0));
    }
}

/// §7.30.6 has the keywords of a `<border-width>`, for which §7.8.9 sets "a User
/// Agent dependent length": the same for a change bar and for a border.
#[test]
fn the_width_of_a_change_bar_is_a_length() {
    let initial = value(&[(FoElement::ChangeBarBegin, &[])], P::ChangeBarWidth);
    assert_eq!(initial, length(1.0));
    for keyword in ["thin", "medium", "thick"] {
        let border = [("border-top-style", "solid"), ("border-top-width", keyword)];
        let border = value(&[(FoElement::Block, &border)], P::BorderTopWidth);
        assert!(border.as_length().is_some(), "{border:?}");
        let list = [("change-bar-width", keyword)];
        assert_eq!(
            value(&[(FoElement::ChangeBarBegin, &list)], P::ChangeBarWidth),
            border
        );
    }
}

/// §7.8.31: a `<padding-width>` is a length or a percentage and has none of the
/// keywords of a border.
#[test]
fn a_padding_has_no_keywords() {
    for name in ["padding-before", "padding-end.length", "padding-top"] {
        rejected(FoElement::Block, name, "medium");
    }
    // Nor are the keywords of these a width.
    assert_eq!(
        single(FoElement::Block, "speech-rate", "medium"),
        Value::keyword("medium")
    );
}

// ----------------------------------------------------------------- regions

/// §6.4.14: "The values of the padding and border-width traits must be "0"."
/// §5.3.2 then makes the margin equal to the indent.
#[test]
fn a_region_has_neither_border_nor_padding() {
    const EDGES: [P; 16] = [
        P::PaddingBefore,
        P::PaddingAfter,
        P::PaddingStart,
        P::PaddingEnd,
        P::PaddingTop,
        P::PaddingBottom,
        P::PaddingLeft,
        P::PaddingRight,
        P::BorderBeforeWidth,
        P::BorderAfterWidth,
        P::BorderStartWidth,
        P::BorderEndWidth,
        P::BorderTopWidth,
        P::BorderBottomWidth,
        P::BorderLeftWidth,
        P::BorderRightWidth,
    ];
    let list = [
        ("padding", "10pt 5%"),
        ("border", "5pt solid red"),
        ("border-top-width", "0pt"),
        ("background-color", "blue"),
    ];
    for region in [
        FoElement::RegionBody,
        FoElement::RegionBefore,
        FoElement::RegionAfter,
        FoElement::RegionStart,
        FoElement::RegionEnd,
    ] {
        let (properties, errors) = refine(&[(region, &list)]);
        for edge in EDGES {
            let width = match properties.value(edge) {
                Value::LengthConditional(width) => Some(width.length),
                width => width.as_measure(),
            };
            assert_eq!(width, Some(Measure::ZERO), "{}", edge.name());
        }
        let expected = ["border", "padding"].map(|property| FoError::RegionBorderOrPadding {
            region,
            property: property.to_owned(),
        });
        assert_eq!(errors, expected);
        assert!(errors.iter().all(FoError::is_warning));
    }

    // An indent of 20pt is a margin of 20pt, and the other way round.
    let body = |list| refine(&[(FoElement::RegionBody, list)]).0;
    let indented = body(&[("start-indent", "20pt"), ("padding-left", "3pt")]);
    assert_eq!(*indented.value(P::MarginLeft), length(20.0));
    assert_eq!(*indented.value(P::MarginRight), length(0.0));
    let margin = body(&[("margin-left", "7pt"), ("border-left", "1pt solid")]);
    assert_eq!(*margin.value(P::StartIndent), length(7.0));

    // Nothing to report where there is no width.
    for none in [
        ("padding", "0pt"),
        ("border", "3pt none"),
        ("border-color", "red"),
    ] {
        let (_, errors) = refine(&[(FoElement::RegionBody, &[none])]);
        assert_eq!(errors, [], "{none:?}");
    }
}

// ------------------------------------------ functions in parts of a shorthand

/// §5.10.4 gives a function the type of the property it names, and §7.31.3 and
/// §7.31.1 tell the parts of these shorthands apart by their type.
#[test]
fn a_property_value_function_may_be_a_part_of_a_shorthand() {
    let parent: Attributes<'_> = &[
        ("border-top-width", "3pt"),
        ("border-top-style", "dashed"),
        ("border-top-color", "red"),
        ("color", "blue"),
        ("background-image", "url(a.png)"),
        ("background-repeat", "no-repeat"),
        ("background-attachment", "fixed"),
        ("background-position-horizontal", "4pt"),
        ("background-position-vertical", "6pt"),
    ];
    let child = |name: &str, text: &str, property| {
        value(
            &[
                (FoElement::Block, parent),
                (FoElement::Block, &[(name, text)]),
            ],
            property,
        )
        .to_string()
    };
    for shorthand in ["border", "border-left"] {
        for (text, expected) in [
            (
                "1pt solid from-parent(border-top-color)",
                ["1pt", "solid", "#ff0000"],
            ),
            (
                "from-parent(color) from-parent( 'border-top-style' ) 1pt",
                ["1pt", "dashed", "#0000ff"],
            ),
            (
                "solid from-parent(border-top-width) green",
                ["3pt", "solid", "#008000"],
            ),
            (
                "solid from-parent(border-top-width) * 2 + 1pt red",
                ["7pt", "solid", "#ff0000"],
            ),
            (
                "inherited-property-value(font-size) solid red",
                ["12pt", "solid", "#ff0000"],
            ),
        ] {
            let edge = [P::BorderLeftWidth, P::BorderLeftStyle, P::BorderLeftColor];
            assert_eq!(
                edge.map(|id| child(shorthand, text, id)),
                expected,
                "{text}"
            );
        }
    }

    let background = |text| {
        [
            P::BackgroundColor,
            P::BackgroundImage,
            P::BackgroundRepeat,
            P::BackgroundAttachment,
            P::BackgroundPositionHorizontal,
            P::BackgroundPositionVertical,
        ]
        .map(|id| child("background", text, id))
    };
    let image = child("background", "url(a.png)", P::BackgroundImage);
    assert_eq!(
        background("from-parent(color)"),
        ["#0000ff", "none", "repeat", "scroll", "0%", "0%"]
    );
    assert_eq!(
        background(
            "from-parent(background-repeat) from-parent(background-image) \
             from-parent(background-attachment) 1pt \
             from-parent(background-position-vertical)"
        ),
        ["transparent", &image, "no-repeat", "fixed", "1pt", "6pt"]
    );

    // Two of a kind, a value of another type, and a function that does not say
    // which of the parts it is.
    for wrong in [
        "red from-parent(color)",
        "1pt from-parent(text-align)",
        "1pt solid from-parent()",
        "1pt solid from-parent(border-top)",
    ] {
        rejected(FoElement::Block, "border", wrong);
    }
}

/// §5.9.5: the operand of the unary minus is an expression, so a property value function may be one.
#[test]
fn the_value_of_a_property_value_function_can_be_negated() {
    let parent: Attributes<'_> = &[
        ("font-size", "10pt"),
        ("text-indent", "3pt"),
        ("start-indent", "5%"),
        ("widows", "2"),
    ];
    for (name, text, expected) in [
        ("text-indent", "-from-parent(text-indent)", "-3pt"),
        ("text-indent", "1pt + -from-parent(font-size)", "-9pt"),
        ("text-indent", "-from-parent(start-indent)", "-5%"),
        ("z-index", "-inherited-property-value(widows)", "-2"),
    ] {
        let found = value(
            &[
                (FoElement::Block, parent),
                (FoElement::BlockContainer, &[(name, text)]),
            ],
            PropertyKey::parse(name).expect("a property").id,
        );
        assert_eq!(found.to_string(), expected, "{name}={text:?}");
    }
    rejected(FoElement::Block, "text-indent", "-from-parent(color)");
}
