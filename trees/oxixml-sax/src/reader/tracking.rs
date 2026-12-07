//! [`PositionTrackingReader`], a transparent [`BufRead`] wrapper that keeps a
//! running [`TextPosition`] in step with what has actually been consumed from
//! it.

use std::io::{self, BufRead, Read};

use oxixml_support::pos::{LineColTracker, TextPosition};

/// Wraps any [`BufRead`] source, forwarding every [`Read`]/[`BufRead`] call
/// unchanged but feeding the bytes that get *consumed* (via
/// [`BufRead::consume`], the call [`oxixml_xml::reader::NsReader`] actually uses)
/// through a [`LineColTracker`].
///
/// Because [`oxixml_xml`]'s buffered reading path is built entirely on
/// [`fill_buf`](BufRead::fill_buf)/[`consume`](BufRead::consume) — it never calls
/// [`Read::read`] directly — and consumes exactly the bytes of each event, between
/// two events [`position`](Self::position) is where the next event begins,
/// without needing any cooperation from the reader itself.
///
/// The tracker, made by [`LineColTracker::skipping_byte_order_mark`], leaves a
/// leading UTF-8 byte order mark out of line and column, however the source
/// splits it across reads: the mark is an encoding signature rather than part
/// of the document ([XML 1.0 §4.3.3](https://www.w3.org/TR/xml/#charencoding)),
/// so the first character after it is line 1, column 1 of the
/// [`Locator`](crate::Locator). Byte offsets count every byte consumed, the mark
/// included, so that they index the input as given: after a mark they are three
/// more than [`Reader::buffer_position`](oxixml_xml::reader::Reader::buffer_position),
/// which does not count it, as are the source positions `oxixml-dom` records.
/// The reader consumes the mark along with the first event, which
/// [`event_start`](Self::event_start) locates past it.
///
/// When the source offers fewer bytes at first than it takes to tell whether it
/// starts with an encoding signature, the reader takes up to four of them to
/// tell. They are counted when it takes them, and it parses them before
/// anything else. None is left unparsed once the first event has been read, so
/// the position before each later event is exact, unless that first event is
/// character data made of those bytes alone, which is never well-formed (see
/// [`Reader::into_inner`](oxixml_xml::reader::Reader::into_inner)): the driver
/// stops at it with a fatal error located at its start.
pub(crate) struct PositionTrackingReader<R> {
    inner: R,
    tracker: LineColTracker,
}

impl<R> PositionTrackingReader<R> {
    pub(crate) const fn new(inner: R) -> Self {
        Self {
            inner,
            tracker: LineColTracker::skipping_byte_order_mark(),
        }
    }

    /// The position corresponding to the number of bytes consumed so far.
    pub(crate) const fn position(&self) -> TextPosition {
        self.tracker.position()
    }

    /// Where an event begins that was read from `before`, the position taken
    /// just before reading it: there, unless that is the very start of the
    /// source and the source starts with a byte order mark, which the reader
    /// consumes along with the first event but which is not part of it.
    pub(crate) fn event_start(&self, before: TextPosition) -> TextPosition {
        if before == TextPosition::start() {
            self.tracker.text_start()
        } else {
            before
        }
    }
}

impl<R: Read> Read for PositionTrackingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.tracker.advance(&buf[..n]);
        Ok(n)
    }
}

impl<R: BufRead> BufRead for PositionTrackingReader<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.inner.fill_buf()
    }

    fn consume(&mut self, amt: usize) {
        // `fill_buf` never discards data that a previous `fill_buf` already
        // returned without an intervening `consume`, so calling it again here
        // reproduces the same bytes (this time as an immutable borrow of
        // `self.inner` alone, disjoint from `self.tracker`) rather than reading
        // more from the underlying source.
        if let Ok(available) = self.inner.fill_buf() {
            let amt = amt.min(available.len());
            self.tracker.advance(&available[..amt]);
        }
        self.inner.consume(amt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_position_across_reads() {
        let mut reader = PositionTrackingReader::new("abc\ndef".as_bytes());
        // Drive it the same way `BufRead`-based consumers do: fill, consume, repeat.
        loop {
            let available = reader.fill_buf().expect("read");
            if available.is_empty() {
                break;
            }
            let n = available.len();
            reader.consume(n);
        }
        let position = reader.position();
        // `TextPosition` is 0-based: `d` starts line 1, and `abc` -> `def` leaves column 3.
        assert_eq!(position.line, 1);
        assert_eq!(position.column, 3);
        assert_eq!(position.offset, 7);
        assert_eq!(position.to_string(), "line 2, column 4");
    }

    /// Regression test for the 0-based storage of [`TextPosition`]: reading `.line` / `.column`
    /// programmatically on a known input must not be off by one. The SAX-facing
    /// [`Locator`](crate::Locator) is the only place that switches to 1-based numbering.
    #[test]
    fn positions_are_zero_based_when_read_programmatically() {
        let mut reader = PositionTrackingReader::new("<r>\nx".as_bytes());
        assert_eq!(reader.position(), TextPosition::start());
        assert_eq!(reader.position().line, 0);
        assert_eq!(reader.position().column, 0);

        // Consume `<r>`: still line 0, now column 3 (three scalar values consumed).
        let n = reader.fill_buf().expect("read").len().min(3);
        reader.consume(n);
        let position = reader.position();
        assert_eq!(position.line, 0);
        assert_eq!(position.column, 3);
        assert_eq!(position.offset, 3);

        // Consume the newline: line 1, column 0 — the first column of the second line.
        reader.consume(1);
        let position = reader.position();
        assert_eq!(position.line, 1);
        assert_eq!(position.column, 0);
        assert_eq!(position.to_string(), "line 2, column 1");
    }

    /// Consumes everything `reader` offers, `step` bytes at a time.
    fn consume_all<R: BufRead>(reader: &mut PositionTrackingReader<R>, step: usize) {
        loop {
            let available = reader.fill_buf().expect("read").len();
            if available == 0 {
                break;
            }
            reader.consume(available.min(step));
        }
    }

    #[test]
    fn a_byte_order_mark_moves_only_the_offset_however_it_is_consumed() {
        let unmarked = "<r>\n  <e/>";
        let marked = format!("\u{feff}{unmarked}");
        let mut plain = PositionTrackingReader::new(unmarked.as_bytes());
        consume_all(&mut plain, usize::MAX);
        assert_eq!(plain.position(), TextPosition::new(1, 6, 10));
        let expected = TextPosition::new(1, 6, 13);
        for step in [1, 2, 3, 4, usize::MAX] {
            let mut reader = PositionTrackingReader::new(marked.as_bytes());
            consume_all(&mut reader, step);
            assert_eq!(reader.position(), expected, "{step} byte(s) at a time");
            // The first event starts past the mark, any later one where the one
            // before it ended.
            assert_eq!(
                reader.event_start(TextPosition::start()),
                TextPosition::new(0, 0, 3)
            );
            assert_eq!(reader.event_start(expected), expected);
        }
        // Through `Read::read` as well, the mark arriving with the document.
        let mut reader = PositionTrackingReader::new(marked.as_bytes());
        let mut all = Vec::new();
        reader.read_to_end(&mut all).expect("read");
        assert_eq!(all, marked.as_bytes());
        assert_eq!(reader.position(), expected);
        // Without a mark, the first event starts at the start.
        assert_eq!(
            plain.event_start(TextPosition::start()),
            TextPosition::start()
        );
    }

    #[test]
    fn the_start_of_what_turns_out_not_to_be_a_byte_order_mark_is_counted() {
        // U+FEC0 shares the first two bytes of its UTF-8 encoding with U+FEFF.
        let mut reader = PositionTrackingReader::new("\u{fec0}\n<a/>".as_bytes());
        let mut positions = Vec::new();
        for _ in 0..4 {
            reader.fill_buf().expect("read");
            reader.consume(1);
            positions.push(reader.position());
        }
        assert_eq!(
            positions,
            [
                TextPosition::new(0, 0, 1),
                TextPosition::new(0, 0, 2),
                TextPosition::new(0, 1, 3),
                TextPosition::new(1, 0, 4),
            ]
        );
        assert_eq!(
            reader.event_start(TextPosition::start()),
            TextPosition::start()
        );
        // `EF BB` and then markup, which is not UTF-8, is counted byte for byte.
        let mut reader = PositionTrackingReader::new(&b"\xEF\xBB<a/>"[..]);
        consume_all(&mut reader, 1);
        assert_eq!(reader.position(), TextPosition::new(0, 5, 6));
    }

    #[test]
    fn tracks_position_byte_by_byte() {
        let mut reader = PositionTrackingReader::new("ab\ncd".as_bytes());
        for _ in 0..5 {
            let available = reader.fill_buf().expect("read");
            assert!(!available.is_empty());
            reader.consume(1);
        }
        let position = reader.position();
        // 0-based line/column, as stored.
        assert_eq!(position.line, 1);
        assert_eq!(position.column, 2);
        assert_eq!(position.offset, 5);
        assert_eq!(position.to_string(), "line 2, column 3");
    }
}
