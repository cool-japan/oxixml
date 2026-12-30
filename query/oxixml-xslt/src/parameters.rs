//! [`Parameters`]: how a transformation is started, and what it may take.

use crate::message::{Message, MessageSink};
use oxixml_infoset::ExpandedName;
use oxixml_xpath::{Cancellation, XpathValue};
use oxixml_xsd::TimezoneOffset;

/// How a transformation is started and what it is given.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::AtomicValue;
/// use oxixml_xslt::Parameters;
///
/// let parameters = Parameters::new()
///     .with_parameter("who", AtomicValue::string("world"))
///     .with_initial_mode("m");
/// assert_eq!(parameters.initial_mode(), Some("m"));
/// ```
#[derive(Debug, Clone, Default)]
pub struct Parameters {
    pub(super) values: Vec<(ExpandedName, XpathValue)>,
    pub(super) initial_template_parameters: Vec<(ExpandedName, XpathValue, bool)>,
    pub(super) initial_mode_parameters: Vec<(ExpandedName, XpathValue, bool)>,
    pub(super) initial_match_selection: Option<XpathValue>,
    pub(super) initial_mode: Option<String>,
    pub(super) initial_template: Option<String>,
    pub(super) base_output_uri: Option<String>,
    /// A wall-clock deadline for the whole transformation — see [`Self::with_deadline`].
    pub(super) deadline: Option<std::time::Instant>,
    /// Set when the caller wants the items of the result and no tree of them, so that one which
    /// no tree can hold is no error (`fn:transform` with `delivery-format: 'raw'`).
    pub(super) as_items: bool,
    /// Set when nobody will read the text of the result — see [`Self::with_serialization`].
    pub(super) skip_text: bool,
    /// Set when the secondary results are wanted as trees as well — see
    /// [`Self::with_secondary_trees`].
    pub(super) keep_secondary_trees: bool,
    /// Set when the caller states `indent` for the principal result — see [`Self::with_indent`].
    pub(super) indent: Option<Option<bool>>,
    pub(super) cancellation: Option<Cancellation>,
    pub(super) node_limit: Option<u64>,
    pub(super) text_limit: Option<u64>,
    pub(super) value_limit: Option<u64>,
    pub(super) initial_function: Option<String>,
    pub(super) initial_function_arguments: Vec<XpathValue>,
    pub(super) step_limit: Option<u64>,
    pub(super) recursion_limit: Option<usize>,
    pub(super) stack_size: Option<usize>,
    pub(super) implicit_timezone: Option<TimezoneOffset>,
    pub(super) message_sink: Option<MessageSink>,
    pub(super) node_origins: bool,
}

impl Parameters {
    /// No parameters, the unnamed mode, and the ordinary `apply-templates` entry point.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Supplies a stylesheet parameter in no namespace.
    #[must_use]
    pub fn with_parameter(mut self, name: impl Into<String>, value: impl Into<XpathValue>) -> Self {
        self.values
            .push((ExpandedName::new(None::<String>, name.into()), value.into()));
        self
    }

    /// Supplies a stylesheet parameter by expanded name.
    #[must_use]
    pub fn with_parameter_name(mut self, name: ExpandedName, value: impl Into<XpathValue>) -> Self {
        self.values.push((name, value.into()));
        self
    }

    /// Starts in the mode `name`.
    ///
    /// Without it, or with `#default`, the initial mode is the one the `default-mode` attribute of
    /// the principal stylesheet module names, and the unnamed mode when there is no such
    /// attribute; `#unnamed` asks for the unnamed mode in any case.
    #[must_use]
    pub fn with_initial_mode(mut self, name: impl Into<String>) -> Self {
        self.initial_mode = Some(name.into());
        self
    }

    /// Supplies the *initial match selection*: the sequence `xsl:apply-templates` is applied to
    /// when the transformation starts.
    ///
    /// [XSLT 3.0 §2.3.3](https://www.w3.org/TR/xslt-30/#invoking-initial-mode) starts an
    /// *apply-templates invocation* by applying the template rules of the initial mode to a
    /// supplied sequence, which "may contain any items, including atomic values" and need not be
    /// a document at all. Left unset, the initial match selection is the global context item —
    /// the source document, when one is supplied — which is the usual shape.
    ///
    /// Supplying one is what lets the global context item and the nodes being processed differ:
    /// the global variables still see the source document, while the template rules run over
    /// this sequence, one item at a time, with `position()` and `last()` reflecting it.
    ///
    /// An initial template or an initial function selects a different entry point, and the
    /// initial match selection is then unused.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::{AtomicValue, Sequence};
    /// use oxixml_xslt::Parameters;
    ///
    /// let parameters = Parameters::new().with_initial_match_selection(Sequence::from_items([
    ///     AtomicValue::integer(1).into(),
    ///     AtomicValue::integer(2).into(),
    /// ]));
    /// assert!(parameters.initial_match_selection().is_some());
    /// ```
    #[must_use]
    pub fn with_initial_match_selection(mut self, selection: impl Into<XpathValue>) -> Self {
        self.initial_match_selection = Some(selection.into());
        self
    }

    /// The initial match selection, if one was supplied.
    #[must_use]
    pub const fn initial_match_selection(&self) -> Option<&XpathValue> {
        self.initial_match_selection.as_ref()
    }

    /// Declares the *base output URI* of the transformation.
    ///
    /// [XSLT 3.0 §2.3.6.2](https://www.w3.org/TR/xslt-30/#result-serialization) makes this the URI
    /// the principal result is notionally written to: `xsl:result-document/@href` is resolved
    /// against it, and `fn:current-output-uri()` answers it while the principal result is being
    /// built. It is supplied by the caller because only the caller knows where the result is
    /// going; with none supplied `fn:current-output-uri()` answers the empty sequence for the
    /// principal destination and an `href` resolves against the stylesheet's base URI, which is
    /// the best a processor with no destination of its own can do.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_xslt::Parameters;
    ///
    /// let parameters = Parameters::new().with_base_output_uri("file:///out/result.xml");
    /// assert_eq!(parameters.base_output_uri(), Some("file:///out/result.xml"));
    /// ```
    #[must_use]
    pub fn with_base_output_uri(mut self, uri: impl Into<String>) -> Self {
        self.base_output_uri = Some(uri.into());
        self
    }

    /// The base output URI, if one was declared.
    #[must_use]
    pub fn base_output_uri(&self) -> Option<&str> {
        self.base_output_uri.as_deref()
    }

    /// Stops the transformation once `deadline` has passed.
    ///
    /// A stylesheet can run without bound — the specification has no halting guarantee — and a
    /// step budget ([`Self::with_step_limit`]) bounds the *work* rather than the *time*, which
    /// is the wrong currency for a caller that has a request to answer. A deadline is checked
    /// between instructions and at the expression evaluator's own checkpoints, so a runaway
    /// transformation stops with the implementation-defined error `XPDY0130` instead of holding
    /// the thread.
    ///
    /// The functions that can take long look at it as well: regular expressions, sorting,
    /// `deep-equal`, `distinct-values` and copying. Reading a document is not stopped half-way.
    /// A function of the host is on its own and can ask [`CallLimits::check_deadline`](oxixml_fn::function::CallLimits::check_deadline).
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_xslt::Parameters;
    /// use std::time::{Duration, Instant};
    ///
    /// let parameters = Parameters::new().with_deadline(Instant::now() + Duration::from_secs(5));
    /// assert!(parameters.deadline().is_some());
    /// ```
    #[must_use]
    pub fn with_deadline(mut self, deadline: std::time::Instant) -> Self {
        self.deadline = Some(deadline);
        self
    }

    /// The deadline, if one was declared.
    #[must_use]
    pub const fn deadline(&self) -> Option<std::time::Instant> {
        self.deadline
    }

    /// Gives the caller a way to stop the transformation, from another thread for instance.
    ///
    /// It is asked before every instruction, wherever a [deadline](Self::with_deadline) is looked
    /// at, and within the functions that can take long. The transformation then ends with the
    /// implementation-defined error `OXIXML0004`, which no `xsl:try` catches.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::Tree;
    /// use oxixml_xslt::{Cancellation, Parameters, Stylesheet};
    /// use std::sync::Arc;
    /// use std::sync::atomic::{AtomicBool, Ordering};
    ///
    /// let stylesheet = Stylesheet::compile_str(
    ///     r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
    ///          <xsl:template match="/"><out/></xsl:template>
    ///        </xsl:stylesheet>"#,
    /// )?;
    /// let source = Tree::parse_str("<in/>")?;
    /// let stop = Arc::new(AtomicBool::new(false));
    /// let parameters = Parameters::new()
    ///     .with_cancellation(Cancellation::from_flag(Arc::clone(&stop)));
    /// assert!(stylesheet.transform_with(&source.root(), &parameters).is_ok());
    ///
    /// stop.store(true, Ordering::Relaxed);
    /// let error = stylesheet
    ///     .transform_with(&source.root(), &parameters)
    ///     .expect_err("it was cancelled");
    /// assert_eq!(error.code(), Some("OXIXML0004"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_cancellation(mut self, cancellation: Cancellation) -> Self {
        self.cancellation = Some(cancellation);
        self
    }

    /// What can cancel the transformation, if anything.
    #[must_use]
    pub const fn cancellation(&self) -> Option<&Cancellation> {
        self.cancellation.as_ref()
    }

    /// Limits how many nodes the trees that the transformation builds may hold together at any
    /// time: its results, its variables and the copies without white space that `xsl:strip-space`
    /// asks for. A namespace node is not counted, and a tree no longer in use is not either.
    ///
    /// There is no limit unless one is set. The nodes are counted while a tree is built, so what
    /// would go beyond is not built first; the transformation ends with the
    /// implementation-defined error `OXIXML0003`, which no `xsl:try` catches. A node takes some
    /// 40 bytes, and its text comes on top of that — see [`with_text_limit`](Self::with_text_limit).
    ///
    /// A transformation that `fn:transform` starts builds its trees within the same limit.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::Tree;
    /// use oxixml_xslt::{Parameters, Stylesheet};
    ///
    /// let stylesheet = Stylesheet::compile_str(
    ///     r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
    ///          <xsl:template match="/">
    ///            <out><xsl:for-each select="1 to 1000000"><item/></xsl:for-each></out>
    ///          </xsl:template>
    ///        </xsl:stylesheet>"#,
    /// )?;
    /// let error = stylesheet
    ///     .transform_with(
    ///         &Tree::parse_str("<in/>")?.root(),
    ///         &Parameters::new().with_node_limit(1_000),
    ///     )
    ///     .expect_err("the result is too large");
    /// assert_eq!(error.code(), Some("OXIXML0003"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn with_node_limit(mut self, nodes: u64) -> Self {
        self.node_limit = Some(nodes);
        self
    }

    /// The most nodes the trees may hold, if there is a limit.
    #[must_use]
    pub const fn node_limit(&self) -> Option<u64> {
        self.node_limit
    }

    /// Limits how many bytes of text the trees that the transformation builds may hold together
    /// at any time: that of text nodes, attributes, comments and processing instructions, in
    /// UTF-8, and what the names, the namespaces and the base URIs take, each of which a tree
    /// holds once. Otherwise it is as [`with_node_limit`](Self::with_node_limit).
    ///
    /// Strings that are not in a tree, such as one that `string-join` returns, are not counted
    /// until they are put into one: [`with_value_limit`](Self::with_value_limit) is for those.
    #[must_use]
    pub const fn with_text_limit(mut self, bytes: u64) -> Self {
        self.text_limit = Some(bytes);
        self
    }

    /// The most bytes of text the trees may hold, if there is a limit.
    #[must_use]
    pub const fn text_limit(&self) -> Option<u64> {
        self.text_limit
    }

    /// Limits how many bytes the values that the transformation holds outside of trees may take
    /// together at any time: strings, binary values, sequences, arrays and maps, in variables,
    /// parameters and in the middle of an expression, with the text of the results it serializes,
    /// its messages, sort keys, key indexes and remembered function results, and the stylesheets
    /// that `fn:transform` compiles. A value no longer in use is not counted,
    /// and neither is what the parameters and the source document took before.
    ///
    /// There is no limit unless one is set. A host that runs stylesheets of others wants one,
    /// since a template that doubles a string has no use for a tree, or for many steps, to ask
    /// for more memory than there is, and a process that cannot have it ends. The room is asked
    /// for before it is taken, and the transformation ends with the implementation-defined error
    /// `OXIXML0003`, which no `xsl:try` catches. What a single function or instruction needs to
    /// do its work, a copy for instance, can come on top; see [`oxixml_infoset::memory`] for what
    /// is counted.
    ///
    /// A transformation that `fn:transform` starts holds its values within the same limit. The
    /// static expressions of a stylesheet are evaluated before there are any parameters, under
    /// [`StaticOptions::with_value_limit`](crate::StaticOptions::with_value_limit).
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::Tree;
    /// use oxixml_xslt::{Parameters, Stylesheet};
    ///
    /// let stylesheet = Stylesheet::compile_str(
    ///     r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
    ///          <xsl:template match="/" name="double">
    ///            <xsl:param name="text" select="'x'"/>
    ///            <xsl:call-template name="double">
    ///              <xsl:with-param name="text" select="concat($text, $text)"/>
    ///            </xsl:call-template>
    ///          </xsl:template>
    ///        </xsl:stylesheet>"#,
    /// )?;
    /// let error = stylesheet
    ///     .transform_with(
    ///         &Tree::parse_str("<in/>")?.root(),
    ///         &Parameters::new().with_value_limit(10_000_000),
    ///     )
    ///     .expect_err("the string is too long");
    /// assert_eq!(error.code(), Some("OXIXML0003"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn with_value_limit(mut self, bytes: u64) -> Self {
        self.value_limit = Some(bytes);
        self
    }

    /// The most bytes the values may take, if there is a limit.
    #[must_use]
    pub const fn value_limit(&self) -> Option<u64> {
        self.value_limit
    }

    /// Whether the principal result is serialized, which it is unless this says otherwise.
    ///
    /// A caller that goes on with the result as a [tree](crate::Transformation::tree) or a
    /// [sequence](crate::Transformation::as_sequence) has no use for the text. Without it
    /// [`Transformation::as_str`](crate::Transformation::as_str) is empty, and the errors that
    /// only serialization can raise, such as a character that the encoding of `xsl:output` does
    /// not have, are not raised. What `xsl:result-document` writes is serialized in any case.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::{Tree, XdmNode};
    /// use oxixml_xslt::{Parameters, Stylesheet};
    ///
    /// let stylesheet = Stylesheet::compile_str(
    ///     r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
    ///          <xsl:template match="/"><out>text</out></xsl:template>
    ///        </xsl:stylesheet>"#,
    /// )?;
    /// let result = stylesheet.transform_with(
    ///     &Tree::parse_str("<in/>")?.root(),
    ///     &Parameters::new().with_serialization(false),
    /// )?;
    /// assert_eq!(result.as_str(), "");
    /// assert_eq!(result.root().string_value(), "text");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn with_serialization(mut self, serialize: bool) -> Self {
        self.skip_text = !serialize;
        self
    }

    /// Keeps the trees of the secondary results beside their text, for a caller that reads them as
    /// documents: [`Transformation::secondary_tree`](crate::Transformation::secondary_tree).
    ///
    /// Not an official API; it is exposed for the runner of the W3C test suite.
    #[doc(hidden)]
    #[must_use]
    pub const fn with_secondary_trees(mut self) -> Self {
        self.keep_secondary_trees = true;
        self
    }

    /// States `indent` for the principal result, over what the unnamed `xsl:output` declaration
    /// says; `None` asks for the default (`serialization-params` of `fn:transform`).
    #[must_use]
    pub(crate) const fn with_indent(mut self, indent: Option<bool>) -> Self {
        self.indent = Some(indent);
        self
    }

    /// Asks for the items of the result, neither as a tree nor as text.
    #[must_use]
    pub(crate) fn delivering_items(mut self) -> Self {
        self.as_items = true;
        self.skip_text = true;
        self
    }

    /// Starts by calling a named template — the XSLT 3.0 `-it` entry point.
    #[must_use]
    pub fn with_initial_template(mut self, name: impl Into<String>) -> Self {
        self.initial_template = Some(name.into());
        self
    }

    /// Supplies the parameters the *initial template* is called with, replacing any set by an
    /// earlier call.
    ///
    /// [XSLT 3.0 §2.3.4](https://www.w3.org/TR/xslt-30/#invoking-initial-template) invokes the
    /// initial template "in the same way as an `xsl:call-template` instruction", so the values
    /// here bind that template's own `xsl:param` declarations. They are a different channel from
    /// [`with_parameter`](Self::with_parameter), which supplies a *stylesheet* parameter — a
    /// global variable that every expression in the stylesheet can see but that never reaches an
    /// `xsl:param` written inside a template.
    ///
    /// Each entry is `(name, value, tunnel)`. A tunnel parameter binds a declaration written
    /// `tunnel="yes"` and stays available to everything the template calls, exactly as
    /// `<xsl:with-param tunnel="yes"/>` would; an ordinary one binds only this template's own
    /// declaration. A declared parameter that nothing here supplies falls back to its own default,
    /// or raises `XTDE0700` when it is required.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::{AtomicValue, ExpandedName};
    /// use oxixml_xslt::Parameters;
    ///
    /// let parameters = Parameters::new()
    ///     .with_initial_template("start")
    ///     .with_initial_template_parameters([
    ///         (
    ///             ExpandedName::new(None::<&str>, "a"),
    ///             AtomicValue::integer(1234).into(),
    ///             false,
    ///         ),
    ///         (
    ///             ExpandedName::new(Some("http://my.net/"), "b"),
    ///             AtomicValue::integer(999).into(),
    ///             true,
    ///         ),
    ///     ]);
    /// assert_eq!(parameters.initial_template_parameters().len(), 2);
    /// ```
    #[must_use]
    pub fn with_initial_template_parameters(
        mut self,
        parameters: impl IntoIterator<Item = (ExpandedName, XpathValue, bool)>,
    ) -> Self {
        self.initial_template_parameters = parameters.into_iter().collect();
        self
    }

    /// The parameters the initial template will be called with, as `(name, value, tunnel)`.
    #[must_use]
    pub fn initial_template_parameters(&self) -> &[(ExpandedName, XpathValue, bool)] {
        &self.initial_template_parameters
    }

    /// Supplies the parameters of the *apply templates* entry point —
    /// [XSLT 3.0 §2.3.3](https://www.w3.org/TR/xslt-30/#invoking-initial-mode): the values the
    /// `xsl:param` elements of the rules matched in the initial mode are bound to.
    ///
    /// Each entry is `(name, value, tunnel)`; a tunnel parameter travels on to every rule the
    /// matched one goes on to apply, an ordinary one binds only the rule it starts. Calling this
    /// again replaces the whole set.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::{AtomicValue, ExpandedName};
    /// use oxixml_xslt::Parameters;
    /// use oxixml_xpath::XpathValue;
    ///
    /// let parameters = Parameters::new().with_initial_mode_parameters([(
    ///     ExpandedName::new(None::<&str>, "a"),
    ///     XpathValue::from(AtomicValue::integer(1)),
    ///     false,
    /// )]);
    /// assert_eq!(parameters.initial_mode_parameters().len(), 1);
    /// ```
    #[must_use]
    pub fn with_initial_mode_parameters(
        mut self,
        parameters: impl IntoIterator<Item = (ExpandedName, XpathValue, bool)>,
    ) -> Self {
        self.initial_mode_parameters = parameters.into_iter().collect();
        self
    }

    /// The parameters the initial mode's rules will be applied with, as `(name, value, tunnel)`.
    #[must_use]
    pub fn initial_mode_parameters(&self) -> &[(ExpandedName, XpathValue, bool)] {
        &self.initial_mode_parameters
    }

    /// Starts by calling a named `xsl:function`, the XSLT 3.0 *call function* entry point
    /// ([§2.3.5](https://www.w3.org/TR/xslt-30/#invoking-initial-function)): the result of the
    /// call is the result of the transformation, a sequence read back with
    /// [`Transformation::as_sequence`](crate::Transformation::as_sequence).
    ///
    /// The function's arguments are supplied positionally with
    /// [`with_initial_function_arguments`](Self::with_initial_function_arguments); the function
    /// chosen is the one whose arity matches how many are given. When set, this takes precedence
    /// over an initial template or the default `apply-templates` entry point.
    #[must_use]
    pub fn with_initial_function(mut self, name: impl Into<String>) -> Self {
        self.initial_function = Some(name.into());
        self
    }

    /// Supplies the positional arguments the initial function is called with, in order. Replaces
    /// any arguments set by an earlier call.
    #[must_use]
    pub fn with_initial_function_arguments(
        mut self,
        arguments: impl IntoIterator<Item = XpathValue>,
    ) -> Self {
        self.initial_function_arguments = arguments.into_iter().collect();
        self
    }

    /// The initial mode, if one was named.
    #[must_use]
    pub fn initial_mode(&self) -> Option<&str> {
        self.initial_mode.as_deref()
    }

    /// The initial template, if one was named.
    #[must_use]
    pub fn initial_template(&self) -> Option<&str> {
        self.initial_template.as_deref()
    }

    /// The initial function, if one was named.
    #[must_use]
    pub fn initial_function(&self) -> Option<&str> {
        self.initial_function.as_deref()
    }

    /// Caps the number of instructions the transformation may execute.
    ///
    /// A stylesheet can loop or recurse without bound — the specification has no halting
    /// guarantee — so an application that runs stylesheets it did not write can bound the work
    /// instead. Exceeding the budget raises the implementation-defined error `OXIXML0002`,
    /// which no `xsl:try` catches.
    #[must_use]
    pub const fn with_step_limit(mut self, steps: u64) -> Self {
        self.step_limit = Some(steps);
        self
    }

    /// The instruction budget, if one was set.
    #[must_use]
    pub const fn step_limit(&self) -> Option<u64> {
        self.step_limit
    }

    /// Raises (or lowers) the depth of template instantiation the engine allows before it
    /// reports `XTDE0640`.
    ///
    /// The default is deliberately conservative, because the ceiling is imposed by the *native*
    /// stack rather than by the specification: one level of template instantiation costs
    /// several kilobytes of it, so a chain much deeper than a thousand levels overflows a
    /// process's ordinary 8 MiB main-thread stack and aborts instead of raising an error.
    /// A caller that runs the transformation on a thread with a much larger stack — as a
    /// conformance harness driving stylesheets that recurse a thousand times on purpose must —
    /// can say so here.
    ///
    /// A template that ends in `xsl:call-template` or `xsl:apply-templates` is left before the last
    /// call is made, so recursion of that shape takes no stack, and by default it may go on for a
    /// million calls. A depth that is set here counts those calls as well.
    ///
    /// This is a resource limit, not a language feature:
    /// [XPath 3.1 §2.3.1](https://www.w3.org/TR/xpath-31/#id-kinds-of-errors) lets an
    /// implementation impose such limits. Setting it far beyond what the thread's stack can carry trades a
    /// diagnosable `XTDE0640` for an abort, so raise it only alongside a bigger stack.
    #[must_use]
    pub const fn with_recursion_limit(mut self, depth: usize) -> Self {
        self.recursion_limit = Some(depth);
        self
    }

    /// The template-instantiation depth limit, if one was set.
    #[must_use]
    pub const fn recursion_limit(&self) -> Option<usize> {
        self.recursion_limit
    }

    /// Declares the stack of the thread the transformation will run on.
    ///
    /// Template instantiation, `xsl:apply-templates` and a stylesheet function call all recurse
    /// on the native stack, and running out of it aborts the whole process — an outcome no
    /// caller can catch. The engine therefore measures the stack it has consumed and stops with
    /// `XTDE0640` while there is still room, which it can only do against a figure the caller
    /// supplies: nothing in the standard library reports how much stack a thread was given.
    ///
    /// The default is [`DEFAULT_STACK_SIZE`](crate::DEFAULT_STACK_SIZE), the 2 MiB
    /// `std::thread::spawn` hands a new thread, which is what a thread pool or an async
    /// executor's worker runs on. A caller on a process's main thread (8 MiB on most systems),
    /// or on a thread it spawned with room for deep recursion on purpose, says so here and gets
    /// the depth that stack can carry.
    ///
    /// The figure is declared to the XPath evaluator as well, for the duration of the
    /// transformation. Recursion through an `xsl:function` is counted by that engine's own
    /// per-thread call ceiling, which without a declaration stays at the 512 calls a 2 MiB
    /// thread is held to — so a caller that raised this and nothing else would still be stopped
    /// there.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_xslt::Parameters;
    ///
    /// let parameters = Parameters::new().with_stack_size(64 * 1024 * 1024);
    /// assert_eq!(parameters.stack_size(), Some(64 * 1024 * 1024));
    /// ```
    #[must_use]
    pub const fn with_stack_size(mut self, bytes: usize) -> Self {
        self.stack_size = Some(bytes);
        self
    }

    /// The stack the caller declared, if any.
    #[must_use]
    pub const fn stack_size(&self) -> Option<usize> {
        self.stack_size
    }

    /// Sets the dynamic context's [implicit
    /// timezone](https://www.w3.org/TR/xpath-functions-31/#dt-implicit-timezone), which every
    /// date/time comparison and `fn:adjust-*-to-timezone` call reads a timezone-less operand in.
    ///
    /// Left unset, the transformation uses the implementation-defined default of UTC.
    #[must_use]
    pub const fn with_implicit_timezone(mut self, timezone: TimezoneOffset) -> Self {
        self.implicit_timezone = Some(timezone);
        self
    }

    /// The implicit timezone, if one was set.
    #[must_use]
    pub const fn implicit_timezone(&self) -> Option<TimezoneOffset> {
        self.implicit_timezone
    }

    /// Keeps, for every node of the result, which instruction made it and from which source node
    /// — see [`NodeOrigin`](crate::NodeOrigin). Off unless asked for, since it takes memory.
    #[must_use]
    pub const fn with_node_origins(mut self, keep: bool) -> Self {
        self.node_origins = keep;
        self
    }

    /// Calls `sink` with every message, at the moment `xsl:message` produces it.
    ///
    /// The messages are collected as well:
    /// [`Transformation::message_records`](crate::Transformation::message_records) and
    /// [`XsltError::messages`](crate::XsltError::messages) have them once the transformation is
    /// over. The sink runs on the thread of the transformation, which waits for it. A message in content that is evaluated
    /// twice — an `xsl:where-populated` finds out that way whether there is any — reaches the
    /// sink once, when it is certain that the content is part of the transformation.
    #[must_use]
    pub fn with_message_sink(mut self, sink: impl Fn(&Message) + Send + Sync + 'static) -> Self {
        self.message_sink = Some(MessageSink::new(sink));
        self
    }
}
