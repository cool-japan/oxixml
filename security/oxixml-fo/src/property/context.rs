//! The surroundings of the expression in a property value, §5.9.1.

use std::cell::RefCell;

use crate::error::{FoError, Result};
use crate::fo::FoElement;
use crate::property::box_model::{linear_of, linear_value, sum};
use crate::property::corresponding::WritingMode;
use crate::property::datatype::{Color, Length, Linear};
use crate::property::expr::EvalContext;
use crate::property::extensions::Extensions;
use crate::property::id::PropertyId;
use crate::property::key::PropertyKey;
use crate::property::parse::{component_of, initial_value_in};
use crate::property::resolve::{RefineOptions, ensure_compound};
use crate::property::scope::StyleScope;
use crate::property::spec::PercentBase;
use crate::property::value::Value;
use crate::tree::ResolvedProperties;

/// The property context an expression is evaluated in.
#[derive(Clone, Copy)]
pub(crate) struct Context<'a> {
    pub(crate) scope: &'a dyn StyleScope,
    pub(crate) element: FoElement,
    pub(crate) options: &'a RefineOptions,
    /// The properties of the object as far as they have been computed. The
    /// others have their inherited or initial values.
    pub(crate) computed: &'a ResolvedProperties,
    pub(crate) font_size: f64,
    pub(crate) parent_font_size: f64,
    /// The property whose value is evaluated.
    pub(crate) property: PropertyId,
    /// The component of it, if that is specified on its own.
    pub(crate) component: Option<&'static str>,
    /// The attribute that the value comes from.
    pub(crate) written: PropertyKey,
    pub(crate) warnings: &'a RefCell<Vec<FoError>>,
}

impl Context<'_> {
    /// What the argument of a property value function names, or without one the
    /// property that is being evaluated.
    fn named(&self, property: Option<&str>) -> Result<PropertyKey> {
        let Some(name) = property else {
            return Ok(PropertyKey {
                id: self.property,
                component: self.component,
            });
        };
        let fail = |message| Err(FoError::expression(self.property_name(), message));
        match PropertyKey::parse(name) {
            // §5.10.4: "It is an error if arguments matching a shorthand
            // property are used in any other way" than to expand it.
            Some(key) if key.id.is_shorthand() => {
                fail(format!("the shorthand `{name}` has no value of its own"))
            }
            Some(key) => Ok(key),
            None => fail(format!("`{name}` is not a property")),
        }
    }

    /// The value of `key`, given that of the whole property on an object with
    /// the font size `font_size`.
    pub(crate) fn part(&self, key: PropertyKey, value: Value, font_size: f64) -> Value {
        match key.component {
            Some(component) => {
                let value = ensure_compound(value, key.id, font_size);
                component_of(&value, component)
            }
            None => value,
        }
    }

    /// The value of `key` on `object`, or the initial one.
    fn value_on(&self, object: Option<&ResolvedProperties>, key: PropertyKey) -> Value {
        let value = object
            .and_then(|object| object.get(key.id).cloned())
            .unwrap_or_else(|| self.initial(key.id));
        let font_size = object
            .and_then(|object| object.get(PropertyId::FontSize)?.as_length())
            .unwrap_or(self.options.initial_font_size);
        self.part(key, value, font_size.points())
    }

    pub(crate) fn parent_value(&self, property: PropertyId) -> Value {
        self.scope
            .parent()
            .and_then(|parent| parent.get(property).cloned())
            .unwrap_or_else(|| self.initial(property))
    }

    /// The initial value a property value function falls back to.
    fn initial(&self, property: PropertyId) -> Value {
        if property == PropertyId::FontSize {
            // The computed value of `medium` is a length.
            return Value::Length(self.options.initial_font_size);
        }
        if property.spec().initial == "#current-color" {
            // §7.8: the border colours are that of `color`.
            let color = self.computed.get(PropertyId::Color).cloned();
            return color.unwrap_or(Value::Color(Color::BLACK));
        }
        let context = Self {
            property,
            component: None,
            ..*self
        };
        initial_value_in(property, &context)
    }

    /// The height of a graphic, if it does not depend on the layout: that of
    /// `height`, or of the dimension it corresponds to (§5.3.3).
    fn area_height(&self) -> Option<Length> {
        let height = self.computed.get(PropertyId::Height);
        if let Some(length) = height.and_then(Value::as_length) {
            return Some(length);
        }
        let mode = self.computed.value(PropertyId::WritingMode).as_keyword();
        let mode = mode.and_then(WritingMode::parse).unwrap_or_default();
        let dimension = if mode.block_progression_is_vertical() {
            PropertyId::BlockProgressionDimension
        } else {
            PropertyId::InlineProgressionDimension
        };
        let range = self.computed.get(dimension)?.as_length_range()?;
        let length = range.optimum.length()?;
        (range.minimum == range.optimum && range.maximum == range.optimum).then_some(length)
    }
}

/// The line height of an object with the font size `font_size`, unless it is
/// `normal` and thus up to the font.
pub(crate) fn line_height(properties: &ResolvedProperties, font_size: f64) -> Option<Length> {
    match properties.get(PropertyId::LineHeight)? {
        Value::Space(space) => space.optimum.length(),
        value => value
            .as_number()
            .map(|number| Length::from_points(number * font_size)),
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
        match self.percent_base() {
            PercentBase::FontSize => Some(Length::from_points(self.font_size)),
            // §7.14.3: "the computed line-height of the parent area".
            PercentBase::LineHeight if self.property == PropertyId::BaselineShift => {
                line_height(self.scope.parent()?, self.parent_font_size)
            }
            PercentBase::LineHeight => line_height(self.computed, self.font_size),
            PercentBase::AreaHeight => self.area_height(),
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
        // §7.14.1: "the "height" of the area" for graphics, "the "font-size""
        // for characters and "the "line-height"" for everything else.
        match (self.property, self.element) {
            (PropertyId::AlignmentAdjust, FoElement::Character) => PercentBase::FontSize,
            (
                PropertyId::AlignmentAdjust,
                FoElement::ExternalGraphic | FoElement::InstreamForeignObject,
            ) => PercentBase::AreaHeight,
            _ => self.property.spec().percent_base,
        }
    }

    fn allows_relative_lengths(&self) -> bool {
        // §7.30.3 and §7.30.6: "Relative lengths (i.e., percentage values and
        // lengths with units of "em") are not permitted".
        !matches!(
            self.property,
            PropertyId::ChangeBarOffset | PropertyId::ChangeBarWidth
        )
    }

    fn from_parent(&self, property: Option<&str>) -> Result<Value> {
        Ok(self.value_on(self.scope.parent(), self.named(property)?))
    }

    fn inherited_property_value(&self, property: Option<&str>) -> Result<Value> {
        let key = self.named(property)?;
        if !key.id.is_inherited() {
            return Err(FoError::expression(
                self.property_name(),
                format!("`{}` is not an inherited property", key.id.name()),
            ));
        }
        Ok(self.value_on(self.scope.parent(), key))
    }

    fn from_nearest_specified_value(&self, property: Option<&str>) -> Result<Value> {
        let key = self.named(property)?;
        let value = self.scope.nearest_specified(key.id).cloned();
        let value = value.unwrap_or_else(|| self.initial(key.id));
        let font_size = self
            .scope
            .specifying_ancestor(key.id)
            .and_then(|ancestor| ancestor.get(PropertyId::FontSize)?.as_length())
            .map_or(self.parent_font_size, Length::points);
        Ok(self.part(key, value, font_size))
    }

    fn from_page_master_region(&self, property: Option<&str>) -> Result<Value> {
        Ok(self.value_on(self.scope.region(), self.named(property)?))
    }

    fn from_table_column(&self, property: Option<&str>) -> Result<Value> {
        Ok(self.value_on(self.scope.table_column(), self.named(property)?))
    }

    fn merge_property_values(&self, property: Option<&str>) -> Result<Value> {
        let key = self.named(property)?;
        // §5.10.4: "If there is no such value, the computed value of the parent
        // fo:multi-properties is returned."
        let value = self.scope.merged(key.id).cloned();
        let value = value.unwrap_or_else(|| self.parent_value(key.id));
        Ok(self.part(key, value, self.parent_font_size))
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

    fn system_font(&self, font: &str, property: Option<&str>) -> Result<Value> {
        let property = self.named(property)?.id;
        let arguments = format!("{font}, {}", property.name());
        if let Some(value) = self.foreign_function("system-font", &arguments) {
            return value;
        }
        let warning = FoError::SystemFontUnavailable {
            property: self.written.to_string(),
            font: font.to_owned(),
        };
        // `font="caption"` asks for eight properties of the font.
        let mut warnings = self.warnings.borrow_mut();
        if !warnings.contains(&warning) {
            warnings.push(warning);
        }
        Ok(self.initial(property))
    }

    fn foreign_function(&self, name: &str, arguments: &str) -> Option<Result<Value>> {
        let value = self.scope.function(name, arguments, self.property)?;
        Some(value.map_err(|message| FoError::expression(self.property_name(), message)))
    }

    fn extensions(&self) -> Extensions {
        self.options.extensions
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
