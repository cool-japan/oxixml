use super::*;
use ResolveResult::*;
use std::collections::HashMap;
use std::sync::PoisonError;

#[test]
fn qname_decompose() {
    let q = QName(b"pre:local");
    assert_eq!(q.prefix().map(|p| p.into_inner()), Some(&b"pre"[..]));
    assert_eq!(q.local_name().into_inner(), b"local");
    let (local, prefix) = q.decompose();
    assert_eq!(local.into_inner(), b"local");
    assert_eq!(prefix.map(|p| p.into_inner()), Some(&b"pre"[..]));

    let plain = QName(b"local");
    assert_eq!(plain.prefix(), None);
    assert_eq!(plain.local_name().into_inner(), b"local");
}

#[test]
fn prefix_special() {
    assert!(QName(b"xml:lang").prefix().expect("prefix").is_xml());
    assert!(QName(b"xmlns:a").prefix().expect("prefix").is_xmlns());
    assert!(!QName(b"other:a").prefix().expect("prefix").is_xml());
}

#[test]
fn namespace_binding_detection() {
    assert_eq!(
        QName(b"xmlns").as_namespace_binding(),
        Some(PrefixDeclaration::Default)
    );
    assert_eq!(
        QName(b"xmlns:p").as_namespace_binding(),
        Some(PrefixDeclaration::Named(b"p"))
    );
    assert_eq!(QName(b"xmlnsx").as_namespace_binding(), None);
    assert_eq!(QName(b"other").as_namespace_binding(), None);
}

#[test]
fn resolve_element_vs_attribute() -> Result<(), NamespaceError> {
    let mut resolver = NamespaceResolver::default();
    resolver.push(&BytesStart::from_content(
        "e xmlns=\"default\" xmlns:p=\"urn:p\"",
        1,
    ))?;

    // Unprefixed element name binds to the default namespace...
    assert_eq!(
        resolver.resolve_element(QName(b"name")).0,
        Bound(Namespace(b"default"))
    );
    // ...but an unprefixed attribute name does not.
    assert_eq!(resolver.resolve_attribute(QName(b"name")).0, Unbound);

    // Prefixed names resolve identically for element and attribute.
    assert_eq!(
        resolver.resolve_element(QName(b"p:name")).0,
        Bound(Namespace(b"urn:p"))
    );
    assert_eq!(
        resolver.resolve_attribute(QName(b"p:name")).0,
        Bound(Namespace(b"urn:p"))
    );

    // Unknown prefix.
    assert_eq!(
        resolver.resolve_element(QName(b"q:name")).0,
        Unknown(b"q".to_vec())
    );
    Ok(())
}

#[test]
fn scoping_push_pop() -> Result<(), NamespaceError> {
    let mut resolver = NamespaceResolver::default();
    resolver.push(&BytesStart::from_content("a xmlns=\"a1\"", 1))?;
    assert_eq!(
        resolver.resolve_element(QName(b"x")).0,
        Bound(Namespace(b"a1"))
    );

    resolver.push(&BytesStart::from_content("b xmlns=\"b1\"", 1))?;
    assert_eq!(
        resolver.resolve_element(QName(b"x")).0,
        Bound(Namespace(b"b1"))
    );

    resolver.pop();
    assert_eq!(
        resolver.resolve_element(QName(b"x")).0,
        Bound(Namespace(b"a1"))
    );

    resolver.pop();
    assert_eq!(resolver.resolve_element(QName(b"x")).0, Unbound);
    Ok(())
}

#[test]
fn undeclaring_default() -> Result<(), NamespaceError> {
    let mut resolver = NamespaceResolver::default();
    resolver.add(PrefixDeclaration::Default, Namespace(b"ns"))?;
    assert_eq!(
        resolver.resolve_element(QName(b"x")).0,
        Bound(Namespace(b"ns"))
    );
    // XML 1.1 empty value undeclares the default namespace.
    resolver.add(PrefixDeclaration::Default, Namespace(b""))?;
    assert_eq!(resolver.resolve_element(QName(b"x")).0, Unbound);
    Ok(())
}

#[test]
fn reserved_prefix_rules() {
    let mut resolver = NamespaceResolver::default();
    // `xml` may only be bound to its reserved URI.
    assert!(
        resolver
            .add(PrefixDeclaration::Named(b"xml"), Namespace(b"other"))
            .is_err()
    );
    assert!(
        resolver
            .add(
                PrefixDeclaration::Named(b"xml"),
                Namespace(b"http://www.w3.org/XML/1998/namespace")
            )
            .is_ok()
    );
    // `xmlns` cannot be bound at all.
    assert!(
        resolver
            .add(PrefixDeclaration::Named(b"xmlns"), Namespace(b"x"))
            .is_err()
    );
    // No other prefix can take the reserved URIs.
    assert!(matches!(
        resolver.add(
            PrefixDeclaration::Named(b"p"),
            Namespace(b"http://www.w3.org/XML/1998/namespace")
        ),
        Err(NamespaceError::InvalidPrefixForXml(_))
    ));
}

#[test]
fn xml_prefix_predefined() {
    // The `xml` prefix resolves without any declaration.
    let resolver = NamespaceResolver::default();
    assert_eq!(
        resolver.resolve_element(QName(b"xml:lang")).0,
        Bound(Namespace(b"http://www.w3.org/XML/1998/namespace"))
    );
}

#[test]
fn too_many_declarations() {
    let mut resolver = NamespaceResolver::default();
    resolver.set_max_declarations_per_element(2);
    assert_eq!(
        resolver.push(&BytesStart::from_content(
            "e xmlns:a='' xmlns:b='' xmlns:c=''",
            1
        )),
        Err(NamespaceError::TooManyDeclarations(2))
    );
}

#[test]
fn resolve_result_try_into() {
    let bound: Result<Option<Namespace>, _> = ResolveResult::Bound(Namespace(b"n")).try_into();
    assert_eq!(bound, Ok(Some(Namespace(b"n"))));
    let unbound: Result<Option<Namespace>, _> = ResolveResult::Unbound.try_into();
    assert_eq!(unbound, Ok(None));
    let unknown: Result<Option<Namespace>, _> = ResolveResult::Unknown(b"p".to_vec()).try_into();
    assert_eq!(unknown, Err(NamespaceError::UnknownPrefix(b"p".to_vec())));
}

#[test]
fn resolve_event_only_element_events() {
    let resolver = NamespaceResolver::default();
    let (res, _) = resolver.resolve_event(Event::Text(crate::events::BytesText::new("hi")));
    assert_eq!(res, ResolveResult::Unbound);
}

/// Regression for the `nesting_level` overflow: the counter is a `usize`, not
/// a `u16`, so nothing realistic can overflow it, but [`NamespaceResolver::push`]
/// still guards the increment with `checked_add` for callers that drive the
/// level directly through [`NamespaceResolver::set_level`]. This exercises
/// that guard directly (a real loop of `usize::MAX` pushes is obviously not
/// feasible), proving the counter type itself is now the fix rather than a
/// depth limit masking it.
#[test]
fn push_past_usize_max_reports_an_error_instead_of_overflowing() {
    let mut resolver = NamespaceResolver::default();
    resolver.set_level(usize::MAX);
    assert_eq!(resolver.level(), usize::MAX);
    assert_eq!(
        resolver.push(&BytesStart::from_content("e xmlns=\"ns\"", 1)),
        Err(NamespaceError::TooDeeplyNested(usize::MAX)),
    );
}

/// Regression for the historical `u16` nesting-level overflow (previously:
/// debug builds panicked with "attempt to add with overflow" and release
/// builds silently wrapped, corrupting namespace scoping) — reproduced
/// directly against [`NamespaceResolver`] rather than through a reader so the
/// test runs in milliseconds. Pushes past the old `u16::MAX` (65_535) bound
/// and spot-checks that prefix resolution at depth > 65_536 is still correct
/// (the binding pushed at the deepest level must still be the one that
/// resolves, and popping back must still reach the reserved-only baseline).
#[test]
fn deep_nesting_beyond_former_u16_bound_does_not_corrupt_resolution() {
    let mut resolver = NamespaceResolver::default();
    let depth: usize = 70_000;
    for i in 0..depth {
        let content = format!("e xmlns:p=\"urn:ns{i}\"");
        resolver
            .push(&BytesStart::from_content(content, 1))
            .expect("push below any configured limit must succeed");
    }
    assert_eq!(resolver.level(), depth);

    // The innermost (deepest, > 65_536) binding must be the one in scope.
    assert_eq!(
        resolver.resolve_element(QName(b"p:x")).0,
        Bound(Namespace(format!("urn:ns{}", depth - 1).as_bytes())),
    );

    for _ in 0..depth {
        resolver.pop();
    }
    assert_eq!(resolver.level(), 0);
    // Only the reserved `xml`/`xmlns` bindings are left once everything pops.
    assert_eq!(
        resolver.resolve_element(QName(b"p:x")).0,
        Unknown(b"p".to_vec())
    );
}

/// A small deterministic generator, so that a failure can be replayed.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap_or_default() % bound.max(1)
    }
}

/// Checks that `resolver` gives every answer that searching its bindings from the innermost one
/// outwards gives, and that its index, when it has one, describes exactly the bindings it says
/// it holds.
fn assert_answers_as_a_search(resolver: &NamespaceResolver, prefixes: &[Vec<u8>], step: usize) {
    let mut searching = resolver.clone();
    searching.far = FarBindings::default();
    let extra: [&[u8]; 4] = [b"", b"xml", b"xmlns", b"never-declared"];
    for use_default in [false, true] {
        assert_eq!(
            resolver.resolve_prefix(None, use_default),
            searching.resolve_prefix(None, use_default),
            "step {step}: no prefix, use_default {use_default}"
        );
        for prefix in prefixes.iter().map(Vec::as_slice).chain(extra) {
            assert_eq!(
                resolver.resolve_prefix(Some(Prefix(prefix)), use_default),
                searching.resolve_prefix(Some(Prefix(prefix)), use_default),
                "step {step}: prefix {:?}",
                String::from_utf8_lossy(prefix)
            );
        }
    }
    // Listing the bindings in effect looks, for each one, for a binding of its prefix further in:
    // with a few hundred in scope that is the most expensive check, made at every fourth step.
    if step.is_multiple_of(4) {
        assert_eq!(
            resolver.bindings().collect::<Vec<_>>(),
            searching.bindings().collect::<Vec<_>>(),
            "step {step}: bindings"
        );
    }
    let far = far_of(resolver);
    assert!(far.indexed <= resolver.bindings.len(), "step {step}");
    if resolver.bindings.len() <= SEARCHED {
        assert_eq!(far.indexed, 0, "step {step}: few bindings, some indexed");
    }
    let Some(index) = &far.index else {
        assert_eq!(
            far.indexed, 0,
            "step {step}: bindings held without an index"
        );
        return;
    };
    let held = &resolver.bindings[..far.indexed];
    assert_eq!(index.outer.len(), held.len(), "step {step}: bindings held");
    let defaults: Vec<usize> = (0..held.len())
        .filter(|&at| held[at].prefix_len == 0)
        .collect();
    assert_eq!(index.default, defaults, "step {step}: defaults held");
    let mut innermost: HashMap<Option<&[u8]>, usize> = HashMap::new();
    for (at, binding) in held.iter().enumerate() {
        innermost.insert(binding.prefix(&resolver.buffer).map(Prefix::into_inner), at);
    }
    for (at, binding) in held.iter().enumerate() {
        let prefix = binding.prefix(&resolver.buffer).map(Prefix::into_inner);
        assert_eq!(
            index.innermost(prefix, held, &resolver.buffer),
            innermost.get(&prefix).copied(),
            "step {step}: binding {at}"
        );
    }
}

/// What `resolver` knows of its far bindings.
fn far_of(resolver: &NamespaceResolver) -> Far {
    Far {
        indexed: resolver.far.indexed(),
        index: resolver
            .far
            .index
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone(),
    }
}

/// What a resolver knows of its far bindings, read out.
struct Far {
    indexed: usize,
    index: Option<BindingIndex>,
}

/// A resolver with `count` prefixes bound on its root, `p0` outermost, that has searched past
/// the innermost [`SEARCHED`] bindings for `p0` until its index holds all but those.
fn indexed_resolver(count: usize) -> Result<NamespaceResolver, NamespaceError> {
    let mut content = String::from("e");
    for i in 0..count {
        content.push_str(&format!(" xmlns:p{i}='urn:outer:{i}'"));
    }
    let mut resolver = NamespaceResolver::default();
    resolver.push(&BytesStart::from_content(content, 1))?;
    let far = count + 2 - SEARCHED;
    // Each search for `p0` goes `count - SEARCHED` bindings past the innermost ones.
    for _ in 0..far * COMPARISONS_PER_INDEXED / (count - SEARCHED) + 1 {
        assert_eq!(
            resolver.resolve_element(QName(b"p0:x")).0,
            Bound(Namespace(b"urn:outer:0"))
        );
    }
    assert_eq!(
        far_of(&resolver).indexed,
        far,
        "the index did not take in the far bindings"
    );
    Ok(resolver)
}

/// Scopes opened and closed at random, with declarations that bind, rebind, shadow and undeclare
/// prefixes and the default namespace, and some that are refused: the number of bindings in
/// scope keeps crossing the point where the resolver starts and stops indexing them, and at every
/// step the indexed resolver answers as a search of the bindings does.
#[test]
fn indexed_resolution_answers_as_a_search_of_the_bindings() {
    let prefixes: Vec<Vec<u8>> = (0..40).map(|i| format!("p{i}").into_bytes()).collect();
    let mut lcg = Lcg(11);
    let mut resolver = NamespaceResolver::default();
    let mut most_indexed = 0;
    for step in 0..3000 {
        match lcg.below(10) {
            0..=4 if resolver.level() < 40 => {
                // Now and then enough declarations to take the bindings in scope past twice the
                // ones always searched, so that the index is made, grown and taken down again;
                // they bind prefixes of their own, none of which is declared twice on the
                // element, and lookups of the others search past them.
                let count = match lcg.below(16) {
                    0 => 2 * SEARCHED + 8,
                    1 | 2 => 40,
                    _ => lcg.below(8),
                };
                let mut content = String::from("e");
                if count > 40 {
                    let first = lcg.below(1000);
                    for j in 0..count {
                        content.push_str(&format!(" xmlns:w{}='urn:{}'", first + j, lcg.below(5)));
                    }
                }
                for _ in 0..count.min(40) {
                    let value = match lcg.below(6) {
                        0 => String::new(),
                        _ => format!("urn:{}", lcg.below(5)),
                    };
                    match lcg.below(12) {
                        0 => content.push_str(&format!(" xmlns='{value}'")),
                        1 => content.push_str(" xmlns:xml='http://www.w3.org/XML/1998/namespace'"),
                        2 if lcg.below(10) == 0 => content.push_str(" xmlns:xmlns='urn:refused'"),
                        _ => {
                            let prefix = &prefixes[lcg.below(prefixes.len())];
                            let prefix = String::from_utf8_lossy(prefix);
                            content.push_str(&format!(" xmlns:{prefix}='{value}'"));
                        }
                    }
                }
                // A refused declaration still leaves the scope open, with the bindings
                // declared before it.
                let _ = resolver.push(&BytesStart::from_content(content, 1));
            }
            5 if resolver.level() > 2 => {
                let level = lcg.below(resolver.level());
                resolver.set_level(level);
            }
            _ => resolver.pop(),
        }
        assert_answers_as_a_search(&resolver, &prefixes, step);
        most_indexed = most_indexed.max(far_of(&resolver).indexed);
    }
    assert!(most_indexed > 0, "the bindings were never indexed");
}

/// With enough bindings in scope for the resolver to index them, a prefix rebound deeper down
/// shadows the outer binding until its scope closes, an undeclared default namespace leaves
/// element names in no namespace, an undeclared prefix is unknown, and the reserved prefixes keep
/// their namespaces.
#[test]
fn indexed_bindings_shadow_and_undeclare_like_searched_ones() -> Result<(), NamespaceError> {
    let mut resolver = indexed_resolver(2 * SEARCHED)?;
    resolver.push(&BytesStart::from_content(
        "e xmlns='urn:default' xmlns:p5='urn:inner:5'",
        1,
    ))?;
    resolver.push(&BytesStart::from_content("e xmlns='' xmlns:p6=''", 1))?;

    assert_eq!(resolver.resolve_element(QName(b"x")).0, Unbound);
    assert_eq!(
        resolver.resolve_element(QName(b"p6:x")).0,
        Unknown(b"p6".to_vec())
    );
    assert_eq!(
        resolver.resolve_element(QName(b"p5:x")).0,
        Bound(Namespace(b"urn:inner:5"))
    );
    assert_eq!(
        resolver.resolve_attribute(QName(b"xml:lang")).0,
        Bound(Namespace(b"http://www.w3.org/XML/1998/namespace"))
    );
    assert_eq!(
        resolver.resolve_attribute(QName(b"xmlns:p1")).0,
        Bound(Namespace(b"http://www.w3.org/2000/xmlns/"))
    );
    assert_eq!(
        resolver.resolve_element(QName(b":x")).0,
        Unknown(Vec::new())
    );

    resolver.pop();
    assert_eq!(
        resolver.resolve_element(QName(b"x")).0,
        Bound(Namespace(b"urn:default"))
    );
    assert_eq!(resolver.resolve_attribute(QName(b"x")).0, Unbound);
    assert_eq!(
        resolver.resolve_element(QName(b"p6:x")).0,
        Bound(Namespace(b"urn:outer:6"))
    );

    resolver.pop();
    assert_eq!(resolver.resolve_element(QName(b"x")).0, Unbound);
    assert_eq!(
        resolver.resolve_element(QName(b"p5:x")).0,
        Bound(Namespace(b"urn:outer:5"))
    );

    resolver.pop();
    assert_eq!(
        far_of(&resolver).indexed,
        0,
        "few bindings are left, and none indexed"
    );
    assert_eq!(
        resolver.resolve_element(QName(b"p5:x")).0,
        Unknown(b"p5".to_vec())
    );
    Ok(())
}

/// The index of two resolvers given the same bindings prints the same, though each table is
/// hashed under its own key and so holds the prefixes in its own order.
#[test]
fn an_index_prints_the_same_for_the_same_bindings() -> Result<(), NamespaceError> {
    let render = || -> Result<String, NamespaceError> {
        let resolver = indexed_resolver(2 * SEARCHED)?;
        Ok(format!("{:?}", far_of(&resolver).index))
    };
    assert_eq!(render()?, render()?);
    Ok(())
}

/// The index behind a lock leaves the resolver as free to share between threads, and to use
/// across a caught panic, as a resolver of plain data is.
#[test]
fn a_resolver_can_be_shared_between_threads() {
    fn shared<T: Send + Sync + std::panic::UnwindSafe + std::panic::RefUnwindSafe>() {}
    shared::<NamespaceResolver>();
}

/// With fewer than [`SEARCHED`] bindings beyond the innermost [`SEARCHED`], the index is never made,
/// however often resolving searches past them, and such a document is resolved as if there were no
/// index.
#[test]
fn a_few_far_bindings_are_never_indexed() -> Result<(), NamespaceError> {
    let count = 2 * SEARCHED - 3;
    let mut content = String::from("e");
    for i in 0..count {
        content.push_str(&format!(" xmlns:p{i}='urn:outer:{i}'"));
    }
    let mut resolver = NamespaceResolver::default();
    resolver.push(&BytesStart::from_content(content, 1))?;
    for _ in 0..100 * COMPARISONS_PER_INDEXED {
        assert_eq!(
            resolver.resolve_element(QName(b"p0:x")).0,
            Bound(Namespace(b"urn:outer:0"))
        );
    }
    assert_eq!(far_of(&resolver).indexed, 0);
    Ok(())
}

/// What `resolver` decodes the namespace of `name` to, or how it fails.
fn decoded(resolver: &NamespaceResolver, name: &[u8], decoder: Decoder) -> Result<String, String> {
    match resolver.resolve_element(QName(name)).0 {
        Bound(namespace) => resolver
            .decode_namespace(namespace, decoder)
            .map(Cow::into_owned)
            .map_err(|error| error.to_string()),
        other => Err(format!("{other:?}")),
    }
}

/// A binding made by `add`, and the reserved namespaces, are decoded with the decoder given.
#[test]
fn other_namespace_names_are_decoded_with_the_decoder() -> Result<(), NamespaceError> {
    let mut resolver = NamespaceResolver::default();
    resolver.add(PrefixDeclaration::Named(b"p"), Namespace(b"urn:p"))?;
    assert_eq!(
        decoded(&resolver, b"p:e", Decoder::utf8()),
        Ok("urn:p".to_owned())
    );
    assert_eq!(
        decoded(&resolver, b"xml:e", Decoder::utf8()),
        Ok("http://www.w3.org/XML/1998/namespace".to_owned())
    );
    let elsewhere = b"urn:\xFF".to_vec();
    assert!(
        resolver
            .decode_namespace(Namespace(&elsewhere), Decoder::utf8())
            .is_err()
    );
    Ok(())
}

/// A namespace name that the encoding of the document cannot spell is bound as the UTF-8 of the
/// normalized value, which `decode_namespace` reads as such, and one it can spell is bound in
/// that encoding; with a resolver of more than [`SEARCHED`] bindings, of an index, and of a clone
/// alike.
#[cfg(feature = "encoding")]
mod encoded {
    use super::*;
    use oxixml_encoding::Encoding;

    /// A start tag read from a document in `encoding`.
    fn start(content: &str, encoding: Encoding) -> BytesStart<'_> {
        BytesStart::wrap(content.as_bytes(), 1, Decoder { encoding })
    }

    /// The bytes `resolver` binds the prefix of `name` to.
    fn bound(resolver: &NamespaceResolver, name: &[u8]) -> Vec<u8> {
        match resolver.resolve_element(QName(name)).0 {
            Bound(namespace) => namespace.into_inner().to_vec(),
            other => format!("{other:?}").into_bytes(),
        }
    }

    #[test]
    fn a_name_the_encoding_cannot_spell_is_bound_as_utf8() -> Result<(), NamespaceError> {
        let latin1 = Decoder {
            encoding: Encoding::Latin1,
        };
        let mut resolver = NamespaceResolver::default();
        resolver.push(&start(
            "e xmlns:p='urn:&#x4e2d;' xmlns:q='urn:&#20013;' xmlns:r='urn:&#xE9;' xmlns='urn:&#x4e2d;&#9;'",
            Encoding::Latin1,
        ))?;
        for name in [&b"p:e"[..], b"q:e"] {
            assert_eq!(bound(&resolver, name), "urn:\u{4e2d}".as_bytes());
            assert_eq!(
                decoded(&resolver, name, latin1),
                Ok("urn:\u{4e2d}".to_owned())
            );
        }
        assert_eq!(
            decoded(&resolver, b"e", latin1),
            Ok("urn:\u{4e2d}\t".to_owned())
        );
        // A name the encoding can spell stays in it.
        assert_eq!(bound(&resolver, b"r:e"), b"urn:\xE9");
        assert_eq!(
            decoded(&resolver, b"r:e", latin1),
            Ok("urn:\u{e9}".to_owned())
        );
        // The bindings listed are the same slices.
        for (_, namespace) in resolver.bindings() {
            assert!(
                resolver
                    .decode_namespace(namespace, latin1)
                    .is_ok_and(|name| name.starts_with("urn:") && !name.contains('&'))
            );
        }
        Ok(())
    }

    #[test]
    fn a_name_an_encoder_writes_as_another_character_is_bound_as_utf8() -> Result<(), NamespaceError>
    {
        let shift_jis = Decoder {
            encoding: Encoding::ShiftJis,
        };
        let mut resolver = NamespaceResolver::default();
        resolver.push(&start(
            "e xmlns:y='urn:&#xA5;' xmlns:o='urn:&#x203E;' xmlns:m='urn:&#x2212;' xmlns:j='urn:&#x65E5;'",
            Encoding::ShiftJis,
        ))?;
        // The Shift_JIS encoder writes these as `\`, `~` and U+FF0D.
        for (name, expected) in [
            (&b"y:e"[..], "urn:\u{a5}"),
            (b"o:e", "urn:\u{203e}"),
            (b"m:e", "urn:\u{2212}"),
        ] {
            assert_eq!(bound(&resolver, name), expected.as_bytes());
            assert_eq!(decoded(&resolver, name, shift_jis), Ok(expected.to_owned()));
        }
        assert_eq!(bound(&resolver, b"j:e"), b"urn:\x93\xFA");
        assert_eq!(
            decoded(&resolver, b"j:e", shift_jis),
            Ok("urn:\u{65e5}".to_owned())
        );
        Ok(())
    }

    /// EUC-JP decodes the characters of JIS X 0212, which its encoder does not
    /// write: a name holding one, normalized, cannot be written back either.
    #[test]
    fn a_character_the_decoder_reads_and_the_encoder_cannot_write_is_bound_as_utf8()
    -> Result<(), NamespaceError> {
        let euc_jp = Decoder {
            encoding: Encoding::EucJp,
        };
        let content = b"e xmlns:p='urn:\x8F\xAB\xB1&amp;x' xmlns:q='urn:\xA4\xA2&amp;x'";
        let mut resolver = NamespaceResolver::default();
        resolver.push(&BytesStart::wrap(content, 1, euc_jp))?;
        assert_eq!(bound(&resolver, b"p:e"), "urn:\u{e9}&x".as_bytes());
        assert_eq!(
            decoded(&resolver, b"p:e", euc_jp),
            Ok("urn:\u{e9}&x".to_owned())
        );
        assert_eq!(bound(&resolver, b"q:e"), b"urn:\xA4\xA2&x");
        assert_eq!(
            decoded(&resolver, b"q:e", euc_jp),
            Ok("urn:\u{3042}&x".to_owned())
        );
        Ok(())
    }

    /// The bytes of `urn:中` in UTF-8 spell `urn:ä¸­` in ISO-8859-1: a value bound in that
    /// encoding where one bound as UTF-8 was before is read in that encoding.
    #[test]
    fn a_value_bound_where_one_bound_as_utf8_was_is_read_in_the_encoding()
    -> Result<(), NamespaceError> {
        let latin1 = Decoder {
            encoding: Encoding::Latin1,
        };
        let mut resolver = NamespaceResolver::default();
        resolver.push(&start("a xmlns:p='urn:&#x4e2d;'", Encoding::Latin1))?;
        assert_eq!(
            decoded(&resolver, b"p:e", latin1),
            Ok("urn:\u{4e2d}".to_owned())
        );
        resolver.pop();
        assert!(resolver.utf8_values.is_empty());
        resolver.push(&start(
            "b xmlns:p='urn:&#xE4;&#xB8;&#xAD;'",
            Encoding::Latin1,
        ))?;
        assert_eq!(bound(&resolver, b"p:e"), "urn:\u{4e2d}".as_bytes());
        assert_eq!(
            decoded(&resolver, b"p:e", latin1),
            Ok("urn:\u{e4}\u{b8}\u{ad}".to_owned())
        );
        // Both at once: the same bytes, two names.
        resolver.push(&start("c xmlns:q='urn:&#x4e2d;'", Encoding::Latin1))?;
        assert_eq!(bound(&resolver, b"p:e"), bound(&resolver, b"q:e"));
        assert_eq!(
            decoded(&resolver, b"q:e", latin1),
            Ok("urn:\u{4e2d}".to_owned())
        );
        assert_eq!(
            decoded(&resolver, b"p:e", latin1),
            Ok("urn:\u{e4}\u{b8}\u{ad}".to_owned())
        );
        resolver.set_level(0);
        assert!(resolver.utf8_values.is_empty());
        Ok(())
    }

    #[test]
    fn names_bound_as_utf8_are_found_through_the_index_and_in_a_clone() -> Result<(), NamespaceError>
    {
        let latin1 = Decoder {
            encoding: Encoding::Latin1,
        };
        let mut content = String::from("e xmlns:f='urn:&#x4e2d;' xmlns='urn:&#x4e2d;d'");
        for i in 0..2 * SEARCHED + 40 {
            content.push_str(&format!(" xmlns:p{i}='urn:outer:{i}'"));
        }
        let mut resolver = NamespaceResolver::default();
        resolver.set_max_declarations_per_element(usize::MAX);
        resolver.push(&start(&content, Encoding::Latin1))?;
        resolver.push(&start("s xmlns:g='urn:&#xE9;&#x4e2d;'", Encoding::Latin1))?;
        for _ in 0..4 * COMPARISONS_PER_INDEXED {
            assert_eq!(
                decoded(&resolver, b"f:e", latin1),
                Ok("urn:\u{4e2d}".to_owned())
            );
        }
        assert!(far_of(&resolver).indexed > 0, "the index was not made");
        let clone = resolver.clone();
        for resolver in [&resolver, &clone] {
            assert_eq!(
                decoded(resolver, b"f:e", latin1),
                Ok("urn:\u{4e2d}".to_owned())
            );
            assert_eq!(
                decoded(resolver, b"e", latin1),
                Ok("urn:\u{4e2d}d".to_owned())
            );
            assert_eq!(
                decoded(resolver, b"g:e", latin1),
                Ok("urn:\u{e9}\u{4e2d}".to_owned())
            );
            assert_eq!(
                decoded(resolver, b"p7:e", latin1),
                Ok("urn:outer:7".to_owned())
            );
        }
        // A slice of the clone is not one of the resolver it was cloned from.
        if let Bound(namespace) = clone.resolve_element(QName(b"f:e")).0 {
            assert_eq!(
                resolver
                    .decode_namespace(namespace, latin1)
                    .map(Cow::into_owned),
                Ok("urn:\u{e4}\u{b8}\u{ad}".to_owned())
            );
        }
        Ok(())
    }
}

/// A clone of a resolver that other threads are resolving through holds an index of as many
/// bindings as its count says, though the index may grow while it is cloned.
#[test]
fn a_clone_holds_the_bindings_its_count_says() -> Result<(), NamespaceError> {
    let count = 8 * SEARCHED;
    let mut content = String::from("e");
    for i in 0..count {
        content.push_str(&format!(" xmlns:p{i}='urn:outer:{i}'"));
    }
    for _ in 0..20 {
        let mut resolver = NamespaceResolver::default();
        resolver.set_max_declarations_per_element(usize::MAX);
        resolver.push(&BytesStart::from_content(content.as_str(), 1))?;
        let resolver = &resolver;
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(move || {
                    for _ in 0..2 * COMPARISONS_PER_INDEXED {
                        assert_eq!(
                            resolver.resolve_element(QName(b"p0:x")).0,
                            Bound(Namespace(b"urn:outer:0"))
                        );
                    }
                });
            }
            for _ in 0..200 {
                let clone = resolver.clone();
                let far = far_of(&clone);
                let held = far.index.as_ref().map_or(0, |index| index.outer.len());
                assert_eq!(far.indexed, held);
            }
        });
        assert!(far_of(resolver).indexed > 0, "the index was not made");
    }
    Ok(())
}

/// Every message that quotes a name quotes it once.
#[test]
fn messages_quote_a_name_once() {
    let message = |error: NamespaceError| error.to_string();
    assert_eq!(
        message(NamespaceError::UnknownPrefix(b"q".to_vec())),
        r#"unknown namespace prefix "q""#
    );
    assert_eq!(
        message(NamespaceError::InvalidXmlPrefixBind(b"urn:a".to_vec())),
        r#"the namespace prefix "xml" cannot be bound to "urn:a""#
    );
    assert_eq!(
        message(NamespaceError::InvalidXmlnsPrefixBind(b"urn:a".to_vec())),
        r#"the namespace prefix "xmlns" cannot be bound to "urn:a""#
    );
    assert_eq!(
        message(NamespaceError::InvalidPrefixForXml(b"q".to_vec())),
        r#"the namespace prefix "q" cannot be bound to "http://www.w3.org/XML/1998/namespace""#
    );
    assert_eq!(
        message(NamespaceError::InvalidPrefixForXmlns(b"q".to_vec())),
        r#"the namespace prefix "q" cannot be bound to "http://www.w3.org/2000/xmlns/""#
    );
}
