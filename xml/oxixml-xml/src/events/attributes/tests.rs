use super::*;

/// Collects an XML-mode attribute iteration into owned key/value pairs.
#[allow(clippy::type_complexity)]
fn collect_xml(buf: &str, pos: usize) -> Vec<Result<(Vec<u8>, Vec<u8>), AttrError>> {
    Attributes::new(buf, pos)
        .map(|r| r.map(|a| (a.key.as_ref().to_vec(), a.value.to_vec())))
        .collect()
}

#[test]
fn single_and_double_quoted() {
    assert_eq!(
        collect_xml("e a='1' b=\"2\"", 1),
        vec![
            Ok((b"a".to_vec(), b"1".to_vec())),
            Ok((b"b".to_vec(), b"2".to_vec())),
        ]
    );
}

#[test]
fn whitespace_around_eq() {
    assert_eq!(
        collect_xml("e   a   =   'v'   b='w'", 1),
        vec![
            Ok((b"a".to_vec(), b"v".to_vec())),
            Ok((b"b".to_vec(), b"w".to_vec())),
        ]
    );
}

#[test]
fn empty_value() {
    assert_eq!(
        collect_xml("e a=''", 1),
        vec![Ok((b"a".to_vec(), b"".to_vec()))]
    );
}

#[test]
fn value_may_contain_other_quote() {
    assert_eq!(
        collect_xml("e a=\"it's\" b='say \"hi\"'", 1),
        vec![
            Ok((b"a".to_vec(), b"it's".to_vec())),
            Ok((b"b".to_vec(), b"say \"hi\"".to_vec())),
        ]
    );
}

#[test]
fn key_only_is_error_in_xml() {
    let mut iter = Attributes::new("e novalue", 1);
    assert_eq!(iter.next(), Some(Err(AttrError::ExpectedEq(9))));
    assert_eq!(iter.next(), None);
}

#[test]
fn unquoted_value_is_error_in_xml() {
    let mut iter = Attributes::new("e a=b c='d'", 1);
    assert_eq!(iter.next(), Some(Err(AttrError::UnquotedValue(4))));
    // Recovery skips the bad value and continues.
    assert_eq!(
        iter.next(),
        Some(Ok(Attribute::from(("c".as_bytes(), "d".as_bytes()))))
    );
}

#[test]
fn missing_closing_quote() {
    let mut iter = Attributes::new("e a='unterminated", 1);
    assert_eq!(iter.next(), Some(Err(AttrError::ExpectedQuote(17, b'\''))));
    assert_eq!(iter.next(), None);
}

#[test]
fn missing_value_after_eq() {
    let mut iter = Attributes::new("e a=", 1);
    assert_eq!(iter.next(), Some(Err(AttrError::ExpectedValue(4))));
}

#[test]
fn duplicate_detection_on_by_default() {
    let mut iter = Attributes::new("e a='1' a='2'", 1);
    assert_eq!(
        iter.next(),
        Some(Ok(Attribute::from(("a".as_bytes(), "1".as_bytes()))))
    );
    // Position of second `a` key is 8, previous at 2.
    assert_eq!(iter.next(), Some(Err(AttrError::Duplicated(8, 2))));
}

#[test]
fn duplicate_detection_can_be_disabled() {
    let mut iter = Attributes::new("e a='1' a='2'", 1);
    iter.with_checks(false);
    assert_eq!(
        iter.next(),
        Some(Ok(Attribute::from(("a".as_bytes(), "1".as_bytes()))))
    );
    assert_eq!(
        iter.next(),
        Some(Ok(Attribute::from(("a".as_bytes(), "2".as_bytes()))))
    );
}

#[test]
fn duplicate_detection_past_hash_threshold() {
    // Build a tag with more than SMALL_ATTRIBUTE_COUNT unique attributes, then a
    // duplicate; the hashed path must still catch it.
    let mut tag = String::from("e");
    for i in 0..40 {
        tag.push_str(&format!(" a{}='v'", i));
    }
    tag.push_str(" a0='dup'");
    let last = Attributes::new(&tag, 1).last().expect("at least one item");
    assert!(matches!(last, Err(AttrError::Duplicated(_, _))));
}

/// A tag `e n0='v' n1='v' …` holding `names` in order, with where each name starts in it.
fn tag_of(names: &[String]) -> (String, Vec<usize>) {
    let mut tag = String::from("e");
    let mut starts = Vec::new();
    for name in names {
        tag.push(' ');
        starts.push(tag.len());
        tag.push_str(name);
        tag.push_str("='v'");
    }
    (tag, starts)
}

/// What iterating the attributes of the tag holding `names` yields, the iteration going on past
/// every error: each name, or the error for a name given earlier in the tag, with where the two
/// occurrences start.
type Outcome = Result<Vec<u8>, AttrError>;

/// [`Outcome`]s worked out by comparing each name with every earlier one that was not itself
/// reported as given twice, which is what the check must report however many names there are.
fn expected_outcomes(names: &[String], starts: &[usize]) -> Vec<Outcome> {
    let mut kept: Vec<(&str, usize)> = Vec::new();
    names
        .iter()
        .zip(starts)
        .map(
            |(name, &start)| match kept.iter().find(|(seen, _)| seen == name) {
                Some(&(_, earlier)) => Err(AttrError::Duplicated(start, earlier)),
                None => {
                    kept.push((name, start));
                    Ok(name.as_bytes().to_vec())
                }
            },
        )
        .collect()
}

fn outcomes(tag: &str) -> Vec<Outcome> {
    Attributes::new(tag, 1)
        .map(|result| result.map(|attribute| attribute.key.as_ref().to_vec()))
        .collect()
}

/// A name given twice is reported alike whether the check compares it with each earlier name
/// or looks it up by hash: for tags on either side of the number of names at which the check
/// changes over, with the repeated name early, in the middle and last, and repeating the first,
/// a middle or the latest name before it.
#[test]
fn a_repeated_name_is_reported_alike_on_both_sides_of_the_change_to_hashing() {
    for count in [
        SMALL_ATTRIBUTE_COUNT - 1,
        SMALL_ATTRIBUTE_COUNT,
        SMALL_ATTRIBUTE_COUNT + 1,
        SMALL_ATTRIBUTE_COUNT + 2,
        2 * SMALL_ATTRIBUTE_COUNT + 1,
    ] {
        let unique: Vec<String> = (0..count).map(|i| format!("a{i}")).collect();
        for at in [1, count / 2, count - 1, count] {
            for of in [0, at / 2, at - 1] {
                let mut names = unique.clone();
                names.insert(at, unique[of].clone());
                let (tag, starts) = tag_of(&names);
                assert_eq!(
                    outcomes(&tag),
                    expected_outcomes(&names, &starts),
                    "{count} names, the name at {of} repeated at {at}"
                );
            }
        }
    }
}

/// Past the change to hashing, a tag may give the same name many times over and the iteration
/// goes on: each repeat is reported against the first occurrence of its name.
#[test]
fn every_repeat_of_a_name_is_reported_against_its_first_occurrence() {
    let mut names: Vec<String> = (0..3 * SMALL_ATTRIBUTE_COUNT)
        .map(|i| format!("a{i}"))
        .collect();
    for round in 0..3 {
        for i in (0..names.len()).step_by(7) {
            names.push(format!("a{}", (i + round) % (3 * SMALL_ATTRIBUTE_COUNT)));
        }
    }
    let (tag, starts) = tag_of(&names);
    assert_eq!(outcomes(&tag), expected_outcomes(&names, &starts));
}

/// Once a tag has more names than are compared one by one, every name is in the index at its
/// first occurrence, and the index hashes names under a key of its own rather than a key known
/// in advance: two tags with the same names hash them differently, so names cannot be chosen to
/// share a slot of the table.
#[test]
fn many_names_are_indexed_under_a_key_chosen_at_random() {
    let names: Vec<String> = (0..2 * SMALL_ATTRIBUTE_COUNT)
        .map(|i| format!("a{i}"))
        .collect();
    let (tag, _) = tag_of(&names);
    let slice = tag.as_bytes();
    let index_of = || {
        let mut state = IterState::new(1, false);
        while let Some(result) = state.next(slice) {
            assert!(result.is_ok(), "a name was taken for a repeat");
        }
        (state.keys.clone(), state.key_index.clone())
    };
    let (keys, first) = index_of();
    let (_, second) = index_of();
    let (Some(first), Some(second)) = (first, second) else {
        panic!("a tag with {} names has no index", names.len());
    };
    assert_eq!(first.first.len(), names.len());
    for (position, range) in keys.iter().enumerate() {
        let hash = hash_of(&first.hasher, &slice[range.clone()]);
        assert_eq!(first.first.get(&hash), Some(&position));
    }
    let differently = keys.iter().any(|range| {
        hash_of(&first.hasher, &slice[range.clone()])
            != hash_of(&second.hasher, &slice[range.clone()])
    });
    assert!(
        differently,
        "two tags hashed their names under the same key"
    );
}

#[test]
fn html_mode_unquoted_and_empty() {
    let mut iter = Attributes::html("e a=b flag c = 'd'", 1);
    assert_eq!(
        iter.next(),
        Some(Ok(Attribute::from(("a".as_bytes(), "b".as_bytes()))))
    );
    assert_eq!(
        iter.next(),
        Some(Ok(Attribute {
            key: QName(b"flag"),
            value: Cow::Borrowed(b""),
        }))
    );
    assert_eq!(
        iter.next(),
        Some(Ok(Attribute::from(("c".as_bytes(), "d".as_bytes()))))
    );
    assert_eq!(iter.next(), None);
}

#[test]
fn attr_span_accessors() {
    let attr: Attr<&[u8]> = Attr::DoubleQ(b"k".as_ref(), b"v".as_ref());
    assert_eq!(attr.key(), QName(b"k"));
    assert_eq!(attr.value(), b"v");
    let empty: Attr<&[u8]> = Attr::Empty(b"k".as_ref());
    assert_eq!(empty.value(), b"");
    // `Attr<u8>` has no `Debug` (bound requires `AsRef<[u8]>`), so compare with `==`.
    let mapped = Attr::SingleQ(1u8, 2u8).map(|x| x + 10);
    assert!(mapped == Attr::SingleQ(11, 12));
    let tuple: (u8, Option<u8>) = Attr::Empty(7u8).into();
    assert_eq!(tuple, (7, None));
}

#[test]
fn normalized_value_unescapes_and_normalizes() -> XmlResult<()> {
    let attr = Attribute {
        key: QName(b"k"),
        value: Cow::Borrowed(b"a &amp; b\tc"),
    };
    assert_eq!(attr.normalized_value(XmlVersion::Implicit1_0)?, "a & b c");
    Ok(())
}

#[test]
fn decoded_and_normalized_value() -> XmlResult<()> {
    let attr = Attribute {
        key: QName(b"k"),
        value: Cow::Borrowed(b"x&lt;y"),
    };
    assert_eq!(
        attr.decoded_and_normalized_value(XmlVersion::Implicit1_0, Decoder::utf8())?,
        "x<y"
    );
    Ok(())
}

#[test]
fn as_bool_values() {
    assert_eq!(Attribute::from(("k", "true")).as_bool(), Some(true));
    assert_eq!(Attribute::from(("k", "0")).as_bool(), Some(false));
    assert_eq!(Attribute::from(("k", "maybe")).as_bool(), None);
}

#[test]
fn from_bytes_does_not_escape() {
    let attr = Attribute::from(("k".as_bytes(), "a & b".as_bytes()));
    assert_eq!(attr.value.as_ref(), b"a & b");
    // From (&str, &str) escapes the value.
    let attr = Attribute::from(("k", "a & b"));
    assert_eq!(attr.value.as_ref(), b"a &amp; b");
}
