//! What refinement does after the values of an object are known: the
//! corresponding properties of §5.3 and the trait mappings of §5.4.

use crate::error::FoError;
use crate::fo::FoElement;
use crate::property::corresponding::{FAMILIES, WritingMode, end_indent_terms, start_indent_terms};
use crate::property::datatype::{
    Conditionality, Length, LengthConditional, LengthRange, Linear, Measure, Space,
};
use crate::property::id::PropertyId;
use crate::property::layout::{BORDER_WIDTH_AND_STYLE, BOX_PROPERTIES, PropertySet, no_border};
use crate::property::resolve::SpecifiedSet;
use crate::property::scope::StyleScope;
use crate::property::spec::{Compound, PercentBase};
use crate::property::value::Value;
use crate::tree::{ResolvedProperties, Slot};

fn measure_of(value: &Value) -> Option<Measure> {
    match value {
        Value::LengthConditional(conditional) => Some(conditional.length),
        Value::Space(space) => Some(space.optimum),
        Value::LengthRange(range) => Some(range.optimum),
        other => other.as_measure(),
    }
}

/// Gives `target` the value of `source`, in the datatype it expects.
fn copy_value(
    computed: &mut ResolvedProperties,
    target: PropertyId,
    source: PropertyId,
    from_margin: bool,
) {
    let Some(slot) = computed.slot(source) else {
        return;
    };
    let is_scalar = !matches!(
        slot.value(),
        Value::LengthConditional(_) | Value::Space(_) | Value::LengthRange(_)
    );
    if is_scalar && target.compound() == Compound::None {
        // A colour or a style.
        let slot = slot.clone();
        computed.set_slot(target, slot);
    } else {
        let value = convert_for(target, source, slot.value(), from_margin);
        computed.set(target, value);
    }
}

/// Rewrites the value of `source` into the datatype `target` expects.
fn convert_for(target: PropertyId, source: PropertyId, value: &Value, from_margin: bool) -> Value {
    match target.compound() {
        Compound::LengthConditional => {
            let conditionality = match value {
                Value::LengthConditional(conditional) => conditional.conditionality,
                _ => Conditionality::Discard,
            };
            Value::LengthConditional(LengthConditional {
                length: measure_of(value).unwrap_or(Measure::ZERO),
                conditionality,
            })
        }
        Compound::Space => {
            let measure = measure_of(value).unwrap_or(Measure::ZERO);
            // §5.3.2: a margin of `auto` contributes 0pt and the conditionality
            // of a space derived from a margin is `retain`.
            let measure = match measure {
                Measure::Auto => Measure::ZERO,
                // A margin is a percentage of the containing block, whatever
                // the percentages of the space property refer to (§7.11.1).
                Measure::Percent(percent)
                    if source.spec().percent_base != target.spec().percent_base =>
                {
                    Measure::Linear(Linear {
                        length: Length::ZERO,
                        percent: percent as f32,
                        base: source.spec().percent_base,
                    })
                }
                other => other,
            };
            match value {
                Value::Space(space) if !from_margin => Value::Space(*space),
                _ => Value::Space(Space {
                    conditionality: if from_margin {
                        Conditionality::Retain
                    } else {
                        Conditionality::Discard
                    },
                    ..Space::uniform(measure)
                }),
            }
        }
        Compound::LengthRange => Value::LengthRange(LengthRange::uniform(
            measure_of(value).unwrap_or(Measure::Auto),
        )),
        _ => match value {
            Value::LengthConditional(conditional) => match conditional.length {
                Measure::Length(length) => Value::Length(length),
                Measure::Percent(percent) => Value::Percent(percent),
                Measure::Linear(linear) => Value::Linear(linear),
                Measure::Auto => Value::keyword("auto"),
            },
            Value::Space(space) => match space.optimum {
                Measure::Length(length) => Value::Length(length),
                Measure::Percent(percent) => Value::Percent(percent),
                Measure::Linear(linear) => Value::Linear(linear),
                Measure::Auto => Value::keyword("auto"),
            },
            other => other.clone(),
        },
    }
}

fn set_conditionality(value: &mut Value, conditionality: Option<Conditionality>) {
    let Some(conditionality) = conditionality else {
        return;
    };
    match value {
        Value::Space(space) => space.conditionality = conditionality,
        Value::LengthConditional(length) => length.conditionality = conditionality,
        _ => {}
    }
}

fn conditionality_of(value: &Value) -> Option<Conditionality> {
    match value {
        Value::Space(space) => Some(space.conditionality),
        Value::LengthConditional(length) => Some(length.conditionality),
        _ => None,
    }
}

/// Whether `property` is specified, but only through `.conditionality`.
fn conditionality_only(specified: &SpecifiedSet<'_>, property: PropertyId) -> bool {
    !specified.specifies_whole(property)
        && specified
            .components(property)
            .all(|component| component == "conditionality")
        && specified.components(property).next().is_some()
}

/// Relates the properties of the box to each other, §5.3.
pub(crate) fn apply_box_model(
    scope: &dyn StyleScope,
    element: FoElement,
    mode: WritingMode,
    specified: &SpecifiedSet<'_>,
    computed: &mut ResolvedProperties,
    warnings: &mut Vec<FoError>,
) {
    if specified.any_of(&BOX_PROPERTIES) {
        apply_corresponding(mode, specified, computed);
        // Only now: a style may have arrived from the other spelling.
        zero_unstyled_borders(computed);
        if element.is_region() {
            // Before the indents, of which these are a part.
            zero_region_traits(element, mode, specified, computed, warnings);
        }
        apply_indents(scope, element, mode, specified, computed, warnings);
    }
    apply_dimensions(mode, specified, computed);
}

fn apply_corresponding(
    mode: WritingMode,
    specified: &SpecifiedSet<'_>,
    computed: &mut ResolvedProperties,
) {
    // §5.3.1 and §5.3.2: the two-variant families.
    for family in &FAMILIES {
        let from_margin = family.absolute[0] == PropertyId::MarginTop;
        for (relative, absolute) in family.pairs(mode) {
            // Only relate the two spellings when both apply to this object;
            // `fo:block`, for instance, has `space-before` but no `space-start`.
            if computed.get(relative).is_none() || computed.get(absolute).is_none() {
                continue;
            }
            let absolute_direct = specified.direct.contains(absolute);
            let relative_direct = specified.direct.contains(relative);
            let absolute_shorthand = specified.via_shorthand.contains(absolute);
            if absolute_direct {
                // §5.11: "the latter is used in determining all the components
                // of the former", so a component written on the relative
                // property has no effect here.
                copy_value(computed, relative, absolute, from_margin);
            } else if absolute_shorthand && conditionality_only(specified, relative) {
                // `border="1pt solid"` with `border-before-width.conditionality`:
                // the component refines the edge the shorthand describes. Taking
                // the rest of the relative property from its initial value, as
                // for a property written in full, would discard the shorthand.
                let conditionality = computed.get(relative).and_then(conditionality_of);
                if let Some(value) = computed.get(absolute) {
                    let mut value = convert_for(relative, absolute, value, from_margin);
                    set_conditionality(&mut value, conditionality);
                    computed.set(relative, value);
                }
            } else if relative_direct {
                copy_value(computed, absolute, relative, false);
            } else if absolute_shorthand {
                copy_value(computed, relative, absolute, from_margin);
            }
        }
    }
}

/// The value of a length-like property as a sum that names its percentage base.
pub(crate) fn linear_of(property: PropertyId, value: &Value) -> Option<Linear> {
    let measure = match value {
        Value::LengthConditional(conditional) => conditional.length,
        Value::Space(space) => space.optimum,
        other => other.as_measure()?,
    };
    Some(match measure {
        Measure::Length(length) => Linear::fixed(length),
        Measure::Percent(percent) => Linear {
            length: Length::ZERO,
            percent: percent as f32,
            base: property.spec().percent_base,
        },
        Measure::Linear(linear) => linear,
        Measure::Auto => Linear::fixed(Length::ZERO),
    })
}

/// Adds up `terms` for `property`.
///
/// A [`Linear`] has room for one reference value. When percentages of several
/// remain after cancelling, all of them are taken to refer to `assumed`, and
/// the second result says so.
pub(crate) fn sum(
    property: PropertyId,
    assumed: PercentBase,
    terms: &[(Linear, f64)],
) -> (Linear, Option<FoError>) {
    // Two equal percentages cancel exactly; this only absorbs rounding.
    const NEGLIGIBLE: f64 = 1e-6;
    let mut length = Length::ZERO;
    let mut percentages: Vec<(PercentBase, f64)> = Vec::new();
    for (term, factor) in terms {
        length = length + term.length * *factor;
        if term.percent == 0.0 {
            continue;
        }
        let percent = f64::from(term.percent) * factor;
        match percentages.iter_mut().find(|(base, _)| *base == term.base) {
            Some((_, total)) => *total += percent,
            None => percentages.push((term.base, percent)),
        }
    }
    percentages.retain(|(_, percent)| percent.abs() > NEGLIGIBLE);
    let percent = percentages.iter().map(|(_, percent)| percent).sum::<f64>() as f32;
    let (base, warning) = match percentages.as_slice() {
        [] => (PercentBase::None, None),
        [(base, _)] => (*base, None),
        _ => (
            assumed,
            Some(FoError::MixedPercentages {
                property: property.name().to_owned(),
                assumed,
            }),
        ),
    };
    // Indents add up from object to object, each of them within its bounds.
    let bound = Length::MAX.points();
    let value = Linear {
        length: Length::from_points(length.points().clamp(-bound, bound)),
        percent: percent.clamp(-bound as f32, bound as f32),
        base,
    };
    (value, warning)
}

pub(crate) fn linear_value(linear: Linear) -> Value {
    if linear.percent == 0.0 {
        Value::Length(linear.length)
    } else {
        Value::Linear(linear)
    }
}

fn apply_indents(
    scope: &dyn StyleScope,
    element: FoElement,
    mode: WritingMode,
    specified: &SpecifiedSet<'_>,
    computed: &mut ResolvedProperties,
    warnings: &mut Vec<FoError>,
) {
    let generates_reference_area = element.generates_reference_area();
    for (indent, terms) in [
        (PropertyId::StartIndent, start_indent_terms(mode)),
        (PropertyId::EndIndent, end_indent_terms(mode)),
    ] {
        if computed.get(indent).is_none() {
            continue;
        }
        let term = |property: PropertyId| {
            computed
                .get(property)
                .and_then(|value| linear_of(property, value))
        };
        let zero = Linear::fixed(Length::ZERO);
        let inherited = scope
            .parent()
            .and_then(|parent| linear_of(indent, parent.get(indent)?))
            .unwrap_or(zero);
        let padding = term(terms.padding).unwrap_or(zero);
        let border = term(terms.border_width).unwrap_or(zero);

        // §5.3.2: a margin written on the object drives the indent; one that
        // only comes out of the `margin` shorthand yields to a written indent.
        let direct = specified.direct.contains(terms.margin);
        let shorthand = specified.via_shorthand.contains(terms.margin);
        let (target, (value, warning)) =
            if direct || (shorthand && !specified.direct.contains(indent)) {
                let Some(margin) = term(terms.margin) else {
                    continue;
                };
                let outer = if generates_reference_area { 0.0 } else { 1.0 };
                let terms = [
                    (margin, 1.0),
                    (inherited, outer),
                    (padding, 1.0),
                    (border, 1.0),
                ];
                let base = indent.spec().percent_base;
                (indent, sum(indent, base, &terms))
            } else if computed.get(terms.margin).is_some()
                && let Some(current) = term(indent)
            {
                // The margin is derived from the indent instead — but only when
                // the margin property applies to this formatting object at all.
                let target = terms.margin;
                let terms = [
                    (current, 1.0),
                    (inherited, -1.0),
                    (padding, -1.0),
                    (border, -1.0),
                ];
                (target, sum(target, target.spec().percent_base, &terms))
            } else {
                continue;
            };
        warnings.extend(warning);
        computed.set(target, linear_value(value));
    }
}

/// §5.3.3: `height`/`width` map onto the block- and inline-progression
/// dimensions according to the writing mode.
fn apply_dimensions(
    mode: WritingMode,
    specified: &SpecifiedSet<'_>,
    computed: &mut ResolvedProperties,
) {
    const SIZES: [PropertyId; 6] = [
        PropertyId::Height,
        PropertyId::MinHeight,
        PropertyId::MaxHeight,
        PropertyId::Width,
        PropertyId::MinWidth,
        PropertyId::MaxWidth,
    ];
    if !SIZES.iter().any(|size| specified.direct.contains(*size)) {
        return;
    }
    let vertical = mode.block_progression_is_vertical();
    let groups: [(PropertyId, PropertyId, PropertyId, PropertyId); 2] = [
        (
            PropertyId::Height,
            PropertyId::MinHeight,
            PropertyId::MaxHeight,
            if vertical {
                PropertyId::BlockProgressionDimension
            } else {
                PropertyId::InlineProgressionDimension
            },
        ),
        (
            PropertyId::Width,
            PropertyId::MinWidth,
            PropertyId::MaxWidth,
            if vertical {
                PropertyId::InlineProgressionDimension
            } else {
                PropertyId::BlockProgressionDimension
            },
        ),
    ];
    for (size, minimum, maximum, target) in groups {
        let any_specified = [size, minimum, maximum]
            .iter()
            .any(|property| specified.direct.contains(*property));
        if !any_specified || computed.get(target).is_none() {
            continue;
        }
        let mut range = if specified.direct.contains(size) {
            let measure = computed
                .get(size)
                .and_then(Value::as_measure)
                .unwrap_or(Measure::Auto);
            LengthRange::uniform(measure)
        } else {
            LengthRange::auto()
        };
        if specified.direct.contains(minimum)
            && let Some(measure) = computed.get(minimum).and_then(Value::as_measure)
        {
            range.minimum = measure;
        }
        if specified.direct.contains(maximum) {
            range.maximum = match computed.get(maximum) {
                Some(Value::Keyword(keyword)) if &**keyword == "none" => Measure::Auto,
                Some(value) => value.as_measure().unwrap_or(Measure::Auto),
                None => Measure::Auto,
            };
        }
        computed.set(target, Value::LengthRange(range));
    }
}

// ------------------------------------------------------------ trait mappings

/// §5.1.2: a border width whose style is `none` is zero.
fn zero_unstyled_borders(computed: &mut ResolvedProperties) {
    for (width, style) in BORDER_WIDTH_AND_STYLE {
        let none = matches!(
            computed.get(style).and_then(Value::as_keyword),
            Some("none" | "hidden")
        );
        if none && computed.get(width).is_some() {
            computed.set_slot(width, Slot::Static(no_border(width)));
        }
    }
}

/// Whether a border width or a padding is zero, whatever a percentage in it
/// refers to.
fn is_zero(property: PropertyId, value: &Value) -> bool {
    linear_of(property, value)
        .is_none_or(|linear| linear.length == Length::ZERO && linear.percent == 0.0)
}

/// §6.4.14 to §6.4.18: "The values of the padding and border-width traits must
/// be "0"." Each attribute that says otherwise is reported.
fn zero_region_traits(
    region: FoElement,
    mode: WritingMode,
    specified: &SpecifiedSet<'_>,
    computed: &mut ResolvedProperties,
    warnings: &mut Vec<FoError>,
) {
    let [_, styles, widths, paddings, _] = &FAMILIES;
    // What an attribute has to be for to give one of the edges a width.
    let mut causes = PropertySet::EMPTY;
    for (family, styles) in [(widths, Some(styles)), (paddings, None)] {
        let pairs = family.pairs(mode);
        for (index, (relative, absolute)) in pairs.into_iter().enumerate() {
            let mut found = false;
            for property in [relative, absolute] {
                found |= computed
                    .get(property)
                    .is_some_and(|value| !is_zero(property, value));
                if computed.slot(property).is_some() {
                    // Zero for the paddings, too.
                    computed.set_slot(property, Slot::Static(no_border(property)));
                }
            }
            if found {
                causes.insert(relative);
                causes.insert(absolute);
                if let Some(styles) = styles {
                    let (relative, absolute) = styles.pairs(mode)[index];
                    causes.insert(relative);
                    causes.insert(absolute);
                }
            }
        }
    }
    warnings.extend(specified.written_for(&causes).into_iter().map(|property| {
        FoError::RegionBorderOrPadding {
            region,
            property: property.to_string(),
        }
    }));
}

pub(crate) fn apply_trait_mappings(
    scope: &dyn StyleScope,
    element: FoElement,
    mode: WritingMode,
    specified: &SpecifiedSet<'_>,
    computed: &mut ResolvedProperties,
) {
    // §5.4.3 and §5.4.4: `left` and `right` become writing-mode relative.
    for property in [PropertyId::TextAlign, PropertyId::TextAlignLast] {
        let Some(keyword) = computed.get(property).and_then(Value::as_keyword) else {
            continue;
        };
        let relative = match keyword {
            "left" => Some(mode.relative_edge(crate::property::corresponding::AbsoluteEdge::Left)),
            "right" => {
                Some(mode.relative_edge(crate::property::corresponding::AbsoluteEdge::Right))
            }
            _ => None,
        };
        if let Some(edge) = relative {
            use crate::property::corresponding::RelativeEdge;
            let name = match edge {
                RelativeEdge::Start => "start",
                RelativeEdge::End => "end",
                RelativeEdge::Before | RelativeEdge::After => continue,
            };
            computed.set(property, Value::keyword(name));
        }
    }

    // §5.4.1: the background position keywords become lengths.
    for (property, table) in [
        (
            PropertyId::BackgroundPositionHorizontal,
            [("left", 0.0), ("center", 50.0), ("right", 100.0)],
        ),
        (
            PropertyId::BackgroundPositionVertical,
            [("top", 0.0), ("center", 50.0), ("bottom", 100.0)],
        ),
    ] {
        if let Some(keyword) = computed.get(property).and_then(Value::as_keyword)
            && let Some((_, percent)) = table.iter().find(|(name, _)| *name == keyword)
        {
            computed.set(property, Value::Percent(*percent));
        }
    }

    // §5.4.5: `z-index` accumulates down the tree.
    if let Some(own) = computed.get(PropertyId::ZIndex).and_then(Value::as_integer) {
        let parent = scope
            .parent()
            .and_then(|parent| parent.get(PropertyId::ZIndex).and_then(Value::as_integer))
            .unwrap_or(0);
        computed.set(
            PropertyId::ZIndex,
            Value::Integer(own.saturating_add(parent)),
        );
    }

    // §5.4.2: the initial `column-number` follows from the object's position.
    if matches!(element, FoElement::TableColumn | FoElement::TableCell)
        && !specified.direct.contains(PropertyId::ColumnNumber)
    {
        computed.set(
            PropertyId::ColumnNumber,
            Value::Integer(scope.implied_column_number()),
        );
    }
}
