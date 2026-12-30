//! Integration tests for the `async-tokio` [`Reader`]/[`NsReader`] methods.
//!
//! Mirrors `tests/reader.rs`'s one-byte-at-a-time chunk-boundary corpus (the
//! `OneByteReader`/`collect_one_byte` pair), but drives the reader through
//! [`tokio::io::AsyncBufRead`] instead, yielding a single byte per
//! `poll_fill_buf`. This exercises the same split-sequence handling in the
//! shared `impl_buffered_source!` macro (see `src/reader/buffered_reader.rs`)
//! that the synchronous `BufRead` path exercises, and asserts the async event
//! stream is byte-for-byte identical to both the zero-copy borrowed reader and
//! the synchronous one-byte-chunked reader.

use std::pin::Pin;
use std::task::{Context, Poll};

use oxixml_xml::encoding::Decoder;
use oxixml_xml::errors::Error;
use oxixml_xml::events::{BytesEnd, BytesStart, Event};
use oxixml_xml::reader::Reader;
use tokio::io::{self, AsyncBufRead, AsyncRead, ReadBuf};

/// An [`AsyncBufRead`] that hands out at most one byte at a time from
/// `poll_fill_buf`, forcing every markup construct across a chunk boundary.
struct OneByteAsyncReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> OneByteAsyncReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
}

impl AsyncRead for OneByteAsyncReader<'_> {
    fn poll_read(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let end = (this.pos + 1).min(this.data.len());
        let chunk = &this.data[this.pos..end];
        let n = chunk.len().min(out.remaining());
        out.put_slice(&chunk[..n]);
        this.pos += n;
        Poll::Ready(Ok(()))
    }
}

impl AsyncBufRead for OneByteAsyncReader<'_> {
    fn poll_fill_buf(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<&[u8]>> {
        let this = self.get_mut();
        let end = (this.pos + 1).min(this.data.len());
        Poll::Ready(Ok(&this.data[this.pos..end]))
    }

    fn consume(self: Pin<&mut Self>, amt: usize) {
        let this = self.get_mut();
        this.pos = (this.pos + amt).min(this.data.len());
    }
}

/// Collects all events from a borrowed (`&str`) reader into owned events.
fn collect_borrowed(xml: &str) -> Result<Vec<Event<'static>>, Error> {
    let mut reader = Reader::from_str(xml);
    let mut events = Vec::new();
    loop {
        let event = reader.read_event()?;
        let is_eof = matches!(event, Event::Eof);
        events.push(event.into_owned());
        if is_eof {
            break;
        }
    }
    Ok(events)
}

/// Collects all events from an async reader that yields one byte at a time
/// per `poll_fill_buf`.
async fn collect_one_byte_async(xml: &str) -> Result<Vec<Event<'static>>, Error> {
    let mut reader = Reader::from_reader(OneByteAsyncReader::new(xml.as_bytes()));
    let mut buf = Vec::new();
    let mut events = Vec::new();
    loop {
        let event = reader.read_event_into_async(&mut buf).await?;
        let is_eof = matches!(event, Event::Eof);
        events.push(event.into_owned());
        if is_eof {
            break;
        }
        buf.clear();
    }
    Ok(events)
}

/// The same document corpus as `tests/reader.rs`'s
/// `one_byte_chunks_match_borrowed`, plus a DOCTYPE-with-internal-subset
/// document, so both chunk sources are exercised identically.
fn corpus() -> Vec<&'static str> {
    vec![
        "<?xml version=\"1.0\"?><root a=\"1\" b='2'><child>text</child><!--c--></root>",
        "<a>&amp;&lt;&#48;</a>",
        "<![CDATA[ raw ]] ]]> data ]]><x/>",
        "<!-- comment with -> inside --><y/>",
        "<?target data with ? and > ?><z/>",
        "<a>line1\r\nline2</a>",
        "<!DOCTYPE r [ <!ENTITY e \"a > b\"> <!ATTLIST r a CDATA #IMPLIED> ]><r/>",
    ]
}

#[tokio::test]
async fn one_byte_async_chunks_match_borrowed() -> Result<(), Error> {
    for doc in corpus() {
        let borrowed = collect_borrowed(doc)?;
        let chunked = collect_one_byte_async(doc).await?;
        assert_eq!(borrowed, chunked, "mismatch for doc: {doc:?}");
    }
    Ok(())
}

#[tokio::test]
async fn read_event_into_async_basic_start_end() -> Result<(), Error> {
    let mut reader = Reader::from_reader("<a></a>".as_bytes());
    let mut buf = Vec::new();
    assert_eq!(
        reader.read_event_into_async(&mut buf).await?,
        Event::Start(BytesStart::new("a"))
    );
    buf.clear();
    assert_eq!(
        reader.read_event_into_async(&mut buf).await?,
        Event::End(BytesEnd::new("a"))
    );
    buf.clear();
    assert_eq!(reader.read_event_into_async(&mut buf).await?, Event::Eof);
    Ok(())
}

#[tokio::test]
async fn read_to_end_into_async_skips_nested_content() -> Result<(), Error> {
    let mut reader = Reader::from_reader("<a><inner/></a><tail/>".as_bytes());
    let mut buf = Vec::new();
    assert_eq!(
        reader.read_event_into_async(&mut buf).await?,
        Event::Start(BytesStart::new("a"))
    );
    buf.clear();
    let end = BytesStart::new("a").to_end().into_owned();
    reader.read_to_end_into_async(end.name(), &mut buf).await?;
    buf.clear();
    assert_eq!(
        reader.read_event_into_async(&mut buf).await?,
        Event::Empty(BytesStart::new("tail"))
    );
    Ok(())
}

/// One step of a read: the event, or the error that ended the read, and the
/// reader's byte position and decoder after it.
type Step = (Result<Event<'static>, String>, u64, Decoder);

/// Reads `input` to the end through a `tokio` `BufReader` of the given
/// capacity.
async fn read_async_with_capacity(input: &[u8], capacity: usize) -> Vec<Step> {
    let mut reader = Reader::from_reader(io::BufReader::with_capacity(capacity, input));
    let mut buf = Vec::new();
    let mut steps = Vec::new();
    loop {
        let result = reader
            .read_event_into_async(&mut buf)
            .await
            .map(Event::into_owned)
            .map_err(|error| error.to_string());
        let done = !matches!(result, Ok(ref event) if *event != Event::Eof);
        steps.push((result, reader.buffer_position(), reader.decoder()));
        if done {
            return steps;
        }
        buf.clear();
    }
}

/// An asynchronous source that splits a byte order mark, or the beginning of
/// a document that might start with an encoding signature, across reads is
/// read exactly as when it offers it whole; a UTF-8 byte order mark is
/// stripped and not counted.
#[tokio::test]
async fn short_reads_recognize_the_encoding_signature() {
    let xml = "<?xml version='1.0'?>\n<r a='1'>text\n<e/></r>\n";
    let mut utf16le = vec![0xFF, 0xFE];
    let mut utf16be = vec![0xFE, 0xFF];
    for unit in xml.encode_utf16() {
        utf16le.extend_from_slice(&unit.to_le_bytes());
        utf16be.extend_from_slice(&unit.to_be_bytes());
    }
    let with_bom = [&b"\xEF\xBB\xBF"[..], xml.as_bytes()].concat();
    let without_bom = read_async_with_capacity(xml.as_bytes(), 8 * 1024).await;
    for input in [&with_bom, &xml.as_bytes().to_vec(), &utf16le, &utf16be] {
        let expected = read_async_with_capacity(input, 8 * 1024).await;
        for capacity in [1, 2, 3, 4] {
            assert_eq!(
                read_async_with_capacity(input, capacity).await,
                expected,
                "{input:?}, read {capacity} byte(s) at a time"
            );
        }
    }
    assert_eq!(read_async_with_capacity(&with_bom, 1).await, without_bom);
}

/// The asynchronous skipping methods close the namespace scopes of the elements
/// read since the start tag of the one skipped, as the synchronous ones do.
#[tokio::test]
async fn skipping_closes_the_scopes_of_the_descendants_read_before() -> Result<(), Error> {
    use oxixml_xml::name::QName;
    use oxixml_xml::reader::NsReader;

    let document = format!("<r>{}</r>", "<i><c>t</c></i>".repeat(3_000));
    let mut reader = NsReader::from_reader(document.as_bytes());
    let mut buf = Vec::new();
    reader.read_event_into_async(&mut buf).await?;
    for turn in 0..3_000 {
        for _ in 0..2 {
            buf.clear();
            reader.read_event_into_async(&mut buf).await?;
        }
        buf.clear();
        if turn % 2 == 0 {
            reader.read_to_end_into_async(QName(b"i"), &mut buf).await?;
        } else {
            let text = reader.read_text_into_async(QName(b"i"), &mut buf).await?;
            assert_eq!(text.as_ref(), b"t</c>");
        }
        assert_eq!(reader.resolver().level(), 1);
    }
    Ok(())
}
