//! [`Text`] — the characters of a string value.

use crate::memory::Held;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::Arc;

/// The length from which copies share their characters. Up to it, copying them costs no more
/// than counting the references would.
const SHARED_FROM: usize = 256;

/// The length up to which a text does not count by itself: it takes less than the value it is.
const SHORT: usize = 32;

/// The characters of a string value, which dereference to a [`str`].
///
/// The copies of a long text share its characters, so that a variable that holds one can be
/// referred to any number of times. They [count](crate::memory) once.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::Text;
///
/// let text = Text::from("Emma");
/// assert_eq!(&*text, "Emma");
/// assert_eq!(text.len(), 4);
/// assert_eq!(text.into_string(), "Emma");
/// ```
#[derive(Clone)]
pub struct Text(Kept);

#[derive(Clone)]
enum Kept {
    Own(Characters),
    Shared(Arc<Characters>),
}

struct Characters(String);

impl Characters {
    #[inline]
    fn new(text: String) -> Self {
        if text.capacity() > SHORT {
            crate::memory::take(text.capacity());
        }
        Self(text)
    }

    #[inline]
    fn discount(&self) {
        if self.0.capacity() > SHORT {
            crate::memory::give_back(self.0.capacity());
        }
    }

    fn into_string(mut self) -> String {
        self.discount();
        std::mem::take(&mut self.0)
    }
}

impl Clone for Characters {
    #[inline]
    fn clone(&self) -> Self {
        Self::new(self.0.clone())
    }
}

impl Drop for Characters {
    #[inline]
    fn drop(&mut self) {
        self.discount();
    }
}

impl Text {
    /// The characters.
    #[must_use]
    #[inline]
    pub fn as_str(&self) -> &str {
        match &self.0 {
            Kept::Own(characters) => &characters.0,
            Kept::Shared(characters) => &characters.0,
        }
    }

    /// The characters as a string, which are copied only where other values share them.
    #[must_use]
    pub fn into_string(self) -> String {
        match self.0 {
            Kept::Own(characters) => characters.into_string(),
            Kept::Shared(characters) => match Arc::try_unwrap(characters) {
                Ok(characters) => characters.into_string(),
                Err(shared) => shared.0.clone(),
            },
        }
    }
}

impl From<String> for Text {
    #[inline]
    fn from(text: String) -> Self {
        let long = text.len() >= SHARED_FROM;
        let characters = Characters::new(text);
        Self(match long {
            true => Kept::Shared(Arc::new(characters)),
            false => Kept::Own(characters),
        })
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Self::from(text.to_owned())
    }
}

impl Deref for Text {
    type Target = str;

    #[inline]
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        self
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Text {}

impl Hash for Text {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self)
    }
}

/// The octets of a binary value, which dereference to a slice of [`u8`].
///
/// Copies share them, and they [count](crate::memory) once.
#[derive(Debug, Clone)]
pub struct Octets(Arc<(Vec<u8>, Held)>);

impl From<Vec<u8>> for Octets {
    fn from(octets: Vec<u8>) -> Self {
        let held = Held::new(octets.capacity());
        Self(Arc::new((octets, held)))
    }
}

impl Deref for Octets {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0.0
    }
}

impl PartialEq for Octets {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Octets {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_no_larger_than_a_string() {
        assert_eq!(size_of::<Text>(), size_of::<String>());
    }

    #[test]
    fn the_copies_of_a_long_text_are_one() {
        let text = Text::from("x".repeat(SHARED_FROM));
        let copy = text.clone();
        assert_eq!(text.as_ptr(), copy.as_ptr());
        assert_eq!(copy.into_string(), *text);
        let short = Text::from("x".repeat(SHARED_FROM - 1));
        assert_ne!(short.as_ptr(), short.clone().as_ptr());
    }
}
