//! Unit tests for the deserializer event pipeline.

use super::*;
use crate::XmlVersion;
use crate::de::event::PayloadEvent;
use crate::errors::{Error, IllFormedError};
use crate::events::{BytesEnd, BytesStart, BytesText};
use crate::name::QName;
use crate::reader::NsReader;
#[cfg(feature = "overlapped-lists")]
use std::num::NonZeroUsize;

fn make_de<'de>(source: &'de str) -> Deserializer<'de, SliceReader<'de>> {
    dbg!(source);
    Deserializer::from_str(source)
}

#[cfg(feature = "overlapped-lists")]
mod skip {
    use super::*;
    use crate::de::DeEvent::*;
    use crate::events::BytesEnd;

    /// Checks that `peek()` and `read()` behaves correctly after `skip()`
    #[test]
    fn read_and_peek() {
        let mut de = make_de(
            "\
                <root>\
                    <inner>\
                        text\
                        <inner/>\
                    </inner>\
                    <next/>\
                    <target/>\
                </root>\
                ",
        );

        // Initial conditions - both are empty
        assert_eq!(de.read, vec![]);
        assert_eq!(de.write, vec![]);

        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("root"))
        );
        assert_eq!(
            de.peek().expect("should be Ok"),
            &Start(BytesStart::new("inner"))
        );

        // Mark that start_replay() should begin replay from this point
        let checkpoint = de.skip_checkpoint();
        assert_eq!(checkpoint, 0);

        // Should skip first <inner> tree
        de.skip().expect("should be Ok");
        assert_eq!(de.read, vec![]);
        assert_eq!(
            de.write,
            vec![
                Start(BytesStart::new("inner")),
                Text("text".into()),
                Start(BytesStart::new("inner")),
                End(BytesEnd::new("inner")),
                End(BytesEnd::new("inner")),
            ]
        );

        // Consume <next/>. Now unconsumed XML looks like:
        //
        //   <inner>
        //     text
        //     <inner/>
        //   </inner>
        //   <target/>
        // </root>
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("next"))
        );
        assert_eq!(de.next().expect("should be Ok"), End(BytesEnd::new("next")));

        // We finish writing. Next call to `next()` should start replay that messages:
        //
        //   <inner>
        //     text
        //     <inner/>
        //   </inner>
        //
        // and after that stream that messages:
        //
        //   <target/>
        // </root>
        de.start_replay(checkpoint);
        assert_eq!(
            de.read,
            vec![
                Start(BytesStart::new("inner")),
                Text("text".into()),
                Start(BytesStart::new("inner")),
                End(BytesEnd::new("inner")),
                End(BytesEnd::new("inner")),
            ]
        );
        assert_eq!(de.write, vec![]);
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("inner"))
        );

        // Mark that start_replay() should begin replay from this point
        let checkpoint = de.skip_checkpoint();
        assert_eq!(checkpoint, 0);

        // Skip `$text` node and consume <inner/> after it
        de.skip().expect("should be Ok");
        assert_eq!(
            de.read,
            vec![
                Start(BytesStart::new("inner")),
                End(BytesEnd::new("inner")),
                End(BytesEnd::new("inner")),
            ]
        );
        assert_eq!(
            de.write,
            vec![
                // This comment here to keep the same formatting of both arrays
                // otherwise rustfmt suggest one-line it
                Text("text".into()),
            ]
        );

        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("inner"))
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            End(BytesEnd::new("inner"))
        );

        // We finish writing. Next call to `next()` should start replay messages:
        //
        //     text
        //   </inner>
        //
        // and after that stream that messages:
        //
        //   <target/>
        // </root>
        de.start_replay(checkpoint);
        assert_eq!(
            de.read,
            vec![
                // This comment here to keep the same formatting as others
                // otherwise rustfmt suggest one-line it
                Text("text".into()),
                End(BytesEnd::new("inner")),
            ]
        );
        assert_eq!(de.write, vec![]);
        assert_eq!(de.next().expect("should be Ok"), Text("text".into()));
        assert_eq!(
            de.next().expect("should be Ok"),
            End(BytesEnd::new("inner"))
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("target"))
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            End(BytesEnd::new("target"))
        );
        assert_eq!(de.next().expect("should be Ok"), End(BytesEnd::new("root")));
        assert_eq!(de.next().expect("should be Ok"), Eof);
    }

    /// Checks that `read_to_end()` behaves correctly after `skip()`
    #[test]
    fn read_to_end() {
        let mut de = make_de(
            "\
                <root>\
                    <skip>\
                        text\
                        <skip/>\
                    </skip>\
                    <target>\
                        <target/>\
                    </target>\
                </root>\
                ",
        );

        // Initial conditions - both are empty
        assert_eq!(de.read, vec![]);
        assert_eq!(de.write, vec![]);

        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("root"))
        );

        // Mark that start_replay() should begin replay from this point
        let checkpoint = de.skip_checkpoint();
        assert_eq!(checkpoint, 0);

        // Skip the <skip> tree
        de.skip().expect("should be Ok");
        assert_eq!(de.read, vec![]);
        assert_eq!(
            de.write,
            vec![
                Start(BytesStart::new("skip")),
                Text("text".into()),
                Start(BytesStart::new("skip")),
                End(BytesEnd::new("skip")),
                End(BytesEnd::new("skip")),
            ]
        );

        // Drop all events that represents <target> tree. Now unconsumed XML looks like:
        //
        //   <skip>
        //     text
        //     <skip/>
        //   </skip>
        // </root>
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("target"))
        );
        de.read_to_end(QName(b"target")).expect("should be Ok");
        assert_eq!(de.read, vec![]);
        assert_eq!(
            de.write,
            vec![
                Start(BytesStart::new("skip")),
                Text("text".into()),
                Start(BytesStart::new("skip")),
                End(BytesEnd::new("skip")),
                End(BytesEnd::new("skip")),
            ]
        );

        // We finish writing. Next call to `next()` should start replay that messages:
        //
        //   <skip>
        //     text
        //     <skip/>
        //   </skip>
        //
        // and after that stream that messages:
        //
        // </root>
        de.start_replay(checkpoint);
        assert_eq!(
            de.read,
            vec![
                Start(BytesStart::new("skip")),
                Text("text".into()),
                Start(BytesStart::new("skip")),
                End(BytesEnd::new("skip")),
                End(BytesEnd::new("skip")),
            ]
        );
        assert_eq!(de.write, vec![]);

        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("skip"))
        );
        de.read_to_end(QName(b"skip")).expect("should be Ok");

        assert_eq!(de.next().expect("should be Ok"), End(BytesEnd::new("root")));
        assert_eq!(de.next().expect("should be Ok"), Eof);
    }

    /// Checks that replay replayes only part of events
    /// Test for https://github.com/tafia/quick-xml/issues/435
    #[test]
    fn partial_replay() {
        let mut de = make_de(
            "\
                <root>\
                    <skipped-1/>\
                    <skipped-2/>\
                    <inner>\
                        <skipped-3/>\
                        <skipped-4/>\
                        <target-2/>\
                    </inner>\
                    <target-1/>\
                </root>\
                ",
        );

        // Initial conditions - both are empty
        assert_eq!(de.read, vec![]);
        assert_eq!(de.write, vec![]);

        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("root"))
        );

        // start_replay() should start replay from this point
        let checkpoint1 = de.skip_checkpoint();
        assert_eq!(checkpoint1, 0);

        // Should skip first and second <skipped-N/> elements
        de.skip().expect("should be Ok"); // skipped-1
        de.skip().expect("should be Ok"); // skipped-2
        assert_eq!(de.read, vec![]);
        assert_eq!(
            de.write,
            vec![
                Start(BytesStart::new("skipped-1")),
                End(BytesEnd::new("skipped-1")),
                Start(BytesStart::new("skipped-2")),
                End(BytesEnd::new("skipped-2")),
            ]
        );

        ////////////////////////////////////////////////////////////////////////////////////////

        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("inner"))
        );
        assert_eq!(
            de.peek().expect("should be Ok"),
            &Start(BytesStart::new("skipped-3"))
        );
        assert_eq!(
            de.read,
            vec![
                // This comment here to keep the same formatting of both arrays
                // otherwise rustfmt suggest one-line it
                Start(BytesStart::new("skipped-3")),
            ]
        );
        assert_eq!(
            de.write,
            vec![
                Start(BytesStart::new("skipped-1")),
                End(BytesEnd::new("skipped-1")),
                Start(BytesStart::new("skipped-2")),
                End(BytesEnd::new("skipped-2")),
            ]
        );

        // start_replay() should start replay from this point
        let checkpoint2 = de.skip_checkpoint();
        assert_eq!(checkpoint2, 4);

        // Should skip third and forth <skipped-N/> elements
        de.skip().expect("should be Ok"); // skipped-3
        de.skip().expect("should be Ok"); // skipped-4
        assert_eq!(de.read, vec![]);
        assert_eq!(
            de.write,
            vec![
                // checkpoint 1
                Start(BytesStart::new("skipped-1")),
                End(BytesEnd::new("skipped-1")),
                Start(BytesStart::new("skipped-2")),
                End(BytesEnd::new("skipped-2")),
                // checkpoint 2
                Start(BytesStart::new("skipped-3")),
                End(BytesEnd::new("skipped-3")),
                Start(BytesStart::new("skipped-4")),
                End(BytesEnd::new("skipped-4")),
            ]
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("target-2"))
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            End(BytesEnd::new("target-2"))
        );
        assert_eq!(
            de.peek().expect("should be Ok"),
            &End(BytesEnd::new("inner"))
        );
        assert_eq!(
            de.read,
            vec![
                // This comment here to keep the same formatting of both arrays
                // otherwise rustfmt suggest one-line it
                End(BytesEnd::new("inner")),
            ]
        );
        assert_eq!(
            de.write,
            vec![
                // checkpoint 1
                Start(BytesStart::new("skipped-1")),
                End(BytesEnd::new("skipped-1")),
                Start(BytesStart::new("skipped-2")),
                End(BytesEnd::new("skipped-2")),
                // checkpoint 2
                Start(BytesStart::new("skipped-3")),
                End(BytesEnd::new("skipped-3")),
                Start(BytesStart::new("skipped-4")),
                End(BytesEnd::new("skipped-4")),
            ]
        );

        // Start replay events from checkpoint 2
        de.start_replay(checkpoint2);
        assert_eq!(
            de.read,
            vec![
                Start(BytesStart::new("skipped-3")),
                End(BytesEnd::new("skipped-3")),
                Start(BytesStart::new("skipped-4")),
                End(BytesEnd::new("skipped-4")),
                End(BytesEnd::new("inner")),
            ]
        );
        assert_eq!(
            de.write,
            vec![
                Start(BytesStart::new("skipped-1")),
                End(BytesEnd::new("skipped-1")),
                Start(BytesStart::new("skipped-2")),
                End(BytesEnd::new("skipped-2")),
            ]
        );

        // Replayed events
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("skipped-3"))
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            End(BytesEnd::new("skipped-3"))
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("skipped-4"))
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            End(BytesEnd::new("skipped-4"))
        );

        assert_eq!(
            de.next().expect("should be Ok"),
            End(BytesEnd::new("inner"))
        );
        assert_eq!(de.read, vec![]);
        assert_eq!(
            de.write,
            vec![
                Start(BytesStart::new("skipped-1")),
                End(BytesEnd::new("skipped-1")),
                Start(BytesStart::new("skipped-2")),
                End(BytesEnd::new("skipped-2")),
            ]
        );

        ////////////////////////////////////////////////////////////////////////////////////////

        // New events
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("target-1"))
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            End(BytesEnd::new("target-1"))
        );

        assert_eq!(de.read, vec![]);
        assert_eq!(
            de.write,
            vec![
                Start(BytesStart::new("skipped-1")),
                End(BytesEnd::new("skipped-1")),
                Start(BytesStart::new("skipped-2")),
                End(BytesEnd::new("skipped-2")),
            ]
        );

        // Start replay events from checkpoint 1
        de.start_replay(checkpoint1);
        assert_eq!(
            de.read,
            vec![
                Start(BytesStart::new("skipped-1")),
                End(BytesEnd::new("skipped-1")),
                Start(BytesStart::new("skipped-2")),
                End(BytesEnd::new("skipped-2")),
            ]
        );
        assert_eq!(de.write, vec![]);

        // Replayed events
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("skipped-1"))
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            End(BytesEnd::new("skipped-1"))
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("skipped-2"))
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            End(BytesEnd::new("skipped-2"))
        );

        assert_eq!(de.read, vec![]);
        assert_eq!(de.write, vec![]);

        // New events
        assert_eq!(de.next().expect("should be Ok"), End(BytesEnd::new("root")));
        assert_eq!(de.next().expect("should be Ok"), Eof);
    }

    /// Checks that limiting buffer size works correctly
    #[test]
    fn limit() {
        use serde::Deserialize;

        #[derive(Debug, Deserialize)]
        #[allow(unused)]
        struct List {
            item: Vec<()>,
        }

        let mut de = make_de(
            "\
                <any-name>\
                    <item/>\
                    <another-item>\
                        <some-element>with text</some-element>\
                        <yet-another-element/>\
                    </another-item>\
                    <item/>\
                    <item/>\
                </any-name>\
                ",
        );
        de.event_buffer_size(NonZeroUsize::new(3));

        match List::deserialize(&mut de) {
            Err(DeError::TooManyEvents(count)) => assert_eq!(count.get(), 3),
            e => panic!("Expected `Err(TooManyEvents(3))`, but got `{:?}`", e),
        }
    }

    /// Without handling Eof in `skip` this test failed with memory allocation
    #[test]
    fn invalid_xml() {
        use crate::de::DeEvent::*;

        let mut de = make_de("<root>");

        // Cache all events
        let checkpoint = de.skip_checkpoint();
        de.skip().expect("should be Ok");
        de.start_replay(checkpoint);
        assert_eq!(de.read, vec![Start(BytesStart::new("root")), Eof]);
    }
}

mod read_to_end {
    use super::*;
    use crate::de::DeEvent::*;

    #[test]
    fn complex() {
        let mut de = make_de(
            r#"
                <root>
                    <tag a="1"><tag>text</tag>content</tag>
                    <tag a="2"><![CDATA[cdata content]]></tag>
                    <self-closed/>
                </root>
                "#,
        );

        assert_eq!(
            de.next().expect("should be Ok"),
            Text("\n                ".into())
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("root"))
        );

        assert_eq!(
            de.next().expect("should be Ok"),
            Text("\n                    ".into())
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::from_content(r#"tag a="1""#, 3))
        );
        assert_eq!(de.read_to_end(QName(b"tag")).expect("should be Ok"), ());

        assert_eq!(
            de.next().expect("should be Ok"),
            Text("\n                    ".into())
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::from_content(r#"tag a="2""#, 3))
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            Text("cdata content".into())
        );
        assert_eq!(de.next().expect("should be Ok"), End(BytesEnd::new("tag")));

        assert_eq!(
            de.next().expect("should be Ok"),
            Text("\n                    ".into())
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("self-closed"))
        );
        assert_eq!(
            de.read_to_end(QName(b"self-closed")).expect("should be Ok"),
            ()
        );

        assert_eq!(
            de.next().expect("should be Ok"),
            Text("\n                ".into())
        );
        assert_eq!(de.next().expect("should be Ok"), End(BytesEnd::new("root")));
        assert_eq!(
            de.next().expect("should be Ok"),
            Text("\n                ".into())
        );
        assert_eq!(de.next().expect("should be Ok"), Eof);
    }

    #[test]
    fn invalid_xml1() {
        let mut de = make_de("<tag><tag></tag>");

        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("tag"))
        );
        assert_eq!(
            de.peek().expect("should be Ok"),
            &Start(BytesStart::new("tag"))
        );

        match de.read_to_end(QName(b"tag")) {
            Err(DeError::InvalidXml(Error::IllFormed(cause))) => {
                assert_eq!(cause, IllFormedError::MissingEndTag("tag".into()))
            }
            x => panic!(
                "Expected `Err(InvalidXml(IllFormed(_)))`, but got `{:?}`",
                x
            ),
        }
        assert_eq!(de.next().expect("should be Ok"), Eof);
    }

    #[test]
    fn invalid_xml2() {
        let mut de = make_de("<tag><![CDATA[]]><tag></tag>");

        assert_eq!(
            de.next().expect("should be Ok"),
            Start(BytesStart::new("tag"))
        );
        assert_eq!(de.peek().expect("should be Ok"), &Text("".into()));

        match de.read_to_end(QName(b"tag")) {
            Err(DeError::InvalidXml(Error::IllFormed(cause))) => {
                assert_eq!(cause, IllFormedError::MissingEndTag("tag".into()))
            }
            x => panic!(
                "Expected `Err(InvalidXml(IllFormed(_)))`, but got `{:?}`",
                x
            ),
        }
        assert_eq!(de.next().expect("should be Ok"), Eof);
    }
}

#[test]
fn borrowing_reader_parity() {
    let s = r#"
            <item name="hello" source="world.rs">Some text</item>
            <item2/>
            <item3 value="world" />
        "#;

    let mut reader1 = IoReader {
        reader: NsReader::from_reader(s.as_bytes()),
        buf: Vec::new(),
        version: XmlVersion::Implicit1_0,
    };
    let mut reader2 = SliceReader {
        reader: NsReader::from_str(s),
        version: XmlVersion::Implicit1_0,
    };

    loop {
        let event1 = reader1.next().expect("should be Ok");
        let event2 = reader2.next().expect("should be Ok");

        if let (PayloadEvent::Eof, PayloadEvent::Eof) = (&event1, &event2) {
            break;
        }

        assert_eq!(event1, event2);
    }
}

#[test]
fn borrowing_reader_events() {
    let s = r#"
            <item name="hello" source="world.rs">Some text</item>
            <item2></item2>
            <item3/>
            <item4 value="world" />
        "#;

    let mut reader = SliceReader {
        reader: NsReader::from_str(s),
        version: XmlVersion::Implicit1_0,
    };

    let config = reader.reader.config_mut();
    config.expand_empty_elements = true;

    let mut events = Vec::new();

    loop {
        let event = reader.next().expect("should be Ok");
        if let PayloadEvent::Eof = event {
            break;
        }
        events.push(event);
    }

    use crate::de::PayloadEvent::*;

    assert_eq!(
        events,
        vec![
            Text(BytesText::from_escaped("\n            ")),
            Start(BytesStart::from_content(
                r#"item name="hello" source="world.rs""#,
                4
            )),
            Text(BytesText::from_escaped("Some text")),
            End(BytesEnd::new("item")),
            Text(BytesText::from_escaped("\n            ")),
            Start(BytesStart::from_content("item2", 5)),
            End(BytesEnd::new("item2")),
            Text(BytesText::from_escaped("\n            ")),
            Start(BytesStart::from_content("item3", 5)),
            End(BytesEnd::new("item3")),
            Text(BytesText::from_escaped("\n            ")),
            Start(BytesStart::from_content(r#"item4 value="world" "#, 5)),
            End(BytesEnd::new("item4")),
            Text(BytesText::from_escaped("\n        ")),
        ]
    )
}

/// Ensures, that [`Deserializer::read_string()`] never can get an `End` event,
/// because parser reports error early
#[test]
fn read_string() {
    match from_str::<String>(r#"</root>"#) {
        Err(DeError::InvalidXml(Error::IllFormed(cause))) => {
            assert_eq!(cause, IllFormedError::UnmatchedEndTag("root".into()));
        }
        x => panic!(
            "Expected `Err(InvalidXml(IllFormed(_)))`, but got `{:?}`",
            x
        ),
    }

    let s: String = from_str(r#"<root></root>"#).expect("should be Ok");
    assert_eq!(s, "");

    match from_str::<String>(r#"<root></other>"#) {
        Err(DeError::InvalidXml(Error::IllFormed(cause))) => assert_eq!(
            cause,
            IllFormedError::MismatchedEndTag {
                expected: "root".into(),
                found: "other".into(),
            }
        ),
        x => panic!("Expected `Err(InvalidXml(IllFormed(_))`, but got `{:?}`", x),
    }
}

/// Tests for https://github.com/tafia/quick-xml/issues/474.
///
/// That tests ensures that comments and processed instructions is ignored
/// and can split one logical string in pieces.
mod merge_text {
    use super::*;

    #[test]
    fn text() {
        let mut de = make_de("text");
        assert_eq!(
            de.next().expect("should be Ok"),
            DeEvent::Text("text".into())
        );
    }

    #[test]
    fn cdata() {
        let mut de = make_de("<![CDATA[cdata]]>");
        assert_eq!(
            de.next().expect("should be Ok"),
            DeEvent::Text("cdata".into())
        );
    }

    #[test]
    fn text_and_cdata() {
        let mut de = make_de("text and <![CDATA[cdata]]>");
        assert_eq!(
            de.next().expect("should be Ok"),
            DeEvent::Text("text and cdata".into())
        );
    }

    #[test]
    fn text_and_empty_cdata() {
        let mut de = make_de("text and <![CDATA[]]>");
        assert_eq!(
            de.next().expect("should be Ok"),
            DeEvent::Text("text and ".into())
        );
    }

    #[test]
    fn cdata_and_text() {
        let mut de = make_de("<![CDATA[cdata]]> and text");
        assert_eq!(
            de.next().expect("should be Ok"),
            DeEvent::Text("cdata and text".into())
        );
    }

    #[test]
    fn empty_cdata_and_text() {
        let mut de = make_de("<![CDATA[]]> and text");
        assert_eq!(
            de.next().expect("should be Ok"),
            DeEvent::Text(" and text".into())
        );
    }

    #[test]
    fn cdata_and_cdata() {
        let mut de = make_de(
            "\
                    <![CDATA[cdata]]]]>\
                    <![CDATA[>cdata]]>\
                ",
        );
        assert_eq!(
            de.next().expect("should be Ok"),
            DeEvent::Text("cdata]]>cdata".into())
        );
    }

    mod comment_between {
        use super::*;

        #[test]
        fn text() {
            let mut de = make_de(
                "\
                        text \
                        <!--comment 1--><!--comment 2--> \
                        text\
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text("text  text".into())
            );
        }

        #[test]
        fn cdata() {
            let mut de = make_de(
                "\
                        <![CDATA[cdata]]]]>\
                        <!--comment 1--><!--comment 2-->\
                        <![CDATA[>cdata]]>\
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text("cdata]]>cdata".into())
            );
        }

        #[test]
        fn text_and_cdata() {
            let mut de = make_de(
                "\
                        text \
                        <!--comment 1--><!--comment 2-->\
                        <![CDATA[ cdata]]>\
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text("text  cdata".into())
            );
        }

        #[test]
        fn text_and_empty_cdata() {
            let mut de = make_de(
                "\
                        text \
                        <!--comment 1--><!--comment 2-->\
                        <![CDATA[]]>\
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text("text ".into())
            );
        }

        #[test]
        fn cdata_and_text() {
            let mut de = make_de(
                "\
                        <![CDATA[cdata ]]>\
                        <!--comment 1--><!--comment 2--> \
                        text \
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text("cdata  text ".into())
            );
        }

        #[test]
        fn empty_cdata_and_text() {
            let mut de = make_de(
                "\
                        <![CDATA[]]>\
                        <!--comment 1--><!--comment 2--> \
                        text \
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text(" text ".into())
            );
        }

        #[test]
        fn cdata_and_cdata() {
            let mut de = make_de(
                "\
                        <![CDATA[cdata]]]>\
                        <!--comment 1--><!--comment 2-->\
                        <![CDATA[]>cdata]]>\
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text("cdata]]>cdata".into())
            );
        }
    }

    mod pi_between {
        use super::*;

        #[test]
        fn text() {
            let mut de = make_de(
                "\
                        text \
                        <?pi 1?><?pi 2?> \
                        text\
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text("text  text".into())
            );
        }

        #[test]
        fn cdata() {
            let mut de = make_de(
                "\
                        <![CDATA[cdata]]]]>\
                        <?pi 1?><?pi 2?>\
                        <![CDATA[>cdata]]>\
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text("cdata]]>cdata".into())
            );
        }

        #[test]
        fn text_and_cdata() {
            let mut de = make_de(
                "\
                        text \
                        <?pi 1?><?pi 2?>\
                        <![CDATA[ cdata]]>\
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text("text  cdata".into())
            );
        }

        #[test]
        fn text_and_empty_cdata() {
            let mut de = make_de(
                "\
                        text \
                        <?pi 1?><?pi 2?>\
                        <![CDATA[]]>\
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text("text ".into())
            );
        }

        #[test]
        fn cdata_and_text() {
            let mut de = make_de(
                "\
                        <![CDATA[cdata ]]>\
                        <?pi 1?><?pi 2?> \
                        text \
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text("cdata  text ".into())
            );
        }

        #[test]
        fn empty_cdata_and_text() {
            let mut de = make_de(
                "\
                        <![CDATA[]]>\
                        <?pi 1?><?pi 2?> \
                        text \
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text(" text ".into())
            );
        }

        #[test]
        fn cdata_and_cdata() {
            let mut de = make_de(
                "\
                        <![CDATA[cdata]]]>\
                        <?pi 1?><?pi 2?>\
                        <![CDATA[]>cdata]]>\
                    ",
            );
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text("cdata]]>cdata".into())
            );
        }
    }
}

/// Tests for https://github.com/tafia/quick-xml/issues/474.
///
/// This tests ensures that any combination of payload data is processed
/// as expected.
mod triples {
    use super::*;

    mod start {
        use super::*;

        /// <tag1><tag2>...
        // The same name is intentional
        #[allow(clippy::module_inception)]
        mod start {
            use super::*;

            #[test]
            fn start() {
                let mut de = make_de("<tag1><tag2><tag3>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag1"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag2"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag3"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            /// Not matching end tag will result to error
            #[test]
            fn end() {
                let mut de = make_de("<tag1><tag2></tag2>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag1"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag2"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::End(BytesEnd::new("tag2"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn text() {
                let mut de = make_de("<tag1><tag2> text ");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag1"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag2"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn cdata() {
                let mut de = make_de("<tag1><tag2><![CDATA[ cdata ]]>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag1"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag2"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn eof() {
                let mut de = make_de("<tag1><tag2>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag1"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag2"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }
        }

        /// <tag></tag>...
        mod end {
            use super::*;

            #[test]
            fn start() {
                let mut de = make_de("<tag></tag><tag2>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::End(BytesEnd::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag2"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn end() {
                let mut de = make_de("<tag></tag></tag2>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::End(BytesEnd::new("tag"))
                );
                match de.next() {
                    Err(DeError::InvalidXml(Error::IllFormed(cause))) => {
                        assert_eq!(cause, IllFormedError::UnmatchedEndTag("tag2".into()));
                    }
                    x => panic!(
                        "Expected `Err(InvalidXml(IllFormed(_)))`, but got `{:?}`",
                        x
                    ),
                }
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn text() {
                let mut de = make_de("<tag></tag> text ");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::End(BytesEnd::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn cdata() {
                let mut de = make_de("<tag></tag><![CDATA[ cdata ]]>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::End(BytesEnd::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn eof() {
                let mut de = make_de("<tag></tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::End(BytesEnd::new("tag"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }
        }

        /// <tag> text ...
        mod text {
            use super::*;

            #[test]
            fn start() {
                let mut de = make_de("<tag> text <tag2>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag2"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn end() {
                let mut de = make_de("<tag> text </tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::End(BytesEnd::new("tag"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            // start::text::text has no difference from start::text

            #[test]
            fn cdata() {
                let mut de = make_de("<tag> text <![CDATA[ cdata ]]>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text  cdata ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn eof() {
                let mut de = make_de("<tag> text ");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }
        }

        /// <tag><![CDATA[ cdata ]]>...
        mod cdata {
            use super::*;

            #[test]
            fn start() {
                let mut de = make_de("<tag><![CDATA[ cdata ]]><tag2>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag2"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn end() {
                let mut de = make_de("<tag><![CDATA[ cdata ]]></tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::End(BytesEnd::new("tag"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn text() {
                let mut de = make_de("<tag><![CDATA[ cdata ]]> text ");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata  text ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn cdata() {
                let mut de = make_de("<tag><![CDATA[ cdata ]]><![CDATA[ cdata2 ]]>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata  cdata2 ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn eof() {
                let mut de = make_de("<tag><![CDATA[ cdata ]]>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }
        }
    }

    /// Start from End event will always generate an error
    #[test]
    fn end() {
        let mut de = make_de("</tag>");
        match de.next() {
            Err(DeError::InvalidXml(Error::IllFormed(cause))) => {
                assert_eq!(cause, IllFormedError::UnmatchedEndTag("tag".into()));
            }
            x => panic!(
                "Expected `Err(InvalidXml(IllFormed(_)))`, but got `{:?}`",
                x
            ),
        }
        assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
    }

    mod text {
        use super::*;

        mod start {
            use super::*;

            #[test]
            fn start() {
                let mut de = make_de(" text <tag1><tag2>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag1"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag2"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            /// Not matching end tag will result in error
            #[test]
            fn end() {
                let mut de = make_de(" text <tag></tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::End(BytesEnd::new("tag"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn text() {
                let mut de = make_de(" text <tag> text2 ");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text2 ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn cdata() {
                let mut de = make_de(" text <tag><![CDATA[ cdata ]]>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn eof() {
                let mut de = make_de(" text <tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }
        }

        /// End event without corresponding start event will always generate an error
        #[test]
        fn end() {
            let mut de = make_de(" text </tag>");
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text(" text ".into())
            );
            match de.next() {
                Err(DeError::InvalidXml(Error::IllFormed(cause))) => {
                    assert_eq!(cause, IllFormedError::UnmatchedEndTag("tag".into()));
                }
                x => panic!(
                    "Expected `Err(InvalidXml(IllFormed(_)))`, but got `{:?}`",
                    x
                ),
            }
            assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
        }

        // text::text::something is equivalent to text::something

        mod cdata {
            use super::*;

            #[test]
            fn start() {
                let mut de = make_de(" text <![CDATA[ cdata ]]><tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text  cdata ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn end() {
                let mut de = make_de(" text <![CDATA[ cdata ]]></tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text  cdata ".into())
                );
                match de.next() {
                    Err(DeError::InvalidXml(Error::IllFormed(cause))) => {
                        assert_eq!(cause, IllFormedError::UnmatchedEndTag("tag".into()));
                    }
                    x => panic!(
                        "Expected `Err(InvalidXml(IllFormed(_)))`, but got `{:?}`",
                        x
                    ),
                }
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn text() {
                let mut de = make_de(" text <![CDATA[ cdata ]]> text2 ");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text  cdata  text2 ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn cdata() {
                let mut de = make_de(" text <![CDATA[ cdata ]]><![CDATA[ cdata2 ]]>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text  cdata  cdata2 ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn eof() {
                let mut de = make_de(" text <![CDATA[ cdata ]]>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text  cdata ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }
        }
    }

    mod cdata {
        use super::*;

        mod start {
            use super::*;

            #[test]
            fn start() {
                let mut de = make_de("<![CDATA[ cdata ]]><tag1><tag2>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag1"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag2"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            /// Not matching end tag will result in error
            #[test]
            fn end() {
                let mut de = make_de("<![CDATA[ cdata ]]><tag></tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::End(BytesEnd::new("tag"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn text() {
                let mut de = make_de("<![CDATA[ cdata ]]><tag> text ");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" text ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn cdata() {
                let mut de = make_de("<![CDATA[ cdata ]]><tag><![CDATA[ cdata2 ]]>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata2 ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn eof() {
                let mut de = make_de("<![CDATA[ cdata ]]><tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }
        }

        /// End event without corresponding start event will always generate an error
        #[test]
        fn end() {
            let mut de = make_de("<![CDATA[ cdata ]]></tag>");
            assert_eq!(
                de.next().expect("should be Ok"),
                DeEvent::Text(" cdata ".into())
            );
            match de.next() {
                Err(DeError::InvalidXml(Error::IllFormed(cause))) => {
                    assert_eq!(cause, IllFormedError::UnmatchedEndTag("tag".into()));
                }
                x => panic!(
                    "Expected `Err(InvalidXml(IllFormed(_)))`, but got `{:?}`",
                    x
                ),
            }
            assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
        }

        mod text {
            use super::*;

            #[test]
            fn start() {
                let mut de = make_de("<![CDATA[ cdata ]]> text <tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata  text ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn end() {
                let mut de = make_de("<![CDATA[ cdata ]]> text </tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata  text ".into())
                );
                match de.next() {
                    Err(DeError::InvalidXml(Error::IllFormed(cause))) => {
                        assert_eq!(cause, IllFormedError::UnmatchedEndTag("tag".into()));
                    }
                    x => panic!(
                        "Expected `Err(InvalidXml(IllFormed(_)))`, but got `{:?}`",
                        x
                    ),
                }
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            // cdata::text::text is equivalent to cdata::text

            #[test]
            fn cdata() {
                let mut de = make_de("<![CDATA[ cdata ]]> text <![CDATA[ cdata2 ]]>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata  text  cdata2 ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn eof() {
                let mut de = make_de("<![CDATA[ cdata ]]> text ");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata  text ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }
        }

        // The same name is intentional
        #[allow(clippy::module_inception)]
        mod cdata {
            use super::*;

            #[test]
            fn start() {
                let mut de = make_de("<![CDATA[ cdata ]]><![CDATA[ cdata2 ]]><tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata  cdata2 ".into())
                );
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Start(BytesStart::new("tag"))
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn end() {
                let mut de = make_de("<![CDATA[ cdata ]]><![CDATA[ cdata2 ]]></tag>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata  cdata2 ".into())
                );
                match de.next() {
                    Err(DeError::InvalidXml(Error::IllFormed(cause))) => {
                        assert_eq!(cause, IllFormedError::UnmatchedEndTag("tag".into()));
                    }
                    x => panic!(
                        "Expected `Err(InvalidXml(IllFormed(_)))`, but got `{:?}`",
                        x
                    ),
                }
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn text() {
                let mut de = make_de("<![CDATA[ cdata ]]><![CDATA[ cdata2 ]]> text ");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata  cdata2  text ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn cdata() {
                let mut de = make_de("<![CDATA[ cdata ]]><![CDATA[ cdata2 ]]><![CDATA[ cdata3 ]]>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata  cdata2  cdata3 ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }

            #[test]
            fn eof() {
                let mut de = make_de("<![CDATA[ cdata ]]><![CDATA[ cdata2 ]]>");
                assert_eq!(
                    de.next().expect("should be Ok"),
                    DeEvent::Text(" cdata  cdata2 ".into())
                );
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
                assert_eq!(de.next().expect("should be Ok"), DeEvent::Eof);
            }
        }
    }
}
