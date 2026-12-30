//! The entities being expanded, one inside another.

use std::collections::HashSet;

/// How many names are looked through one by one, which is quicker than hashing for the few
/// entities that are open at once in any ordinary document.
const FEW: usize = 32;

/// The names of the entities being expanded, for WFC: No Recursion (XML 1.0 §4.1): opening one
/// costs the same however many are open, up to whatever depth the limits allow.
#[derive(Debug, Default)]
pub(crate) struct OpenEntities<'a> {
    /// Outermost first.
    names: Vec<&'a str>,
    /// The names past the first [`FEW`].
    more: HashSet<&'a str>,
}

impl<'a> OpenEntities<'a> {
    pub(crate) fn len(&self) -> usize {
        self.names.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Whether the entity `name` is open.
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.names.iter().take(FEW).any(|open| *open == name)
            || (self.names.len() > FEW && self.more.contains(name))
    }

    /// Opens the entity `name`, which is not open yet, in the one opened last.
    pub(crate) fn open(&mut self, name: &'a str) {
        if self.names.len() >= FEW {
            self.more.insert(name);
        }
        self.names.push(name);
    }

    /// Closes the entity opened last.
    pub(crate) fn close(&mut self) {
        if let Some(closed) = self.names.pop()
            && self.names.len() >= FEW
        {
            self.more.remove(closed);
        }
    }

    /// The names, outermost first, for an error.
    pub(crate) fn chain(&self) -> Vec<String> {
        self.names.iter().map(|&name| name.to_owned()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_open_entity_is_known_until_it_is_closed() {
        let names: Vec<String> = (0..3 * FEW).map(|i| format!("e{i}")).collect();
        let mut open = OpenEntities::default();
        for (depth, name) in names.iter().enumerate() {
            assert!(!open.contains(name));
            open.open(name);
            assert_eq!(open.len(), depth + 1);
            assert!(names.iter().take(depth + 1).all(|name| open.contains(name)));
        }
        assert_eq!(open.chain(), names);
        for name in names.iter().rev() {
            assert!(open.contains(name));
            open.close();
            assert!(!open.contains(name));
        }
        assert!(open.is_empty() && open.more.is_empty());
    }
}
