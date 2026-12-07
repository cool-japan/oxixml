//! The lists of declarations the import-precedence checks scan, whose entries are counted each
//! time one is visited in a test build.

/// A list of declarations that the import-precedence checks scan.
///
/// The list can only be read entry by entry through its iterator, and in a test build every
/// entry the iterator hands out is counted, wherever the visit is written. A check that came to
/// scan the list once per entry — the quadratic cost the checks were rewritten to avoid — would
/// therefore show in the guards of `cost_tests` as a count that grows with the square of the
/// declarations, and not only one that counts the passes of a loop.
#[derive(Debug)]
pub(crate) struct Examined<T>(Vec<T>);

impl<T> Default for Examined<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Examined<T> {
    /// Adds an entry at the end.
    pub(crate) fn push(&mut self, entry: T) {
        self.0.push(entry);
    }

    /// The entries, in the order they were added, each counted as it is handed out.
    pub(crate) fn iter(&self) -> Entries<'_, T> {
        self.into_iter()
    }
}

/// The iterator over an [`Examined`] list.
pub(crate) type Entries<'a, T> = std::iter::Inspect<std::slice::Iter<'a, T>, fn(&&'a T)>;

impl<'a, T> IntoIterator for &'a Examined<T> {
    type Item = &'a T;
    type IntoIter = Entries<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().inspect(note::<T>)
    }
}

/// Counts one visit to an entry, in a test build.
fn note<T>(_entry: &&T) {
    #[cfg(test)]
    super::cost_tests::note_examined();
}
