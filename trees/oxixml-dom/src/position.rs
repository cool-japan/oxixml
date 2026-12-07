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
//! A UTF-8 byte order mark at the start is an encoding signature, not part of
//! the document, so both leave it out of lines and columns: the first character
//! after it is at line 0, column 0. Byte offsets index the text or the bytes as
//! given, though, mark included, so that character is at offset 3. The reader
//! strips the mark without counting it in its own offsets, so after a mark every
//! offset here is three more than
//! [`Reader::buffer_position`](oxixml_xml::reader::Reader::buffer_position).
//! Both count through [`LineColTracker::skipping_byte_order_mark`], which
//! handles the mark this way however the source splits it across reads.

use std::io::{self, BufRead, Read};

use oxixml_support::pos::{LineColTracker, TextPosition};

/// The byte order mark, U+FEFF, as it may start a text.
const BYTE_ORDER_MARK: char = '\u{feff}';

/// The position `bytes` further on from `start`, counted as [`LineColTracker`]
/// counts: a line break moves to the start of a new line, and any other
/// character advances the column by one.
///
/// `start` must not follow a `CR` that the first of `bytes` could join into a
/// `CRLF` line break, which holds for the `<` of a tag.
pub(crate) fn advance(start: TextPosition, bytes: &[u8]) -> TextPosition {
    let mut tracker = LineColTracker::new();
    tracker.advance(bytes);
    let moved = tracker.position();
    let column = if moved.line == 0 {
        start.column.saturating_add(moved.column)
    } else {
        moved.column
    };
    TextPosition::new(
        start.line.saturating_add(moved.line),
        column,
        start.offset.saturating_add(moved.offset),
    )
}

/// Where `part` begins within `whole`, when it is a slice of it.
pub(crate) fn offset_within(whole: &[u8], part: &[u8]) -> Option<usize> {
    let offset = part.as_ptr().addr().checked_sub(whole.as_ptr().addr())?;
    (offset.checked_add(part.len())? <= whole.len()).then_some(offset)
}

/// Turns the reader's byte offsets into positions within an in-memory text.
///
/// Offsets are expected in increasing order, which is how a forward-only reader
/// produces them, so the text is counted through once however many positions
/// are asked for.
pub(crate) struct TextCursor<'a> {
    text: &'a [u8],
    /// The length of the byte order mark the text starts with, which the reader
    /// strips without counting it in its offsets: 3, or 0 without a mark.
    mark_len: u64,
    tracker: LineColTracker,
}

impl<'a> TextCursor<'a> {
    /// Creates a cursor over `text`.
    pub(crate) fn new(text: &'a str) -> Self {
        let mark_len = text.strip_prefix(BYTE_ORDER_MARK).map_or(0, |_| {
            u64::try_from(BYTE_ORDER_MARK.len_utf8()).unwrap_or_default()
        });
        Self {
            text: text.as_bytes(),
            mark_len,
            tracker: LineColTracker::skipping_byte_order_mark(),
        }
    }

    /// The position of the byte the reader reports at `offset`, which does not
    /// count a byte order mark at the start of the text: line and column leave
    /// the mark out too, and the offset of the position is that of the byte in
    /// the text as given.
    ///
    /// An offset before the previous one — which a forward-only reader never
    /// produces — reports the previous position rather than counting backwards,
    /// and an offset past the end reports the end.
    pub(crate) fn position_at(&mut self, offset: u64) -> TextPosition {
        let end = self.text.len();
        let target = offset
            .checked_add(self.mark_len)
            .and_then(|offset| usize::try_from(offset).ok())
            .map_or(end, |offset| offset.min(end));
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
/// event begins. The reader strips a byte order mark at the start of the input,
/// consuming it in pieces when the source offers fewer than its three bytes at
/// once, and always together with the first event:
/// [`event_start`](Self::event_start) locates that event past the mark. The
/// position leaves the mark out of line and column and counts its bytes in the
/// offset.
///
/// When the source offers fewer bytes at first than it takes to tell whether it
/// starts with an encoding signature, the reader takes up to four of them to
/// tell. They are counted when it takes them, and it parses them before
/// anything else. None is left unparsed once the first event has been read, so
/// the position before each later event is exact, unless that first event is
/// character data made of those bytes alone, which is never well-formed (see
/// [`Reader::into_inner`](oxixml_xml::reader::Reader::into_inner)): the builder
/// rejects such a document, at the start of that character data.
pub(crate) struct PositionTrackingReader<R> {
    inner: R,
    /// `None` when positions are not recorded, which makes the adapter a plain
    /// pass-through.
    tracker: Option<LineColTracker>,
}

impl<R> PositionTrackingReader<R> {
    /// Wraps `inner`, tracking positions only when `track` is set.
    pub(crate) fn new(inner: R, track: bool) -> Self {
        Self {
            inner,
            tracker: track.then(LineColTracker::skipping_byte_order_mark),
        }
    }

    /// The position of the next byte to be consumed, when positions are
    /// tracked.
    pub(crate) fn position(&self) -> Option<TextPosition> {
        self.tracker.as_ref().map(LineColTracker::position)
    }

    /// Where an event begins that was read from `before`, the position taken
    /// just before reading it: there, unless that is the very start of the
    /// source and the source starts with a byte order mark, which the reader
    /// consumes along with the first event but which is not part of it.
    pub(crate) fn event_start(&self, before: Option<TextPosition>) -> Option<TextPosition> {
        let tracker = self.tracker.as_ref()?;
        before.map(|before| {
            if before == TextPosition::start() {
                tracker.text_start()
            } else {
                before
            }
        })
    }
}

impl<R: Read> Read for PositionTrackingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        if let Some(tracker) = self.tracker.as_mut() {
            tracker.advance(buf.get(..read).unwrap_or(buf));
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
                tracker.advance(available.get(..amt).unwrap_or(available));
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
    fn the_cursor_leaves_a_byte_order_mark_out_of_lines_and_columns_only() {
        // The reader does not count the mark in its offsets, and the positions
        // index the text as given.
        let mut cursor = TextCursor::new("\u{feff}<a>\n<b/></a>");
        assert_eq!(cursor.position_at(0), TextPosition::new(0, 0, 3));
        assert_eq!(cursor.position_at(4), TextPosition::new(1, 0, 7));
        assert_eq!(cursor.position_at(99), TextPosition::new(1, 8, 15));
        // A mark anywhere else is a character.
        let mut cursor = TextCursor::new("<a>\u{feff}</a>");
        assert_eq!(cursor.position_at(6), TextPosition::new(0, 4, 6));
    }

    #[test]
    fn the_reader_tracks_what_is_consumed() -> io::Result<()> {
        let mut reader = PositionTrackingReader::new("\u{feff}<a>\nx".as_bytes(), true);
        assert_eq!(reader.position(), Some(TextPosition::new(0, 0, 0)));
        // The byte order mark, consumed on its own first, moves only the offset.
        reader.fill_buf()?;
        reader.consume(3);
        assert_eq!(reader.position(), Some(TextPosition::new(0, 0, 3)));
        reader.consume(4);
        assert_eq!(reader.position(), Some(TextPosition::new(1, 0, 7)));
        let mut rest = Vec::new();
        reader.read_to_end(&mut rest)?;
        assert_eq!(rest, b"x");
        assert_eq!(reader.position(), Some(TextPosition::new(1, 1, 8)));
        Ok(())
    }

    #[test]
    fn a_byte_order_mark_read_with_the_document_moves_only_the_offset() -> io::Result<()> {
        let mut reader = PositionTrackingReader::new("\u{feff}<a>\nx".as_bytes(), true);
        let mut all = Vec::new();
        reader.read_to_end(&mut all)?;
        assert_eq!(all, "\u{feff}<a>\nx".as_bytes());
        assert_eq!(reader.position(), Some(TextPosition::new(1, 1, 8)));
        Ok(())
    }

    #[test]
    fn a_byte_order_mark_consumed_in_pieces_moves_only_the_offset() {
        let mut reader = PositionTrackingReader::new("\u{feff}<a/>".as_bytes(), true);
        for consumed in 1..=3 {
            reader.consume(1);
            assert_eq!(reader.position(), Some(TextPosition::new(0, 0, consumed)));
        }
        reader.consume(4);
        assert_eq!(reader.position(), Some(TextPosition::new(0, 4, 7)));
    }

    #[test]
    fn the_start_of_what_turns_out_not_to_be_a_byte_order_mark_is_counted() {
        // U+FEC0 shares the first two bytes of its encoding with U+FEFF.
        let mut reader = PositionTrackingReader::new("\u{fec0}\n<a/>".as_bytes(), true);
        reader.consume(1);
        reader.consume(1);
        assert_eq!(reader.position(), Some(TextPosition::new(0, 0, 2)));
        reader.consume(1);
        assert_eq!(reader.position(), Some(TextPosition::new(0, 1, 3)));
        reader.consume(1);
        assert_eq!(reader.position(), Some(TextPosition::new(1, 0, 4)));
        assert_eq!(
            reader.event_start(Some(TextPosition::start())),
            Some(TextPosition::start())
        );
    }

    #[test]
    fn the_first_event_starts_past_a_byte_order_mark() {
        let mut reader = PositionTrackingReader::new("\u{feff}<a/>".as_bytes(), true);
        let before = reader.position();
        assert_eq!(reader.event_start(before), Some(TextPosition::start()));
        // The reader consumes the mark along with the first event.
        reader.consume(7);
        assert_eq!(reader.event_start(before), Some(TextPosition::new(0, 0, 3)));
        // Any later event starts where the one before it ended.
        let later = Some(TextPosition::new(0, 4, 7));
        assert_eq!(reader.event_start(later), later);
        // Without a mark, the first event starts at the start.
        let mut reader = PositionTrackingReader::new("<a/>".as_bytes(), true);
        reader.consume(4);
        assert_eq!(
            reader.event_start(Some(TextPosition::start())),
            Some(TextPosition::start())
        );
        // A reader that does not track has nothing to say.
        let reader = PositionTrackingReader::new("\u{feff}<a/>".as_bytes(), false);
        assert_eq!(reader.event_start(None), None);
    }

    #[test]
    fn advancing_counts_on_from_a_position() {
        let start = TextPosition::new(2, 5, 40);
        assert_eq!(advance(start, b""), start);
        assert_eq!(advance(start, b"<a "), TextPosition::new(2, 8, 43));
        // `é` is two bytes but one column.
        assert_eq!(
            advance(start, "<\u{e9} ".as_bytes()),
            TextPosition::new(2, 8, 44)
        );
        // A line break starts the column over, whichever convention it follows.
        assert_eq!(advance(start, b"<a\r\n  "), TextPosition::new(3, 2, 46));
        assert_eq!(advance(start, b"<a\r  "), TextPosition::new(3, 2, 45));
        assert_eq!(advance(start, b"<a\n\n "), TextPosition::new(4, 1, 45));
    }

    #[test]
    fn only_a_slice_of_the_whole_has_an_offset_within_it() {
        let whole = b"name a='1' b='2'";
        assert_eq!(offset_within(whole, &whole[5..6]), Some(5));
        assert_eq!(offset_within(whole, &whole[..0]), Some(0));
        assert_eq!(offset_within(whole, &whole[16..]), Some(16));
        let elsewhere = whole.to_vec();
        assert_eq!(offset_within(whole, &elsewhere[5..6]), None);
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
