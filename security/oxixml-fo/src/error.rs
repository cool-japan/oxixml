//! Errors reported while building and refining an XSL-FO tree.

use core::fmt;

use crate::fo::FoElement;
use crate::property::PercentBase;

/// Result alias for the fallible operations of this crate.
pub type Result<T> = core::result::Result<T, FoError>;

/// Position of an error inside the source document, as a byte offset.
///
/// It points at the first byte of the offending markup, or of the offending
/// character data, rather than at its end. An error in the grammar of the XML
/// declaration or of the document type declaration is placed inside it, where the
/// grammar is broken. The offset is one in the text as it was given: a leading
/// byte order mark counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SourcePosition {
    /// Byte offset from the beginning of the text the document was given as, a
    /// leading byte order mark included.
    pub offset: usize,
}

impl SourcePosition {
    /// Creates a position at `offset` bytes from the start of the document,
    /// counted as [`offset`](Self::offset) is.
    #[must_use]
    pub const fn new(offset: usize) -> Self {
        Self { offset }
    }
}

impl fmt::Display for SourcePosition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "byte {}", self.offset)
    }
}

/// An error raised while parsing, building or refining a formatting-object tree.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FoError {
    /// The underlying XML is not well-formed, or could not be decoded.
    Xml {
        /// Human-readable rendering of the [`oxixml_xml`] error.
        message: String,
        /// Where the markup or character data the reader failed on begins.
        position: SourcePosition,
    },
    /// An element in the XSL-FO namespace is not a formatting object defined by
    /// XSL 1.1.
    UnknownFormattingObject {
        /// The local name that was encountered.
        name: String,
        /// Where the element started.
        position: SourcePosition,
    },
    /// The document element is not `fo:root`.
    NotAnFoDocument {
        /// The expanded name of the document element, for diagnostics.
        found: String,
    },
    /// A formatting object appears where the content model of its parent does not
    /// allow it.
    InvalidChild {
        /// The parent formatting object.
        parent: FoElement,
        /// The rejected child.
        child: FoElement,
        /// Where the child started.
        position: SourcePosition,
    },
    /// Character data appears where the content model of the parent forbids it.
    InvalidText {
        /// The formatting object whose content model was violated.
        parent: FoElement,
        /// Where the text was found.
        position: SourcePosition,
    },
    /// A required child is missing, or a child occurs too often.
    ContentModel {
        /// The formatting object whose content model was violated.
        parent: FoElement,
        /// What the content model requires.
        expected: String,
        /// Where the parent element ended.
        position: SourcePosition,
    },
    /// A property was specified on a formatting object that it does not apply to.
    ///
    /// XSL 1.1 §7 lists, for every formatting object, the properties that apply
    /// to it; specifying any other property is an error.
    InapplicableProperty {
        /// The formatting object.
        fo: FoElement,
        /// The offending property name, including any `.component` suffix.
        property: String,
        /// Where the element started.
        position: SourcePosition,
    },
    /// An attribute in the XSL-FO namespace-less attribute space is not a known
    /// property name.
    UnknownProperty {
        /// The attribute name as written.
        property: String,
        /// Where the element started.
        position: SourcePosition,
    },
    /// A property value expression could not be tokenized or parsed.
    Expression {
        /// The property whose value failed to parse.
        property: String,
        /// What went wrong.
        message: String,
    },
    /// A property value is syntactically valid but not permitted for the
    /// property.
    InvalidPropertyValue {
        /// The property whose value was rejected.
        property: String,
        /// The value as written.
        value: String,
        /// Why it was rejected.
        message: String,
    },
    /// A compound property was given an unknown `.component` suffix.
    UnknownComponent {
        /// The compound property.
        property: String,
        /// The rejected component name.
        component: String,
    },
    /// A computed value adds up percentages of different reference values, for
    /// example a `margin-left` in percent of the containing block and an
    /// inherited `start-indent` in percent of the reference area.
    ///
    /// The specification allows this, but only layout can carry it out. It is
    /// therefore a warning: refinement goes on with a value in which all the
    /// percentages refer to `assumed`. It does not occur when
    /// [`RefineOptions`](crate::property::RefineOptions) supplies the reference
    /// values.
    MixedPercentages {
        /// The property whose value is approximated.
        property: String,
        /// The reference value all the percentages are taken to refer to.
        assumed: PercentBase,
    },
    /// A system font was asked for, with `font="caption"` for example, that
    /// nobody could describe.
    ///
    /// This is a warning as well: the font properties are set to their initial
    /// values. See [`StyleScope::function`](crate::property::StyleScope::function)
    /// for how a caller supplies system fonts.
    SystemFontUnavailable {
        /// The property as written, such as `font`.
        property: String,
        /// The name of the system font, such as `caption`.
        font: String,
    },
    /// A region of a page was given a border or a padding.
    ///
    /// The specification says that "the values of the padding and border-width
    /// traits must be "0"" on all five regions (XSL 1.1 §6.4.14 to §6.4.18). They
    /// are, and this is a warning.
    RegionBorderOrPadding {
        /// The region, such as `fo:region-body`.
        region: FoElement,
        /// The property as written, such as `border`.
        property: String,
    },
}

impl fmt::Display for FoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Xml { message, position } => write!(f, "XML error at {position}: {message}"),
            Self::UnknownFormattingObject { name, position } => {
                write!(f, "unknown formatting object `fo:{name}` at {position}")
            }
            Self::NotAnFoDocument { found } => {
                write!(f, "document element is `{found}`, expected `fo:root`")
            }
            Self::InvalidChild {
                parent,
                child,
                position,
            } => write!(
                f,
                "`{}` is not allowed as a child of `{}` at {position}",
                child.qualified_name(),
                parent.qualified_name()
            ),
            Self::InvalidText { parent, position } => write!(
                f,
                "character data is not allowed in `{}` at {position}",
                parent.qualified_name()
            ),
            Self::ContentModel {
                parent,
                expected,
                position,
            } => write!(
                f,
                "content of `{}` at {position} does not match its content model: {expected}",
                parent.qualified_name()
            ),
            Self::InapplicableProperty {
                fo,
                property,
                position,
            } => write!(
                f,
                "the `{property}` property does not apply to `{}` at {position}",
                fo.qualified_name()
            ),
            Self::UnknownProperty { property, position } => {
                write!(f, "unknown property `{property}` at {position}")
            }
            Self::Expression { property, message } => {
                write!(f, "invalid expression for `{property}`: {message}")
            }
            Self::InvalidPropertyValue {
                property,
                value,
                message,
            } => write!(f, "invalid value `{value}` for `{property}`: {message}"),
            Self::UnknownComponent {
                property,
                component,
            } => write!(f, "`{property}` has no `.{component}` component"),
            Self::MixedPercentages { property, assumed } => write!(
                f,
                "`{property}` adds up percentages of different reference values; \
                 all of them are taken to refer to {assumed:?}"
            ),
            Self::SystemFontUnavailable { property, font } => write!(
                f,
                "the system font `{font}` of `{property}` is not available; \
                 initial values are used instead"
            ),
            Self::RegionBorderOrPadding { region, property } => write!(
                f,
                "`{property}` has no effect on `{}`: \
                 a region has neither border nor padding",
                region.qualified_name()
            ),
        }
    }
}

impl std::error::Error for FoError {}

impl FoError {
    /// Whether this is no more than a warning: refinement went on with a value
    /// that differs from what is written, and no attribute was left out because
    /// of it.
    #[must_use]
    pub const fn is_warning(&self) -> bool {
        matches!(
            self,
            Self::MixedPercentages { .. }
                | Self::SystemFontUnavailable { .. }
                | Self::RegionBorderOrPadding { .. }
        )
    }

    /// Builds an [`FoError::Xml`] from an [`oxixml_xml`] error and a reader offset.
    pub(crate) fn xml(error: &oxixml_xml::Error, offset: usize) -> Self {
        Self::Xml {
            message: error.to_string(),
            position: SourcePosition::new(offset),
        }
    }

    /// Builds an [`FoError::Expression`].
    pub(crate) fn expression(property: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Expression {
            property: property.into(),
            message: message.into(),
        }
    }

    /// Builds an [`FoError::InvalidPropertyValue`].
    pub(crate) fn invalid_value(
        property: impl Into<String>,
        value: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::InvalidPropertyValue {
            property: property.into(),
            value: value.into(),
            message: message.into(),
        }
    }
}
