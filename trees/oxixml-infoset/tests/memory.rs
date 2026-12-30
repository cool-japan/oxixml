//! The count of what values hold, and the limit on it.

use oxixml_infoset::memory::{self, Held, List, MemoryLimit, TextBuffer};
use oxixml_infoset::{
    AtomicValue, BigInteger, DuplicateKeys, ErrorCode, ExpandedName, Item, ParseOptions,
    QNameValue, Sequence, Tree, TreeBuilder, XdmArray, XdmError, XdmMap,
};

const LIMIT: u64 = 1_000_000;

fn numbers(count: i64) -> Sequence {
    (0..count)
        .map(|number| Item::Atomic(AtomicValue::integer(number)))
        .collect()
}

/// Whatever is made and dropped, in whatever way, counts for nothing afterwards.
#[test]
fn what_is_dropped_no_longer_counts() -> Result<(), XdmError> {
    let _limit = MemoryLimit::declare(100_000_000);
    let before = memory::available();
    let steps: &[fn() -> Result<(), XdmError>] = &[
        || {
            let text = AtomicValue::string("x".repeat(1000));
            let copies = vec![text.clone(); 100];
            drop(text);
            assert_eq!(copies.len(), 100);
            Ok(())
        },
        || {
            let mut sequence = numbers(1000);
            sequence.append(numbers(10));
            sequence.try_append(sequence.clone())?;
            let mut items = sequence.into_iter();
            items.next();
            items.next_back();
            drop(items);
            drop(numbers(100).into_items());
            numbers(100).atomize().map(drop)
        },
        || {
            let array = XdmArray::from_members((0..100).map(numbers));
            let more = array.clone().append(numbers(3));
            let put = more.clone().put(1, Sequence::empty())?;
            let less = put.clone().remove(2)?;
            let joined = XdmArray::join([array.clone(), more, put, less.reverse()]);
            assert_eq!(joined.len(), 402);
            drop(joined.flatten());
            drop(joined.clone().into_members());
            drop(joined.into_members());
            Ok(())
        },
        || {
            let mut map = XdmMap::new();
            for number in 0..1000 {
                map.insert(AtomicValue::integer(number), numbers(number % 5));
            }
            let mut other = map.clone();
            for number in 0..990 {
                other.remove(&AtomicValue::integer(number));
            }
            let merged = XdmMap::merge([map, other], DuplicateKeys::Combine)?;
            assert_eq!(merged.len(), 1000);
            drop(merged.into_entries());
            Ok(())
        },
        || {
            let name = QNameValue::new(Some("p"), Some("urn:x"), "local");
            drop(ExpandedName::from(name.clone()));
            drop(ExpandedName::from(name));
            let number = BigInteger::from_i128(i128::MAX);
            let number = number.checked_mul(&number.clone()).map(|n| n.neg());
            drop(AtomicValue::from_big_integer(number.or_zero()));
            drop(AtomicValue::hex_binary(vec![0; 5000]).clone());
            Ok(())
        },
        || {
            let options = ParseOptions::default().counted(true);
            let tree = Tree::parse_str_with("<a b='c'><d/>text<!--e--><?f g?></a>", options)?;
            drop(tree.clone());
            let mut builder = TreeBuilder::new().counted();
            builder.start_element(ExpandedName::new(Some("urn:x"), "a"))?;
            // It is given up in the middle.
            builder.text("x".repeat(100))?;
            Ok(())
        },
        || {
            let mut held = Held::new(10);
            held.add(20);
            drop(held.clone());
            held.absorb(Held::new(5));
            assert_eq!(held, Held::new(35));
            let mut list = List::from(vec![1_u8; 100]);
            list.make_room(1000)?;
            list.append(List::from(vec![2; 5]));
            assert_eq!(list.take().len(), 105);
            Ok(())
        },
    ];
    for (index, step) in steps.iter().enumerate() {
        step()?;
        assert_eq!(memory::available(), before, "step {index}");
    }
    Ok(())
}

trait OrZero {
    fn or_zero(self) -> BigInteger;
}

impl OrZero for Option<BigInteger> {
    fn or_zero(self) -> BigInteger {
        self.unwrap_or_else(BigInteger::zero)
    }
}

/// The copies of a long string are one, and those of other values are not free.
#[test]
fn what_is_shared_counts_once() {
    let _limit = MemoryLimit::declare(LIMIT);
    let before = memory::available();
    let text = AtomicValue::string("x".repeat(1000));
    let once = before - memory::available();
    assert!((1000..1100).contains(&once), "{once}");
    let _copies: [AtomicValue; 3] = std::array::from_fn(|_| text.clone());
    assert_eq!(before - memory::available(), once);
    let _numbers = numbers(100);
    let sequence = before - memory::available() - once;
    assert!(sequence >= 100 * size_of::<Item>(), "{sequence}");
}

/// A limit that was exceeded stays exceeded, so that catching the error is no way around it.
#[test]
fn an_exceeded_limit_stays_exceeded_until_its_end() {
    let kept = AtomicValue::string("x".repeat(5_000_000));
    {
        let _limit = MemoryLimit::declare(LIMIT);
        assert!(memory::check().is_ok(), "what was there before is no part");
        assert_eq!(memory::exceeded(), None);
        let error = memory::reserve(2_000_000).expect_err("over the limit");
        assert_eq!(error.code(), ErrorCode::Xpdy0130);
        assert_eq!(memory::exceeded(), Some(LIMIT));
        assert!(memory::check().is_err());
        assert_eq!(memory::available(), 0);
    }
    assert_eq!(memory::exceeded(), None);
    assert!(memory::reserve(usize::MAX).is_ok(), "there is no limit now");
    drop(kept);
}

#[test]
fn a_limit_within_another_one_can_only_lower_it() {
    let _outer = MemoryLimit::declare(LIMIT);
    {
        let _inner = MemoryLimit::declare(10);
        assert!(memory::reserve(11).is_err());
        assert_eq!(memory::exceeded(), Some(10));
    }
    assert!(memory::check().is_ok(), "only the inner one was exceeded");
    {
        let _inner = MemoryLimit::declare(LIMIT * 10);
        assert!(memory::reserve(2_000_000).is_err());
        assert_eq!(memory::exceeded(), Some(LIMIT));
    }
    assert!(memory::check().is_err(), "it was the outer one");
}

#[test]
fn a_text_in_the_making_fails_before_it_is_too_long() -> Result<(), XdmError> {
    let _limit = MemoryLimit::declare(1000);
    let mut text = TextBuffer::new();
    text.push_str(&"x".repeat(900))?;
    text.push('y')?;
    assert!(text.push_str(&"x".repeat(100)).is_err());
    assert_eq!(text.len(), 901);
    Ok(())
}

/// Every node has a base URI and every element all bindings that are in scope, so a document can
/// take a thousand times what its text does.
#[test]
fn a_tree_that_counts_is_stopped_while_it_is_made() {
    let levels = 3000;
    let nested = format!(
        "{}{}",
        "<a xml:base='xxxxxxxxxx/'>".repeat(levels),
        "</a>".repeat(levels)
    );
    let bindings: String = (0..100).map(|n| format!(" xmlns:p{n}='u'")).collect();
    let wide = format!("<a{bindings}>{}</a>", "<e/>".repeat(3000));
    for text in [nested, wide] {
        let parse = |counted| {
            let options = ParseOptions::default()
                .document_uri("http://example.com/")
                .counted(counted);
            Tree::parse_str_with(&text, options)
        };
        let _limit = MemoryLimit::declare(20_000_000);
        assert!(parse(false).is_ok(), "the host decides about its documents");
        let error = parse(true).expect_err("it takes more");
        assert_eq!(error.code(), ErrorCode::Xpdy0130);
    }
}

/// A sequence takes this for each of its items, which are moved about a lot.
#[test]
fn an_item_is_small() {
    assert!(size_of::<Item>() <= 64, "{}", size_of::<Item>());
    assert!(
        size_of::<AtomicValue>() <= 64,
        "{}",
        size_of::<AtomicValue>()
    );
}
