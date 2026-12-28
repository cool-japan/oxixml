//! Line / column / offset bookkeeping for text and byte streams.
//!
//! [`TextPosition`] is a plain triple of `line`, `column` and byte `offset`. [`LineColTracker`]
//! consumes bytes incrementally and keeps a running position, correctly handling the three
//! historical line-break conventions found in XML and RDF documents:
//!
//! * `LF` (`\n`, Unix),
//! * `CRLF` (`\r\n`, Windows), counted as a **single** line break, and
//! * lone `CR` (`\r`, classic Mac).
//!
//! Columns are counted in Unicode scalar values rather than bytes: a UTF-8 continuation byte
//! (`0b10xx_xxxx`) does not advance the column, so a multi-byte character occupies exactly one
//! column.
//!
//! # Numbering base
//!
//! Line, column and byte offset are all **0-based** in storage: the first character of a document
//! is line `0`, column `0`, offset `0`. This matches the convention of the upstream parsers this
//! bookkeeping replaces (`json-event-parser`, `oxttl`, `sparesults`) and of
//! [`oxixml_turtle`'s local `TextPosition`](https://docs.rs/oxixml-turtle). The conventional
//! **1-based** presentation is applied only when rendering: the [`Display`](fmt::Display) impl of
//! [`TextPosition`] adds one to line and column, so the very first character prints as
//! `line 1, column 1`.
//!
//! # Byte order mark
//!
//! A tracker made by [`LineColTracker::skipping_byte_order_mark`] leaves a UTF-8 byte order mark
//! at the very start of the stream out of line and column, however the bytes are split across
//! calls, so that the first character after the mark is at column 0 of line 0. Its byte offset
//! still counts every byte fed, the mark included, so that it indexes the stream as given.
//! [`LineColTracker::new`] counts the mark as a character.

use core::fmt;

use crate::bytes::memchr2;

/// Carriage return.
const CR: u8 = b'\r';
/// Line feed.
const LF: u8 = b'\n';
/// The UTF-8 encoding of the byte order mark, U+FEFF.
const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
/// The length of [`UTF8_BOM`], as a byte offset.
const BOM_LEN: u64 = 3;

/// How many bytes are counted one by one.
const FEW_BYTES: usize = 7;

/// The length of `bytes` as a byte offset.
fn byte_count(bytes: &[u8]) -> u64 {
    u64::try_from(bytes.len()).unwrap_or(u64::MAX)
}

/// How many characters `bytes` encode as UTF-8: one for every byte that is not a continuation
/// byte (`0b10xx_xxxx`), so that a multi-byte character counts once, and invalid or partial
/// UTF-8 is counted without failing.
fn scalar_value_count(bytes: &[u8]) -> u64 {
    let count = bytes.iter().filter(|&&byte| is_scalar_start(byte)).count();
    u64::try_from(count).unwrap_or(u64::MAX)
}

/// Whether `byte` begins a character in UTF-8: it is not a continuation byte.
const fn is_scalar_start(byte: u8) -> bool {
    (byte & 0xC0) != 0x80
}

/// A position within a text: a 0-based `line`, a 0-based `column` (in Unicode scalar values)
/// and a 0-based byte `offset`.
///
/// All three fields are **0-based**, so the very first character of a document is
/// `line 0, column 0, offset 0`. Only the [`Display`](fmt::Display) impl switches to the
/// human-facing 1-based convention, printing that same position as `line 1, column 1`. Code
/// reading [`line`](Self::line) / [`column`](Self::column) programmatically therefore never needs
/// to subtract one, and code formatting them for humans must not add one a second time.
///
/// The default position is the very start of a document: line 0, column 0, offset 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextPosition {
    /// 0-based line number. Incremented on every `LF`, `CRLF` or lone `CR`.
    pub line: u64,
    /// 0-based column number, counted in Unicode scalar values (not bytes).
    pub column: u64,
    /// 0-based byte offset from the start of the stream.
    pub offset: u64,
}

impl TextPosition {
    /// The position at the very start of a document: line 0, column 0, offset 0.
    #[inline]
    pub const fn start() -> Self {
        Self {
            line: 0,
            column: 0,
            offset: 0,
        }
    }

    /// Construct a position from explicit 0-based `line`, `column` and `offset` values.
    #[inline]
    pub const fn new(line: u64, column: u64, offset: u64) -> Self {
        Self {
            line,
            column,
            offset,
        }
    }
}

impl Default for TextPosition {
    #[inline]
    fn default() -> Self {
        Self::start()
    }
}

impl fmt::Display for TextPosition {
    /// Renders the position using the human-facing **1-based** convention, adding one to the
    /// 0-based [`line`](Self::line) and [`column`](Self::column) fields.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}, column {}", self.line + 1, self.column + 1)
    }
}

/// Incrementally tracks a [`TextPosition`] as bytes are consumed.
///
/// Like [`TextPosition`], the tracked line and column are **0-based**.
///
/// Feed the stream to [`LineColTracker::advance`] in arbitrary chunks — the tracker remembers
/// enough state (in particular, whether the previous chunk ended on a `CR`) that a `CRLF`
/// sequence split across two calls is still counted as a single line break, and that a byte
/// order mark split across calls is still left out of line and column by a tracker made by
/// [`skipping_byte_order_mark`](Self::skipping_byte_order_mark).
///
/// # Examples
///
/// ```
/// use oxixml_support::pos::LineColTracker;
///
/// let mut tracker = LineColTracker::new();
/// tracker.advance("αβ\nx".as_bytes()); // two 2-byte chars, a newline, then `x`
/// let position = tracker.position();
/// assert_eq!(position.line, 1); // 0-based: the second line
/// assert_eq!(position.column, 1); // 0-based: after consuming `x`
/// assert_eq!(position.offset, 6); // 2 + 2 + 1 + 1 bytes
/// assert_eq!(position.to_string(), "line 2, column 2"); // Display is 1-based
/// ```
#[derive(Debug, Clone)]
pub struct LineColTracker {
    line: u64,
    column: u64,
    offset: u64,
    /// `true` when the last byte consumed was a `CR` that may still be joined with a following
    /// `LF` into a single `CRLF` line break.
    pending_cr: bool,
    /// What the tracker has made of a byte order mark at the start of the stream.
    mark: LeadingMark,
}

/// What a [`LineColTracker`] has made of a UTF-8 byte order mark at the start of the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LeadingMark {
    /// The first this many bytes of a mark, fewer than all three, and nothing else have been
    /// advanced over by a tracker that leaves a leading mark out of line and column.
    Unsettled(u8),
    /// The stream started with a mark, which was left out of line and column.
    Skipped,
    /// Nothing is left out: the stream did not start with a mark, or the tracker counts one as a
    /// character.
    Counted,
}

impl LineColTracker {
    /// Create a tracker positioned at the start of a document (line 0, column 0, offset 0).
    #[inline]
    pub const fn new() -> Self {
        Self {
            line: 0,
            column: 0,
            offset: 0,
            pending_cr: false,
            mark: LeadingMark::Counted,
        }
    }

    /// Create a tracker positioned at the start of a document that leaves a UTF-8 byte order
    /// mark at its very start out of line and column, while its byte offset counts every byte.
    ///
    /// The byte order mark, U+FEFF, that may begin a document is a signature of its encoding,
    /// not part of its text ([XML 1.0 §4.3.3](https://www.w3.org/TR/xml/#charencoding)), so the
    /// first character after the mark is at line 0, column 0. It is still three bytes of the
    /// stream, so that character is at offset 3: [`offset`](Self::offset) is always the number
    /// of bytes fed, and indexes the stream as given. This tracker counts as one made by
    /// [`new`](Self::new) does, except that the three bytes of such a mark move neither line nor
    /// column, however the calls to [`advance`](Self::advance) split them. Bytes that begin like
    /// the mark but turn out not to be it are counted as characters once the bytes after them
    /// show it, ahead of those; until then line and column stay at the start. A U+FEFF anywhere
    /// else, including straight after a leading mark, is an ordinary character.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_support::pos::{LineColTracker, TextPosition};
    ///
    /// // A mark that comes in two pieces, the second together with the document.
    /// let mut tracker = LineColTracker::skipping_byte_order_mark();
    /// tracker.advance(b"\xEF\xBB");
    /// assert_eq!(tracker.position(), TextPosition::new(0, 0, 2));
    /// tracker.advance(b"\xBF<a/>");
    /// assert_eq!(tracker.position(), TextPosition::new(0, 4, 7));
    ///
    /// // A tracker made by `new` counts the mark as a character of three bytes.
    /// let mut counting = LineColTracker::new();
    /// counting.advance(b"\xEF\xBB\xBF<a/>");
    /// assert_eq!(counting.position(), TextPosition::new(0, 5, 7));
    /// ```
    #[inline]
    pub const fn skipping_byte_order_mark() -> Self {
        Self {
            mark: LeadingMark::Unsettled(0),
            ..Self::new()
        }
    }

    /// Advance the tracker over `bytes`, updating line, column and offset.
    ///
    /// The bytes are interpreted as UTF-8 for the purpose of column counting, but invalid or
    /// partial UTF-8 will not cause a panic — continuation bytes simply do not advance the
    /// column. Line breaks are recognised for `LF`, `CRLF` (as one break) and lone `CR`. A
    /// tracker made by [`skipping_byte_order_mark`](Self::skipping_byte_order_mark) leaves a
    /// leading byte order mark out of line and column, and counts its bytes in the offset like
    /// any others.
    pub fn advance(&mut self, bytes: &[u8]) {
        if let LeadingMark::Unsettled(seen) = self.mark {
            let seen = usize::from(seen);
            let rest_of_mark = UTF8_BOM.get(seen..).unwrap_or_default();
            if rest_of_mark.starts_with(bytes) {
                // Nothing but the mark so far, whole or in part: bytes, but no characters.
                self.offset = self.offset.saturating_add(byte_count(bytes));
                let seen = seen.saturating_add(bytes.len());
                self.mark = match u8::try_from(seen) {
                    Ok(seen) if usize::from(seen) < UTF8_BOM.len() => LeadingMark::Unsettled(seen),
                    _ => LeadingMark::Skipped,
                };
                return;
            }
            if let Some(text) = bytes.strip_prefix(rest_of_mark) {
                // The end of the mark, and the first bytes of the text after it.
                self.mark = LeadingMark::Skipped;
                self.offset = self.offset.saturating_add(byte_count(rest_of_mark));
                self.count(text);
                return;
            }
            // What began like the mark is not one, so the bytes held back are characters too;
            // they are in the offset already.
            self.mark = LeadingMark::Counted;
            self.count_characters(UTF8_BOM.get(..seen).unwrap_or_default());
        }
        self.count(bytes);
    }

    /// Counts `bytes` as text.
    fn count(&mut self, bytes: &[u8]) {
        self.offset = self.offset.saturating_add(byte_count(bytes));
        self.count_characters(bytes);
    }

    /// Moves line and column over the characters `bytes` encode, leaving the offset alone.
    ///
    /// Only the line breaks and what follows the last of them matter, so the bytes in between
    /// are skipped over a word at a time, and the characters after the last break are counted
    /// in one pass; a few bytes, such as the pieces of markup a reader consumes one by one, are
    /// looked at each by itself, which is quicker than setting the two passes up.
    #[inline]
    fn count_characters(&mut self, bytes: &[u8]) {
        if bytes.len() > FEW_BYTES {
            return self.count_many_characters(bytes);
        }
        for &byte in bytes {
            match byte {
                // Second half of a `CRLF`: the `CR` already advanced the line.
                LF if self.pending_cr => {}
                CR | LF => {
                    self.line += 1;
                    self.column = 0;
                }
                _ => self.column = self.column.saturating_add(u64::from(is_scalar_start(byte))),
            }
            self.pending_cr = byte == CR;
        }
    }

    /// [`count_characters`](Self::count_characters) for more bytes than a few.
    fn count_many_characters(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        if self.pending_cr
            && let Some((&first, after)) = rest.split_first()
        {
            self.pending_cr = false;
            if first == LF {
                // Second half of a `CRLF`: the `CR` already advanced the line.
                rest = after;
            }
            // Otherwise the preceding `CR` was a lone line break, already applied.
        }
        while let Some(at) = memchr2(CR, LF, rest) {
            self.line += 1;
            self.column = 0;
            let is_cr = rest.get(at) == Some(&CR);
            rest = rest.get(at.saturating_add(1)..).unwrap_or_default();
            if is_cr {
                match rest.split_first() {
                    // A `CRLF` is a single line break.
                    Some((&LF, after)) => rest = after,
                    // A lone `CR`, and the byte after it begins the new line.
                    Some(_) => {}
                    // A `CR` at the end, which a `LF` at the start of the next chunk may join.
                    None => self.pending_cr = true,
                }
            }
        }
        self.column = self.column.saturating_add(scalar_value_count(rest));
    }

    /// Where the text of the stream begins: just past the UTF-8 byte order mark at its start
    /// once a tracker made by [`skipping_byte_order_mark`](Self::skipping_byte_order_mark) has
    /// advanced over the whole mark, at line 0, column 0, offset 3, and at the very start
    /// otherwise.
    ///
    /// A reader that strips the mark consumes it together with the first piece of text it reads,
    /// so the position before that read is the start of the stream while the text itself begins
    /// here.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_support::pos::{LineColTracker, TextPosition};
    ///
    /// let mut tracker = LineColTracker::skipping_byte_order_mark();
    /// assert_eq!(tracker.text_start(), TextPosition::start());
    /// tracker.advance(b"\xEF\xBB\xBF<a/>");
    /// assert_eq!(tracker.text_start(), TextPosition::new(0, 0, 3));
    ///
    /// let mut counting = LineColTracker::new();
    /// counting.advance(b"\xEF\xBB\xBF<a/>");
    /// assert_eq!(counting.text_start(), TextPosition::start());
    /// ```
    #[inline]
    pub const fn text_start(&self) -> TextPosition {
        match self.mark {
            LeadingMark::Skipped => TextPosition::new(0, 0, BOM_LEN),
            LeadingMark::Unsettled(_) | LeadingMark::Counted => TextPosition::start(),
        }
    }

    /// The current position.
    #[inline]
    pub const fn position(&self) -> TextPosition {
        TextPosition {
            line: self.line,
            column: self.column,
            offset: self.offset,
        }
    }

    /// The current 0-based line number.
    #[inline]
    pub const fn line(&self) -> u64 {
        self.line
    }

    /// The current 0-based column number (in Unicode scalar values).
    #[inline]
    pub const fn column(&self) -> u64 {
        self.column
    }

    /// The current 0-based byte offset.
    #[inline]
    pub const fn offset(&self) -> u64 {
        self.offset
    }
}

impl Default for LineColTracker {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(chunks: &[&[u8]]) -> TextPosition {
        let mut tracker = LineColTracker::new();
        for chunk in chunks {
            tracker.advance(chunk);
        }
        tracker.position()
    }

    #[test]
    fn start_position() {
        let tracker = LineColTracker::new();
        assert_eq!(tracker.position(), TextPosition::start());
        assert_eq!(TextPosition::default(), TextPosition::new(0, 0, 0));
    }

    #[test]
    fn plain_line_feeds() {
        let position = track(&[b"abc\ndef"]);
        assert_eq!(position, TextPosition::new(1, 3, 7));
    }

    #[test]
    fn carriage_return_line_feed_is_one_break() {
        let position = track(&[b"abc\r\ndef"]);
        assert_eq!(position, TextPosition::new(1, 3, 8));
    }

    #[test]
    fn lone_carriage_return() {
        let position = track(&[b"abc\rdef"]);
        assert_eq!(position, TextPosition::new(1, 3, 7));
    }

    #[test]
    fn a_text_is_counted_alike_however_it_is_split() {
        let text = "a\r\nb\r\r\né\u{1F600}x\n\n\rlonger than the few bytes\r\n\u{4E2D}\u{6587}\r";
        let bytes = text.as_bytes();
        // Line breaks: CRLF, CR, CRLF, LF, LF, CR, CRLF, CR.
        let whole = TextPosition::new(8, 0, bytes.len() as u64);
        for size in 1..=bytes.len() {
            let chunks: Vec<&[u8]> = bytes.chunks(size).collect();
            assert_eq!(track(&chunks), whole, "chunks of {size}");
            // Where the column is not 0, too.
            let part = &bytes[..bytes.len() - 1];
            let chunks: Vec<&[u8]> = part.chunks(size).collect();
            let expected = TextPosition::new(7, 2, part.len() as u64);
            assert_eq!(track(&chunks), expected, "chunks of {size}");
        }
    }

    #[test]
    fn crlf_split_across_chunks_counts_once() {
        let split = track(&[b"abc\r", b"\ndef"]);
        let together = track(&[b"abc\r\ndef"]);
        assert_eq!(split, together);
        assert_eq!(split, TextPosition::new(1, 3, 8));
    }

    #[test]
    fn cr_then_non_lf_across_chunks() {
        // A `CR` at the end of one chunk followed by a non-`LF` byte in the next is a lone
        // break, and the following byte begins line 2.
        let position = track(&[b"a\r", b"b"]);
        assert_eq!(position, TextPosition::new(1, 1, 3));
    }

    #[test]
    fn multibyte_columns() {
        // "é" (U+00E9) is two UTF-8 bytes but a single column.
        let position = track(&["é".as_bytes()]);
        assert_eq!(position, TextPosition::new(0, 1, 2));
        // A 4-byte emoji is still one column.
        let emoji = track(&["😀x".as_bytes()]);
        assert_eq!(emoji, TextPosition::new(0, 2, 5));
    }

    #[test]
    fn double_carriage_return() {
        let position = track(&[b"\r\r"]);
        assert_eq!(position, TextPosition::new(2, 0, 2));
    }

    #[test]
    fn display_format() {
        // Display switches to the 1-based convention.
        let position = TextPosition::new(12, 34, 500);
        assert_eq!(position.to_string(), "line 13, column 35");
    }

    /// Regression test for the 0-based storage / 1-based Display contract: the very first
    /// character of a document must read as line 0, column 0 programmatically while rendering as
    /// the human-facing "1:1" shape. A regression to 1-based storage would silently shift every
    /// programmatic reader of `.line` / `.column` by one.
    #[test]
    fn first_character_is_zero_based_but_displays_one_based() {
        let mut tracker = LineColTracker::new();
        let before = tracker.position();
        assert_eq!(before.line, 0);
        assert_eq!(before.column, 0);
        assert_eq!(before.offset, 0);
        assert_eq!(before.to_string(), "line 1, column 1");
        assert_eq!(TextPosition::start(), before);

        // Consuming the first character leaves the position *after* it: still line 0, column 1.
        tracker.advance(b"a");
        let after = tracker.position();
        assert_eq!(after.line, 0);
        assert_eq!(after.column, 1);
        assert_eq!(after.to_string(), "line 1, column 2");
    }

    /// The first character of every line is column 0, and the first line is line 0.
    #[test]
    fn line_starts_are_column_zero() {
        for break_bytes in [&b"\n"[..], &b"\r\n"[..], &b"\r"[..]] {
            let mut tracker = LineColTracker::new();
            tracker.advance(b"ab");
            tracker.advance(break_bytes);
            let position = tracker.position();
            assert_eq!(position.line, 1, "line for {break_bytes:?}");
            assert_eq!(position.column, 0, "column for {break_bytes:?}");
            assert_eq!(position.to_string(), "line 2, column 1");
        }
    }

    #[test]
    fn ordering_follows_offset() {
        assert!(TextPosition::new(0, 0, 0) < TextPosition::new(0, 1, 1));
        assert!(TextPosition::new(0, 8, 8) < TextPosition::new(1, 0, 9));
    }

    /// The position after `chunks`, counted a byte at a time by the rules the tracker documents,
    /// for comparison with how it counts.
    fn track_byte_by_byte(chunks: &[&[u8]]) -> TextPosition {
        let (mut line, mut column, mut offset, mut pending_cr) = (0, 0, 0, false);
        for &byte in chunks.iter().flat_map(|chunk| chunk.iter()) {
            offset += 1;
            if core::mem::take(&mut pending_cr) && byte == LF {
                continue;
            }
            match byte {
                CR | LF => {
                    line += 1;
                    column = 0;
                    pending_cr = byte == CR;
                }
                _ if (byte & 0xC0) != 0x80 => column += 1,
                _ => {}
            }
        }
        TextPosition::new(line, column, offset)
    }

    #[test]
    fn counting_agrees_with_counting_byte_by_byte_however_the_bytes_are_split() {
        let inputs: [&[u8]; 9] = [
            b"",
            b"plain",
            b"a\r\nb\rc\nd\r\r\n\n\re",
            "\u{e9}t\u{e9}\r\n\u{1f600}x\ry\u{feff}".as_bytes(),
            b"\r",
            b"\n\r",
            b"tail\r",
            b"\x80\x80\xC3\r\x80\n\xFF\xEF\xBB",
            b"a long line without any break in it, longer than a word or two\r\n  and one more",
        ];
        for input in inputs {
            let expected = track_byte_by_byte(&[input]);
            assert_eq!(track(&[input]), expected, "{input:?}");
            for [first, second] in every_split(input) {
                let pieces = [
                    input.get(..first).unwrap_or_default(),
                    input.get(first..second).unwrap_or_default(),
                    input.get(second..).unwrap_or_default(),
                ];
                assert_eq!(
                    track(&pieces),
                    expected,
                    "{input:?} cut at {first} and {second}"
                );
            }
        }
        // Every input of up to five bytes drawn from line breaks, ASCII and the bytes of a
        // two-byte character, whole and split in two.
        let alphabet = [CR, LF, b'a', 0xC3, 0xA9];
        let mut inputs = vec![Vec::new()];
        for _ in 0..5 {
            let longer: Vec<Vec<u8>> = inputs
                .iter()
                .filter(|input| input.len() == inputs.last().map_or(0, Vec::len))
                .flat_map(|input| {
                    alphabet
                        .iter()
                        .map(move |&byte| [input.as_slice(), &[byte]].concat())
                })
                .collect();
            inputs.extend(longer);
        }
        for input in &inputs {
            let expected = track_byte_by_byte(&[input]);
            for cut in 0..=input.len() {
                let (head, tail) = input.split_at(cut);
                assert_eq!(track(&[head, tail]), expected, "{input:?} cut at {cut}");
            }
        }
    }

    /// Tracks `input` with a tracker that skips a leading byte order mark, advancing over it in
    /// pieces that end at each of `cuts`, in order, and then at the end of the input.
    fn track_skipping_mark(input: &[u8], cuts: &[usize]) -> TextPosition {
        let mut tracker = LineColTracker::skipping_byte_order_mark();
        let mut start = 0;
        for &end in cuts.iter().chain(core::iter::once(&input.len())) {
            tracker.advance(input.get(start..end).unwrap_or_default());
            start = end;
        }
        tracker.position()
    }

    /// Every way of advancing over `input` in up to three pieces, empty ones included.
    fn every_split(input: &[u8]) -> impl Iterator<Item = [usize; 2]> + '_ {
        (0..=input.len())
            .flat_map(move |first| (first..=input.len()).map(move |second| [first, second]))
    }

    /// `position` with its offset moved `bytes` further on, as for a mark that only the offset
    /// counts.
    fn bytes_further_on(position: TextPosition, bytes: u64) -> TextPosition {
        TextPosition {
            offset: position.offset + bytes,
            ..position
        }
    }

    #[test]
    fn a_leading_byte_order_mark_moves_no_line_or_column_however_it_is_split() {
        let text = b"<a>\r\nb";
        let marked = [UTF8_BOM, text].concat();
        // The line and column of the text alone, and the offset of every byte fed.
        let expected = bytes_further_on(track(&[text]), 3);
        assert_eq!(expected, TextPosition::new(1, 1, 9));
        for cuts in every_split(&marked) {
            assert_eq!(
                track_skipping_mark(&marked, &cuts),
                expected,
                "cut at {cuts:?}"
            );
        }
        // A byte at a time, with nothing in between now and then.
        assert_eq!(track_skipping_mark(&marked, &[0, 1, 1, 2, 3, 3]), expected);
    }

    #[test]
    fn only_the_offset_moves_while_only_a_mark_has_been_seen() {
        let mut tracker = LineColTracker::skipping_byte_order_mark();
        for (seen, byte) in (1..).zip(UTF8_BOM) {
            tracker.advance(&[]);
            tracker.advance(core::slice::from_ref(byte));
            assert_eq!(tracker.position(), TextPosition::new(0, 0, seen));
        }
        tracker.advance(b"x");
        assert_eq!(tracker.position(), TextPosition::new(0, 1, 4));
    }

    #[test]
    fn bytes_that_only_begin_like_a_byte_order_mark_are_counted() {
        // U+FEC0 shares the first two bytes of its UTF-8 encoding with U+FEFF; the other two
        // inputs break off after one or two bytes of the mark and are not UTF-8.
        for input in ["\u{fec0}\n<a/>".as_bytes(), b"\xEF\xBB<a/>", b"\xEF<a/>"] {
            let expected = track(&[input]);
            for cuts in every_split(input) {
                assert_eq!(
                    track_skipping_mark(input, &cuts),
                    expected,
                    "{input:?} cut at {cuts:?}"
                );
            }
        }
        // The two bytes held back are counted as a character with the byte that shows they are
        // not a mark, and as bytes as soon as they are fed.
        let mut tracker = LineColTracker::skipping_byte_order_mark();
        tracker.advance(b"\xEF");
        tracker.advance(b"\xBB");
        assert_eq!(tracker.position(), TextPosition::new(0, 0, 2));
        tracker.advance(b"\x80");
        assert_eq!(tracker.position(), TextPosition::new(0, 1, 3));
        tracker.advance(b"\n");
        assert_eq!(tracker.position(), TextPosition::new(1, 0, 4));
    }

    #[test]
    fn only_a_mark_at_the_very_start_is_left_out_of_the_columns() {
        // A second mark straight after the first, and one inside the text, are characters.
        let input = "\u{feff}\u{feff}<a>\u{feff}</a>".as_bytes();
        assert_eq!(track_skipping_mark(input, &[]), TextPosition::new(0, 9, 16));
        assert_eq!(
            track_skipping_mark(input, &[1, 2, 3, 4, 5, 6]),
            TextPosition::new(0, 9, 16)
        );
        assert_eq!(
            track_skipping_mark(b"<a/>\xEF\xBB\xBF", &[]),
            TextPosition::new(0, 5, 7)
        );
    }

    #[test]
    fn the_text_starts_past_a_whole_leading_mark_only() {
        let past_mark = TextPosition::new(0, 0, 3);
        assert_eq!(BOM_LEN, u64::try_from(UTF8_BOM.len()).unwrap_or_default());
        let marked = [UTF8_BOM, b"<a/>"].concat();
        for cuts in every_split(&marked) {
            let mut tracker = LineColTracker::skipping_byte_order_mark();
            let mut start = 0;
            for &end in cuts.iter().chain(core::iter::once(&marked.len())) {
                tracker.advance(marked.get(start..end).unwrap_or_default());
                // Settled once all three bytes of the mark are in, and not before.
                let expected = if end >= UTF8_BOM.len() {
                    past_mark
                } else {
                    TextPosition::start()
                };
                assert_eq!(
                    tracker.text_start(),
                    expected,
                    "cut at {cuts:?}, after {end}"
                );
                start = end;
            }
        }
        // A mark with nothing after it.
        let mut tracker = LineColTracker::skipping_byte_order_mark();
        tracker.advance(UTF8_BOM);
        assert_eq!(tracker.text_start(), past_mark);
        assert_eq!(tracker.position(), past_mark);
        // What only begins like a mark, a mark that is not at the start, and a tracker that
        // counts the mark leave the text at the start.
        for input in [
            "\u{fec0}<a/>".as_bytes(),
            b"\xEF\xBB<a/>",
            b"<a/>\xEF\xBB\xBF",
        ] {
            let mut tracker = LineColTracker::skipping_byte_order_mark();
            tracker.advance(input);
            assert_eq!(tracker.text_start(), TextPosition::start(), "{input:?}");
        }
        let mut counting = LineColTracker::new();
        counting.advance(&marked);
        assert_eq!(counting.text_start(), TextPosition::start());
    }

    #[test]
    fn a_tracker_made_by_new_counts_a_leading_mark() {
        assert_eq!(track(&[b"\xEF\xBB\xBF<a/>"]), TextPosition::new(0, 5, 7));
        assert_eq!(
            track(&[b"\xEF", b"\xBB", b"\xBF", b"<a/>"]),
            TextPosition::new(0, 5, 7)
        );
    }
}
