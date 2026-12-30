//! [`XsltError`] — every failure this crate reports, under the error code a conforming
//! processor would raise.
//!
//! [XSLT 3.0 §2.14](https://www.w3.org/TR/xslt-30/#errors) names each condition with a
//! `QName` in the `err:` namespace — `XTSE0010` for a malformed stylesheet, `XTDE0640` for a
//! circular reference, `XTTE0505` for a type mismatch. The code is the part a test suite and a
//! user's `xsl:try` both key on, so it is carried structurally rather than folded into the
//! message.
//!
//! Errors raised by [`oxixml_xpath`], [`oxixml_fn`] and [`oxixml_infoset`] keep their own
//! codes when they are converted: an `XPTY0004` raised inside a `select` expression stays
//! `XPTY0004`.

use crate::location::Location;
use crate::message::Message;
use oxixml_fn::FnError;
use oxixml_infoset::{NodeRef, Sequence, XdmError};
use oxixml_xpath::XPathError;
use std::error::Error;
use std::fmt;

/// The namespace every XSLT and XPath error code lives in.
pub const ERROR_NAMESPACE: &str = "http://www.w3.org/2005/xqt-errors";

/// The stylesheet uses a construct that this processor does not implement.
pub(crate) const NOT_IMPLEMENTED: &str = "OXIXML0001";
/// The transformation has taken as many steps as it may.
pub(crate) const STEP_LIMIT: &str = "OXIXML0002";
/// The trees or the values of the transformation are larger than they may be.
pub(crate) const TREE_LIMIT: &str = "OXIXML0003";
/// The caller has cancelled the transformation.
pub(crate) const CANCELLED: &str = "OXIXML0004";
/// The stylesheet nests more deeply than the stack allows.
pub(crate) const NESTING_LIMIT: &str = "OXIXML0005";

/// Whether a failure was detected while compiling the stylesheet or while running it.
///
/// # Examples
///
/// ```
/// use oxixml_xslt::{ErrorPhase, XsltError};
///
/// assert_eq!(XsltError::stat1c("XTSE0010", "bad element").phase(), ErrorPhase::Static);
/// assert_eq!(XsltError::dynamic("XTDE0700", "unbound").phase(), ErrorPhase::Dynamic);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorPhase {
    /// Detected while compiling — a static error.
    Static,
    /// Detected while transforming — a dynamic error.
    Dynamic,
}

impl fmt::Display for ErrorPhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Static => "static",
            Self::Dynamic => "dynamic",
        })
    }
}

/// A failure to compile or to run a stylesheet.
///
/// # Examples
///
/// ```
/// use oxixml_xslt::{ErrorPhase, XsltError};
///
/// let failure = XsltError::stat1c("XTSE0010", "`xsl:nonesuch` is not an XSLT element");
/// assert_eq!(failure.code(), Some("XTSE0010"));
/// assert_eq!(failure.phase(), ErrorPhase::Static);
/// assert!(failure.to_string().starts_with("XTSE0010"));
/// ```
///
/// An error of a stylesheet that knows where it is written is displayed with its
/// [location](Self::location) in front: `styles/main.xsl:4:5: XTSE0010: …`.
#[derive(Debug, Clone)]
pub struct XsltError {
    code: Option<String>,
    namespace: Option<String>,
    message: String,
    phase: ErrorPhase,
    /// The value the failing construct associated with the error, which an `xsl:catch` body
    /// reads as `$err:value` — [XSLT 3.0 §8.3](https://www.w3.org/TR/xslt-30/#element-catch).
    /// Only a construct that *has* such a value carries one: a terminating `xsl:message` passes
    /// its content, and every condition the specification names on its own passes nothing.
    value: Option<Sequence>,
    /// Where the error is and what was said before it. Boxed: an error travels through every
    /// frame of the interpreter, and this is only read once it has arrived.
    context: Option<Box<ErrorContext>>,
}

/// The part of an [`XsltError`] that is about where and when it happened.
#[derive(Debug, Clone, Default)]
struct ErrorContext {
    /// Where the failing instruction or declaration is written.
    location: Option<Location>,
    /// What the transformation said before it failed.
    messages: Vec<Message>,
}

impl XsltError {
    /// Builds an error under `code`, detected at compile time.
    ///
    /// The method is spelled `stat1c` because `static` is a Rust keyword.
    #[must_use]
    pub fn stat1c(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: Some(code.into()),
            namespace: Some(ERROR_NAMESPACE.to_owned()),
            message: message.into(),
            phase: ErrorPhase::Static,
            value: None,
            context: None,
        }
    }

    /// Builds an error under `code`, detected at run time.
    #[must_use]
    pub fn dynamic(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: Some(code.into()),
            namespace: Some(ERROR_NAMESPACE.to_owned()),
            message: message.into(),
            phase: ErrorPhase::Dynamic,
            value: None,
            context: None,
        }
    }

    /// Builds an error whose name is not in the `err:` namespace — what `xsl:message` with
    /// `terminate="yes"` and a user's `fn:error` call produce.
    #[must_use]
    pub fn named(
        namespace: Option<String>,
        local: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: Some(local.into()),
            namespace,
            message: message.into(),
            phase: ErrorPhase::Dynamic,
            value: None,
            context: None,
        }
    }

    /// The local part of the error code, such as `XTSE0010`.
    #[must_use]
    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    /// The namespace of the error code.
    #[must_use]
    pub fn namespace(&self) -> Option<&str> {
        self.namespace.as_deref()
    }

    /// The human-readable description.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Whether the failure was static or dynamic.
    #[must_use]
    pub const fn phase(&self) -> ErrorPhase {
        self.phase
    }

    /// Whether the error carries exactly this code.
    #[must_use]
    pub fn is(&self, code: &str) -> bool {
        self.code.as_deref() == Some(code)
    }

    /// Whether the error is one of this implementation, which says nothing about the stylesheet:
    /// what it asks for is missing here, or it takes more than it may.
    pub(crate) fn is_limit(&self) -> bool {
        self.namespace() == Some(ERROR_NAMESPACE)
            && self.code().is_some_and(|code| {
                [
                    NOT_IMPLEMENTED,
                    STEP_LIMIT,
                    TREE_LIMIT,
                    CANCELLED,
                    NESTING_LIMIT,
                ]
                .contains(&code)
            })
    }

    /// Reports the error as `reason`, at the place where it was met.
    pub(crate) fn because_of(mut self, reason: Self) -> Self {
        self.code = reason.code;
        self.namespace = reason.namespace;
        self.message = reason.message;
        self
    }

    /// Re-labels the error as static.
    #[must_use]
    pub fn as_static(mut self) -> Self {
        self.phase = ErrorPhase::Static;
        self
    }

    /// Attaches the value the failing construct associated with the error.
    ///
    /// [XSLT 3.0 §8.3](https://www.w3.org/TR/xslt-30/#element-catch) hands it to an `xsl:catch`
    /// body as `$err:value`; a terminating `xsl:message` supplies the sequence its content
    /// constructed, which the suite's message-0501 reads back as an element with a comment
    /// child, so the nodes have to survive rather than being flattened into the description.
    #[must_use]
    pub(crate) fn with_value(mut self, value: Sequence) -> Self {
        self.value = Some(value);
        self
    }

    /// The value an `xsl:catch` body sees as `$err:value`, when the failing construct had one.
    #[must_use]
    pub(crate) fn value(&self) -> Option<&Sequence> {
        self.value.as_ref()
    }

    /// Records that the error passed out of a construct written at `location`.
    ///
    /// The *first* attachment wins, because an error travels outwards: the instruction that
    /// raised it attaches its own location before any of the instructions containing it get the
    /// chance, so keeping the first is what makes the location the innermost one. The position an
    /// `xsl:catch` body is meant to see is that of the failing instruction rather than of the
    /// construct that happens to catch it, which the suite's try-022 settles: with an
    /// `xsl:value-of` that divides by zero inside an `xsl:result-document` inside an `xsl:try`,
    /// the line it asserts is the `xsl:value-of`'s.
    #[must_use]
    pub(crate) fn at(mut self, location: Option<Location>) -> Self {
        if self.location().is_none() && location.is_some() {
            self.context.get_or_insert_default().location = location;
        }
        self
    }

    /// The same, for a construct that is still at hand as a node of the stylesheet.
    #[must_use]
    pub(crate) fn at_node(self, node: &NodeRef) -> Self {
        match self.location() {
            Some(_) => self,
            None => self.at(Location::of(node)),
        }
    }

    /// Whether `other` reports the same failure: the same name and the same message.
    pub(crate) fn is_same_failure(&self, other: &Self) -> bool {
        self.code == other.code
            && self.namespace == other.namespace
            && self.message == other.message
    }

    /// Names the resource the location is in, when the location does not.
    #[must_use]
    pub(crate) fn within(mut self, system_id: Option<&str>) -> Self {
        if let Some(context) = &mut self.context {
            context.location = context
                .location
                .take()
                .map(|location| location.within(system_id));
        }
        self
    }

    /// Attaches what the transformation said before it failed.
    #[must_use]
    pub(crate) fn with_messages(mut self, messages: Vec<Message>) -> Self {
        if !messages.is_empty() {
            self.context.get_or_insert_default().messages = messages;
        }
        self
    }

    /// Where the instruction, declaration or stylesheet text the error is about is written.
    ///
    /// It is the innermost one: an error in a template says where in the template, not where the
    /// template was called. An error in a stylesheet module that is not well-formed is located in
    /// that module. An error about the invocation, such as an unknown initial template, has no
    /// location.
    #[must_use]
    pub fn location(&self) -> Option<&Location> {
        self.context.as_ref()?.location.as_ref()
    }

    /// The messages the transformation produced before it failed, in order, a terminating one
    /// included. They are what [`Transformation::messages`](crate::Transformation::messages) is
    /// for a transformation that succeeds.
    #[must_use]
    pub fn messages(&self) -> &[Message] {
        self.context
            .as_ref()
            .map_or(&[], |context| context.messages.as_slice())
    }

    /// Prefixes the message with `context`, keeping the code.
    #[must_use]
    pub fn contextualize(mut self, context: &str) -> Self {
        self.message = format!("{context}: {}", self.message);
        self
    }
}

impl fmt::Display for XsltError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(location) = self.location() {
            write!(f, "{location}: ")?;
        }
        match &self.code {
            Some(code) => write!(f, "{code}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl Error for XsltError {}

impl From<XPathError> for XsltError {
    fn from(error: XPathError) -> Self {
        let phase = if error.is_static() {
            ErrorPhase::Static
        } else {
            ErrorPhase::Dynamic
        };
        Self {
            code: Some(error.name().local_name().to_owned()),
            namespace: error.name().namespace().map(str::to_owned),
            message: error.message().to_owned(),
            phase,
            value: error.error_object().cloned(),
            context: None,
        }
    }
}

impl From<FnError> for XsltError {
    fn from(error: FnError) -> Self {
        Self {
            code: Some(error.name().local_name().to_owned()),
            namespace: error.name().namespace().map(str::to_owned),
            message: error.description().to_owned(),
            phase: ErrorPhase::Dynamic,
            value: error.error_object().cloned(),
            context: None,
        }
    }
}

impl From<XdmError> for XsltError {
    fn from(error: XdmError) -> Self {
        Self {
            code: Some(error.code().to_string()),
            namespace: Some(ERROR_NAMESPACE.to_owned()),
            message: error.message().to_owned(),
            phase: ErrorPhase::Dynamic,
            value: None,
            context: None,
        }
    }
}

/// The result of every fallible operation in this crate.
pub type XsltResult<T> = Result<T, XsltError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_phases_survive_construction() {
        let failure = XsltError::stat1c("XTSE0010", "bad");
        assert!(failure.is("XTSE0010"));
        assert_eq!(failure.namespace(), Some(ERROR_NAMESPACE));
        assert_eq!(failure.phase(), ErrorPhase::Static);
        assert_eq!(failure.message(), "bad");

        let renamed = XsltError::named(Some("urn:x".to_owned()), "oops", "user error");
        assert_eq!(renamed.namespace(), Some("urn:x"));
        assert_eq!(renamed.code(), Some("oops"));
    }

    #[test]
    fn xpath_errors_keep_their_code() {
        let error = XPathError::new(oxixml_xpath::XPathErrorCode::Xpty0004, "type");
        let converted = XsltError::from(error);
        assert_eq!(converted.code(), Some("XPTY0004"));
        assert_eq!(converted.phase(), ErrorPhase::Dynamic);
    }

    #[test]
    fn context_is_prefixed_without_losing_the_code() {
        let failure = XsltError::dynamic("XTDE0700", "unbound").contextualize("in xsl:value-of");
        assert_eq!(failure.code(), Some("XTDE0700"));
        assert_eq!(failure.message(), "in xsl:value-of: unbound");
        assert_eq!(failure.to_string(), "XTDE0700: in xsl:value-of: unbound");
    }
}
