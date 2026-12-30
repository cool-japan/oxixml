//! [`ResourceError`] — why a resource a query names could not be used.

use crate::context::TextRetrievalError;
use oxixml_infoset::{ExternalEntityError, SourcePosition, XdmError};
use std::error::Error;
use std::fmt;

/// Why a resolver could not hand over the document or the text a URI names.
///
/// F&O and XSLT give all of these one error code each — `FODC0002` for `fn:doc`, `XTSE0165` for
/// `xsl:include` — because *what* went wrong is up to the implementation. The person who has to
/// put it right needs to know, so the reason is kept apart here and ends up in the message.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::Tree;
/// use oxixml_xpath::ResourceError;
///
/// let error = Tree::parse_str("<a>\n<b></a>").expect_err("not well-formed");
/// let failure = ResourceError::not_well_formed("urn:x", &error);
/// assert!(failure.to_string().starts_with("it is not well-formed XML at urn:x:2:4: "));
/// assert_eq!(ResourceError::NotFound.to_string(), "it was not found");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResourceError {
    /// The URI names nothing.
    NotFound,
    /// The resolver will not serve the URI, whether or not it names something.
    Refused {
        /// Why, as a clause: `it is outside the directory of the resolver`.
        reason: String,
    },
    /// The resource is there but could not be read.
    Unreadable {
        /// What the attempt to read it reported.
        message: String,
    },
    /// The resource was read, and is not well-formed XML.
    NotWellFormed {
        /// The URI of the resource the error is in.
        system_id: Option<String>,
        /// What is wrong with it.
        message: String,
        /// Where in it the error was found.
        position: Option<SourcePosition>,
    },
    /// The encoding asked for, or the one the resource declares, is not supported.
    UnsupportedEncoding {
        /// The name of the encoding.
        encoding: String,
    },
    /// Nothing names the encoding of the resource, and it is not UTF-8.
    UnknownEncoding,
    /// The octets of the resource are not characters in its encoding.
    InvalidOctets,
}

impl ResourceError {
    /// The failure to parse the resource at `system_id`.
    #[must_use]
    pub fn not_well_formed(system_id: impl Into<String>, error: &XdmError) -> Self {
        Self::NotWellFormed {
            system_id: Some(system_id.into()),
            message: error.message().to_owned(),
            position: error.position(),
        }
    }

    /// This error as that of a resolver of external entities, for the one declared with
    /// `system_id`.
    #[must_use]
    pub fn of_entity(self, system_id: &str) -> ExternalEntityError {
        ExternalEntityError::Io {
            system_id: system_id.to_owned(),
            source: std::io::Error::other(self),
        }
    }

    /// The refusal of a URI for `reason`.
    #[must_use]
    pub fn refused(reason: impl Into<String>) -> Self {
        Self::Refused {
            reason: reason.into(),
        }
    }
}

impl fmt::Display for ResourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("it was not found"),
            Self::Refused { reason } => write!(f, "access was refused: {reason}"),
            Self::Unreadable { message } => write!(f, "it could not be read: {message}"),
            Self::NotWellFormed {
                system_id,
                message,
                position,
            } => {
                f.write_str("it is not well-formed XML")?;
                match (system_id, position) {
                    (Some(id), Some(at)) => write!(f, " at {id}:{}:{}", at.line, at.column)?,
                    (Some(id), None) => write!(f, " in {id}")?,
                    (None, Some(at)) => write!(f, " at line {}, column {}", at.line, at.column)?,
                    (None, None) => {}
                }
                write!(f, ": {message}")
            }
            Self::UnsupportedEncoding { encoding } => {
                write!(f, "the encoding `{encoding}` is not supported")
            }
            Self::UnknownEncoding => f.write_str("nothing names its encoding, and it is not UTF-8"),
            Self::InvalidOctets => f.write_str("it cannot be decoded in its encoding"),
        }
    }
}

impl Error for ResourceError {}

impl From<&ResourceError> for TextRetrievalError {
    fn from(error: &ResourceError) -> Self {
        match error {
            // F&O 3.1 §14.8.2: `FOUT1190` for octets "that cannot be decoded into Unicode
            // characters using the specified encoding" as well as for the encoding itself, and
            // `FOUT1200` if none is specified, it cannot be inferred, and it is not UTF-8.
            ResourceError::UnsupportedEncoding { .. } | ResourceError::InvalidOctets => {
                Self::UnsupportedEncoding
            }
            ResourceError::UnknownEncoding => Self::InvalidOctets,
            ResourceError::Refused { .. } => Self::Refused,
            _ => Self::Unretrievable,
        }
    }
}
