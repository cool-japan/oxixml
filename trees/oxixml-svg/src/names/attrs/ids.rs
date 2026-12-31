//! The [`AttrId`] enum: every SVG attribute name. The look-up by name and
//! the exact spelling are in `lookup`.

/// One SVG attribute name, spanning the union of the SVG 1.1 Second
/// Edition and SVG 2 attribute vocabularies (399 names total): core, XML
/// global, conditional-processing, presentation (property-mirroring),
/// geometry, viewport, `href`/`xlink:*`, gradient/pattern, marker,
/// filter (common and per-primitive), animation, SVG fonts and font
/// descriptors, event attributes, and a handful of element-specific
/// attributes (`a`'s `target`/`download`/`rel`/`hreflang`, `textPath`'s
/// `startOffset`/`method`/`spacing`/`side`, `use`/`image`/`script`'s
/// `crossorigin`, `style`'s `media`/`title`).
///
/// See the [module documentation](crate::names::attrs) for the "one authored name, one
/// variant" invariant this enum holds to, for the small number of
/// variants sourced from this crate's mission brief rather than the
/// specification catalog directly, and for the source of the event
/// attributes.
///
/// Marked `#[non_exhaustive]` for the same forward-compatibility reason as
/// [`crate::names::elements::ElementId`]: matches from outside this crate
/// must carry a wildcard arm.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AttrId {
    // ---- 2.1 Core attributes ----
    /// `id` — a document-wide-unique identifier, the target of IRI
    /// fragment references.
    Id,
    /// `class` — a space-separated list of CSS class names.
    Class,
    /// `style` — an inline CSS declaration list; highest normal-priority
    /// cascade tier (see [`crate::style`]).
    Style,
    /// `lang` — SVG 2's HTML-aligned global language attribute, mirroring
    /// `xml:lang`.
    Lang,
    /// `xml:lang` — an RFC 5646 language tag (XML global attribute).
    XmlLang,
    /// `xml:space` — `default | preserve` white space handling. Deprecated
    /// in SVG 2, superseded by the CSS `white-space` property.
    XmlSpace,
    /// `xml:base` — establishes the base URI for relative-reference
    /// resolution within the subtree (XML Base).
    XmlBase,
    /// `tabindex` — SVG 2's HTML-aligned keyboard focus order.
    Tabindex,
    /// `autofocus` — SVG 2's HTML-aligned auto-focus-on-load flag.
    Autofocus,
    /// `slot` — SVG 2's HTML-aligned shadow-DOM slot assignment.
    Slot,
    /// `role` — SVG 2's HTML-aligned ARIA role override.
    Role,

    // ---- 2.2 Conditional processing attributes ----
    /// `requiredFeatures` — a feature-string conditional-processing test.
    /// Removed in SVG 2: feature strings were never interoperable.
    RequiredFeatures,
    /// `requiredExtensions` — an extension-URI conditional-processing
    /// test. Retained in SVG 2.
    RequiredExtensions,
    /// `systemLanguage` — a user-language conditional-processing test.
    /// Retained in SVG 2.
    SystemLanguage,

    // ---- 2.3 Presentation properties (SVG 1.1 propidx table) ----
    /// `alignment-baseline` — aligns a text run to a baseline relative to
    /// its parent text content element.
    AlignmentBaseline,
    /// `baseline-shift` — shifts a text run's dominant baseline (for
    /// example for subscript/superscript).
    BaselineShift,
    /// `clip` — a CSS2 `rect()`-based clipping region. Deprecated in favor
    /// of `clip-path`.
    Clip,
    /// `clip-path` — references a `clipPath` element (or, in SVG 2, a CSS
    /// basic shape) that clips the element's rendering.
    ClipPath,
    /// `clip-rule` — the fill rule (`nonzero`/`evenodd`) used when a shape
    /// is itself the content of a `clipPath`.
    ClipRule,
    /// `color` — the value `currentColor` resolves to.
    Color,
    /// `color-interpolation` — the color space (`sRGB`/`linearRGB`) used
    /// for gradient and animation color interpolation.
    ColorInterpolation,
    /// `color-interpolation-filters` — the color space used internally by
    /// filter primitives.
    ColorInterpolationFilters,
    /// `color-profile` — selects an ICC color profile for raster image
    /// elements. Removed in SVG 2 along with the `color-profile` element.
    ColorProfile,
    /// `color-rendering` — a rendering-quality-vs-speed hint for color
    /// computations.
    ColorRendering,
    /// `cursor` — selects the pointer cursor shown over the element.
    Cursor,
    /// `direction` — the base text direction (`ltr`/`rtl`), interacting
    /// with `unicode-bidi`.
    Direction,
    /// `display` — controls whether the element (and its subtree)
    /// participates in rendering at all.
    Display,
    /// `dominant-baseline` — the dominant baseline used to align text
    /// within a line.
    DominantBaseline,
    /// `enable-background` — declared a background image accumulation
    /// region for `BackgroundImage`/`BackgroundAlpha` filter inputs.
    /// Removed in SVG 2 along with those filter input values.
    EnableBackground,
    /// `fill` — **name-collision variant.** As a presentation property,
    /// the paint used to fill a shape or text run. As a SMIL animation
    /// attribute (on `animate`/`set`/`animateMotion`/`animateTransform`/
    /// `animateColor`), the freeze-vs-remove behavior after the active
    /// duration ends. See the [module documentation](super).
    Fill,
    /// `fill-opacity` — the opacity of the fill paint, independent of
    /// `opacity`.
    FillOpacity,
    /// `fill-rule` — the algorithm (`nonzero`/`evenodd`) used to determine
    /// a shape's interior.
    FillRule,
    /// `filter` — references a `filter` element applied to the element's
    /// rendering.
    Filter,
    /// `flood-color` — the flat color emitted by `feFlood`/`feDropShadow`.
    FloodColor,
    /// `flood-opacity` — the opacity of `flood-color`.
    FloodOpacity,
    /// `font` — the CSS `font` shorthand property.
    Font,
    /// `font-family` — the prioritized list of candidate font families.
    FontFamily,
    /// `font-size` — the font size used for glyph and layout metrics.
    FontSize,
    /// `font-size-adjust` — preserves apparent x-height across font
    /// substitution.
    FontSizeAdjust,
    /// `font-stretch` — the condensed/expanded font width selection.
    FontStretch,
    /// `font-style` — the normal/italic/oblique font style selection.
    FontStyle,
    /// `font-variant` — small-caps and related typographic variant
    /// selection.
    FontVariant,
    /// `font-weight` — the font boldness selection.
    FontWeight,
    /// `font-kerning` — SVG 2's replacement for the removed `kerning`
    /// property.
    FontKerning,
    /// `glyph-orientation-horizontal` — glyph rotation in horizontal
    /// writing modes.
    GlyphOrientationHorizontal,
    /// `glyph-orientation-vertical` — glyph rotation in vertical writing
    /// modes.
    GlyphOrientationVertical,
    /// `image-rendering` — a rendering-quality-vs-speed hint for image
    /// resampling.
    ImageRendering,
    /// `kerning` — enables/disables/overrides font kerning pairs. Removed
    /// in SVG 2 in favor of `font-kerning`.
    Kerning,
    /// `letter-spacing` — additional space inserted between characters.
    LetterSpacing,
    /// `lighting-color` — the light color used by `feDiffuseLighting`/
    /// `feSpecularLighting`.
    LightingColor,
    /// `marker` — the CSS `marker` shorthand property, setting
    /// `marker-start`/`marker-mid`/`marker-end` together.
    Marker,
    /// `marker-end` — the marker drawn at a path/line/polyline/polygon's
    /// final vertex.
    MarkerEnd,
    /// `marker-mid` — the marker drawn at a path/line/polyline/polygon's
    /// interior vertices.
    MarkerMid,
    /// `marker-start` — the marker drawn at a path/line/polyline/polygon's
    /// first vertex.
    MarkerStart,
    /// `mask` — references a `mask` element applied to the element's
    /// rendering.
    Mask,
    /// `opacity` — the group-level opacity applied to the element and its
    /// subtree as a whole.
    Opacity,
    /// `overflow` — whether content outside a viewport/pattern/marker's
    /// bounds is clipped.
    Overflow,
    /// `pointer-events` — which parts of the element (fill/stroke/none/...)
    /// participate in pointer hit-testing.
    PointerEvents,
    /// `shape-rendering` — a rendering-quality-vs-speed hint for shape
    /// geometry (for example crisp edges vs. antialiasing).
    ShapeRendering,
    /// `stop-color` — the color of a gradient `stop`.
    StopColor,
    /// `stop-opacity` — the opacity of a gradient `stop`'s color.
    StopOpacity,
    /// `stroke` — the paint used to stroke a shape or text run's outline.
    Stroke,
    /// `stroke-dasharray` — the on/off dash pattern used when stroking.
    StrokeDasharray,
    /// `stroke-dashoffset` — the starting offset into `stroke-dasharray`'s
    /// pattern.
    StrokeDashoffset,
    /// `stroke-linecap` — the shape drawn at the ends of open subpaths.
    StrokeLinecap,
    /// `stroke-linejoin` — the shape drawn at path vertices.
    StrokeLinejoin,
    /// `stroke-miterlimit` — the maximum miter length ratio before a miter
    /// join falls back to a bevel.
    StrokeMiterlimit,
    /// `stroke-opacity` — the opacity of the stroke paint, independent of
    /// `opacity`.
    StrokeOpacity,
    /// `stroke-width` — the width of the stroked outline.
    StrokeWidth,
    /// `text-anchor` — how a text run is aligned relative to its anchor
    /// point (`start`/`middle`/`end`).
    TextAnchor,
    /// `text-decoration` — underline/overline/line-through decoration.
    TextDecoration,
    /// `text-rendering` — a rendering-quality-vs-speed hint for text
    /// layout and glyph rasterization.
    TextRendering,
    /// `unicode-bidi` — how the element participates in the Unicode
    /// bidirectional algorithm.
    UnicodeBidi,
    /// `visibility` — whether the element is painted, without removing it
    /// from layout (unlike `display`).
    Visibility,
    /// `word-spacing` — additional space inserted between words.
    WordSpacing,
    /// `writing-mode` — the block/inline progression direction for text
    /// layout.
    WritingMode,

    // ---- 2.3 SVG 2 new/changed presentation properties ----
    /// `paint-order` — the relative painting order of fill, stroke, and
    /// markers. New in SVG 2.
    PaintOrder,
    /// `vector-effect` — non-geometric rendering adjustments such as
    /// `non-scaling-stroke`. New in SVG 2.
    VectorEffect,
    /// `transform` — a list of transform functions applied to the
    /// element's user space. SVG 2 promotes this from an XML-only
    /// attribute to a CSS property, with its own grammar distinct from the
    /// CSS `transform` property's (see [`crate::values::transform`]).
    Transform,
    /// `transform-origin` — the reference point transform functions are
    /// applied around. New in SVG 2 (CSS Transforms Level 1).
    TransformOrigin,
    /// `transform-box` — the reference box `transform-origin` is resolved
    /// against. New in SVG 2 (CSS Transforms Level 1).
    TransformBox,
    /// `text-overflow` — how clipped inline-size text content signals
    /// truncation. New in SVG 2.
    TextOverflow,
    /// `white-space` — CSS Text's white-space collapsing model, replacing
    /// `xml:space`'s semantics. New in SVG 2.
    WhiteSpace,
    /// `mask-type` — whether a `mask` element's content contributes
    /// luminance or alpha to the mask. New in SVG 2 (CSS Masking Level 1).
    MaskType,
    /// `isolation` — creates a new stacking context for blending
    /// isolation. New in SVG 2 (CSS Compositing/Blending).
    Isolation,
    /// `mix-blend-mode` — the blend mode used when compositing the element
    /// against its backdrop. New in SVG 2; unifies with `feBlend`'s `mode`
    /// value list.
    MixBlendMode,
    /// `d` — **name-collision variant.** As a `path` (and, historically,
    /// `glyph`/`missing-glyph`) attribute, the path data mini-language
    /// string. SVG 2 additionally makes `d` a CSS property of the same
    /// name, so a stylesheet rule can override a `<path d="...">`.
    D,

    // ---- 2.4 Geometry attributes ----
    /// `x` — a horizontal position or offset; meaning is per-element (top-
    /// left corner, viewport origin, filter-primitive light position, ...).
    X,
    /// `y` — a vertical position or offset; meaning is per-element.
    Y,
    /// `width` — a horizontal extent; meaning is per-element (a
    /// rectangle's/viewport's/pattern's width, ...).
    Width,
    /// `height` — a vertical extent; meaning is per-element.
    Height,
    /// `r` — a radius: `circle`'s radius, or `radialGradient`'s outer
    /// radius.
    R,
    /// `rx` — a horizontal radius: `rect`'s corner radius, or `ellipse`'s
    /// horizontal radius.
    Rx,
    /// `ry` — a vertical radius: `rect`'s corner radius, or `ellipse`'s
    /// vertical radius.
    Ry,
    /// `cx` — a center's horizontal coordinate (`circle`, `ellipse`,
    /// `radialGradient`).
    Cx,
    /// `cy` — a center's vertical coordinate (`circle`, `ellipse`,
    /// `radialGradient`).
    Cy,
    /// `x1` — a line/linear-gradient axis's first horizontal coordinate.
    X1,
    /// `y1` — a line/linear-gradient axis's first vertical coordinate.
    Y1,
    /// `x2` — a line/linear-gradient axis's second horizontal coordinate.
    X2,
    /// `y2` — a line/linear-gradient axis's second vertical coordinate.
    Y2,
    /// `points` — the vertex list of a `polyline`/`polygon`.
    Points,
    /// `pathLength` — an author-supplied total-length hint, used to
    /// rescale `stroke-dasharray`/`textPath` distance calculations.
    PathLength,
    /// `dx` — **name-collision variant.** A horizontal offset: per-glyph
    /// positioning on `text`/`tspan`, or `feOffset`'s/`feDropShadow`'s
    /// translation.
    Dx,
    /// `dy` — **name-collision variant.** A vertical offset, mirroring
    /// [`Self::Dx`].
    Dy,
    /// `rotate` — **name-collision variant.** Per-glyph rotation on
    /// `text`/`tspan`, or `animateMotion`'s `auto`/`auto-reverse`/`<angle>`
    /// path-orientation mode.
    Rotate,
    /// `textLength` — an author-supplied target length a text run is
    /// stretched or compressed to fit.
    TextLength,
    /// `lengthAdjust` — whether `textLength` adjusts glyph spacing only or
    /// glyphs themselves.
    LengthAdjust,
    /// `fr` — `radialGradient`'s focal radius. New in SVG 2.
    Fr,
    /// `fx` — `radialGradient`'s focal point horizontal coordinate.
    Fx,
    /// `fy` — `radialGradient`'s focal point vertical coordinate.
    Fy,

    // ---- 2.6 Viewport attributes ----
    /// `viewBox` — maps a `min-x min-y width height` user-space region onto
    /// the element's viewport.
    ViewBox,
    /// `preserveAspectRatio` — how `viewBox` content is aligned and scaled
    /// (uniformly or not) within the viewport.
    PreserveAspectRatio,
    /// `zoomAndPan` — `disable | magnify`, whether a standalone viewer may
    /// let the user zoom/pan the document. Deprecated in SVG 2 (mission-
    /// sourced: not enumerated by this crate's specification catalog pass,
    /// but a genuine SVG 1.1 attribute on `svg`/`view`).
    ZoomAndPan,

    // ---- 2.5 href / xlink family ----
    /// `href` — SVG 2's non-namespaced IRI reference attribute, replacing
    /// `xlink:href`. Takes precedence over `xlink:href` when both are
    /// present on the same element.
    Href,
    /// `xlink:href` — the SVG 1.1 IRI reference attribute (XLink
    /// namespace). Remains valid indefinitely for backward compatibility;
    /// not deprecated by default (see
    /// [`super::groups`](super)'s `deprecated_in_svg2`).
    XlinkHref,
    /// `xlink:show` — the legacy XLink `show` behavior hint (`new`/
    /// `replace`/...). SVG 1.1-only, dropped from SVG 2's attribute
    /// surface.
    XlinkShow,
    /// `xlink:actuate` — the legacy XLink `actuate` behavior hint
    /// (`onLoad`/`onRequest`). SVG 1.1-only, dropped from SVG 2.
    XlinkActuate,
    /// `xlink:type` — the legacy XLink link-type declaration (always
    /// `simple` in SVG). SVG 1.1-only, dropped from SVG 2.
    XlinkType,
    /// `xlink:title` — a legacy XLink advisory title. SVG 1.1-only,
    /// dropped from SVG 2 (superseded by a child `title` element).
    XlinkTitle,
    /// `xlink:arcrole` — a legacy XLink arc-role URI. SVG 1.1-only,
    /// dropped from SVG 2.
    XlinkArcrole,
    /// `xlink:role` — a legacy XLink role URI. SVG 1.1-only, dropped from
    /// SVG 2.
    XlinkRole,

    // ---- 2.7 Gradient / pattern unit and transform attributes ----
    /// `gradientUnits` — the coordinate system (`userSpaceOnUse`/
    /// `objectBoundingBox`) a gradient's own geometry is expressed in.
    GradientUnits,
    /// `gradientTransform` — an additional transform applied to a
    /// gradient's own coordinate system.
    GradientTransform,
    /// `spreadMethod` — how a gradient extends past its defined 0..1
    /// offset range (`pad`/`reflect`/`repeat`).
    SpreadMethod,
    /// `offset` — **name-collision variant.** A gradient `stop`'s position
    /// along its gradient (0..1 or a percentage), or a `feFuncR`/
    /// `feFuncG`/`feFuncB`/`feFuncA` transfer function's additive constant.
    Offset,
    /// `patternUnits` — the coordinate system a `pattern`'s tile
    /// rectangle (`x`/`y`/`width`/`height`) is expressed in.
    PatternUnits,
    /// `patternContentUnits` — the coordinate system a `pattern`'s content
    /// is expressed in, when `viewBox` is not used.
    PatternContentUnits,
    /// `patternTransform` — an additional transform applied to a
    /// `pattern`'s tile.
    PatternTransform,

    // ---- Marker attributes ----
    /// `markerUnits` — the coordinate system `markerWidth`/`markerHeight`
    /// are expressed in (`strokeWidth`/`userSpaceOnUse`).
    MarkerUnits,
    /// `markerWidth` — a `marker`'s viewport width.
    MarkerWidth,
    /// `markerHeight` — a `marker`'s viewport height.
    MarkerHeight,
    /// `refX` — the horizontal coordinate, within a `marker`/`symbol`'s own
    /// content, aligned to its reference point.
    RefX,
    /// `refY` — the vertical coordinate, within a `marker`/`symbol`'s own
    /// content, aligned to its reference point.
    RefY,
    /// `orient` — a `marker`'s rotation: `auto`, `auto-start-reverse`, or a
    /// fixed angle.
    Orient,

    // ---- 2.8 Filter attributes: common ----
    /// `in` — the first (or only) input of a filter primitive.
    In,
    /// `in2` — the second input of a two-input filter primitive
    /// (`feBlend`, `feComposite`, `feDisplacementMap`).
    In2,
    /// `result` — names a filter primitive's output so a later primitive
    /// can reference it via `in`/`in2`.
    Result,
    /// `stdDeviation` — the Gaussian blur standard deviation used by
    /// `feGaussianBlur` and `feDropShadow`.
    StdDeviation,
    /// `filterUnits` — the coordinate system a `filter`'s region
    /// (`x`/`y`/`width`/`height`) is expressed in.
    FilterUnits,
    /// `primitiveUnits` — the coordinate system filter primitive
    /// attributes such as `stdDeviation`/`radius` are expressed in.
    PrimitiveUnits,

    // ---- 2.8 Filter attributes: per-primitive ----
    /// `mode` — `feBlend`'s blend mode.
    Mode,
    /// `type` — **name-collision variant.** An enumerated keyword whose
    /// valid values differ per host element: `script`/`style`'s MIME/
    /// content type, `feColorMatrix`'s matrix kind, `feFuncR`/`feFuncG`/
    /// `feFuncB`/`feFuncA`'s transfer function kind, `feTurbulence`'s
    /// noise kind, `animateTransform`'s transform component, and (SVG 2)
    /// `a`'s MIME type hint.
    Type,
    /// `values` — **name-collision variant.** `feColorMatrix`'s matrix/
    /// saturate/hueRotate numeric argument(s), or an animation element's
    /// semicolon-separated list of values to animate through.
    Values,
    /// `tableValues` — the lookup table for a `table`/`discrete`
    /// `feFuncR`/`feFuncG`/`feFuncB`/`feFuncA` transfer function.
    TableValues,
    /// `slope` — a `linear`-type `feFuncR`/`feFuncG`/`feFuncB`/`feFuncA`
    /// transfer function's multiplicative factor.
    Slope,
    /// `intercept` — a `linear`-type `feFuncR`/`feFuncG`/`feFuncB`/
    /// `feFuncA` transfer function's additive constant.
    Intercept,
    /// `amplitude` — a `gamma`-type `feFuncR`/`feFuncG`/`feFuncB`/
    /// `feFuncA` transfer function's amplitude factor.
    Amplitude,
    /// `exponent` — a `gamma`-type `feFuncR`/`feFuncG`/`feFuncB`/
    /// `feFuncA` transfer function's exponent.
    Exponent,
    /// `order` — `feConvolveMatrix`'s kernel dimensions.
    Order,
    /// `kernelMatrix` — `feConvolveMatrix`'s convolution kernel values.
    KernelMatrix,
    /// `divisor` — `feConvolveMatrix`'s kernel-sum divisor.
    Divisor,
    /// `bias` — `feConvolveMatrix`'s post-convolution additive bias.
    Bias,
    /// `targetX` — `feConvolveMatrix`'s kernel target column.
    TargetX,
    /// `targetY` — `feConvolveMatrix`'s kernel target row.
    TargetY,
    /// `edgeMode` — `feConvolveMatrix`'s (and, per an open specification
    /// question, possibly `feGaussianBlur`'s) out-of-bounds sampling mode.
    EdgeMode,
    /// `kernelUnitLength` — the intermediate sampling grid resolution for
    /// `feConvolveMatrix`/`feDiffuseLighting`/`feSpecularLighting`.
    KernelUnitLength,
    /// `surfaceScale` — `feDiffuseLighting`'s/`feSpecularLighting`'s
    /// bump-map height scale factor.
    SurfaceScale,
    /// `diffuseConstant` — `feDiffuseLighting`'s reflectance constant.
    DiffuseConstant,
    /// `specularConstant` — `feSpecularLighting`'s reflectance constant.
    SpecularConstant,
    /// `specularExponent` — **name-collision variant.** `feSpecularLighting`'s
    /// shininess exponent, or `feSpotLight`'s focus falloff exponent.
    SpecularExponent,
    /// `azimuth` — `feDistantLight`'s horizontal light angle.
    Azimuth,
    /// `elevation` — `feDistantLight`'s vertical light angle.
    Elevation,
    /// `pointsAtX` — `fePointLight`'s/`feSpotLight`'s target horizontal
    /// coordinate.
    PointsAtX,
    /// `pointsAtY` — `fePointLight`'s/`feSpotLight`'s target vertical
    /// coordinate.
    PointsAtY,
    /// `pointsAtZ` — `fePointLight`'s/`feSpotLight`'s target depth
    /// coordinate.
    PointsAtZ,
    /// `limitingConeAngle` — `feSpotLight`'s cone half-angle beyond which
    /// no light is cast.
    LimitingConeAngle,
    /// `scale` — `feDisplacementMap`'s displacement scale factor.
    Scale,
    /// `xChannelSelector` — `feDisplacementMap`'s channel used for
    /// horizontal displacement.
    XChannelSelector,
    /// `yChannelSelector` — `feDisplacementMap`'s channel used for
    /// vertical displacement.
    YChannelSelector,
    /// `baseFrequency` — `feTurbulence`'s base noise frequency.
    BaseFrequency,
    /// `numOctaves` — `feTurbulence`'s number of summed noise octaves.
    NumOctaves,
    /// `seed` — `feTurbulence`'s pseudo-random seed.
    Seed,
    /// `stitchTiles` — `feTurbulence`'s `stitch`/`noStitch` seamless-tiling
    /// mode.
    StitchTiles,
    /// `radius` — `feMorphology`'s erosion/dilation radius.
    Radius,
    /// `operator` — **name-collision variant.** `feComposite`'s Porter-Duff
    /// (or `arithmetic`) compositing operator, or `feMorphology`'s
    /// `erode`/`dilate` choice.
    Operator,
    /// `k1` — `feComposite`'s `arithmetic` operator coefficient for the
    /// product term.
    K1,
    /// `k2` — `feComposite`'s `arithmetic` operator coefficient for the
    /// first input term.
    K2,
    /// `k3` — `feComposite`'s `arithmetic` operator coefficient for the
    /// second input term.
    K3,
    /// `k4` — `feComposite`'s `arithmetic` operator constant term.
    K4,
    /// `preserveAlpha` — `feConvolveMatrix`'s flag to convolve color
    /// channels only, passing the input alpha through unmodified.
    PreserveAlpha,
    /// `z` — `fePointLight`'s/`feSpotLight`'s light position depth
    /// coordinate.
    Z,

    // ---- 2.9 Animation attributes ----
    /// `attributeName` — the target attribute or property an `animate`/
    /// `set`/`animateTransform` element animates.
    AttributeName,
    /// `attributeType` — disambiguates `attributeName` as a CSS property
    /// vs. an XML attribute. Deprecated in SVG 2 (CSS is always tried
    /// first).
    AttributeType,
    /// `from` — an animation's starting value.
    From,
    /// `to` — an animation's ending value.
    To,
    /// `by` — an animation's relative end value (added to `from`, or to
    /// the underlying value, depending on context).
    By,
    /// `calcMode` — an animation's interpolation mode (`discrete`/
    /// `linear`/`paced`/`spline`).
    CalcMode,
    /// `keyTimes` — the normalized time offsets `values`'s milestones occur
    /// at.
    KeyTimes,
    /// `keySplines` — the cubic-Bézier easing control points between
    /// consecutive `keyTimes` under `calcMode="spline"`.
    KeySplines,
    /// `dur` — an animation's simple (single-iteration) duration.
    Dur,
    /// `begin` — a semicolon-separated list of begin-time specifiers.
    Begin,
    /// `end` — a semicolon-separated list of end-time specifiers.
    End,
    /// `min` — an animation's minimum active duration.
    Min,
    /// `max` — an animation's maximum active duration.
    Max,
    /// `restart` — whether/when an animation may be restarted while
    /// active (`always`/`whenNotActive`/`never`).
    Restart,
    /// `repeatCount` — the number of times an animation repeats, or
    /// `indefinite`.
    RepeatCount,
    /// `repeatDur` — the total duration an animation repeats for, or
    /// `indefinite`.
    RepeatDur,
    /// `additive` — whether an animation's value replaces or adds to the
    /// underlying value (`replace`/`sum`).
    Additive,
    /// `accumulate` — whether repeat iterations build on the previous
    /// iteration's end value (`none`/`sum`).
    Accumulate,
    /// `keyPoints` — `animateMotion`'s distance-along-path milestones,
    /// paired with `keyTimes`.
    KeyPoints,
    /// `origin` — `animateMotion`'s legacy origin attribute; a no-op that
    /// SVG 2 removes.
    Origin,
    /// `path` — **name-collision variant.** `animateMotion`'s path data to
    /// move along, or (SVG 2) `textPath`'s inline path data to lay text
    /// out along.
    Path,

    // ---- use / image / script ----
    /// `crossorigin` — the CORS request mode used when fetching a
    /// cross-origin referenced resource.
    Crossorigin,

    // ---- `a`-specific (SVG 2 new) ----
    /// `target` — the browsing context a hyperlink navigates in. New in
    /// SVG 2.
    Target,
    /// `download` — hints that a hyperlink's target should be downloaded
    /// rather than navigated to. New in SVG 2.
    Download,
    /// `rel` — the relationship between the document and a hyperlink's
    /// target. New in SVG 2.
    Rel,
    /// `hreflang` — the language of a hyperlink's target resource. New in
    /// SVG 2.
    Hreflang,

    // ---- text / textPath ----
    /// `startOffset` — a `textPath`'s starting distance along its
    /// referenced path (mission-sourced: a genuine SVG 1.1 `textPath`
    /// attribute not enumerated by this crate's specification catalog
    /// pass).
    StartOffset,
    /// `method` — a `textPath`'s glyph-rendering method (`align`/
    /// `stretch`) (mission-sourced, see [`Self::StartOffset`]).
    Method,
    /// `spacing` — a `textPath`'s glyph-spacing mode (`auto`/`exact`)
    /// (mission-sourced, see [`Self::StartOffset`]).
    Spacing,
    /// `side` — which side of the path a `textPath`'s text is rendered on.
    /// New in SVG 2.
    Side,

    // ---- clip / mask units ----
    /// `clipPathUnits` — the coordinate system a `clipPath`'s content is
    /// expressed in.
    ClipPathUnits,
    /// `maskUnits` — the coordinate system a `mask`'s region
    /// (`x`/`y`/`width`/`height`) is expressed in.
    MaskUnits,
    /// `maskContentUnits` — the coordinate system a `mask`'s content is
    /// expressed in.
    MaskContentUnits,

    // ---- root-element attributes (mission-sourced) ----
    /// `baseProfile` — an advisory declaration of the minimum SVG profile
    /// a document requires (mission-sourced: a genuine SVG 1.1 attribute on
    /// `svg` not enumerated by this crate's specification catalog pass).
    /// Deprecated in SVG 2 (profiles are an SVG 1.1-only concept).
    BaseProfile,
    /// `version` — an advisory declaration of the SVG language version a
    /// document was authored against (mission-sourced, see
    /// [`Self::BaseProfile`]). Deprecated in SVG 2.
    Version,

    // The variants from here on are newer than 0.2.0. They stand at the end,
    // not in their groups, so that the others keep their numbers.

    // ---- another core attribute ----
    /// `xml:id` — an identifier by its `ID` type alone, without a DTD
    /// (xml:id 1.0). It names the element like [`Self::Id`].
    XmlId,

    // ---- SVG fonts (SVG 1.1 chapter 20 and §10.14.2) ----
    /// `horiz-origin-x` — the x coordinate of a `font`'s origin for
    /// horizontal text.
    HorizOriginX,
    /// `horiz-origin-y` — the y coordinate of a `font`'s origin for
    /// horizontal text.
    HorizOriginY,
    /// `horiz-adv-x` — the horizontal advance of a glyph, or the default of a `font`.
    HorizAdvX,
    /// `vert-origin-x` — the x coordinate of a glyph's origin for vertical
    /// text.
    VertOriginX,
    /// `vert-origin-y` — the y coordinate of a glyph's origin for vertical
    /// text.
    VertOriginY,
    /// `vert-adv-y` — the vertical advance of a glyph, or the default of a `font`.
    VertAdvY,
    /// `unicode` — the characters that a `glyph` draws.
    Unicode,
    /// `glyph-name` — the names of a `glyph`.
    GlyphName,
    /// `orientation` — whether a `glyph` is for horizontal
    /// (`h`) or vertical (`v`) text.
    Orientation,
    /// `arabic-form` — the Arabic form a `glyph` represents.
    ArabicForm,
    /// `u1` — the possible first characters of a kerning pair.
    U1,
    /// `g1` — the possible first glyph names of a kerning pair.
    G1,
    /// `u2` — the possible second characters of a kerning pair.
    U2,
    /// `g2` — the possible second glyph names of a kerning pair.
    G2,
    /// `k` — the amount by which a kerning pair moves together.
    K,
    /// `glyphRef` — the reference of an `altGlyph` or `glyphRef` to a glyph
    /// in another font format.
    GlyphRef,
    /// `format` — the font format that `glyphRef` refers to.
    Format,

    // ---- Font descriptors of `font-face` (SVG 1.1 §20.8.3 to §20.8.6) ----
    /// `unicode-range` — the characters a font covers.
    UnicodeRange,
    /// `units-per-em` — the number of units on the em square.
    UnitsPerEm,
    /// `panose-1` — the ten numbers of the Panose-1 classification.
    Panose1,
    /// `stemv` — the width of the vertical stems.
    Stemv,
    /// `stemh` — the width of the horizontal stems.
    Stemh,
    /// `cap-height` — the height of the capital letters.
    CapHeight,
    /// `x-height` — the height of the small letters.
    XHeight,
    /// `accent-height` — the distance from the origin to the top of the
    /// accents.
    AccentHeight,
    /// `ascent` — the largest height without accents.
    Ascent,
    /// `descent` — the largest depth without accents.
    Descent,
    /// `widths` — the advance widths of the glyphs.
    Widths,
    /// `bbox` — the box that holds every glyph.
    Bbox,
    /// `ideographic` — the ideographic baseline for horizontal text.
    Ideographic,
    /// `alphabetic` — the alphabetic baseline for horizontal text.
    Alphabetic,
    /// `mathematical` — the mathematical baseline for horizontal text.
    Mathematical,
    /// `hanging` — the hanging baseline for horizontal text.
    Hanging,
    /// `v-ideographic` — the ideographic baseline for vertical text.
    VIdeographic,
    /// `v-alphabetic` — the alphabetic baseline for vertical text.
    VAlphabetic,
    /// `v-mathematical` — the mathematical baseline for vertical text.
    VMathematical,
    /// `v-hanging` — the hanging baseline for vertical text.
    VHanging,
    /// `underline-position` — where an underline goes.
    UnderlinePosition,
    /// `underline-thickness` — how thick an underline is.
    UnderlineThickness,
    /// `strikethrough-position` — where a line through the text goes.
    StrikethroughPosition,
    /// `strikethrough-thickness` — how thick a line through the text is.
    StrikethroughThickness,
    /// `overline-position` — where an overline goes.
    OverlinePosition,
    /// `overline-thickness` — how thick an overline is.
    OverlineThickness,
    /// `string` — the font formats a `font-face-format` announces.
    String,
    /// `name` — the name of a local font (`font-face-name`) or of a color
    /// profile (`color-profile`).
    Name,

    // ---- color-profile (SVG 1.1 §12.3.3) ----
    /// `local` — the identifier of a color profile on the user's system.
    Local,
    /// `rendering-intent` — the rendering intent of a color profile.
    RenderingIntent,

    // ---- style (SVG 2 §6.2) ----
    /// `media` — the media a `style` element's sheet is for.
    Media,
    /// `title` — the name of a `style` element's sheet.
    Title,

    // ---- `a` (SVG 2 §16.2), beside `target` and its neighbours above ----
    /// `ping` — the URLs told when a hyperlink is followed.
    Ping,
    /// `referrerpolicy` — the referrer sent when a hyperlink is followed.
    Referrerpolicy,

    // ---- `svg` (SVG Animations 2) ----
    /// `playbackorder` — whether the time line may be played backwards.
    Playbackorder,
    /// `timelinebegin` — when the time line starts.
    Timelinebegin,

    // ---- SVG 1.1 only, on elements that SVG 2 keeps ----
    /// `externalResourcesRequired` — whether an element may be drawn before
    /// its resources are there. Removed in SVG 2.
    ExternalResourcesRequired,
    /// `contentScriptType` — the default scripting language of the document (`svg`).
    /// Removed in SVG 2.
    ContentScriptType,
    /// `contentStyleType` — the default style sheet language of the document (`svg`).
    /// Removed in SVG 2.
    ContentStyleType,
    /// `filterRes` — the resolution of a `filter`'s intermediate images.
    /// Removed by Filter Effects 1.
    FilterRes,
    /// `viewTarget` — the elements a `view` points out. Removed in SVG 2.
    ViewTarget,

    // ---- Event attributes of the attribute index of SVG 2 ----
    /// `onabort` — script to run on a `abort` event.
    Onabort,
    /// `oncancel` — script to run on a `cancel` event.
    Oncancel,
    /// `oncanplay` — script to run on a `canplay` event.
    Oncanplay,
    /// `oncanplaythrough` — script to run on a `canplaythrough` event.
    Oncanplaythrough,
    /// `onchange` — script to run on a `change` event.
    Onchange,
    /// `onclick` — script to run on a `click` event.
    Onclick,
    /// `onclose` — script to run on a `close` event.
    Onclose,
    /// `oncopy` — script to run on a `copy` event.
    Oncopy,
    /// `oncuechange` — script to run on a `cuechange` event.
    Oncuechange,
    /// `oncut` — script to run on a `cut` event.
    Oncut,
    /// `ondblclick` — script to run on a `dblclick` event.
    Ondblclick,
    /// `ondrag` — script to run on a `drag` event.
    Ondrag,
    /// `ondragend` — script to run on a `dragend` event.
    Ondragend,
    /// `ondragenter` — script to run on a `dragenter` event.
    Ondragenter,
    /// `ondragexit` — script to run on a `dragexit` event.
    Ondragexit,
    /// `ondragleave` — script to run on a `dragleave` event.
    Ondragleave,
    /// `ondragover` — script to run on a `dragover` event.
    Ondragover,
    /// `ondragstart` — script to run on a `dragstart` event.
    Ondragstart,
    /// `ondrop` — script to run on a `drop` event.
    Ondrop,
    /// `ondurationchange` — script to run on a `durationchange` event.
    Ondurationchange,
    /// `onemptied` — script to run on a `emptied` event.
    Onemptied,
    /// `onended` — script to run on a `ended` event.
    Onended,
    /// `onerror` — script to run on a `error` event.
    Onerror,
    /// `onfocus` — script to run on a `focus` event.
    Onfocus,
    /// `oninput` — script to run on a `input` event.
    Oninput,
    /// `oninvalid` — script to run on a `invalid` event.
    Oninvalid,
    /// `onkeydown` — script to run on a `keydown` event.
    Onkeydown,
    /// `onkeypress` — script to run on a `keypress` event.
    Onkeypress,
    /// `onkeyup` — script to run on a `keyup` event.
    Onkeyup,
    /// `onload` — script to run on a `load` event.
    Onload,
    /// `onloadeddata` — script to run on a `loadeddata` event.
    Onloadeddata,
    /// `onloadedmetadata` — script to run on a `loadedmetadata` event.
    Onloadedmetadata,
    /// `onloadstart` — script to run on a `loadstart` event.
    Onloadstart,
    /// `onmousedown` — script to run on a `mousedown` event.
    Onmousedown,
    /// `onmouseenter` — script to run on a `mouseenter` event.
    Onmouseenter,
    /// `onmouseleave` — script to run on a `mouseleave` event.
    Onmouseleave,
    /// `onmousemove` — script to run on a `mousemove` event.
    Onmousemove,
    /// `onmouseout` — script to run on a `mouseout` event.
    Onmouseout,
    /// `onmouseover` — script to run on a `mouseover` event.
    Onmouseover,
    /// `onmouseup` — script to run on a `mouseup` event.
    Onmouseup,
    /// `onpaste` — script to run on a `paste` event.
    Onpaste,
    /// `onpause` — script to run on a `pause` event.
    Onpause,
    /// `onplay` — script to run on a `play` event.
    Onplay,
    /// `onplaying` — script to run on a `playing` event.
    Onplaying,
    /// `onprogress` — script to run on a `progress` event.
    Onprogress,
    /// `onratechange` — script to run on a `ratechange` event.
    Onratechange,
    /// `onreset` — script to run on a `reset` event.
    Onreset,
    /// `onresize` — script to run on a `resize` event.
    Onresize,
    /// `onscroll` — script to run on a `scroll` event.
    Onscroll,
    /// `onseeked` — script to run on a `seeked` event.
    Onseeked,
    /// `onseeking` — script to run on a `seeking` event.
    Onseeking,
    /// `onselect` — script to run on a `select` event.
    Onselect,
    /// `onshow` — script to run on a `show` event.
    Onshow,
    /// `onstalled` — script to run on a `stalled` event.
    Onstalled,
    /// `onsubmit` — script to run on a `submit` event.
    Onsubmit,
    /// `onsuspend` — script to run on a `suspend` event.
    Onsuspend,
    /// `ontimeupdate` — script to run on a `timeupdate` event.
    Ontimeupdate,
    /// `ontoggle` — script to run on a `toggle` event.
    Ontoggle,
    /// `onvolumechange` — script to run on a `volumechange` event.
    Onvolumechange,
    /// `onwaiting` — script to run on a `waiting` event.
    Onwaiting,
    /// `onwheel` — script to run on a `wheel` event.
    Onwheel,

    // ---- Event attributes that only SVG 1.1 has (§18.4) ----
    /// `onactivate` — script to run when an element is activated, by a
    /// click or a key. Removed in SVG 2.
    Onactivate,
    /// `onfocusin` — script to run when the focus comes to an element or
    /// into it. Removed in SVG 2.
    Onfocusin,
    /// `onfocusout` — script to run when the focus leaves an element.
    /// Removed in SVG 2.
    Onfocusout,
    /// `onzoom` — script to run when the document is zoomed. Removed in SVG
    /// 2.
    Onzoom,

    // ---- Event attributes of animation elements (SVG 2 §15.8.1) ----
    /// `onbegin` — script to run when an animation begins.
    Onbegin,
    /// `onend` — script to run when an animation ends.
    Onend,
    /// `onrepeat` — script to run when an animation repeats.
    Onrepeat,

    // ---- Event attributes of the window, on `svg` (SVG 2, index) ----
    /// `onafterprint` — script to run on the window's `afterprint` event.
    Onafterprint,
    /// `onbeforeprint` — script to run on the window's `beforeprint` event.
    Onbeforeprint,
    /// `onhashchange` — script to run on the window's `hashchange` event.
    Onhashchange,
    /// `onmessage` — script to run on the window's `message` event.
    Onmessage,
    /// `onoffline` — script to run on the window's `offline` event.
    Onoffline,
    /// `ononline` — script to run on the window's `online` event.
    Ononline,
    /// `onpagehide` — script to run on the window's `pagehide` event.
    Onpagehide,
    /// `onpageshow` — script to run on the window's `pageshow` event.
    Onpageshow,
    /// `onpopstate` — script to run on the window's `popstate` event.
    Onpopstate,
    /// `onstorage` — script to run on the window's `storage` event.
    Onstorage,
    /// `onunload` — script to run on the window's `unload` event.
    Onunload,

    // ---- Event attributes that came after SVG 2's index: HTML ----
    /// `onauxclick` — script to run on a `auxclick` event.
    Onauxclick,
    /// `onbeforeinput` — script to run on a `beforeinput` event.
    Onbeforeinput,
    /// `onbeforematch` — script to run on a `beforematch` event.
    Onbeforematch,
    /// `onbeforetoggle` — script to run on a `beforetoggle` event.
    Onbeforetoggle,
    /// `onblur` — script to run on a `blur` event.
    Onblur,
    /// `oncommand` — script to run on a `command` event.
    Oncommand,
    /// `oncontextlost` — script to run on a `contextlost` event.
    Oncontextlost,
    /// `oncontextmenu` — script to run on a `contextmenu` event.
    Oncontextmenu,
    /// `oncontextrestored` — script to run on a `contextrestored` event.
    Oncontextrestored,
    /// `onformdata` — script to run on a `formdata` event.
    Onformdata,
    /// `onscrollend` — script to run on a `scrollend` event.
    Onscrollend,
    /// `onsecuritypolicyviolation` — script to run on a `securitypolicyviolation`
    /// event.
    Onsecuritypolicyviolation,
    /// `onslotchange` — script to run on a `slotchange` event.
    Onslotchange,

    // ---- ... Pointer Events ----
    /// `ongotpointercapture` — script to run on a `gotpointercapture`
    /// event.
    Ongotpointercapture,
    /// `onlostpointercapture` — script to run on a `lostpointercapture`
    /// event.
    Onlostpointercapture,
    /// `onpointercancel` — script to run on a `pointercancel` event.
    Onpointercancel,
    /// `onpointerdown` — script to run on a `pointerdown` event.
    Onpointerdown,
    /// `onpointerenter` — script to run on a `pointerenter` event.
    Onpointerenter,
    /// `onpointerleave` — script to run on a `pointerleave` event.
    Onpointerleave,
    /// `onpointermove` — script to run on a `pointermove` event.
    Onpointermove,
    /// `onpointerout` — script to run on a `pointerout` event.
    Onpointerout,
    /// `onpointerover` — script to run on a `pointerover` event.
    Onpointerover,
    /// `onpointerrawupdate` — script to run on a `pointerrawupdate` event.
    Onpointerrawupdate,
    /// `onpointerup` — script to run on a `pointerup` event.
    Onpointerup,

    // ---- ... Touch Events ----
    /// `ontouchcancel` — script to run on a `touchcancel` event.
    Ontouchcancel,
    /// `ontouchend` — script to run on a `touchend` event.
    Ontouchend,
    /// `ontouchmove` — script to run on a `touchmove` event.
    Ontouchmove,
    /// `ontouchstart` — script to run on a `touchstart` event.
    Ontouchstart,

    // ---- ... CSS Animations and CSS Transitions ----
    /// `onanimationcancel` — script to run on a `animationcancel` event.
    Onanimationcancel,
    /// `onanimationend` — script to run on a `animationend` event.
    Onanimationend,
    /// `onanimationiteration` — script to run on a `animationiteration`
    /// event.
    Onanimationiteration,
    /// `onanimationstart` — script to run on a `animationstart` event.
    Onanimationstart,
    /// `ontransitioncancel` — script to run on a `transitioncancel` event.
    Ontransitioncancel,
    /// `ontransitionend` — script to run on a `transitionend` event.
    Ontransitionend,
    /// `ontransitionrun` — script to run on a `transitionrun` event.
    Ontransitionrun,
    /// `ontransitionstart` — script to run on a `transitionstart` event.
    Ontransitionstart,

    // ---- ... Selection API ----
    /// `onselectionchange` — script to run on a `selectionchange` event.
    Onselectionchange,
    /// `onselectstart` — script to run on a `selectstart` event.
    Onselectstart,

    // ---- ... and of the window: HTML ----
    /// `onbeforeunload` — script to run on the window's `beforeunload`
    /// event.
    Onbeforeunload,
    /// `onlanguagechange` — script to run on the window's `languagechange`
    /// event.
    Onlanguagechange,
    /// `onmessageerror` — script to run on the window's `messageerror`
    /// event.
    Onmessageerror,
    /// `onpagereveal` — script to run on the window's `pagereveal` event.
    Onpagereveal,
    /// `onpageswap` — script to run on the window's `pageswap` event.
    Onpageswap,
    /// `onrejectionhandled` — script to run on the window's `rejectionhandled`
    /// event.
    Onrejectionhandled,
    /// `onunhandledrejection` — script to run on the window's `unhandledrejection`
    /// event.
    Onunhandledrejection,
}
