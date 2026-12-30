//! What the values of a computation hold in memory, and a limit on it.
//!
//! A query of a few characters can ask for any amount of memory: `string-join` over a repeated
//! string, a `for` within a `for`. A process that cannot have what it asks for ends, and no host
//! can catch that. A host that evaluates what others have written therefore
//! [declares](MemoryLimit::declare) how much the values of the evaluation may hold.
//!
//! What counts is the text of strings, the octets of binary values, the items of
//! sequences, the members of arrays and the entries of maps, wherever they are held on the thread,
//! and what an evaluator [adds](Held) of its own: the compiled form of an expression or stylesheet,
//! serialized text, sort keys, the index of an `xsl:key` and messages, for instance. A string that several values share counts once.
//! A short string and the buffer of a single item are taken to be part of what holds them.
//! Nodes do not count beyond the reference to them. The count is kept whether or not there is a
//! limit, so that a value that was there before is no part of what is limited.
//!
//! An operation asks with [`reserve`] before it takes much more than it was given, and the
//! evaluators [`check`] at every step. The working memory of a single step, a copy that is made
//! before the original goes away for instance, can come on top of the limit.
//!
//! The limit is that of the thread it is declared on, as the values are those that are made and
//! dropped there.
//!
//! # Examples
//!
//! ```
//! use oxixml_infoset::memory::{self, MemoryLimit};
//! use oxixml_infoset::{AtomicValue, ErrorCode};
//!
//! let _limit = MemoryLimit::declare(1_000_000);
//! let kept = AtomicValue::string("x".repeat(600_000));
//! assert!(memory::reserve(300_000).is_ok());
//! let error = memory::reserve(500_000).expect_err("that would make 1,100,000");
//! assert_eq!(error.code(), ErrorCode::Xpdy0130);
//! # drop(kept);
//! ```

use crate::error::{ErrorCode, XdmError};
use std::cell::Cell;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

/// What a string of a few characters takes as an item of a sequence, where it stands twice while
/// the sequence is made: for an operation that splits a text into many.
pub const TOKEN_BYTES: usize = 2 * size_of::<crate::Item>() + 32;

thread_local! {
    /// The bytes that the values on this thread hold. It can be negative, since a value may be
    /// dropped on another thread than the one that has made it.
    static HELD: Cell<i64> = const { Cell::new(0) };
    /// What `HELD` may become: nothing at all once the limit was exceeded.
    static CEILING: Cell<i64> = const { Cell::new(i64::MAX) };
    /// The limit as it was declared, for the message.
    static LIMIT: Cell<u64> = const { Cell::new(u64::MAX) };
    /// Whether something was refused under the limit.
    static EXCEEDED: Cell<bool> = const { Cell::new(false) };
}

fn signed(bytes: usize) -> i64 {
    i64::try_from(bytes).unwrap_or(i64::MAX)
}

#[inline]
pub(crate) fn take(bytes: usize) {
    HELD.set(HELD.get().wrapping_add(signed(bytes)));
}

#[inline]
pub(crate) fn give_back(bytes: usize) {
    HELD.set(HELD.get().wrapping_sub(signed(bytes)));
}

/// Limits what the values on this thread may hold until it is dropped.
///
/// A limit within another one can only lower it.
#[derive(Debug)]
#[must_use = "the limit ends when this is dropped"]
pub struct MemoryLimit {
    ceiling: i64,
    limit: u64,
    exceeded: bool,
    /// Whether this one is lower than the limit around it.
    lower: bool,
    /// It has to be dropped on the thread it was declared on.
    thread: PhantomData<*const ()>,
}

impl MemoryLimit {
    /// Allows `bytes` on top of what is held now.
    pub fn declare(bytes: u64) -> Self {
        let ceiling = HELD
            .get()
            .saturating_add(i64::try_from(bytes).unwrap_or(i64::MAX));
        let previous = Self {
            ceiling: CEILING.get(),
            limit: LIMIT.get(),
            exceeded: EXCEEDED.get(),
            lower: ceiling < CEILING.get(),
            thread: PhantomData,
        };
        if previous.lower {
            CEILING.set(ceiling);
            LIMIT.set(bytes);
        }
        previous
    }
}

impl Drop for MemoryLimit {
    fn drop(&mut self) {
        // What was exceeded then is the limit around this one, and it stays exceeded.
        if !self.lower {
            return;
        }
        CEILING.set(self.ceiling);
        LIMIT.set(self.limit);
        EXCEEDED.set(self.exceeded);
    }
}

/// The limit that was exceeded on this thread, if one was since it was declared.
///
/// It stays exceeded: an evaluation that has caught the error and goes on fails at its next
/// [`check`].
#[must_use]
pub fn exceeded() -> Option<u64> {
    EXCEEDED.get().then(|| LIMIT.get())
}

/// The bytes that may still be taken, and `usize::MAX` without a limit.
#[must_use]
pub fn available() -> usize {
    match CEILING.get() {
        i64::MAX => usize::MAX,
        ceiling => usize::try_from(ceiling.saturating_sub(HELD.get())).unwrap_or(0),
    }
}

/// Fails when `bytes` more would be over the limit. It takes nothing: what is made then counts
/// by itself.
///
/// # Errors
///
/// [`ErrorCode::Xpdy0130`], the code for a limit of the implementation.
#[inline]
pub fn reserve(bytes: usize) -> Result<(), XdmError> {
    if HELD.get().saturating_add(signed(bytes)) > CEILING.get() {
        return Err(exceed());
    }
    Ok(())
}

/// Fails when more is held than the limit allows, or was refused before.
///
/// # Errors
///
/// As [`reserve`].
#[inline]
pub fn check() -> Result<(), XdmError> {
    reserve(0)
}

/// Whether [`check`] fails, for an operation that cannot. It gives up what it does, and the
/// evaluation fails at its next check.
#[inline]
pub(crate) fn is_exceeded() -> bool {
    check().is_err()
}

/// The capacity to give a buffer that needs `needed` items of `size` bytes: `doubled` where that
/// fits, so that it does not grow for every item.
fn grown(needed: usize, doubled: usize, size: usize) -> Result<usize, XdmError> {
    let available = available() / size.max(1);
    match (needed.max(doubled), needed) {
        (more, _) if more <= available => Ok(more),
        (_, enough) if enough <= available => Ok(enough),
        _ => Err(exceed()),
    }
}

/// The error of an operation that has found that it needs more than is [`available`].
#[cold]
#[must_use]
pub fn exceed() -> XdmError {
    EXCEEDED.set(true);
    CEILING.set(i64::MIN);
    XdmError::new(
        ErrorCode::Xpdy0130,
        format!(
            "the strings and sequences of the evaluation would take more than {} bytes, the \
             limit its host has set",
            LIMIT.get()
        ),
    )
}

/// Memory that counts for as long as this exists. A copy counts as well.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Held {
    bytes: usize,
}

impl Held {
    /// Counts `bytes`.
    #[must_use]
    pub fn new(bytes: usize) -> Self {
        take(bytes);
        Self { bytes }
    }

    /// Counts `bytes` more.
    pub fn add(&mut self, bytes: usize) {
        take(bytes);
        self.bytes = self.bytes.saturating_add(bytes);
    }

    /// Takes over what `other` counts, so that it goes when this does.
    pub fn absorb(&mut self, mut other: Self) {
        self.bytes = self.bytes.saturating_add(std::mem::take(&mut other.bytes));
    }
}

impl Clone for Held {
    fn clone(&self) -> Self {
        Self::new(self.bytes)
    }
}

impl Drop for Held {
    #[inline]
    fn drop(&mut self) {
        if self.bytes > 0 {
            give_back(self.bytes);
        }
    }
}

/// [`Held`] for an amount that is always the same, which takes no room itself.
#[derive(Debug, PartialEq, Eq)]
pub struct Fixed<const BYTES: usize>(());

impl<const BYTES: usize> Fixed<BYTES> {
    /// Counts them.
    #[must_use]
    pub fn new() -> Self {
        take(BYTES);
        Self(())
    }
}

impl<const BYTES: usize> Default for Fixed<BYTES> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const BYTES: usize> Clone for Fixed<BYTES> {
    fn clone(&self) -> Self {
        Self::new()
    }
}

impl<const BYTES: usize> Drop for Fixed<BYTES> {
    #[inline]
    fn drop(&mut self) {
        give_back(BYTES);
    }
}

/// A vector whose buffer counts.
#[derive(Debug, PartialEq, Eq)]
pub struct List<T> {
    items: Vec<T>,
}

impl<T> List<T> {
    /// What a buffer counts for. That of a single item does not: nearly every value of an
    /// evaluation is one, and what it is held in counts.
    const fn bytes(capacity: usize) -> usize {
        match capacity {
            0 | 1 => 0,
            _ => capacity.saturating_mul(size_of::<T>()),
        }
    }

    /// Counts the buffer.
    #[inline]
    fn count(capacity: usize) {
        if capacity > 1 {
            take(Self::bytes(capacity));
        }
    }

    /// Counts the buffer no longer.
    #[inline]
    fn discount(capacity: usize) {
        if capacity > 1 {
            give_back(Self::bytes(capacity));
        }
    }

    /// A list with nothing in it.
    #[must_use]
    pub const fn new() -> Self {
        Self { items: Vec::new() }
    }

    /// Runs `change`, which can make the buffer larger.
    #[inline]
    pub(crate) fn changing<R>(&mut self, change: impl FnOnce(&mut Vec<T>) -> R) -> R {
        let before = self.items.capacity();
        let result = change(&mut self.items);
        let after = self.items.capacity();
        if after != before {
            Self::count(after);
            Self::discount(before);
        }
        result
    }

    /// Appends an item, whatever the limit.
    #[inline]
    pub fn push(&mut self, item: T) {
        self.changing(|items| items.push(item));
    }

    /// Appends the items of `other`, whatever the limit.
    pub fn append(&mut self, mut other: Self) {
        if self.items.is_empty() {
            std::mem::swap(self, &mut other);
            return;
        }
        self.changing(|items| items.append(&mut other.items));
    }

    /// Makes room for `count` more items.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Xpdy0130`] when the limit does not allow for it.
    #[inline]
    pub fn make_room(&mut self, count: usize) -> Result<(), XdmError> {
        let needed = self.items.len().saturating_add(count);
        if needed <= self.items.capacity() {
            return Ok(());
        }
        let doubled = self.items.capacity().saturating_mul(2).max(4);
        let capacity = grown(needed, doubled, size_of::<T>())?;
        self.changing(|items| items.reserve_exact(capacity - items.len()));
        Ok(())
    }

    /// Takes the vector, which then no longer counts, and leaves an empty list.
    pub fn take(&mut self) -> Vec<T> {
        Self::discount(self.items.capacity());
        std::mem::take(&mut self.items)
    }

    /// The vector, which no longer counts.
    #[must_use]
    pub fn into_vec(mut self) -> Vec<T> {
        self.take()
    }
}

impl<T> Default for List<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone> Clone for List<T> {
    fn clone(&self) -> Self {
        Self::from(self.items.clone())
    }
}

impl<T> Drop for List<T> {
    #[inline]
    fn drop(&mut self) {
        Self::discount(self.items.capacity());
    }
}

impl<T> From<Vec<T>> for List<T> {
    #[inline]
    fn from(items: Vec<T>) -> Self {
        Self::count(items.capacity());
        Self { items }
    }
}

impl<T> FromIterator<T> for List<T> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        Self::from(items.into_iter().collect::<Vec<T>>())
    }
}

impl<T> Extend<T> for List<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, more: I) {
        self.changing(|items| items.extend(more));
    }
}

impl<T> Deref for List<T> {
    type Target = [T];

    #[inline]
    fn deref(&self) -> &[T] {
        &self.items
    }
}

impl<T> DerefMut for List<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.items
    }
}

impl<T> IntoIterator for List<T> {
    type Item = T;
    type IntoIter = IntoIter<T>;

    fn into_iter(mut self) -> IntoIter<T> {
        // The buffer goes on counting, as that of the iterator.
        let items = std::mem::take(&mut self.items);
        let held = Held {
            bytes: Self::bytes(items.capacity()),
        };
        IntoIter {
            items: items.into_iter(),
            _held: held,
        }
    }
}

impl<'a, T> IntoIterator for &'a List<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

/// The items of a [`List`], whose buffer counts until the last of them is gone.
#[derive(Debug, Clone)]
pub struct IntoIter<T> {
    items: std::vec::IntoIter<T>,
    _held: Held,
}

impl<T> Iterator for IntoIter<T> {
    type Item = T;

    #[inline]
    fn next(&mut self) -> Option<T> {
        self.items.next()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.items.size_hint()
    }
}

impl<T> DoubleEndedIterator for IntoIter<T> {
    fn next_back(&mut self) -> Option<T> {
        self.items.next_back()
    }
}

impl<T> ExactSizeIterator for IntoIter<T> {}

/// A string in the making that never becomes larger than the limit allows.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::memory::{MemoryLimit, TextBuffer};
///
/// let _limit = MemoryLimit::declare(1000);
/// let mut text = TextBuffer::new();
/// text.push_str("one ")?;
/// text.push_str("two")?;
/// assert!(text.push_str(&"x".repeat(2000)).is_err());
/// assert_eq!(text.into_string(), "one two");
/// # Ok::<(), oxixml_infoset::XdmError>(())
/// ```
#[derive(Debug, Default)]
pub struct TextBuffer {
    text: String,
}

impl TextBuffer {
    /// An empty string.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            text: String::new(),
        }
    }

    /// Appends `text`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Xpdy0130`] when the limit does not allow for it.
    #[inline]
    pub fn push_str(&mut self, text: &str) -> Result<(), XdmError> {
        let needed = self.text.len().saturating_add(text.len());
        if needed > self.text.capacity() {
            self.grow(needed)?;
        }
        self.text.push_str(text);
        Ok(())
    }

    /// Appends a character.
    ///
    /// # Errors
    ///
    /// As [`push_str`](Self::push_str).
    #[inline]
    pub fn push(&mut self, character: char) -> Result<(), XdmError> {
        self.push_str(character.encode_utf8(&mut [0; 4]))
    }

    fn grow(&mut self, needed: usize) -> Result<(), XdmError> {
        // The buffer does not count until it is a value, so all of it is asked for.
        let doubled = self.text.capacity().saturating_mul(2);
        let capacity = grown(needed, doubled, 1)?;
        self.text.reserve_exact(capacity - self.text.len());
        Ok(())
    }

    /// The length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// Whether nothing was appended.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// What was appended so far.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The string.
    #[must_use]
    pub fn into_string(self) -> String {
        self.text
    }
}
