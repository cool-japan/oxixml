//! Cancelling a computation that runs.

use std::cell::RefCell;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// How a host tells a computation that its result is no longer wanted.
///
/// It is asked at every step and inside the functions that can take long. It may be given as a
/// question, which is then called that often and so has to be quick, or as a flag that some other
/// thread sets. A computation that has once been cancelled stays so, whatever the question
/// answers later: what was in progress when it stopped has no result to go on with. For the same
/// reason a `Cancellation` is not to be used for another computation after that; its clones share
/// the state.
///
/// # Examples
///
/// ```
/// use oxixml_fn::Cancellation;
/// use std::sync::Arc;
/// use std::sync::atomic::{AtomicBool, Ordering};
///
/// let flag = Arc::new(AtomicBool::new(false));
/// let cancellation = Cancellation::from_flag(Arc::clone(&flag));
/// assert!(!cancellation.is_cancelled());
/// flag.store(true, Ordering::Relaxed);
/// assert!(cancellation.is_cancelled());
/// ```
#[derive(Clone)]
pub struct Cancellation {
    asks: Arc<dyn Fn() -> bool + Send + Sync>,
    cancelled: Arc<AtomicBool>,
}

impl Cancellation {
    /// Cancels as soon as `asks` answers `true`.
    pub fn new(asks: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self {
            asks: Arc::new(asks),
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Cancels as soon as `flag` is set.
    #[must_use]
    pub fn from_flag(flag: Arc<AtomicBool>) -> Self {
        Self::new(move || flag.load(Ordering::Relaxed))
    }

    /// Whether the computation is cancelled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        if self.cancelled.load(Ordering::Relaxed) {
            return true;
        }
        let cancelled = (self.asks)();
        if cancelled {
            self.cancelled.store(true, Ordering::Relaxed);
        }
        cancelled
    }

    /// Cancels when `self` or `other` does.
    fn or(self, other: Self) -> Self {
        Self::new(move || self.is_cancelled() || other.is_cancelled())
    }
}

impl fmt::Debug for Cancellation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cancellation")
            .field("cancelled", &self.cancelled)
            .finish_non_exhaustive()
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Cancellation>> = const { RefCell::new(None) };
}

/// Whether the computation on this thread is cancelled.
pub(crate) fn is_cancelled() -> bool {
    // The question is asked of a clone, since it is the host's and may do anything.
    CURRENT
        .with(|current| current.borrow().clone())
        .is_some_and(|cancellation| cancellation.is_cancelled())
}

/// Puts `cancellation` in force on this thread, next to the one that is in force already, and
/// returns that.
pub(crate) fn declare(cancellation: Cancellation) -> Option<Cancellation> {
    let previous = CURRENT.with(|current| current.borrow().clone());
    let joined = match previous.clone() {
        Some(outer) => cancellation.or(outer),
        None => cancellation,
    };
    restore(Some(joined));
    previous
}

/// Puts back what [`declare`] returned.
pub(crate) fn restore(cancellation: Option<Cancellation>) {
    let replaced = CURRENT.with(|current| current.replace(cancellation));
    drop(replaced);
}
