//! End-to-end tests driving [`Linter::lint`] over small, hand-written SVG
//! documents — one fixture per rule, covering both a positive case (the
//! code fires) and a negative case (it does not), per this crate's mission
//! brief. Narrower, single-function unit tests live alongside the code
//! they test (`content.rs`, and inline in `attrs.rs`/`refs.rs`).
//!
//! Every fixture's root element carries `xmlns="http://www.w3.org/2000/svg"`
//! — without it, the document element is not in [`crate::ns::SVG_NAMESPACE`]
//! and `lint` short-circuits to a lone [`codes::NOT_SVG`], which would make
//! every *negative* assertion in this file pass for the wrong reason. The
//! shared [`lint_codes`] helper guards against exactly that by asserting
//! [`codes::NOT_SVG`] is absent before returning anything to the caller.

use oxixml_dom::build::parse_str;

use crate::lint::diagnostic::{LintOptions, Severity, codes};

use super::Linter;

/// Lints `svg` with every check enabled and returns the codes found, in
/// the order [`Linter::lint`] returned them. Panics if `svg` does not
/// parse as XML, or if the document element is not in the SVG namespace
/// (see the [module documentation](self)).
fn lint_codes(svg: &str) -> Vec<&'static str> {
    lint_codes_with(svg, &Linter::new())
}

/// As [`lint_codes`], but with a caller-supplied [`Linter`] (for the
/// [`LintOptions`] toggle tests).
fn lint_codes_with(svg: &str, linter: &Linter) -> Vec<&'static str> {
    let doc =
        parse_str(svg).unwrap_or_else(|e| panic!("fixture {svg:?} is not well-formed XML: {e}"));
    let diagnostics = linter.lint(&doc);
    assert!(
        diagnostics.iter().all(|d| d.code() != codes::NOT_SVG),
        "fixture {svg:?} must have an `svg` root in the SVG namespace, got {diagnostics:?}"
    );
    diagnostics.iter().map(|d| d.code()).collect()
}

fn count(codes: &[&'static str], code: &'static str) -> usize {
    codes.iter().filter(|&&c| c == code).count()
}

/// As [`lint_codes`], but pairs each code with the [`Severity`] it actually
/// fired at — for tests pinning a specific rule's severity (not just
/// whether the rule fires at all), so a refactor that quietly changes a
/// rule's severity (e.g. the code/severity coupling in
/// `attrs::report_value_check`) cannot pass silently.
fn lint_code_severities(svg: &str) -> Vec<(&'static str, Severity)> {
    let doc =
        parse_str(svg).unwrap_or_else(|e| panic!("fixture {svg:?} is not well-formed XML: {e}"));
    let diagnostics = Linter::new().lint(&doc);
    assert!(
        diagnostics.iter().all(|d| d.code() != codes::NOT_SVG),
        "fixture {svg:?} must have an `svg` root in the SVG namespace, got {diagnostics:?}"
    );
    diagnostics
        .iter()
        .map(|d| (d.code(), d.severity()))
        .collect()
}

/// Looks up the [`Severity`] the first diagnostic with `code` fired at,
/// among `pairs` (as returned by [`lint_code_severities`]). Panics if
/// `code` did not fire at all, so a rule that silently stops firing fails
/// this helper loudly rather than leaving its caller's assertion vacuously
/// unreachable.
fn severity_of(pairs: &[(&'static str, Severity)], code: &'static str) -> Severity {
    pairs
        .iter()
        .find(|pair| pair.0 == code)
        .unwrap_or_else(|| panic!("{code} did not fire in {pairs:?}"))
        .1
}

// ---- NOT_SVG ----

#[test]
fn not_svg_fires_when_the_document_element_is_not_svg() {
    let doc = parse_str(r##"<foo xmlns="urn:example"/>"##).expect("well-formed XML");
    let diagnostics = Linter::new().lint(&doc);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code(), codes::NOT_SVG);
}

#[test]
fn not_svg_fires_when_the_document_has_no_element_at_all() {
    // `parse_str` itself rejects a document with no element (it is not
    // well-formed XML), so this branch of `NOT_SVG` is exercised directly
    // against a freshly-constructed, still-empty `Document`.
    let empty = oxixml_dom::Document::new();
    let diagnostics = Linter::new().lint(&empty);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code(), codes::NOT_SVG);
    assert_eq!(diagnostics[0].node(), oxixml_dom::NodeId::DOCUMENT);
}

#[test]
fn not_svg_does_not_fire_for_a_real_svg_root() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"/>"##);
    assert!(!codes.contains(&codes::NOT_SVG));
}

// ---- UNKNOWN_ELEMENT / UNKNOWN_ATTRIBUTE ----

#[test]
fn unknown_element_fires_for_an_unrecognized_svg_namespace_name() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><frobnicate/></svg>"##);
    assert!(codes.contains(&codes::UNKNOWN_ELEMENT));
}

#[test]
fn unknown_element_does_not_fire_for_a_recognized_name() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect/></svg>"##);
    assert!(!codes.contains(&codes::UNKNOWN_ELEMENT));
}

#[test]
fn unknown_attribute_fires_but_data_and_aria_attributes_are_silent() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect frobnicate="1" data-x="1" aria-hidden="true"/></svg>"##,
    );
    assert_eq!(
        count(&codes, codes::UNKNOWN_ATTRIBUTE),
        1,
        "only `frobnicate` should be unknown: {codes:?}"
    );
}

#[test]
fn unknown_attribute_does_not_fire_for_a_recognized_name() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect fill="red"/></svg>"##);
    assert!(!codes.contains(&codes::UNKNOWN_ATTRIBUTE));
}

#[test]
fn xmlns_declarations_are_never_reported_as_unknown() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="urn:example"><rect/></svg>"##,
    );
    assert!(!codes.contains(&codes::UNKNOWN_ATTRIBUTE));
}

#[test]
fn event_attributes_are_known_one_by_one() {
    assert_no_findings(
        r##"<svg xmlns="http://www.w3.org/2000/svg" onload="init(evt)" onunload="f()" onresize="f()">
             <g onclick="f()" onmouseover="f()" onmouseout="f()" onpointerdown="f()">
               <circle r="1" onfocus="f()" onblur="f()" onkeydown="f()">
                 <animate attributeName="r" to="2" dur="1s" onbegin="f()" onend="f()" onrepeat="f()"/>
               </circle>
             </g>
           </svg>"##,
    );
    for name in ["onclik", "onClick", "onfoo", "onmouse"] {
        let codes = lint_codes(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><rect {name}="f()"/></svg>"##
        ));
        assert_eq!(codes, [codes::UNKNOWN_ATTRIBUTE], "{name}");
    }
}

#[test]
fn the_attributes_of_a_style_sheet_are_known() {
    assert_no_findings(
        r##"<svg xmlns="http://www.w3.org/2000/svg">
             <style type="text/css" media="screen" title="main">rect { fill: red }</style>
           </svg>"##,
    );
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect media="print"/><style medium="a"/></svg>"##,
    );
    assert_eq!(
        codes,
        [codes::ATTRIBUTE_NOT_APPLICABLE, codes::UNKNOWN_ATTRIBUTE]
    );
}

#[test]
fn an_svg_font_has_nothing_but_deprecated_elements() {
    let options = LintOptions::new().check_deprecated(false);
    let codes = lint_codes_with(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><defs>
             <font horiz-origin-x="0" horiz-adv-x="1000" vert-adv-y="1000">
               <font-face font-family="Test" units-per-em="1000" panose-1="2 11 6 3 8 2 2 2 2 4"
                 ascent="750" descent="-250" alphabetic="0" unicode-range="U+0-7F" slope="0"
                 font-weight="400, 700" font-style="all" font-size="all" bbox="0 0 1 1">
                 <font-face-src>
                   <font-face-name name="Test"/>
                   <font-face-uri xmlns:xlink="http://www.w3.org/1999/xlink" xlink:href="a.svg#f">
                     <font-face-format string="svg"/>
                   </font-face-uri>
                 </font-face-src>
               </font-face>
               <missing-glyph horiz-adv-x="500"><path d="M0 0h500v500z"/></missing-glyph>
               <glyph unicode="a" glyph-name="a" orientation="h" arabic-form="initial" d="M0 0">
                 <g><circle r="1"/></g>
               </glyph>
               <hkern u1="a" g1="b" u2="c" g2="d" k="10"/>
             </font>
             <font-face font-family="Other"/>
           </defs></svg>"##,
        &Linter::with_options(options),
    );
    assert!(codes.is_empty(), "{codes:?}");
    let codes = lint_codes_with(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><font><font-face unit-per-em="1"/>
             <glyph units-per-em="1"/><rect/></font></svg>"##,
        &Linter::with_options(options),
    );
    assert_eq!(
        codes,
        [
            codes::UNKNOWN_ATTRIBUTE,
            codes::ATTRIBUTE_NOT_APPLICABLE,
            codes::CONTENT_MODEL_VIOLATION
        ]
    );
}

// ---- ATTRIBUTE_NOT_APPLICABLE ----

#[test]
fn attribute_not_applicable_fires_for_cx_on_a_rect() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect cx="1"/></svg>"##);
    assert!(codes.contains(&codes::ATTRIBUTE_NOT_APPLICABLE));
}

#[test]
fn attribute_not_applicable_does_not_fire_for_cx_on_a_circle() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><circle cx="1"/></svg>"##);
    assert!(!codes.contains(&codes::ATTRIBUTE_NOT_APPLICABLE));
}

/// Lints `svg` and asserts what `oxixml svg` prints as
/// `0 error(s), 0 warning(s), 0 info(s)`: no finding of any severity.
fn assert_no_findings(svg: &str) {
    let doc =
        parse_str(svg).unwrap_or_else(|e| panic!("fixture {svg:?} is not well-formed XML: {e}"));
    let findings: Vec<String> = Linter::new()
        .lint(&doc)
        .iter()
        .map(|d| format!("{:?}: {} [{}]", d.severity(), d.message(), d.code()))
        .collect();
    assert!(findings.is_empty(), "{svg}\n{findings:#?}");
}

/// Lints `element` inside of an `svg` without the findings on deprecated
/// names, and returns the codes.
fn codes_inside_svg(element: &str) -> Vec<&'static str> {
    lint_codes_with(
        &format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
                 >{element}</svg>"##
        ),
        &Linter::with_options(LintOptions::new().check_deprecated(false)),
    )
}

#[test]
fn inherited_paint_attributes_on_the_containers_are_clean() {
    let paint = r##"fill="none" fill-opacity="0.85" fill-rule="evenodd" stroke="#94a3b8"
        stroke-width="2" stroke-opacity="0.9" stroke-miterlimit="4" stroke-linejoin="round"
        stroke-linecap="round" stroke-dashoffset="1.5" stroke-dasharray="6 3"
        paint-order="stroke" clip-rule="evenodd" shape-rendering="crispEdges"
        color="navy" color-interpolation="sRGB" pointer-events="none" visibility="visible"
        marker-start="none" marker-mid="none" marker-end="none" image-rendering="auto"
        cursor="pointer" color-interpolation-filters="sRGB""##;
    for container in [
        "g", "defs", "symbol", "a", "switch", "marker", "pattern", "mask", "clipPath", "svg",
    ] {
        assert_no_findings(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" {paint}>
                 <{container} {paint}><rect width="1" height="1"/></{container}>
               </svg>"##
        ));
    }
}

#[test]
fn inherited_text_attributes_on_the_containers_are_clean() {
    let text = r##"font-family="Arial, sans-serif" font-size="16" font-weight="700"
        font-style="normal" font-variant="small-caps" font-stretch="condensed"
        font-size-adjust="0.5" text-anchor="middle" dominant-baseline="middle"
        letter-spacing="0.5px" word-spacing="2px" text-rendering="geometricPrecision"
        direction="ltr" writing-mode="lr-tb" white-space="pre""##;
    for container in [
        "g", "defs", "symbol", "a", "switch", "marker", "pattern", "mask", "clipPath", "svg",
    ] {
        assert_no_findings(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" {text}>
                 <{container} {text}><text>a</text></{container}>
               </svg>"##
        ));
    }
}

#[test]
fn a_use_element_hands_its_paint_to_what_it_shows() {
    assert_no_findings(
        r##"<svg xmlns="http://www.w3.org/2000/svg">
             <symbol id="s"><rect width="1" height="1"/><text>a</text></symbol>
             <use href="#s" fill="red" stroke="blue" stroke-width="2" font-family="serif"/>
           </svg>"##,
    );
}

#[test]
fn an_attribute_that_nothing_in_a_group_can_use_does_not_apply_to_it() {
    for attr in [
        r##"cx="1""##,
        r##"d="M0 0""##,
        r##"pathLength="1""##,
        r##"offset="1""##,
        r##"unicode="a""##,
        r##"media="all""##,
        r##"onbegin="f()""##,
    ] {
        let codes = lint_codes(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g {attr}/></svg>"##
        ));
        assert_eq!(codes, [codes::ATTRIBUTE_NOT_APPLICABLE], "{attr}");
    }
}

#[test]
fn an_attribute_that_is_not_inherited_applies_where_a_child_can_ask_for_it() {
    assert_no_findings(
        r##"<svg xmlns="http://www.w3.org/2000/svg" stop-color="red" overflow="hidden">
             <g stop-color="red" stop-opacity="0.5">
               <linearGradient stop-color="blue">
                 <stop offset="0" stop-color="inherit" stop-opacity="inherit"/>
               </linearGradient>
             </g>
             <defs flood-color="red" flood-opacity="1" lighting-color="blue">
               <filter flood-color="green" lighting-color="blue">
                 <feFlood flood-color="inherit" flood-opacity="inherit"/>
                 <feDiffuseLighting lighting-color="inherit"><feDistantLight/></feDiffuseLighting>
               </filter>
             </defs>
             <g text-decoration="underline" baseline-shift="super">
               <text baseline-shift="sub">a<tspan baseline-shift="inherit">b</tspan></text>
             </g>
           </svg>"##,
    );
    for element in [
        r##"<rect width="1" height="1" stop-color="red"/>"##,
        r##"<circle r="1" flood-color="red"/>"##,
        r##"<path d="M0 0" lighting-color="red"/>"##,
        r##"<text stop-opacity="1">a</text>"##,
        r##"<filter stop-color="red"/>"##,
        r##"<linearGradient flood-color="red"/>"##,
        r##"<clipPath lighting-color="red"/>"##,
    ] {
        let codes = lint_codes(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg">{element}</svg>"##
        ));
        assert_eq!(codes, [codes::ATTRIBUTE_NOT_APPLICABLE], "{element}");
    }
}

#[test]
fn an_inherited_attribute_does_not_apply_where_nothing_can_use_it() {
    for element in [
        r##"<linearGradient stroke="red"/>"##,
        r##"<radialGradient visibility="hidden"/>"##,
        r##"<filter fill="red"/>"##,
        r##"<image text-anchor="end"/>"##,
        r##"<rect width="1" height="1" letter-spacing="1"/>"##,
        r##"<title fill="red">a</title>"##,
    ] {
        let codes = lint_codes(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg">{element}</svg>"##
        ));
        assert_eq!(codes, [codes::ATTRIBUTE_NOT_APPLICABLE], "{element}");
    }
}

#[test]
fn positions_of_text_and_tspan_are_clean_as_lists() {
    assert_no_findings(
        r##"<svg xmlns="http://www.w3.org/2000/svg">
             <text x="320 332 344" y="42" dx="0 1 2" dy="0">SVG
               <tspan x="10,20,30" y="5%, 6%" dx="1px 2px" dy="-1 +1 .5">1.1</tspan>
             </text>
             <text x="1em , 2em" y="1 2,3" dx="0,1,2" dy="0 1">a</text>
           </svg>"##,
    );
}

#[test]
fn a_malformed_list_of_positions_is_reported() {
    for value in ["", "1,,2", "1 2,", "10 abc", "1;2"] {
        for attr in ["x", "y", "dx", "dy"] {
            for text in [
                format!(r##"<text {attr}="{value}">a</text>"##),
                format!(r##"<text><tspan {attr}="{value}">a</tspan></text>"##),
            ] {
                let codes = lint_codes(&format!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg">{text}</svg>"##
                ));
                assert_eq!(codes, [codes::INVALID_ATTRIBUTE_VALUE], "{text}");
            }
        }
    }
}

#[test]
fn a_list_is_still_invalid_where_one_length_is_expected() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect x="1 2" width="1" height="1"/></svg>"##,
    );
    assert_eq!(codes, [codes::INVALID_ATTRIBUTE_VALUE]);
}

#[test]
fn to_on_a_set_element_is_clean() {
    assert_no_findings(
        r##"<svg xmlns="http://www.w3.org/2000/svg">
             <circle r="4">
               <set attributeName="visibility" to="visible" begin="0.5s" dur="1s" fill="freeze"/>
             </circle>
           </svg>"##,
    );
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg">
             <circle r="4"><set attributeName="r" from="1" to="2"/></circle>
           </svg>"##,
    );
    assert_eq!(
        codes,
        [codes::ATTRIBUTE_NOT_APPLICABLE],
        "`from` on `set` has no meaning"
    );
}

#[test]
fn path_length_on_every_shape_is_clean() {
    assert_no_findings(
        r##"<svg xmlns="http://www.w3.org/2000/svg">
             <path d="M0 0 L10 10" pathLength="100"/>
             <rect width="1" height="1" pathLength="320"/>
             <circle r="24" pathLength="150"/>
             <ellipse rx="22" ry="14" pathLength="1"/>
             <line x2="10" y2="10" pathLength="10"/>
             <polyline points="0,0 1,1" pathLength="2"/>
             <polygon points="0,0 1,1 2,0" pathLength="3"/>
           </svg>"##,
    );
}

#[test]
fn markers_on_every_shape_are_clean_and_on_an_image_are_not() {
    for shape in [
        r##"<rect width="1" height="1""##,
        r##"<circle r="1""##,
        r##"<ellipse rx="1" ry="1""##,
        r##"<line x2="1""##,
        r##"<polyline points="0,0 1,1""##,
        r##"<polygon points="0,0 1,1 2,0""##,
        r##"<path d="M0 0""##,
    ] {
        for attr in ["marker", "marker-start", "marker-mid", "marker-end"] {
            let element = format!(r##"<marker id="m"/>{shape} {attr}="url(#m)"/>"##);
            assert!(codes_inside_svg(&element).is_empty(), "{element}");
        }
    }
    assert_eq!(
        codes_inside_svg(r##"<marker id="m"/><image marker-start="url(#m)"/>"##),
        [codes::ATTRIBUTE_NOT_APPLICABLE]
    );
}

#[test]
fn additive_and_accumulate_apply_to_animate_color_and_not_to_set() {
    assert!(
        codes_inside_svg(
            r##"<rect width="1" height="1"><animateColor attributeName="fill" by="#111"
                 dur="1s" additive="sum" accumulate="sum"/></rect>"##
        )
        .is_empty()
    );
    assert_eq!(
        codes_inside_svg(
            r##"<rect width="1" height="1"><set attributeName="x" to="1" additive="sum"/></rect>"##
        ),
        [codes::ATTRIBUTE_NOT_APPLICABLE]
    );
}

// ---- INVALID_ATTRIBUTE_VALUE ----

#[test]
fn begin_and_end_take_white_space_around_the_sign() {
    for value in [
        "a.end + 1s",
        "a.begin - 0.5s; b.click +2s",
        "click + 1.5s",
        "my-id.end",
        "accessKey(;) + 1s",
        "a.repeat(2) + 1s",
        "0.5s",
    ] {
        for attr in ["begin", "end"] {
            let element = format!(
                r##"<rect width="1" height="1">
                     <animate attributeName="x" to="1" dur="1s" {attr}="{value}"/></rect>"##
            );
            assert!(codes_inside_svg(&element).is_empty(), "{element}");
        }
    }
    for value in ["a.end + ", "a.end 1s", "a.end + 1x", "a.end + 1s;", "", ";"] {
        let element = format!(
            r##"<rect width="1" height="1">
                 <animate attributeName="x" to="1" dur="1s" begin="{value}"/></rect>"##
        );
        assert_eq!(
            codes_inside_svg(&element),
            [codes::INVALID_ATTRIBUTE_VALUE],
            "{element}"
        );
    }
}

#[test]
fn transform_functions_need_no_separator_in_any_of_the_three_attributes() {
    let elements = |value: &str| {
        [
            format!(r##"<g transform="{value}"/>"##),
            format!(r##"<linearGradient gradientTransform="{value}"/>"##),
            format!(r##"<pattern patternTransform="{value}"/>"##),
        ]
    };
    for element in elements("translate(50 50)rotate(45)") {
        assert!(codes_inside_svg(&element).is_empty(), "{element}");
    }
    for value in [
        "translate(50 50)rotate",
        "translate(50 50)5",
        "translateX(5)",
    ] {
        for element in elements(value) {
            assert_eq!(
                codes_inside_svg(&element),
                [codes::INVALID_ATTRIBUTE_VALUE],
                "{element}"
            );
        }
    }
}

/// An element for each attribute that takes a color or a paint, with
/// `value` in the attribute and in a declaration.
fn colored_elements(value: &str) -> Vec<String> {
    [
        ("rect width='1' height='1'", "fill"),
        ("rect width='1' height='1'", "stroke"),
        ("g", "color"),
        ("g", "fill"),
        ("linearGradient", "stop-color"),
        ("filter", "flood-color"),
        ("filter", "lighting-color"),
    ]
    .iter()
    .flat_map(|(element, attr)| {
        [
            format!(r##"<{element} {attr}="{value}"/>"##),
            format!(r##"<{element} style="{attr}: {value}"/>"##),
        ]
    })
    .collect()
}

#[test]
fn system_colors_are_clean_wherever_a_color_is() {
    for value in ["ButtonFace", "threeDDarkShadow", "canvastext", "Window"] {
        for element in colored_elements(value) {
            assert!(codes_inside_svg(&element).is_empty(), "{element}");
        }
    }
    for value in ["ButtonFac", "Window Text", "3DFace"] {
        for element in colored_elements(value) {
            assert_eq!(
                codes_inside_svg(&element),
                [codes::INVALID_ATTRIBUTE_VALUE],
                "{element}"
            );
        }
    }
}

#[test]
fn the_color_functions_of_css_are_clean_wherever_a_color_is() {
    for value in [
        "rgb(255 0 0 / 50%)",
        "hwb(150 20% 10%)",
        "oklch(60% 0.15 50)",
        "color(display-p3 1 0.5 0)",
        "#CD853F icc-color(acme, 0.1, 0.4)",
    ] {
        for element in colored_elements(value) {
            assert!(codes_inside_svg(&element).is_empty(), "{element}");
        }
    }
    for value in ["rgb(255 0)", "lab(1 2)", "color(foo 1 1 1)", "red blue"] {
        for element in colored_elements(value) {
            assert_eq!(
                codes_inside_svg(&element),
                [codes::INVALID_ATTRIBUTE_VALUE],
                "{element}"
            );
        }
    }
}

#[test]
fn keywords_that_stand_for_a_length_are_clean_where_they_belong() {
    for element in [
        r##"<text font-size="larger">a</text>"##,
        r##"<g font-size="xx-small"/>"##,
        r##"<text style="font-size: Medium">a</text>"##,
        r##"<marker refX="center" refY="top"/>"##,
        r##"<symbol refX="right" refY="bottom"/>"##,
        r##"<font-face font-family="a" font-size="all"/>"##,
        r##"<font-face font-family="a" font-size="10px, 12px"/>"##,
    ] {
        assert!(codes_inside_svg(element).is_empty(), "{element}");
    }
    for element in [
        r##"<text font-size="big">a</text>"##,
        r##"<text font-size="center">a</text>"##,
        r##"<marker refX="top"/>"##,
        r##"<marker refY="left"/>"##,
        r##"<rect width="large" height="1"/>"##,
        r##"<font-face font-family="a" font-size="large"/>"##,
        r##"<font-face font-family="a" font-size="10px 12px"/>"##,
    ] {
        assert_eq!(
            codes_inside_svg(element),
            [codes::INVALID_ATTRIBUTE_VALUE],
            "{element}"
        );
    }
}

/// An element for each kind of value that a math function can stand in.
fn measured_elements(length: &str, number: &str) -> [String; 12] {
    [
        format!(r##"<rect x="{length}" width="{length}" height="1"/>"##),
        format!(r##"<line x1="{length}" y2="{length}"/>"##),
        format!(r##"<circle r="{length}"/>"##),
        format!(r##"<text x="1 {length}, 3" dx="{length}">a</text>"##),
        format!(r##"<text font-size="{length}">a</text>"##),
        format!(r##"<rect width="1" height="1" stroke-width="{length}"/>"##),
        format!(r##"<path d="M0 0" stroke-dasharray="{length} 2"/>"##),
        format!(r##"<path d="M0 0" style="stroke-dashoffset: {length}"/>"##),
        format!(r##"<marker refX="{length}" markerWidth="{length}"/>"##),
        format!(r##"<g opacity="{number}"/>"##),
        format!(r##"<g style="fill-opacity: {number}"/>"##),
        format!(r##"<g stroke-miterlimit="{number}"/>"##),
    ]
}

#[test]
fn math_functions_are_clean_wherever_a_length_or_a_number_is() {
    for (length, number) in [
        ("calc(100% - 2em)", "calc(1 / 2)"),
        ("min(10px, 5%)", "min(1, 0.5)"),
        ("max(1em, calc(2 * 3px))", "max(0.1, 0.2)"),
        ("clamp(1px, 2vw, 3px)", "clamp(0, 0.5, 1)"),
    ] {
        for element in measured_elements(length, number) {
            assert!(codes_inside_svg(&element).is_empty(), "{element}");
        }
    }
}

#[test]
fn a_wrong_math_function_is_reported_wherever_a_length_or_a_number_is() {
    for wrong in [
        "calc(100% -",
        "calc(10px 5px)",
        "calc(10px +5px)",
        "calc()",
        "min()",
        "calc(1px + 1deg)",
        "cacl(1px)",
    ] {
        for element in measured_elements(wrong, wrong) {
            let codes = codes_inside_svg(&element);
            assert!(!codes.is_empty(), "{element}");
            assert!(
                codes
                    .iter()
                    .all(|&code| code == codes::INVALID_ATTRIBUTE_VALUE
                    // A bracket that stays open swallows the rest of the
                    // declarations.
                    || code == codes::INVALID_STYLE_ATTRIBUTE),
                "{element}: {codes:?}"
            );
        }
    }
}

#[test]
fn a_property_with_a_variable_is_not_judged() {
    for element in [
        r##"<rect width="var(--w)" height="calc(var(--h) * 2)" rx="var(--r, 2px)" fill="var(--c)"/>"##,
        r##"<circle cx="var(--x)" r="var(--r)" stroke="var(--c, var(--d, red))"/>"##,
        r##"<path d="M0 0" stroke-width="var(--w)" stroke-dasharray="var(--a) 2" opacity="var(--o)"/>"##,
        r##"<g style="fill: var(--c); stroke-width: var(--w); font-size: calc(var(--s) + 1px)"/>"##,
        r##"<g transform="var(--t)" color="env(--c, red)" stop-color="var(--c)"/>"##,
        r##"<g style="--c: red; fill: var(--c); transform: var(--t)"/>"##,
    ] {
        assert!(codes_inside_svg(element).is_empty(), "{element}");
    }
    for element in [
        // What no variable can repair.
        r##"<g fill="var(red)"/>"##,
        r##"<g fill="var(--c"/>"##,
        r##"<g fill="var(--)"/>"##,
        r##"<g stroke-width="var(--w) !important"/>"##,
        r##"<g style="fill: var()"/>"##,
        // What is no property.
        r##"<svg viewBox="var(--b)"/>"##,
        r##"<line x1="var(--x)"/>"##,
        r##"<text x="var(--x)">a</text>"##,
        r##"<marker refX="var(--x)"/>"##,
        r##"<rect width="1" height="1"><animate attributeName="x" to="1" fill="var(--f)"/></rect>"##,
    ] {
        assert_eq!(
            codes_inside_svg(element),
            [codes::INVALID_ATTRIBUTE_VALUE],
            "{element}"
        );
    }
}

#[test]
fn transform_and_d_have_the_grammar_of_css_in_a_declaration() {
    for element in [
        r##"<g style="transform: translateX(10px) rotate(0.5turn)"/>"##,
        r##"<g style="transform: translate(50%, calc(1em + 2px))"/>"##,
        r##"<g style="transform: rotate(45 10 10)"/>"##,
        r##"<path style="d: path('M0 0L1 1')"/>"##,
        r##"<path d="none"/>"##,
    ] {
        assert!(codes_inside_svg(element).is_empty(), "{element}");
    }
    for element in [
        r##"<g style="transform: translateW(10px)"/>"##,
        r##"<g transform="translateX(10px)"/>"##,
        r##"<path style="d: path('M0 0X')"/>"##,
        r##"<path d="path('M0 0')"/>"##,
        r##"<path d="nothing"/>"##,
    ] {
        assert_eq!(
            codes_inside_svg(element),
            [codes::INVALID_ATTRIBUTE_VALUE],
            "{element}"
        );
    }
}

#[test]
fn css_wide_keywords_are_clean_on_every_property() {
    for keyword in ["inherit", "initial", "unset", "revert", "revert-layer"] {
        for element in [
            format!(r##"<g fill="{keyword}" stroke-width="{keyword}" stop-color="{keyword}"/>"##),
            format!(r##"<rect width="{keyword}" height="1" style="opacity: {keyword}"/>"##),
        ] {
            assert!(codes_inside_svg(&element).is_empty(), "{element}");
        }
        let element = format!(r##"<filter width="{keyword}"/>"##);
        assert_eq!(
            codes_inside_svg(&element),
            [codes::INVALID_ATTRIBUTE_VALUE],
            "{element}"
        );
    }
}

#[test]
fn invalid_attribute_value_fires_for_a_malformed_length() {
    let codes =
        lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect width="abc"/></svg>"##);
    assert!(codes.contains(&codes::INVALID_ATTRIBUTE_VALUE));
}

#[test]
fn invalid_attribute_value_does_not_fire_for_a_well_formed_length() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect width="10"/></svg>"##);
    assert!(!codes.contains(&codes::INVALID_ATTRIBUTE_VALUE));
}

#[test]
fn css_wide_keyword_inherit_is_accepted_on_a_presentation_attribute() {
    let codes =
        lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect fill="inherit"/></svg>"##);
    assert!(!codes.contains(&codes::INVALID_ATTRIBUTE_VALUE));
}

#[test]
fn css_wide_keyword_is_rejected_on_a_non_presentation_attribute() {
    // `viewBox` is not a presentation property (it is not in
    // `AttrId::is_presentation`'s set), so `"inherit"` is not
    // short-circuited and is instead run through `ViewBox::parse`, which
    // rejects it as a malformed number list.
    let codes =
        lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="inherit"><rect/></svg>"##);
    assert!(codes.contains(&codes::INVALID_ATTRIBUTE_VALUE));
    assert!(!codes.contains(&codes::INVALID_VIEW_BOX));
}

#[test]
fn fill_on_animate_accepts_freeze_and_remove_but_rejects_other_values() {
    let ok = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect><animate attributeName="x" fill="freeze"/></rect></svg>"##,
    );
    assert!(!ok.contains(&codes::INVALID_ATTRIBUTE_VALUE), "{ok:?}");

    let ok_remove = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect><animate attributeName="x" fill="remove"/></rect></svg>"##,
    );
    assert!(
        !ok_remove.contains(&codes::INVALID_ATTRIBUTE_VALUE),
        "{ok_remove:?}"
    );

    let bad = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect><animate attributeName="x" fill="red"/></rect></svg>"##,
    );
    assert!(bad.contains(&codes::INVALID_ATTRIBUTE_VALUE), "{bad:?}");
}

#[test]
fn fill_on_a_shape_is_paint_not_freeze_or_remove() {
    let ok = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect fill="red"/></svg>"##);
    assert!(!ok.contains(&codes::INVALID_ATTRIBUTE_VALUE), "{ok:?}");

    let bad =
        lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect fill="freeze"/></svg>"##);
    assert!(
        bad.contains(&codes::INVALID_ATTRIBUTE_VALUE),
        "`freeze` is not a valid <paint> keyword: {bad:?}"
    );
}

#[test]
fn stroke_miterlimit_is_invalid_only_when_negative() {
    for limit in ["0", "0.5", "1", "4"] {
        let codes = codes_inside_svg(&format!(r##"<rect stroke-miterlimit="{limit}"/>"##));
        assert!(codes.is_empty(), "{limit}: {codes:?}");
    }
    assert_eq!(
        codes_inside_svg(r##"<rect stroke-miterlimit="-1"/>"##),
        [codes::INVALID_ATTRIBUTE_VALUE]
    );
}

// ---- INVALID_STYLE_ATTRIBUTE ----

#[test]
fn an_empty_custom_property_is_clean_and_an_empty_property_is_not() {
    assert!(codes_inside_svg(r##"<g style="--on:;fill:red"/>"##).is_empty());
    assert_eq!(
        codes_inside_svg(r##"<g style="fill:;stroke:red"/>"##),
        [codes::INVALID_STYLE_ATTRIBUTE]
    );
}

#[test]
fn invalid_style_attribute_fires_for_a_declaration_with_no_colon() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect style="not-a-declaration"/></svg>"##,
    );
    assert!(codes.contains(&codes::INVALID_STYLE_ATTRIBUTE));
}

#[test]
fn invalid_style_attribute_does_not_fire_for_a_well_formed_declaration_list() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect style="fill: red; stroke: blue"/></svg>"##,
    );
    assert!(!codes.contains(&codes::INVALID_STYLE_ATTRIBUTE));
}

#[test]
fn a_malformed_value_inside_style_is_reported_through_the_shared_dispatcher() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect style="stroke-miterlimit: -0.5"/></svg>"##,
    );
    assert!(codes.contains(&codes::INVALID_ATTRIBUTE_VALUE));
}

// ---- DUPLICATE_ID ----

#[test]
fn duplicate_id_fires_for_a_repeated_id() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect id="a"/><circle id="a"/></svg>"##,
    );
    assert_eq!(count(&codes, codes::DUPLICATE_ID), 1);
}

#[test]
fn duplicate_id_does_not_fire_for_distinct_ids() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect id="a"/><circle id="b"/></svg>"##,
    );
    assert!(!codes.contains(&codes::DUPLICATE_ID));
}

#[test]
fn xml_id_is_an_id() {
    assert!(codes_inside_svg(r##"<g xml:id="a"/><use href="#a"/>"##).is_empty());
    assert!(
        codes_inside_svg(r##"<g id="a" xml:id="a"/>"##).is_empty(),
        "one element, one name"
    );
    assert_eq!(
        codes_inside_svg(r##"<g id="a"/><g xml:id="a"/>"##),
        [codes::DUPLICATE_ID]
    );
    assert_eq!(
        codes_inside_svg(r##"<g xml:ident="a"/>"##),
        [codes::UNKNOWN_ATTRIBUTE]
    );
    assert_eq!(
        codes_inside_svg(r##"<nosuch xml:id="a"/><use href="#a"/>"##),
        [codes::UNKNOWN_ELEMENT],
        "an element without a known name has an id all the same"
    );
}

// ---- DANGLING_REFERENCE ----

#[test]
fn a_paint_server_with_a_modern_fallback_is_still_looked_up() {
    for fallback in ["ButtonText", "lab(50% 40 59)", "var(--c)", "red"] {
        for element in [
            format!(r##"<g fill="url(#nope) {fallback}"/>"##),
            format!(r##"<g style="stroke: url(#nope) {fallback}"/>"##),
        ] {
            assert_eq!(
                codes_inside_svg(&element),
                [codes::DANGLING_REFERENCE],
                "{element}"
            );
        }
        let element = format!(r##"<linearGradient id="a"/><g fill="url(#a) {fallback}"/>"##);
        assert!(codes_inside_svg(&element).is_empty(), "{element}");
    }
}

#[test]
fn dangling_reference_fires_for_url_in_a_fill_attribute() {
    let codes =
        lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect fill="url(#nope)"/></svg>"##);
    assert!(codes.contains(&codes::DANGLING_REFERENCE));
}

#[test]
fn dangling_reference_fires_for_url_inside_a_style_declaration() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect style="fill:url(#nope)"/></svg>"##,
    );
    assert!(codes.contains(&codes::DANGLING_REFERENCE));
}

#[test]
fn dangling_reference_does_not_fire_when_the_target_exists() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect fill="url(#a)"/><linearGradient id="a"/></svg>"##,
    );
    assert!(
        !codes.contains(&codes::DANGLING_REFERENCE),
        "a forward reference to an id defined later in the document must resolve: {codes:?}"
    );
}

#[test]
fn a_reference_to_a_view_or_in_the_long_form_is_not_dangling() {
    for fragment in [
        "svgView(viewBox(0,0,9,9))",
        "svgView(viewBox(0,0,9,9);transform(scale(5)))",
        "xywh=0,0,9,9",
        "t=10",
        "a&amp;t=10",
        "xpointer(id(a))",
        "xpointer(id('a'))",
        "%61",
    ] {
        let codes = codes_inside_svg(&format!(r##"<g id="a"/><a href="#{fragment}"/>"##));
        assert!(codes.is_empty(), "{fragment}: {codes:?}");
    }
    for fragment in [
        "b&amp;t=10",
        "xpointer(id(b))",
        "%62",
        "svgView",
        "svgView(viewBox(0,0,9))",
    ] {
        assert_eq!(
            codes_inside_svg(&format!(r##"<g id="a"/><a href="#{fragment}"/>"##)),
            [codes::DANGLING_REFERENCE],
            "{fragment}"
        );
    }
    assert!(
        codes_inside_svg(r##"<g id="a"/><g fill="url('#xpointer(id(a))')"/>"##).is_empty(),
        "in quotes, as CSS wants it for a URL with parentheses"
    );
}

#[test]
fn only_a_link_may_lead_to_a_view() {
    for element in [
        r##"<use href="#t=10"/>"##,
        r##"<use href="#svgView(viewBox(0,0,9,9))"/>"##,
        r##"<linearGradient href="#xywh=0,0,9,9"/>"##,
        r##"<g fill="url(#xywh=0,0,9,9)"/>"##,
        r##"<g clip-path="url('#svgView(viewBox(0,0,9,9))')"/>"##,
    ] {
        assert_eq!(
            codes_inside_svg(element),
            [codes::DANGLING_REFERENCE],
            "{element}"
        );
    }
}

/// Foreign content with the ids `list`, `item`, `note` and, on an SVG element
/// inside of it, `nested`.
const FOREIGN_CONTENT: &str = r##"<foreignObject width="9" height="9">
         <ul xmlns="http://www.w3.org/1999/xhtml" id="list">
           <li id="item">x</li>
           <li><svg xmlns="http://www.w3.org/2000/svg"><g id="nested"/></svg></li>
         </ul>
       </foreignObject>
       <foo xmlns="http://example.org/foo"><bar xml:id="note">World</bar></foo>"##;

#[test]
fn a_reference_may_lead_into_foreign_content() {
    for id in [
        "list",
        "item",
        "note",
        "nested",
        "xpointer(id(item))",
        "%6Eote",
    ] {
        for reference in [
            format!(r##"<a href="#{id}"/>"##),
            format!(r##"<text><tref xlink:href="#{id}"/></text>"##),
        ] {
            for element in [
                format!("{reference}{FOREIGN_CONTENT}"),
                format!("{FOREIGN_CONTENT}{reference}"),
            ] {
                assert!(codes_inside_svg(&element).is_empty(), "{element}");
            }
        }
    }
}

#[test]
fn a_reference_to_an_id_that_is_nowhere_is_dangling_next_to_foreign_content() {
    for id in ["x", "World", "lis", "xpointer(id(x))"] {
        assert_eq!(
            codes_inside_svg(&format!(r##"<a href="#{id}"/>{FOREIGN_CONTENT}"##)),
            [codes::DANGLING_REFERENCE],
            "{id}"
        );
    }
}

#[test]
fn an_id_in_foreign_content_is_no_duplicate() {
    for element in [
        format!(r##"<g id="item"/><g id="nested"/>{FOREIGN_CONTENT}"##),
        format!(r##"{FOREIGN_CONTENT}<g id="item"/><g id="nested"/>"##),
        format!("{FOREIGN_CONTENT}{FOREIGN_CONTENT}"),
    ] {
        assert!(codes_inside_svg(&element).is_empty(), "{element}");
    }
    assert_eq!(
        codes_inside_svg(&format!(
            r##"<g id="item"/>{FOREIGN_CONTENT}<g id="item"/>"##
        )),
        [codes::DUPLICATE_ID],
        "of the two SVG elements"
    );
}

#[test]
fn an_svg_element_is_the_target_before_a_foreign_one_with_the_same_id() {
    // Only the `g` around the `use` makes a cycle of the reference.
    let circular = r##"<g id="item"><use href="#item"/></g>"##;
    for element in [
        format!("{circular}{FOREIGN_CONTENT}"),
        format!("{FOREIGN_CONTENT}{circular}"),
    ] {
        assert_eq!(
            codes_inside_svg(&element),
            [codes::CIRCULAR_REFERENCE],
            "{element}"
        );
    }
}

#[test]
fn nothing_but_the_ids_of_foreign_content_is_read() {
    let codes = codes_inside_svg(
        r##"<foreignObject width="9" height="9">
             <div xmlns="http://www.w3.org/1999/xhtml" id="a">
               <a href="#nowhere" id="a">x</a>
               <svg xmlns="http://www.w3.org/2000/svg">
                 <rect onclik="f()" width="x" cx="1" fill="url(#nowhere)" id="a"/>
                 <use/><use href="#nowhere"/><blob/><g id="b"><use href="#b"/></g>
               </svg>
             </div>
           </foreignObject>"##,
    );
    assert!(codes.is_empty(), "{codes:?}");
}

// ---- CIRCULAR_REFERENCE ----

#[test]
fn circular_reference_fires_for_a_use_referencing_itself_in_the_long_form() {
    let codes = codes_inside_svg(r##"<use id="u1" href="#xpointer(id(u1))"/>"##);
    assert_eq!(codes, [codes::CIRCULAR_REFERENCE]);
}

#[test]
fn circular_reference_fires_for_a_use_referencing_itself() {
    let codes =
        lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><use id="u1" href="#u1"/></svg>"##);
    assert_eq!(count(&codes, codes::CIRCULAR_REFERENCE), 1);
}

#[test]
fn circular_reference_fires_for_a_mutual_two_use_cycle() {
    // A ↔ B: the `<use>` inside `A` targets `B`, whose own nested `<use>`
    // targets `A` back. Both participating `<use>` elements independently
    // discover, from their own vantage point, that expansion revisits an
    // ancestor of the walk they started — so both are reported, per the
    // algorithm's own "flag *that* `use`" framing (see `refs.rs`).
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg">
             <g id="A"><use href="#B"/></g>
             <g id="B"><use href="#A"/></g>
           </svg>"##,
    );
    assert_eq!(count(&codes, codes::CIRCULAR_REFERENCE), 2, "{codes:?}");
}

#[test]
fn circular_reference_does_not_fire_for_two_uses_sharing_one_legitimate_target() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg">
             <symbol id="s"><rect/></symbol>
             <use href="#s"/>
             <use href="#s"/>
           </svg>"##,
    );
    assert!(
        !codes.contains(&codes::CIRCULAR_REFERENCE),
        "two independent uses of the same symbol is a DAG, not a cycle: {codes:?}"
    );
}

#[test]
fn circular_reference_fires_for_a_gradient_href_chain_cycle() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg">
             <linearGradient id="a" href="#b"/>
             <linearGradient id="b" href="#a"/>
           </svg>"##,
    );
    assert_eq!(count(&codes, codes::CIRCULAR_REFERENCE), 2, "{codes:?}");
}

#[test]
fn circular_reference_does_not_fire_for_a_plain_gradient_template_chain() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg">
             <linearGradient id="base"><stop offset="0" stop-color="red"/></linearGradient>
             <linearGradient id="derived" href="#base"/>
           </svg>"##,
    );
    assert!(!codes.contains(&codes::CIRCULAR_REFERENCE));
}

// ---- INVALID_VIEW_BOX ----

#[test]
fn invalid_view_box_fires_for_a_negative_width() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 -100 100"><rect/></svg>"##,
    );
    assert!(codes.contains(&codes::INVALID_VIEW_BOX));
    assert!(
        !codes.contains(&codes::INVALID_ATTRIBUTE_VALUE),
        "a negative viewBox dimension is the more specific code, not the generic one: {codes:?}"
    );
}

#[test]
fn invalid_view_box_does_not_fire_for_a_well_formed_view_box() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect/></svg>"##,
    );
    assert!(!codes.contains(&codes::INVALID_VIEW_BOX));
}

#[test]
fn zero_width_view_box_is_grammar_valid_not_invalid() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 0 100"><rect/></svg>"##,
    );
    assert!(!codes.contains(&codes::INVALID_VIEW_BOX));
    assert!(!codes.contains(&codes::INVALID_ATTRIBUTE_VALUE));
}

// ---- NEGATIVE_DIMENSION ----

#[test]
fn negative_dimension_fires_for_a_negative_rect_width() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect width="-1" height="10"/></svg>"##,
    );
    assert!(codes.contains(&codes::NEGATIVE_DIMENSION));
    assert!(
        !codes.contains(&codes::INVALID_ATTRIBUTE_VALUE),
        "a negative dimension is the more specific code: {codes:?}"
    );
}

#[test]
fn negative_dimension_does_not_fire_for_a_non_negative_width() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10"/></svg>"##,
    );
    assert!(!codes.contains(&codes::NEGATIVE_DIMENSION));
}

#[test]
fn negative_dimension_does_not_apply_to_signed_coordinates() {
    // `x`/`y` may legitimately be negative; only the five attributes in
    // `attrs::NON_NEGATIVE_LENGTH_ATTRS` are checked for sign.
    let codes =
        lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect x="-5" y="-5"/></svg>"##);
    assert!(!codes.contains(&codes::NEGATIVE_DIMENSION));
}

#[test]
fn auto_keyword_is_accepted_for_width_height_rx_ry() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect width="auto" height="auto" rx="auto" ry="auto"/></svg>"##,
    );
    assert!(!codes.contains(&codes::INVALID_ATTRIBUTE_VALUE));
    assert!(!codes.contains(&codes::NEGATIVE_DIMENSION));
}

// ---- DEPRECATED_ELEMENT ----

#[test]
fn deprecated_element_fires_for_tref() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><text><tref xlink:href="#x"/></text></svg>"##,
    );
    assert!(codes.contains(&codes::DEPRECATED_ELEMENT));
}

#[test]
fn deprecated_element_does_not_fire_for_a_stable_element() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect/></svg>"##);
    assert!(!codes.contains(&codes::DEPRECATED_ELEMENT));
}

// ---- DEPRECATED_ATTRIBUTE ----

#[test]
fn deprecated_attribute_fires_for_xml_space() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect xml:space="preserve"/></svg>"##,
    );
    assert!(codes.contains(&codes::DEPRECATED_ATTRIBUTE));
}

#[test]
fn deprecated_attribute_does_not_fire_for_the_ubiquitous_xlink_href() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><a xlink:href="#x"/></svg>"##,
    );
    assert!(
        !codes.contains(&codes::DEPRECATED_ATTRIBUTE),
        "xlink:href remains valid indefinitely: {codes:?}"
    );
}

// ---- CONTENT_MODEL_VIOLATION ----

#[test]
fn content_model_violation_fires_for_a_rect_inside_a_rect() {
    let codes =
        lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect><rect/></rect></svg>"##);
    assert!(codes.contains(&codes::CONTENT_MODEL_VIOLATION));
}

#[test]
fn content_model_violation_does_not_fire_for_a_rect_inside_a_g() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><g><rect/></g></svg>"##);
    assert!(!codes.contains(&codes::CONTENT_MODEL_VIOLATION));
}

#[test]
fn a_font_face_may_stand_in_a_container_and_not_in_a_switch_or_a_shape() {
    for container in [
        "g", "defs", "symbol", "a", "marker", "pattern", "mask", "svg",
    ] {
        let element = format!(
            r##"<{container}><font-face font-family="a"><font-face-src>
                 <font-face-uri xlink:href="a.svg#a"/></font-face-src></font-face></{container}>"##
        );
        assert!(codes_inside_svg(&element).is_empty(), "{element}");
    }
    for element in [
        r##"<rect width="1" height="1"><font-face/></rect>"##,
        r##"<switch><font-face/></switch>"##,
    ] {
        assert_eq!(
            codes_inside_svg(element),
            [codes::CONTENT_MODEL_VIOLATION],
            "{element}"
        );
    }
}

#[test]
fn a_link_holds_what_the_element_around_it_holds() {
    for element in [
        r##"<text>see <a href="#b">the <tspan id="b">next</tspan> line</a></text>"##,
        r##"<text><tspan><a href="#b"><tspan id="b">x</tspan></a></tspan></text>"##,
        r##"<path id="p" d="M0 0"/><text><textPath href="#p"><a href="#p">x</a></textPath></text>"##,
        r##"<text><a href="#b"><a href="#b"><tspan id="b">x</tspan></a> y</a></text>"##,
        r##"<g><a href="#b"><rect id="b" width="1" height="1"/><text>x</text></a></g>"##,
    ] {
        assert!(codes_inside_svg(element).is_empty(), "{element}");
    }
    for (element, code) in [
        (
            r##"<g><a href="#b"><tspan id="b">x</tspan></a></g>"##,
            codes::CONTENT_MODEL_VIOLATION,
        ),
        (
            r##"<g><a id="b" href="#b">x</a></g>"##,
            codes::CHARACTER_DATA_NOT_ALLOWED,
        ),
        (
            r##"<a id="b" href="#b"><a href="#b">x</a></a>"##,
            codes::CHARACTER_DATA_NOT_ALLOWED,
        ),
    ] {
        assert_eq!(codes_inside_svg(element), [code], "{element}");
    }
}

// ---- CHARACTER_DATA_NOT_ALLOWED ----

#[test]
fn character_data_not_allowed_fires_for_text_inside_a_group() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><g>hello</g></svg>"##);
    assert!(codes.contains(&codes::CHARACTER_DATA_NOT_ALLOWED));
}

#[test]
fn character_data_not_allowed_does_not_fire_for_whitespace_only_text() {
    let codes = lint_codes("<svg xmlns=\"http://www.w3.org/2000/svg\"><g>\n  </g></svg>");
    assert!(!codes.contains(&codes::CHARACTER_DATA_NOT_ALLOWED));
}

#[test]
fn character_data_not_allowed_does_not_fire_inside_a_text_element() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><text>hello</text></svg>"##);
    assert!(!codes.contains(&codes::CHARACTER_DATA_NOT_ALLOWED));
}

// ---- HREF_DUPLICATED ----

#[test]
fn href_duplicated_fires_when_both_forms_are_present() {
    let codes = lint_codes(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><use href="#a" xlink:href="#a"/></svg>"##,
    );
    assert!(codes.contains(&codes::HREF_DUPLICATED));
}

#[test]
fn href_duplicated_does_not_fire_for_a_single_form() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><use href="#a"/></svg>"##);
    assert!(!codes.contains(&codes::HREF_DUPLICATED));
}

// ---- EMPTY_USE_REFERENCE ----

#[test]
fn empty_use_reference_fires_when_there_is_no_href_at_all() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><use/></svg>"##);
    assert!(codes.contains(&codes::EMPTY_USE_REFERENCE));
}

#[test]
fn empty_use_reference_fires_for_an_empty_href_value() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><use href=""/></svg>"##);
    assert!(codes.contains(&codes::EMPTY_USE_REFERENCE));
}

#[test]
fn empty_use_reference_does_not_fire_for_a_non_empty_href() {
    // Even a dangling reference is not "empty" — that is a distinct,
    // separately-reported condition (`DANGLING_REFERENCE`).
    let codes =
        lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><use href="#nope"/></svg>"##);
    assert!(!codes.contains(&codes::EMPTY_USE_REFERENCE));
    assert!(codes.contains(&codes::DANGLING_REFERENCE));
}

// ---- TRUNCATED ----

#[test]
fn truncated_fires_when_the_diagnostic_count_exceeds_the_limit() {
    let linter = Linter::with_options(LintOptions::new().max_diagnostics(1));
    let codes = lint_codes_with(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect foo="1"/><rect bar="1"/></svg>"##,
        &linter,
    );
    assert_eq!(codes.last(), Some(&codes::TRUNCATED));
    // Exactly `limit` real diagnostics, plus the truncation notice itself.
    assert_eq!(codes.len(), 2);
}

#[test]
fn truncated_does_not_fire_under_the_default_limit() {
    let codes = lint_codes(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect foo="1"/></svg>"##);
    assert!(!codes.contains(&codes::TRUNCATED));
}

#[test]
fn truncated_with_a_zero_limit_reports_only_the_notice() {
    let linter = Linter::with_options(LintOptions::new().max_diagnostics(0));
    let codes = lint_codes_with(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect foo="1"/></svg>"##,
        &linter,
    );
    assert_eq!(codes, vec![codes::TRUNCATED]);
}

// ---- Severity: the mission pins specific rules to specific severities,
// not just whether they fire ----

#[test]
fn each_pinned_rule_fires_at_its_documented_severity() {
    let pairs = lint_code_severities(
        r##"<svg xmlns="http://www.w3.org/2000/svg">
             <rect id="a" width="-1"/>
             <circle id="a"/>
             <use id="u1" href="#u1"/>
             <rect><rect/></rect>
             <g xml:space="preserve"/>
           </svg>"##,
    );
    assert_eq!(
        severity_of(&pairs, codes::NEGATIVE_DIMENSION),
        Severity::Error,
        "a negative width/height/r/rx/ry is a hard conformance failure"
    );
    assert_eq!(
        severity_of(&pairs, codes::DUPLICATE_ID),
        Severity::Error,
        "a duplicate id breaks reference resolution"
    );
    assert_eq!(
        severity_of(&pairs, codes::CIRCULAR_REFERENCE),
        Severity::Error,
        "a reference cycle is a hard conformance failure"
    );
    assert_eq!(
        severity_of(&pairs, codes::CONTENT_MODEL_VIOLATION),
        Severity::Warning,
        "a content-model violation is non-conformant SVG but still well-formed XML"
    );
    assert_eq!(
        severity_of(&pairs, codes::DEPRECATED_ATTRIBUTE),
        Severity::Info,
        "deliberately quieter than DEPRECATED_ELEMENT — xlink:href is ubiquitous \
         and this severity applies to every member of that code, not just xlink:href"
    );
}

// ---- LintOptions toggles ----

#[test]
fn check_values_false_suppresses_value_grammar_codes() {
    let linter = Linter::with_options(LintOptions::new().check_values(false));
    let codes = lint_codes_with(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect width="abc"/></svg>"##,
        &linter,
    );
    assert!(!codes.contains(&codes::INVALID_ATTRIBUTE_VALUE));
}

#[test]
fn check_content_model_false_suppresses_content_model_violation() {
    let linter = Linter::with_options(LintOptions::new().check_content_model(false));
    let codes = lint_codes_with(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect><rect/></rect></svg>"##,
        &linter,
    );
    assert!(!codes.contains(&codes::CONTENT_MODEL_VIOLATION));
}

#[test]
fn check_references_false_suppresses_reference_codes() {
    let linter = Linter::with_options(LintOptions::new().check_references(false));
    let codes = lint_codes_with(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
             <rect fill="url(#nope)"/><use/><use href="#a" xlink:href="#a"/>
           </svg>"##,
        &linter,
    );
    assert!(!codes.contains(&codes::DANGLING_REFERENCE));
    assert!(!codes.contains(&codes::EMPTY_USE_REFERENCE));
    // `HREF_DUPLICATED` is a pure name-collision finding, not a reference
    // *resolution* — but `LintOptions::check_references`'s own
    // documentation groups it under this toggle, and `Walker::walk` gates
    // it on `checks_references()` accordingly. Pin that coupling here so a
    // refactor cannot silently move it to another toggle unnoticed.
    assert!(!codes.contains(&codes::HREF_DUPLICATED));
}

#[test]
fn check_deprecated_false_suppresses_deprecation_codes() {
    let linter = Linter::with_options(LintOptions::new().check_deprecated(false));
    let codes = lint_codes_with(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect xml:space="preserve"/></svg>"##,
        &linter,
    );
    assert!(!codes.contains(&codes::DEPRECATED_ATTRIBUTE));
}

#[test]
fn check_unknown_false_suppresses_unknown_and_applicability_codes() {
    let linter = Linter::with_options(LintOptions::new().check_unknown(false));
    let codes = lint_codes_with(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><rect frobnicate="1" cx="1"/></svg>"##,
        &linter,
    );
    assert!(!codes.contains(&codes::UNKNOWN_ATTRIBUTE));
    assert!(!codes.contains(&codes::ATTRIBUTE_NOT_APPLICABLE));
}
