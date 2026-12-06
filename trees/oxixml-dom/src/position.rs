//! Following the reader through the source text, so that the builder can record
//! where each node begins when
//! [`BuilderOptions::with_source_positions`](crate::BuilderOptions::with_source_positions)
//! asks for it.
//!
//! The reader reports where each event ends as a byte offset
//! ([`Reader::buffer_position`](oxixml_xml::reader::Reader::buffer_position)), and
//! where one event ends the next begins. Turning those offsets into lines and
//! columns takes the bytes in between: [`TextCursor`] reads them from the text
//! being parsed, and [`PositionTrackingReader`] watches the reader consume them
//! from a [`BufRead`] source. Both count through the same [`LineColTracker`], so
//! the string and the reader entry points agree on every position.
//!
//! Neither counts a UTF-8 byte-order mark: the reader strips it without
//! advancing its offsets, so lines, columns and byte offsets are all those of
//! the document that follows it.

use std::io::{self, BufRead, Read};

use oxixml_support::pos::{LineColTracker, TextPosition};

/// The UTF-8 encoding of the byte-order mark, U+FEFF.
const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// Turns the reader's byte offsets into positions within an in-memory text.
///
/// Offsets are expected in increasing order, which is how a forward-only reader
/// produces them, so the text is counted through once however many positions
/// are asked for.
pub(crate) struct TextCursor<'a> {
    text: &'a [u8],
    tracker: LineColTracker,
}

impl<'a> TextCursor<'a> {
    /// Creates a cursor over `text`, skipping a leading byte-order mark the way
    /// the reader does.
    pub(crate) fn new(text: &'a str) -> Self {
        let bytes = text.as_bytes();
        Self {
            text: bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes),
            tracker: LineColTracker::new(),
        }
    }

    /// The position of byte `offset` of the text.
    ///
    /// An offset before the previous one — which a forward-only reader never
    /// produces — reports the previous position rather than counting backwards,
    /// and an offset past the end reports the end.
    pub(crate) fn position_at(&mut self, offset: u64) -> TextPosition {
        let end = self.text.len();
        let target = usize::try_from(offset).map_or(end, |offset| offset.min(end));
        let counted = usize::try_from(self.tracker.offset()).unwrap_or(usize::MAX);
        if let Some(bytes) = self.text.get(counted..target) {
            self.tracker.advance(bytes);
        }
        self.tracker.position()
    }
}

/// A [`BufRead`] adapter that, when asked to, keeps a running position of the
/// bytes consumed from it.
///
/// [`oxixml_xml`]'s buffered reading is built on [`fill_buf`](BufRead::fill_buf)
/// and [`consume`](BufRead::consume), and it consumes exactly the bytes of each
/// event, so between two events [`position`](Self::position) is where the next
/// event begins.
pub(crate) struct PositionTrackingReader<R> {
    inner: R,
    /// `None` when positions are not recorded, which makes the adapter a plain
    /// pass-through.
    tracker: Option<LineColTracker>,
    /// Whether nothing has been consumed yet: the reader's first consumption may
    /// be a byte-order mark that it strips without counting.
    at_start: bool,
}

impl<R> PositionTrackingReader<R> {
    /// Wraps `inner`, tracking positions only when `track` is set.
    pub(crate) fn new(inner: R, track: bool) -> Self {
        Self {
            inner,
            tracker: track.then(LineColTracker::new),
            at_start: true,
        }
    }

    /// The position of the next byte to be consumed, when positions are
    /// tracked.
    pub(crate) fn position(&self) -> Option<TextPosition> {
        self.tracker.as_ref().map(LineColTracker::position)
    }
}

/// Counts `bytes` through `tracker`, unless they are the byte-order mark the
/// reader strips as its very first consumption.
fn count(tracker: &mut LineColTracker, at_start: &mut bool, bytes: &[u8]) {
    if std::mem::take(at_start) && bytes == UTF8_BOM {
        return;
    }
    tracker.advance(bytes);
}

impl<R: Read> Read for PositionTrackingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        if let Some(tracker) = self.tracker.as_mut() {
            count(tracker, &mut self.at_start, buf.get(..read).unwrap_or(buf));
        }
        Ok(read)
    }
}

impl<R: BufRead> BufRead for PositionTrackingReader<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.inner.fill_buf()
    }

    fn consume(&mut self, amt: usize) {
        if let Some(tracker) = self.tracker.as_mut() {
            // `fill_buf` hands back the bytes a previous call returned until they
            // are consumed, so this sees exactly what the caller saw rather than
            // reading anything more from the source.
            if let Ok(available) = self.inner.fill_buf() {
                count(
                    tracker,
                    &mut self.at_start,
                    available.get(..amt).unwrap_or(available),
                );
            }
        }
        self.inner.consume(amt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_counts_lines_columns_and_offsets() {
        let mut cursor = TextCursor::new("<a>\n  <b/>\r\n</a>");
        assert_eq!(cursor.position_at(0), TextPosition::new(0, 0, 0));
        assert_eq!(cursor.position_at(6), TextPosition::new(1, 2, 6));
        assert_eq!(cursor.position_at(12), TextPosition::new(2, 0, 12));
        // Going backwards keeps the furthest position; going past the end stops there.
        assert_eq!(cursor.position_at(6), TextPosition::new(2, 0, 12));
        assert_eq!(cursor.position_at(99), TextPosition::new(2, 4, 16));
    }

    #[test]
    fn the_cursor_skips_a_byte_order_mark() {
        let mut cursor = TextCursor::new("\u{feff}<a>\n<b/></a>");
        assert_eq!(cursor.position_at(0), TextPosition::new(0, 0, 0));
        assert_eq!(cursor.position_at(4), TextPosition::new(1, 0, 4));
    }

    #[test]
    fn the_reader_tracks_what_is_consumed() -> io::Result<()> {
        let mut reader = PositionTrackingReader::new("\u{feff}<a>\nx".as_bytes(), true);
        assert_eq!(reader.position(), Some(TextPosition::new(0, 0, 0)));
        // The byte-order mark, consumed on its own first, is not counted.
        reader.fill_buf()?;
        reader.consume(3);
        assert_eq!(reader.position(), Some(TextPosition::new(0, 0, 0)));
        reader.consume(4);
        assert_eq!(reader.position(), Some(TextPosition::new(1, 0, 4)));
        let mut rest = Vec::new();
        reader.read_to_end(&mut rest)?;
        assert_eq!(rest, b"x");
        assert_eq!(reader.position(), Some(TextPosition::new(1, 1, 5)));
        Ok(())
    }

    #[test]
    fn a_reader_that_does_not_track_reports_nothing() -> io::Result<()> {
        let mut reader = PositionTrackingReader::new("<a/>".as_bytes(), false);
        let length = reader.fill_buf()?.len();
        reader.consume(length);
        assert_eq!(reader.position(), None);
        Ok(())
    }
}
