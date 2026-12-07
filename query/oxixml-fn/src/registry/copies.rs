//! A count of the registry entries copied because a registry that shared its entries with a
//! clone was changed, kept per thread so that a test sees only its own work.

use std::cell::Cell;

thread_local! {
    static COPIED: Cell<u64> = const { Cell::new(0) };
}

/// Records that `entries` entries are about to be copied.
pub(super) fn record(entries: usize) {
    let entries = u64::try_from(entries).unwrap_or(u64::MAX);
    COPIED.with(|copied| copied.set(copied.get().saturating_add(entries)));
}

/// The entries copied on the current thread so far.
pub(super) fn total() -> u64 {
    COPIED.with(Cell::get)
}
