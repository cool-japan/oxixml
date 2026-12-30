//! Where in a document its errors are.
//!
//! While a document is validated, only the offset of the event being read is noted, and the
//! positions in its document type declaration are those of the text the DTD parser reads, whose
//! line ends are normalized. What is found wrong is located in the document afterwards, in one
//! pass over its text for all the errors together: a valid document costs nothing, and one with
//! many errors no more than one reading.

use oxixml_support::pos::{LineColTracker, TextPosition};
use oxixml_xml::XmlVersion;

use crate::names::foreign_line_ends;

/// The byte order mark that may start a document. The reader skips it without counting it in
/// its offsets.
const BYTE_ORDER_MARK: char = '\u{feff}';

/// The length of the byte order mark `text` starts with: 3, or 0 without a mark.
fn mark_len(text: &str) -> usize {
    if text.starts_with(BYTE_ORDER_MARK) {
        BYTE_ORDER_MARK.len_utf8()
    } else {
        0
    }
}

/// The byte of `text` at `offset`, an offset the reader reports, or the end of `text`.
fn byte_at(text: &str, offset: u64) -> usize {
    usize::try_from(offset)
        .ok()
        .and_then(|offset| offset.checked_add(mark_len(text)))
        .map_or(text.len(), |byte| byte.min(text.len()))
}

/// A position known by its byte alone, for [`locate_offsets`] to complete.
fn at_byte(byte: usize) -> TextPosition {
    TextPosition::new(0, 0, u64::try_from(byte).unwrap_or(u64::MAX))
}

/// The part of `text` from `offset` on, an offset the reader reports.
pub(super) fn text_from(text: &str, offset: u64) -> &str {
    text.get(byte_at(text, offset)..).unwrap_or_default()
}

/// The position of the reader offset `offset` in `text`, by its byte alone, for
/// [`locate_offsets`] to complete.
pub(super) fn document_offset(text: &str, offset: u64) -> TextPosition {
    at_byte(byte_at(text, offset))
}

/// Where in `text` the reader offset `offset` is.
pub(super) fn position(text: &str, offset: u64) -> TextPosition {
    let mut position = document_offset(text, offset);
    locate_offsets(text, vec![&mut position]);
    position
}

/// Completes `positions`, of which the bytes in `text` are known, with their lines and columns.
/// As everywhere in this workspace, a byte order mark at the start is left out of both.
pub(super) fn locate_offsets(text: &str, mut positions: Vec<&mut TextPosition>) {
    positions.sort_by_key(|position| position.offset);
    let mut tracker = LineColTracker::skipping_byte_order_mark();
    let mut done = 0;
    for position in positions {
        let end = usize::try_from(position.offset).map_or(text.len(), |end| end.min(text.len()));
        tracker.advance(text.as_bytes().get(done..end).unwrap_or_default());
        done = end;
        *position = tracker.position();
    }
}

/// Where in `text` the body of the document type declaration begins whose event starts at reader
/// offset `offset`: `body` is what follows `<!DOCTYPE` and white space.
pub(super) fn body_offset(text: &str, offset: u64, body: &str) -> usize {
    let after_keyword = byte_at(text, offset) + "<!DOCTYPE".len();
    let declaration = text.get(after_keyword..).unwrap_or_default();
    after_keyword + declaration.find(body).unwrap_or_default()
}

/// The way from a position in the text the DTD parser reads, the body of a document type
/// declaration with its line ends normalized (XML 1.0 §2.11), to the byte in the document.
pub(super) struct DocumentOffsets {
    /// Where the body begins in the document.
    start: usize,
    /// For each line end of the body that is longer than the line feed it became: where that ends
    /// in the normalized text, and by how many bytes this and those before are longer.
    longer: Vec<(usize, usize)>,
}

impl DocumentOffsets {
    pub(super) fn new(start: usize, body: &str, version: XmlVersion) -> Self {
        let longer = foreign_line_ends(body, version)
            .filter(|(_, length)| *length > 1)
            .scan(0, |removed, (index, length)| {
                let end = index - *removed + 1;
                *removed += length - 1;
                Some((end, *removed))
            })
            .collect();
        Self { start, longer }
    }

    /// The document position of `position`, by its byte alone, for [`locate_offsets`] to
    /// complete.
    pub(super) fn of(&self, position: TextPosition) -> TextPosition {
        let offset = usize::try_from(position.offset).unwrap_or(usize::MAX);
        let before = self.longer.partition_point(|&(end, _)| end <= offset);
        let removed = before
            .checked_sub(1)
            .and_then(|last| self.longer.get(last))
            .map_or(0, |&(_, removed)| removed);
        at_byte(self.start.saturating_add(offset).saturating_add(removed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_skip_a_leading_byte_order_mark() {
        let text = "\u{feff}<a>\n <b/></a>";
        assert_eq!(text_from(text, 0), "<a>\n <b/></a>");
        assert_eq!(text_from(text, 5), "<b/></a>");
        assert_eq!(position(text, 0), TextPosition::new(0, 0, 3));
        assert_eq!(position(text, 5), TextPosition::new(1, 1, 8));
        assert!(text_from(text, 99).is_empty());
        assert_eq!(position(text, 99), TextPosition::new(1, 9, 16));
    }

    #[test]
    fn a_second_byte_order_mark_is_a_character() {
        let text = "\u{feff}\u{feff}<a/>";
        assert_eq!(text_from(text, 0), "\u{feff}<a/>");
        assert_eq!(position(text, 3), TextPosition::new(0, 1, 6));
    }

    #[test]
    fn positions_are_completed_in_whatever_order_they_come() {
        let text = "a\r\nbc\rd";
        let mut positions = [at_byte(6), at_byte(0), at_byte(4), at_byte(99)];
        locate_offsets(text, positions.iter_mut().collect());
        assert_eq!(
            positions,
            [
                TextPosition::new(2, 0, 6),
                TextPosition::new(0, 0, 0),
                TextPosition::new(1, 1, 4),
                TextPosition::new(2, 1, 7),
            ]
        );
    }

    #[test]
    fn an_offset_in_the_normalized_text_leads_to_the_byte_it_came_from() {
        let version = XmlVersion::Explicit1_1;
        let body = "a\r\n\r\nb\rc\u{2028}d\r\u{85}e\u{85}f";
        let normalized = crate::names::normalize_line_ends(body, version);
        assert_eq!(normalized, "a\n\nb\nc\nd\ne\nf");
        let offsets = DocumentOffsets::new(10, body, version);
        for (index, ch) in normalized.char_indices().filter(|(_, ch)| *ch != '\n') {
            let position = offsets.of(at_byte(index));
            assert_eq!(Some(position), body.find(ch).map(|byte| at_byte(byte + 10)));
        }
    }
}
