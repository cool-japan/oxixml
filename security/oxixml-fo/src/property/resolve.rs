//! Property refinement: turning specified values into computed ones.
//!
//! This module implements [XSL 1.1 §5](https://www.w3.org/TR/xsl11/#prrefine)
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
//! yields [`Value::Absent`] when no reference inline-progression-dimension is
//! known, and `system-font()` yields [`Value::Absent`] because font metrics
//! live in the renderer.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use crate::error::{FoError, Result};
use crate::fo::FoElement;
use crate::property::corresponding::{FAMILIES, WritingMode, end_indent_terms, start_indent_terms};
use crate::property::datatype::{
    Color, Conditionality, Length, LengthConditional, LengthRange, Linear, Measure, Space,
};
use crate::property::expr::EvalContext;
use crate::property::id::PropertyId;
use crate::property::key::PropertyKey;
use crate::property::parse::{
    Specified, absolute_font_size, border_width_keyword, initial_value, parse_specified,
    set_component,
};
use crate::property::scope::StyleScope;
use crate::property::shorthand::{expand, precedence};
use crate::property::spec::{Compound, PercentBase};
use crate::property::tree_scope::TreeScope;
use crate::property::value::Value;
use crate::tree::{FoTree, ResolvedProperties};

/// Knobs for property refinement.
///
/// The defaults describe a document whose geometry is not yet known: no
/// reference area dimensions, `px` treated as `pt`, and the initial `font-size`
/// of `medium` taken as 12pt.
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
}

impl Default for RefineOptions {
    fn default() -> Self {
        Self {
            pixels_per_inch: 72.0,
            initial_font_size: Length::from_points(12.0),
            reference_inline_progression_dimension: None,
            reference_block_progression_dimension: None,
            validate_applicability: true,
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
struct Specification {
    raw: String,
    written: PropertyKey,
}

/// The specified property text of one formatting object, after shorthand
/// expansion.
struct SpecifiedSet {
    values: BTreeMap<PropertyKey, Specification>,
    direct: BTreeSet<PropertyId>,
    via_shorthand: BTreeSet<PropertyId>,
}

impl SpecifiedSet {
    /// Collects `specified`, leaving out the attributes in `ignored`.
    fn collect(
        specified: &[(PropertyKey, String)],
        ignored: &[PropertyKey],
    ) -> core::result::Result<Self, Failure> {
        let mut set = Self {
            values: BTreeMap::new(),
            direct: BTreeSet::new(),
            via_shorthand: BTreeSet::new(),
        };
        let mut ordered: Vec<&(PropertyKey, String)> = specified
            .iter()
            .filter(|(key, _)| !ignored.contains(key))
            .collect();
        ordered.sort_by_key(|(key, _)| precedence(key.id));
        for (key, raw) in ordered {
            let written = *key;
            if key.id.is_shorthand() {
                let expansion = expand(key.id, raw).map_err(|error| Failure { written, error })?;
                for (target, raw) in expansion {
                    set.via_shorthand.insert(target.id);
                    set.values.insert(target, Specification { raw, written });
                }
            } else {
                set.direct.insert(key.id);
                let raw = raw.clone();
                set.values.insert(*key, Specification { raw, written });
            }
        }
        Ok(set)
    }

    fn get(&self, key: PropertyKey) -> Option<&Specification> {
        self.values.get(&key)
    }

    fn components(&self, id: PropertyId) -> impl Iterator<Item = (&'static str, &Specification)> {
        self.values.iter().filter_map(move |(key, value)| {
            if key.id == id {
                key.component.map(|component| (component, value))
            } else {
                None
            }
        })
    }
}

/// The property context an expression is evaluated in.
struct Context<'a> {
    scope: &'a dyn StyleScope,
    options: &'a RefineOptions,
    computed: &'a ResolvedProperties,
    font_size: f64,
    parent_font_size: f64,
    property: PropertyId,
    warnings: &'a RefCell<Vec<FoError>>,
}

impl Context<'_> {
    fn named(&self, property: Option<&str>) -> PropertyId {
        property
            .and_then(PropertyId::parse)
            .unwrap_or(self.property)
    }

    fn parent_value(&self, property: PropertyId) -> Value {
        self.scope
            .parent()
            .and_then(|parent| parent.get(property).cloned())
            .unwrap_or_else(|| self.initial(property))
    }

    /// The initial value a property value function falls back to.
    fn initial(&self, property: PropertyId) -> Value {
        match property.spec().initial {
            "#current-color" => current_color(self.computed),
            _ => initial_value(property, self),
        }
    }
}

impl EvalContext for Context<'_> {
    fn property_name(&self) -> &str {
        self.property.name()
    }

    fn font_size(&self) -> f64 {
        self.font_size
    }

    fn pixels_per_inch(&self) -> f64 {
        self.options.pixels_per_inch
    }

    fn percent_reference(&self) -> Option<Length> {
        if self.property == PropertyId::FontSize {
            return Some(Length::from_points(self.parent_font_size));
        }
        match self.property.spec().percent_base {
            PercentBase::FontSize => Some(Length::from_points(self.font_size)),
            PercentBase::LineHeight => self
                .computed
                .get(PropertyId::LineHeight)
                .and_then(Value::as_length)
                .or(Some(Length::from_points(self.font_size * 1.2))),
            PercentBase::InheritedValue => self.parent_value(self.property).as_length(),
            PercentBase::ContainingBlockWidth
            | PercentBase::InlineProgressionDimension
            | PercentBase::PaddingRectangle => self.options.reference_inline_progression_dimension,
            PercentBase::ContainingBlockHeight | PercentBase::BlockProgressionDimension => {
                self.options.reference_block_progression_dimension
            }
            _ => None,
        }
    }

    fn percent_base(&self) -> PercentBase {
        self.property.spec().percent_base
    }

    fn from_parent(&self, property: Option<&str>) -> Result<Value> {
        Ok(self.parent_value(self.named(property)))
    }

    fn inherited_property_value(&self, property: Option<&str>) -> Result<Value> {
        let id = self.named(property);
        if !id.is_inherited() {
            return Err(FoError::expression(
                self.property_name(),
                format!("`{}` is not an inherited property", id.name()),
            ));
        }
        Ok(self.parent_value(id))
    }

    fn from_nearest_specified_value(&self, property: Option<&str>) -> Result<Value> {
        let id = self.named(property);
        if let Some(value) = self.scope.nearest_specified(id) {
            return Ok(value.clone());
        }
        Ok(self.initial(id))
    }

    fn from_page_master_region(&self, property: Option<&str>) -> Result<Value> {
        let id = self.named(property);
        Ok(self
            .scope
            .region()
            .and_then(|region| region.get(id).cloned())
            .unwrap_or_else(|| self.initial(id)))
    }

    fn from_table_column(&self, property: Option<&str>) -> Result<Value> {
        let id = self.named(property);
        Ok(self
            .scope
            .table_column()
            .and_then(|column| column.get(id).cloned())
            .unwrap_or_else(|| self.initial(id)))
    }

    fn merge_property_values(&self, property: Option<&str>) -> Result<Value> {
        let id = self.named(property);
        Ok(self
            .scope
            .merged(id)
            .cloned()
            // §5.10.4: "If there is no such value, the computed value of the
            // parent fo:multi-properties is returned."
            .unwrap_or_else(|| self.parent_value(id)))
    }

    fn label_end(&self) -> Result<Value> {
        // §7.30.11:
        //   label-end() = width of the content-rectangle of the reference-area
        //                 - (provisional-distance-between-starts + start-indent
        //                    + start-intrusion-adjustment
        //                    - provisional-label-separation)
        //                 of the closest ancestor fo:list-block.
        let reference = match self.options.reference_inline_progression_dimension {
            Some(reference) => Linear::fixed(reference),
            // The width of the reference area is a layout result.
            None => Linear {
                length: Length::ZERO,
                percent: 100.0,
                base: PercentBase::InlineProgressionDimension,
            },
        };
        let distance = self.list_length(PropertyId::ProvisionalDistanceBetweenStarts);
        let separation = self.list_length(PropertyId::ProvisionalLabelSeparation);
        let start_indent = self.list_length(PropertyId::StartIndent);
        Ok(self.sum(&[
            (reference, 1.0),
            (distance, -1.0),
            (start_indent, -1.0),
            (separation, 1.0),
        ]))
    }

    fn body_start(&self) -> Result<Value> {
        // §7.30.12: body-start() = start-indent + start-intrusion-adjustment
        //                          + provisional-distance-between-starts
        //                          of the closest ancestor fo:list-block.
        let distance = self.list_length(PropertyId::ProvisionalDistanceBetweenStarts);
        let start_indent = self.list_length(PropertyId::StartIndent);
        Ok(self.sum(&[(start_indent, 1.0), (distance, 1.0)]))
    }

    fn system_font(&self, _font: &str, _property: Option<&str>) -> Result<Value> {
        // Font metrics belong to the renderer; see the module documentation.
        Ok(Value::Absent)
    }

    fn system_color(&self, name: &str) -> Result<Color> {
        Ok(Color::System(name.to_owned()))
    }
}

impl Context<'_> {
    /// A length taken from the closest ancestor `fo:list-block`, as the
    /// `label-end()` and `body-start()` formulae of §7.30.11–12 require.
    ///
    /// When there is no ancestral `fo:list-block`, those sections fall back to
    /// `inherited-property-value()` of the object the function is evaluated on.
    fn list_length(&self, property: PropertyId) -> Linear {
        let value = self
            .scope
            .list_block()
            .and_then(|list| list.get(property).cloned())
            .unwrap_or_else(|| self.parent_value(property));
        linear_of(property, &value).unwrap_or(Linear::fixed(Length::ZERO))
    }

    /// A sum of indents, which are all distances inside the reference area.
    fn sum(&self, terms: &[(Linear, f64)]) -> Value {
        let (value, warning) = sum(
            self.property,
            PercentBase::InlineProgressionDimension,
            terms,
        );
        self.warnings.borrow_mut().extend(warning);
        linear_value(value)
    }
}

/// Refines every formatting object of `tree` in document order.
///
/// An invalid specification ends refinement; a [`FoError::MixedPercentages`] is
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
        let mut on_error = |error| match error {
            FoError::MixedPercentages { .. } => {
                warnings.push(error);
                Ok(())
            }
            other => Err(other),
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
    specified: SpecifiedSet,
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
/// [`FoError::MixedPercentages`] is passed to `on_error` as well, but is a
/// warning about an approximated value rather than about an invalid
/// specification; no attribute is ignored because of it.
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
fn refine_accepted(
    element: FoElement,
    specified: &[(PropertyKey, String)],
    ignored: &[PropertyKey],
    scope: &dyn StyleScope,
    options: &RefineOptions,
) -> core::result::Result<(ResolvedProperties, Vec<FoError>), Failure> {
    let parent_font_size = scope
        .parent()
        .and_then(|parent| parent.get(PropertyId::FontSize))
        .and_then(Value::as_length)
        .unwrap_or(options.initial_font_size)
        .points();
    let node = NodeContext {
        scope,
        element,
        options,
        specified: SpecifiedSet::collect(specified, ignored)?,
        parent_font_size,
        warnings: RefCell::new(Vec::new()),
    };

    let mut computed = ResolvedProperties::with_capacity(
        element
            .applicable_properties()
            .iter()
            .filter(|property| !property.is_shorthand())
            .count(),
    );
    let mut font_size = parent_font_size;

    // §5.9.2: `font-size` is evaluated before every other property.
    let font_size_value = compute_one(&node, &computed, font_size, PropertyId::FontSize)?;
    let font_size_value =
        normalize_font_size(font_size_value, parent_font_size, options.initial_font_size);
    if let Some(length) = font_size_value.as_length() {
        font_size = length.points();
    }
    computed.set(PropertyId::FontSize, font_size_value);

    // `color` and `writing-mode` come next: the border colours take their
    // initial value from `color`, and the corresponding-property mapping needs
    // the writing mode.
    for early in [PropertyId::Color, PropertyId::WritingMode] {
        let value = compute_one(&node, &computed, font_size, early)?;
        computed.set(early, value);
    }

    let writing_mode = computed
        .get(PropertyId::WritingMode)
        .and_then(Value::as_keyword)
        .and_then(WritingMode::parse)
        .unwrap_or_default();

    for property in element.applicable_properties() {
        if property.is_shorthand()
            || matches!(
                *property,
                PropertyId::FontSize | PropertyId::Color | PropertyId::WritingMode
            )
        {
            continue;
        }
        let value = compute_one(&node, &computed, font_size, *property)?;
        computed.set(*property, value);
    }

    let specified = &node.specified;
    let mut warnings = node.warnings.take();

    // The border widths must be lengths before the corresponding pass runs:
    // the `start-indent` formula of §5.3.2 adds them.
    border_width_keywords(&mut computed);
    apply_corresponding(
        scope,
        element,
        writing_mode,
        specified,
        &mut computed,
        &mut warnings,
    );
    apply_trait_mappings(scope, element, writing_mode, specified, &mut computed);
    Ok((computed, warnings))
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

/// Computes one property against the partially refined `computed` set.
fn compute_one(
    node: &NodeContext<'_>,
    computed: &ResolvedProperties,
    font_size: f64,
    property: PropertyId,
) -> core::result::Result<Value, Failure> {
    let NodeContext {
        scope,
        element,
        options,
        specified,
        parent_font_size,
        warnings,
    } = node;
    let context = Context {
        scope: *scope,
        options,
        computed,
        font_size,
        parent_font_size: *parent_font_size,
        property,
        warnings,
    };
    let parse = |key: PropertyKey, specification: &Specification| {
        parse_specified(key, &specification.raw, &context).map_err(|error| Failure {
            written: specification.written,
            error,
        })
    };
    let key = PropertyKey::whole(property);
    let mut value = match specified.get(key) {
        Some(specification) => match parse(key, specification)? {
            Specified::Inherit => context.parent_value(property),
            Specified::Value(value) => value,
        },
        None => {
            if property.is_inherited() && scope.parent().is_some() {
                context.parent_value(property)
            } else {
                initial_for(property, *element, &context)
            }
        }
    };

    // Complete-form component specifications override the short form (§5.11).
    let compound = property.compound();
    if compound != Compound::None {
        let mut has_components = false;
        for (component, specification) in specified.components(property) {
            if !has_components {
                value = ensure_compound(value, compound);
                has_components = true;
            }
            let component_key =
                PropertyKey::component(property, component).unwrap_or(PropertyKey::whole(property));
            if let Specified::Value(component_value) = parse(component_key, specification)? {
                set_component(&mut value, compound, component, &component_value);
            }
        }
        if has_components {
            value = match value {
                Value::Space(space) => Value::Space(space.normalized()),
                Value::LengthRange(range) => Value::LengthRange(range.normalized()),
                other => other,
            };
        }
    }
    if property == PropertyId::FontWeight {
        value = relative_font_weight(value, &context);
    }
    Ok(value)
}

/// The initial value of the border colours, §7.8: the value of `color`.
fn current_color(computed: &ResolvedProperties) -> Value {
    computed
        .get(PropertyId::Color)
        .cloned()
        .unwrap_or(Value::Color(Color::BLACK))
}

/// Resolves the initial-value markers of the property table.
fn initial_for(property: PropertyId, element: FoElement, context: &Context<'_>) -> Value {
    match property.spec().initial {
        "#current-color" => current_color(context.computed),
        "#fo-precedence" => Value::Integer(match element {
            FoElement::Table => 6,
            FoElement::TableCell => 5,
            FoElement::TableColumn => 4,
            FoElement::TableRow => 3,
            FoElement::TableBody => 2,
            FoElement::TableHeader => 1,
            _ => 0,
        }),
        // §5.4.2: the initial `column-number` is derived from the position of
        // the object, which `apply_trait_mappings` fills in.
        "#column-number" => Value::Absent,
        _ => initial_value(property, context),
    }
}

/// Turns a scalar value into the compound datatype so that a `.component`
/// specification has something to write into.
fn ensure_compound(value: Value, compound: Compound) -> Value {
    match (compound, &value) {
        (Compound::Space, Value::Space(_))
        | (Compound::Keep, Value::Keep(_))
        | (Compound::LengthRange, Value::LengthRange(_))
        | (Compound::LengthConditional, Value::LengthConditional(_))
        | (Compound::LengthBpIp, Value::LengthBpIp(_)) => value,
        (Compound::Space, _) => {
            Value::Space(value.as_measure().map_or_else(Space::zero, Space::uniform))
        }
        (Compound::Keep, _) => Value::Keep(crate::property::datatype::Keep::default()),
        (Compound::LengthRange, _) => Value::LengthRange(
            value
                .as_measure()
                .map_or_else(LengthRange::auto, LengthRange::uniform),
        ),
        (Compound::LengthConditional, _) => Value::LengthConditional(LengthConditional::new(
            value.as_measure().unwrap_or(Measure::ZERO),
        )),
        (Compound::LengthBpIp, _) => {
            Value::LengthBpIp(crate::property::datatype::LengthBpIp::uniform(
                value.as_measure().unwrap_or(Measure::ZERO),
            ))
        }
        (Compound::None, _) => value,
    }
}

// -------------------------------------------------------- corresponding pass

fn measure_of(value: &Value) -> Option<Measure> {
    match value {
        Value::LengthConditional(conditional) => Some(conditional.length),
        Value::Space(space) => Some(space.optimum),
        Value::LengthRange(range) => Some(range.optimum),
        other => other.as_measure(),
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
fn conditionality_only(specified: &SpecifiedSet, property: PropertyId) -> bool {
    specified.get(PropertyKey::whole(property)).is_none()
        && specified
            .components(property)
            .all(|(component, _)| component == "conditionality")
        && specified.components(property).next().is_some()
}

fn apply_corresponding(
    scope: &dyn StyleScope,
    element: FoElement,
    mode: WritingMode,
    specified: &SpecifiedSet,
    computed: &mut ResolvedProperties,
    warnings: &mut Vec<FoError>,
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
            let absolute_direct = specified.direct.contains(&absolute);
            let relative_direct = specified.direct.contains(&relative);
            let absolute_shorthand = specified.via_shorthand.contains(&absolute);
            if absolute_direct {
                // §5.11: "the latter is used in determining all the components
                // of the former", so a component written on the relative
                // property has no effect here.
                if let Some(value) = computed.get(absolute).cloned() {
                    computed.set(
                        relative,
                        convert_for(relative, absolute, &value, from_margin),
                    );
                }
            } else if absolute_shorthand && conditionality_only(specified, relative) {
                // `border="1pt solid"` with `border-before-width.conditionality`:
                // the component refines the edge the shorthand describes. Taking
                // the rest of the relative property from its initial value, as
                // for a property written in full, would discard the shorthand.
                let conditionality = computed.get(relative).and_then(conditionality_of);
                if let Some(value) = computed.get(absolute).cloned() {
                    let mut value = convert_for(relative, absolute, &value, from_margin);
                    set_conditionality(&mut value, conditionality);
                    computed.set(relative, value);
                }
            } else if relative_direct {
                if let Some(value) = computed.get(relative).cloned() {
                    computed.set(absolute, convert_for(absolute, relative, &value, false));
                }
            } else if absolute_shorthand {
                if let Some(value) = computed.get(absolute).cloned() {
                    computed.set(
                        relative,
                        convert_for(relative, absolute, &value, from_margin),
                    );
                }
            }
        }
    }

    // Only now: a style may have arrived from the other spelling.
    zero_unstyled_borders(computed);
    apply_indents(scope, element, mode, specified, computed, warnings);
    apply_dimensions(mode, specified, computed);
}

/// The value of a length-like property as a sum that names its percentage base.
fn linear_of(property: PropertyId, value: &Value) -> Option<Linear> {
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
fn sum(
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
    let value = Linear {
        length,
        percent,
        base,
    };
    (value, warning)
}

fn linear_value(linear: Linear) -> Value {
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
    specified: &SpecifiedSet,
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
        let direct = specified.direct.contains(&terms.margin);
        let shorthand = specified.via_shorthand.contains(&terms.margin);
        let (target, (value, warning)) =
            if direct || (shorthand && !specified.direct.contains(&indent)) {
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
    specified: &SpecifiedSet,
    computed: &mut ResolvedProperties,
) {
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
            .any(|property| specified.direct.contains(property));
        if !any_specified || computed.get(target).is_none() {
            continue;
        }
        let mut range = if specified.direct.contains(&size) {
            let measure = computed
                .get(size)
                .and_then(Value::as_measure)
                .unwrap_or(Measure::Auto);
            LengthRange::uniform(measure)
        } else {
            LengthRange::auto()
        };
        if specified.direct.contains(&minimum)
            && let Some(measure) = computed.get(minimum).and_then(Value::as_measure)
        {
            range.minimum = measure;
        }
        if specified.direct.contains(&maximum) {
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

const BORDER_WIDTH_AND_STYLE: [(PropertyId, PropertyId); 8] = [
    (PropertyId::BorderBeforeWidth, PropertyId::BorderBeforeStyle),
    (PropertyId::BorderAfterWidth, PropertyId::BorderAfterStyle),
    (PropertyId::BorderStartWidth, PropertyId::BorderStartStyle),
    (PropertyId::BorderEndWidth, PropertyId::BorderEndStyle),
    (PropertyId::BorderTopWidth, PropertyId::BorderTopStyle),
    (PropertyId::BorderBottomWidth, PropertyId::BorderBottomStyle),
    (PropertyId::BorderLeftWidth, PropertyId::BorderLeftStyle),
    (PropertyId::BorderRightWidth, PropertyId::BorderRightStyle),
];

/// §7.8.9: the border width keywords become lengths.
fn border_width_keywords(computed: &mut ResolvedProperties) {
    for (width, _) in BORDER_WIDTH_AND_STYLE {
        if let Some(keyword) = computed.get(width).and_then(Value::as_keyword)
            && let Some(length) = border_width_keyword(keyword)
        {
            let value = if width.compound() == Compound::LengthConditional {
                Value::LengthConditional(LengthConditional::new(Measure::Length(length)))
            } else {
                Value::Length(length)
            };
            computed.set(width, value);
        }
    }
}

/// §5.1.2: a border width whose style is `none` is zero.
fn zero_unstyled_borders(computed: &mut ResolvedProperties) {
    for (width, style) in BORDER_WIDTH_AND_STYLE {
        let none = matches!(
            computed.get(style).and_then(Value::as_keyword),
            Some("none" | "hidden")
        );
        if none && computed.get(width).is_some() {
            let zero = if width.compound() == Compound::LengthConditional {
                Value::LengthConditional(LengthConditional::new(Measure::ZERO))
            } else {
                Value::Length(Length::ZERO)
            };
            computed.set(width, zero);
        }
    }
}

fn apply_trait_mappings(
    scope: &dyn StyleScope,
    element: FoElement,
    mode: WritingMode,
    specified: &SpecifiedSet,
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
        computed.set(PropertyId::ZIndex, Value::Integer(own + parent));
    }

    // §5.4.2: the initial `column-number` follows from the object's position.
    if matches!(element, FoElement::TableColumn | FoElement::TableCell)
        && !specified.direct.contains(&PropertyId::ColumnNumber)
    {
        computed.set(
            PropertyId::ColumnNumber,
            Value::Integer(scope.implied_column_number()),
        );
    }
}
