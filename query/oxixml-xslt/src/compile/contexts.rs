//! [`Contexts`] — what the environments of one compilation share.
//!
//! A static context is a table of namespaces and a whole function library. Most elements of a
//! stylesheet see exactly the bindings their neighbours see, and every compiled expression keeps
//! the context it was compiled against, so the environments hand out one context for equal
//! settings instead of one per element.

use crate::compile::FunctionSignature;
use crate::run::functions;
use oxixml_fn::FunctionRegistry;
use oxixml_infoset::memory::Held;
use oxixml_xpath::{HostSignatures, StaticContext};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// The namespace bindings of an element, shared by the environments that did not change them.
pub(super) type Namespaces = Arc<BTreeMap<String, String>>;

/// The contexts, libraries and namespace tables a compilation has built so far.
#[derive(Debug, Default)]
pub(crate) struct Contexts {
    libraries: Vec<Library>,
    contexts: HashMap<ContextKey, Arc<StaticContext>>,
    prefixes: HashMap<Namespaces, Arc<Vec<(String, String)>>>,
    /// What the compiled stylesheet takes, beside its expressions, which count by themselves.
    pub(super) held: Held,
}

/// Everything about an environment that its static context depends on.
#[derive(Debug, PartialEq, Eq, Hash)]
pub(super) struct ContextKey {
    pub(super) namespaces: Namespaces,
    pub(super) default_element_namespace: Option<Arc<str>>,
    pub(super) default_collation: Option<Arc<str>>,
    pub(super) base_uri: Option<Arc<str>>,
    pub(super) xslt10_behavior: bool,
    pub(super) module_is_xslt10: bool,
    /// The [`Library::index`] of the library.
    pub(super) library: usize,
}

/// The function library made for one set of stylesheet functions and one set of host functions.
pub(super) struct Library {
    user: Arc<Vec<FunctionSignature>>,
    host: Option<Arc<FunctionRegistry>>,
    /// What a [`ContextKey`] calls the library.
    pub(super) index: usize,
    /// The library of an ordinary expression.
    pub(super) full: Arc<FunctionRegistry>,
    /// The types the stylesheet functions declare.
    pub(super) signatures: HostSignatures,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Library")
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

impl Contexts {
    /// The library for these functions, which is built the first time.
    ///
    /// The tables are told apart by identity. That is safe because the library keeps them alive,
    /// and enough because a compilation makes one table of each kind.
    pub(super) fn library(
        &mut self,
        user: &Arc<Vec<FunctionSignature>>,
        host: Option<&Arc<FunctionRegistry>>,
    ) -> &Library {
        let same_host = |held: Option<&Arc<FunctionRegistry>>| match (held, host) {
            (None, None) => true,
            (Some(held), Some(host)) => Arc::ptr_eq(held, host),
            _ => false,
        };
        let known = self.libraries.iter().position(|library| {
            Arc::ptr_eq(&library.user, user) && same_host(library.host.as_ref())
        });
        let index = known.unwrap_or_else(|| {
            // An `xsl:function` is registered as an opaque closure, so a *reference* to one —
            // `local:f#2` — would be judged by its arity alone unless the declared types travel
            // with it. XPath 3.1 §3.6.1 compares parameter and result types too, and
            // `higher-order-functions-032` … `-034` measure exactly that. A stylesheet function
            // a host function displaces is not the function a reference denotes.
            let declared = Arc::clone(user);
            let displacing = host.cloned();
            self.libraries.push(Library {
                index: self.libraries.len(),
                user: Arc::clone(user),
                host: host.cloned(),
                full: Arc::new(functions::registry_with(user, host.map(Arc::as_ref))),
                signatures: Arc::new(move |name, arity| {
                    declared
                        .iter()
                        .find(|signature| signature.name == *name && signature.arity == arity)
                        .filter(|signature| !signature.displaced_by(displacing.as_deref()))
                        .and_then(|signature| signature.declared.clone())
                }),
            });
            self.libraries.len() - 1
        });
        &self.libraries[index]
    }

    /// The context already built for `key`.
    pub(super) fn get(&self, key: &ContextKey) -> Option<Arc<StaticContext>> {
        self.contexts.get(key).cloned()
    }

    /// Keeps `context` for the next environment with the settings `key`.
    pub(super) fn insert(&mut self, key: ContextKey, context: Arc<StaticContext>) {
        self.contexts.insert(key, context);
    }

    /// The bindings of `namespaces` as the runtime reads them.
    pub(super) fn prefixes(&mut self, namespaces: &Namespaces) -> Arc<Vec<(String, String)>> {
        let known = self.prefixes.entry(Arc::clone(namespaces));
        Arc::clone(known.or_insert_with(|| {
            Arc::new(
                namespaces
                    .iter()
                    .map(|(prefix, uri)| (prefix.clone(), uri.clone()))
                    .collect(),
            )
        }))
    }

    /// How many static contexts the compilation has built and kept.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.contexts.len()
    }
}
