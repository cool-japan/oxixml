//! Notations that XSL 1.1 does not have.

/// Extensions of XSL 1.1, each of which is off unless it is asked for in
/// [`RefineOptions::extensions`](crate::property::RefineOptions::extensions).
///
/// They come from CSS and from Apache FOP, for which many stylesheets were
/// written.
///
/// ```
/// use oxixml_fo::property::{Extensions, RefineOptions};
///
/// let mut options = RefineOptions::default();
/// assert!(!options.extensions.calc);
/// options.extensions.calc = true;
/// options.extensions = Extensions::all();
/// assert!(options.extensions.unit_ex);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Extensions {
    /// Further notations of colours: names in capital letters, an alpha value
    /// in `#rgba`, `#rrggbbaa`, `rgba()` and as the fourth argument of `rgb()`,
    /// and the function `fop-rgb-icc()` of Apache FOP.
    ///
    /// `fop-rgb-icc(red, green, blue, name, uri, …)` differs from `rgb-icc()`
    /// in the range of the first three arguments, which is 0 to 1 or a
    /// percentage, and in the URI of the colour profile. The URI may be left
    /// empty; it is not part of the computed value.
    pub color_notations: bool,
    /// The unit `ex`, taken as half an `em`. CSS 2 §4.3.2 suggests this value
    /// where the height of an x is not known, and refinement has no fonts.
    pub unit_ex: bool,
    /// The function `calc()` of CSS, in which a slash is a division.
    pub calc: bool,
    /// `text-decoration` applies to every formatting object, as in Apache FOP,
    /// and not only to the ones that XSL 1.1 lists. Those leave out `fo:block`
    /// and `fo:wrapper`.
    pub text_decoration_everywhere: bool,
    /// `xml:lang` sets the property `script` too: to the script subtag of the
    /// language tag, `Hant` in `zh-Hant-TW`, or to `auto` if it has none.
    /// According to XSL 1.1 §7.31.24 it sets `language` and `country` only.
    pub script_from_xml_lang: bool,
}

impl Extensions {
    /// Every extension.
    #[must_use]
    pub const fn all() -> Self {
        Self {
            color_notations: true,
            unit_ex: true,
            calc: true,
            text_decoration_everywhere: true,
            script_from_xml_lang: true,
        }
    }
}
