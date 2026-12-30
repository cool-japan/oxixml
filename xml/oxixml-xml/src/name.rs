//! Handling of names according to the W3C [Namespaces in XML 1.1 (Second
//! Edition)][spec] specification.
//!
//! This mirrors quick-xml 0.41 `name`: [`QName`] is a raw, possibly-prefixed
//! name; [`LocalName`], [`Prefix`] and [`Namespace`] are its pieces; and
//! [`NamespaceResolver`] tracks the in-scope `prefix -> namespace` bindings a
//! streaming parser pushes and pops one element at a time, producing a
//! [`ResolveResult`].
//!
//! [spec]: https://www.w3.org/TR/xml-names11

use crate::encoding::{Decoder, EncodingError};
use crate::escape::normalize_xml10_attribute_value;
use crate::escape::{is_xml10_normalization_char, resolve_xml_entity};
use crate::events::attributes::Attribute;
use crate::events::attributes::IdentityHasher;
use crate::events::{BytesStart, Event};
use crate::utils::{Bytes, write_byte_string};
use oxixml_support::bytes::memchr;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::{self, Debug, Formatter};
use std::hash::{BuildHasher, BuildHasherDefault, RandomState};
use std::iter::FusedIterator;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// Some namespace was invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamespaceError {
    /// The specified namespace prefix is unknown; a namespace cannot be resolved for it.
    UnknownPrefix(Vec<u8>),
    /// Attempt to bind the `xml` prefix to something other than
    /// `http://www.w3.org/XML/1998/namespace`. Contains the offending namespace.
    InvalidXmlPrefixBind(Vec<u8>),
    /// Attempt to bind the `xmlns` prefix. Contains the offending namespace.
    InvalidXmlnsPrefixBind(Vec<u8>),
    /// Attempt to bind some prefix (other than `xml`) to
    /// `http://www.w3.org/XML/1998/namespace`. Contains the offending prefix.
    InvalidPrefixForXml(Vec<u8>),
    /// Attempt to bind some prefix to `http://www.w3.org/2000/xmlns/`. Contains
    /// the offending prefix.
    InvalidPrefixForXmlns(Vec<u8>),
    /// A single start tag declared more `xmlns` / `xmlns:*` bindings than the
    /// configured [`NamespaceResolver::max_declarations_per_element`] limit.
    /// Contains the configured limit.
    TooManyDeclarations(usize),
    /// Opening a new element would nest the namespace scope deeper than the
    /// allowed maximum, either because
    /// [`Config::max_element_depth`](crate::reader::Config::max_element_depth)
    /// was reached, or (independent of any configured limit) because the
    /// nesting-level counter itself cannot represent a deeper scope. Contains
    /// the limit that was reached.
    TooDeeplyNested(usize),
}

impl fmt::Display for NamespaceError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            // `write_byte_string` writes the quotation marks.
            Self::UnknownPrefix(prefix) => {
                f.write_str("unknown namespace prefix ")?;
                write_byte_string(f, prefix)
            }
            Self::InvalidXmlPrefixBind(namespace) => {
                f.write_str("the namespace prefix \"xml\" cannot be bound to ")?;
                write_byte_string(f, namespace)
            }
            Self::InvalidXmlnsPrefixBind(namespace) => {
                f.write_str("the namespace prefix \"xmlns\" cannot be bound to ")?;
                write_byte_string(f, namespace)
            }
            Self::InvalidPrefixForXml(prefix) => {
                f.write_str("the namespace prefix ")?;
                write_byte_string(f, prefix)?;
                f.write_str(" cannot be bound to \"http://www.w3.org/XML/1998/namespace\"")
            }
            Self::InvalidPrefixForXmlns(prefix) => {
                f.write_str("the namespace prefix ")?;
                write_byte_string(f, prefix)?;
                f.write_str(" cannot be bound to \"http://www.w3.org/2000/xmlns/\"")
            }
            Self::TooManyDeclarations(limit) => write!(
                f,
                "start tag declares more than {} namespace bindings; \
                 raise the limit with NamespaceResolver::set_max_declarations_per_element",
                limit,
            ),
            Self::TooDeeplyNested(limit) => write!(
                f,
                "element nesting exceeds the maximum depth of {} elements",
                limit,
            ),
        }
    }
}

impl std::error::Error for NamespaceError {}

////////////////////////////////////////////////////////////////////////////////////////////////////

/// A [qualified name] of an element or an attribute, including an optional
/// namespace [prefix](Prefix) and a [local name](LocalName).
///
/// [qualified name]: https://www.w3.org/TR/xml-names11/#dt-qualname
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde-types", derive(serde::Deserialize, serde::Serialize))]
pub struct QName<'a>(pub &'a [u8]);
impl<'a> QName<'a> {
    /// Converts this name to its internal slice representation.
    #[inline(always)]
    pub const fn into_inner(self) -> &'a [u8] {
        self.0
    }

    /// Returns the local part of this qualified name.
    ///
    /// All content up to and including the first `:` character is removed.
    ///
    /// ```
    /// # use oxixml_xml::name::QName;
    /// let simple = QName(b"simple-name");
    /// assert_eq!(simple.local_name().as_ref(), b"simple-name");
    ///
    /// let qname = QName(b"namespace:simple-name");
    /// assert_eq!(qname.local_name().as_ref(), b"simple-name");
    /// ```
    pub fn local_name(&self) -> LocalName<'a> {
        LocalName(self.index().map_or(self.0, |i| &self.0[i + 1..]))
    }

    /// Returns the namespace prefix of this qualified name, or `None` if it has no
    /// prefix (no `:` was found).
    ///
    /// ```
    /// # use oxixml_xml::name::QName;
    /// let simple = QName(b"simple-name");
    /// assert_eq!(simple.prefix(), None);
    ///
    /// let qname = QName(b"prefix:simple-name");
    /// assert_eq!(qname.prefix().as_ref().map(|n| n.as_ref()), Some(b"prefix".as_ref()));
    /// ```
    pub fn prefix(&self) -> Option<Prefix<'a>> {
        self.index().map(|i| Prefix(&self.0[..i]))
    }

    /// The same as `(qname.local_name(), qname.prefix())`, but performs only one
    /// lookup for the `':'` symbol.
    pub fn decompose(&self) -> (LocalName<'a>, Option<Prefix<'a>>) {
        match self.index() {
            None => (LocalName(self.0), None),
            Some(i) => (LocalName(&self.0[i + 1..]), Some(Prefix(&self.0[..i]))),
        }
    }

    /// If this `QName` represents an `xmlns` binding, returns `Some`, otherwise
    /// `None`.
    ///
    /// ```
    /// # use oxixml_xml::name::{QName, PrefixDeclaration};
    /// let qname = QName(b"xmlns");
    /// assert_eq!(qname.as_namespace_binding(), Some(PrefixDeclaration::Default));
    ///
    /// let qname = QName(b"xmlns:prefix");
    /// assert_eq!(qname.as_namespace_binding(), Some(PrefixDeclaration::Named(b"prefix")));
    ///
    /// // This method does not validate the prefix — it can be empty!
    /// let qname = QName(b"xmlns:");
    /// assert_eq!(qname.as_namespace_binding(), Some(PrefixDeclaration::Named(b"")));
    ///
    /// let qname = QName(b"other-name");
    /// assert_eq!(qname.as_namespace_binding(), None);
    ///
    /// let qname = QName(b"xmlns-reserved-name");
    /// assert_eq!(qname.as_namespace_binding(), None);
    /// ```
    pub fn as_namespace_binding(&self) -> Option<PrefixDeclaration<'a>> {
        if self.0.starts_with(b"xmlns") {
            return match self.0.get(5) {
                None => Some(PrefixDeclaration::Default),
                Some(&b':') => Some(PrefixDeclaration::Named(&self.0[6..])),
                _ => None,
            };
        }
        None
    }

    /// Returns the index in the name where the prefix ends.
    #[inline(always)]
    fn index(&self) -> Option<usize> {
        memchr(b':', self.0)
    }
}
impl<'a> Debug for QName<'a> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "QName(")?;
        write_byte_string(f, self.0)?;
        write!(f, ")")
    }
}
impl<'a> AsRef<[u8]> for QName<'a> {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.0
    }
}

////////////////////////////////////////////////////////////////////////////////////////////////////

/// A [local (unqualified) name] of an element or an attribute, i.e. a name
/// without a [prefix](Prefix).
///
/// [local (unqualified) name]: https://www.w3.org/TR/xml-names11/#dt-localname
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde-types", derive(serde::Deserialize, serde::Serialize))]
pub struct LocalName<'a>(pub(crate) &'a [u8]);
impl<'a> LocalName<'a> {
    /// Converts this name to its internal slice representation.
    #[inline(always)]
    pub const fn into_inner(self) -> &'a [u8] {
        self.0
    }
}
impl<'a> Debug for LocalName<'a> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "LocalName(")?;
        write_byte_string(f, self.0)?;
        write!(f, ")")
    }
}
impl<'a> AsRef<[u8]> for LocalName<'a> {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.0
    }
}
impl<'a> From<QName<'a>> for LocalName<'a> {
    /// Creates a `LocalName` from a [`QName`].
    ///
    /// ```
    /// # use oxixml_xml::name::{LocalName, QName};
    /// let local: LocalName = QName(b"unprefixed").into();
    /// assert_eq!(local.as_ref(), b"unprefixed");
    ///
    /// let local: LocalName = QName(b"some:prefix").into();
    /// assert_eq!(local.as_ref(), b"prefix");
    /// ```
    #[inline]
    fn from(name: QName<'a>) -> Self {
        Self(name.index().map_or(name.0, |i| &name.0[i + 1..]))
    }
}

////////////////////////////////////////////////////////////////////////////////////////////////////

/// A [namespace prefix] part of the [qualified name](QName) of an element or an
/// attribute: the `prefix` in `<prefix:local>` or `prefix:local="value"`.
///
/// [namespace prefix]: https://www.w3.org/TR/xml-names11/#dt-prefix
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde-types", derive(serde::Deserialize, serde::Serialize))]
pub struct Prefix<'a>(&'a [u8]);
impl<'a> Prefix<'a> {
    /// Extracts the internal slice.
    #[inline(always)]
    pub const fn into_inner(self) -> &'a [u8] {
        self.0
    }

    /// Checks whether this prefix is the special prefix `xml`.
    #[inline(always)]
    pub const fn is_xml(&self) -> bool {
        matches!(self.0, b"xml")
    }

    /// Checks whether this prefix is the special prefix `xmlns`.
    #[inline(always)]
    pub const fn is_xmlns(&self) -> bool {
        matches!(self.0, b"xmlns")
    }
}
impl<'a> Debug for Prefix<'a> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "Prefix(")?;
        write_byte_string(f, self.0)?;
        write!(f, ")")
    }
}
impl<'a> AsRef<[u8]> for Prefix<'a> {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.0
    }
}

////////////////////////////////////////////////////////////////////////////////////////////////////

/// A namespace prefix declaration, `xmlns` or `xmlns:<name>`, as defined in the
/// [Namespaces in XML specification](https://www.w3.org/TR/xml-names11/#ns-decl).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PrefixDeclaration<'a> {
    /// Binds the default namespace. Corresponds to `xmlns` in `xmlns="..."`.
    Default,
    /// Binds a specified prefix to a namespace. Corresponds to a `prefix` in
    /// `xmlns:prefix="..."`, stored as the payload of this variant.
    Named(&'a [u8]),
}
impl<'a> Debug for PrefixDeclaration<'a> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("PrefixDeclaration::Default"),
            Self::Named(prefix) => {
                f.write_str("PrefixDeclaration::Named(")?;
                write_byte_string(f, prefix)?;
                f.write_str(")")
            }
        }
    }
}

////////////////////////////////////////////////////////////////////////////////////////////////////

/// A [namespace name] that is declared in an `xmlns[:prefix]="namespace name"`.
///
/// [namespace name]: https://www.w3.org/TR/xml-names11/#dt-NSName
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde-types", derive(serde::Deserialize, serde::Serialize))]
pub struct Namespace<'a>(pub &'a [u8]);
impl<'a> Namespace<'a> {
    /// Converts this namespace to its internal slice representation.
    ///
    /// A binding made by [`NamespaceResolver::push`] is the [normalized]
    /// attribute value, with white space folded and the predefined entities and
    /// character references replaced, in the encoding of the document the
    /// binding was read from: decode it with the reader's
    /// [`decoder`](crate::reader::Reader::decoder). When that encoding cannot
    /// spell the value — when the value holds a character, perhaps named by a
    /// character reference, that the encoding's encoder has no bytes for or
    /// writes as another character — it is bound as UTF-8 instead, so that the
    /// binding is still the namespace name;
    /// [`NamespaceResolver::decode_namespace`] decodes either kind.
    ///
    /// A reference to an entity the document declares itself is left as
    /// written, so two different byte slices returned from this method can
    /// still represent the same namespace; and in a document that is not UTF-8,
    /// the same bytes can stand for two namespaces, one in the document's
    /// encoding and one in UTF-8. A binding made by [`NamespaceResolver::add`]
    /// is the slice that was given.
    ///
    /// [normalized]: https://www.w3.org/TR/xml11/#AVNormalize
    #[inline(always)]
    pub const fn into_inner(self) -> &'a [u8] {
        self.0
    }
}
impl<'a> Debug for Namespace<'a> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "Namespace(")?;
        write_byte_string(f, self.0)?;
        write!(f, ")")
    }
}
impl<'a> AsRef<[u8]> for Namespace<'a> {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.0
    }
}

////////////////////////////////////////////////////////////////////////////////////////////////////

/// Result of [prefix](Prefix) resolution produced by [`NamespaceResolver::resolve`].
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum ResolveResult<'ns> {
    /// The qualified name has no prefix and the resolver defines no default
    /// namespace, so the name is not bound to any namespace.
    Unbound,
    /// The [`Prefix`] resolved to the specified namespace.
    Bound(Namespace<'ns>),
    /// The specified prefix was not found in scope.
    Unknown(Vec<u8>),
}
impl<'ns> Debug for ResolveResult<'ns> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Self::Unbound => write!(f, "Unbound"),
            Self::Bound(ns) => write!(f, "Bound({:?})", ns),
            Self::Unknown(p) => {
                write!(f, "Unknown(")?;
                write_byte_string(f, p)?;
                write!(f, ")")
            }
        }
    }
}

impl<'ns> TryFrom<ResolveResult<'ns>> for Option<Namespace<'ns>> {
    type Error = NamespaceError;

    /// Converts this result to an optional namespace, returning
    /// [`NamespaceError::UnknownPrefix`] if the result represents an unknown prefix.
    fn try_from(result: ResolveResult<'ns>) -> Result<Self, NamespaceError> {
        use ResolveResult::*;

        match result {
            Unbound => Ok(None),
            Bound(ns) => Ok(Some(ns)),
            Unknown(p) => Err(NamespaceError::UnknownPrefix(p)),
        }
    }
}

////////////////////////////////////////////////////////////////////////////////////////////////////

/// An entry that indexes into the namespace buffer with a single binding.
#[derive(Debug, Clone)]
struct NamespaceBinding {
    /// Index of the namespace in the buffer.
    start: usize,
    /// Length of the prefix. If greater than zero, binds the namespace to the
    /// slice `[start..start + prefix_len]`; else defines the default namespace.
    prefix_len: usize,
    /// Length of the namespace name (the URI). An empty value 'removes' the
    /// binding for the extent of its scope.
    value_len: usize,
    /// Level of nesting at which this namespace was declared (the declaring
    /// element is included, so a declaration on the document root has `level = 1`).
    level: usize,
}

impl NamespaceBinding {
    /// Gets the namespace prefix bound by this declaration, or `None` for a
    /// default-namespace declaration (`xmlns="..."`).
    #[inline]
    const fn prefix<'b>(&self, buffer: &'b [u8]) -> Option<Prefix<'b>> {
        if self.prefix_len == 0 {
            None
        } else {
            let (_, prefix) = buffer.split_at(self.start);
            let (prefix, _) = prefix.split_at(self.prefix_len);
            Some(Prefix(prefix))
        }
    }

    /// Gets the namespace name (the URI) of this binding, or [`ResolveResult::Unbound`]
    /// if the binding was reset with `xmlns[:prefix]=""`.
    #[inline]
    const fn namespace<'ns>(&self, buffer: &'ns [u8]) -> ResolveResult<'ns> {
        if self.value_len == 0 {
            ResolveResult::Unbound
        } else {
            let (_, ns) = buffer.split_at(self.start + self.prefix_len);
            let (ns, _) = ns.split_at(self.value_len);
            ResolveResult::Bound(Namespace(ns))
        }
    }
}

/// Number of bindings, counted from the innermost one, that resolving a
/// prefix looks through one by one before it asks the [`BindingIndex`], and the
/// fewest bindings beyond those that the index takes in: a prefix bound that
/// near is found for less than asking costs. So no index is made until twice
/// this many bindings are in scope at once; one that has been made keeps the
/// bindings it holds while more than this many remain in scope, and goes on
/// answering for them with fewer than twice this many in scope.
const SEARCHED: usize = 128;

/// How many comparisons with bindings past the first [`SEARCHED`] resolving
/// prefixes has to have made, for each binding past those that the index does
/// not hold yet, before the index takes them in. Adding a binding to the index
/// and removing it again costs a few dozen comparisons, so that work is never
/// more than a small part of the searching it saves, even when the bindings go
/// out of scope right after; and searching past them costs at most this much
/// before it stops. While fewer than [`SEARCHED`] bindings are past those, the
/// search past them is not counted, and they are not indexed: it costs a lookup
/// fewer than [`SEARCHED`] comparisons.
const COMPARISONS_PER_INDEXED: usize = 64;

/// The bindings below the innermost ones by prefix, kept by a
/// [`NamespaceResolver`] once resolving prefixes has searched far enough past
/// the innermost bindings for the index to pay.
///
/// It holds the first [`FarBindings::indexed`] bindings, which are recorded in
/// order and forgotten in the opposite order, as bindings go out of scope
/// innermost first.
#[derive(Clone)]
struct BindingIndex {
    /// Hashes the prefixes under a key chosen at random when the index is
    /// made, so that prefixes cannot be picked to share a slot of the table.
    hasher: RandomState,
    /// For the hash of each prefix, where the innermost binding held whose
    /// prefix has that hash is.
    innermost: HashMap<u64, usize, BuildHasherDefault<IdentityHasher>>,
    /// For each binding held, where the next binding outwards whose prefix has
    /// the same hash is, if any; [`None`] for the default namespace.
    outer: Vec<Option<usize>>,
    /// Where the bindings held of the default namespace are, innermost last.
    default: Vec<usize>,
}

/// Shows how many bindings the index holds and where those of the default
/// namespace are, and nothing of the table, whose hashes and order depend on
/// a key chosen at random.
impl Debug for BindingIndex {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("BindingIndex")
            .field("bindings", &self.outer.len())
            .field("default", &self.default)
            .finish_non_exhaustive()
    }
}

impl BindingIndex {
    /// An index holding no bindings.
    fn new() -> Self {
        Self {
            hasher: RandomState::new(),
            innermost: HashMap::default(),
            outer: Vec::new(),
            default: Vec::new(),
        }
    }

    /// Records `binding`, at `position`, which is the number of bindings the
    /// index holds.
    fn record(&mut self, binding: &NamespaceBinding, position: usize, buffer: &[u8]) {
        match binding.prefix(buffer) {
            None => {
                self.default.push(position);
                self.outer.push(None);
            }
            Some(Prefix(prefix)) => {
                let outer = self
                    .innermost
                    .insert(self.hasher.hash_one(prefix), position);
                self.outer.push(outer);
            }
        }
    }

    /// Forgets `binding`, the innermost binding the index holds.
    fn forget(&mut self, binding: &NamespaceBinding, buffer: &[u8]) {
        let outer = self.outer.pop().flatten();
        match binding.prefix(buffer) {
            None => {
                self.default.pop();
            }
            Some(Prefix(prefix)) => {
                let hash = self.hasher.hash_one(prefix);
                match outer {
                    Some(outer) => {
                        self.innermost.insert(hash, outer);
                    }
                    None => {
                        self.innermost.remove(&hash);
                    }
                }
            }
        }
    }

    /// Forgets every binding.
    fn clear(&mut self) {
        self.innermost.clear();
        self.outer.clear();
        self.default.clear();
    }

    /// Where the innermost binding held of `prefix` is, or that of the default
    /// namespace for `None`.
    fn innermost(
        &self,
        prefix: Option<&[u8]>,
        bindings: &[NamespaceBinding],
        buffer: &[u8],
    ) -> Option<usize> {
        let Some(prefix) = prefix else {
            return self.default.last().copied();
        };
        let mut at = self.innermost.get(&self.hasher.hash_one(prefix)).copied();
        // Two prefixes with one hash are told apart by their bindings.
        while let Some(position) = at {
            if bindings.get(position)?.prefix(buffer) == Some(Prefix(prefix)) {
                return Some(position);
            }
            at = self.outer.get(position).copied().flatten();
        }
        None
    }
}

/// What a [`NamespaceResolver`] knows of its bindings beyond the innermost
/// [`SEARCHED`].
///
/// Resolving only reads the resolver, and may make the index grow, so the
/// index is kept behind a lock, which leaves the resolver as free to share
/// between threads as it was; the lock is taken only to grow the index, to
/// look a prefix up in it or to copy it, and resolving reads the two counts
/// without it.
#[derive(Debug, Default)]
struct FarBindings {
    /// How many of the bindings, from the outermost, `index` holds: none while
    /// there are no more than [`SEARCHED`] bindings in scope.
    indexed: AtomicUsize,
    /// The comparisons with bindings past the innermost [`SEARCHED`] that
    /// resolving prefixes has made since the index last took bindings in.
    searched: AtomicUsize,
    /// The first [`indexed`](Self::indexed) bindings by prefix.
    index: Mutex<Option<BindingIndex>>,
}

impl Clone for FarBindings {
    fn clone(&self) -> Self {
        // The count is read under the lock, which `index_up_to` holds while it
        // grows the index and then stores the count: so the count of the clone
        // is that of the index it gets, even while another thread resolving
        // through the same resolver makes the index grow.
        let index = self.index.lock().unwrap_or_else(PoisonError::into_inner);
        Self {
            indexed: AtomicUsize::new(self.indexed()),
            searched: AtomicUsize::new(self.searched.load(Ordering::Relaxed)),
            index: Mutex::new(index.clone()),
        }
    }
}

impl FarBindings {
    /// How many of the bindings, from the outermost, the index holds.
    #[inline]
    fn indexed(&self) -> usize {
        self.indexed.load(Ordering::Relaxed)
    }

    /// Counts a search through `searched` of the bindings `all`, and has the
    /// index take in the bindings past the innermost [`SEARCHED`] it does not
    /// hold yet once resolving has searched past them [`COMPARISONS_PER_INDEXED`]
    /// times their number since it last did, provided there are at least
    /// [`SEARCHED`] of them: a lookup the index answers then spares at least
    /// that many comparisons, and with fewer far bindings than that in scope
    /// they are searched as they always were.
    #[inline]
    fn count(&self, searched: usize, all: &[NamespaceBinding], buffer: &[u8]) {
        if searched <= SEARCHED {
            return;
        }
        let total = self
            .searched
            .load(Ordering::Relaxed)
            .saturating_add(searched - SEARCHED);
        self.searched.store(total, Ordering::Relaxed);
        let end = all.len().saturating_sub(SEARCHED);
        let unheld = end.saturating_sub(self.indexed());
        if unheld >= SEARCHED && total >= unheld.saturating_mul(COMPARISONS_PER_INDEXED) {
            self.index_up_to(end, all, buffer);
        }
    }

    /// Has the index take in the bindings of `all` from
    /// [`indexed`](Self::indexed) up to `end`.
    #[inline(never)]
    fn index_up_to(&self, end: usize, all: &[NamespaceBinding], buffer: &[u8]) {
        let mut index = self.index.lock().unwrap_or_else(PoisonError::into_inner);
        let index = index.get_or_insert_with(BindingIndex::new);
        let indexed = self.indexed();
        if let Some(bindings) = all.get(indexed..end) {
            for (position, binding) in (indexed..).zip(bindings) {
                index.record(binding, position, buffer);
            }
            self.indexed.store(end, Ordering::Relaxed);
        }
        self.searched.store(0, Ordering::Relaxed);
    }

    /// Where the innermost binding the index holds of `prefix` (of the default
    /// namespace for `None`) is.
    #[inline(never)]
    fn innermost(
        &self,
        prefix: Option<&[u8]>,
        all: &[NamespaceBinding],
        buffer: &[u8],
    ) -> Option<usize> {
        self.index
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()?
            .innermost(prefix, all, buffer)
    }

    /// Has the index forget the bindings of `all` from `first_removed` on,
    /// which are about to go out of scope.
    #[inline(never)]
    fn unindex_from(&mut self, first_removed: usize, all: &[NamespaceBinding], buffer: &[u8]) {
        let indexed = *self.indexed.get_mut();
        if let Some(index) = self.index.get_mut().unwrap_or_else(PoisonError::into_inner)
            && let Some(removed) = all.get(first_removed..indexed)
        {
            for binding in removed.iter().rev() {
                index.forget(binding, buffer);
            }
        }
        *self.indexed.get_mut() = first_removed;
    }

    /// Has the index forget every binding.
    fn clear(&mut self) {
        if let Some(index) = self.index.get_mut().unwrap_or_else(PoisonError::into_inner) {
            index.clear();
        }
        *self.indexed.get_mut() = 0;
    }
}

/// Storage for the currently defined namespace bindings, used to resolve prefixes
/// into namespaces. Holds all the internal logic to push and pop namespaces with
/// their levels.
///
/// Resolving a name searches the bindings from the innermost one outwards. When
/// there are at least 128 bindings beyond the innermost 128 and resolving keeps
/// having to search past those 128, the resolver indexes the bindings beyond
/// them by prefix, and keeps the index up to date as they go out of scope,
/// until no more than 128 are left; so the time spent on each name stays
/// bounded however many bindings are in scope. Until 256 bindings have been in
/// scope at once, every name is resolved by the search alone. Either way the
/// answer is the one the search gives.
pub struct NamespaceResolver {
    /// Buffer that contains namespace prefix names and namespace values.
    buffer: Vec<u8>,
    /// A stack of namespace bindings currently in scope.
    bindings: Vec<NamespaceBinding>,
    /// The index of the bindings beyond the innermost [`SEARCHED`], made when
    /// resolving prefixes has searched far enough to need it.
    far: FarBindings,
    /// Where in `buffer` the values bound as UTF-8 are, in order: the values
    /// [`push`](Self::push) normalized that the document's encoding cannot
    /// spell. Every other value is in the encoding of the document.
    utf8_values: Vec<(usize, usize)>,
    /// Where in `buffer` the values are that were bound as written because they
    /// refer to an entity the document declares, in order.
    written_values: Vec<(usize, usize)>,
    /// The number of currently open tags, used to know which declarations to
    /// remove when an `End` event is encountered. Widened to `usize` (rather
    /// than a fixed-width integer) so that raising
    /// [`Config::max_element_depth`](crate::reader::Config::max_element_depth)
    /// past a small fixed bound can never overflow this counter; [`push`](Self::push)
    /// still guards the arithmetic with `checked_add` as defense in depth for
    /// callers that manipulate the level directly through [`set_level`](Self::set_level).
    nesting_level: usize,
    /// Maximum number of `xmlns` / `xmlns:*` declarations [`push`](Self::push)
    /// will accept on a single start tag.
    max_declarations_per_element: usize,
    /// Where in `buffer` the bindings that [`defaults`](Self::defaults) make
    /// end. They follow those of `xml` and `xmlns`, stay for good, and are
    /// shared by every element they apply to; what is past this place is
    /// truncated as scopes are popped.
    shared_end: usize,
    /// The declarations [`add_default`](Self::add_default) supplied, by the name
    /// of the element they apply to. `None` while there are none.
    defaults: Option<HashMap<Vec<u8>, ElementDefaults>>,
}

/// The namespace declarations an attribute-list declaration supplies to the
/// elements of one name.
#[derive(Debug, Clone, Default)]
struct ElementDefaults {
    /// The bindings, in the order they were declared. Their level is that of
    /// the element they are applied to.
    bindings: Vec<NamespaceBinding>,
    /// The prefixes declared, with a default value or without: the empty string
    /// for the default namespace.
    declared: HashSet<Vec<u8>>,
}

/// Default limit on the number of `xmlns` / `xmlns:*` declarations
/// [`NamespaceResolver::push`] accepts on a single start tag.
pub const DEFAULT_MAX_DECLARATIONS_PER_ELEMENT: usize = 256;

impl Clone for NamespaceResolver {
    fn clone(&self) -> Self {
        Self {
            buffer: self.buffer.clone(),
            bindings: self.bindings.clone(),
            far: self.far.clone(),
            utf8_values: self.utf8_values.clone(),
            written_values: self.written_values.clone(),
            nesting_level: self.nesting_level,
            max_declarations_per_element: self.max_declarations_per_element,
            shared_end: self.shared_end,
            defaults: self.defaults.clone(),
        }
    }
}

impl Debug for NamespaceResolver {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("NamespaceResolver");
        debug
            .field("buffer", &Bytes(&self.buffer))
            .field("bindings", &self.bindings);
        // Shown only when there are any, which only a document that is not
        // UTF-8 makes.
        if !self.utf8_values.is_empty() {
            debug.field("utf8_values", &self.utf8_values);
        }
        if !self.written_values.is_empty() {
            debug.field("written_values", &self.written_values);
        }
        // Likewise, for a document type declaration that declares prefixes.
        if let Some(defaults) = &self.defaults {
            debug.field("defaults", defaults);
        }
        debug
            .field("nesting_level", &self.nesting_level)
            .field(
                "max_declarations_per_element",
                &self.max_declarations_per_element,
            )
            .finish()
    }
}

/// The reserved `xml` namespace binding.
const RESERVED_NAMESPACE_XML: (Prefix, Namespace) = (
    Prefix(b"xml"),
    Namespace(b"http://www.w3.org/XML/1998/namespace"),
);
/// The reserved `xmlns` namespace binding.
const RESERVED_NAMESPACE_XMLNS: (Prefix, Namespace) = (
    Prefix(b"xmlns"),
    Namespace(b"http://www.w3.org/2000/xmlns/"),
);

impl Default for NamespaceResolver {
    fn default() -> Self {
        let mut buffer = Vec::new();
        let mut bindings = Vec::new();
        for ent in &[RESERVED_NAMESPACE_XML, RESERVED_NAMESPACE_XMLNS] {
            let prefix = ent.0.into_inner();
            let uri = ent.1.into_inner();
            bindings.push(NamespaceBinding {
                start: buffer.len(),
                prefix_len: prefix.len(),
                value_len: uri.len(),
                level: 0,
            });
            buffer.extend(prefix);
            buffer.extend(uri);
        }

        Self {
            shared_end: buffer.len(),
            defaults: None,
            buffer,
            bindings,
            far: FarBindings::default(),
            utf8_values: Vec::new(),
            written_values: Vec::new(),
            nesting_level: 0,
            max_declarations_per_element: DEFAULT_MAX_DECLARATIONS_PER_ELEMENT,
        }
    }
}

/// What [`NamespaceResolver::push`] binds a prefix to, for the raw bytes of the
/// value of an `xmlns` / `xmlns:*` attribute.
enum NamespaceName {
    /// The raw bytes themselves.
    Raw,
    /// The raw bytes, which hold a reference this resolver cannot replace.
    AsWritten,
    /// The normalized value, in the encoding of the document.
    Encoded(Vec<u8>),
    /// The normalized value, which the encoding of the document cannot spell.
    Utf8(String),
}

/// Applies [XML §3.3.3] attribute-value normalization to the raw bytes of an
/// `xmlns` / `xmlns:*` attribute, so that the namespace name a prefix is bound to
/// is the one an application reading the same attribute would see.
///
/// The bytes are in the encoding `decoder` decodes — the document's — and so is
/// the result: they are decoded, normalized, and encoded back, so that a
/// namespace name is bound in the encoding of the names it qualifies and is
/// read with the same decoder. For a UTF-8 document the last two steps cost
/// nothing. When the document's encoding cannot spell the name — when it holds
/// a character, perhaps named by a character reference, that the encoder has
/// no bytes for or writes as another character — the name is kept as the
/// UTF-8 it was normalized to instead: encoding it would bind another name.
///
/// Binds the raw bytes when they are already normal — the overwhelmingly common
/// case, which then costs one scan and no allocation — and also when they cannot
/// be normalized here at all: bytes that do not decode, which are no name, or a
/// reference to an entity declared by the document rather than by the
/// specification, which only the reader holding the internal subset can
/// resolve. Neither is this resolver's to report. With its well-formedness
/// checks on, the reader reports bytes that do not decode, as does anything
/// that decodes the value; and its check for attributes with the same expanded
/// name replaces such references with the document's declarations before it
/// compares namespace names, while the binding stays as written.
///
/// Only the five entities [XML §4.6] predefines are resolved, never a wider set:
/// a namespace name is part of a document's identity, and which names two
/// prefixes bind must not depend on whether this crate was built with HTML
/// entity support.
///
/// The rules applied are XML 1.0's. XML 1.1 additionally folds U+0085 and U+2028
/// as line breaks, but neither is permitted in a namespace name — which
/// [Namespaces in XML §3] requires to be an IRI reference — so the two versions
/// cannot disagree on a namespace name that is valid in the first place.
///
/// [XML §3.3.3]: https://www.w3.org/TR/xml/#AVNormalize
/// [XML §4.6]: https://www.w3.org/TR/xml/#sec-predefined-ent
/// [Namespaces in XML §3]: https://www.w3.org/TR/xml-names11/#ns-decl
fn normalized_namespace(raw: &[u8], decoder: Decoder) -> NamespaceName {
    if !raw.iter().any(is_xml10_normalization_char) {
        return NamespaceName::Raw;
    }
    let Ok(text) = decoder.decode(raw) else {
        return NamespaceName::Raw;
    };
    // A depth of 1 is enough: `resolve_xml_entity` never yields a replacement
    // that holds a reference of its own.
    match normalize_xml10_attribute_value(&text, 1, resolve_xml_entity) {
        Ok(Cow::Owned(normalized)) => match decoder.encode(normalized) {
            Ok(encoded) => NamespaceName::Encoded(encoded),
            Err(normalized) => NamespaceName::Utf8(normalized),
        },
        Ok(Cow::Borrowed(_)) => NamespaceName::Raw,
        Err(_) => NamespaceName::AsWritten,
    }
}

/// What [`NamespaceResolver`] records about a value beside the value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueKind {
    /// It is in the encoding of the document, and normalized as far as it can be.
    Plain,
    /// It is in UTF-8, because the encoding of the document cannot spell it.
    Utf8,
    /// It refers to an entity the document declares, and is not normalized.
    AsWritten,
}

/// The bytes of the prefix that a declaration of `prefix` as `namespace` binds,
/// empty for the default namespace, or `None` when there is nothing to bind: when
/// it declares `xml` as what it always is.
///
/// Fails when the declaration breaks the constraints on the reserved prefixes and
/// namespace names ([Namespaces in XML §3]).
///
/// [Namespaces in XML §3]: https://www.w3.org/TR/xml-names11/#xmlReserved
fn prefix_to_bind<'p>(
    prefix: PrefixDeclaration<'p>,
    namespace: Namespace,
) -> Result<Option<&'p [u8]>, NamespaceError> {
    match prefix {
        PrefixDeclaration::Default => Ok(Some(b"")),
        PrefixDeclaration::Named(b"xml") => {
            if namespace != RESERVED_NAMESPACE_XML.1 {
                return Err(NamespaceError::InvalidXmlPrefixBind(namespace.0.to_vec()));
            }
            Ok(None)
        }
        PrefixDeclaration::Named(b"xmlns") => {
            Err(NamespaceError::InvalidXmlnsPrefixBind(namespace.0.to_vec()))
        }
        PrefixDeclaration::Named(prefix) => {
            if namespace == RESERVED_NAMESPACE_XML.1 {
                return Err(NamespaceError::InvalidPrefixForXml(prefix.to_vec()));
            } else if namespace == RESERVED_NAMESPACE_XMLNS.1 {
                return Err(NamespaceError::InvalidPrefixForXmlns(prefix.to_vec()));
            }
            Ok(Some(prefix))
        }
    }
}

impl NamespaceResolver {
    /// Adds a new binding of `prefix` to `namespace` at the current nesting level.
    ///
    /// The binding is removed when the level is [popped out](Self::pop). May fail
    /// if you try to (re-)declare the reserved prefixes `xml` and `xmlns`.
    ///
    /// ```
    /// # use oxixml_xml::name::{Namespace, NamespaceResolver, PrefixDeclaration, QName, ResolveResult};
    /// let mut resolver = NamespaceResolver::default();
    /// assert_eq!(resolver.resolve_element(QName(b"name")).0, ResolveResult::Unbound);
    /// assert_eq!(
    ///     resolver.resolve_element(QName(b"ns:name")).0,
    ///     ResolveResult::Unknown(b"ns".to_vec()),
    /// );
    ///
    /// resolver.add(PrefixDeclaration::Default, Namespace(b"example.com")).expect("doc example");
    /// resolver.add(PrefixDeclaration::Named(b"ns"), Namespace(b"my:namespace")).expect("doc example");
    ///
    /// assert_eq!(
    ///     resolver.resolve_element(QName(b"name")).0,
    ///     ResolveResult::Bound(Namespace(b"example.com")),
    /// );
    /// assert_eq!(
    ///     resolver.resolve_element(QName(b"ns:name")).0,
    ///     ResolveResult::Bound(Namespace(b"my:namespace")),
    /// );
    /// ```
    pub fn add(
        &mut self,
        prefix: PrefixDeclaration,
        namespace: Namespace,
    ) -> Result<(), NamespaceError> {
        if let Some(prefix) = prefix_to_bind(prefix, namespace)? {
            let start = self.buffer.len();
            self.buffer.extend_from_slice(prefix);
            self.buffer.extend_from_slice(namespace.0);
            self.bindings.push(NamespaceBinding {
                start,
                prefix_len: prefix.len(),
                value_len: namespace.0.len(),
                level: self.nesting_level,
            });
        }
        Ok(())
    }

    /// [`add`](Self::add) for a name that [is as written](Self::is_as_written).
    pub(crate) fn add_as_written(
        &mut self,
        prefix: PrefixDeclaration,
        namespace: Namespace,
    ) -> Result<(), NamespaceError> {
        self.add(prefix, namespace)?;
        // Only the name of the reserved prefix `xml` binds nothing, and it refers to
        // no entity.
        let end = self.buffer.len();
        self.written_values.push((end - namespace.0.len(), end));
        Ok(())
    }

    /// Supplies a namespace declaration that a document type declaration gives
    /// every element named `element`: what
    /// `<!ATTLIST element xmlns:prefix CDATA #FIXED "namespace">` says.
    ///
    /// [XML §3.3.2] has a processor treat an attribute with a declared default
    /// as if the start tag had written it, and [Namespaces in XML §3] lets a
    /// namespace declaration be such an attribute. The reader sees no
    /// declaration outside the internal subset, so a program that has read the
    /// external one tells the resolver here, before the elements are read:
    /// after the [`DocType`](Event::DocType) event, say. An
    /// [`NsReader`](crate::reader::NsReader) with
    /// [`Config::check_well_formedness`](crate::reader::Config::check_well_formedness)
    /// set does this by itself for the internal subset.
    ///
    /// [`push`](Self::push) then binds `prefix` for each start tag named
    /// `element` that does not declare it itself. The declaration counts towards
    /// the [limit](Self::max_declarations_per_element) on one start tag. It does
    /// not become an attribute of the event.
    ///
    /// The names are matched as written, prefix included, and are in the
    /// encoding of the document, as is `namespace`, which is the normalized
    /// value of the attribute. When the same prefix is declared for the same
    /// element more than once, the first declaration holds ([XML §3.3]).
    ///
    /// ```
    /// use oxixml_xml::events::Event;
    /// use oxixml_xml::name::{Namespace, PrefixDeclaration, QName, ResolveResult};
    /// use oxixml_xml::reader::NsReader;
    ///
    /// // `fo.dtd` holds `<!ATTLIST fo:root xmlns:fo CDATA #FIXED "urn:fo">`.
    /// let mut reader = NsReader::from_str("<!DOCTYPE fo:root SYSTEM 'fo.dtd'><fo:root/>");
    /// assert!(matches!(reader.read_event().expect("doctype"), Event::DocType(_)));
    /// reader
    ///     .resolver_mut()
    ///     .add_default(QName(b"fo:root"), PrefixDeclaration::Named(b"fo"), Namespace(b"urn:fo"))
    ///     .expect("not a reserved prefix");
    /// let (namespace, _) = reader.read_resolved_event().expect("the prefix is declared");
    /// assert_eq!(namespace, ResolveResult::Bound(Namespace(b"urn:fo")));
    /// ```
    ///
    /// # Errors
    ///
    /// As [`add`](Self::add): when a reserved prefix or namespace name is bound
    /// to anything but its counterpart.
    ///
    /// [XML §3.3]: https://www.w3.org/TR/xml/#attdecls
    /// [XML §3.3.2]: https://www.w3.org/TR/xml/#sec-attr-defaults
    /// [Namespaces in XML §3]: https://www.w3.org/TR/xml-names11/#ns-decl
    pub fn add_default(
        &mut self,
        element: QName,
        prefix: PrefixDeclaration,
        namespace: Namespace,
    ) -> Result<(), NamespaceError> {
        self.declare_default(element, prefix, Some((namespace, ValueKind::Plain)))
    }

    /// The declarations [`add_default`](Self::add_default) supplied for the
    /// elements named `element`, and those an
    /// [`NsReader`](crate::reader::NsReader) took from the internal subset, in the
    /// order they were declared. The empty namespace name undeclares the prefix.
    ///
    /// A start tag that declares the same prefix itself overrides its default.
    /// The names are decoded with [`decode_namespace`](Self::decode_namespace).
    pub fn defaults_of(
        &self,
        element: QName,
    ) -> impl Iterator<Item = (PrefixDeclaration<'_>, Namespace<'_>)> {
        self.defaults
            .as_ref()
            .and_then(|defaults| defaults.get(element.0))
            .into_iter()
            .flat_map(|defaults| &defaults.bindings)
            .map(|binding| {
                let prefix = match binding.prefix(&self.buffer) {
                    Some(Prefix(prefix)) => PrefixDeclaration::Named(prefix),
                    None => PrefixDeclaration::Default,
                };
                let namespace = match binding.namespace(&self.buffer) {
                    ResolveResult::Bound(namespace) => namespace,
                    _ => Namespace(b""),
                };
                (prefix, namespace)
            })
    }

    /// Whether [`defaults_of`](Self::defaults_of) finds a declaration for any element.
    pub(crate) const fn has_defaults(&self) -> bool {
        self.defaults.is_some()
    }

    /// [`add_default`](Self::add_default) for an attribute-list declaration as
    /// the document wrote it: `value` is the raw default value, or `None` for a
    /// declaration without one, which only keeps a later one from holding.
    pub(crate) fn add_declared_default(
        &mut self,
        element: QName,
        prefix: PrefixDeclaration,
        value: Option<&[u8]>,
        decoder: Decoder,
    ) -> Result<(), NamespaceError> {
        match value.map(|raw| (raw, normalized_namespace(raw, decoder))) {
            None => self.declare_default(element, prefix, None),
            Some((raw, NamespaceName::Raw)) => self.add_default(element, prefix, Namespace(raw)),
            Some((_, NamespaceName::Encoded(name))) => {
                self.add_default(element, prefix, Namespace(&name))
            }
            Some((raw, NamespaceName::AsWritten)) => {
                self.add_default_as_written(element, prefix, Namespace(raw))
            }
            Some((_, NamespaceName::Utf8(name))) => {
                let namespace = Namespace(name.as_bytes());
                self.declare_default(element, prefix, Some((namespace, ValueKind::Utf8)))
            }
        }
    }

    /// [`add_default`](Self::add_default) for a name that
    /// [is as written](Self::is_as_written).
    pub(crate) fn add_default_as_written(
        &mut self,
        element: QName,
        prefix: PrefixDeclaration,
        namespace: Namespace,
    ) -> Result<(), NamespaceError> {
        self.declare_default(element, prefix, Some((namespace, ValueKind::AsWritten)))
    }

    /// Records a default declaration.
    fn declare_default(
        &mut self,
        element: QName,
        prefix: PrefixDeclaration,
        namespace: Option<(Namespace, ValueKind)>,
    ) -> Result<(), NamespaceError> {
        let written = match prefix {
            PrefixDeclaration::Default => b"".as_slice(),
            PrefixDeclaration::Named(prefix) => prefix,
        };
        let defaults = self
            .defaults
            .get_or_insert_default()
            .entry(element.0.to_vec())
            .or_default();
        if !defaults.declared.insert(written.to_vec()) {
            return Ok(());
        }
        let Some((namespace, kind)) = namespace else {
            return Ok(());
        };
        let Some(prefix) = prefix_to_bind(prefix, namespace)? else {
            return Ok(());
        };
        let length = prefix.len() + namespace.0.len();
        // A binding of nothing to nothing is put where it cannot be taken for one
        // past the shared ones.
        let start = if length == 0 { 0 } else { self.shared_end };
        defaults.bindings.push(NamespaceBinding {
            start,
            prefix_len: prefix.len(),
            value_len: namespace.0.len(),
            level: 0,
        });
        if length == 0 {
            return Ok(());
        }
        // Elements may be open already; what they bind moves up to make room.
        let at = self.shared_end;
        self.buffer
            .splice(at..at, prefix.iter().chain(namespace.0).copied());
        self.shared_end += length;
        for binding in self.bindings.iter_mut().filter(|n| n.start >= at) {
            binding.start += length;
        }
        for (values, of) in [
            (&mut self.utf8_values, ValueKind::Utf8),
            (&mut self.written_values, ValueKind::AsWritten),
        ] {
            let place = values.partition_point(|&(start, _)| start < at);
            for value in values.iter_mut().skip(place) {
                value.0 += length;
                value.1 += length;
            }
            if kind == of {
                values.insert(place, (at + prefix.len(), at + length));
            }
        }
        Ok(())
    }

    /// Binds the prefixes that the declarations for `element` supply and its
    /// start tag, whose bindings start at `first`, does not declare. `count` is
    /// how many it does.
    fn push_defaults(
        &mut self,
        element: QName,
        first: usize,
        mut count: usize,
    ) -> Result<(), NamespaceError> {
        let Some(defaults) = self
            .defaults
            .as_ref()
            .and_then(|defaults| defaults.get(element.0))
        else {
            return Ok(());
        };
        let written = first..self.bindings.len();
        for default in &defaults.bindings {
            let buffer = self.buffer.as_slice();
            let prefix = default.prefix(buffer);
            let is_written = self
                .bindings
                .get(written.clone())
                .is_some_and(|written| written.iter().any(|n| n.prefix(buffer) == prefix));
            if is_written {
                continue;
            }
            if count >= self.max_declarations_per_element {
                return Err(NamespaceError::TooManyDeclarations(
                    self.max_declarations_per_element,
                ));
            }
            count += 1;
            self.bindings.push(NamespaceBinding {
                level: self.nesting_level,
                ..default.clone()
            });
        }
        Ok(())
    }

    /// Begins a new scope and adds to it all [namespace bindings] found in the
    /// specified start element.
    ///
    /// The namespace name a declaration binds is its attribute's **normalized**
    /// value: [Namespaces in XML §3] defines it as "the attribute value in the
    /// namespace declaration", which [XML §3.3.3] has already normalized by the
    /// time the value reaches an application. So a declaration written with a
    /// literal tab in it binds a name with a *space* where the tab was, while
    /// one written `urn:a&#9;b` binds a name that still holds the tab — a
    /// character reference stands for the character it names, and is not white
    /// space the algorithm folds. Either way, decoded with
    /// [`decode_namespace`](Self::decode_namespace), the binding is the very
    /// string
    /// [`Attribute::decoded_and_normalized_value`](crate::events::attributes::Attribute::decoded_and_normalized_value)
    /// reports for the same attribute with the decoder of `start`, in every
    /// encoding: one document cannot have two answers. That holds for a value
    /// whose references are character references and the five predefined
    /// entities. A value that refers to an entity the document declares itself,
    /// which only the reader holding the internal subset can replace, is bound
    /// as written, which [`is_as_written`](Self::is_as_written) tells, and so
    /// are bytes that do not decode.
    ///
    /// The binding is kept in the encoding of `start`, like the names it
    /// qualifies, so it is read with the same decoder — the reader's
    /// [`decoder`](crate::reader::Reader::decoder) — unless that encoding cannot
    /// spell it: a value holding a character, perhaps named by a character
    /// reference, that the encoder has no bytes for or writes as another
    /// character is bound as UTF-8, which
    /// [`decode_namespace`](Self::decode_namespace) tells apart.
    ///
    /// The declarations [`add_default`](Self::add_default) supplies for the
    /// element are added too, unless the start tag declares the same prefix.
    ///
    /// [namespace bindings]: https://www.w3.org/TR/xml-names11/#dt-NSDecl
    /// [Namespaces in XML §3]: https://www.w3.org/TR/xml-names11/#ns-decl
    /// [XML §3.3.3]: https://www.w3.org/TR/xml/#AVNormalize
    pub fn push(&mut self, start: &BytesStart) -> Result<(), NamespaceError> {
        // `usize` cannot realistically be exhausted by genuine XML nesting (it
        // would require more open elements than fit in addressable memory),
        // but a caller could still drive `nesting_level` to `usize::MAX`
        // through direct `set_level` manipulation; guard the arithmetic
        // instead of ever wrapping or panicking.
        self.nesting_level = self
            .nesting_level
            .checked_add(1)
            .ok_or(NamespaceError::TooDeeplyNested(usize::MAX))?;
        let first = self.bindings.len();
        let mut count = 0usize;
        for a in start.attributes().with_checks(false) {
            if let Ok(Attribute { key: k, value: v }) = a {
                if let Some(prefix) = k.as_namespace_binding() {
                    if count >= self.max_declarations_per_element {
                        return Err(NamespaceError::TooManyDeclarations(
                            self.max_declarations_per_element,
                        ));
                    }
                    count += 1;
                    match normalized_namespace(&v, start.decoder()) {
                        NamespaceName::Raw => self.add(prefix, Namespace(&v))?,
                        NamespaceName::Encoded(name) => self.add(prefix, Namespace(&name))?,
                        NamespaceName::AsWritten => self.add_as_written(prefix, Namespace(&v))?,
                        NamespaceName::Utf8(name) => {
                            let bound = self.bindings.len();
                            self.add(prefix, Namespace(name.as_bytes()))?;
                            // `add` binds nothing for `xml` bound to its own
                            // namespace, which is ASCII.
                            if self.bindings.len() > bound {
                                let end = self.buffer.len();
                                self.utf8_values.push((end - name.len(), end));
                            }
                        }
                    }
                }
            } else {
                break;
            }
        }
        if self.defaults.is_some() {
            self.push_defaults(start.name(), first, count)?;
        }
        Ok(())
    }

    /// Returns the maximum number of `xmlns` / `xmlns:*` declarations that
    /// [`push`](Self::push) will accept on a single start tag.
    #[inline]
    pub const fn max_declarations_per_element(&self) -> usize {
        self.max_declarations_per_element
    }

    /// Sets the maximum number of `xmlns` / `xmlns:*` declarations that
    /// [`push`](Self::push) will accept on a single start tag. Pass `usize::MAX`
    /// to disable the limit.
    #[inline]
    pub fn set_max_declarations_per_element(&mut self, limit: usize) -> &mut Self {
        self.max_declarations_per_element = limit;
        self
    }

    /// Ends the top-most scope, popping all bindings added by the last call to
    /// [`push`](Self::push) or [`add`](Self::add).
    #[inline]
    pub fn pop(&mut self) {
        self.set_level(self.nesting_level.saturating_sub(1));
    }

    /// Sets the number of [`push`](Self::push) calls not yet followed by a
    /// [`pop`](Self::pop). Setting a value lower than the current [`level`](Self::level)
    /// behaves as if `pop` were called until the level matches.
    ///
    /// ```
    /// # use oxixml_xml::events::BytesStart;
    /// # use oxixml_xml::name::NamespaceResolver;
    /// let mut resolver = NamespaceResolver::default();
    /// assert_eq!(resolver.level(), 0);
    /// resolver.push(&BytesStart::new("tag")).expect("doc example");
    /// assert_eq!(resolver.level(), 1);
    /// resolver.set_level(10);
    /// assert_eq!(resolver.level(), 10);
    /// resolver.pop();
    /// assert_eq!(resolver.level(), 9);
    /// ```
    pub fn set_level(&mut self, level: usize) {
        self.nesting_level = level;
        match self.bindings.iter().rposition(|n| n.level <= level) {
            None => {
                self.buffer.clear();
                self.bindings.clear();
                self.far.clear();
                self.utf8_values.clear();
                self.written_values.clear();
            }
            Some(last_valid_pos) => {
                if let Some(removed) = self.bindings.get(last_valid_pos + 1..)
                    && !removed.is_empty()
                {
                    // What the removed bindings added to the buffer, which the
                    // shared ones did not.
                    let len = removed
                        .iter()
                        .find(|n| n.start >= self.shared_end)
                        .map_or(self.buffer.len(), |n| n.start);
                    // The values bound as UTF-8 or as written that go out of scope
                    // with the bindings: a value bound later in their place is not one.
                    for values in [&mut self.utf8_values, &mut self.written_values] {
                        if !values.is_empty() {
                            let kept = values.partition_point(|&(start, _)| start < len);
                            values.truncate(kept);
                        }
                    }
                    let indexed = *self.far.indexed.get_mut();
                    if indexed != 0 {
                        // The index holds nothing while no more bindings are in
                        // scope than are always searched one by one.
                        let kept = if last_valid_pos < SEARCHED {
                            0
                        } else {
                            last_valid_pos + 1
                        };
                        if kept < indexed {
                            self.far.unindex_from(kept, &self.bindings, &self.buffer);
                        }
                    }
                    self.buffer.truncate(len);
                    self.bindings.truncate(last_valid_pos + 1);
                }
            }
        }
    }

    /// Resolves a potentially qualified **element** or **attribute** name into
    /// _(namespace name, local name)_.
    ///
    /// # Parameters
    /// - `name`: the possibly qualified name to resolve;
    /// - `use_default`: whether to translate an absent prefix to the current
    ///   default namespace. Should be `true` for element names, `false` for
    ///   attribute names.
    #[inline]
    pub fn resolve<'n>(
        &self,
        name: QName<'n>,
        use_default: bool,
    ) -> (ResolveResult<'_>, LocalName<'n>) {
        let (local_name, prefix) = name.decompose();
        (self.resolve_prefix(prefix, use_default), local_name)
    }

    /// Convenience for `resolve(name, true)`, expressing that an element name is
    /// being resolved.
    #[inline]
    pub fn resolve_element<'n>(&self, name: QName<'n>) -> (ResolveResult<'_>, LocalName<'n>) {
        self.resolve(name, true)
    }

    /// Convenience for `resolve(name, false)`, expressing that an attribute name
    /// is being resolved.
    #[inline]
    pub fn resolve_attribute<'n>(&self, name: QName<'n>) -> (ResolveResult<'_>, LocalName<'n>) {
        self.resolve(name, false)
    }

    /// Finds a [namespace name] for a given event, if applicable.
    ///
    /// A namespace is resolved only for [`Start`](Event::Start),
    /// [`Empty`](Event::Empty) and [`End`](Event::End) events; for all other
    /// events [`ResolveResult::Unbound`] is returned.
    ///
    /// [namespace name]: https://www.w3.org/TR/xml-names11/#dt-NSName
    pub fn resolve_event<'i>(&self, event: Event<'i>) -> (ResolveResult<'_>, Event<'i>) {
        use Event::*;

        match event {
            Empty(e) => (self.resolve_prefix(e.name().prefix(), true), Empty(e)),
            Start(e) => (self.resolve_prefix(e.name().prefix(), true), Start(e)),
            End(e) => (self.resolve_prefix(e.name().prefix(), true), End(e)),
            e => (ResolveResult::Unbound, e),
        }
    }

    /// Resolves the given optional prefix (usually obtained from [`QName::prefix`])
    /// into a corresponding namespace.
    pub fn resolve_prefix(&self, prefix: Option<Prefix>, use_default: bool) -> ResolveResult<'_> {
        // With this few bindings in scope, the index holds none of them.
        if self.bindings.len() > SEARCHED {
            return self.resolve_far(prefix, use_default);
        }
        // The buffer is read once, before the search: resolving updates what
        // the resolver knows of its far bindings in place, so the compiler
        // cannot tell that comparing a prefix leaves the fields of `self` as
        // they were, and would read them again for every binding.
        let buffer = self.buffer.as_slice();
        let mut iter = self.bindings.iter().rev();
        match (prefix, use_default) {
            // Attribute name has no explicit prefix -> Unbound.
            (None, false) => ResolveResult::Unbound,
            // Element name has no explicit prefix -> find nearest default binding.
            (None, true) => match iter.find(|n| n.prefix_len == 0) {
                Some(n) => n.namespace(buffer),
                None => ResolveResult::Unbound,
            },
            // Attribute or element name with an explicit prefix.
            (Some(p), _) => match iter.find(|n| n.prefix(buffer) == prefix) {
                Some(n) if n.value_len != 0 => n.namespace(buffer),
                _ => ResolveResult::Unknown(p.into_inner().to_vec()),
            },
        }
    }

    /// [`resolve_prefix`](Self::resolve_prefix) with more bindings in scope
    /// than are always searched one by one.
    #[inline(never)]
    fn resolve_far(&self, prefix: Option<Prefix>, use_default: bool) -> ResolveResult<'_> {
        // The prefixes `xml` and `xmlns` are bound once, outermost, and never
        // again: `add` refuses to bind them to anything else.
        match prefix.map(Prefix::into_inner) {
            Some(b"xml") => return ResolveResult::Bound(RESERVED_NAMESPACE_XML.1),
            Some(b"xmlns") => return ResolveResult::Bound(RESERVED_NAMESPACE_XMLNS.1),
            _ => {}
        }
        // Read once, as in `resolve_prefix`.
        let buffer = self.buffer.as_slice();
        match (prefix, use_default) {
            (None, false) => ResolveResult::Unbound,
            (None, true) => match self.innermost_far(None, |n| n.prefix_len == 0) {
                Some(n) => n.namespace(buffer),
                None => ResolveResult::Unbound,
            },
            (Some(p), _) => {
                match self.innermost_far(Some(p.into_inner()), |n| n.prefix(buffer) == prefix) {
                    Some(n) if n.value_len != 0 => n.namespace(buffer),
                    _ => ResolveResult::Unknown(p.into_inner().to_vec()),
                }
            }
        }
    }

    /// The innermost binding of `prefix`, or of the default namespace for
    /// `None`, which `is_it` tells apart: the answer searching the bindings
    /// from the innermost one outwards gives.
    ///
    /// The bindings the index does not hold are searched, and then, until
    /// [`SEARCHED`] have been, those it holds; only a binding further out than
    /// that is found through the index.
    fn innermost_far(
        &self,
        prefix: Option<&[u8]>,
        is_it: impl Fn(&NamespaceBinding) -> bool,
    ) -> Option<&NamespaceBinding> {
        let indexed = self.far.indexed().min(self.bindings.len());
        let (held, unheld) = self.bindings.split_at(indexed);
        // The innermost bindings are searched as they are when no more are in
        // scope, and so are those beyond them while there are fewer than the
        // index takes in: only a search past more than that is counted.
        let (further, near) = unheld.split_at(unheld.len().saturating_sub(SEARCHED));
        if let Some(binding) = near.iter().rev().find(|n| is_it(n)) {
            return Some(binding);
        }
        if further.len() < SEARCHED {
            if let Some(binding) = further.iter().rev().find(|n| is_it(n)) {
                return Some(binding);
            }
        } else {
            let found = further.iter().rposition(&is_it);
            let searched = near.len() + found.map_or(further.len(), |at| further.len() - at);
            self.far.count(searched, &self.bindings, &self.buffer);
            if let Some(at) = found {
                return further.get(at);
            }
        }
        if held.is_empty() {
            return None;
        }
        // The index may just have taken in bindings it did not hold when the
        // search began; those were searched already.
        let near = SEARCHED.saturating_sub(unheld.len()).min(held.len());
        let near = &held[held.len() - near..];
        if let Some(at) = near.iter().rposition(is_it) {
            return near.get(at);
        }
        // The innermost binding of the prefix the index holds is further out
        // than every binding searched above, none of which is one.
        let at = self.far.innermost(prefix, &self.bindings, &self.buffer)?;
        self.bindings.get(at)
    }

    /// Decodes `namespace`, a namespace name this resolver resolved a prefix
    /// to or listed among its [`bindings`](Self::bindings), with `decoder`, the
    /// decoder of the document the bindings were read from — the reader's
    /// [`decoder`](crate::reader::Reader::decoder).
    ///
    /// A name [`push`](Self::push) bound is in the encoding of the document,
    /// except one that encoding cannot spell, which is bound as UTF-8 (see
    /// [`Namespace::into_inner`]): this method tells the two apart, so that the
    /// name it gives is the one the UTF-8 form of the document binds, in every
    /// encoding. Any other slice, such as a binding made by [`add`](Self::add)
    /// or one of the reserved `xml` and `xmlns` namespaces, is decoded with
    /// `decoder`.
    ///
    /// ```
    /// use oxixml_xml::events::Event;
    /// use oxixml_xml::name::{QName, ResolveResult};
    /// use oxixml_xml::reader::NsReader;
    ///
    /// // ISO-8859-1 has no representation for U+4E2D.
    /// let xml = b"<?xml version='1.0' encoding='ISO-8859-1'?><p:e xmlns:p='urn:&#x4e2d;'/>";
    /// let mut reader = NsReader::from_reader(&xml[..]);
    /// let mut buf = Vec::new();
    /// let name = loop {
    ///     match reader.read_event_into(&mut buf).expect("doc example") {
    ///         Event::Empty(element) => break element.name().as_ref().to_vec(),
    ///         Event::Eof => panic!("doc example"),
    ///         _ => {}
    ///     }
    /// };
    /// let ResolveResult::Bound(namespace) = reader.resolve_element(QName(&name)).0 else {
    ///     panic!("doc example");
    /// };
    /// let decoded = reader.resolver().decode_namespace(namespace, reader.decoder());
    /// assert_eq!(decoded.expect("doc example"), "urn:\u{4e2d}");
    /// ```
    ///
    /// # Errors
    ///
    /// Fails as [`Decoder::decode`] does, when bytes in the encoding of the
    /// document do not decode.
    #[inline]
    pub fn decode_namespace<'ns>(
        &self,
        namespace: Namespace<'ns>,
        decoder: Decoder,
    ) -> Result<Cow<'ns, str>, EncodingError> {
        let bytes = namespace.into_inner();
        // Only a document that is not UTF-8 has values bound as UTF-8: for any
        // other, this costs what decoding does.
        if !self.utf8_values.is_empty() && self.is_utf8_value(bytes) {
            // The bytes of the `String` `push` bound, which this borrows.
            return Ok(String::from_utf8_lossy(bytes));
        }
        decoder.decode(bytes)
    }

    /// Whether `bytes` is a value [`push`](Self::push) bound as UTF-8, which is
    /// told by where in `buffer` it is.
    #[inline(never)]
    fn is_utf8_value(&self, bytes: &[u8]) -> bool {
        self.is_among(&self.utf8_values, bytes)
    }

    /// Whether `bytes` is one of `values`, places in `buffer`.
    fn is_among(&self, values: &[(usize, usize)], bytes: &[u8]) -> bool {
        let start = bytes
            .as_ptr()
            .addr()
            .wrapping_sub(self.buffer.as_ptr().addr());
        values
            .binary_search(&(start, start.wrapping_add(bytes.len())))
            .is_ok()
    }

    /// Whether `namespace`, a namespace name this resolver resolved a prefix to
    /// or listed among its [`bindings`](Self::bindings), is what the document
    /// wrote rather than the normalized value of the declaration: whether it
    /// holds a reference that is still to be replaced.
    ///
    /// That is so when [`push`](Self::push) met a reference to an entity other
    /// than the five that XML predefines. An `&` in any other name is that
    /// character, and what follows it is not a reference, though it may look
    /// like one.
    ///
    /// ```
    /// use oxixml_xml::events::BytesStart;
    /// use oxixml_xml::name::{NamespaceResolver, ResolveResult};
    ///
    /// let is_as_written = |declaration: &str| {
    ///     let mut resolver = NamespaceResolver::default();
    ///     let start = BytesStart::from_content(format!("e xmlns='{declaration}'"), 1);
    ///     resolver.push(&start).expect("few declarations");
    ///     let ResolveResult::Bound(namespace) = resolver.resolve_element(start.name()).0 else {
    ///         panic!("the default namespace is declared");
    ///     };
    ///     resolver.is_as_written(namespace)
    /// };
    /// assert!(is_as_written("urn:?a&amp;b;c&entity;"));
    /// // The name is `urn:?a&b;c`.
    /// assert!(!is_as_written("urn:?a&amp;b;c"));
    /// ```
    #[inline]
    pub fn is_as_written(&self, namespace: Namespace<'_>) -> bool {
        !self.written_values.is_empty()
            && self.is_among(&self.written_values, namespace.into_inner())
    }

    /// Returns all the bindings currently in effect except the default `xml` and
    /// `xmlns` bindings.
    ///
    /// ```
    /// # use oxixml_xml::events::BytesStart;
    /// # use oxixml_xml::name::{Namespace, NamespaceResolver, PrefixDeclaration};
    /// let mut resolver = NamespaceResolver::default();
    /// assert_eq!(resolver.bindings().collect::<Vec<_>>(), vec![]);
    ///
    /// resolver.push(&BytesStart::from_content("a xmlns=\"a1\" xmlns:a=\"a2\"", 1)).expect("doc example");
    /// assert_eq!(resolver.bindings().collect::<Vec<_>>(), vec![
    ///     (PrefixDeclaration::Default, Namespace(b"a1")),
    ///     (PrefixDeclaration::Named(b"a"), Namespace(b"a2")),
    /// ]);
    /// ```
    #[inline]
    pub const fn bindings(&self) -> NamespaceBindingsIter<'_> {
        NamespaceBindingsIter {
            resolver: self,
            // Skip the two default namespaces `xml:` and `xmlns:`.
            cursor: 2,
        }
    }

    /// Returns all the bindings on the specified `level`, including the default
    /// `xml` and `xmlns` bindings (which live at level 0).
    pub const fn bindings_of(&self, level: usize) -> NamespaceBindingsOfLevelIter<'_> {
        NamespaceBindingsOfLevelIter {
            resolver: self,
            cursor: 0,
            level,
        }
    }

    /// Returns the number of [`push`](Self::push) calls not yet followed by a
    /// [`pop`](Self::pop).
    pub const fn level(&self) -> usize {
        self.nesting_level
    }
}

////////////////////////////////////////////////////////////////////////////////////////////////////

/// Iterator over the currently declared namespace bindings, yielding
/// _(prefix, namespace)_ pairs. See [`NamespaceResolver::bindings`].
#[derive(Debug, Clone)]
pub struct NamespaceBindingsIter<'a> {
    resolver: &'a NamespaceResolver,
    cursor: usize,
}

impl<'a> Iterator for NamespaceBindingsIter<'a> {
    type Item = (PrefixDeclaration<'a>, Namespace<'a>);

    fn next(&mut self) -> Option<(PrefixDeclaration<'a>, Namespace<'a>)> {
        while let Some(binding) = self.resolver.bindings.get(self.cursor) {
            let position = self.cursor;
            self.cursor += 1;

            // Skip a binding whose prefix was overridden by a later binding.
            let resolver = self.resolver;
            let buffer = resolver.buffer.as_slice();
            let prefix = binding.prefix(buffer);
            let later = |from: usize| {
                resolver
                    .bindings
                    .get(from..)
                    .is_some_and(|later| later.iter().any(|ne| prefix == ne.prefix(buffer)))
            };
            // The index is asked only about a binding it holds.
            let indexed = resolver.far.indexed().min(resolver.bindings.len());
            let overridden = if position < indexed {
                let index = resolver
                    .far
                    .index
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                match &*index {
                    Some(index) => {
                        index.innermost(
                            prefix.map(Prefix::into_inner),
                            &resolver.bindings[..indexed],
                            buffer,
                        ) != Some(position)
                            || later(indexed)
                    }
                    None => later(self.cursor),
                }
            } else {
                later(self.cursor)
            };
            if overridden {
                continue;
            }
            if let ResolveResult::Bound(namespace) = binding.namespace(buffer) {
                let prefix = match prefix {
                    Some(Prefix(prefix)) => PrefixDeclaration::Named(prefix),
                    None => PrefixDeclaration::Default,
                };
                return Some((prefix, namespace));
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.resolver.bindings.len() - self.cursor))
    }
}

impl<'a> FusedIterator for NamespaceBindingsIter<'a> {}

/// Iterator over the namespace bindings on a specific level, yielding
/// _(prefix, namespace)_ pairs. See [`NamespaceResolver::bindings_of`].
#[derive(Debug, Clone)]
pub struct NamespaceBindingsOfLevelIter<'a> {
    resolver: &'a NamespaceResolver,
    cursor: usize,
    level: usize,
}

impl<'a> Iterator for NamespaceBindingsOfLevelIter<'a> {
    type Item = (PrefixDeclaration<'a>, Namespace<'a>);

    fn next(&mut self) -> Option<(PrefixDeclaration<'a>, Namespace<'a>)> {
        while let Some(binding) = self.resolver.bindings.get(self.cursor) {
            self.cursor += 1;
            if binding.level < self.level {
                continue;
            }
            if binding.level > self.level {
                break;
            }

            if let ResolveResult::Bound(namespace) = binding.namespace(&self.resolver.buffer) {
                let prefix = match binding.prefix(&self.resolver.buffer) {
                    Some(Prefix(prefix)) => PrefixDeclaration::Named(prefix),
                    None => PrefixDeclaration::Default,
                };
                return Some((prefix, namespace));
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.resolver.bindings.len() - self.cursor))
    }
}

impl<'a> FusedIterator for NamespaceBindingsOfLevelIter<'a> {}

#[cfg(test)]
mod tests;
