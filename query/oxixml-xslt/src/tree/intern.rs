//! What the nodes of a result tree share: names, namespaces, base URIs.
//!
//! A result tree repeats itself. Every `fo:block` has the same name, and almost every element has
//! the namespaces of its parent and the base URI of the instruction that built the tree. A node
//! therefore holds the number of an entry in one of the tables here, and the tree one copy of
//! each entry.

use oxixml_infoset::ExpandedName;
use oxixml_qname::XML_NAMESPACE;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, RandomState};

/// The number of an entry, or [`NONE`].
pub(super) type Id = u32;

/// No entry: no name, no prefix, no namespace, no base URI.
pub(super) const NONE: Id = 0;
/// The zero-length string, which is what an undeclared default namespace is bound to.
pub(super) const EMPTY: Id = 1;
/// The prefix `xml`.
pub(super) const XML_PREFIX: Id = 2;
/// The namespace `xml` is bound to.
pub(super) const XML_URI: Id = 3;
/// How many numbers of a [`Strings`] table the entries above take.
const RESERVED: usize = 4;

/// How many entries are compared one by one before a table is given an index.
///
/// Most trees are small — the content of a variable — and are faster without one.
const LINEAR: usize = 8;

/// Finds the entries of a table by a hash of their content.
#[derive(Debug, Clone, Default)]
struct Index {
    state: RandomState,
    /// The entry added last for each hash.
    last: HashMap<u64, usize>,
    /// For each entry, one more than the position of the entry before it with the same hash.
    before: Vec<usize>,
}

impl Index {
    fn find(&self, hash: u64, is_it: impl Fn(usize) -> bool) -> Option<usize> {
        let mut candidate = self.last.get(&hash).copied();
        while let Some(position) = candidate {
            if is_it(position) {
                return Some(position);
            }
            candidate = self.before.get(position).and_then(|at| at.checked_sub(1));
        }
        None
    }

    fn add(&mut self, hash: u64) {
        let position = self.before.len();
        let before = self.last.insert(hash, position);
        self.before.push(before.map_or(0, |before| before + 1));
    }
}

/// An entry of a [`Pool`].
trait Entry {
    /// What an entry is looked up by.
    type Key<'a>: Hash + Copy;

    fn is(&self, key: Self::Key<'_>) -> bool;

    /// The bytes its content takes.
    fn size(&self) -> usize;

    /// Adds the entry to `index`, under the hash of its key.
    fn add_to(&self, index: &mut Index);
}

/// A table whose entries are all different.
#[derive(Debug, Clone)]
struct Pool<T> {
    entries: Vec<T>,
    /// The bytes the content of the entries takes.
    size: usize,
    index: Option<Index>,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            size: 0,
            index: None,
        }
    }
}

impl<T: Entry> Pool<T> {
    /// The position of the entry for `key`, which `make` makes if there is none.
    fn intern(&mut self, key: T::Key<'_>, make: impl FnOnce() -> T) -> usize {
        let found = match &self.index {
            None => self.entries.iter().position(|entry| entry.is(key)),
            Some(index) => index.find(index.state.hash_one(key), |position| {
                self.entries
                    .get(position)
                    .is_some_and(|entry| entry.is(key))
            }),
        };
        if let Some(position) = found {
            return position;
        }
        let entry = make();
        self.size = self.size.saturating_add(entry.size());
        if let Some(index) = &mut self.index {
            entry.add_to(index);
        }
        self.entries.push(entry);
        if self.index.is_none() && self.entries.len() > LINEAR {
            let mut index = Index::default();
            for entry in &self.entries {
                entry.add_to(&mut index);
            }
            self.index = Some(index);
        }
        self.entries.len() - 1
    }

    fn into_entries(self) -> Vec<T> {
        let mut entries = self.entries;
        entries.shrink_to_fit();
        entries
    }
}

/// `position` of an entry as an [`Id`] past the first `reserved` ones.
///
/// A table has at most a few entries for each node, and the number of nodes is bounded far below
/// what an [`Id`] holds, so the conversion does not fail.
fn id(position: usize, reserved: usize) -> Id {
    Id::try_from(position + reserved).unwrap_or(Id::MAX)
}

impl Entry for Box<str> {
    type Key<'a> = &'a str;

    fn is(&self, key: &str) -> bool {
        &**self == key
    }

    fn size(&self) -> usize {
        self.len()
    }

    fn add_to(&self, index: &mut Index) {
        let hash = index.state.hash_one(&**self);
        index.add(hash);
    }
}

/// Prefixes, namespaces and base URIs.
#[derive(Debug, Clone, Default)]
pub(super) struct Strings {
    pool: Pool<Box<str>>,
}

impl Strings {
    /// The bytes that the content of the table takes.
    pub(super) fn size(&self) -> usize {
        self.pool.size
    }

    pub(super) fn intern(&mut self, text: &str) -> Id {
        match text {
            "" => EMPTY,
            "xml" => XML_PREFIX,
            XML_NAMESPACE => XML_URI,
            _ => id(self.pool.intern(text, || text.into()), RESERVED),
        }
    }

    /// The number of `prefix`, which is [`NONE`] for a zero-length one too.
    pub(super) fn intern_prefix(&mut self, prefix: Option<&str>) -> Id {
        match prefix {
            None | Some("") => NONE,
            Some(prefix) => self.intern(prefix),
        }
    }

    pub(super) fn finish(self) -> StringTable {
        StringTable(self.pool.into_entries())
    }

    pub(super) fn get(&self, id: Id) -> Option<&str> {
        string(&self.pool.entries, id)
    }
}

fn string(entries: &[Box<str>], id: Id) -> Option<&str> {
    match id {
        NONE => None,
        EMPTY => Some(""),
        XML_PREFIX => Some("xml"),
        XML_URI => Some(XML_NAMESPACE),
        _ => {
            let position = usize::try_from(id).ok()?.checked_sub(RESERVED)?;
            entries.get(position).map(|text| &**text)
        }
    }
}

/// A finished [`Strings`] table.
#[derive(Debug)]
pub(super) struct StringTable(Vec<Box<str>>);

impl StringTable {
    pub(super) fn get(&self, id: Id) -> Option<&str> {
        string(&self.0, id)
    }
}

/// The name of an element, an attribute or a processing instruction.
#[derive(Debug, Clone)]
pub(super) struct Name {
    /// The name, with the prefix it was written with.
    pub(super) name: ExpandedName,
    /// The numbers of its namespace and of that prefix.
    pub(super) namespace: Id,
    pub(super) written: Id,
    /// The number of the prefix the serializer should use, when the stylesheet asked for a
    /// particular one.
    pub(super) hint: Id,
}

impl Entry for Name {
    /// The namespace, the local name, the prefix it was written with and the one asked for.
    type Key<'a> = (Option<&'a str>, &'a str, Id, Id);

    fn is(&self, (namespace, local, written, hint): Self::Key<'_>) -> bool {
        self.hint == hint
            && self.written == written
            && self.name.local_name() == local
            && self.name.namespace() == namespace
    }

    fn size(&self) -> usize {
        self.name.local_name().len()
    }

    fn add_to(&self, index: &mut Index) {
        let key: Self::Key<'_> = (
            self.name.namespace(),
            self.name.local_name(),
            self.written,
            self.hint,
        );
        let hash = index.state.hash_one(key);
        index.add(hash);
    }
}

/// The names in a tree.
#[derive(Debug, Clone, Default)]
pub(super) struct Names {
    pool: Pool<Name>,
}

impl Names {
    /// The bytes that the content of the table takes.
    pub(super) fn size(&self) -> usize {
        self.pool.size
    }

    /// The number of `name` with the prefix `hint` asked for.
    pub(super) fn intern(
        &mut self,
        strings: &mut Strings,
        name: ExpandedName,
        hint: Option<&str>,
    ) -> Id {
        let written = strings.intern_prefix(name.prefix());
        let hint = strings.intern_prefix(hint);
        let namespace = name
            .namespace()
            .map_or(NONE, |namespace| strings.intern(namespace));
        let found = self
            .pool
            .entries
            .last()
            .is_some_and(|last| last.is((name.namespace(), name.local_name(), written, hint)));
        if found {
            return id(self.pool.entries.len() - 1, 1);
        }
        let copy = name.clone();
        let key = (copy.namespace(), copy.local_name(), written, hint);
        id(
            self.pool.intern(key, || Name {
                name,
                namespace,
                written,
                hint,
            }),
            1,
        )
    }

    /// The number of the name `of` when it is written with the prefix `prefix` and asks for it.
    pub(super) fn with_prefix(&mut self, strings: &Strings, of: Id, prefix: Id) -> Id {
        let Some(entry) = self.get(of) else {
            return of;
        };
        if entry.written == prefix && entry.hint == prefix {
            return of;
        }
        let entry = entry.clone();
        let key = (
            entry.name.namespace(),
            entry.name.local_name(),
            prefix,
            prefix,
        );
        id(
            self.pool.intern(key, || {
                let plain = ExpandedName::new(entry.name.namespace(), entry.name.local_name());
                Name {
                    name: match strings.get(prefix) {
                        Some(prefix) => plain.with_prefix(prefix),
                        None => plain,
                    },
                    namespace: entry.namespace,
                    written: prefix,
                    hint: prefix,
                }
            }),
            1,
        )
    }

    pub(super) fn get(&self, id: Id) -> Option<&Name> {
        name(&self.pool.entries, id)
    }

    pub(super) fn finish(self) -> NameTable {
        NameTable(self.pool.into_entries())
    }
}

fn name(entries: &[Name], id: Id) -> Option<&Name> {
    entries.get(usize::try_from(id).ok()?.checked_sub(1)?)
}

/// A finished [`Names`] table.
#[derive(Debug)]
pub(super) struct NameTable(Vec<Name>);

impl NameTable {
    pub(super) fn get(&self, id: Id) -> Option<&Name> {
        name(&self.0, id)
    }
}

/// A prefix, or [`NONE`] for the default namespace, and what it is bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Binding {
    pub(super) prefix: Id,
    pub(super) uri: Id,
}

impl Binding {
    /// Whether the binding is a namespace node of the elements it is in scope for.
    ///
    /// One that undeclares the default namespace is not. Nor is one that binds a prefix other
    /// than `xml` to the XML namespace: XML Namespaces 1.0 §3 reserves that, and such a binding
    /// arrives when `xsl:namespace-alias` maps a stylesheet prefix onto the XML namespace
    /// (`namespace-alias-1905`, `namespace-alias-2613`).
    pub(super) fn is_a_node(self) -> bool {
        self.uri != EMPTY && (self.uri != XML_URI || self.prefix == XML_PREFIX)
    }
}

impl Entry for Box<[Binding]> {
    type Key<'a> = &'a [Binding];

    fn is(&self, key: &[Binding]) -> bool {
        &**self == key
    }

    fn size(&self) -> usize {
        std::mem::size_of_val(&**self)
    }

    fn add_to(&self, index: &mut Index) {
        let hash = index.state.hash_one(&**self);
        index.add(hash);
    }
}

/// The sets of namespaces that are in scope somewhere in a tree.
#[derive(Debug, Clone, Default)]
pub(super) struct Scopes {
    pool: Pool<Box<[Binding]>>,
}

impl Scopes {
    /// The bytes that the content of the table takes.
    pub(super) fn size(&self) -> usize {
        self.pool.size
    }

    pub(super) fn intern(&mut self, scope: &[Binding]) -> Id {
        id(self.pool.intern(scope, || scope.into()), 1)
    }

    pub(super) fn get(&self, id: Id) -> &[Binding] {
        scope(&self.pool.entries, id)
    }

    pub(super) fn finish(self) -> ScopeTable {
        ScopeTable(self.pool.into_entries())
    }
}

fn scope(entries: &[Box<[Binding]>], id: Id) -> &[Binding] {
    usize::try_from(id)
        .ok()
        .and_then(|id| entries.get(id.checked_sub(1)?))
        .map_or(&[], |scope| &**scope)
}

/// A finished [`Scopes`] table.
#[derive(Debug)]
pub(super) struct ScopeTable(Vec<Box<[Binding]>>);

impl ScopeTable {
    pub(super) fn get(&self, id: Id) -> &[Binding] {
        scope(&self.0, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_keeps_one_copy_with_an_index_and_without() {
        let mut strings = Strings::default();
        let first: Vec<Id> = (0..50)
            .map(|n| strings.intern(&format!("urn:{n}")))
            .collect();
        let again: Vec<Id> = (0..50)
            .map(|n| strings.intern(&format!("urn:{n}")))
            .collect();
        assert_eq!(first, again);
        assert_eq!(strings.pool.entries.len(), 50);
        for (n, id) in first.iter().enumerate() {
            assert_eq!(strings.get(*id), Some(&*format!("urn:{n}")));
        }
    }

    #[test]
    fn a_name_is_told_from_the_same_name_with_another_prefix() {
        let (mut names, mut strings) = (Names::default(), Strings::default());
        let plain = ExpandedName::new(Some("urn:a"), "e");
        let one = names.intern(&mut strings, plain.clone(), None);
        let two = names.intern(&mut strings, plain.clone().with_prefix("p"), None);
        let three = names.intern(&mut strings, plain.clone(), Some("p"));
        assert!(one != two && two != three && one != three);
        assert_eq!(names.intern(&mut strings, plain, None), one);
        let p = strings.intern_prefix(Some("p"));
        let settled = names.with_prefix(&strings, one, p);
        let name = names.get(settled).expect("the name");
        assert_eq!((name.name.prefix(), name.hint), (Some("p"), p));
    }
}
