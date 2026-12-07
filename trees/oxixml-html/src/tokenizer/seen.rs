//! Noticing that a tag names an attribute it has already named, in time that does not grow
//! with the number of attributes the tag has.
//!
//! [HTML § 13.2.5.33](https://html.spec.whatwg.org/multipage/parsing.html#attribute-name-state)
//! compares the name of each attribute, as the tokenizer leaves the attribute name state, with
//! every attribute already on the token, and drops the new one when its name is taken. Done
//! literally that is a comparison with each earlier attribute, so a tag of `n` attributes costs
//! time in the square of `n`. The comparisons stay as they are for the first
//! [`SMALL_ATTRIBUTE_COUNT`] attributes, which are all almost every tag has; the names after them
//! are found through a table of their hashes, which starts with the first name past them, and
//! takes in the first ones too once the tag has [`INDEX_ALL_AT`] attributes.

use std::collections::HashMap;
use std::hash::{BuildHasher, BuildHasherDefault, Hasher, RandomState};

use super::Tokenizer;

/// The number of attributes of a tag that the name of a new one is compared with one by one; a
/// name after them is also looked up by hash among the names that came after them.
pub(crate) const SMALL_ATTRIBUTE_COUNT: usize = 32;

/// The number of attributes a tag has once the first [`SMALL_ATTRIBUTE_COUNT`] go into the table
/// too, so that each later one costs one lookup: by then comparing names with them one by one
/// has cost much more than hashing them once does.
const INDEX_ALL_AT: usize = 4 * SMALL_ATTRIBUTE_COUNT;

/// The attribute names of the tag under construction after its first
/// [`SMALL_ATTRIBUTE_COUNT`], by hash, once it has more than that many, and those too from
/// [`INDEX_ALL_AT`] on.
///
/// The table maps the hash of a name to where the first attribute whose name has that hash
/// stands on the tag, and a name found there is then compared with that attribute's in full,
/// so a hash shared by two names costs comparisons and never a wrong answer. The hashes are
/// keyed at random, once for each tokenizer, when the first of its tags that needs the table
/// arrives, so that names picked in advance to share a hash cannot be sent to make every lookup
/// land on the same entries; and the names themselves are not copied.
pub(super) struct AttributeIndex {
    /// The keyed hash function the names are hashed with.
    hasher: RandomState,
    /// For the hash of each name the table holds, where the first attribute with that hash
    /// stands.
    first: HashMap<u64, usize, BuildHasherDefault<IdentityHasher>>,
    /// How many of the tag's attributes, from the first, the table accounts for.
    covered: usize,
    /// Whether the table holds the first [`SMALL_ATTRIBUTE_COUNT`] names too.
    whole: bool,
}

/// Shows how many attributes the table covers and nothing of the table itself:
/// its hashes, and the order it holds them in, depend on the key chosen at
/// random, so they would print differently on every run.
impl std::fmt::Debug for AttributeIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AttributeIndex")
            .field("covered", &self.covered)
            .field("whole", &self.whole)
            .finish_non_exhaustive()
    }
}

impl AttributeIndex {
    /// A table accounting for the first [`SMALL_ATTRIBUTE_COUNT`] attributes, by comparing names
    /// with them rather than by holding them.
    fn new() -> Self {
        Self {
            hasher: RandomState::new(),
            first: small_table(),
            covered: SMALL_ATTRIBUTE_COUNT,
            whole: false,
        }
    }

    /// Makes the table account for the first [`SMALL_ATTRIBUTE_COUNT`] attributes of a tag
    /// again, holding no name, and returns the number of slots that cost: those emptied, or
    /// those of the table that takes its place.
    ///
    /// Emptying a table costs time in proportion to its capacity, not to the names it holds,
    /// and its capacity is what the widest of the tags that used it needed: emptied and kept,
    /// the table one tag with many attributes left behind would make every later tag that
    /// needs a table pay for that width again. So a table with room for more than four times
    /// as many names as it holds, and for more than four times [`SMALL_ATTRIBUTE_COUNT`], is
    /// replaced by a small one, which a wider tag grows as far as it needs; any other table is
    /// emptied and kept, which costs no more than four slots for each attribute of the last tag
    /// that used it, since that tag had more than [`SMALL_ATTRIBUTE_COUNT`] attributes and the
    /// table holds at most one name for each.
    fn empty(&mut self) -> usize {
        let slots = if self.first.capacity() > 4 * self.first.len().max(SMALL_ATTRIBUTE_COUNT) {
            self.first = small_table();
            self.first.capacity()
        } else {
            let slots = self.first.capacity();
            self.first.clear();
            slots
        };
        self.covered = SMALL_ATTRIBUTE_COUNT;
        self.whole = false;
        slots
    }

    /// Records the name `name`, of the attribute at `position`, unless one before it has the
    /// same hash.
    fn record(&mut self, name: &str, position: usize) {
        self.first
            .entry(hash_of(&self.hasher, name))
            .and_modify(|first| *first = position.min(*first))
            .or_insert(position);
    }
}

impl Tokenizer<'_> {
    /// Whether the tag under construction already has an attribute named `name`. When it has
    /// not, the caller adds one by that name next, as the last of the tag's attributes.
    ///
    /// The table a tag keeps once it has many attributes is brought up to date here, so that it
    /// accounts for exactly the tag's attributes whenever it is used: a tag that has been started
    /// afresh has few attributes again, which empties the table the one before left, keeping its
    /// storage for the next tag that needs it unless it is far larger than the one before needed
    /// (see [`AttributeIndex::empty`]).
    pub(super) fn attribute_name_taken(&mut self, name: &str) -> bool {
        let attributes = &self.tag.attributes;
        if attributes.len() <= SMALL_ATTRIBUTE_COUNT
            && let Some(index) = &mut self.attribute_index
            && index.covered > SMALL_ATTRIBUTE_COUNT
        {
            let _slots = index.empty();
            #[cfg(test)]
            {
                self.attribute_table_slots += _slots;
            }
        }
        let compared = match &self.attribute_index {
            Some(index) if index.whole => &[][..],
            _ => &attributes[..attributes.len().min(SMALL_ATTRIBUTE_COUNT)],
        };
        let found = compared.iter().any(|attribute| {
            #[cfg(test)]
            {
                self.attribute_name_comparisons += 1;
            }
            attribute.name == name
        });
        if found {
            return true;
        }
        if attributes.len() <= SMALL_ATTRIBUTE_COUNT {
            return false;
        }
        let index = self.attribute_index.get_or_insert_with(AttributeIndex::new);
        if !index.whole && attributes.len() >= INDEX_ALL_AT {
            for (position, attribute) in attributes.iter().take(SMALL_ATTRIBUTE_COUNT).enumerate() {
                index.record(&attribute.name, position);
            }
            index.whole = true;
        }
        while let Some(attribute) = attributes.get(index.covered) {
            index.record(&attribute.name, index.covered);
            index.covered += 1;
        }
        let hash = hash_of(&index.hasher, name);
        let taken = match index.first.get(&hash) {
            None => false,
            Some(&first) => {
                #[cfg(test)]
                {
                    self.attribute_name_comparisons += 1;
                }
                match attributes.get(first) {
                    Some(attribute) if attribute.name == name => true,
                    // Another name has the same hash: look among all of them.
                    _ => attributes.iter().any(|attribute| attribute.name == name),
                }
            }
        };
        if !taken {
            // The caller adds the attribute next, at the end: recorded now, it is not hashed
            // again when the table catches up with it.
            index.first.entry(hash).or_insert(attributes.len());
            index.covered = attributes.len() + 1;
        }
        taken
    }
}

/// The table of a tag that has just passed [`SMALL_ATTRIBUTE_COUNT`] attributes: room for as
/// many names again.
fn small_table() -> HashMap<u64, usize, BuildHasherDefault<IdentityHasher>> {
    HashMap::with_capacity_and_hasher(
        SMALL_ATTRIBUTE_COUNT,
        BuildHasherDefault::<IdentityHasher>::default(),
    )
}

/// A [`Hasher`] that passes on the value it is given, for a table whose keys are already
/// hashes.
#[derive(Default)]
struct IdentityHasher(u64);

impl Hasher for IdentityHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        // The table only ever holds `u64` keys, which arrive through `write_u64`; anything
        // else is folded in rather than relied upon.
        for &byte in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(byte);
        }
    }

    #[inline]
    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }
}

/// The hash of the attribute name `name` under the key of `hasher`.
#[inline]
fn hash_of(hasher: &RandomState, name: &str) -> u64 {
    let mut state = hasher.build_hasher();
    state.write(name.as_bytes());
    state.finish()
}

#[cfg(test)]
mod tests {
    use oxixml_support::pos::TextPosition;

    use super::{INDEX_ALL_AT, SMALL_ATTRIBUTE_COUNT};
    use crate::error::codes;
    use crate::token::Token;
    use crate::tokenizer::Tokenizer;

    /// The attributes of one start tag: name and value, in order.
    type Attributes = Vec<(String, String)>;

    /// The attributes of each start tag in `input`, and the positions of the duplicate-attribute
    /// errors, with the tokenizer's operation counters.
    fn tokenize(input: &str) -> (Vec<Attributes>, Vec<TextPosition>, Tokenizer<'_>) {
        let mut tokenizer = Tokenizer::new(input);
        let mut tags = Vec::new();
        loop {
            match tokenizer.next_token() {
                Token::StartTag(tag) => tags.push(
                    tag.attributes
                        .into_iter()
                        .map(|attribute| (attribute.name, attribute.value))
                        .collect(),
                ),
                Token::Eof => break,
                _ => {}
            }
        }
        let duplicates = tokenizer
            .errors()
            .iter()
            .filter(|error| error.code() == codes::DUPLICATE_ATTRIBUTE)
            .map(|error| error.position())
            .collect();
        (tags, duplicates, tokenizer)
    }

    /// What § 13.2.5.33 makes of a list of attributes: each name once, with its first value,
    /// in the order the names first appear, and one parse error for every later repeat.
    fn first_of_each(attributes: &[(String, String)]) -> (Vec<(String, String)>, usize) {
        let mut kept: Vec<(String, String)> = Vec::new();
        let mut repeats = 0;
        for (name, value) in attributes {
            let name = name.to_ascii_lowercase();
            if kept.iter().any(|(kept_name, _)| *kept_name == name) {
                repeats += 1;
            } else {
                kept.push((name, value.clone()));
            }
        }
        (kept, repeats)
    }

    fn start_tag(attributes: &[(String, String)]) -> String {
        let mut tag = String::from("<p");
        for (name, value) in attributes {
            tag.push(' ');
            tag.push_str(name);
            tag.push_str("=\"");
            tag.push_str(value);
            tag.push('"');
        }
        tag.push('>');
        tag
    }

    #[test]
    fn results_are_the_same_on_both_sides_of_the_threshold() {
        for count in [
            SMALL_ATTRIBUTE_COUNT - 1,
            SMALL_ATTRIBUTE_COUNT,
            SMALL_ATTRIBUTE_COUNT + 1,
            2 * SMALL_ATTRIBUTE_COUNT + 1,
        ] {
            let distinct: Vec<(String, String)> = (0..count)
                .map(|i| (format!("n{i}"), format!("v{i}")))
                .collect();
            // A repeat of the first name placed first, in the middle and last; then repeats of
            // every name, so that each is found again both below and above the threshold.
            let mut cases = Vec::new();
            for at in [1, count / 2, count] {
                let mut attributes = distinct.clone();
                attributes.insert(at, ("n0".to_owned(), "again".to_owned()));
                cases.push(attributes);
            }
            let mut doubled = distinct.clone();
            doubled.extend(
                distinct
                    .iter()
                    .map(|(name, _)| (name.clone(), "again".to_owned())),
            );
            cases.push(doubled);
            let mut last_repeated = distinct.clone();
            if let Some(last) = distinct.last() {
                last_repeated.push((last.0.clone(), "again".to_owned()));
            }
            cases.push(last_repeated);

            for attributes in cases {
                // The same tag twice, then a small one reusing its names: whatever the first
                // tag left behind must not leak into the next.
                let input = format!(
                    "{}{}<p n0=x n1=y n0=z>",
                    start_tag(&attributes),
                    start_tag(&attributes)
                );
                let (tags, duplicates, _) = tokenize(&input);
                let (expected, repeats) = first_of_each(&attributes);
                assert_eq!(tags.len(), 3);
                assert_eq!(tags[0], expected, "{count} attributes");
                assert_eq!(tags[1], expected, "{count} attributes, second tag");
                assert_eq!(
                    tags[2],
                    [
                        ("n0".to_owned(), "x".to_owned()),
                        ("n1".to_owned(), "y".to_owned())
                    ]
                );
                assert_eq!(duplicates.len(), 2 * repeats + 1, "{count} attributes");
            }
        }
    }

    #[test]
    fn duplicates_that_differ_only_in_ascii_case_are_found_on_both_sides_of_the_threshold() {
        for count in [SMALL_ATTRIBUTE_COUNT - 1, SMALL_ATTRIBUTE_COUNT + 1, 100] {
            let mut attributes: Vec<(String, String)> = Vec::new();
            for i in 0..count {
                attributes.push((format!("Name{i}"), format!("first{i}")));
            }
            for i in 0..count {
                attributes.push((format!("nAME{i}"), format!("second{i}")));
            }
            // Only ASCII letters are folded: these two stay apart.
            attributes.push(("\u{c9}".to_owned(), "upper".to_owned()));
            attributes.push(("\u{e9}".to_owned(), "lower".to_owned()));
            let (tags, duplicates, _) = tokenize(&start_tag(&attributes));
            let (expected, repeats) = first_of_each(&attributes);
            assert_eq!(repeats, count);
            assert_eq!(tags, [expected]);
            assert_eq!(duplicates.len(), count);
        }
    }

    /// The position of `offset` in `input`, worked out from scratch: what every error's line and
    /// column must agree with.
    fn naive_position(input: &str, offset: u64) -> (u64, u64) {
        let normalised = input.replace("\r\n", "\n").replace('\r', "\n");
        let before = normalised
            .get(..usize::try_from(offset).unwrap_or(0))
            .unwrap_or("");
        let line = before.matches('\n').count() as u64;
        let column = before.rsplit('\n').next().unwrap_or("").chars().count() as u64;
        (line, column)
    }

    #[test]
    fn error_positions_of_many_duplicates_on_one_line_and_across_lines() {
        let repeats = 3 * SMALL_ATTRIBUTE_COUNT;
        let inputs = [
            format!("<p{}>", " a=1".repeat(repeats)),
            format!("<p{}>", "\n a=1".repeat(repeats)),
            format!("<p{}>", "\r\n \u{e9}=\u{1f600} b=2".repeat(repeats)),
            format!(
                "x\u{e9}\n<p{}>\n<p{}>",
                " a=1 A=2".repeat(repeats),
                "\t\u{e9}=1".repeat(repeats)
            ),
        ];
        for input in &inputs {
            let (_, duplicates, _) = tokenize(input);
            assert!(duplicates.len() >= repeats - 1, "{input:?}");
            for pair in duplicates.windows(2) {
                assert!(pair[0].offset < pair[1].offset, "{input:?}");
            }
            for position in &duplicates {
                assert_eq!(
                    (position.line, position.column),
                    naive_position(input, position.offset),
                    "{input:?}"
                );
            }
        }
        // Each repeat is noticed when the name after it starts, here or on the next line.
        let (_, duplicates, _) = tokenize("<p a=1 a=2 a=3\na=4 b>");
        let found: Vec<(u64, u64, u64)> = duplicates
            .iter()
            .map(|position| (position.line, position.column, position.offset))
            .collect();
        assert_eq!(found, [(0, 12, 12), (1, 1, 16), (1, 5, 20)]);
    }

    #[test]
    fn a_wide_tag_costs_a_bounded_number_of_name_comparisons() {
        let count = 20_000;
        let attributes: Vec<(String, String)> = (0..count)
            .map(|i| (format!("n{i}"), String::new()))
            .collect();
        let input = start_tag(&attributes);
        let (tags, duplicates, tokenizer) = tokenize(&input);
        assert_eq!(tags[0].len(), count);
        assert!(duplicates.is_empty());
        // Comparing each name with every earlier one would take some 200 million comparisons.
        let bound = INDEX_ALL_AT * SMALL_ATTRIBUTE_COUNT + 2 * count;
        assert!(
            tokenizer.attribute_name_comparisons <= bound,
            "{} comparisons for {count} attributes (bound {bound})",
            tokenizer.attribute_name_comparisons
        );
    }

    /// A tag just past the attributes compared one by one keeps one name in its table, not all
    /// of them; one with many keeps all of them; and a tag after a wide one starts afresh.
    #[test]
    fn the_table_starts_with_the_first_name_past_the_compared_ones() {
        let table_after = |input: &str| {
            let mut tokenizer = Tokenizer::new(input);
            while !matches!(tokenizer.next_token(), Token::Eof) {}
            tokenizer
                .attribute_index
                .as_ref()
                .map(|index| (index.first.len(), index.covered, index.whole))
        };
        let tag = |count: usize| {
            let attributes: Vec<(String, String)> = (0..count)
                .map(|i| (format!("n{i}"), String::new()))
                .collect();
            start_tag(&attributes)
        };
        assert_eq!(table_after(&tag(SMALL_ATTRIBUTE_COUNT + 1)), None);
        // The names the table holds: the one before the name looked up, and that name, which
        // the tag then took.
        assert_eq!(
            table_after(&tag(SMALL_ATTRIBUTE_COUNT + 2)),
            Some((2, SMALL_ATTRIBUTE_COUNT + 2, false))
        );
        assert_eq!(
            table_after(&tag(INDEX_ALL_AT + 1)),
            Some((INDEX_ALL_AT + 1, INDEX_ALL_AT + 1, true))
        );
        let after = format!("{}<p a b a>", tag(INDEX_ALL_AT + 1));
        assert_eq!(table_after(&after), Some((0, SMALL_ATTRIBUTE_COUNT, false)));
    }

    /// One tag with many attributes leaves a large table behind; the narrower tags after it
    /// that need a table must not pay for its size again each time, whether they are end tags,
    /// whose attributes are dropped, or start tags.
    #[test]
    fn tags_after_a_wide_one_do_not_pay_for_the_table_it_left() {
        let count = 20_000;
        let wide: String = (0..count).map(|i| format!(" n{i}=v")).collect();
        let narrow: String = (0..SMALL_ATTRIBUTE_COUNT + 2)
            .map(|i| format!(" n{i}=v"))
            .collect();
        let end = format!("</x{narrow}>");
        let start = format!("<i{narrow} n0=again>");
        for (later, tags_kept, repeats) in [(end, 1, 0), (start, 1 + count / 4, count / 4)] {
            let input = format!("<p{wide}>{}", later.repeat(count / 4));
            let (tags, duplicates, tokenizer) = tokenize(&input);
            assert_eq!(tags.len(), tags_kept);
            assert_eq!(tags[0].len(), count);
            assert!(
                tags[1..]
                    .iter()
                    .all(|tag| tag.len() == SMALL_ATTRIBUTE_COUNT + 2)
            );
            assert_eq!(duplicates.len(), repeats);
            // Emptying the table of the first tag again before each of the later ones would
            // cost some 140 million slots.
            let bound = input.len();
            assert!(
                tokenizer.attribute_table_slots <= bound,
                "{} slots emptied or allocated for {} bytes of input (bound {bound})",
                tokenizer.attribute_table_slots,
                input.len()
            );
        }
    }

    #[test]
    fn many_errors_on_one_line_cost_about_one_reading_of_the_line() {
        let input = format!("<p{}>", " a=1".repeat(20_000));
        let (_, duplicates, tokenizer) = tokenize(&input);
        assert_eq!(duplicates.len(), 19_999);
        // Counting each column from the start of the line would read some 800 million bytes.
        let bound = 2 * input.len();
        assert!(
            tokenizer.column_bytes_counted <= bound,
            "{} bytes read for columns on a {}-byte line (bound {bound})",
            tokenizer.column_bytes_counted,
            input.len()
        );
    }
}
