//! Recognizing the encoding signature at the start of a buffered source.
//!
//! A document's first bytes may be a signature of its encoding: a byte order
//! mark, which the reader strips, or — with the `encoding` feature — the first
//! characters of `<?xml` in UTF-16 or in an ASCII-compatible encoding
//! ([XML 1.0 Appendix F](https://www.w3.org/TR/xml/#sec-guessing)). A
//! [`BufRead`] source hands its bytes over in chunks of its own choosing,
//! though: a `BufReader` with a small capacity, or a source that returns short
//! reads, may offer fewer bytes at first than it takes to tell whether a
//! signature is there. Those bytes then have to be taken from the source and
//! kept until they are parsed. [`Lookahead`] keeps them, and
//! [`LookaheadReader`] reads them back before the rest of the source.

use std::io::{self, BufRead, Read};

use crate::encoding::{self, DetectedEncoding};

/// No signature is longer than this.
const MAX_SIGNATURE_LEN: usize = 4;

/// Bytes taken from the source while recognizing its encoding signature that
/// are not part of a byte order mark, waiting to be parsed.
///
/// It holds bytes only when the first chunk the source offered was too short
/// to settle whether a signature is there, and then no more than were needed
/// to settle it: at most four.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Lookahead {
    bytes: [u8; MAX_SIGNATURE_LEN],
    start: usize,
    end: usize,
}

/// What [`Lookahead::sniff`] made of the bytes the source offered.
#[derive(Debug, PartialEq)]
pub(crate) enum Sniff {
    /// Whether the source starts with a signature is settled. The first
    /// `consume` bytes on offer were taken — as a byte order mark, or into the
    /// lookahead — and must be consumed from the source.
    Settled {
        /// The signature found, if any.
        detected: Option<DetectedEncoding>,
        /// How many of the bytes on offer were taken.
        consume: usize,
    },
    /// The first `consume` bytes on offer were taken into the lookahead and must
    /// be consumed from the source, and the bytes that follow them are needed.
    Unsettled {
        /// How many of the bytes on offer were taken.
        consume: usize,
    },
}

impl Lookahead {
    /// Whether no byte is held.
    pub(crate) const fn is_empty(&self) -> bool {
        self.start >= self.end
    }

    /// The bytes held, in source order.
    pub(crate) fn as_slice(&self) -> &[u8] {
        self.bytes.get(self.start..self.end).unwrap_or_default()
    }

    /// Discards the first `amount` bytes held.
    pub(crate) fn consume(&mut self, amount: usize) {
        self.start = self.start.saturating_add(amount).min(self.end);
    }

    /// Holds `byte` after the bytes already held. There is always room: a byte
    /// is only taken while the bytes held could still grow into a signature,
    /// which makes them shorter than the longest one.
    fn push(&mut self, byte: u8) {
        if let Some(slot) = self.bytes.get_mut(self.end) {
            *slot = byte;
            self.end += 1;
        }
    }

    /// Takes one step towards recognizing the signature at the start of the
    /// source, given the bytes it currently offers, `available`, which is empty
    /// at the end of the input.
    ///
    /// While nothing is held and the bytes on offer settle the question, none of
    /// them is taken except a byte order mark: the source is left exactly as a
    /// single look at its first chunk would leave it. Otherwise the bytes are
    /// taken one step at a time, the first chunk whole and then a byte at a
    /// time, so that no more are held than it takes to settle it.
    pub(crate) fn sniff(&mut self, available: &[u8]) -> Sniff {
        if self.is_empty() {
            if let Some(detected) = signature(available) {
                return Sniff::Settled {
                    detected: Some(detected),
                    consume: detected.bom_len(),
                };
            }
            if available.is_empty() || !could_become_signature(available) {
                return Sniff::Settled {
                    detected: None,
                    consume: 0,
                };
            }
            // The beginning of a signature, but shorter than any.
            for &byte in available {
                self.push(byte);
            }
            return Sniff::Unsettled {
                consume: available.len(),
            };
        }
        let Some(&byte) = available.first() else {
            // The input ends inside what could have been a signature.
            return self.settle(0);
        };
        self.push(byte);
        if signature(self.as_slice()).is_none() && could_become_signature(self.as_slice()) {
            Sniff::Unsettled { consume: 1 }
        } else {
            self.settle(1)
        }
    }

    /// Settles the question on the bytes held, dropping a byte order mark from
    /// them.
    fn settle(&mut self, consume: usize) -> Sniff {
        let detected = signature(self.as_slice());
        if let Some(detected) = detected {
            self.consume(detected.bom_len());
        }
        Sniff::Settled { detected, consume }
    }
}

/// The signature `bytes` starts with, among those the reader acts on: every
/// one [`encoding::detect_encoding`] recognizes when the reader can switch
/// encodings, and only the UTF-8 byte order mark, which it strips, when it
/// cannot.
pub(crate) fn signature(bytes: &[u8]) -> Option<DetectedEncoding> {
    #[cfg(feature = "encoding")]
    {
        encoding::detect_encoding(bytes)
    }
    #[cfg(not(feature = "encoding"))]
    {
        bytes
            .starts_with(encoding::UTF8_BOM)
            .then_some(DetectedEncoding::Utf8Bom)
    }
}

/// Whether `bytes` is the beginning of a signature the reader acts on, but
/// shorter than it, so that what follows decides.
fn could_become_signature(bytes: &[u8]) -> bool {
    #[cfg(feature = "encoding")]
    let mut signatures = encoding::SIGNATURES.iter().map(|&(signature, _)| signature);
    #[cfg(not(feature = "encoding"))]
    let mut signatures = std::iter::once(encoding::UTF8_BOM);
    signatures.any(|signature| signature.len() > bytes.len() && signature.starts_with(bytes))
}

/// A source with the bytes a [`Lookahead`] holds put back in front of it.
#[derive(Debug)]
pub(crate) struct LookaheadReader<'r, R> {
    inner: &'r mut R,
    lookahead: &'r mut Lookahead,
}

impl<'r, R> LookaheadReader<'r, R> {
    /// Reads the bytes `lookahead` holds, then `inner`.
    pub(crate) const fn new(inner: &'r mut R, lookahead: &'r mut Lookahead) -> Self {
        Self { inner, lookahead }
    }

    /// The source behind the bytes held.
    pub(crate) const fn get_ref(&self) -> &R {
        self.inner
    }

    /// The source behind the bytes held.
    pub(crate) fn get_mut(&mut self) -> &mut R {
        self.inner
    }
}

impl<R: Read> Read for LookaheadReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.lookahead.is_empty() {
            return self.inner.read(buf);
        }
        let held = self.lookahead.as_slice();
        let amount = held.len().min(buf.len());
        if let (Some(target), Some(source)) = (buf.get_mut(..amount), held.get(..amount)) {
            target.copy_from_slice(source);
        }
        self.lookahead.consume(amount);
        Ok(amount)
    }
}

impl<R: BufRead> BufRead for LookaheadReader<'_, R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.lookahead.is_empty() {
            self.inner.fill_buf()
        } else {
            Ok(self.lookahead.as_slice())
        }
    }

    fn consume(&mut self, amount: usize) {
        // `fill_buf` offers the bytes held on their own, so a consumption never
        // spans both them and the source.
        if self.lookahead.is_empty() {
            self.inner.consume(amount);
        } else {
            self.lookahead.consume(amount);
        }
    }
}

/// The same, for `tokio`'s asynchronous sources.
#[cfg(feature = "async-tokio")]
mod tokio_source {
    use std::io;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use tokio::io::{AsyncBufRead, AsyncRead, ReadBuf};

    use super::LookaheadReader;

    impl<R: AsyncRead + Unpin> AsyncRead for LookaheadReader<'_, R> {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            let this = self.get_mut();
            if this.lookahead.is_empty() {
                return Pin::new(&mut *this.inner).poll_read(cx, buf);
            }
            let held = this.lookahead.as_slice();
            let amount = held.len().min(buf.remaining());
            buf.put_slice(held.get(..amount).unwrap_or_default());
            this.lookahead.consume(amount);
            Poll::Ready(Ok(()))
        }
    }

    impl<R: AsyncBufRead + Unpin> AsyncBufRead for LookaheadReader<'_, R> {
        fn poll_fill_buf(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<&[u8]>> {
            let this = self.get_mut();
            if this.lookahead.is_empty() {
                Pin::new(&mut *this.inner).poll_fill_buf(cx)
            } else {
                Poll::Ready(Ok(this.lookahead.as_slice()))
            }
        }

        fn consume(self: Pin<&mut Self>, amount: usize) {
            let this = self.get_mut();
            if this.lookahead.is_empty() {
                Pin::new(&mut *this.inner).consume(amount);
            } else {
                this.lookahead.consume(amount);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drives [`Lookahead::sniff`] over `input` offered `chunk` bytes at a
    /// time, the way the reader drives it over a `BufRead` source, and returns
    /// what it settled on, the bytes left held, and how many bytes were taken
    /// from the source.
    fn sniff_in_chunks(input: &[u8], chunk: usize) -> (Option<DetectedEncoding>, Vec<u8>, usize) {
        let mut lookahead = Lookahead::default();
        let mut taken = 0;
        loop {
            let end = input.len().min(taken + chunk);
            let available = input.get(taken..end).unwrap_or_default();
            match lookahead.sniff(available) {
                Sniff::Settled { detected, consume } => {
                    taken += consume;
                    return (detected, lookahead.as_slice().to_vec(), taken);
                }
                Sniff::Unsettled { consume } => taken += consume,
            }
        }
    }

    /// Whatever the chunk size, the outcome is the one a single look at the
    /// whole input gives, and the bytes held plus the bytes still in the source
    /// are exactly the input without its byte order mark.
    #[test]
    fn chunking_does_not_change_the_outcome() {
        let inputs: [&[u8]; 14] = [
            b"",
            b"<",
            b"<r/>",
            b"<?xml version='1.0'?><r/>",
            b"<?x",
            b"<?xa?><r/>",
            b"\xEF",
            b"\xEF\xBB",
            b"\xEF\xBB\xBF",
            b"\xEF\xBB\xBF<r/>",
            b"\xEF\xBB<r/>",
            b"\xEF\xBC\x81",
            b"\xFF\xFE<\x00r\x00/\x00>\x00",
            b"\x00<\x00?\x00x\x00m\x00l\x00",
        ];
        for input in inputs {
            let whole = signature(input);
            let bom_len = whole.map_or(0, |detected| detected.bom_len());
            let expected_rest = input.get(bom_len..).unwrap_or_default();
            for chunk in 1..=5 {
                let (detected, held, taken) = sniff_in_chunks(input, chunk);
                assert_eq!(detected, whole, "{input:?} in chunks of {chunk}");
                let mut rest = held.clone();
                rest.extend_from_slice(input.get(taken..).unwrap_or_default());
                assert_eq!(rest, expected_rest, "{input:?} in chunks of {chunk}");
                assert!(held.len() <= MAX_SIGNATURE_LEN, "{input:?}: {held:?}");
            }
        }
    }

    /// A first chunk that settles the question leaves nothing held.
    #[test]
    fn a_long_enough_first_chunk_takes_nothing_but_the_byte_order_mark() {
        assert_eq!(sniff_in_chunks(b"<r/>", 4), (None, Vec::new(), 0));
        assert_eq!(
            sniff_in_chunks(b"\xEF\xBB\xBF<r/>", 8),
            (Some(DetectedEncoding::Utf8Bom), Vec::new(), 3)
        );
        // A byte that cannot start a signature settles it on its own.
        assert_eq!(sniff_in_chunks(b" <r/>", 1), (None, Vec::new(), 0));
    }

    /// A byte order mark offered in pieces is taken in pieces, and no byte of
    /// what follows it is taken with it.
    #[test]
    fn a_byte_order_mark_in_pieces_is_taken_without_what_follows() {
        assert_eq!(
            sniff_in_chunks(b"\xEF\xBB\xBF<r/>", 1),
            (Some(DetectedEncoding::Utf8Bom), Vec::new(), 3)
        );
        assert_eq!(
            sniff_in_chunks(b"\xEF\xBB\xBF<r/>", 2),
            (Some(DetectedEncoding::Utf8Bom), Vec::new(), 3)
        );
    }

    #[test]
    fn the_reader_reads_the_bytes_held_first() -> io::Result<()> {
        let mut lookahead = Lookahead::default();
        assert_eq!(lookahead.sniff(b"\xEF"), Sniff::Unsettled { consume: 1 });
        assert_eq!(
            lookahead.sniff(b"A"),
            Sniff::Settled {
                detected: None,
                consume: 1
            }
        );
        let mut source: &[u8] = b"BC";
        let mut reader = LookaheadReader::new(&mut source, &mut lookahead);
        assert_eq!(reader.fill_buf()?, b"\xEFA");
        reader.consume(1);
        let mut first = [0_u8; 4];
        assert_eq!(reader.read(&mut first)?, 1);
        assert_eq!(first.get(..1), Some(&b"A"[..]));
        let mut rest = Vec::new();
        reader.read_to_end(&mut rest)?;
        assert_eq!(rest, b"BC");
        Ok(())
    }
}
