//! Keys, and how a decryptor finds the right one.
//!
//! # Where the key comes from
//!
//! Decrypting an `EncryptedData` needs a *content-encryption key*, and XML Encryption offers
//! several ways for the document to say which one:
//!
//! * nothing at all — the recipient is expected to know, out of band;
//! * a `ds:KeyName`, naming a key the recipient already holds;
//! * an `xenc:EncryptedKey` carrying the content-encryption key itself, protected either by a
//!   shared *key-encryption key* (AES Key Wrap) or by the recipient's public key (RSA);
//! * a `ds:RetrievalMethod` pointing at an `EncryptedKey` elsewhere in the same document.
//!
//! [`KeyResolver`] is the hook for all of that, and [`KeyStore`] is an implementation that
//! handles every case above, recursively — an `EncryptedKey` may itself have a `KeyInfo` naming
//! the key-encryption key that protects it.
//!
//! # Trust
//!
//! A `KeyInfo` is **attacker-controlled data**. [`KeyStore`] therefore never *learns* a key from
//! a document: it only ever looks one up among the keys the application registered. A
//! `ds:KeyName` that is not in the store is [`EncError::KeyNotFound`], never a fallback to some
//! other key. A `ds:RetrievalMethod` is followed only when it is a same-document reference
//! (`URI="#id"`), because following an external one would fetch attacker-chosen URLs.
//!
//! # Example
//!
//! ```
//! use oxixml_enc::key::{KeyStore, SymmetricKey};
//!
//! let store = KeyStore::new()
//!     .with_named_key("session-2026", SymmetricKey::new(vec![0x11; 32]))
//!     .with_named_key_encryption_key("kek", SymmetricKey::new(vec![0x22; 32]));
//! assert!(store.named_key("session-2026").is_some());
//! assert!(store.named_key("nope").is_none());
//! ```

use std::collections::BTreeMap;
use std::hint::black_box;

use oxixml_dom::{Document, NodeId, NodeKind};

use crate::algorithm::XMLENC_NS;
use crate::cipher;
use crate::crypto::rsa::RsaPrivateKey;
use crate::error::{EncError, Result};
use crate::model::{EncryptedKey, EncryptionMethod, KeyInfo, KeyInfoItem};
use crate::random::RandomSource;

/// Symmetric key material.
///
/// The octets are zeroed when the value is dropped and never appear in its [`Debug`] output.
/// Both are hygiene, not guarantees: a `SymmetricKey` that was moved leaves its old bytes
/// behind, and nothing stops the allocator or the optimizer from keeping a copy.
#[derive(Clone, PartialEq, Eq)]
pub struct SymmetricKey {
    octets: Vec<u8>,
}

impl core::fmt::Debug for SymmetricKey {
    /// Prints the length and nothing else.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SymmetricKey")
            .field("len", &self.octets.len())
            .finish_non_exhaustive()
    }
}

impl Drop for SymmetricKey {
    fn drop(&mut self) {
        self.octets.fill(0);
        let _ = black_box(&self.octets);
    }
}

impl SymmetricKey {
    /// Takes ownership of `octets` as key material.
    #[must_use]
    pub fn new(octets: Vec<u8>) -> Self {
        Self { octets }
    }

    /// Draws `len` octets from `rng` as a fresh key.
    ///
    /// # Errors
    ///
    /// Returns [`EncError::Entropy`] when the random source fails.
    pub fn generate(len: usize, rng: &mut dyn RandomSource) -> Result<Self> {
        let mut octets = vec![0u8; len];
        rng.fill(&mut octets)?;
        Ok(Self { octets })
    }

    /// Returns the key material.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.octets
    }

    /// Returns the key length in octets.
    #[must_use]
    pub fn len(&self) -> usize {
        self.octets.len()
    }

    /// Returns `true` when the key is empty, which no algorithm accepts.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.octets.is_empty()
    }
}

/// The information a [`KeyResolver`] gets to work with.
#[derive(Debug, Clone, Copy)]
pub struct KeyContext<'a> {
    /// The document the structure lives in, so that same-document references can be followed.
    pub document: &'a Document,
    /// The `EncryptionMethod` of the `EncryptedData` or `EncryptedKey` being decrypted.
    pub encryption_method: Option<&'a EncryptionMethod>,
    /// The `ds:KeyInfo` of the structure being decrypted.
    pub key_info: Option<&'a KeyInfo>,
    /// The key length the algorithm needs, when it is known.
    pub expected_key_len: Option<usize>,
}

/// Finds the content-encryption key for a structure being decrypted.
pub trait KeyResolver {
    /// Returns the key to decrypt with.
    ///
    /// # Errors
    ///
    /// Returns [`EncError::KeyNotFound`] when no key is available, and any error the
    /// implementation hits while unwrapping one.
    fn resolve(&self, context: &KeyContext<'_>) -> Result<SymmetricKey>;
}

impl<T: KeyResolver + ?Sized> KeyResolver for &T {
    fn resolve(&self, context: &KeyContext<'_>) -> Result<SymmetricKey> {
        (**self).resolve(context)
    }
}

/// A resolver that always answers with the same key.
///
/// This is the right choice when the key is agreed out of band and the document's `KeyInfo`, if
/// any, is not consulted.
#[derive(Debug, Clone)]
pub struct StaticKey {
    key: SymmetricKey,
}

impl StaticKey {
    /// Wraps `key` as a resolver.
    #[must_use]
    pub fn new(key: SymmetricKey) -> Self {
        Self { key }
    }
}

impl KeyResolver for StaticKey {
    fn resolve(&self, _context: &KeyContext<'_>) -> Result<SymmetricKey> {
        Ok(self.key.clone())
    }
}

/// A private key that can open an `EncryptedKey`.
#[derive(Debug, Clone)]
pub enum KeyDecryptionKey {
    /// A shared key-encryption key, for the `kw-aes*` algorithms.
    Symmetric(SymmetricKey),
    /// An RSA private key, for the `rsa-*` key-transport algorithms.
    Rsa(Box<RsaPrivateKey>),
}

impl From<SymmetricKey> for KeyDecryptionKey {
    fn from(key: SymmetricKey) -> Self {
        Self::Symmetric(key)
    }
}

impl From<RsaPrivateKey> for KeyDecryptionKey {
    fn from(key: RsaPrivateKey) -> Self {
        Self::Rsa(Box::new(key))
    }
}

/// A registry of the keys an application holds, and the resolution rules of XMLEnc §3.5.
///
/// See the [module documentation](self) for the trust model. In short: the store answers only
/// with keys that were registered, and never derives one from the document.
#[derive(Debug, Clone, Default)]
pub struct KeyStore {
    /// Content-encryption keys, by `ds:KeyName`.
    named_keys: BTreeMap<String, SymmetricKey>,
    /// Key-decryption keys, by the `ds:KeyName` inside an `EncryptedKey`'s own `KeyInfo`.
    named_key_encryption_keys: BTreeMap<String, KeyDecryptionKey>,
    /// The content-encryption key to use when the document names none.
    default_key: Option<SymmetricKey>,
    /// The key-decryption key to use when an `EncryptedKey` names none.
    default_key_encryption_key: Option<KeyDecryptionKey>,
}

impl KeyStore {
    /// Returns an empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a content-encryption key under a `ds:KeyName`.
    #[must_use]
    pub fn with_named_key(mut self, name: impl Into<String>, key: SymmetricKey) -> Self {
        self.named_keys.insert(name.into(), key);
        self
    }

    /// Registers a key-decryption key under a `ds:KeyName`.
    #[must_use]
    pub fn with_named_key_encryption_key(
        mut self,
        name: impl Into<String>,
        key: impl Into<KeyDecryptionKey>,
    ) -> Self {
        self.named_key_encryption_keys
            .insert(name.into(), key.into());
        self
    }

    /// Registers the content-encryption key to use when the document names none.
    #[must_use]
    pub fn with_default_key(mut self, key: SymmetricKey) -> Self {
        self.default_key = Some(key);
        self
    }

    /// Registers the key-decryption key to use when an `EncryptedKey` names none.
    #[must_use]
    pub fn with_default_key_encryption_key(mut self, key: impl Into<KeyDecryptionKey>) -> Self {
        self.default_key_encryption_key = Some(key.into());
        self
    }

    /// Returns a registered content-encryption key by name.
    #[must_use]
    pub fn named_key(&self, name: &str) -> Option<&SymmetricKey> {
        self.named_keys.get(name)
    }

    /// Returns a registered key-decryption key by name.
    #[must_use]
    pub fn named_key_encryption_key(&self, name: &str) -> Option<&KeyDecryptionKey> {
        self.named_key_encryption_keys.get(name)
    }

    /// Opens an `EncryptedKey` and returns the key material it carries.
    ///
    /// # Errors
    ///
    /// Returns [`EncError::InvalidStructure`] when the `EncryptedKey` has no
    /// `EncryptionMethod`, [`EncError::UnsupportedAlgorithm`] when it names an algorithm this
    /// crate does not implement, [`EncError::KeyNotFound`] when the key that protects it is not
    /// registered, and [`EncError::DecryptionFailed`] when it does not open.
    pub fn open_encrypted_key(&self, key: &EncryptedKey) -> Result<SymmetricKey> {
        let method = key.common.encryption_method.as_ref().ok_or_else(|| {
            EncError::InvalidStructure(
                "an `xenc:EncryptedKey` needs an `EncryptionMethod` to be opened".to_owned(),
            )
        })?;
        let ciphertext = key.common.ciphertext()?;
        let protector = self.key_decryption_key(key)?;

        if let Some(algorithm) = method.key_wrap_algorithm() {
            let KeyDecryptionKey::Symmetric(kek) = &protector else {
                return Err(EncError::KeyNotFound(format!(
                    "`{}` needs a symmetric key-encryption key",
                    method.algorithm
                )));
            };
            return cipher::unwrap_key(algorithm, kek, ciphertext);
        }

        if let Some(algorithm) = method.key_transport_algorithm() {
            let KeyDecryptionKey::Rsa(private) = &protector else {
                return Err(EncError::KeyNotFound(format!(
                    "`{}` needs an RSA private key",
                    method.algorithm
                )));
            };
            let params = method.oaep_parameters()?;
            return cipher::untransport_key(algorithm, private, ciphertext, &params);
        }

        Err(EncError::UnsupportedAlgorithm(method.algorithm.clone()))
    }

    /// Picks the key that protects `key`, from its own `ds:KeyName` or from the default.
    fn key_decryption_key(&self, key: &EncryptedKey) -> Result<KeyDecryptionKey> {
        if let Some(name) = key.common.key_info.as_ref().and_then(KeyInfo::key_name) {
            return self
                .named_key_encryption_keys
                .get(name)
                .cloned()
                .ok_or_else(|| EncError::KeyNotFound(format!("the key named `{name}`")));
        }
        if let Some(recipient) = &key.recipient {
            if let Some(found) = self.named_key_encryption_keys.get(recipient) {
                return Ok(found.clone());
            }
        }
        self.default_key_encryption_key
            .clone()
            .ok_or_else(|| EncError::KeyNotFound("an unnamed key-encryption key".to_owned()))
    }
}

impl KeyResolver for KeyStore {
    fn resolve(&self, context: &KeyContext<'_>) -> Result<SymmetricKey> {
        let Some(key_info) = context.key_info else {
            return self.default_key.clone().ok_or_else(|| {
                EncError::KeyNotFound("a structure with no `ds:KeyInfo`".to_owned())
            });
        };

        // The order matters: a carried key beats a name, because it is more specific, and a
        // retrieval method is followed only when nothing more direct is present.
        for item in &key_info.items {
            if let KeyInfoItem::EncryptedKey(encrypted) = item {
                return self.open_encrypted_key(encrypted);
            }
        }
        for item in &key_info.items {
            if let KeyInfoItem::KeyName(name) = item {
                return self
                    .named_keys
                    .get(name)
                    .cloned()
                    .ok_or_else(|| EncError::KeyNotFound(format!("the key named `{name}`")));
            }
        }
        for item in &key_info.items {
            if let KeyInfoItem::RetrievalMethod { uri, .. } = item {
                let encrypted = resolve_same_document_encrypted_key(context.document, uri)?;
                return self.open_encrypted_key(&encrypted);
            }
        }

        self.default_key
            .clone()
            .ok_or_else(|| EncError::KeyNotFound("a `ds:KeyInfo` with no usable child".to_owned()))
    }
}

/// Follows a same-document `ds:RetrievalMethod` to an `xenc:EncryptedKey`.
///
/// Only a bare fragment reference (`#id`) is followed. Anything else — an absolute URL, a
/// relative path, a fragment with an XPointer expression — is rejected rather than fetched; see
/// the [module documentation](self).
fn resolve_same_document_encrypted_key(doc: &Document, uri: &str) -> Result<EncryptedKey> {
    let Some(id) = uri.strip_prefix('#') else {
        return Err(EncError::KeyNotFound(format!(
            "the retrieval method `{uri}`, which is not a same-document reference"
        )));
    };
    if id.is_empty() || id.contains(['(', ')', '/']) {
        return Err(EncError::KeyNotFound(format!(
            "the retrieval method `{uri}`, whose fragment is not a bare identifier"
        )));
    }

    // `get_element_by_id` only knows about attributes a DTD or `xml:id` declared as IDs, which a
    // non-validating parse of an XML Encryption document has not seen. Fall back to scanning
    // for an `Id` attribute, which the XML Encryption schema declares as type `ID`.
    //
    // The scan skips detached nodes. The arena keeps a removed subtree alive so that its
    // identifiers stay valid, and an `EncryptedKey` that a previous decryption detached is no
    // longer part of the document — resolving a reference to one would let a stale structure
    // answer for a live one.
    let found = doc
        .get_element_by_id(id)
        .filter(|node| is_encrypted_key(doc, *node))
        .or_else(|| {
            doc.nodes_in_document_order().into_iter().find(|node| {
                doc.tree_root(*node) == Some(doc.root())
                    && is_encrypted_key(doc, *node)
                    && doc.get_attribute(*node, "Id") == Some(id)
            })
        });

    let node = found.ok_or_else(|| {
        EncError::KeyNotFound(format!("an `xenc:EncryptedKey` with `Id=\"{id}\"`"))
    })?;
    EncryptedKey::parse(doc, node)
}

/// Returns `true` when `node` is an `xenc:EncryptedKey` element.
fn is_encrypted_key(doc: &Document, node: NodeId) -> bool {
    doc.kind(node) == Some(NodeKind::Element)
        && doc.element(node).is_some_and(|data| {
            data.namespace_uri() == Some(XMLENC_NS) && data.local_name() == EncryptedKey::LOCAL_NAME
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::algorithm::KeyWrap;
    use crate::model::EncryptionMethod;
    use crate::random::FixedRandom;

    fn empty_document() -> Document {
        Document::new()
    }

    fn context<'a>(doc: &'a Document, key_info: Option<&'a KeyInfo>) -> KeyContext<'a> {
        KeyContext {
            document: doc,
            encryption_method: None,
            key_info,
            expected_key_len: None,
        }
    }

    #[test]
    fn a_generated_key_has_the_requested_length() -> Result<()> {
        let key = SymmetricKey::generate(24, &mut FixedRandom::new(&[0x7f]))?;
        assert_eq!(key.len(), 24);
        assert!(!key.is_empty());
        assert_eq!(key.as_bytes(), &[0x7f; 24]);
        Ok(())
    }

    #[test]
    fn debug_does_not_leak_key_material() {
        let key = SymmetricKey::new(vec![0xab; 16]);
        let rendered = format!("{key:?}");
        assert!(rendered.contains("16"), "{rendered}");
        assert!(!rendered.contains("171"), "{rendered}");
        assert!(!rendered.contains("ab"), "{rendered}");
    }

    #[test]
    fn a_static_resolver_ignores_the_key_info() -> Result<()> {
        let doc = empty_document();
        let resolver = StaticKey::new(SymmetricKey::new(vec![1, 2, 3]));
        let info = KeyInfo::with_key_name("irrelevant");
        assert_eq!(
            resolver.resolve(&context(&doc, Some(&info)))?.as_bytes(),
            &[1, 2, 3]
        );
        Ok(())
    }

    #[test]
    fn a_named_key_is_found_and_an_unknown_one_is_not() -> Result<()> {
        let doc = empty_document();
        let store = KeyStore::new().with_named_key("k", SymmetricKey::new(vec![9; 16]));
        let found = KeyInfo::with_key_name("k");
        assert_eq!(store.resolve(&context(&doc, Some(&found)))?.len(), 16);

        let missing = KeyInfo::with_key_name("other");
        assert!(matches!(
            store.resolve(&context(&doc, Some(&missing))),
            Err(EncError::KeyNotFound(_))
        ));
        Ok(())
    }

    #[test]
    fn an_absent_key_info_falls_back_to_the_default() -> Result<()> {
        let doc = empty_document();
        let store = KeyStore::new().with_default_key(SymmetricKey::new(vec![4; 32]));
        assert_eq!(store.resolve(&context(&doc, None))?.len(), 32);

        let empty = KeyStore::new();
        assert!(matches!(
            empty.resolve(&context(&doc, None)),
            Err(EncError::KeyNotFound(_))
        ));
        Ok(())
    }

    #[test]
    fn a_wrapped_key_is_unwrapped_with_the_named_kek() -> Result<()> {
        let kek = SymmetricKey::new(vec![0x31; 32]);
        let cek = SymmetricKey::new(vec![0x42; 16]);
        let wrapped = cipher::wrap_key(KeyWrap::Aes256, &kek, &cek)?;

        let mut encrypted = EncryptedKey::new(wrapped);
        encrypted.common.encryption_method = Some(EncryptionMethod::key_wrap(KeyWrap::Aes256));
        encrypted.common.key_info = Some(KeyInfo::with_key_name("kek"));

        let store = KeyStore::new().with_named_key_encryption_key("kek", kek);
        assert_eq!(
            store.open_encrypted_key(&encrypted)?.as_bytes(),
            &[0x42; 16]
        );

        // Without the key-encryption key registered, the lookup fails rather than guessing.
        assert!(matches!(
            KeyStore::new().open_encrypted_key(&encrypted),
            Err(EncError::KeyNotFound(_))
        ));
        Ok(())
    }

    #[test]
    fn an_encrypted_key_without_a_method_cannot_be_opened() {
        let encrypted = EncryptedKey::new(vec![0; 24]);
        let store =
            KeyStore::new().with_default_key_encryption_key(SymmetricKey::new(vec![0x31; 32]));
        assert!(matches!(
            store.open_encrypted_key(&encrypted),
            Err(EncError::InvalidStructure(_))
        ));
    }

    #[test]
    fn an_unknown_key_protection_algorithm_is_reported() {
        let mut encrypted = EncryptedKey::new(vec![0; 24]);
        encrypted.common.encryption_method = Some(EncryptionMethod::new("urn:example:wrap"));
        let store =
            KeyStore::new().with_default_key_encryption_key(SymmetricKey::new(vec![0x31; 32]));
        assert!(matches!(
            store.open_encrypted_key(&encrypted),
            Err(EncError::UnsupportedAlgorithm(_))
        ));
    }

    #[test]
    fn a_symmetric_key_is_refused_where_rsa_is_required() {
        use crate::algorithm::KeyTransport;
        let mut encrypted = EncryptedKey::new(vec![0; 128]);
        encrypted.common.encryption_method =
            Some(EncryptionMethod::key_transport(KeyTransport::RsaOaep));
        let store =
            KeyStore::new().with_default_key_encryption_key(SymmetricKey::new(vec![0x31; 32]));
        assert!(matches!(
            store.open_encrypted_key(&encrypted),
            Err(EncError::KeyNotFound(_))
        ));
    }

    #[test]
    fn only_same_document_retrieval_methods_are_followed() {
        let doc = empty_document();
        for uri in [
            "http://example.org/keys#k",
            "keys.xml#k",
            "#",
            "#xpointer(id('k'))",
        ] {
            assert!(
                matches!(
                    resolve_same_document_encrypted_key(&doc, uri),
                    Err(EncError::KeyNotFound(_))
                ),
                "`{uri}` should not be followed"
            );
        }
    }

    #[test]
    fn a_retrieval_method_finds_the_encrypted_key_by_id() -> Result<()> {
        let kek = SymmetricKey::new(vec![0x10; 16]);
        let cek = SymmetricKey::new(vec![0x20; 16]);
        let wrapped = cipher::wrap_key(KeyWrap::Aes128, &kek, &cek)?;
        let mut carried = EncryptedKey::new(wrapped);
        carried.common.id = Some("ek1".into());
        carried.common.encryption_method = Some(EncryptionMethod::key_wrap(KeyWrap::Aes128));

        let mut doc = oxixml_dom::build::parse_str("<root/>")?;
        let root = doc.document_element().expect("a root");
        carried.write_into(&mut doc, Some(root))?;

        let store = KeyStore::new().with_default_key_encryption_key(kek);
        let info = KeyInfo {
            id: None,
            items: vec![KeyInfoItem::RetrievalMethod {
                uri: "#ek1".into(),
                type_uri: None,
            }],
        };
        assert_eq!(
            store.resolve(&context(&doc, Some(&info)))?.as_bytes(),
            &[0x20; 16]
        );

        // A dangling reference is an error, not a fallback.
        let dangling = KeyInfo {
            id: None,
            items: vec![KeyInfoItem::RetrievalMethod {
                uri: "#nope".into(),
                type_uri: None,
            }],
        };
        assert!(matches!(
            store.resolve(&context(&doc, Some(&dangling))),
            Err(EncError::KeyNotFound(_))
        ));
        Ok(())
    }

    #[test]
    fn a_key_info_with_nothing_usable_falls_back_to_the_default() -> Result<()> {
        let doc = empty_document();
        let store = KeyStore::new().with_default_key(SymmetricKey::new(vec![7; 16]));
        let info = KeyInfo {
            id: None,
            items: vec![KeyInfoItem::Other(crate::model::XmlFragment::Element(
                "<x/>".into(),
            ))],
        };
        assert_eq!(store.resolve(&context(&doc, Some(&info)))?.len(), 16);
        Ok(())
    }

    #[test]
    fn the_recipient_attribute_can_select_a_key() -> Result<()> {
        let kek = SymmetricKey::new(vec![0x51; 16]);
        let cek = SymmetricKey::new(vec![0x52; 16]);
        let wrapped = cipher::wrap_key(KeyWrap::Aes128, &kek, &cek)?;
        let mut encrypted = EncryptedKey::new(wrapped).with_recipient("alice");
        encrypted.common.encryption_method = Some(EncryptionMethod::key_wrap(KeyWrap::Aes128));

        let store = KeyStore::new().with_named_key_encryption_key("alice", kek);
        assert_eq!(
            store.open_encrypted_key(&encrypted)?.as_bytes(),
            &[0x52; 16]
        );
        Ok(())
    }
}
