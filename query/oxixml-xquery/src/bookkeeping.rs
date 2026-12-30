//! A count of the work compiling a program spends on bookkeeping — duplicate checks, the lookups
//! that decide which declarations each module sees, every comparison of two declared names and
//! every element read from the lists of modules, declarations, references and calls — kept only
//! in test builds.
//!
//! Compiling a program has to cost time in proportion to its size: a library may be a chain of
//! thousands of modules, or one module of thousands of functions, and a step repeated for every
//! pair of them takes quadratic time. The declared names are compared only through [`Tallied`],
//! and the lists are read only through [`TalliedVec`], so a scan over either is counted element
//! by element, and a test can bound the work without a clock.

use std::fmt;
use std::hash::{Hash, Hasher};

/// A declared name, or anything else bookkeeping compares, whose every comparison is counted.
/// Hashing is not counted: it looks at one value, not at the others.
#[derive(Clone, Debug)]
pub(crate) struct Tallied<T>(pub(crate) T);

impl<T: PartialEq> PartialEq for Tallied<T> {
    fn eq(&self, other: &Self) -> bool {
        tally(1);
        self.0 == other.0
    }
}

impl<T: Eq> Eq for Tallied<T> {}

impl<T: Hash> Hash for Tallied<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl<T: fmt::Display> fmt::Display for Tallied<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A list whose elements can only be read one by one, each counted as it is.
#[derive(Clone, Debug)]
pub(crate) struct TalliedVec<T>(Vec<T>);

impl<T> Default for TalliedVec<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> TalliedVec<T> {
    pub(crate) fn push(&mut self, value: T) {
        self.0.push(value);
    }

    /// The elements, each counted as it is yielded.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.0.iter().inspect(|_| tally(1))
    }

    /// The elements from `mark` on, for changing, each counted as it is yielded.
    pub(crate) fn iter_mut_from(&mut self, mark: usize) -> impl Iterator<Item = &mut T> {
        self.0.iter_mut().skip(mark).inspect(|_| tally(1))
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Forgets every element from `len` on.
    pub(crate) fn truncate(&mut self, len: usize) {
        self.0.truncate(len);
    }

    /// The list itself, once bookkeeping is done with it.
    pub(crate) fn into_vec(self) -> Vec<T> {
        self.0
    }
}

/// Reads one element, in the tests of what builds such a list.
#[cfg(test)]
impl<T> std::ops::Index<usize> for TalliedVec<T> {
    type Output = T;

    fn index(&self, index: usize) -> &T {
        tally(1);
        &self.0[index]
    }
}

/// Where each of a set of names is in scope: stretches of a module's text, which may overlap.
#[derive(Debug, Default)]
pub(crate) struct Scopes {
    /// The start of each stretch, ascending, and the furthest end of it and the ones before.
    stretches: Vec<(usize, usize)>,
}

impl Scopes {
    /// The scopes of the stretches `ends` holds, each a start and one past the end.
    pub(crate) fn new(mut stretches: Vec<(usize, usize)>) -> Self {
        stretches.sort_unstable();
        let mut furthest = 0;
        for (_, end) in &mut stretches {
            tally(1);
            furthest = furthest.max(*end);
            *end = furthest;
        }
        Self { stretches }
    }

    /// Whether one of the stretches holds `offset`: whether one that starts at it or before ends
    /// after it.
    pub(crate) fn hold(&self, offset: usize) -> bool {
        let started = self.stretches.partition_point(|(at, _)| *at <= offset);
        started
            .checked_sub(1)
            .and_then(|last| self.stretches.get(last))
            .is_some_and(|(_, furthest)| offset < *furthest)
    }
}

#[cfg(test)]
thread_local! {
    static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Records `steps` steps of bookkeeping.
#[cfg(test)]
pub(crate) fn tally(steps: usize) {
    STEPS.with(|count| count.set(count.get().saturating_add(steps)));
}

/// Records nothing outside test builds.
#[cfg(not(test))]
#[inline(always)]
pub(crate) fn tally(_steps: usize) {}

/// The steps recorded on this thread since the last call, resetting the count.
#[cfg(test)]
pub(crate) fn take() -> usize {
    STEPS.with(|count| count.replace(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_and_nested_stretches_hold_what_any_of_them_does() {
        let scopes = Scopes::new(vec![(20, 25), (0, 10), (2, 4), (22, 30)]);
        let held: Vec<usize> = (0..32).filter(|offset| scopes.hold(*offset)).collect();
        let expected: Vec<usize> = (0..10).chain(20..30).collect();
        assert_eq!(held, expected);
        assert!(!Scopes::default().hold(0));
    }
}
