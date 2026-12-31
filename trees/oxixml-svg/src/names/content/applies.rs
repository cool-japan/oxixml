//! [`attribute_applies`]: which elements each attribute is meaningful on,
//! from specification requirements catalog §2's per-attribute "Elements"
//! (core/conditional/geometry/filter/animation groups) and "Applies to"
//! (presentation properties) columns.

use crate::names::attrs::AttrId;
use crate::names::elements::ElementId;

/// Reports whether `attr` applies to `element`, per the specification
/// requirements catalog's §2 attribute tables.
///
/// This is implemented "honestly via groups" rather than as an explicit
/// 399×88 matrix: core and conditional-processing attributes use the
/// catalog's own element lists (§2.1/§2.2); presentation properties use
/// the catalog's per-property "Applies to" column, translated into the
/// [`ElementId`] category predicates that column's own wording names
/// (`"container & graphics elements"` → [`ElementId::is_container`] `||`
/// [`ElementId::is_graphics`], `"shapes & text content elements"` →
/// [`ElementId::is_shape`] `||` [`ElementId::is_text_content`], and so on);
/// geometry and filter/animation attributes use the exact per-element
/// tables in catalog §2.4/§2.8/§2.9.
///
/// # Presentation attributes on elements that hand them on
///
/// The "Applies to" column names the elements that *use* a property. A
/// property also has an effect on an element that does not use it but has
/// content that does: `<g fill="none" stroke="black">` and
/// `<svg font-family="serif">` are the ordinary way to style a group. That
/// holds for a property that is not inherited too, for `inherit` takes the
/// value of the parent whether or not it would come by itself:
///
/// ```xml
/// <g stop-color="red">
///   <linearGradient id="a"><stop offset="0" stop-color="inherit"/></linearGradient>
/// </g>
/// ```
///
/// SVG 2 (§6.6) and the attribute index of SVG 1.1 therefore let most
/// presentation attributes stand on any element. This function is stricter,
/// so that it can point at the ones without effect: a presentation attribute
/// applies to the elements that use its property *and* to those whose
/// content can (see `hands_properties_on`). `stop-color` on a `rect` applies
/// to neither. (SVG 2 lets the shapes and the text elements contain
/// gradients, patterns, masks and markers. What a property set on the shape
/// or the text could do in there is not counted.)
///
/// # Event attributes
///
/// They are "available on all SVG elements" (SVG 2 §15.8). Only those for
/// the events of an animation, of the window, and of SVG 1.1's zooming are
/// bound to the elements that have such events.
///
/// # The `fill` name collision
///
/// [`AttrId::Fill`] is one variant covering two unrelated attributes (see
/// [`crate::names::attrs`]'s module documentation): the presentation paint
/// property, and the SMIL animation freeze/remove attribute. Both readings
/// are real SVG, so `attribute_applies` reports `true` for **both**
/// `(Rect, Fill)` (the paint property applies to shapes) and
/// `(Animate, Fill)` (the freeze/remove attribute applies to animation
/// elements) — it does not, and structurally cannot, pick one. A caller
/// that needs to know *which* `fill` a given element/attribute pair means
/// must decide from the host element, not from this function.
///
/// # Permissive choices on catalog-uncertain items
///
/// - `(FeGaussianBlur, EdgeMode)` is `true`. Catalog §8 open item 1 flags
///   `feGaussianBlur`'s `edgeMode` as unconfirmed to even exist; the
///   permissive reading is taken rather than silently assuming it does not.
/// - `(*, RequiredFeatures)` for the catalog's listed elements is `true`
///   even though `requiredFeatures` is removed in SVG 2 — "removed" here
///   means the attribute has no processing effect in SVG 2, not that
///   authoring it is a parse error (catalog §8 open item 4); applicability
///   and deprecation are tracked separately (see
///   [`AttrId::deprecated_in_svg2`]).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn attribute_applies(element: ElementId, attr: AttrId) -> bool {
    use AttrId as A;
    use ElementId as E;

    match attr {
        // ---- 2.1 Core: universal ----
        A::Id
        | A::Class
        | A::Style
        | A::Lang
        | A::XmlLang
        | A::XmlSpace
        | A::XmlBase
        | A::XmlId
        | A::Tabindex
        | A::Autofocus
        | A::Slot
        | A::Role => true,

        // ---- 2.2 Conditional processing: the catalog's own 30-element list ----
        // `discard` comes from SVG Tiny 1.2 (§5.4), which has them on it.
        A::RequiredFeatures | A::RequiredExtensions | A::SystemLanguage => {
            is_conditional_processing_target(element) || matches!(element, E::Discard)
        }

        // ---- 2.3 Presentation properties that are not inherited ----
        // Each arm names the elements that use the property and adds those
        // whose content can take it over with `inherit` (see this function's
        // documentation).
        A::AlignmentBaseline
        | A::BaselineShift
        | A::TextDecoration
        | A::UnicodeBidi
        | A::TextOverflow => element.is_text_content() || hands_properties_on(element),
        A::Clip | A::Overflow => {
            is_viewport_establishing(element) || holds_general_content(element)
        }
        // SVG 2 counts `tspan` and `textPath` among the graphics elements,
        // and SVG 1.1 names the "text sub-elements" for `display`.
        A::ClipPath
        | A::Filter
        | A::Mask
        | A::Opacity
        | A::Isolation
        | A::MixBlendMode
        | A::Display => {
            element.is_container() || element.is_graphics() || element.is_text_content()
        }
        A::Transform | A::TransformOrigin | A::TransformBox => {
            element.is_container() || element.is_graphics()
        }
        A::EnableBackground => element.is_container() || hands_properties_on(element),
        A::FloodColor | A::FloodOpacity => {
            matches!(element, E::FeFlood | E::FeDropShadow | E::Filter)
                || holds_general_content(element)
        }
        A::LightingColor => {
            matches!(
                element,
                E::FeDiffuseLighting | E::FeSpecularLighting | E::Filter
            ) || holds_general_content(element)
        }
        A::VectorEffect => {
            element.is_graphics() || element.is_text_content() || hands_properties_on(element)
        }
        A::StopColor | A::StopOpacity => {
            matches!(
                element,
                E::Stop
                    | E::LinearGradient
                    | E::RadialGradient
                    | E::Meshgradient
                    | E::Meshrow
                    | E::Meshpatch
            ) || holds_general_content(element)
        }
        A::MaskType => matches!(element, E::Mask) || holds_general_content(element),
        A::D => matches!(element, E::Path | E::Glyph | E::MissingGlyph),

        // ---- 2.3 Presentation properties that are inherited ----
        // `currentColor` can stand in `fill`, `stroke`, `stop-color`,
        // `flood-color` and `lighting-color`, so `color` applies wherever one
        // of those does.
        A::Color => {
            element.is_container()
                || element.is_graphics()
                || element.is_text_content()
                || matches!(
                    element,
                    E::Stop
                        | E::FeFlood
                        | E::FeDropShadow
                        | E::FeDiffuseLighting
                        | E::FeSpecularLighting
                )
        }
        // SVG 1.1 also names `animateColor` here, SVG 2 `animate`: the color
        // space the animation interpolates in.
        A::ColorInterpolation | A::ColorRendering => {
            element.is_container()
                || element.is_graphics()
                || element.is_text_content()
                || matches!(element, E::Animate | E::AnimateColor)
        }
        // SVG 2 counts `tspan` and `textPath` among the graphics elements.
        A::Cursor => element.is_container() || element.is_graphics() || element.is_text_content(),
        A::PointerEvents | A::Visibility => {
            element.is_graphics() || element.is_text_content() || hands_properties_on(element)
        }
        A::ClipRule => {
            element.is_graphics() || element.is_text_content() || hands_properties_on(element)
        }
        // On `filter` it sets the color space of all of its primitives.
        A::ColorInterpolationFilters => {
            element.is_filter_primitive()
                || matches!(element, E::Filter)
                || hands_properties_on(element)
        }
        A::ColorProfile => matches!(element, E::Image) || hands_properties_on(element),
        A::ImageRendering => {
            matches!(element, E::Image | E::FeImage | E::Filter) || hands_properties_on(element)
        }
        // SVG 1.1 (§11.6.3) has the markers on `path`, `line`, `polyline` and
        // `polygon` only, SVG 2 (§13.7.2) on every shape.
        A::ShapeRendering | A::Marker | A::MarkerStart | A::MarkerMid | A::MarkerEnd => {
            element.is_shape() || hands_properties_on(element)
        }
        // `fill` additionally applies wherever the animation-timing
        // freeze/remove reading is meaningful (see the name-collision note
        // on this function and on `AttrId::Fill`).
        A::Fill => {
            element.is_shape()
                || element.is_text_content()
                || element.is_animation()
                || hands_properties_on(element)
        }
        A::FillOpacity
        | A::FillRule
        | A::PaintOrder
        | A::Stroke
        | A::StrokeDasharray
        | A::StrokeDashoffset
        | A::StrokeLinecap
        | A::StrokeLinejoin
        | A::StrokeMiterlimit
        | A::StrokeOpacity
        | A::StrokeWidth => {
            element.is_shape() || element.is_text_content() || hands_properties_on(element)
        }
        // Besides setting text these choose the font that `em` and `ex` are
        // measured by. On `font-face` they are descriptors of the same name
        // (SVG 1.1 §20.8.3).
        A::FontFamily
        | A::FontSize
        | A::FontStretch
        | A::FontStyle
        | A::FontVariant
        | A::FontWeight => {
            element.is_text_content()
                || matches!(element, E::FontFace)
                || has_lengths(element)
                || hands_properties_on(element)
        }
        A::Font | A::FontSizeAdjust => {
            element.is_text_content() || has_lengths(element) || hands_properties_on(element)
        }
        // `dominant-baseline` is inherited since SVG 2 (§11.10.2.5); SVG 1.1's
        // property index still says "no".
        A::Direction
        | A::DominantBaseline
        | A::FontKerning
        | A::GlyphOrientationHorizontal
        | A::GlyphOrientationVertical
        | A::Kerning
        | A::LetterSpacing
        | A::TextAnchor
        | A::TextRendering
        | A::WordSpacing
        | A::WritingMode
        | A::WhiteSpace => element.is_text_content() || hands_properties_on(element),

        // ---- 2.4 Geometry ----
        A::Width | A::Height => has_a_box(element),
        // Besides the elements with a box: the text elements that place
        // their glyphs, and `cursor` with its hot spot.
        A::X | A::Y => {
            has_a_box(element)
                || matches!(
                    element,
                    E::Text | E::Tspan | E::Tref | E::AltGlyph | E::GlyphRef | E::Cursor
                )
        }
        A::R => matches!(element, E::Circle | E::RadialGradient),
        A::Rx | A::Ry => matches!(element, E::Rect | E::Ellipse),
        A::Cx | A::Cy => matches!(element, E::Circle | E::Ellipse | E::RadialGradient),
        A::X1 | A::Y1 | A::X2 | A::Y2 => matches!(element, E::Line | E::LinearGradient),
        A::Points => matches!(element, E::Polyline | E::Polygon),
        // SVG 1.1 has it on `path` only, SVG 2 on every shape.
        A::PathLength => element.is_shape(),
        A::Dx | A::Dy => {
            element.is_text_content() || matches!(element, E::FeOffset | E::FeDropShadow)
        }
        A::Rotate => matches!(
            element,
            E::Text | E::Tspan | E::Tref | E::AltGlyph | E::AnimateMotion
        ),
        A::TextLength | A::LengthAdjust => {
            matches!(
                element,
                E::Text | E::Tspan | E::TextPath | E::Tref | E::AltGlyph
            )
        }
        A::Fr | A::Fx | A::Fy => matches!(element, E::RadialGradient),

        // ---- 2.6 Viewport ----
        A::ViewBox => {
            matches!(
                element,
                E::Svg | E::Symbol | E::Marker | E::Pattern | E::View | E::Image
            )
        }
        A::PreserveAspectRatio => {
            matches!(
                element,
                E::Svg | E::Symbol | E::Marker | E::Pattern | E::View | E::Image | E::FeImage
            )
        }
        A::ZoomAndPan => matches!(element, E::Svg | E::View),

        // ---- 2.5 href / xlink family: the catalog's own referencing-element list ----
        A::Href
        | A::XlinkHref
        | A::XlinkShow
        | A::XlinkActuate
        | A::XlinkType
        | A::XlinkTitle
        | A::XlinkArcrole
        | A::XlinkRole => {
            // `discard` names its target like the other animation elements
            // (SVG Tiny 1.2 §5.4).
            is_href_referencing(element) || matches!(element, E::Discard)
        }

        // ---- Gradient / pattern ----
        A::GradientUnits | A::GradientTransform | A::SpreadMethod => {
            matches!(element, E::LinearGradient | E::RadialGradient)
        }
        A::Offset => matches!(
            element,
            E::Stop | E::FeFuncR | E::FeFuncG | E::FeFuncB | E::FeFuncA
        ),
        A::PatternUnits | A::PatternContentUnits | A::PatternTransform => {
            matches!(element, E::Pattern)
        }

        // ---- Marker ----
        A::MarkerUnits | A::MarkerWidth | A::MarkerHeight | A::Orient => {
            matches!(element, E::Marker)
        }
        A::RefX | A::RefY => matches!(element, E::Marker | E::Symbol),

        // ---- 2.8 Filter: common ----
        A::In | A::Result => element.is_filter_primitive(),
        A::In2 => matches!(element, E::FeBlend | E::FeComposite | E::FeDisplacementMap),
        A::StdDeviation => matches!(element, E::FeGaussianBlur | E::FeDropShadow),
        A::FilterUnits | A::PrimitiveUnits => matches!(element, E::Filter),

        // ---- 2.8 Filter: per-primitive ----
        A::Mode => matches!(element, E::FeBlend),
        A::Type => matches!(
            element,
            E::Script
                | E::Style
                | E::FeColorMatrix
                | E::FeFuncR
                | E::FeFuncG
                | E::FeFuncB
                | E::FeFuncA
                | E::FeTurbulence
                | E::AnimateTransform
                | E::A
        ),
        A::Values => matches!(
            element,
            E::FeColorMatrix
                | E::Animate
                | E::AnimateColor
                | E::AnimateMotion
                | E::AnimateTransform
        ),
        A::TableValues | A::Intercept | A::Amplitude | A::Exponent => {
            matches!(element, E::FeFuncR | E::FeFuncG | E::FeFuncB | E::FeFuncA)
        }
        // On `font-face`: the angle of the vertical strokes.
        A::Slope => matches!(
            element,
            E::FeFuncR | E::FeFuncG | E::FeFuncB | E::FeFuncA | E::FontFace
        ),
        A::Order
        | A::KernelMatrix
        | A::Divisor
        | A::Bias
        | A::TargetX
        | A::TargetY
        | A::PreserveAlpha => {
            matches!(element, E::FeConvolveMatrix)
        }
        // Permissive per catalog §8 open item 1: feGaussianBlur's edgeMode
        // is unconfirmed to exist at all; treat it as applying rather than
        // silently assuming it does not.
        A::EdgeMode => matches!(element, E::FeConvolveMatrix | E::FeGaussianBlur),
        A::KernelUnitLength => {
            matches!(
                element,
                E::FeConvolveMatrix | E::FeDiffuseLighting | E::FeSpecularLighting
            )
        }
        A::SurfaceScale => matches!(element, E::FeDiffuseLighting | E::FeSpecularLighting),
        A::DiffuseConstant => matches!(element, E::FeDiffuseLighting),
        A::SpecularConstant => matches!(element, E::FeSpecularLighting),
        A::SpecularExponent => matches!(element, E::FeSpecularLighting | E::FeSpotLight),
        A::Azimuth | A::Elevation => matches!(element, E::FeDistantLight),
        A::PointsAtX | A::PointsAtY | A::PointsAtZ | A::LimitingConeAngle => {
            matches!(element, E::FeSpotLight)
        }
        A::Scale | A::XChannelSelector | A::YChannelSelector => {
            matches!(element, E::FeDisplacementMap)
        }
        A::BaseFrequency | A::NumOctaves | A::Seed | A::StitchTiles => {
            matches!(element, E::FeTurbulence)
        }
        A::Radius => matches!(element, E::FeMorphology),
        A::Operator => matches!(element, E::FeMorphology | E::FeComposite),
        A::K1 | A::K2 | A::K3 | A::K4 => matches!(element, E::FeComposite),
        A::Z => matches!(element, E::FePointLight | E::FeSpotLight),

        // ---- 2.9 Animation ----
        // Target group: attributeName/attributeType are meaningful on
        // animate/animateColor/set/animateTransform (catalog: "attributeType
        // not applicable to animateMotion" — attributeName is grouped with it
        // under the same Target list).
        A::AttributeName | A::AttributeType => {
            matches!(
                element,
                E::Animate | E::AnimateColor | E::Set | E::AnimateTransform
            )
        }
        // Value group: animate, animateColor, animateMotion,
        // animateTransform — `set` deliberately excluded (it sets one
        // discrete value; it does not interpolate `from`/`by`/`values`/
        // `calcMode`/`keyTimes`/`keySplines`).
        A::From | A::By | A::CalcMode | A::KeyTimes | A::KeySplines => {
            is_value_group_animation(element)
        }
        // `to` is the end of an interpolation in the value group and the one
        // value that `set` sets (SVG 1.1 §19.2.13).
        A::To => is_value_group_animation(element) || matches!(element, E::Set),
        // Timing group minus `begin`: the five timed-duration animation
        // elements; `discard` has `begin` but none of the rest.
        A::Dur | A::End | A::Min | A::Max | A::Restart | A::RepeatCount | A::RepeatDur => {
            is_timed_animation(element)
        }
        A::Begin => is_timed_animation(element) || matches!(element, E::Discard),
        // Addition group (SVG 1.1 §19.2.10): the same four elements; `set` has
        // no additive behaviour.
        A::Additive | A::Accumulate => is_value_group_animation(element),
        A::KeyPoints | A::Origin => matches!(element, E::AnimateMotion),
        A::Path => matches!(element, E::AnimateMotion | E::TextPath),

        // ---- use / image / script ----
        A::Crossorigin => matches!(element, E::Use | E::Image | E::Script | E::FeImage),

        // ---- `a`-specific ----
        A::Target | A::Download | A::Rel | A::Hreflang | A::Ping | A::Referrerpolicy => {
            matches!(element, E::A)
        }

        // ---- text / textPath ----
        A::StartOffset | A::Method | A::Spacing | A::Side => matches!(element, E::TextPath),

        // ---- clip / mask units ----
        A::ClipPathUnits => matches!(element, E::ClipPath),
        A::MaskUnits | A::MaskContentUnits => matches!(element, E::Mask),

        // ---- root-element attributes ----
        A::BaseProfile
        | A::Version
        | A::ContentScriptType
        | A::ContentStyleType
        | A::Playbackorder
        | A::Timelinebegin => matches!(element, E::Svg),

        // ---- SVG fonts (SVG 1.1 chapter 20, §10.14) ----
        A::HorizOriginX | A::HorizOriginY => matches!(element, E::Font),
        A::HorizAdvX | A::VertOriginX | A::VertOriginY | A::VertAdvY => {
            matches!(element, E::Font | E::Glyph | E::MissingGlyph)
        }
        A::Unicode | A::GlyphName | A::Orientation | A::ArabicForm => {
            matches!(element, E::Glyph)
        }
        A::U1 | A::G1 | A::U2 | A::G2 | A::K => matches!(element, E::Hkern | E::Vkern),
        A::GlyphRef | A::Format => matches!(element, E::AltGlyph | E::GlyphRef),
        A::UnicodeRange
        | A::UnitsPerEm
        | A::Panose1
        | A::Stemv
        | A::Stemh
        | A::CapHeight
        | A::XHeight
        | A::AccentHeight
        | A::Ascent
        | A::Descent
        | A::Widths
        | A::Bbox
        | A::Ideographic
        | A::Alphabetic
        | A::Mathematical
        | A::Hanging
        | A::VIdeographic
        | A::VAlphabetic
        | A::VMathematical
        | A::VHanging
        | A::UnderlinePosition
        | A::UnderlineThickness
        | A::StrikethroughPosition
        | A::StrikethroughThickness
        | A::OverlinePosition
        | A::OverlineThickness => matches!(element, E::FontFace),
        A::String => matches!(element, E::FontFaceFormat),
        A::Name => matches!(element, E::FontFaceName | E::ColorProfile),

        // ---- color-profile, style, filter, view ----
        A::Local | A::RenderingIntent => matches!(element, E::ColorProfile),
        A::Media | A::Title => matches!(element, E::Style),
        A::FilterRes => matches!(element, E::Filter),
        A::ViewTarget => matches!(element, E::View),
        A::ExternalResourcesRequired => takes_external_resources_required(element),

        // ---- Event attributes ----
        A::Onbegin | A::Onend | A::Onrepeat => is_timed_animation(element),
        // The events of the window (SVG 2: `SVGSVGElement includes
        // WindowEventHandlers`), and `zoom` of SVG 1.1.
        A::Onafterprint
        | A::Onbeforeprint
        | A::Onbeforeunload
        | A::Onhashchange
        | A::Onlanguagechange
        | A::Onmessage
        | A::Onmessageerror
        | A::Onoffline
        | A::Ononline
        | A::Onpagehide
        | A::Onpagereveal
        | A::Onpageshow
        | A::Onpageswap
        | A::Onpopstate
        | A::Onrejectionhandled
        | A::Onstorage
        | A::Onunhandledrejection
        | A::Onunload
        | A::Onzoom => matches!(element, E::Svg),
        A::Onabort
        | A::Onactivate
        | A::Onanimationcancel
        | A::Onanimationend
        | A::Onanimationiteration
        | A::Onanimationstart
        | A::Onauxclick
        | A::Onbeforeinput
        | A::Onbeforematch
        | A::Onbeforetoggle
        | A::Onblur
        | A::Oncancel
        | A::Oncanplay
        | A::Oncanplaythrough
        | A::Onchange
        | A::Onclick
        | A::Onclose
        | A::Oncommand
        | A::Oncontextlost
        | A::Oncontextmenu
        | A::Oncontextrestored
        | A::Oncopy
        | A::Oncuechange
        | A::Oncut
        | A::Ondblclick
        | A::Ondrag
        | A::Ondragend
        | A::Ondragenter
        | A::Ondragexit
        | A::Ondragleave
        | A::Ondragover
        | A::Ondragstart
        | A::Ondrop
        | A::Ondurationchange
        | A::Onemptied
        | A::Onended
        | A::Onerror
        | A::Onfocus
        | A::Onfocusin
        | A::Onfocusout
        | A::Onformdata
        | A::Ongotpointercapture
        | A::Oninput
        | A::Oninvalid
        | A::Onkeydown
        | A::Onkeypress
        | A::Onkeyup
        | A::Onload
        | A::Onloadeddata
        | A::Onloadedmetadata
        | A::Onloadstart
        | A::Onlostpointercapture
        | A::Onmousedown
        | A::Onmouseenter
        | A::Onmouseleave
        | A::Onmousemove
        | A::Onmouseout
        | A::Onmouseover
        | A::Onmouseup
        | A::Onpaste
        | A::Onpause
        | A::Onplay
        | A::Onplaying
        | A::Onpointercancel
        | A::Onpointerdown
        | A::Onpointerenter
        | A::Onpointerleave
        | A::Onpointermove
        | A::Onpointerout
        | A::Onpointerover
        | A::Onpointerrawupdate
        | A::Onpointerup
        | A::Onprogress
        | A::Onratechange
        | A::Onreset
        | A::Onresize
        | A::Onscroll
        | A::Onscrollend
        | A::Onsecuritypolicyviolation
        | A::Onseeked
        | A::Onseeking
        | A::Onselect
        | A::Onselectionchange
        | A::Onselectstart
        | A::Onshow
        | A::Onslotchange
        | A::Onstalled
        | A::Onsubmit
        | A::Onsuspend
        | A::Ontimeupdate
        | A::Ontoggle
        | A::Ontouchcancel
        | A::Ontouchend
        | A::Ontouchmove
        | A::Ontouchstart
        | A::Ontransitioncancel
        | A::Ontransitionend
        | A::Ontransitionrun
        | A::Ontransitionstart
        | A::Onvolumechange
        | A::Onwaiting
        | A::Onwheel => true,
    }
}

/// True for the elements that hand a property on to content that uses it:
/// by inheritance, or because the content asks for it with `inherit`. A
/// presentation attribute has an effect there although the element itself
/// does nothing with the property.
///
/// These are the container elements as SVG 1.1 (§1.6: `a`, `defs`, `glyph`,
/// `g`, `marker`, `mask`, `missing-glyph`, `pattern`, `svg`, `switch`,
/// `symbol`) and SVG 2 (§5.2, which adds `clipPath`) define them, and three
/// elements neither definition names: `use`, whose shadow tree inherits from
/// it (SVG 2 §5.5.3), `font`, whose property values every glyph drawn from it
/// carries (SVG 1.1 §20.4), and `foreignObject`, whose content inherits from
/// it like any other child.
///
/// Narrower than [`ElementId::is_container`]: a gradient, a `filter` or an
/// `feMerge` has children, but none that paints a shape or sets text.
fn hands_properties_on(id: ElementId) -> bool {
    use ElementId as E;
    matches!(
        id,
        E::A | E::ClipPath
            | E::Defs
            | E::Font
            | E::ForeignObject
            | E::G
            | E::Glyph
            | E::Marker
            | E::Mask
            | E::MissingGlyph
            | E::Pattern
            | E::Svg
            | E::Switch
            | E::Symbol
            | E::Use
    )
}

/// The elements of [`hands_properties_on`] whose content can be anything,
/// and so also a gradient with its `stop`s, a `filter` with its primitives, a
/// `mask`, or an element with a viewport of its own. That is all of them but
/// `clipPath`, which takes shapes, text and `use` only.
fn holds_general_content(id: ElementId) -> bool {
    hands_properties_on(id) && !matches!(id, ElementId::ClipPath)
}

/// True for the elements that are placed or measured by lengths of their own
/// and do not otherwise use a font: the shapes, `image`, the gradients,
/// `filter` and its primitives. `width="2em"` there depends on `font-size`,
/// and `2ex` on the other properties that choose a font (CSS Values 4
/// §6.1.1).
fn has_lengths(id: ElementId) -> bool {
    use ElementId as E;
    id.is_shape()
        || id.is_filter_primitive()
        || matches!(
            id,
            E::Image | E::LinearGradient | E::RadialGradient | E::Filter
        )
}

/// True for the elements that a box given by `x`, `y`, `width` and `height`
/// places: `rect`, `svg`, `use`, `image`, `foreignObject`, `mask`, `filter`,
/// `symbol`, `pattern` and the filter primitives.
fn has_a_box(id: ElementId) -> bool {
    use ElementId as E;
    matches!(
        id,
        E::Rect
            | E::Svg
            | E::Use
            | E::Image
            | E::ForeignObject
            | E::Mask
            | E::Filter
            | E::Symbol
            | E::Pattern
    ) || id.is_filter_primitive()
}

/// The catalog's own §2.2 element list for `requiredFeatures`/
/// `requiredExtensions`/`systemLanguage` (30 elements, transcribed from the
/// catalog's enumerated row rather than its "23 elements" summary count,
/// which does not match its own enumerated list).
fn is_conditional_processing_target(id: ElementId) -> bool {
    use ElementId as E;
    matches!(
        id,
        E::A | E::AltGlyph
            | E::Animate
            | E::AnimateColor
            | E::AnimateMotion
            | E::AnimateTransform
            | E::Circle
            | E::ClipPath
            | E::Cursor
            | E::Defs
            | E::Ellipse
            | E::ForeignObject
            | E::G
            | E::Image
            | E::Line
            | E::Mask
            | E::Path
            | E::Pattern
            | E::Polygon
            | E::Polyline
            | E::Rect
            | E::Set
            | E::Svg
            | E::Switch
            | E::Text
            | E::TextPath
            | E::Tref
            | E::Tspan
            | E::Use
            | E::View
    )
}

/// The 39 elements on which SVG 1.1's attribute index lists
/// `externalResourcesRequired`: those of conditional processing and nine more.
fn takes_external_resources_required(id: ElementId) -> bool {
    use ElementId as E;
    is_conditional_processing_target(id)
        || matches!(
            id,
            E::FeImage
                | E::Filter
                | E::Font
                | E::LinearGradient
                | E::Marker
                | E::Mpath
                | E::RadialGradient
                | E::Script
                | E::Symbol
        )
}

/// The catalog's §2.5 element list `xlink:href` (and, by SVG 2 extension,
/// bare `href`, and — permissively — the other legacy XLink attributes
/// that travel alongside it) is meaningful on: `a`, `altGlyph`,
/// `color-profile`, `cursor`, `feImage`, `filter`, `font-face-uri`,
/// `glyphRef`, `image`, `linearGradient`, `mpath`, `pattern`,
/// `radialGradient`, `script`, `textPath`, `use`, `animate`,
/// `animateColor`, `animateMotion`, `animateTransform`, `set`, `tref` (22
/// elements).
fn is_href_referencing(id: ElementId) -> bool {
    use ElementId as E;
    matches!(
        id,
        E::A | E::AltGlyph
            | E::ColorProfile
            | E::Cursor
            | E::FeImage
            | E::Filter
            | E::FontFaceUri
            | E::GlyphRef
            | E::Image
            | E::LinearGradient
            | E::Mpath
            | E::Pattern
            | E::RadialGradient
            | E::Script
            | E::TextPath
            | E::Use
            | E::Animate
            | E::AnimateColor
            | E::AnimateMotion
            | E::AnimateTransform
            | E::Set
            | E::Tref
    )
}

/// True for the 5 timed-duration animation elements: `animate`, `set`,
/// `animateMotion`, `animateTransform`, `animateColor`. Excludes `mpath`
/// (no timing of its own) and `discard` (only `begin`, handled separately).
fn is_timed_animation(id: ElementId) -> bool {
    use ElementId as E;
    matches!(
        id,
        E::Animate | E::Set | E::AnimateMotion | E::AnimateTransform | E::AnimateColor
    )
}

/// True for the 4 elements in the catalog's animation "Value" grouping:
/// `animate`, `animateColor`, `animateMotion`, `animateTransform`. Excludes
/// `set`, which sets one discrete value rather than interpolating.
fn is_value_group_animation(id: ElementId) -> bool {
    use ElementId as E;
    matches!(
        id,
        E::Animate | E::AnimateColor | E::AnimateMotion | E::AnimateTransform
    )
}

/// True for the elements the catalog treats as viewport-establishing for
/// `overflow`/`clip` applicability: `svg`, `symbol`, `image`, `marker`,
/// `pattern`, `foreignObject`.
fn is_viewport_establishing(id: ElementId) -> bool {
    use ElementId as E;
    matches!(
        id,
        E::Svg | E::Symbol | E::Image | E::Marker | E::Pattern | E::ForeignObject
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::attrs::AttrId as A;
    use crate::names::elements::ElementId as E;
    use crate::style::property::PropertyId;

    #[test]
    fn circle_geometry_attributes() {
        assert!(attribute_applies(E::Circle, A::R));
        assert!(attribute_applies(E::Circle, A::Cx));
        assert!(attribute_applies(E::Circle, A::Cy));
        assert!(!attribute_applies(E::Circle, A::D));
        assert!(!attribute_applies(E::Circle, A::Rx));
    }

    #[test]
    fn rect_geometry_attributes() {
        assert!(attribute_applies(E::Rect, A::Rx));
        assert!(attribute_applies(E::Rect, A::Ry));
        assert!(attribute_applies(E::Rect, A::X));
        assert!(attribute_applies(E::Rect, A::Width));
        assert!(!attribute_applies(E::Rect, A::R));
    }

    #[test]
    fn line_does_not_have_rx() {
        assert!(!attribute_applies(E::Line, A::Rx));
        assert!(attribute_applies(E::Line, A::X1));
        assert!(attribute_applies(E::Line, A::X2));
    }

    #[test]
    fn fill_applies_to_both_shapes_and_animation_elements() {
        // The documented `fill` name collision: both readings are true.
        assert!(attribute_applies(E::Rect, A::Fill));
        assert!(attribute_applies(E::Animate, A::Fill));
        assert!(attribute_applies(E::Text, A::Fill));
        assert!(
            !attribute_applies(E::LinearGradient, A::Fill),
            "a gradient neither paints with `fill` nor has content that does"
        );
    }

    #[test]
    fn core_attributes_apply_everywhere() {
        for &element in ElementId::ALL {
            assert!(attribute_applies(element, A::Id));
            assert!(attribute_applies(element, A::Class));
            assert!(attribute_applies(element, A::XmlLang));
        }
    }

    #[test]
    fn conditional_processing_matches_the_catalogs_list() {
        assert!(attribute_applies(E::Rect, A::RequiredFeatures));
        assert!(attribute_applies(E::Svg, A::SystemLanguage));
        assert!(attribute_applies(E::Use, A::RequiredExtensions));
        assert!(attribute_applies(E::Discard, A::SystemLanguage));
        assert!(!attribute_applies(E::Stop, A::RequiredFeatures));
        assert!(!attribute_applies(E::LinearGradient, A::RequiredFeatures));
    }

    #[test]
    fn presentation_fill_does_not_apply_to_animate_element_itself_as_shape() {
        // Sanity check distinguishing the collision test above: `animate`
        // is not a shape or text content element, so it only picks up
        // `fill` through the animation-timing reading, not the paint one.
        assert!(!E::Animate.is_shape());
        assert!(!E::Animate.is_text_content());
        assert!(attribute_applies(E::Animate, A::Fill));
    }

    #[test]
    fn stroke_width_applies_to_shapes_text_and_the_containers_that_hand_it_on() {
        assert!(attribute_applies(E::Rect, A::StrokeWidth));
        assert!(attribute_applies(E::Text, A::StrokeWidth));
        assert!(attribute_applies(E::G, A::StrokeWidth));
        assert!(attribute_applies(E::Svg, A::StrokeWidth));
        assert!(!attribute_applies(E::Image, A::StrokeWidth));
        assert!(!attribute_applies(E::RadialGradient, A::StrokeWidth));
    }

    /// The elements that SVG 1.1 or SVG 2 calls containers, and `use`.
    const CONTAINERS: &[ElementId] = &[
        E::A,
        E::ClipPath,
        E::Defs,
        E::G,
        E::Glyph,
        E::Marker,
        E::Mask,
        E::MissingGlyph,
        E::Pattern,
        E::Svg,
        E::Switch,
        E::Symbol,
        E::Use,
    ];

    /// The names of the presentation attributes whose property is inherited:
    /// every one that the property table calls inherited, without `d`, which
    /// that table lists as inherited although SVG 2 says otherwise.
    fn inherited_attributes() -> Vec<AttrId> {
        PropertyId::ALL
            .iter()
            .filter(|property| property.inherited() && **property != PropertyId::D)
            .filter_map(|property| AttrId::from_name(property.as_str()))
            .collect()
    }

    #[test]
    fn inherited_presentation_attributes_apply_to_every_container() {
        let inherited = inherited_attributes();
        assert!(inherited.len() > 40, "only {} found", inherited.len());
        for &attr in &inherited {
            for &element in CONTAINERS {
                assert!(
                    attribute_applies(element, attr),
                    "`{}` is inherited, so it applies to `<{}>`",
                    attr.as_str(),
                    element.as_str()
                );
            }
        }
    }

    #[test]
    fn properties_that_are_not_inherited_apply_to_a_container_that_holds_their_users() {
        for attr in [
            A::AlignmentBaseline,
            A::BaselineShift,
            A::Clip,
            A::EnableBackground,
            A::FloodColor,
            A::FloodOpacity,
            A::LightingColor,
            A::MaskType,
            A::Opacity,
            A::Overflow,
            A::StopColor,
            A::StopOpacity,
            A::TextDecoration,
            A::TextOverflow,
            A::UnicodeBidi,
            A::VectorEffect,
        ] {
            assert!(!inherited_attributes().contains(&attr), "{attr:?}");
            for &element in CONTAINERS {
                if element != E::ClipPath {
                    assert!(attribute_applies(element, attr), "{element:?} {attr:?}");
                }
            }
        }
    }

    #[test]
    fn a_clip_path_takes_no_property_of_what_cannot_stand_in_it() {
        for attr in [
            A::FloodColor,
            A::FloodOpacity,
            A::LightingColor,
            A::MaskType,
            A::Overflow,
            A::StopColor,
            A::StopOpacity,
        ] {
            assert!(!attribute_applies(E::ClipPath, attr), "{attr:?}");
        }
        assert!(attribute_applies(E::ClipPath, A::TextDecoration));
        assert!(attribute_applies(E::ClipPath, A::VectorEffect));
    }

    #[test]
    fn a_property_of_one_kind_of_element_does_not_apply_to_a_shape() {
        for attr in [
            A::AlignmentBaseline,
            A::EnableBackground,
            A::FloodColor,
            A::FloodOpacity,
            A::LightingColor,
            A::MaskType,
            A::Overflow,
            A::StopColor,
            A::StopOpacity,
            A::TextDecoration,
        ] {
            for element in [E::Rect, E::Path, E::Circle] {
                assert!(!attribute_applies(element, attr), "{element:?} {attr:?}");
            }
        }
    }

    #[test]
    fn paint_and_text_attributes_do_not_apply_where_nothing_can_use_them() {
        for attr in [
            A::FillOpacity,
            A::Stroke,
            A::StrokeDasharray,
            A::TextAnchor,
            A::LetterSpacing,
            A::DominantBaseline,
            A::MarkerStart,
        ] {
            for element in [
                E::LinearGradient,
                E::Stop,
                E::Filter,
                E::FeBlend,
                E::Image,
                E::Animate,
                E::Title,
                E::Script,
            ] {
                assert!(!attribute_applies(element, attr), "{element:?} {attr:?}");
            }
        }
        assert!(!attribute_applies(E::Polyline, A::LetterSpacing));
        assert!(!attribute_applies(E::Circle, A::TextAnchor));
    }

    #[test]
    fn the_choice_of_a_font_applies_wherever_em_and_ex_can_stand() {
        for attr in [
            A::Font,
            A::FontFamily,
            A::FontSize,
            A::FontSizeAdjust,
            A::FontStretch,
            A::FontStyle,
            A::FontVariant,
            A::FontWeight,
        ] {
            for element in [
                E::Rect,
                E::Circle,
                E::Image,
                E::LinearGradient,
                E::Filter,
                E::FeBlend,
            ] {
                assert!(attribute_applies(element, attr), "{element:?} {attr:?}");
            }
            for element in [E::Stop, E::Animate, E::Title, E::Script, E::Hkern] {
                assert!(!attribute_applies(element, attr), "{element:?} {attr:?}");
            }
        }
    }

    #[test]
    fn color_applies_wherever_currentcolor_can_be_used() {
        for element in [
            E::Rect,
            E::Tspan,
            E::TextPath,
            E::Stop,
            E::LinearGradient,
            E::FeFlood,
            E::FeDropShadow,
            E::FeDiffuseLighting,
            E::FeSpecularLighting,
        ] {
            assert!(attribute_applies(element, A::Color), "{element:?}");
        }
        assert!(!attribute_applies(E::FeOffset, A::Color));
        assert!(!attribute_applies(E::Title, A::Color));
    }

    #[test]
    fn color_interpolation_filters_applies_to_the_filter_itself() {
        assert!(attribute_applies(E::Filter, A::ColorInterpolationFilters));
        assert!(attribute_applies(E::FeBlend, A::ColorInterpolationFilters));
        assert!(!attribute_applies(E::Rect, A::ColorInterpolationFilters));
    }

    #[test]
    fn font_descriptors_apply_to_font_face() {
        assert!(attribute_applies(E::FontFace, A::FontFamily));
        assert!(attribute_applies(E::FontFace, A::FontWeight));
        assert!(!attribute_applies(E::FontFace, A::LetterSpacing));
        for attr in [
            A::UnicodeRange,
            A::UnitsPerEm,
            A::Panose1,
            A::Slope,
            A::Ascent,
            A::VAlphabetic,
            A::OverlineThickness,
        ] {
            assert!(attribute_applies(E::FontFace, attr), "{attr:?}");
            assert!(!attribute_applies(E::Font, attr), "{attr:?}");
            assert!(!attribute_applies(E::Text, attr), "{attr:?}");
        }
    }

    #[test]
    fn attributes_of_svg_fonts_apply_to_their_elements_only() {
        for (attr, elements) in [
            (A::HorizOriginX, &[E::Font][..]),
            (A::HorizAdvX, &[E::Font, E::Glyph, E::MissingGlyph]),
            (A::Unicode, &[E::Glyph]),
            (A::U1, &[E::Hkern, E::Vkern]),
            (A::K, &[E::Hkern, E::Vkern]),
            (A::GlyphRef, &[E::AltGlyph, E::GlyphRef]),
            (A::String, &[E::FontFaceFormat]),
            (A::Name, &[E::FontFaceName, E::ColorProfile]),
            (A::RenderingIntent, &[E::ColorProfile]),
            (A::Media, &[E::Style]),
            (A::Title, &[E::Style]),
            (A::FilterRes, &[E::Filter]),
            (A::ViewTarget, &[E::View]),
        ] {
            for &element in ElementId::ALL {
                assert_eq!(
                    attribute_applies(element, attr),
                    elements.contains(&element),
                    "{element:?} {attr:?}"
                );
            }
        }
    }

    #[test]
    fn external_resources_required_applies_to_the_39_elements_of_the_index() {
        let elements = ElementId::ALL
            .iter()
            .filter(|element| attribute_applies(**element, A::ExternalResourcesRequired));
        assert_eq!(elements.count(), 39);
        assert!(attribute_applies(E::Mpath, A::ExternalResourcesRequired));
        assert!(!attribute_applies(E::Stop, A::ExternalResourcesRequired));
    }

    #[test]
    fn event_attributes_apply_to_every_element_but_those_of_animations_and_windows() {
        for element in [
            E::Svg,
            E::Rect,
            E::A,
            E::Title,
            E::Stop,
            E::FeBlend,
            E::Tref,
        ] {
            for attr in [A::Onclick, A::Onload, A::Onkeydown, A::Onpointerdown] {
                assert!(attribute_applies(element, attr), "{element:?} {attr:?}");
            }
        }
        for attr in [A::Onbegin, A::Onend, A::Onrepeat] {
            assert!(attribute_applies(E::Animate, attr), "{attr:?}");
            assert!(attribute_applies(E::Set, attr), "{attr:?}");
            assert!(!attribute_applies(E::Rect, attr), "{attr:?}");
            assert!(!attribute_applies(E::Mpath, attr), "{attr:?}");
        }
        for attr in [A::Onunload, A::Onhashchange, A::Onzoom] {
            assert!(attribute_applies(E::Svg, attr), "{attr:?}");
            assert!(!attribute_applies(E::G, attr), "{attr:?}");
        }
    }

    #[test]
    fn every_attribute_applies_to_some_element() {
        for &attr in AttrId::ALL {
            assert!(
                ElementId::ALL
                    .iter()
                    .any(|element| attribute_applies(*element, attr)),
                "{attr:?}"
            );
        }
    }

    #[test]
    fn position_attributes_apply_to_the_text_elements() {
        for element in [E::Text, E::Tspan, E::Tref, E::AltGlyph, E::GlyphRef] {
            for attr in [A::X, A::Y, A::Dx, A::Dy] {
                assert!(attribute_applies(element, attr), "{element:?} {attr:?}");
            }
            assert!(!attribute_applies(element, A::Width), "{element:?}");
            assert!(!attribute_applies(element, A::Height), "{element:?}");
        }
        for attr in [A::Rotate, A::TextLength, A::LengthAdjust] {
            assert!(attribute_applies(E::Tref, attr), "{attr:?}");
        }
        assert!(!attribute_applies(E::TextPath, A::X));
        assert!(!attribute_applies(E::G, A::X));
        assert!(!attribute_applies(E::Circle, A::Y));
    }

    #[test]
    fn path_length_applies_to_every_shape() {
        for element in [
            E::Path,
            E::Rect,
            E::Circle,
            E::Ellipse,
            E::Line,
            E::Polyline,
            E::Polygon,
        ] {
            assert!(attribute_applies(element, A::PathLength), "{element:?}");
        }
        for element in [E::Text, E::Image, E::Use, E::G, E::TextPath] {
            assert!(!attribute_applies(element, A::PathLength), "{element:?}");
        }
    }

    #[test]
    fn preserve_aspect_ratio_applies_to_fe_image_too() {
        assert!(attribute_applies(E::FeImage, A::PreserveAspectRatio));
        assert!(!attribute_applies(E::FeImage, A::ViewBox));
        assert!(!attribute_applies(E::FeTile, A::PreserveAspectRatio));
    }

    #[test]
    fn marker_properties_apply_to_every_shape() {
        for attr in [A::Marker, A::MarkerStart, A::MarkerMid, A::MarkerEnd] {
            for &element in ElementId::ALL {
                if element.is_shape() {
                    assert!(attribute_applies(element, attr), "{element:?} {attr:?}");
                }
            }
            for element in [E::Text, E::Image, E::Stop, E::LinearGradient] {
                assert!(!attribute_applies(element, attr), "{element:?} {attr:?}");
            }
        }
    }

    #[test]
    fn stop_color_and_opacity_apply_to_stop_and_to_what_holds_a_gradient() {
        for attr in [A::StopColor, A::StopOpacity] {
            for element in [
                E::Stop,
                E::LinearGradient,
                E::RadialGradient,
                E::G,
                E::Defs,
                E::Svg,
                E::Switch,
            ] {
                assert!(attribute_applies(element, attr), "{element:?} {attr:?}");
            }
            for element in [E::Rect, E::Text, E::Tspan, E::Filter, E::Image, E::ClipPath] {
                assert!(!attribute_applies(element, attr), "{element:?} {attr:?}");
            }
        }
    }

    #[test]
    fn filter_hands_on_what_its_primitives_use() {
        for attr in [
            A::FloodColor,
            A::FloodOpacity,
            A::LightingColor,
            A::ImageRendering,
            A::ColorInterpolationFilters,
        ] {
            assert!(attribute_applies(E::Filter, attr), "{attr:?}");
        }
        assert!(!attribute_applies(E::Filter, A::StopColor));
        assert!(!attribute_applies(E::Filter, A::Fill));
    }

    #[test]
    fn display_and_opacity_apply_to_the_parts_of_a_text() {
        for attr in [A::Display, A::Opacity, A::ClipPath, A::Mask, A::Filter] {
            for element in [E::Tspan, E::TextPath, E::Tref, E::AltGlyph] {
                assert!(attribute_applies(element, attr), "{element:?} {attr:?}");
            }
            assert!(!attribute_applies(E::Stop, attr), "{attr:?}");
            assert!(!attribute_applies(E::Animate, attr), "{attr:?}");
        }
    }

    #[test]
    fn flood_attributes_apply_to_fe_flood_and_fe_drop_shadow() {
        assert!(attribute_applies(E::FeFlood, A::FloodColor));
        assert!(attribute_applies(E::FeDropShadow, A::FloodOpacity));
        assert!(!attribute_applies(E::FeGaussianBlur, A::FloodColor));
    }

    #[test]
    fn fe_gaussian_blur_edge_mode_is_permissively_true() {
        // Catalog §8 open item 1: existence unconfirmed, permissive choice.
        assert!(attribute_applies(E::FeGaussianBlur, A::EdgeMode));
        assert!(attribute_applies(E::FeConvolveMatrix, A::EdgeMode));
        assert!(!attribute_applies(E::FeMorphology, A::EdgeMode));
    }

    #[test]
    fn filter_primitive_common_attributes() {
        assert!(attribute_applies(E::FeGaussianBlur, A::In));
        assert!(attribute_applies(E::FeGaussianBlur, A::Result));
        assert!(attribute_applies(E::FeGaussianBlur, A::X));
        assert!(attribute_applies(E::FeBlend, A::In2));
        assert!(attribute_applies(E::FeComposite, A::In2));
        assert!(attribute_applies(E::FeDisplacementMap, A::In2));
        assert!(!attribute_applies(E::FeGaussianBlur, A::In2));
        assert!(!attribute_applies(E::Rect, A::In));
    }

    #[test]
    fn fe_composite_arithmetic_coefficients() {
        assert!(attribute_applies(E::FeComposite, A::K1));
        assert!(attribute_applies(E::FeComposite, A::K4));
        assert!(attribute_applies(E::FeComposite, A::Operator));
        assert!(attribute_applies(E::FeMorphology, A::Operator));
        assert!(attribute_applies(E::FeMorphology, A::Radius));
        assert!(!attribute_applies(E::FeMorphology, A::K1));
    }

    #[test]
    fn lighting_primitive_attributes() {
        assert!(attribute_applies(E::FeDiffuseLighting, A::SurfaceScale));
        assert!(attribute_applies(E::FeDiffuseLighting, A::DiffuseConstant));
        assert!(attribute_applies(
            E::FeSpecularLighting,
            A::SpecularConstant
        ));
        assert!(attribute_applies(
            E::FeSpecularLighting,
            A::SpecularExponent
        ));
        assert!(attribute_applies(E::FeSpotLight, A::SpecularExponent));
        assert!(attribute_applies(E::FeDistantLight, A::Azimuth));
        assert!(attribute_applies(E::FeDistantLight, A::Elevation));
        assert!(attribute_applies(E::FeSpotLight, A::PointsAtX));
        assert!(attribute_applies(E::FeSpotLight, A::LimitingConeAngle));
        assert!(attribute_applies(E::FePointLight, A::Z));
        assert!(!attribute_applies(E::FeDiffuseLighting, A::Azimuth));
    }

    #[test]
    fn gradient_and_pattern_unit_attributes() {
        assert!(attribute_applies(E::LinearGradient, A::GradientUnits));
        assert!(attribute_applies(E::RadialGradient, A::SpreadMethod));
        assert!(attribute_applies(E::RadialGradient, A::Fr));
        assert!(attribute_applies(E::RadialGradient, A::Fx));
        assert!(attribute_applies(E::Pattern, A::PatternUnits));
        assert!(attribute_applies(E::Stop, A::Offset));
        assert!(attribute_applies(E::FeFuncR, A::Offset));
        assert!(!attribute_applies(E::Pattern, A::GradientUnits));
    }

    #[test]
    fn marker_reference_point_attributes() {
        assert!(attribute_applies(E::Marker, A::RefX));
        assert!(attribute_applies(E::Symbol, A::RefX));
        assert!(attribute_applies(E::Marker, A::MarkerWidth));
        assert!(attribute_applies(E::Marker, A::Orient));
        assert!(!attribute_applies(E::Pattern, A::RefX));
    }

    #[test]
    fn animation_groupings_apply_to_the_right_elements() {
        assert!(attribute_applies(E::Animate, A::AttributeName));
        assert!(attribute_applies(E::Set, A::AttributeName));
        assert!(attribute_applies(E::AnimateTransform, A::AttributeName));
        assert!(attribute_applies(E::AnimateColor, A::AttributeName));
        assert!(!attribute_applies(E::AnimateMotion, A::AttributeType));

        assert!(attribute_applies(E::Animate, A::From));
        assert!(attribute_applies(E::AnimateColor, A::To));
        assert!(
            !attribute_applies(E::Set, A::From),
            "set does not interpolate"
        );
        assert!(
            attribute_applies(E::Set, A::To),
            "`to` is the value that `set` sets"
        );
        for attr in [A::By, A::Values, A::CalcMode, A::KeyTimes, A::KeySplines] {
            assert!(!attribute_applies(E::Set, attr), "{attr:?}");
        }

        assert!(attribute_applies(E::Animate, A::Dur));
        assert!(attribute_applies(E::Set, A::Dur));
        assert!(!attribute_applies(E::Mpath, A::Dur));
        assert!(!attribute_applies(E::Discard, A::Dur));
        assert!(attribute_applies(E::Discard, A::Begin));

        assert!(attribute_applies(E::Animate, A::Additive));
        assert!(attribute_applies(E::AnimateMotion, A::Additive));
        for attr in [A::Additive, A::Accumulate] {
            assert!(attribute_applies(E::AnimateColor, attr), "{attr:?}");
            assert!(!attribute_applies(E::Set, attr), "{attr:?}");
        }

        assert!(attribute_applies(E::AnimateMotion, A::KeyPoints));
        assert!(attribute_applies(E::AnimateMotion, A::Path));
        assert!(attribute_applies(E::TextPath, A::Path));
    }

    #[test]
    fn text_path_specific_attributes() {
        assert!(attribute_applies(E::TextPath, A::StartOffset));
        assert!(attribute_applies(E::TextPath, A::Method));
        assert!(attribute_applies(E::TextPath, A::Spacing));
        assert!(attribute_applies(E::TextPath, A::Side));
        assert!(!attribute_applies(E::Text, A::StartOffset));
    }

    #[test]
    fn a_specific_attributes() {
        assert!(attribute_applies(E::A, A::Target));
        assert!(attribute_applies(E::A, A::Download));
        assert!(attribute_applies(E::A, A::Rel));
        assert!(attribute_applies(E::A, A::Hreflang));
        assert!(!attribute_applies(E::Use, A::Target));
    }

    #[test]
    fn units_attributes_are_scoped_to_their_element() {
        assert!(attribute_applies(E::ClipPath, A::ClipPathUnits));
        assert!(attribute_applies(E::Mask, A::MaskUnits));
        assert!(attribute_applies(E::Mask, A::MaskContentUnits));
        assert!(!attribute_applies(E::Pattern, A::ClipPathUnits));
    }

    #[test]
    fn root_element_attributes_apply_only_to_svg() {
        assert!(attribute_applies(E::Svg, A::BaseProfile));
        assert!(attribute_applies(E::Svg, A::Version));
        assert!(attribute_applies(E::Svg, A::ZoomAndPan));
        assert!(attribute_applies(E::View, A::ZoomAndPan));
        assert!(!attribute_applies(E::G, A::BaseProfile));
    }

    #[test]
    fn href_referencing_matches_the_catalogs_svg1_1_list() {
        for element in [
            E::A,
            E::AltGlyph,
            E::ColorProfile,
            E::Cursor,
            E::FeImage,
            E::Filter,
            E::FontFaceUri,
            E::GlyphRef,
            E::Image,
            E::LinearGradient,
            E::Mpath,
            E::Pattern,
            E::RadialGradient,
            E::Script,
            E::TextPath,
            E::Use,
            E::Animate,
            E::AnimateColor,
            E::AnimateMotion,
            E::AnimateTransform,
            E::Set,
            E::Tref,
            E::Discard,
        ] {
            assert!(
                attribute_applies(element, A::XlinkHref),
                "{element:?} should accept xlink:href"
            );
            assert!(
                attribute_applies(element, A::Href),
                "{element:?} should accept href"
            );
        }
        assert!(!attribute_applies(E::Rect, A::XlinkHref));
    }

    #[test]
    fn every_element_attribute_pair_has_a_defined_answer() {
        // Sanity: attribute_applies must not panic for any pair in the
        // full 88x399 space.
        for &element in ElementId::ALL {
            for &attr in AttrId::ALL {
                let _ = attribute_applies(element, attr);
            }
        }
    }
}
