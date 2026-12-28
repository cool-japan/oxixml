//! [`Message`] — what `xsl:message` tells the host.

use crate::location::Location;
use std::fmt;
use std::sync::Arc;

/// One message a transformation produced
/// ([XSLT 3.0 §23.1](https://www.w3.org/TR/xslt-30/#element-message)).
///
/// # Examples
///
/// ```
/// use oxixml_infoset::Tree;
/// use oxixml_xslt::{Parameters, Stylesheet};
/// use std::sync::{Arc, Mutex};
///
/// let compiled = Stylesheet::compile_str(
///     "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
///        <xsl:template match='/'>\
///          <xsl:message>careful</xsl:message>\
///          <xsl:message terminate='yes'>too late</xsl:message>\
///        </xsl:template>\
///      </xsl:stylesheet>",
/// )?;
/// let heard = Arc::new(Mutex::new(Vec::new()));
/// let sink = Arc::clone(&heard);
/// let parameters = Parameters::new().with_message_sink(move |message| {
///     if let Ok(mut heard) = sink.lock() {
///         heard.push((message.text().to_owned(), message.terminates()));
///     }
/// });
/// let source = Tree::parse_str("<a/>")?;
/// let error = compiled
///     .transform_with(&source.root(), &parameters)
///     .expect_err("the second message ends the transformation");
/// assert_eq!(
///     *heard.lock().expect("no sink panicked"),
///     [("careful".to_owned(), false), ("too late".to_owned(), true)]
/// );
/// // Without a sink, the messages of a transformation that fails travel with the error.
/// assert_eq!(error.messages().len(), 2);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    text: String,
    terminates: bool,
    location: Option<Location>,
}

impl Message {
    pub(crate) const fn new(text: String, terminates: bool, location: Option<Location>) -> Self {
        Self {
            text,
            terminates,
            location,
        }
    }

    /// The text of the message.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether the instruction ends the transformation, `terminate="yes"`.
    ///
    /// An `xsl:try` around it may still recover from that.
    #[must_use]
    pub const fn terminates(&self) -> bool {
        self.terminates
    }

    /// Where the `xsl:message` is written.
    #[must_use]
    pub const fn location(&self) -> Option<&Location> {
        self.location.as_ref()
    }
}

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(location) = &self.location {
            write!(f, "{location}: ")?;
        }
        f.write_str(&self.text)
    }
}

/// The function a host wants called with every message.
#[derive(Clone)]
pub(crate) struct MessageSink(Arc<dyn Fn(&Message) + Send + Sync>);

impl MessageSink {
    pub(crate) fn new(sink: impl Fn(&Message) + Send + Sync + 'static) -> Self {
        Self(Arc::new(sink))
    }

    pub(crate) fn send(&self, message: &Message) {
        (self.0)(message);
    }
}

impl fmt::Debug for MessageSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageSink").finish_non_exhaustive()
    }
}
