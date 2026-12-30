//! Stopping an evaluation from outside.
//!
//! A match over a long input can take long without being catastrophic. A host that has given the
//! work a deadline, or that lets it be cancelled, installs a question here that the engines ask
//! now and then while they run.

use std::cell::Cell;

use crate::RegexError;

/// How many steps of an engine lie between two questions.
const INTERVAL: u32 = 4096;

/// Answers whether so many bytes may be in use.
type Allows = fn(usize) -> bool;

thread_local! {
    static QUESTION: Cell<Option<fn() -> bool>> = const { Cell::new(None) };
    /// The steps since the last question that finished evaluations have made. A search tries a
    /// match at many positions, and a replacement makes many searches, none of which need be long.
    static MADE: Cell<u32> = const { Cell::new(0) };
    static MEMORY: Cell<Option<Allows>> = const { Cell::new(None) };
}

/// Lets `stop` end the evaluations on this thread until the returned guard is dropped.
///
/// While the guard lives, every method of [`Regex`](crate::Regex) that evaluates a pattern calls
/// `stop` from time to time, and gives up with [`RegexError::Interrupted`] once it answers
/// `true`. [`Regex::is_match`](crate::Regex::is_match), which has no error to return, answers
/// `false` then. `None` lets the evaluations run to their end.
///
/// # Examples
///
/// ```
/// use oxixml_regex::{Regex, RegexError, interrupt_when};
///
/// let regex = Regex::xpath("(a|b)*c", "")?;
/// let input = "ab".repeat(10_000);
/// let guard = interrupt_when(Some(|| true));
/// assert_eq!(regex.try_is_match(&input), Err(RegexError::Interrupted));
/// drop(guard);
/// assert_eq!(regex.try_is_match(&input), Ok(false));
/// # Ok::<(), RegexError>(())
/// ```
#[must_use = "the question is withdrawn when the guard is dropped"]
pub fn interrupt_when(stop: Option<fn() -> bool>) -> InterruptGuard {
    InterruptGuard {
        previous: QUESTION.replace(stop),
    }
}

/// Withdraws what [`interrupt_when`] installed when it is dropped.
#[derive(Debug)]
pub struct InterruptGuard {
    previous: Option<fn() -> bool>,
}

impl Drop for InterruptGuard {
    fn drop(&mut self) {
        QUESTION.set(self.previous);
    }
}

/// Lets `allows` limit what patterns and their evaluation take on this thread until the returned
/// guard is dropped.
///
/// A pattern takes many times the memory of its text, and one with many groups can have an
/// evaluation keep the positions of all of them many times over. While the guard lives,
/// `allows` is called with the bytes that are about to be in use, and once it answers `false`
/// the pattern is not compiled or its evaluation gives up, both with
/// [`RegexError::Interrupted`]. `None` sets no limit.
///
/// # Examples
///
/// ```
/// use oxixml_regex::{Regex, RegexError, limit_memory};
///
/// let groups = "(a?)".repeat(2_000);
/// let regex = Regex::xpath(&groups, "")?;
/// let input = "a".repeat(2_000);
/// let guard = limit_memory(Some(|bytes| bytes < 1_000_000));
/// assert_eq!(regex.try_is_match(&input), Err(RegexError::Interrupted));
/// drop(guard);
/// assert_eq!(regex.try_is_match(&input), Ok(true));
/// # Ok::<(), RegexError>(())
/// ```
#[must_use = "the limit ends when the guard is dropped"]
pub fn limit_memory(allows: Option<fn(usize) -> bool>) -> MemoryGuard {
    MemoryGuard {
        previous: MEMORY.replace(allows),
    }
}

/// Withdraws what [`limit_memory`] installed when it is dropped.
#[derive(Debug)]
pub struct MemoryGuard {
    previous: Option<Allows>,
}

impl Drop for MemoryGuard {
    fn drop(&mut self) {
        MEMORY.set(self.previous);
    }
}

/// Asks for `bytes` in all.
///
/// # Errors
///
/// [`RegexError::Interrupted`] when the host does not allow for them.
pub(crate) fn ask_for(bytes: usize) -> Result<(), RegexError> {
    match MEMORY.get() {
        Some(allows) if !allows(bytes) => Err(RegexError::Interrupted),
        _ => Ok(()),
    }
}

/// What an evaluation keeps: a number of things of one size, which is asked for as it grows.
pub(crate) struct Kept {
    size: usize,
    /// How many there may be before the host is asked again.
    allowed: usize,
}

impl Kept {
    /// Nothing yet, of things that take `size` bytes each.
    pub(crate) const fn new(size: usize) -> Self {
        // What a few take is not worth a question.
        Self {
            size,
            allowed: 4096 / size,
        }
    }

    /// Makes sure that `count` may be kept.
    ///
    /// # Errors
    ///
    /// As [`ask_for`].
    #[inline]
    pub(crate) fn ask(&mut self, count: usize) -> Result<(), RegexError> {
        if count <= self.allowed {
            return Ok(());
        }
        // A quarter more than there are, so that the question is not asked for each of them.
        let allowed = count.saturating_add(count / 4);
        ask_for(allowed.saturating_mul(self.size))?;
        self.allowed = allowed;
        Ok(())
    }
}

/// Counts the steps of one evaluation, after those of the evaluations before it.
pub(crate) struct Watch {
    stop: Option<fn() -> bool>,
    steps: u32,
}

impl Watch {
    pub(crate) fn new() -> Self {
        Self {
            stop: QUESTION.get(),
            steps: MADE.get().saturating_add(1),
        }
    }

    /// Counts `steps` more.
    ///
    /// # Errors
    ///
    /// [`RegexError::Interrupted`] when it is time to ask and the answer is to stop.
    #[inline]
    pub(crate) fn step(&mut self, steps: usize) -> Result<(), RegexError> {
        let Some(stop) = self.stop else {
            return Ok(());
        };
        self.steps = self
            .steps
            .saturating_add(u32::try_from(steps).unwrap_or(u32::MAX));
        if self.steps < INTERVAL {
            return Ok(());
        }
        self.steps = 0;
        match stop() {
            true => Err(RegexError::Interrupted),
            false => Ok(()),
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if self.stop.is_some() {
            MADE.set(self.steps);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Regex;

    /// Each match is far shorter than the interval between two questions.
    #[test]
    fn many_short_matches_are_interrupted_too() -> Result<(), RegexError> {
        let input = "ab ".repeat(20_000);
        for pattern in ["[a-z]b", "(a)b\\1?"] {
            let regex = Regex::xpath(pattern, "")?;
            let guard = interrupt_when(Some(|| true));
            assert_eq!(
                regex.replace(&input, "x"),
                Err(RegexError::Interrupted),
                "{pattern}"
            );
            drop(guard);
            assert!(regex.replace(&input, "x").is_ok());
        }
        Ok(())
    }

    fn ten_million(bytes: usize) -> bool {
        bytes <= 10_000_000
    }

    /// Every way to take a branch again has the positions of all groups of its own. `(a?)`
    /// matches the empty string, so all of these match.
    #[test]
    fn the_positions_of_groups_are_limited() -> Result<(), RegexError> {
        let input = "a".repeat(5_000);
        for pattern in ["(a?)".repeat(5_000), "(a?)".repeat(5_000) + "\\1"] {
            let regex = Regex::xpath(&pattern, "")?;
            let guard = limit_memory(Some(ten_million));
            assert_eq!(regex.try_is_match(&input), Err(RegexError::Interrupted));
            drop(guard);
        }
        Ok(())
    }

    #[test]
    fn a_pattern_is_limited() -> Result<(), RegexError> {
        let pattern = "a".repeat(1_000_000);
        let guard = limit_memory(Some(ten_million));
        for flags in ["", "q", "x"] {
            assert_eq!(
                Regex::xpath(&pattern, flags).err(),
                Some(RegexError::Interrupted)
            );
        }
        assert!(Regex::xsd(&pattern).is_err());
        assert!(Regex::xpath("a{1000}", "")?.is_match(&"a".repeat(1000)));
        drop(guard);
        Ok(())
    }

    /// F&O 3.1 5.6.4: `$0` is what was matched, as often as it is written.
    #[test]
    fn a_replacement_stops_where_it_is_too_long() -> Result<(), RegexError> {
        let regex = Regex::xpath("a+", "")?;
        let input = "a".repeat(100_000);
        let replacement = "$0".repeat(1_000_000);
        assert_eq!(regex.replace_within(&input, &replacement, 1_000_000)?, None);
        assert_eq!(regex.replace("baac", "<$0$1\\$\\\\é>")?, "b<aa$\\é>c");
        Ok(())
    }
}
