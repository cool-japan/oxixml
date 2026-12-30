//! Refinement of single objects through [`refine_element`], without a tree.

use oxixml_fo::property::{Color, Length, Linear, PercentBase, StyleScope, refine_element};
use oxixml_fo::{
    FO_NAMESPACE, FoDocument, FoElement, FoError, ParseOptions, PropertyId, PropertyKey,
    RefineOptions, ResolvedProperties, Value,
};

/// Attribute names and values.
type Attributes<'a> = &'a [(&'a str, &'a str)];

#[derive(Default)]
struct Scope {
    parent: Option<ResolvedProperties>,
    list_block: Option<ResolvedProperties>,
}

impl StyleScope for Scope {
    fn parent(&self) -> Option<&ResolvedProperties> {
        self.parent.as_ref()
    }

    fn list_block(&self) -> Option<&ResolvedProperties> {
        self.list_block.as_ref()
    }
}

/// Refines an `fo:block`, going on after errors, and returns them as well.
fn block(attributes: &[(&str, &str)], scope: &Scope) -> (ResolvedProperties, Vec<FoError>) {
    let specified: Vec<(PropertyKey, String)> = attributes
        .iter()
        .map(|(name, value)| {
            let key = PropertyKey::parse(name).expect("a property name");
            (key, (*value).to_owned())
        })
        .collect();
    let mut errors = Vec::new();
    let options = RefineOptions::default();
    let properties = refine_element(
        FoElement::Block,
        &specified,
        scope,
        &options,
        &mut |error| {
            errors.push(error);
            Ok(())
        },
    )
    .expect("every error is accepted");
    (properties, errors)
}

fn child_of(parent: ResolvedProperties) -> Scope {
    Scope {
        parent: Some(parent),
        ..Scope::default()
    }
}

fn mixed(property: &str) -> FoError {
    FoError::MixedPercentages {
        property: property.to_owned(),
        assumed: PercentBase::InlineProgressionDimension,
    }
}

#[test]
fn the_parent_style_is_all_a_child_needs() {
    let (outer, _) = block(
        &[("font-size", "20pt"), ("start-indent", "5pt")],
        &Scope::default(),
    );
    let (inner, errors) = block(
        &[("font-size", "50%"), ("margin-left", "1em")],
        &child_of(outer),
    );
    assert_eq!(errors, []);
    assert_eq!(inner.value(PropertyId::FontSize).to_string(), "10pt");
    assert_eq!(inner.value(PropertyId::StartIndent).to_string(), "15pt");
}

#[test]
fn an_invalid_attribute_counts_as_not_written() {
    let red = [("color", "red"), ("font-size", "20pt")];
    let scope = child_of(block(&red, &Scope::default()).0);
    // Each row: the attributes, the ones that are valid, the errors expected.
    let rows: [(Attributes<'_>, Attributes<'_>, usize); 6] = [
        (&[("color", "nonesuch")], &[], 1),
        (&[("space-before", "abc"), ("id", "a")], &[("id", "a")], 1),
        // The shorthand still counts where the individual property is invalid.
        (
            &[("margin", "5pt"), ("margin-left", "bad")],
            &[("margin", "5pt")],
            1,
        ),
        // The short form still counts where a component is invalid.
        (
            &[("space-before", "4pt"), ("space-before.maximum", "bad")],
            &[("space-before", "4pt")],
            1,
        ),
        // A shorthand is one attribute: one error, and none of it is used.
        (&[("padding", "1pt bad"), ("id", "a")], &[("id", "a")], 1),
        (
            &[
                ("border", "bad"),
                ("border-left", "1pt solid"),
                ("font-size", "bad"),
            ],
            &[("border-left", "1pt solid")],
            2,
        ),
    ];
    for (written, valid, count) in rows {
        let (with_errors, errors) = block(written, &scope);
        let (without, none) = block(valid, &scope);
        assert_eq!(errors.len(), count, "{written:?}: {errors:?}");
        assert_eq!(none, []);
        assert_eq!(with_errors, without, "{written:?}");
    }
}

#[test]
fn an_error_can_end_refinement() {
    let specified = [(PropertyKey::whole(PropertyId::Color), "nonesuch".to_owned())];
    let options = RefineOptions::default();
    let result = refine_element(
        FoElement::Block,
        &specified,
        &Scope::default(),
        &options,
        &mut Err,
    );
    assert!(matches!(result, Err(FoError::InvalidPropertyValue { .. })));
}

#[test]
fn percentages_of_two_reference_values_are_reported() {
    let scope = child_of(block(&[("start-indent", "5%")], &Scope::default()).0);
    let (properties, errors) = block(&[("margin-left", "10%")], &scope);
    assert_eq!(errors, [mixed("start-indent")]);
    // Not the inherited 5%, but the best single value there is.
    assert_eq!(
        properties.value(PropertyId::StartIndent),
        &Value::Linear(Linear {
            length: Length::ZERO,
            percent: 15.0,
            base: PercentBase::InlineProgressionDimension,
        })
    );

    // The same percentages are no problem once the widths are known.
    let options = RefineOptions {
        reference_inline_progression_dimension: Some(Length::from_points(200.0)),
        ..RefineOptions::default()
    };
    let refine = |name: &str, value: &str, scope: &Scope| {
        let key = PropertyKey::parse(name).expect("a property name");
        refine_element(
            FoElement::Block,
            &[(key, value.to_owned())],
            scope,
            &options,
            &mut Err,
        )
        .expect("no error")
    };
    let outer = refine("start-indent", "5%", &Scope::default());
    let inner = refine("margin-left", "10%", &child_of(outer));
    assert_eq!(inner.value(PropertyId::StartIndent).to_string(), "30pt");
}

#[test]
fn a_mixed_sum_in_a_label_does_not_reject_the_document() {
    let list = block(&[("margin-left", "5%")], &Scope::default()).0;
    let scope = Scope {
        parent: Some(list.clone()),
        list_block: Some(list),
    };
    let (properties, errors) = block(&[("end-indent", "label-end()")], &scope);
    assert!(errors.contains(&mixed("end-indent")), "{errors:?}");
    // 100% - (24pt + 5% - 6pt), 7.30.11
    assert_eq!(
        properties.value(PropertyId::EndIndent).to_string(),
        "-18pt + 95% of InlineProgressionDimension"
    );

    let source = format!(
        r#"<fo:root xmlns:fo="{FO_NAMESPACE}"><fo:list-block margin-left="5%"><fo:list-item-label end-indent="label-end()"/></fo:list-block></fo:root>"#
    );
    let options = ParseOptions {
        validate_content_model: false,
        ..ParseOptions::default()
    };
    let tree = FoDocument::parse_with(&source, &options).expect("a legal document");
    assert_eq!(tree.warnings(), [mixed("end-indent")]);
}

#[test]
fn reference_areas_are_those_the_specification_names() {
    let expected = [
        FoElement::SimplePageMaster,
        FoElement::RegionBody,
        FoElement::RegionBefore,
        FoElement::RegionAfter,
        FoElement::RegionStart,
        FoElement::RegionEnd,
        FoElement::BlockContainer,
        FoElement::InlineContainer,
        FoElement::ExternalGraphic,
        FoElement::InstreamForeignObject,
        FoElement::TableCaption,
        FoElement::TableCell,
    ];
    assert!(
        expected
            .iter()
            .all(|element| element.generates_reference_area())
    );
    for element in [
        FoElement::Table,
        FoElement::TableAndCaption,
        FoElement::ListBlock,
    ] {
        assert!(!element.generates_reference_area(), "{element:?}");
    }
}

#[test]
fn cmyk_colours_carry_their_components() {
    let (properties, errors) = block(&[("color", "cmyk(0, 100%, 1, 0)")], &Scope::default());
    assert_eq!(errors, []);
    assert_eq!(
        properties.value(PropertyId::Color).as_color(),
        Some(&Color::cmyk(0.0, 1.0, 1.0, 0.0))
    );
}

#[test]
fn the_initial_font_size_is_what_medium_stands_for() {
    let options = RefineOptions {
        initial_font_size: Length::from_points(10.0),
        ..RefineOptions::default()
    };
    // 7.9.4: the initial value is medium; CSS2 suggests a factor of 1.2.
    for (written, expected) in [
        (None, "10pt"),
        (Some("medium"), "10pt"),
        (Some("large"), "12pt"),
    ] {
        let specified: Vec<_> = written
            .map(|size| (PropertyKey::whole(PropertyId::FontSize), size.to_owned()))
            .into_iter()
            .collect();
        let scope = Scope::default();
        let block = refine_element(FoElement::Block, &specified, &scope, &options, &mut Err)
            .expect("no error");
        assert_eq!(block.value(PropertyId::FontSize).to_string(), expected);
    }
}
