//! Property refinement: turning specified values into computed ones.
//!
//! This module implements [XSL 1.1 §5](https://www.w3.org/TR/xsl11/#refinement)
//! end to end for one formatting object tree:
//!
//! 1. shorthands are expanded in the precedence order of §5.2;
//! 2. `font-size` is computed first, as §5.9.2 requires, then `writing-mode`
//!    and `color`, on which other properties depend;
//! 3. every applicable property gets a specified value from the stylesheet, from
//!    inheritance (§5.1.4) or from its initial value (§5.1.1), and expressions
//!    are evaluated against the property context of §5.9.1;
//! 4. the corresponding-property rules of §5.3 relate the writing-mode-relative
//!    spellings to the absolute ones, including the `start-indent` and
//!    `end-indent` formulae and the height/width mapping;
//! 5. the trait mappings of §5.4 that refinement can carry out without an area
//!    tree are applied.
//!
//! # What refinement deliberately leaves undone
//!
//! A percentage whose reference value is a property of an *area* — the width of
//! a containing block, say — cannot be resolved before layout. Such percentages
//! survive into the computed value as [`Value::Percent`] (or
//! [`Measure::Percent`](crate::property::Measure::Percent)) unless the caller
//! supplies the reference through [`RefineOptions`]. Likewise `label-end()`
//! yields a sum with 100% of the inline-progression-dimension when no reference
//! for it is known. `system-font()` is left to [`StyleScope::function`], because
//! refinement knows no fonts.

use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::{Arc, LazyLock};

use crate::error::{FoError, Result};
use crate::fo::FoElement;
use crate::property::box_model::{apply_box_model, apply_trait_mappings};
use crate::property::constraint::constrain;
use crate::property::context::Context;
use crate::property::corresponding::WritingMode;
use crate::property::datatype::{
    Keep, Length, LengthBpIp, LengthConditional, LengthRange, Measure, Space,
};
use crate::property::extensions::Extensions;
use crate::property::id::PropertyId;
use crate::property::key::PropertyKey;
use crate::property::layout::{BORDER_WIDTH_AND_STYLE, BOX_PROPERTIES, Layout, PropertySet};
use crate::property::parse::{
    Specified, absolute_font_size, border_width_keyword, initial_value_in, parse_specified,
    set_component,
};
use crate::property::scope::StyleScope;
use crate::property::shorthand::{Notation, expand, precedence};
use crate::property::spec::Compound;
use crate::property::tree_scope::TreeScope;
use crate::property::value::Value;
use crate::tree::{FoTree, ResolvedProperties, Slot};

/// Knobs for property refinement.
///
/// The defaults describe a document whose geometry is not yet known: no
/// reference area dimensions, `px` treated as `pt`, and the initial `font-size`
/// of `medium` taken as 12pt.
///
/// More options may be added, so start from the defaults:
///
/// ```
/// use oxixml_fo::RefineOptions;
///
/// let options = RefineOptions {
///     pixels_per_inch: 96.0,
///     ..RefineOptions::default()
/// };
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RefineOptions {
    /// Device resolution used to resolve the `px` unit (XSL 1.1 §5.9.13.1
    /// explicitly permits a fixed conversion factor).
    pub pixels_per_inch: f64,
    /// The length the initial `font-size` of `medium` stands for.
    pub initial_font_size: Length,
    /// The inline-progression-dimension of the reference area percentages are
    /// measured against, when the caller knows it.
    pub reference_inline_progression_dimension: Option<Length>,
    /// The block-progression-dimension of the reference area percentages are
    /// measured against, when the caller knows it.
    pub reference_block_progression_dimension: Option<Length>,
    /// Reject properties that do not apply to the formatting object they are
    /// written on (XSL 1.1 §6).
    pub validate_applicability: bool,
    /// The width of the sheets that the document is to be printed on. Together
    /// with [`sheet_height`](Self::sheet_height) it is what `size="landscape"`
    /// and `size="portrait"` turn (XSL 1.1 §7.31.21).
    pub sheet_width: Length,
    /// The height of the sheets that the document is to be printed on.
    pub sheet_height: Length,
    /// Notations beyond XSL 1.1, none of which are read by default.
    pub extensions: Extensions,
}

impl Default for RefineOptions {
    fn default() -> Self {
        Self {
            pixels_per_inch: 72.0,
            initial_font_size: Length::from_points(12.0),
            reference_inline_progression_dimension: None,
            reference_block_progression_dimension: None,
            validate_applicability: true,
            // The fallback of §7.27.13 and §7.27.15 for `page-height` and
            // `page-width`: "between 8.26in and 8.5in" by 11in.
            sheet_width: Length::from_points(8.26 * 72.0),
            sheet_height: Length::from_points(11.0 * 72.0),
            extensions: Extensions::default(),
        }
    }
}

/// A property specification that could not be evaluated.
struct Failure {
    /// The attribute it was written as, which for the parts of a shorthand is
    /// the shorthand.
    written: PropertyKey,
    error: FoError,
}

impl Failure {
    /// The error in terms of the attribute the author wrote, not of the
    /// individual property a shorthand put the offending text into.
    fn into_error(self, specified: &[(PropertyKey, String)]) -> FoError {
        let property = self.written.to_string();
        match self.error {
            FoError::Expression { message, .. } => FoError::Expression { property, message },
            FoError::InvalidPropertyValue { value, message, .. } => {
                let raw = specified
                    .iter()
                    .rev()
                    .find(|(key, _)| *key == self.written)
                    .map_or(value.as_str(), |(_, raw)| raw.trim());
                let message = if raw == value {
                    message
                } else {
                    format!("{message} (in `{value}`)")
                };
                FoError::InvalidPropertyValue {
                    property,
                    value: raw.to_owned(),
                    message,
                }
            }
            other => other,
        }
    }
}

/// The text of one property specification and the attribute it came from.
struct Specification<'a> {
    key: PropertyKey,
    raw: Cow<'a, str>,
    written: PropertyKey,
}

/// The specified property text of one formatting object, after shorthand
/// expansion.
pub(crate) struct SpecifiedSet<'a> {
    /// Sorted by key.
    values: Vec<Specification<'a>>,
    pub(crate) direct: PropertySet,
    pub(crate) via_shorthand: PropertySet,
}

impl<'a> SpecifiedSet<'a> {
    /// Collects `specified`, leaving out the attributes in `ignored`.
    fn collect(
        specified: &'a [(PropertyKey, String)],
        ignored: &[PropertyKey],
        notation: &Notation<'_>,
    ) -> core::result::Result<Self, Failure> {
        let mut set = Self {
            values: Vec::with_capacity(specified.len()),
            direct: PropertySet::EMPTY,
            via_shorthand: PropertySet::EMPTY,
        };
        let mut ordered: Vec<&(PropertyKey, String)> = specified
            .iter()
            .filter(|(key, _)| !ignored.contains(key))
            .collect();
        ordered.sort_by_key(|(key, _)| precedence(key.id));
        for (key, raw) in ordered {
            let written = *key;
            if key.id.is_shorthand() {
                let expansion =
                    expand(key.id, raw, notation).map_err(|error| Failure { written, error })?;
                for (key, raw) in expansion {
                    set.via_shorthand.insert(key.id);
                    set.values.push(Specification { key, raw, written });
                }
            } else {
                set.direct.insert(key.id);
                set.values.push(Specification {
                    key: written,
                    raw: Cow::Borrowed(raw),
                    written,
                });
            }
        }
        // Of several specifications of a property the last one counts.
        set.values.reverse();
        set.values.sort_by_key(|specification| specification.key);
        set.values.dedup_by_key(|specification| specification.key);
        Ok(set)
    }

    /// Everything specified for one property: the whole first, then the
    /// components.
    fn of(&self, id: PropertyId) -> &[Specification<'a>] {
        let start = self.values.partition_point(|value| value.key.id < id);
        let rest = &self.values[start..];
        let length = rest.partition_point(|value| value.key.id == id);
        &rest[..length]
    }

    /// Whether the property itself is specified, not only a component.
    pub(crate) fn specifies_whole(&self, id: PropertyId) -> bool {
        self.of(id)
            .first()
            .is_some_and(|value| value.key.component.is_none())
    }

    /// The specified components of a property.
    pub(crate) fn components(&self, id: PropertyId) -> impl Iterator<Item = &'static str> {
        self.of(id).iter().filter_map(|value| value.key.component)
    }

    /// The attributes that specify one of `properties`, each of them once.
    pub(crate) fn written_for(&self, properties: &PropertySet) -> Vec<PropertyKey> {
        let mut written = Vec::new();
        for value in &self.values {
            if properties.contains(value.key.id) && !written.contains(&value.written) {
                written.push(value.written);
            }
        }
        written
    }

    /// Whether one of `properties` is specified.
    pub(crate) fn any_of(&self, properties: &PropertySet) -> bool {
        self.direct
            .union(&self.via_shorthand)
            .intersects(properties)
    }
}

/// Refines every formatting object of `tree` in document order.
///
/// An invalid specification ends refinement; a [warning](FoError::is_warning) is
/// kept in the tree, because the document that causes it is a valid one.
pub(crate) fn refine(tree: &mut FoTree, options: &RefineOptions) -> Result<()> {
    let mut warnings = Vec::new();
    for index in 0..tree.element_order.len() {
        let id = tree.element_order[index];
        let node = tree.node(id);
        let Some(element) = node.element() else {
            continue;
        };
        let scope = TreeScope::new(tree, id, element, options);
        let mut on_error = |error: FoError| {
            if error.is_warning() {
                warnings.push(error);
                Ok(())
            } else {
                Err(error)
            }
        };
        let properties = refine_element(element, &node.specified, &scope, options, &mut on_error)?;
        tree.nodes[id.index()].properties = properties;
    }
    tree.warnings = warnings;
    Ok(())
}

/// Everything about a formatting object that stays fixed while its properties
/// are computed one after another.
struct NodeContext<'a> {
    scope: &'a dyn StyleScope,
    element: FoElement,
    options: &'a RefineOptions,
    specified: SpecifiedSet<'a>,
    parent_font_size: f64,
    warnings: RefCell<Vec<FoError>>,
}

/// Refines one formatting object from the attributes on its start tag and its
/// [`StyleScope`].
///
/// Nothing but the scope is consulted, so a caller that reads a document event
/// by event can call this at each start tag and keep the result as the parent
/// style of the children.
///
/// A property specification that cannot be evaluated is passed to `on_error`,
/// named as it was written: an error in one side of `margin="1pt x"` is an
/// error of `margin`. Return the error from `on_error` to give up, or `Ok(())`
/// to go on exactly as if that attribute had not been written.
///
/// [Warnings](FoError::is_warning) are passed to `on_error` as well. They are
/// about an approximated value rather than about an invalid specification; no
/// attribute is ignored because of one.
///
/// # Errors
///
/// Whatever `on_error` returns.
pub fn refine_element(
    element: FoElement,
    specified: &[(PropertyKey, String)],
    scope: &dyn StyleScope,
    options: &RefineOptions,
    on_error: &mut dyn FnMut(FoError) -> Result<()>,
) -> Result<ResolvedProperties> {
    let mut ignored = Vec::new();
    loop {
        // Every failure adds an attribute to `ignored`, so this ends. Starting
        // over is what makes the result the one the remaining attributes have.
        match refine_accepted(element, specified, &ignored, scope, options) {
            Ok((computed, warnings)) => {
                for warning in warnings {
                    on_error(warning)?;
                }
                return Ok(computed);
            }
            Err(failure) => {
                ignored.push(failure.written);
                on_error(failure.into_error(specified))?;
            }
        }
    }
}

/// Refines one formatting object from the attributes that are not `ignored`.
///
/// An object starts with the values it has if nothing is specified; only what
/// is specified has to be evaluated.
fn refine_accepted(
    element: FoElement,
    specified: &[(PropertyKey, String)],
    ignored: &[PropertyKey],
    scope: &dyn StyleScope,
    options: &RefineOptions,
) -> core::result::Result<(ResolvedProperties, Vec<FoError>), Failure> {
    let parent = scope.parent();
    let parent_font_size = parent
        .and_then(|parent| parent.get(PropertyId::FontSize))
        .and_then(Value::as_length)
        .unwrap_or(options.initial_font_size)
        .points();
    let node = NodeContext {
        scope,
        element,
        options,
        specified: SpecifiedSet::collect(specified, ignored, &Notation { scope, options })?,
        parent_font_size,
        warnings: RefCell::new(Vec::new()),
    };
    let specified = &node.specified;

    let layout = Layout::of(element);
    let mut computed = layout.initial();
    if let Some(parent) = parent {
        for (index, property) in &layout.inherited {
            if let Some(slot) = parent.slot(*property) {
                computed.set_at(*index, slot.clone());
            }
        }
    }

    // §5.9.2: `font-size` is evaluated before every other property.
    let mut font_size = parent_font_size;
    if specified.direct.contains(PropertyId::FontSize)
        || specified.via_shorthand.contains(PropertyId::FontSize)
    {
        let value = compute_one(&node, &computed, font_size, PropertyId::FontSize)?;
        if let Some(length) = value.value().as_length() {
            font_size = length.points();
        }
        computed.set_slot(PropertyId::FontSize, value);
    } else if parent
        .and_then(|parent| parent.slot(PropertyId::FontSize))
        .is_none()
    {
        computed.set(
            PropertyId::FontSize,
            Value::Length(options.initial_font_size),
        );
    }

    // `color` and `writing-mode` come next: the border colours take their
    // initial value from `color`, and the corresponding-property mapping needs
    // the writing mode.
    for early in [PropertyId::Color, PropertyId::WritingMode] {
        if !specified.of(early).is_empty() {
            let value = compute_one(&node, &computed, font_size, early)?;
            computed.set_slot(early, value);
        }
    }
    let writing_mode = computed
        .get(PropertyId::WritingMode)
        .and_then(Value::as_keyword)
        .and_then(WritingMode::parse)
        .unwrap_or_default();

    if let Some(color) = computed.slot(PropertyId::Color).cloned() {
        for (index, property) in &layout.current_color {
            if !property.is_inherited() || parent.is_none() {
                computed.set_at(*index, color.clone());
            }
        }
    }
    if options.reference_inline_progression_dimension.is_some()
        || options.reference_block_progression_dimension.is_some()
    {
        for (index, property) in &layout.relative {
            if !property.is_inherited() || parent.is_none() {
                let key = PropertyKey::whole(*property);
                let context = node.context(&computed, font_size, key, key);
                let value = initial_value_in(*property, &context);
                computed.set_at(*index, Slot::Shared(Arc::new(value)));
            }
        }
    }
    if specified.any_of(&BOX_PROPERTIES) {
        // §7.8.9 has `medium`, which no style of `none` has set to zero yet.
        for (width, _) in BORDER_WIDTH_AND_STYLE {
            if computed.slot(width).is_some() {
                computed.set_slot(width, Slot::Static(medium_border(width)));
            }
        }
    }

    let mut repeated = Repeated::default();
    let mut rest = specified.values.as_slice();
    while let Some(first) = rest.first() {
        let property = first.key.id;
        let count = rest.iter().take_while(|value| value.key.id == property);
        let count = count.count();
        rest = &rest[count..];
        let is_done = matches!(
            property,
            PropertyId::FontSize
                | PropertyId::Color
                | PropertyId::WritingMode
                | PropertyId::AlignmentAdjust
        );
        let applies = computed.slot(property).is_some()
            || property == PropertyId::TextDecoration
                && options.extensions.text_decoration_everywhere;
        if applies && !is_done {
            let value = match repeated.find(first, count) {
                Some(value) => value,
                None => {
                    let value = compute_one(&node, &computed, font_size, property)?;
                    repeated.remember(first, count, &value);
                    value
                }
            };
            computed.set_slot(property, value);
        }
    }

    apply_box_model(
        scope,
        element,
        writing_mode,
        specified,
        &mut computed,
        &mut node.warnings.borrow_mut(),
    );
    // Its percentages refer to a line height or to the height of a graphic.
    if !specified.of(PropertyId::AlignmentAdjust).is_empty()
        && computed.slot(PropertyId::AlignmentAdjust).is_some()
    {
        let value = compute_one(&node, &computed, font_size, PropertyId::AlignmentAdjust)?;
        computed.set_slot(PropertyId::AlignmentAdjust, value);
    }
    apply_trait_mappings(scope, element, writing_mode, specified, &mut computed);
    Ok((computed, node.warnings.take()))
}

/// The last few values that came out of a shorthand for the edges of a box:
/// `border="1pt solid red"` has three values for twelve properties.
#[derive(Default)]
struct Repeated<'a> {
    values: [Option<(&'a str, PropertyKey, Slot)>; 4],
    next: usize,
}

impl<'a> Repeated<'a> {
    /// The text of a part of a shorthand that means the same for every edge.
    /// It does not refer to the property it is the value of.
    fn text(specification: &Specification<'a>, count: usize) -> Option<&'a str> {
        let is_for_edges = matches!(
            specification.written.id,
            PropertyId::Border
                | PropertyId::BorderColor
                | PropertyId::BorderStyle
                | PropertyId::BorderWidth
                | PropertyId::Margin
                | PropertyId::Padding
        );
        match specification.raw {
            Cow::Borrowed(raw)
                if is_for_edges && count == 1 && !raw.contains('(') && raw != "inherit" =>
            {
                Some(raw)
            }
            _ => None,
        }
    }

    fn find(&self, specification: &Specification<'a>, count: usize) -> Option<Slot> {
        let raw = Self::text(specification, count)?;
        let mut values = self.values.iter().flatten();
        // The same part of the same attribute, not only the same text.
        let found = values.find(|(text, written, _)| {
            core::ptr::eq(*text, raw) && *written == specification.written
        })?;
        Some(found.2.clone())
    }

    fn remember(&mut self, specification: &Specification<'a>, count: usize, value: &Slot) {
        if let Some(raw) = Self::text(specification, count) {
            self.values[self.next] = Some((raw, specification.written, value.clone()));
            self.next = (self.next + 1) % self.values.len();
        }
    }
}

/// The width of a border that has a style.
fn medium_border(width: PropertyId) -> &'static Value {
    static WIDTHS: LazyLock<[Value; 2]> = LazyLock::new(|| {
        let length = border_width_keyword("medium").unwrap_or(Length::ZERO);
        [
            Value::Length(length),
            Value::LengthConditional(LengthConditional::new(Measure::Length(length))),
        ]
    });
    &WIDTHS[usize::from(width.compound() == Compound::LengthConditional)]
}

impl NodeContext<'_> {
    fn context<'a>(
        &'a self,
        computed: &'a ResolvedProperties,
        font_size: f64,
        key: PropertyKey,
        written: PropertyKey,
    ) -> Context<'a> {
        Context {
            scope: self.scope,
            element: self.element,
            options: self.options,
            computed,
            font_size,
            parent_font_size: self.parent_font_size,
            property: key.id,
            component: key.component,
            written,
            warnings: &self.warnings,
        }
    }
}

/// `larger`, `smaller` and the `<absolute-size>` keywords of §7.9.4.
fn normalize_font_size(value: Value, parent_font_size: f64, medium: Length) -> Value {
    match value.as_keyword() {
        Some("larger") => Value::Length(Length::from_points(parent_font_size * 1.2)),
        Some("smaller") => Value::Length(Length::from_points(parent_font_size / 1.2)),
        Some(keyword) => match absolute_font_size(keyword, medium) {
            Some(length) => Value::Length(length),
            None => value,
        },
        None => value,
    }
}

/// `bolder` and `lighter` as steps from the parent's weight.
///
/// §7.9.9 asks for the next weight the *font* has, which refinement cannot
/// know. The steps are those of the table in CSS Fonts, which stands for a
/// family with a thin, a regular, a bold and a heavy face.
fn relative_font_weight(value: Value, context: &Context<'_>) -> Value {
    let bolder = match value.as_keyword() {
        Some("bolder") => true,
        Some("lighter") => false,
        _ => return value,
    };
    let parent = context.parent_value(PropertyId::FontWeight);
    let weight = match parent.as_keyword() {
        Some("bold") => 700,
        _ => parent.as_integer().unwrap_or(400),
    };
    Value::Integer(match (bolder, weight) {
        (true, ..350) => 400,
        (true, 350..550) => 700,
        (true, _) => 900,
        (false, ..550) => 100,
        (false, 550..750) => 400,
        (false, _) => 700,
    })
}

/// `wider` and `narrower`, §7.9.5: the next expanded or condensed value after
/// the inherited one, and no further than the last of them.
fn relative_font_stretch(value: Value, context: &Context<'_>) -> Value {
    const STRETCHES: [&str; 9] = [
        "ultra-condensed",
        "extra-condensed",
        "condensed",
        "semi-condensed",
        "normal",
        "semi-expanded",
        "expanded",
        "extra-expanded",
        "ultra-expanded",
    ];
    let wider = match value.as_keyword() {
        Some("wider") => true,
        Some("narrower") => false,
        _ => return value,
    };
    let parent = context.parent_value(PropertyId::FontStretch);
    let position = STRETCHES
        .iter()
        .position(|stretch| parent.is_keyword(stretch))
        .unwrap_or(4);
    let position = if wider {
        (position + 1).min(STRETCHES.len() - 1)
    } else {
        position.saturating_sub(1)
    };
    Value::keyword(STRETCHES[position])
}

/// Computes one property for which something is specified, against the partially
/// refined `computed` set.
fn compute_one(
    node: &NodeContext<'_>,
    computed: &ResolvedProperties,
    font_size: f64,
    property: PropertyId,
) -> core::result::Result<Slot, Failure> {
    let parse = |specification: &Specification<'_>| {
        let written = specification.written;
        let context = node.context(computed, font_size, specification.key, written);
        parse_specified(specification.key, &specification.raw, &context)
            .map_err(|error| Failure { written, error })
    };
    let specified = node.specified.of(property);
    let (whole, components) = match specified.split_first() {
        Some((whole, components)) if whole.key.component.is_none() => (Some(whole), components),
        _ => (None, specified),
    };
    let written = specified.first().map(|first| first.written);
    let written = written.unwrap_or(PropertyKey::whole(property));
    let context = node.context(computed, font_size, PropertyKey::whole(property), written);

    let mut value = match whole {
        Some(whole) => match parse(whole)? {
            Specified::Inherit => {
                let parent = node.scope.parent();
                if components.is_empty()
                    && let Some(slot) = parent.and_then(|parent| parent.slot(property))
                {
                    return Ok(slot.clone());
                }
                context.parent_value(property)
            }
            Specified::Value(value) => value,
        },
        None => computed.value(property).clone(),
    };

    // Complete-form component specifications override the short form (§5.11).
    let compound = property.compound();
    if !components.is_empty() && compound != Compound::None {
        value = ensure_compound(value, property, font_size);
        for specification in components {
            let Some(component) = specification.key.component else {
                continue;
            };
            let part = match parse(specification)? {
                Specified::Inherit => {
                    let parent = context.parent_value(property);
                    context.part(specification.key, parent, node.parent_font_size)
                }
                Specified::Value(part) => part,
            };
            set_component(&mut value, compound, component, &part);
        }
        value = match value {
            Value::Space(space) => Value::Space(space.normalized()),
            Value::LengthRange(range) => Value::LengthRange(range.normalized()),
            other => other,
        };
    }
    match property {
        PropertyId::FontSize => {
            let medium = node.options.initial_font_size;
            value = normalize_font_size(value, node.parent_font_size, medium);
            // A size that grows from object to object ends at the largest one.
            let key = PropertyKey::whole(property);
            constrain(key, &mut value).map_err(|message| Failure {
                written,
                error: FoError::invalid_value(
                    property.name(),
                    whole.map_or("", |whole| whole.raw.trim()),
                    message,
                ),
            })?;
        }
        PropertyId::FontWeight => value = relative_font_weight(value, &context),
        PropertyId::FontStretch => value = relative_font_stretch(value, &context),
        _ => {}
    }
    Ok(Slot::Shared(Arc::new(value)))
}

/// Turns a scalar value into the compound datatype so that a `.component`
/// specification has something to write into.
pub(crate) fn ensure_compound(value: Value, property: PropertyId, font_size: f64) -> Value {
    let compound = property.compound();
    let measure = value.as_measure();
    match (compound, &value) {
        (Compound::Space, Value::Space(_))
        | (Compound::Keep, Value::Keep(_))
        | (Compound::LengthRange, Value::LengthRange(_))
        | (Compound::LengthConditional, Value::LengthConditional(_))
        | (Compound::LengthBpIp, Value::LengthBpIp(_))
        | (Compound::None, _) => value,
        (Compound::Space, _) if property == PropertyId::LineHeight => {
            // A number, or `normal`, for which §7.16.4 suggests 1.0 to 1.2.
            let factor = value.as_number().unwrap_or(NORMAL_LINE_HEIGHT);
            let bound = Length::MAX.points();
            let points = (factor * font_size).clamp(-bound, bound);
            let measure = measure.unwrap_or(Measure::Length(Length::from_points(points)));
            Value::Space(Space::line_height(measure))
        }
        (Compound::Space, _) => Value::Space(measure.map_or_else(Space::zero, Space::uniform)),
        (Compound::Keep, _) => Value::Keep(Keep::default()),
        (Compound::LengthRange, _) => {
            Value::LengthRange(measure.map_or_else(LengthRange::auto, LengthRange::uniform))
        }
        (Compound::LengthConditional, _) => {
            Value::LengthConditional(LengthConditional::new(measure.unwrap_or(Measure::ZERO)))
        }
        (Compound::LengthBpIp, _) => {
            Value::LengthBpIp(LengthBpIp::uniform(measure.unwrap_or(Measure::ZERO)))
        }
    }
}

/// What `line-height="normal"` is taken for where a length has to be made of it.
const NORMAL_LINE_HEIGHT: f64 = 1.2;
