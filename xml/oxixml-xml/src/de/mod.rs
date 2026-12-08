#![doc = include_str!("overview.md")]
#![doc = include_str!("text-and-value.md")]

#[macro_use]
mod macros;

mod attributes;
mod deserializer;
mod event;
mod key;
mod map;
mod resolver;
mod simple_type;
mod text;
mod var;
mod xml_read;

#[cfg(test)]
mod tests;

pub use self::attributes::AttributesDeserializer;
pub use self::deserializer::{Deserializer, from_reader, from_str};
pub use self::event::{DeEvent, PayloadEvent, Text};
pub use self::resolver::{EntityResolver, PredefinedEntityResolver};
pub use self::simple_type::SimpleTypeDeserializer;
pub use self::xml_read::{IoReader, SliceReader, XmlRead};
pub use crate::errors::serialize::DeError;

/// Greatest number of nested elements a [`Deserializer`] reads unless
/// [`Deserializer::max_depth`] sets another limit: every deserializer starts with it,
/// whichever constructor made it and whatever reader it was given, and so do [`from_str`]
/// and [`from_reader`]. An element nested more deeply is refused with a
/// [`DeError::Custom`] that names the limit. The reader's own [`Config::max_element_depth`]
/// (1024 by default, [`DEFAULT_MAX_ELEMENT_DEPTH`]) applies as well.
///
/// The elements counted are those the deserializer is inside, each from the start tag it
/// takes to the end of the element. An element it skips, such as an unknown field, counts as
/// one level, and nothing inside it counts. Elements read ahead and kept to be read later, as
/// the `overlapped-lists` feature keeps those between the items of a list, count only once
/// they are read.
///
/// The limit bounds the recursion, not the stack it takes. Each nested element is read by
/// a call of the [`Deserialize`] implementation of the type it is deserialized into, and
/// the stack a call takes depends on that type and on the build profile. On a thread with
/// a 2 MiB stack, the default for a spawned thread, a structure of fifteen fields with a
/// list of children of its own type overflows the stack at about 950 nested elements in a
/// release build and 150 in a debug build. In a debug build, a structure of forty optional
/// string fields with such a list overflows it at 63 nested elements, and an untagged enum
/// of twenty such fields with an optional child of its own type at 126, both fewer than
/// this limit allows. A caller reading heavy types on a small stack lowers the limit with
/// [`Deserializer::max_depth`]; to read a document nested more deeply, it raises the limit
/// (and the reader's, past 1024) and deserializes on a thread with enough stack. 128 is
/// also the depth `serde_json` allows by default.
///
/// [`Config::max_element_depth`]: crate::reader::Config::max_element_depth
/// [`DEFAULT_MAX_ELEMENT_DEPTH`]: crate::reader::DEFAULT_MAX_ELEMENT_DEPTH
/// [`Deserialize`]: serde::Deserialize
pub const DEFAULT_MAX_DEPTH: usize = 128;

/// Data represented by a text node or a CDATA node. XML markup is not expected
pub(crate) const TEXT_KEY: &str = "$text";
/// Data represented by any XML markup inside
pub(crate) const VALUE_KEY: &str = "$value";
