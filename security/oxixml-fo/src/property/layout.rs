//! What refinement can work out about a formatting object before it has seen
//! one: the properties it has, where they are stored and their initial values.

use std::sync::LazyLock;

use crate::fo::FoElement;
use crate::property::corresponding::FAMILIES;
use crate::property::datatype::{Length, LengthConditional, Measure};
use crate::property::id::{PROPERTY_COUNT, PropertyId};
use crate::property::parse::{has_relative_initial, initial_value};
use crate::property::spec::Compound;
use crate::property::value::Value;
use crate::tree::{ResolvedProperties, Slot};

/// A set of properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PropertySet([u64; PROPERTY_COUNT.div_ceil(64)]);

impl PropertySet {
    pub(crate) const EMPTY: Self = Self([0; PROPERTY_COUNT.div_ceil(64)]);

    pub(crate) const fn insert(&mut self, id: PropertyId) {
        let index = id as usize;
        self.0[index / 64] |= 1 << (index % 64);
    }

    pub(crate) const fn contains(&self, id: PropertyId) -> bool {
        let index = id as usize;
        self.0[index / 64] >> (index % 64) & 1 != 0
    }

    pub(crate) fn intersects(&self, other: &Self) -> bool {
        self.0.iter().zip(&other.0).any(|(a, b)| a & b != 0)
    }

    pub(crate) fn union(mut self, other: &Self) -> Self {
        for (word, more) in self.0.iter_mut().zip(&other.0) {
            *word |= more;
        }
        self
    }
}

impl FromIterator<PropertyId> for PropertySet {
    fn from_iter<I: IntoIterator<Item = PropertyId>>(properties: I) -> Self {
        let mut set = Self::EMPTY;
        for id in properties {
            set.insert(id);
        }
        set
    }
}

/// The width of an edge of the border and the style that decides about it.
pub(crate) const BORDER_WIDTH_AND_STYLE: [(PropertyId, PropertyId); 8] = [
    (PropertyId::BorderBeforeWidth, PropertyId::BorderBeforeStyle),
    (PropertyId::BorderAfterWidth, PropertyId::BorderAfterStyle),
    (PropertyId::BorderStartWidth, PropertyId::BorderStartStyle),
    (PropertyId::BorderEndWidth, PropertyId::BorderEndStyle),
    (PropertyId::BorderTopWidth, PropertyId::BorderTopStyle),
    (PropertyId::BorderBottomWidth, PropertyId::BorderBottomStyle),
    (PropertyId::BorderLeftWidth, PropertyId::BorderLeftStyle),
    (PropertyId::BorderRightWidth, PropertyId::BorderRightStyle),
];

/// The properties of which one can change another (§5.3): borders, padding,
/// margins, spaces and indents. If none is specified, the initial values and
/// the inherited indents already agree with each other.
pub(crate) static BOX_PROPERTIES: LazyLock<PropertySet> = LazyLock::new(|| {
    let families = FAMILIES
        .iter()
        .flat_map(|family| family.relative.iter().chain(&family.absolute));
    families
        .copied()
        .chain(
            BORDER_WIDTH_AND_STYLE
                .iter()
                .flat_map(|(width, style)| [*width, *style]),
        )
        .chain([PropertyId::StartIndent, PropertyId::EndIndent])
        .collect()
});

/// A border width of zero, for an edge without a style (§5.1.2).
pub(crate) fn no_border(width: PropertyId) -> &'static Value {
    static LENGTH: Value = Value::Length(Length::ZERO);
    static CONDITIONAL: LazyLock<Value> =
        LazyLock::new(|| Value::LengthConditional(LengthConditional::new(Measure::ZERO)));
    if width.compound() == Compound::LengthConditional {
        &CONDITIONAL
    } else {
        &LENGTH
    }
}

/// Marks a property that an object does not have in [`Layout::index`].
const NONE: u16 = u16::MAX;

/// The properties of one kind of formatting object, shorthands left out.
#[derive(Debug)]
pub(crate) struct Layout {
    /// Where each property is among the entries.
    index: [u16; PROPERTY_COUNT],
    /// The refined properties of an object without a parent on which nothing is
    /// specified, sorted.
    ///
    /// Two groups are approximate: see [`Layout::current_color`] and
    /// [`Layout::relative`].
    initial: Vec<(PropertyId, Slot)>,
    /// The inherited properties among them.
    pub(crate) inherited: Vec<(usize, PropertyId)>,
    /// The properties whose initial value is that of `color`.
    pub(crate) current_color: Vec<(usize, PropertyId)>,
    /// The properties whose initial value is a percentage.
    pub(crate) relative: Vec<(usize, PropertyId)>,
}

impl Layout {
    /// The layout of `element`.
    pub(crate) fn of(element: FoElement) -> &'static Self {
        static LAYOUTS: LazyLock<Vec<Layout>> = LazyLock::new(|| {
            let all = FoElement::all().iter();
            all.map(|element| Layout::new(*element)).collect()
        });
        &LAYOUTS[element as usize]
    }

    fn new(element: FoElement) -> Self {
        let properties = element.applicable_properties().iter().copied();
        let mut layout = Self {
            index: [NONE; PROPERTY_COUNT],
            initial: Vec::new(),
            inherited: Vec::new(),
            current_color: Vec::new(),
            relative: Vec::new(),
        };
        for id in properties.filter(|id| !id.is_shorthand()) {
            let index = layout.initial.len();
            // There are fewer properties than `NONE`.
            layout.index[id as usize] = index as u16;
            layout
                .initial
                .push((id, Slot::Static(initial(id, element))));
            if id.is_inherited() {
                layout.inherited.push((index, id));
            }
            if id.spec().initial == "#current-color" {
                layout.current_color.push((index, id));
            }
            if has_relative_initial(id) {
                layout.relative.push((index, id));
            }
        }
        layout
    }

    /// The position of a property among the entries.
    pub(crate) fn position(&self, id: PropertyId) -> Option<usize> {
        match self.index[id as usize] {
            NONE => None,
            index => Some(usize::from(index)),
        }
    }

    /// A copy of the initial values.
    pub(crate) fn initial(&'static self) -> ResolvedProperties {
        ResolvedProperties::with_layout(self, self.initial.clone())
    }
}

/// The computed value of a property that has its initial value.
fn initial(id: PropertyId, element: FoElement) -> &'static Value {
    static PRECEDENCES: [Value; 7] = [
        Value::Integer(0),
        Value::Integer(1),
        Value::Integer(2),
        Value::Integer(3),
        Value::Integer(4),
        Value::Integer(5),
        Value::Integer(6),
    ];
    if BORDER_WIDTH_AND_STYLE.iter().any(|(width, _)| *width == id) {
        // The initial style is `none`.
        return no_border(id);
    }
    match id.spec().initial {
        "#fo-precedence" => match element {
            FoElement::Table => &PRECEDENCES[6],
            FoElement::TableCell => &PRECEDENCES[5],
            FoElement::TableColumn => &PRECEDENCES[4],
            FoElement::TableRow => &PRECEDENCES[3],
            FoElement::TableBody => &PRECEDENCES[2],
            FoElement::TableHeader => &PRECEDENCES[1],
            _ => &PRECEDENCES[0],
        },
        _ => initial_value(id),
    }
}
