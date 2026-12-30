//! Resource limits applied while general entities are expanded.
//!
//! The [No Recursion] constraint only forbids an entity that refers to *itself*.
//! It says nothing about a document in which every entity has a distinct name
//! but each one references the previous one several times — the classic
//! "billion laughs" bomb, whose expanded size grows exponentially while its
//! nesting depth stays small. A conforming non-validating processor is free to
//! stop expanding such a document instead of running out of time or memory
//! (section 4.4.3 leaves the treatment of unexpanded entities to the processor),
//! so the well-formedness checker charges every expansion against a budget that
//! is shared by the whole document. Its limits, and the depth to which it follows
//! references, are those the reader's [`Config`] sets.
//!
//! [No Recursion]: https://www.w3.org/TR/xml/#norecursion

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::errors::WellFormedError;
use crate::reader::{
    Config, DEFAULT_MAX_ENTITY_DEPTH, DEFAULT_MAX_ENTITY_EXPANSIONS,
    DEFAULT_MAX_EXPANDED_ENTITY_BYTES,
};

/// The limits on entity expansion that the well-formedness checker applies,
/// taken from the reader's [`Config`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    /// Greatest number of general entities that may be open at once:
    /// [`Config::max_entity_depth`].
    pub(crate) depth: usize,
    /// Greatest number of expansions: [`Config::max_entity_expansions`].
    pub(crate) expansions: usize,
    /// Greatest total size of the expanded replacement text, in bytes:
    /// [`Config::max_expanded_entity_bytes`].
    pub(crate) bytes: usize,
}

impl Limits {
    /// The limits `config` sets.
    #[inline]
    pub(crate) const fn of(config: &Config) -> Self {
        Self {
            depth: config.max_entity_depth,
            expansions: config.max_entity_expansions,
            bytes: config.max_expanded_entity_bytes,
        }
    }

    /// Checks that an entity may be opened while `open` entities already are.
    ///
    /// # Errors
    ///
    /// Returns [`WellFormedError::EntityExpansionLimit`] when `open` entities
    /// are already as many as [`Self::depth`] allows.
    pub(crate) fn check_depth(&self, entity: &str, open: usize) -> Result<(), WellFormedError> {
        if open >= self.depth {
            return Err(WellFormedError::EntityExpansionLimit {
                entity: entity.to_owned(),
                limit: "limit on the nesting depth of entities",
            });
        }
        Ok(())
    }

    /// Checks that `expansions` expansions, the last of them that of `entity`, are not too many.
    fn check_expansions(&self, entity: &str, expansions: usize) -> Result<(), WellFormedError> {
        if expansions > self.expansions {
            return Err(WellFormedError::EntityExpansionLimit {
                entity: entity.to_owned(),
                limit: "limit on the number of entity expansions",
            });
        }
        Ok(())
    }

    /// Checks that `bytes` bytes of replacement text, the last that of `entity`, are not too many.
    fn check_bytes(&self, entity: &str, bytes: usize) -> Result<(), WellFormedError> {
        if bytes > self.bytes {
            return Err(WellFormedError::EntityExpansionLimit {
                entity: entity.to_owned(),
                limit: "limit on the total size of expanded entities",
            });
        }
        Ok(())
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            depth: DEFAULT_MAX_ENTITY_DEPTH,
            expansions: DEFAULT_MAX_ENTITY_EXPANSIONS,
            bytes: DEFAULT_MAX_EXPANDED_ENTITY_BYTES,
        }
    }
}

/// Expansions and the size of their replacement text, counted by one check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    /// Number of expansions.
    pub(crate) expansions: usize,
    /// Total size of the replacement text, in bytes.
    pub(crate) bytes: usize,
}

impl Tally {
    /// Charges one expansion, as [`Budget::charge`] does.
    ///
    /// # Errors
    ///
    /// Returns [`WellFormedError::EntityExpansionLimit`] once either limit is exhausted.
    pub(crate) fn charge(
        &mut self,
        entity: &str,
        len: usize,
        limits: &Limits,
    ) -> Result<(), WellFormedError> {
        self.expansions = self.expansions.saturating_add(1);
        limits.check_expansions(entity, self.expansions)?;
        self.bytes = self.bytes.saturating_add(len);
        limits.check_bytes(entity, self.bytes)
    }

    /// Charges `expansions` expansions of `bytes` bytes in all, at once, as
    /// [`Budget::charge_all`] does.
    pub(crate) fn charge_all(&mut self, expansions: usize, bytes: usize, limits: &Limits) -> bool {
        let expansions = self.expansions.saturating_add(expansions);
        let bytes = self.bytes.saturating_add(bytes);
        let within = expansions <= limits.expansions && bytes <= limits.bytes;
        if within {
            *self = Self { expansions, bytes };
        }
        within
    }

    /// What was charged since the tally was `before`.
    pub(crate) const fn since(self, before: Self) -> Self {
        Self {
            expansions: self.expansions.saturating_sub(before.expansions),
            bytes: self.bytes.saturating_sub(before.bytes),
        }
    }
}

/// A budget for general entity expansion, shared by every checker that works on
/// the same document (the document entity and all nested entity checkers).
#[derive(Debug, Default)]
pub(crate) struct Budget {
    /// Number of expansions performed so far.
    expansions: AtomicUsize,
    /// Total size of the replacement text expanded so far, in bytes.
    bytes: AtomicUsize,
    /// The most entities open at once that a depth check has let through since
    /// [`Self::swap_deepest`] last set it.
    deepest: AtomicUsize,
    /// How many replacement texts the checks have read, which the tests count.
    #[cfg(test)]
    pub(crate) texts_read: AtomicUsize,
}

impl Budget {
    /// Creates a fresh, shared budget.
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Charges one expansion of `entity`, whose replacement text is `len` bytes
    /// long, against the budget and `limits`.
    ///
    /// # Errors
    ///
    /// Returns [`WellFormedError::EntityExpansionLimit`] once either limit is
    /// exhausted. The budget stays exhausted afterwards, so the error is
    /// reported again for every further expansion attempt.
    pub(crate) fn charge(
        &self,
        entity: &str,
        len: usize,
        limits: &Limits,
    ) -> Result<(), WellFormedError> {
        let expansions = self.expansions.fetch_add(1, Ordering::Relaxed) + 1;
        limits.check_expansions(entity, expansions)?;
        let bytes = self.bytes.fetch_add(len, Ordering::Relaxed) + len;
        limits.check_bytes(entity, bytes)
    }

    /// What has been charged so far.
    pub(crate) fn tally(&self) -> Tally {
        let (expansions, bytes) = self.totals();
        Tally { expansions, bytes }
    }

    /// Adds what a check has charged against the limits itself, starting from [`Self::tally`].
    pub(crate) fn add(&self, spent: Tally) {
        self.expansions
            .fetch_add(spent.expansions, Ordering::Relaxed);
        self.bytes.fetch_add(spent.bytes, Ordering::Relaxed);
    }

    /// The expansions and the bytes charged so far.
    pub(crate) fn totals(&self) -> (usize, usize) {
        (
            self.expansions.load(Ordering::Relaxed),
            self.bytes.load(Ordering::Relaxed),
        )
    }

    /// Charges `expansions` expansions of `bytes` bytes in all, at once, when `limits` leave
    /// room for all of them, and tells whether it did; charges nothing otherwise, so that
    /// expanding them one by one finds the one that passes a limit.
    pub(crate) fn charge_all(&self, expansions: usize, bytes: usize, limits: &Limits) -> bool {
        let (spent, spent_bytes) = self.totals();
        if spent.saturating_add(expansions) > limits.expansions
            || spent_bytes.saturating_add(bytes) > limits.bytes
        {
            return false;
        }
        self.expansions.fetch_add(expansions, Ordering::Relaxed);
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        true
    }

    /// Records that `open` entities are open at once.
    pub(crate) fn reach(&self, open: usize) {
        self.deepest.fetch_max(open, Ordering::Relaxed);
    }

    /// The most entities open at once since [`Self::swap_deepest`] last set it.
    pub(crate) fn deepest(&self) -> usize {
        self.deepest.load(Ordering::Relaxed)
    }

    /// Sets the most entities open at once to `open`, and returns what it was.
    pub(crate) fn swap_deepest(&self, open: usize) -> usize {
        self.deepest.swap(open, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_expansions() {
        let limits = Limits::default();
        let budget = Budget::new();
        for _ in 0..DEFAULT_MAX_ENTITY_EXPANSIONS {
            assert!(budget.charge("e", 1, &limits).is_ok());
        }
        assert!(matches!(
            budget.charge("e", 1, &limits),
            Err(WellFormedError::EntityExpansionLimit { .. })
        ));
    }

    #[test]
    fn counts_bytes() {
        let limits = Limits::default();
        let budget = Budget::new();
        assert!(
            budget
                .charge("e", DEFAULT_MAX_EXPANDED_ENTITY_BYTES, &limits)
                .is_ok()
        );
        assert!(matches!(
            budget.charge("e", 1, &limits),
            Err(WellFormedError::EntityExpansionLimit { .. })
        ));
    }

    #[test]
    fn is_shared_between_clones() {
        let limits = Limits::default();
        let budget = Budget::new();
        let clone = Arc::clone(&budget);
        assert!(
            clone
                .charge("e", DEFAULT_MAX_EXPANDED_ENTITY_BYTES, &limits)
                .is_ok()
        );
        assert!(matches!(
            budget.charge("e", 1, &limits),
            Err(WellFormedError::EntityExpansionLimit { .. })
        ));
    }

    #[test]
    fn the_limits_are_those_the_configuration_sets() {
        let mut config = Config::default();
        assert_eq!(Limits::of(&config), Limits::default());
        config.max_entity_depth = 3;
        config.max_entity_expansions = 2;
        config.max_expanded_entity_bytes = 10;
        let limits = Limits::of(&config);
        let budget = Budget::new();
        assert!(budget.charge("e", 5, &limits).is_ok());
        assert!(budget.charge("e", 5, &limits).is_ok());
        assert!(budget.charge("e", 0, &limits).is_err());
        let budget = Budget::new();
        assert!(budget.charge("e", 11, &limits).is_err());
        assert!(limits.check_depth("e", 2).is_ok());
        assert!(matches!(
            limits.check_depth("e", 3),
            Err(WellFormedError::EntityExpansionLimit { limit, .. })
                if limit.contains("nesting depth")
        ));
    }
}
