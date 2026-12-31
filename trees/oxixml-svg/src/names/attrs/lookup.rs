//! The name table of [`AttrId`]: [`AttrId::ALL`], the look-up by name and
//! back, and the tests that hold the three together.

use std::fmt;

use super::AttrId;

impl AttrId {
    /// Every [`AttrId`] variant, in the same order as this module's
    /// declaration (grouped by the specification catalog's own section
    /// order: core, conditional processing, presentation, geometry,
    /// viewport, href/xlink, gradient/pattern, marker, filter, animation,
    /// and the small element-specific tails).
    #[rustfmt::skip]
    pub const ALL: &'static [AttrId] = &[
        Self::Id, Self::Class, Self::Style, Self::Lang, Self::XmlLang, Self::XmlSpace,
        Self::XmlBase, Self::Tabindex, Self::Autofocus, Self::Slot, Self::Role,

        Self::RequiredFeatures, Self::RequiredExtensions, Self::SystemLanguage,

        Self::AlignmentBaseline, Self::BaselineShift, Self::Clip, Self::ClipPath,
        Self::ClipRule, Self::Color, Self::ColorInterpolation,
        Self::ColorInterpolationFilters, Self::ColorProfile, Self::ColorRendering,
        Self::Cursor, Self::Direction, Self::Display, Self::DominantBaseline,
        Self::EnableBackground, Self::Fill, Self::FillOpacity, Self::FillRule,
        Self::Filter, Self::FloodColor, Self::FloodOpacity, Self::Font,
        Self::FontFamily, Self::FontSize, Self::FontSizeAdjust, Self::FontStretch,
        Self::FontStyle, Self::FontVariant, Self::FontWeight, Self::FontKerning,
        Self::GlyphOrientationHorizontal, Self::GlyphOrientationVertical,
        Self::ImageRendering, Self::Kerning, Self::LetterSpacing, Self::LightingColor,
        Self::Marker, Self::MarkerEnd, Self::MarkerMid, Self::MarkerStart, Self::Mask,
        Self::Opacity, Self::Overflow, Self::PointerEvents, Self::ShapeRendering,
        Self::StopColor, Self::StopOpacity, Self::Stroke, Self::StrokeDasharray,
        Self::StrokeDashoffset, Self::StrokeLinecap, Self::StrokeLinejoin,
        Self::StrokeMiterlimit, Self::StrokeOpacity, Self::StrokeWidth,
        Self::TextAnchor, Self::TextDecoration, Self::TextRendering,
        Self::UnicodeBidi, Self::Visibility, Self::WordSpacing, Self::WritingMode,

        Self::PaintOrder, Self::VectorEffect, Self::Transform, Self::TransformOrigin,
        Self::TransformBox, Self::TextOverflow, Self::WhiteSpace, Self::MaskType,
        Self::Isolation, Self::MixBlendMode, Self::D,

        Self::X, Self::Y, Self::Width, Self::Height, Self::R, Self::Rx, Self::Ry,
        Self::Cx, Self::Cy, Self::X1, Self::Y1, Self::X2, Self::Y2, Self::Points,
        Self::PathLength, Self::Dx, Self::Dy, Self::Rotate, Self::TextLength,
        Self::LengthAdjust, Self::Fr, Self::Fx, Self::Fy,

        Self::ViewBox, Self::PreserveAspectRatio, Self::ZoomAndPan,

        Self::Href, Self::XlinkHref, Self::XlinkShow, Self::XlinkActuate,
        Self::XlinkType, Self::XlinkTitle, Self::XlinkArcrole, Self::XlinkRole,

        Self::GradientUnits, Self::GradientTransform, Self::SpreadMethod, Self::Offset,
        Self::PatternUnits, Self::PatternContentUnits, Self::PatternTransform,

        Self::MarkerUnits, Self::MarkerWidth, Self::MarkerHeight, Self::RefX,
        Self::RefY, Self::Orient,

        Self::In, Self::In2, Self::Result, Self::StdDeviation, Self::FilterUnits,
        Self::PrimitiveUnits, Self::Mode, Self::Type, Self::Values, Self::TableValues, Self::Slope,
        Self::Intercept, Self::Amplitude, Self::Exponent, Self::Order,
        Self::KernelMatrix, Self::Divisor, Self::Bias, Self::TargetX, Self::TargetY,
        Self::EdgeMode, Self::KernelUnitLength, Self::SurfaceScale,
        Self::DiffuseConstant, Self::SpecularConstant, Self::SpecularExponent,
        Self::Azimuth, Self::Elevation, Self::PointsAtX, Self::PointsAtY,
        Self::PointsAtZ, Self::LimitingConeAngle, Self::Scale, Self::XChannelSelector,
        Self::YChannelSelector, Self::BaseFrequency, Self::NumOctaves, Self::Seed,
        Self::StitchTiles, Self::Radius, Self::Operator, Self::K1, Self::K2, Self::K3,
        Self::K4, Self::PreserveAlpha, Self::Z,

        Self::AttributeName, Self::AttributeType, Self::From, Self::To, Self::By,
        Self::CalcMode, Self::KeyTimes, Self::KeySplines, Self::Dur, Self::Begin,
        Self::End, Self::Min, Self::Max, Self::Restart, Self::RepeatCount,
        Self::RepeatDur, Self::Additive, Self::Accumulate, Self::KeyPoints,
        Self::Origin, Self::Path,

        Self::Crossorigin,

        Self::Target, Self::Download, Self::Rel, Self::Hreflang,

        Self::StartOffset, Self::Method, Self::Spacing, Self::Side,

        Self::ClipPathUnits, Self::MaskUnits, Self::MaskContentUnits,

        Self::BaseProfile, Self::Version,

        Self::XmlId,

        Self::HorizOriginX, Self::HorizOriginY, Self::HorizAdvX, Self::VertOriginX,
        Self::VertOriginY, Self::VertAdvY, Self::Unicode, Self::GlyphName,
        Self::Orientation, Self::ArabicForm, Self::U1, Self::G1, Self::U2, Self::G2,
        Self::K, Self::GlyphRef, Self::Format,

        Self::UnicodeRange, Self::UnitsPerEm, Self::Panose1, Self::Stemv, Self::Stemh,
        Self::CapHeight, Self::XHeight, Self::AccentHeight, Self::Ascent,
        Self::Descent, Self::Widths, Self::Bbox, Self::Ideographic, Self::Alphabetic,
        Self::Mathematical, Self::Hanging, Self::VIdeographic, Self::VAlphabetic,
        Self::VMathematical, Self::VHanging, Self::UnderlinePosition,
        Self::UnderlineThickness, Self::StrikethroughPosition,
        Self::StrikethroughThickness, Self::OverlinePosition, Self::OverlineThickness,
        Self::String, Self::Name,

        Self::Local, Self::RenderingIntent,

        Self::Media, Self::Title,

        Self::Ping, Self::Referrerpolicy,

        Self::Playbackorder, Self::Timelinebegin,

        Self::ExternalResourcesRequired, Self::ContentScriptType,
        Self::ContentStyleType, Self::FilterRes, Self::ViewTarget,

        Self::Onabort, Self::Oncancel, Self::Oncanplay, Self::Oncanplaythrough,
        Self::Onchange, Self::Onclick, Self::Onclose, Self::Oncopy, Self::Oncuechange,
        Self::Oncut, Self::Ondblclick, Self::Ondrag, Self::Ondragend,
        Self::Ondragenter, Self::Ondragexit, Self::Ondragleave, Self::Ondragover,
        Self::Ondragstart, Self::Ondrop, Self::Ondurationchange, Self::Onemptied,
        Self::Onended, Self::Onerror, Self::Onfocus, Self::Oninput, Self::Oninvalid,
        Self::Onkeydown, Self::Onkeypress, Self::Onkeyup, Self::Onload,
        Self::Onloadeddata, Self::Onloadedmetadata, Self::Onloadstart,
        Self::Onmousedown, Self::Onmouseenter, Self::Onmouseleave, Self::Onmousemove,
        Self::Onmouseout, Self::Onmouseover, Self::Onmouseup, Self::Onpaste,
        Self::Onpause, Self::Onplay, Self::Onplaying, Self::Onprogress,
        Self::Onratechange, Self::Onreset, Self::Onresize, Self::Onscroll,
        Self::Onseeked, Self::Onseeking, Self::Onselect, Self::Onshow, Self::Onstalled,
        Self::Onsubmit, Self::Onsuspend, Self::Ontimeupdate, Self::Ontoggle,
        Self::Onvolumechange, Self::Onwaiting, Self::Onwheel,

        Self::Onactivate, Self::Onfocusin, Self::Onfocusout, Self::Onzoom,

        Self::Onbegin, Self::Onend, Self::Onrepeat,

        Self::Onafterprint, Self::Onbeforeprint, Self::Onhashchange, Self::Onmessage,
        Self::Onoffline, Self::Ononline, Self::Onpagehide, Self::Onpageshow,
        Self::Onpopstate, Self::Onstorage, Self::Onunload,

        Self::Onauxclick, Self::Onbeforeinput, Self::Onbeforematch,
        Self::Onbeforetoggle, Self::Onblur, Self::Oncommand, Self::Oncontextlost,
        Self::Oncontextmenu, Self::Oncontextrestored, Self::Onformdata,
        Self::Onscrollend, Self::Onsecuritypolicyviolation, Self::Onslotchange,

        Self::Ongotpointercapture, Self::Onlostpointercapture, Self::Onpointercancel,
        Self::Onpointerdown, Self::Onpointerenter, Self::Onpointerleave,
        Self::Onpointermove, Self::Onpointerout, Self::Onpointerover,
        Self::Onpointerrawupdate, Self::Onpointerup,

        Self::Ontouchcancel, Self::Ontouchend, Self::Ontouchmove, Self::Ontouchstart,

        Self::Onanimationcancel, Self::Onanimationend, Self::Onanimationiteration,
        Self::Onanimationstart, Self::Ontransitioncancel, Self::Ontransitionend,
        Self::Ontransitionrun, Self::Ontransitionstart,

        Self::Onselectionchange, Self::Onselectstart,

        Self::Onbeforeunload, Self::Onlanguagechange, Self::Onmessageerror,
        Self::Onpagereveal, Self::Onpageswap, Self::Onrejectionhandled,
        Self::Onunhandledrejection,
    ];

    /// Looks up an [`AttrId`] by its exact, case-sensitive authored name
    /// (for example `"stroke-width"` or `"xlink:href"`).
    ///
    /// The authored form is matched exactly, including any `xml:`/`xlink:`
    /// namespace prefix; no case-folding, normalization, or namespace-URI
    /// resolution is performed. Callers holding a namespace-resolved
    /// attribute should pass the qualified/prefixed spelling SVG authors
    /// actually write (`"xlink:href"`, not the XLink namespace URI plus
    /// local name `"href"`) — `"href"` alone maps to [`Self::Href`], the
    /// distinct SVG 2 attribute.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "id" => Self::Id,
            "class" => Self::Class,
            "style" => Self::Style,
            "lang" => Self::Lang,
            "xml:lang" => Self::XmlLang,
            "xml:space" => Self::XmlSpace,
            "xml:base" => Self::XmlBase,
            "xml:id" => Self::XmlId,
            "tabindex" => Self::Tabindex,
            "autofocus" => Self::Autofocus,
            "slot" => Self::Slot,
            "role" => Self::Role,

            "requiredFeatures" => Self::RequiredFeatures,
            "requiredExtensions" => Self::RequiredExtensions,
            "systemLanguage" => Self::SystemLanguage,

            "alignment-baseline" => Self::AlignmentBaseline,
            "baseline-shift" => Self::BaselineShift,
            "clip" => Self::Clip,
            "clip-path" => Self::ClipPath,
            "clip-rule" => Self::ClipRule,
            "color" => Self::Color,
            "color-interpolation" => Self::ColorInterpolation,
            "color-interpolation-filters" => Self::ColorInterpolationFilters,
            "color-profile" => Self::ColorProfile,
            "color-rendering" => Self::ColorRendering,
            "cursor" => Self::Cursor,
            "direction" => Self::Direction,
            "display" => Self::Display,
            "dominant-baseline" => Self::DominantBaseline,
            "enable-background" => Self::EnableBackground,
            "fill" => Self::Fill,
            "fill-opacity" => Self::FillOpacity,
            "fill-rule" => Self::FillRule,
            "filter" => Self::Filter,
            "flood-color" => Self::FloodColor,
            "flood-opacity" => Self::FloodOpacity,
            "font" => Self::Font,
            "font-family" => Self::FontFamily,
            "font-size" => Self::FontSize,
            "font-size-adjust" => Self::FontSizeAdjust,
            "font-stretch" => Self::FontStretch,
            "font-style" => Self::FontStyle,
            "font-variant" => Self::FontVariant,
            "font-weight" => Self::FontWeight,
            "font-kerning" => Self::FontKerning,
            "glyph-orientation-horizontal" => Self::GlyphOrientationHorizontal,
            "glyph-orientation-vertical" => Self::GlyphOrientationVertical,
            "image-rendering" => Self::ImageRendering,
            "kerning" => Self::Kerning,
            "letter-spacing" => Self::LetterSpacing,
            "lighting-color" => Self::LightingColor,
            "marker" => Self::Marker,
            "marker-end" => Self::MarkerEnd,
            "marker-mid" => Self::MarkerMid,
            "marker-start" => Self::MarkerStart,
            "mask" => Self::Mask,
            "opacity" => Self::Opacity,
            "overflow" => Self::Overflow,
            "pointer-events" => Self::PointerEvents,
            "shape-rendering" => Self::ShapeRendering,
            "stop-color" => Self::StopColor,
            "stop-opacity" => Self::StopOpacity,
            "stroke" => Self::Stroke,
            "stroke-dasharray" => Self::StrokeDasharray,
            "stroke-dashoffset" => Self::StrokeDashoffset,
            "stroke-linecap" => Self::StrokeLinecap,
            "stroke-linejoin" => Self::StrokeLinejoin,
            "stroke-miterlimit" => Self::StrokeMiterlimit,
            "stroke-opacity" => Self::StrokeOpacity,
            "stroke-width" => Self::StrokeWidth,
            "text-anchor" => Self::TextAnchor,
            "text-decoration" => Self::TextDecoration,
            "text-rendering" => Self::TextRendering,
            "unicode-bidi" => Self::UnicodeBidi,
            "visibility" => Self::Visibility,
            "word-spacing" => Self::WordSpacing,
            "writing-mode" => Self::WritingMode,

            "paint-order" => Self::PaintOrder,
            "vector-effect" => Self::VectorEffect,
            "transform" => Self::Transform,
            "transform-origin" => Self::TransformOrigin,
            "transform-box" => Self::TransformBox,
            "text-overflow" => Self::TextOverflow,
            "white-space" => Self::WhiteSpace,
            "mask-type" => Self::MaskType,
            "isolation" => Self::Isolation,
            "mix-blend-mode" => Self::MixBlendMode,
            "d" => Self::D,

            "x" => Self::X,
            "y" => Self::Y,
            "width" => Self::Width,
            "height" => Self::Height,
            "r" => Self::R,
            "rx" => Self::Rx,
            "ry" => Self::Ry,
            "cx" => Self::Cx,
            "cy" => Self::Cy,
            "x1" => Self::X1,
            "y1" => Self::Y1,
            "x2" => Self::X2,
            "y2" => Self::Y2,
            "points" => Self::Points,
            "pathLength" => Self::PathLength,
            "dx" => Self::Dx,
            "dy" => Self::Dy,
            "rotate" => Self::Rotate,
            "textLength" => Self::TextLength,
            "lengthAdjust" => Self::LengthAdjust,
            "fr" => Self::Fr,
            "fx" => Self::Fx,
            "fy" => Self::Fy,

            "viewBox" => Self::ViewBox,
            "preserveAspectRatio" => Self::PreserveAspectRatio,
            "zoomAndPan" => Self::ZoomAndPan,

            "href" => Self::Href,
            "xlink:href" => Self::XlinkHref,
            "xlink:show" => Self::XlinkShow,
            "xlink:actuate" => Self::XlinkActuate,
            "xlink:type" => Self::XlinkType,
            "xlink:title" => Self::XlinkTitle,
            "xlink:arcrole" => Self::XlinkArcrole,
            "xlink:role" => Self::XlinkRole,

            "gradientUnits" => Self::GradientUnits,
            "gradientTransform" => Self::GradientTransform,
            "spreadMethod" => Self::SpreadMethod,
            "offset" => Self::Offset,
            "patternUnits" => Self::PatternUnits,
            "patternContentUnits" => Self::PatternContentUnits,
            "patternTransform" => Self::PatternTransform,

            "markerUnits" => Self::MarkerUnits,
            "markerWidth" => Self::MarkerWidth,
            "markerHeight" => Self::MarkerHeight,
            "refX" => Self::RefX,
            "refY" => Self::RefY,
            "orient" => Self::Orient,

            "in" => Self::In,
            "in2" => Self::In2,
            "result" => Self::Result,
            "stdDeviation" => Self::StdDeviation,
            "filterUnits" => Self::FilterUnits,
            "primitiveUnits" => Self::PrimitiveUnits,
            "mode" => Self::Mode,
            "type" => Self::Type,
            "values" => Self::Values,
            "tableValues" => Self::TableValues,
            "slope" => Self::Slope,
            "intercept" => Self::Intercept,
            "amplitude" => Self::Amplitude,
            "exponent" => Self::Exponent,
            "order" => Self::Order,
            "kernelMatrix" => Self::KernelMatrix,
            "divisor" => Self::Divisor,
            "bias" => Self::Bias,
            "targetX" => Self::TargetX,
            "targetY" => Self::TargetY,
            "edgeMode" => Self::EdgeMode,
            "kernelUnitLength" => Self::KernelUnitLength,
            "surfaceScale" => Self::SurfaceScale,
            "diffuseConstant" => Self::DiffuseConstant,
            "specularConstant" => Self::SpecularConstant,
            "specularExponent" => Self::SpecularExponent,
            "azimuth" => Self::Azimuth,
            "elevation" => Self::Elevation,
            "pointsAtX" => Self::PointsAtX,
            "pointsAtY" => Self::PointsAtY,
            "pointsAtZ" => Self::PointsAtZ,
            "limitingConeAngle" => Self::LimitingConeAngle,
            "scale" => Self::Scale,
            "xChannelSelector" => Self::XChannelSelector,
            "yChannelSelector" => Self::YChannelSelector,
            "baseFrequency" => Self::BaseFrequency,
            "numOctaves" => Self::NumOctaves,
            "seed" => Self::Seed,
            "stitchTiles" => Self::StitchTiles,
            "radius" => Self::Radius,
            "operator" => Self::Operator,
            "k1" => Self::K1,
            "k2" => Self::K2,
            "k3" => Self::K3,
            "k4" => Self::K4,
            "preserveAlpha" => Self::PreserveAlpha,
            "z" => Self::Z,

            "attributeName" => Self::AttributeName,
            "attributeType" => Self::AttributeType,
            "from" => Self::From,
            "to" => Self::To,
            "by" => Self::By,
            "calcMode" => Self::CalcMode,
            "keyTimes" => Self::KeyTimes,
            "keySplines" => Self::KeySplines,
            "dur" => Self::Dur,
            "begin" => Self::Begin,
            "end" => Self::End,
            "min" => Self::Min,
            "max" => Self::Max,
            "restart" => Self::Restart,
            "repeatCount" => Self::RepeatCount,
            "repeatDur" => Self::RepeatDur,
            "additive" => Self::Additive,
            "accumulate" => Self::Accumulate,
            "keyPoints" => Self::KeyPoints,
            "origin" => Self::Origin,
            "path" => Self::Path,

            "crossorigin" => Self::Crossorigin,

            "target" => Self::Target,
            "download" => Self::Download,
            "rel" => Self::Rel,
            "hreflang" => Self::Hreflang,

            "startOffset" => Self::StartOffset,
            "method" => Self::Method,
            "spacing" => Self::Spacing,
            "side" => Self::Side,

            "clipPathUnits" => Self::ClipPathUnits,
            "maskUnits" => Self::MaskUnits,
            "maskContentUnits" => Self::MaskContentUnits,

            "baseProfile" => Self::BaseProfile,
            "version" => Self::Version,

            "horiz-origin-x" => Self::HorizOriginX,
            "horiz-origin-y" => Self::HorizOriginY,
            "horiz-adv-x" => Self::HorizAdvX,
            "vert-origin-x" => Self::VertOriginX,
            "vert-origin-y" => Self::VertOriginY,
            "vert-adv-y" => Self::VertAdvY,
            "unicode" => Self::Unicode,
            "glyph-name" => Self::GlyphName,
            "orientation" => Self::Orientation,
            "arabic-form" => Self::ArabicForm,
            "u1" => Self::U1,
            "g1" => Self::G1,
            "u2" => Self::U2,
            "g2" => Self::G2,
            "k" => Self::K,
            "glyphRef" => Self::GlyphRef,
            "format" => Self::Format,

            "unicode-range" => Self::UnicodeRange,
            "units-per-em" => Self::UnitsPerEm,
            "panose-1" => Self::Panose1,
            "stemv" => Self::Stemv,
            "stemh" => Self::Stemh,
            "cap-height" => Self::CapHeight,
            "x-height" => Self::XHeight,
            "accent-height" => Self::AccentHeight,
            "ascent" => Self::Ascent,
            "descent" => Self::Descent,
            "widths" => Self::Widths,
            "bbox" => Self::Bbox,
            "ideographic" => Self::Ideographic,
            "alphabetic" => Self::Alphabetic,
            "mathematical" => Self::Mathematical,
            "hanging" => Self::Hanging,
            "v-ideographic" => Self::VIdeographic,
            "v-alphabetic" => Self::VAlphabetic,
            "v-mathematical" => Self::VMathematical,
            "v-hanging" => Self::VHanging,
            "underline-position" => Self::UnderlinePosition,
            "underline-thickness" => Self::UnderlineThickness,
            "strikethrough-position" => Self::StrikethroughPosition,
            "strikethrough-thickness" => Self::StrikethroughThickness,
            "overline-position" => Self::OverlinePosition,
            "overline-thickness" => Self::OverlineThickness,
            "string" => Self::String,
            "name" => Self::Name,

            "local" => Self::Local,
            "rendering-intent" => Self::RenderingIntent,

            "media" => Self::Media,
            "title" => Self::Title,

            "ping" => Self::Ping,
            "referrerpolicy" => Self::Referrerpolicy,

            "playbackorder" => Self::Playbackorder,
            "timelinebegin" => Self::Timelinebegin,

            "externalResourcesRequired" => Self::ExternalResourcesRequired,
            "contentScriptType" => Self::ContentScriptType,
            "contentStyleType" => Self::ContentStyleType,
            "filterRes" => Self::FilterRes,
            "viewTarget" => Self::ViewTarget,

            "onabort" => Self::Onabort,
            "oncancel" => Self::Oncancel,
            "oncanplay" => Self::Oncanplay,
            "oncanplaythrough" => Self::Oncanplaythrough,
            "onchange" => Self::Onchange,
            "onclick" => Self::Onclick,
            "onclose" => Self::Onclose,
            "oncopy" => Self::Oncopy,
            "oncuechange" => Self::Oncuechange,
            "oncut" => Self::Oncut,
            "ondblclick" => Self::Ondblclick,
            "ondrag" => Self::Ondrag,
            "ondragend" => Self::Ondragend,
            "ondragenter" => Self::Ondragenter,
            "ondragexit" => Self::Ondragexit,
            "ondragleave" => Self::Ondragleave,
            "ondragover" => Self::Ondragover,
            "ondragstart" => Self::Ondragstart,
            "ondrop" => Self::Ondrop,
            "ondurationchange" => Self::Ondurationchange,
            "onemptied" => Self::Onemptied,
            "onended" => Self::Onended,
            "onerror" => Self::Onerror,
            "onfocus" => Self::Onfocus,
            "oninput" => Self::Oninput,
            "oninvalid" => Self::Oninvalid,
            "onkeydown" => Self::Onkeydown,
            "onkeypress" => Self::Onkeypress,
            "onkeyup" => Self::Onkeyup,
            "onload" => Self::Onload,
            "onloadeddata" => Self::Onloadeddata,
            "onloadedmetadata" => Self::Onloadedmetadata,
            "onloadstart" => Self::Onloadstart,
            "onmousedown" => Self::Onmousedown,
            "onmouseenter" => Self::Onmouseenter,
            "onmouseleave" => Self::Onmouseleave,
            "onmousemove" => Self::Onmousemove,
            "onmouseout" => Self::Onmouseout,
            "onmouseover" => Self::Onmouseover,
            "onmouseup" => Self::Onmouseup,
            "onpaste" => Self::Onpaste,
            "onpause" => Self::Onpause,
            "onplay" => Self::Onplay,
            "onplaying" => Self::Onplaying,
            "onprogress" => Self::Onprogress,
            "onratechange" => Self::Onratechange,
            "onreset" => Self::Onreset,
            "onresize" => Self::Onresize,
            "onscroll" => Self::Onscroll,
            "onseeked" => Self::Onseeked,
            "onseeking" => Self::Onseeking,
            "onselect" => Self::Onselect,
            "onshow" => Self::Onshow,
            "onstalled" => Self::Onstalled,
            "onsubmit" => Self::Onsubmit,
            "onsuspend" => Self::Onsuspend,
            "ontimeupdate" => Self::Ontimeupdate,
            "ontoggle" => Self::Ontoggle,
            "onvolumechange" => Self::Onvolumechange,
            "onwaiting" => Self::Onwaiting,
            "onwheel" => Self::Onwheel,

            "onactivate" => Self::Onactivate,
            "onfocusin" => Self::Onfocusin,
            "onfocusout" => Self::Onfocusout,
            "onzoom" => Self::Onzoom,

            "onbegin" => Self::Onbegin,
            "onend" => Self::Onend,
            "onrepeat" => Self::Onrepeat,

            "onafterprint" => Self::Onafterprint,
            "onbeforeprint" => Self::Onbeforeprint,
            "onhashchange" => Self::Onhashchange,
            "onmessage" => Self::Onmessage,
            "onoffline" => Self::Onoffline,
            "ononline" => Self::Ononline,
            "onpagehide" => Self::Onpagehide,
            "onpageshow" => Self::Onpageshow,
            "onpopstate" => Self::Onpopstate,
            "onstorage" => Self::Onstorage,
            "onunload" => Self::Onunload,

            "onauxclick" => Self::Onauxclick,
            "onbeforeinput" => Self::Onbeforeinput,
            "onbeforematch" => Self::Onbeforematch,
            "onbeforetoggle" => Self::Onbeforetoggle,
            "onblur" => Self::Onblur,
            "oncommand" => Self::Oncommand,
            "oncontextlost" => Self::Oncontextlost,
            "oncontextmenu" => Self::Oncontextmenu,
            "oncontextrestored" => Self::Oncontextrestored,
            "onformdata" => Self::Onformdata,
            "onscrollend" => Self::Onscrollend,
            "onsecuritypolicyviolation" => Self::Onsecuritypolicyviolation,
            "onslotchange" => Self::Onslotchange,

            "ongotpointercapture" => Self::Ongotpointercapture,
            "onlostpointercapture" => Self::Onlostpointercapture,
            "onpointercancel" => Self::Onpointercancel,
            "onpointerdown" => Self::Onpointerdown,
            "onpointerenter" => Self::Onpointerenter,
            "onpointerleave" => Self::Onpointerleave,
            "onpointermove" => Self::Onpointermove,
            "onpointerout" => Self::Onpointerout,
            "onpointerover" => Self::Onpointerover,
            "onpointerrawupdate" => Self::Onpointerrawupdate,
            "onpointerup" => Self::Onpointerup,

            "ontouchcancel" => Self::Ontouchcancel,
            "ontouchend" => Self::Ontouchend,
            "ontouchmove" => Self::Ontouchmove,
            "ontouchstart" => Self::Ontouchstart,

            "onanimationcancel" => Self::Onanimationcancel,
            "onanimationend" => Self::Onanimationend,
            "onanimationiteration" => Self::Onanimationiteration,
            "onanimationstart" => Self::Onanimationstart,
            "ontransitioncancel" => Self::Ontransitioncancel,
            "ontransitionend" => Self::Ontransitionend,
            "ontransitionrun" => Self::Ontransitionrun,
            "ontransitionstart" => Self::Ontransitionstart,

            "onselectionchange" => Self::Onselectionchange,
            "onselectstart" => Self::Onselectstart,

            "onbeforeunload" => Self::Onbeforeunload,
            "onlanguagechange" => Self::Onlanguagechange,
            "onmessageerror" => Self::Onmessageerror,
            "onpagereveal" => Self::Onpagereveal,
            "onpageswap" => Self::Onpageswap,
            "onrejectionhandled" => Self::Onrejectionhandled,
            "onunhandledrejection" => Self::Onunhandledrejection,

            _ => return None,
        })
    }

    /// The exact, case-sensitive authored attribute name, spelled exactly
    /// as the specification authors it (for example `"stroke-width"`,
    /// `"xlink:href"`, `"pathLength"`).
    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::Class => "class",
            Self::Style => "style",
            Self::Lang => "lang",
            Self::XmlLang => "xml:lang",
            Self::XmlSpace => "xml:space",
            Self::XmlBase => "xml:base",
            Self::XmlId => "xml:id",
            Self::Tabindex => "tabindex",
            Self::Autofocus => "autofocus",
            Self::Slot => "slot",
            Self::Role => "role",

            Self::RequiredFeatures => "requiredFeatures",
            Self::RequiredExtensions => "requiredExtensions",
            Self::SystemLanguage => "systemLanguage",

            Self::AlignmentBaseline => "alignment-baseline",
            Self::BaselineShift => "baseline-shift",
            Self::Clip => "clip",
            Self::ClipPath => "clip-path",
            Self::ClipRule => "clip-rule",
            Self::Color => "color",
            Self::ColorInterpolation => "color-interpolation",
            Self::ColorInterpolationFilters => "color-interpolation-filters",
            Self::ColorProfile => "color-profile",
            Self::ColorRendering => "color-rendering",
            Self::Cursor => "cursor",
            Self::Direction => "direction",
            Self::Display => "display",
            Self::DominantBaseline => "dominant-baseline",
            Self::EnableBackground => "enable-background",
            Self::Fill => "fill",
            Self::FillOpacity => "fill-opacity",
            Self::FillRule => "fill-rule",
            Self::Filter => "filter",
            Self::FloodColor => "flood-color",
            Self::FloodOpacity => "flood-opacity",
            Self::Font => "font",
            Self::FontFamily => "font-family",
            Self::FontSize => "font-size",
            Self::FontSizeAdjust => "font-size-adjust",
            Self::FontStretch => "font-stretch",
            Self::FontStyle => "font-style",
            Self::FontVariant => "font-variant",
            Self::FontWeight => "font-weight",
            Self::FontKerning => "font-kerning",
            Self::GlyphOrientationHorizontal => "glyph-orientation-horizontal",
            Self::GlyphOrientationVertical => "glyph-orientation-vertical",
            Self::ImageRendering => "image-rendering",
            Self::Kerning => "kerning",
            Self::LetterSpacing => "letter-spacing",
            Self::LightingColor => "lighting-color",
            Self::Marker => "marker",
            Self::MarkerEnd => "marker-end",
            Self::MarkerMid => "marker-mid",
            Self::MarkerStart => "marker-start",
            Self::Mask => "mask",
            Self::Opacity => "opacity",
            Self::Overflow => "overflow",
            Self::PointerEvents => "pointer-events",
            Self::ShapeRendering => "shape-rendering",
            Self::StopColor => "stop-color",
            Self::StopOpacity => "stop-opacity",
            Self::Stroke => "stroke",
            Self::StrokeDasharray => "stroke-dasharray",
            Self::StrokeDashoffset => "stroke-dashoffset",
            Self::StrokeLinecap => "stroke-linecap",
            Self::StrokeLinejoin => "stroke-linejoin",
            Self::StrokeMiterlimit => "stroke-miterlimit",
            Self::StrokeOpacity => "stroke-opacity",
            Self::StrokeWidth => "stroke-width",
            Self::TextAnchor => "text-anchor",
            Self::TextDecoration => "text-decoration",
            Self::TextRendering => "text-rendering",
            Self::UnicodeBidi => "unicode-bidi",
            Self::Visibility => "visibility",
            Self::WordSpacing => "word-spacing",
            Self::WritingMode => "writing-mode",

            Self::PaintOrder => "paint-order",
            Self::VectorEffect => "vector-effect",
            Self::Transform => "transform",
            Self::TransformOrigin => "transform-origin",
            Self::TransformBox => "transform-box",
            Self::TextOverflow => "text-overflow",
            Self::WhiteSpace => "white-space",
            Self::MaskType => "mask-type",
            Self::Isolation => "isolation",
            Self::MixBlendMode => "mix-blend-mode",
            Self::D => "d",

            Self::X => "x",
            Self::Y => "y",
            Self::Width => "width",
            Self::Height => "height",
            Self::R => "r",
            Self::Rx => "rx",
            Self::Ry => "ry",
            Self::Cx => "cx",
            Self::Cy => "cy",
            Self::X1 => "x1",
            Self::Y1 => "y1",
            Self::X2 => "x2",
            Self::Y2 => "y2",
            Self::Points => "points",
            Self::PathLength => "pathLength",
            Self::Dx => "dx",
            Self::Dy => "dy",
            Self::Rotate => "rotate",
            Self::TextLength => "textLength",
            Self::LengthAdjust => "lengthAdjust",
            Self::Fr => "fr",
            Self::Fx => "fx",
            Self::Fy => "fy",

            Self::ViewBox => "viewBox",
            Self::PreserveAspectRatio => "preserveAspectRatio",
            Self::ZoomAndPan => "zoomAndPan",

            Self::Href => "href",
            Self::XlinkHref => "xlink:href",
            Self::XlinkShow => "xlink:show",
            Self::XlinkActuate => "xlink:actuate",
            Self::XlinkType => "xlink:type",
            Self::XlinkTitle => "xlink:title",
            Self::XlinkArcrole => "xlink:arcrole",
            Self::XlinkRole => "xlink:role",

            Self::GradientUnits => "gradientUnits",
            Self::GradientTransform => "gradientTransform",
            Self::SpreadMethod => "spreadMethod",
            Self::Offset => "offset",
            Self::PatternUnits => "patternUnits",
            Self::PatternContentUnits => "patternContentUnits",
            Self::PatternTransform => "patternTransform",

            Self::MarkerUnits => "markerUnits",
            Self::MarkerWidth => "markerWidth",
            Self::MarkerHeight => "markerHeight",
            Self::RefX => "refX",
            Self::RefY => "refY",
            Self::Orient => "orient",

            Self::In => "in",
            Self::In2 => "in2",
            Self::Result => "result",
            Self::StdDeviation => "stdDeviation",
            Self::FilterUnits => "filterUnits",
            Self::PrimitiveUnits => "primitiveUnits",
            Self::Mode => "mode",
            Self::Type => "type",
            Self::Values => "values",
            Self::TableValues => "tableValues",
            Self::Slope => "slope",
            Self::Intercept => "intercept",
            Self::Amplitude => "amplitude",
            Self::Exponent => "exponent",
            Self::Order => "order",
            Self::KernelMatrix => "kernelMatrix",
            Self::Divisor => "divisor",
            Self::Bias => "bias",
            Self::TargetX => "targetX",
            Self::TargetY => "targetY",
            Self::EdgeMode => "edgeMode",
            Self::KernelUnitLength => "kernelUnitLength",
            Self::SurfaceScale => "surfaceScale",
            Self::DiffuseConstant => "diffuseConstant",
            Self::SpecularConstant => "specularConstant",
            Self::SpecularExponent => "specularExponent",
            Self::Azimuth => "azimuth",
            Self::Elevation => "elevation",
            Self::PointsAtX => "pointsAtX",
            Self::PointsAtY => "pointsAtY",
            Self::PointsAtZ => "pointsAtZ",
            Self::LimitingConeAngle => "limitingConeAngle",
            Self::Scale => "scale",
            Self::XChannelSelector => "xChannelSelector",
            Self::YChannelSelector => "yChannelSelector",
            Self::BaseFrequency => "baseFrequency",
            Self::NumOctaves => "numOctaves",
            Self::Seed => "seed",
            Self::StitchTiles => "stitchTiles",
            Self::Radius => "radius",
            Self::Operator => "operator",
            Self::K1 => "k1",
            Self::K2 => "k2",
            Self::K3 => "k3",
            Self::K4 => "k4",
            Self::PreserveAlpha => "preserveAlpha",
            Self::Z => "z",

            Self::AttributeName => "attributeName",
            Self::AttributeType => "attributeType",
            Self::From => "from",
            Self::To => "to",
            Self::By => "by",
            Self::CalcMode => "calcMode",
            Self::KeyTimes => "keyTimes",
            Self::KeySplines => "keySplines",
            Self::Dur => "dur",
            Self::Begin => "begin",
            Self::End => "end",
            Self::Min => "min",
            Self::Max => "max",
            Self::Restart => "restart",
            Self::RepeatCount => "repeatCount",
            Self::RepeatDur => "repeatDur",
            Self::Additive => "additive",
            Self::Accumulate => "accumulate",
            Self::KeyPoints => "keyPoints",
            Self::Origin => "origin",
            Self::Path => "path",

            Self::Crossorigin => "crossorigin",

            Self::Target => "target",
            Self::Download => "download",
            Self::Rel => "rel",
            Self::Hreflang => "hreflang",

            Self::StartOffset => "startOffset",
            Self::Method => "method",
            Self::Spacing => "spacing",
            Self::Side => "side",

            Self::ClipPathUnits => "clipPathUnits",
            Self::MaskUnits => "maskUnits",
            Self::MaskContentUnits => "maskContentUnits",

            Self::BaseProfile => "baseProfile",
            Self::Version => "version",

            Self::HorizOriginX => "horiz-origin-x",
            Self::HorizOriginY => "horiz-origin-y",
            Self::HorizAdvX => "horiz-adv-x",
            Self::VertOriginX => "vert-origin-x",
            Self::VertOriginY => "vert-origin-y",
            Self::VertAdvY => "vert-adv-y",
            Self::Unicode => "unicode",
            Self::GlyphName => "glyph-name",
            Self::Orientation => "orientation",
            Self::ArabicForm => "arabic-form",
            Self::U1 => "u1",
            Self::G1 => "g1",
            Self::U2 => "u2",
            Self::G2 => "g2",
            Self::K => "k",
            Self::GlyphRef => "glyphRef",
            Self::Format => "format",

            Self::UnicodeRange => "unicode-range",
            Self::UnitsPerEm => "units-per-em",
            Self::Panose1 => "panose-1",
            Self::Stemv => "stemv",
            Self::Stemh => "stemh",
            Self::CapHeight => "cap-height",
            Self::XHeight => "x-height",
            Self::AccentHeight => "accent-height",
            Self::Ascent => "ascent",
            Self::Descent => "descent",
            Self::Widths => "widths",
            Self::Bbox => "bbox",
            Self::Ideographic => "ideographic",
            Self::Alphabetic => "alphabetic",
            Self::Mathematical => "mathematical",
            Self::Hanging => "hanging",
            Self::VIdeographic => "v-ideographic",
            Self::VAlphabetic => "v-alphabetic",
            Self::VMathematical => "v-mathematical",
            Self::VHanging => "v-hanging",
            Self::UnderlinePosition => "underline-position",
            Self::UnderlineThickness => "underline-thickness",
            Self::StrikethroughPosition => "strikethrough-position",
            Self::StrikethroughThickness => "strikethrough-thickness",
            Self::OverlinePosition => "overline-position",
            Self::OverlineThickness => "overline-thickness",
            Self::String => "string",
            Self::Name => "name",

            Self::Local => "local",
            Self::RenderingIntent => "rendering-intent",

            Self::Media => "media",
            Self::Title => "title",

            Self::Ping => "ping",
            Self::Referrerpolicy => "referrerpolicy",

            Self::Playbackorder => "playbackorder",
            Self::Timelinebegin => "timelinebegin",

            Self::ExternalResourcesRequired => "externalResourcesRequired",
            Self::ContentScriptType => "contentScriptType",
            Self::ContentStyleType => "contentStyleType",
            Self::FilterRes => "filterRes",
            Self::ViewTarget => "viewTarget",

            Self::Onabort => "onabort",
            Self::Oncancel => "oncancel",
            Self::Oncanplay => "oncanplay",
            Self::Oncanplaythrough => "oncanplaythrough",
            Self::Onchange => "onchange",
            Self::Onclick => "onclick",
            Self::Onclose => "onclose",
            Self::Oncopy => "oncopy",
            Self::Oncuechange => "oncuechange",
            Self::Oncut => "oncut",
            Self::Ondblclick => "ondblclick",
            Self::Ondrag => "ondrag",
            Self::Ondragend => "ondragend",
            Self::Ondragenter => "ondragenter",
            Self::Ondragexit => "ondragexit",
            Self::Ondragleave => "ondragleave",
            Self::Ondragover => "ondragover",
            Self::Ondragstart => "ondragstart",
            Self::Ondrop => "ondrop",
            Self::Ondurationchange => "ondurationchange",
            Self::Onemptied => "onemptied",
            Self::Onended => "onended",
            Self::Onerror => "onerror",
            Self::Onfocus => "onfocus",
            Self::Oninput => "oninput",
            Self::Oninvalid => "oninvalid",
            Self::Onkeydown => "onkeydown",
            Self::Onkeypress => "onkeypress",
            Self::Onkeyup => "onkeyup",
            Self::Onload => "onload",
            Self::Onloadeddata => "onloadeddata",
            Self::Onloadedmetadata => "onloadedmetadata",
            Self::Onloadstart => "onloadstart",
            Self::Onmousedown => "onmousedown",
            Self::Onmouseenter => "onmouseenter",
            Self::Onmouseleave => "onmouseleave",
            Self::Onmousemove => "onmousemove",
            Self::Onmouseout => "onmouseout",
            Self::Onmouseover => "onmouseover",
            Self::Onmouseup => "onmouseup",
            Self::Onpaste => "onpaste",
            Self::Onpause => "onpause",
            Self::Onplay => "onplay",
            Self::Onplaying => "onplaying",
            Self::Onprogress => "onprogress",
            Self::Onratechange => "onratechange",
            Self::Onreset => "onreset",
            Self::Onresize => "onresize",
            Self::Onscroll => "onscroll",
            Self::Onseeked => "onseeked",
            Self::Onseeking => "onseeking",
            Self::Onselect => "onselect",
            Self::Onshow => "onshow",
            Self::Onstalled => "onstalled",
            Self::Onsubmit => "onsubmit",
            Self::Onsuspend => "onsuspend",
            Self::Ontimeupdate => "ontimeupdate",
            Self::Ontoggle => "ontoggle",
            Self::Onvolumechange => "onvolumechange",
            Self::Onwaiting => "onwaiting",
            Self::Onwheel => "onwheel",

            Self::Onactivate => "onactivate",
            Self::Onfocusin => "onfocusin",
            Self::Onfocusout => "onfocusout",
            Self::Onzoom => "onzoom",

            Self::Onbegin => "onbegin",
            Self::Onend => "onend",
            Self::Onrepeat => "onrepeat",

            Self::Onafterprint => "onafterprint",
            Self::Onbeforeprint => "onbeforeprint",
            Self::Onhashchange => "onhashchange",
            Self::Onmessage => "onmessage",
            Self::Onoffline => "onoffline",
            Self::Ononline => "ononline",
            Self::Onpagehide => "onpagehide",
            Self::Onpageshow => "onpageshow",
            Self::Onpopstate => "onpopstate",
            Self::Onstorage => "onstorage",
            Self::Onunload => "onunload",

            Self::Onauxclick => "onauxclick",
            Self::Onbeforeinput => "onbeforeinput",
            Self::Onbeforematch => "onbeforematch",
            Self::Onbeforetoggle => "onbeforetoggle",
            Self::Onblur => "onblur",
            Self::Oncommand => "oncommand",
            Self::Oncontextlost => "oncontextlost",
            Self::Oncontextmenu => "oncontextmenu",
            Self::Oncontextrestored => "oncontextrestored",
            Self::Onformdata => "onformdata",
            Self::Onscrollend => "onscrollend",
            Self::Onsecuritypolicyviolation => "onsecuritypolicyviolation",
            Self::Onslotchange => "onslotchange",

            Self::Ongotpointercapture => "ongotpointercapture",
            Self::Onlostpointercapture => "onlostpointercapture",
            Self::Onpointercancel => "onpointercancel",
            Self::Onpointerdown => "onpointerdown",
            Self::Onpointerenter => "onpointerenter",
            Self::Onpointerleave => "onpointerleave",
            Self::Onpointermove => "onpointermove",
            Self::Onpointerout => "onpointerout",
            Self::Onpointerover => "onpointerover",
            Self::Onpointerrawupdate => "onpointerrawupdate",
            Self::Onpointerup => "onpointerup",

            Self::Ontouchcancel => "ontouchcancel",
            Self::Ontouchend => "ontouchend",
            Self::Ontouchmove => "ontouchmove",
            Self::Ontouchstart => "ontouchstart",

            Self::Onanimationcancel => "onanimationcancel",
            Self::Onanimationend => "onanimationend",
            Self::Onanimationiteration => "onanimationiteration",
            Self::Onanimationstart => "onanimationstart",
            Self::Ontransitioncancel => "ontransitioncancel",
            Self::Ontransitionend => "ontransitionend",
            Self::Ontransitionrun => "ontransitionrun",
            Self::Ontransitionstart => "ontransitionstart",

            Self::Onselectionchange => "onselectionchange",
            Self::Onselectstart => "onselectstart",

            Self::Onbeforeunload => "onbeforeunload",
            Self::Onlanguagechange => "onlanguagechange",
            Self::Onmessageerror => "onmessageerror",
            Self::Onpagereveal => "onpagereveal",
            Self::Onpageswap => "onpageswap",
            Self::Onrejectionhandled => "onrejectionhandled",
            Self::Onunhandledrejection => "onunhandledrejection",
        }
    }
}

impl fmt::Display for AttrId {
    /// Writes the exact, case-sensitive authored attribute name (see
    /// [`Self::as_str`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_lists_every_variant_exactly_once() {
        assert_eq!(AttrId::ALL.len(), 399, "399 attribute names total");
        let mut seen = std::collections::HashSet::new();
        for id in AttrId::ALL {
            assert!(seen.insert(*id), "{id:?} listed more than once in ALL");
        }
    }

    #[test]
    fn a_new_variant_does_not_renumber_the_others() {
        for (number, &id) in AttrId::ALL.iter().enumerate() {
            assert_eq!(id as usize, number, "{id:?}");
        }
        assert_eq!(AttrId::Role as usize, 10);
        assert_eq!(AttrId::Version as usize, 215, "the last one of 0.2.0");
    }

    #[test]
    fn from_name_as_str_round_trip_every_attribute() {
        for &id in AttrId::ALL {
            let name = id.as_str();
            assert_eq!(
                AttrId::from_name(name),
                Some(id),
                "round trip failed for {id:?} ({name:?})"
            );
        }
    }

    #[test]
    fn as_str_returns_unique_names_for_every_variant() {
        let mut seen = std::collections::HashSet::new();
        for &id in AttrId::ALL {
            assert!(
                seen.insert(id.as_str()),
                "{:?} duplicates the name {:?} already produced by another variant",
                id,
                id.as_str()
            );
        }
    }

    #[test]
    fn as_str_matches_exact_spec_casing() {
        assert_eq!(AttrId::StrokeWidth.as_str(), "stroke-width");
        assert_eq!(AttrId::XlinkHref.as_str(), "xlink:href");
        assert_eq!(AttrId::XmlLang.as_str(), "xml:lang");
        assert_eq!(AttrId::PathLength.as_str(), "pathLength");
        assert_eq!(AttrId::ViewBox.as_str(), "viewBox");
        assert_eq!(AttrId::PreserveAspectRatio.as_str(), "preserveAspectRatio");
        assert_eq!(AttrId::KernelUnitLength.as_str(), "kernelUnitLength");
    }

    #[test]
    fn from_name_is_case_sensitive() {
        assert_eq!(AttrId::from_name("STROKE-WIDTH"), None);
        assert_eq!(AttrId::from_name("Stroke-Width"), None);
        assert_eq!(AttrId::from_name("XLINK:HREF"), None);
        assert_eq!(AttrId::from_name("stroke-width"), Some(AttrId::StrokeWidth));
    }

    #[test]
    fn from_name_distinguishes_href_from_xlink_href() {
        assert_eq!(AttrId::from_name("href"), Some(AttrId::Href));
        assert_eq!(AttrId::from_name("xlink:href"), Some(AttrId::XlinkHref));
        assert_ne!(AttrId::Href, AttrId::XlinkHref);
    }

    #[test]
    fn from_name_rejects_unknown_names() {
        assert_eq!(AttrId::from_name(""), None);
        assert_eq!(AttrId::from_name("data-foo"), None);
        assert_eq!(AttrId::from_name("aria-label"), None);
        assert_eq!(AttrId::from_name("nonexistent-attribute"), None);
    }

    #[test]
    fn from_name_knows_the_event_attributes_one_by_one() {
        for (name, id) in [
            ("onclick", AttrId::Onclick),
            ("onload", AttrId::Onload),
            ("onbegin", AttrId::Onbegin),
            ("onzoom", AttrId::Onzoom),
            // Not in the index of SVG 2, which is older than they are.
            ("onblur", AttrId::Onblur),
            ("onpointerdown", AttrId::Onpointerdown),
            ("ontransitionend", AttrId::Ontransitionend),
        ] {
            assert_eq!(AttrId::from_name(name), Some(id), "{name}");
        }
        for name in ["onclik", "on", "onClick", "onfoo", "onwebkitanimationend"] {
            assert_eq!(AttrId::from_name(name), None, "{name}");
        }
    }

    #[test]
    fn from_name_knows_the_attributes_of_svg_fonts() {
        for (name, id) in [
            ("unicode", AttrId::Unicode),
            ("glyph-name", AttrId::GlyphName),
            ("horiz-adv-x", AttrId::HorizAdvX),
            ("unicode-range", AttrId::UnicodeRange),
            ("units-per-em", AttrId::UnitsPerEm),
            ("panose-1", AttrId::Panose1),
            ("v-alphabetic", AttrId::VAlphabetic),
            ("u1", AttrId::U1),
            ("k", AttrId::K),
            ("glyphRef", AttrId::GlyphRef),
        ] {
            assert_eq!(AttrId::from_name(name), Some(id), "{name}");
        }
        for name in ["glyphName", "unicode_range", "u3", "K", "glyphref"] {
            assert_eq!(AttrId::from_name(name), None, "{name}");
        }
    }

    #[test]
    fn from_name_knows_xml_id_and_the_attributes_of_style() {
        assert_eq!(AttrId::from_name("xml:id"), Some(AttrId::XmlId));
        assert_eq!(AttrId::from_name("media"), Some(AttrId::Media));
        assert_eq!(AttrId::from_name("title"), Some(AttrId::Title));
        assert_eq!(AttrId::from_name("xml:title"), None);
    }

    #[test]
    fn display_matches_as_str() {
        assert_eq!(AttrId::StrokeWidth.to_string(), "stroke-width");
        assert_eq!(AttrId::XlinkHref.to_string(), "xlink:href");
    }

    #[test]
    fn collision_variants_are_single_variants_shared_across_domains() {
        // `fill`: presentation paint AND SMIL freeze/remove, one variant.
        assert_eq!(AttrId::from_name("fill"), Some(AttrId::Fill));
        // `type`: shared by script/style/feColorMatrix/feFuncX/feTurbulence/
        // animateTransform/`a`, one variant.
        assert_eq!(AttrId::from_name("type"), Some(AttrId::Type));
        // `offset`: shared by `stop` and feFuncX, one variant.
        assert_eq!(AttrId::from_name("offset"), Some(AttrId::Offset));
        // `rotate`: shared by text positioning and animateMotion, one variant.
        assert_eq!(AttrId::from_name("rotate"), Some(AttrId::Rotate));
        // `operator`: shared by feComposite and feMorphology, one variant.
        assert_eq!(AttrId::from_name("operator"), Some(AttrId::Operator));
        // `d`: path geometry attribute and (SVG 2) CSS property, one variant.
        assert_eq!(AttrId::from_name("d"), Some(AttrId::D));
        // `path`: animateMotion's path data and textPath's inline path data.
        assert_eq!(AttrId::from_name("path"), Some(AttrId::Path));
    }
}
