//! *Particle Valid (Restriction)* and the attribute half of *Derivation Valid
//! (Restriction, Complex)* — [§3.9.6][pvr] and [§3.4.6][dvr].
//!
//! When a complex type restricts another, its content model must accept only
//! sequences the base already accepted. The Recommendation states this as a
//! recursion over the two particle trees with one case per pair of terms
//! (`NameAndTypeOK`, `NSCompat`, `NSSubset`, `Recurse`, `RecurseLax`,
//! `RecurseUnordered`, `MapAndSum`, `NSRecurseCheckCardinality`), and that is
//! what this module implements.
//!
//! Where a case is genuinely undecidable without more machinery than the
//! constraint is worth — an occurrence range that cannot be summed because a
//! member is unbounded, say — the check *accepts*, so a legal schema is never
//! rejected by an approximation.
//!
//! [pvr]: https://www.w3.org/TR/xmlschema-1/#rcase-RecurseLax
//! [dvr]: https://www.w3.org/TR/xmlschema-1/#derivation-ok-restriction

use crate::components::{
    AttributeUseKind, Compositor, ContentType, Derivation, ElementId, MaxOccurs, ModelGroup,
    Particle, ProcessContents, Term, TypeId, TypeKind, Wildcard,
};
use crate::error::SchemaError;
use crate::schema::Schema;

use super::Compiler;

impl Compiler {
    /// Checks every complex type that derives by restriction.
    pub(crate) fn check_restrictions(&self) -> Result<(), SchemaError> {
        for index in 0..self.schema.types.len() {
            let id = TypeId(u32::try_from(index).unwrap_or(u32::MAX));
            let TypeKind::Complex(complex) = &self.schema.types[index].kind else {
                continue;
            };
            let Some(base) = self.schema.types[index].base else {
                continue;
            };
            if base == id || base == self.schema.any_type {
                continue;
            }
            let Some(base_complex) = self.schema.types[base.index()].as_complex() else {
                continue;
            };
            if complex.derivation != Derivation::Restriction {
                if self.schema.version().is_1_1() {
                    let what = format!(
                        "`{}` is not a valid extension of `{}`",
                        self.schema.type_name(id),
                        self.schema.type_name(base)
                    );
                    check_open_content_extension(complex, base_complex, &what)?;
                }
                continue;
            }
            let what = format!(
                "`{}` is not a valid restriction of `{}`",
                self.schema.type_name(id),
                self.schema.type_name(base)
            );
            check_attribute_uses(&self.schema, complex, base_complex, &what)?;
            if self.schema.version().is_1_1() {
                check_open_content_restriction(complex, base_complex, &what)?;
            }
            check_content(&self.schema, &complex.content, &base_complex.content, &what)?;
        }
        Ok(())
    }

    /// §4.2.2 *src-redefine.6.2.2* and *7.2.2*: a model group or attribute
    /// group redefinition that does **not** refer to itself replaces the
    /// original outright, and must therefore be a valid restriction of it
    /// (`msData/schema/schL1`, `msData/schema/schM3`).
    pub(crate) fn check_redefine_restrictions(&self) -> Result<(), SchemaError> {
        for (kind, real, hidden) in &self.redefine_restrictions {
            let what = format!("the redefinition of `{real}` does not restrict the original");
            match kind {
                super::RedefineKind::Group => {
                    let (Some(new_id), Some(old_id)) = (
                        self.schema.global_groups.get(real).copied(),
                        self.schema.global_groups.get(hidden).copied(),
                    ) else {
                        continue;
                    };
                    let (Some(new_group), Some(old_group)) = (
                        self.schema.groups[new_id.index()].model_group.clone(),
                        self.schema.groups[old_id.index()].model_group.clone(),
                    ) else {
                        continue;
                    };
                    let wrap = |group: ModelGroup| Particle {
                        min_occurs: 1,
                        max_occurs: MaxOccurs::Bounded(1),
                        term: Term::Group(group),
                    };
                    particle_restricts(&self.schema, &wrap(new_group), &wrap(old_group), &what)?;
                }
                super::RedefineKind::AttributeGroup => {
                    let (Some(new_id), Some(old_id)) = (
                        self.schema.global_attribute_groups.get(real).copied(),
                        self.schema.global_attribute_groups.get(hidden).copied(),
                    ) else {
                        continue;
                    };
                    attribute_uses_restrict(
                        &self.schema,
                        &self.schema.attribute_groups[new_id.index()],
                        &self.schema.attribute_groups[old_id.index()],
                        &what,
                    )?;
                }
                super::RedefineKind::Type => {}
            }
        }
        Ok(())
    }
}

/// XSD 1.1 §3.4.6 *Derivation Valid (Restriction, Complex)*, the open-content
/// clause: a restriction may only narrow the base's open content, so it must
/// have one at all, may not turn a `suffix` base into an `interleave`, and its
/// wildcard must be a ·subset· of the base's
/// (`saxonData/Open/open016.bad` … `open019.bad`).
fn check_open_content_restriction(
    derived: &crate::components::ComplexTypeInfo,
    base: &crate::components::ComplexTypeInfo,
    what: &str,
) -> Result<(), SchemaError> {
    let Some(own) = derived.open_content.as_ref().filter(open_applies) else {
        return Ok(());
    };
    // When the restriction's own content model accepts nothing but the empty
    // sequence, `interleave` and `suffix` describe the same language, and every
    // element the open content admits may equally have been admitted by the
    // base's *particle* rather than by open content of its own — a case this
    // implementation does not decide and therefore accepts
    // (`saxonData/Open/open020`, `open021`, `open022`).
    if matches_nothing(&derived.content) {
        return Ok(());
    }
    let Some(theirs) = base.open_content.as_ref().filter(open_applies) else {
        return Err(SchemaError::new(
            "derivation-ok-restriction.5.4.2",
            format!("{what}: the base type has no open content"),
        ));
    };
    if own.interleave && !theirs.interleave {
        return Err(SchemaError::new(
            "derivation-ok-restriction.5.4.2",
            format!("{what}: the base type's open content is `suffix`, not `interleave`"),
        ));
    }
    open_wildcard_subset(theirs, own, what, "derivation-ok-restriction.5.4.2")
}

/// XSD 1.1 §3.4.6 *Derivation Valid (Extension)*: an `interleave` base stays
/// `interleave` (`saxonData/Open/open030.bad`, `open033.bad`).
///
/// The two *wildcards* are **united**, not nested, so nothing requires one to
/// be a subset of the other: `saxonData/Open/open047` extends open content in
/// one namespace with open content in every other namespace and is valid.
fn check_open_content_extension(
    derived: &crate::components::ComplexTypeInfo,
    base: &crate::components::ComplexTypeInfo,
    what: &str,
) -> Result<(), SchemaError> {
    let Some(theirs) = base.open_content.as_ref().filter(open_applies) else {
        return Ok(());
    };
    let Some(own) = derived.open_content.as_ref().filter(open_applies) else {
        // The extension wrote none of its own, so it inherits the base's.
        return Ok(());
    };
    if theirs.interleave && !own.interleave {
        return Err(SchemaError::new(
            "cos-ct-extends.1.4.3.3",
            format!("{what}: the base type's open content is `interleave`, not `suffix`"),
        ));
    }
    Ok(())
}

/// Whether a content type accepts no element children at all.
fn matches_nothing(content: &ContentType) -> bool {
    match content.particle() {
        None => true,
        Some(particle) => particle_matches_nothing(particle),
    }
}

fn particle_matches_nothing(particle: &Particle) -> bool {
    match &particle.term {
        Term::Element(_) | Term::Wildcard(_) => particle.max_occurs == MaxOccurs::Bounded(0),
        Term::Group(group) => group.particles.iter().all(particle_matches_nothing),
    }
}

/// Whether an `xs:openContent` contributes a wildcard at all (`mode="none"`
/// does not).
fn open_applies(open: &&crate::components::OpenContent) -> bool {
    open.wildcard.is_some()
}

/// *Wildcard Subset* (§3.10.6) between two open-content wildcards.
fn open_wildcard_subset(
    outer: &crate::components::OpenContent,
    inner: &crate::components::OpenContent,
    what: &str,
    code: &str,
) -> Result<(), SchemaError> {
    let (Some(outer), Some(inner)) = (outer.wildcard.as_ref(), inner.wildcard.as_ref()) else {
        return Ok(());
    };
    if !outer.namespace.is_superset_of(&inner.namespace)
        || process_rank(inner.process_contents) < process_rank(outer.process_contents)
        || !super::subsume::covers_disallowed(outer, inner)
    {
        return Err(SchemaError::new(
            code,
            format!("{what}: the open-content wildcards are not in a subset relation"),
        ));
    }
    Ok(())
}

fn check_attribute_uses(
    schema: &Schema,
    derived: &crate::components::ComplexTypeInfo,
    base: &crate::components::ComplexTypeInfo,
    what: &str,
) -> Result<(), SchemaError> {
    for use_ in &derived.attribute_uses {
        let declaration = schema.attribute_declaration(use_.attribute);
        let matching = base.attribute_uses.iter().find(|candidate| {
            schema.attribute_declaration(candidate.attribute).name == declaration.name
        });
        match matching {
            Some(base_use) => {
                if base_use.kind == AttributeUseKind::Required
                    && use_.kind != AttributeUseKind::Required
                {
                    return Err(SchemaError::new(
                        "derivation-ok-restriction.2.1.1",
                        format!(
                            "{what}: the attribute `{}` is required in the base type",
                            declaration.name
                        ),
                    ));
                }
                // XSD 1.1 §3.4.6 clause 2.1.2: an attribute use may not change
                // whether the attribute is *inheritable*, because conditional
                // type assignment elsewhere in the document depends on it
                // (`saxonData/CTA/cta9004err`, `cta9005err`).
                if schema.version().is_1_1()
                    && schema.attribute_declaration(base_use.attribute).inheritable
                        != declaration.inheritable
                {
                    return Err(SchemaError::new(
                        "derivation-ok-restriction.2.1.2",
                        format!(
                            "{what}: the attribute `{}` changes `inheritable`",
                            declaration.name
                        ),
                    ));
                }
                let base_type = schema.attribute_declaration(base_use.attribute).type_id;
                if base_type != declaration.type_id
                    && !schema.is_derived_from(declaration.type_id, base_type)
                {
                    return Err(SchemaError::new(
                        "derivation-ok-restriction.2.1.2",
                        format!(
                            "{what}: the type of the attribute `{}` is not derived from its type \
                             in the base",
                            declaration.name
                        ),
                    ));
                }
                let base_constraint = base_use.value_constraint.as_ref().or(schema
                    .attribute_declaration(base_use.attribute)
                    .value_constraint
                    .as_ref());
                if let Some(base_constraint) = base_constraint
                    && base_constraint.fixed
                {
                    let own = use_
                        .value_constraint
                        .as_ref()
                        .or(declaration.value_constraint.as_ref());
                    let matches =
                        own.is_some_and(|own| own.fixed && own.value == base_constraint.value);
                    if !matches {
                        return Err(SchemaError::new(
                            "derivation-ok-restriction.2.1.3",
                            format!(
                                "{what}: the attribute `{}` is fixed in the base type",
                                declaration.name
                            ),
                        ));
                    }
                }
            }
            None => {
                // §3.4.6 clause 2.2: an attribute the base does not declare is
                // only allowed if the base's attribute wildcard admits it.
                let admitted = base.attribute_wildcard.as_ref().is_some_and(|wildcard| {
                    wildcard.namespace.allows(declaration.name.namespace())
                });
                if !admitted {
                    return Err(SchemaError::new(
                        "derivation-ok-restriction.2.2",
                        format!(
                            "{what}: the base type has no attribute `{}` and no wildcard that \
                             admits it",
                            declaration.name
                        ),
                    ));
                }
            }
        }
    }
    // The base's required attributes must survive the restriction.
    for base_use in &base.attribute_uses {
        if base_use.kind != AttributeUseKind::Required {
            continue;
        }
        let name = &schema.attribute_declaration(base_use.attribute).name;
        let kept = derived
            .attribute_uses
            .iter()
            .any(|candidate| &schema.attribute_declaration(candidate.attribute).name == name);
        if !kept {
            return Err(SchemaError::new(
                "derivation-ok-restriction.3",
                format!("{what}: the required attribute `{name}` is missing"),
            ));
        }
    }
    if let Some(wildcard) = &derived.attribute_wildcard {
        match &base.attribute_wildcard {
            Some(base_wildcard) => {
                // *Wildcard Subset* (§3.10.6) is about names, not only
                // namespaces: the restricting wildcard must also refuse
                // everything the base's `notQName` refuses
                // (`saxonData/Wild/wild057`).
                if !base_wildcard.namespace.is_superset_of(&wildcard.namespace)
                    || !super::subsume::covers_disallowed(base_wildcard, wildcard)
                {
                    return Err(SchemaError::new(
                        "derivation-ok-restriction.4.2",
                        format!(
                            "{what}: the attribute wildcard is not a subset of the base type's"
                        ),
                    ));
                }
            }
            None => {
                return Err(SchemaError::new(
                    "derivation-ok-restriction.4.1",
                    format!("{what}: the base type has no attribute wildcard"),
                ));
            }
        }
    }
    Ok(())
}

fn check_content(
    schema: &Schema,
    derived: &ContentType,
    base: &ContentType,
    what: &str,
) -> Result<(), SchemaError> {
    match (derived, base) {
        // Simple content restricting anything is checked where the simple type
        // itself is derived.
        (ContentType::Simple(_), _) => Ok(()),
        // §3.4.6 clause 5.3: an empty content type is a valid restriction of any
        // content type whose particle can match the empty sequence.
        (ContentType::Empty, _) => match base.particle() {
            Some(particle) if !particle.is_emptiable() => Err(SchemaError::new(
                "derivation-ok-restriction.5.3.2",
                format!("{what}: the base type's content model cannot be empty"),
            )),
            _ => Ok(()),
        },
        // §3.4.6 clause 5: when the base has *empty* content, the only clause
        // that can apply is 5.2, which needs the restriction's content type to
        // be empty as well. A particle that can match even one element is
        // therefore an error however emptiable it is
        // (`msData/particles/particlesJb006`).
        (_, ContentType::Empty) => match derived.particle() {
            Some(_) => Err(SchemaError::new(
                "derivation-ok-restriction.5.3.1",
                format!("{what}: the base type has empty content"),
            )),
            None => Ok(()),
        },
        (_, ContentType::Simple(_)) => Err(SchemaError::new(
            "derivation-ok-restriction.5.3.1",
            format!("{what}: the base type has no element content to restrict"),
        )),
        (ContentType::Mixed(_), ContentType::ElementOnly(_)) => Err(SchemaError::new(
            "derivation-ok-restriction.5.4.1.2",
            format!("{what}: mixed content may not restrict element-only content"),
        )),
        (derived, base) => {
            let (Some(derived), Some(base)) = (derived.particle(), base.particle()) else {
                return Ok(());
            };
            particle_valid_restriction(schema, derived, base, what, 0)
        }
    }
}

/// How deep the recursion may go before it simply accepts; content models this
/// deep do not occur outside adversarial input.
const DEPTH_LIMIT: usize = 64;

fn particle_valid_restriction(
    schema: &Schema,
    derived: &Particle,
    base: &Particle,
    what: &str,
    depth: usize,
) -> Result<(), SchemaError> {
    if depth > DEPTH_LIMIT {
        return Ok(());
    }
    let derived = &simplify(derived);
    let base = &simplify(base);
    // XSD 1.1 §3.9.6 replaced the 1.0 case table with a statement about
    // languages, which for a base `all` group can be decided exactly; see
    // `super::subsume`.
    if super::subsume::applies(schema, base) {
        return super::subsume::all_restriction(schema, derived, base, what);
    }
    match (&derived.term, &base.term) {
        (Term::Element(r), Term::Element(b)) => {
            name_and_type_ok(schema, derived, *r, base, *b, what)
        }
        (_, Term::Element(_)) => Err(SchemaError::new(
            "rcase-Forbidden",
            format!("{what}: an element particle cannot be restricted by a group or wildcard"),
        )),
        (Term::Element(element), Term::Wildcard(wildcard)) => {
            ns_compat(schema, derived, *element, base, wildcard, what)
        }
        (Term::Wildcard(r), Term::Wildcard(b)) => ns_subset(derived, r, base, b, what),
        (Term::Group(group), Term::Wildcard(wildcard)) => {
            ns_recurse_check_cardinality(schema, derived, group, base, wildcard, what, depth)
        }
        (Term::Wildcard(_), Term::Group(_)) => Err(SchemaError::new(
            "rcase-Forbidden",
            format!("{what}: a model group cannot be restricted by a wildcard"),
        )),
        (Term::Element(element), Term::Group(group)) => {
            // `RecurseAsIfGroup`: treat the element as a group of the base's
            // compositor holding just that element. The wrapper is passed
            // straight to the group-against-group cases rather than back
            // through this function, which would strip it off again as a
            // pointless particle and loop.
            //
            // Under XSD 1.1, the occurrence ranges go on the *outer* fake
            // group particle — derived's own, since that is what must still
            // be checked against base's — and the *inner* one-and-only
            // member particle is pinned to exactly one, standing for a
            // single activation of derived's term to be matched against one
            // of base's own particles; occurring only where a single
            // occurrence of the whole fake group could
            // (`Particles_w3c/particlesZ001`, where derived is a repeatable
            // `element` (`minOccurs="0" maxOccurs="unbounded"`) restricting
            // a repeatable `choice` of `element`/`any` — putting derived's
            // `0..unbounded` on the *inner* particle instead, as a mere
            // transcription of this particle's own range, compares one
            // occurrence of derived against base's whole (`0..unbounded`)
            // choice group and can never succeed).
            //
            // XSD 1.0's wording for this case was ambiguous enough that the
            // test suite documents its own test cases by name as an
            // "invalid restriction which becomes valid in XSD 1.1"
            // (`particlesZ001`'s schema half, and `particlesHa161`
            // outright): a 1.0 processor is held to the *un-clarified*
            // reading, which is what swapping the two ranges back
            // reproduces.
            let (inner_occurs, outer_occurs) = if schema.version().is_1_1() {
                (
                    (1, MaxOccurs::Bounded(1)),
                    (derived.min_occurs, derived.max_occurs),
                )
            } else {
                (
                    (derived.min_occurs, derived.max_occurs),
                    (1, MaxOccurs::Bounded(1)),
                )
            };
            let wrapper = ModelGroup {
                compositor: group.compositor,
                particles: vec![Particle {
                    min_occurs: inner_occurs.0,
                    max_occurs: inner_occurs.1,
                    term: Term::Element(*element),
                }],
            };
            let wrapped = Particle {
                min_occurs: outer_occurs.0,
                max_occurs: outer_occurs.1,
                term: Term::Group(wrapper.clone()),
            };
            group_restriction(schema, &wrapped, &wrapper, base, group, what, depth)
        }
        (Term::Group(r), Term::Group(b)) => {
            group_restriction(schema, derived, r, base, b, what, depth)
        }
    }
}

/// The four group-against-group cases of the table in §3.9.6.
fn group_restriction(
    schema: &Schema,
    derived: &Particle,
    r: &ModelGroup,
    base: &Particle,
    b: &ModelGroup,
    what: &str,
    depth: usize,
) -> Result<(), SchemaError> {
    match (r.compositor, b.compositor) {
        (Compositor::All, Compositor::All) | (Compositor::Sequence, Compositor::Sequence) => {
            occurrence_ok(derived, base, what)?;
            let r_particles = flatten(r.compositor, &r.particles);
            let b_particles = flatten(b.compositor, &b.particles);
            recurse(schema, &r_particles, &b_particles, what, depth, true)
        }
        (Compositor::Choice, Compositor::Choice) => {
            occurrence_ok(derived, base, what)?;
            let r_particles = flatten(r.compositor, &r.particles);
            let b_particles = flatten(b.compositor, &b.particles);
            recurse(schema, &r_particles, &b_particles, what, depth, false)
        }
        (Compositor::Sequence, Compositor::All) => {
            occurrence_ok(derived, base, what)?;
            let r_particles = flatten(r.compositor, &r.particles);
            let b_particles = flatten(b.compositor, &b.particles);
            recurse_unordered(schema, &r_particles, &b_particles, what, depth)
        }
        (Compositor::Sequence, Compositor::Choice) => {
            map_and_sum(schema, derived, r, base, b, what, depth)
        }
        _ => Err(SchemaError::new(
            "rcase-Forbidden",
            format!(
                "{what}: a `{}` group cannot restrict a `{}` group",
                compositor_name(r.compositor),
                compositor_name(b.compositor)
            ),
        )),
    }
}

/// Removes the *pointless* group particles of §3.9.6: a model group that
/// occurs exactly once and holds exactly one particle contributes nothing of
/// its own, so it stands for that particle.
///
/// Without this, `<xs:sequence><xs:any minOccurs="3" maxOccurs="3"/></xs:sequence>`
/// would be a `sequence` rather than the wildcard it denotes, and restricting
/// it by an `xs:all` group would land in the "forbidden" cell of the table in
/// §3.9.6 instead of `NSRecurseCheckCardinality`
/// (`msData/particles/particlesHa070`).
fn simplify(particle: &Particle) -> Particle {
    let mut current = particle.clone();
    loop {
        let Term::Group(group) = &current.term else {
            return current;
        };
        if current.min_occurs != 1 || current.max_occurs != MaxOccurs::Bounded(1) {
            return current;
        }
        let [only] = group.particles.as_slice() else {
            return current;
        };
        current = only.clone();
    }
}

/// Splices out *pointless nested groups* of the same compositor as the list
/// they sit in, complementing [`simplify`]'s single-particle case: a group
/// particle that occurs exactly once and shares its containing list's own
/// compositor describes exactly the same language whether it is written as a
/// nested group or with its particles spliced directly into the parent —
/// sequence and choice concatenation are both associative.
///
/// `<xs:group ref="…"/>` is the most common source of such particles — the
/// component model gives a group reference no wrapping of its own beyond the
/// referenced group's model group verbatim — so without this, a base type
/// that merely factors part of a `sequence` out into a named group can no
/// longer be validly restricted at the point the factored part begins: the
/// restriction's own (already-inlined) particles line up one-for-one against
/// the base's, but the base's group-reference particle presents itself as a
/// single opaque slot standing for *all* of the factored group's particles
/// at once, so `Recurse`'s particle-for-particle walk can pair at most one of
/// the restriction's particles against it before running out of base
/// particles to advance to (`Group_w3c/groupB003v`).
fn flatten(compositor: Compositor, particles: &[Particle]) -> Vec<Particle> {
    let mut flat = Vec::with_capacity(particles.len());
    for particle in particles {
        if particle.min_occurs == 1
            && particle.max_occurs == MaxOccurs::Bounded(1)
            && let Term::Group(group) = &particle.term
            && group.compositor == compositor
        {
            flat.extend(flatten(compositor, &group.particles));
        } else {
            flat.push(particle.clone());
        }
    }
    flat
}

fn compositor_name(compositor: Compositor) -> &'static str {
    match compositor {
        Compositor::Sequence => "sequence",
        Compositor::Choice => "choice",
        Compositor::All => "all",
    }
}

/// `R.min >= B.min` and `R.max <= B.max`.
///
/// XSD 1.1 §3.9.6 (*Occurrence Range OK*) carves out one exception: a
/// particle restricted to occur exactly *zero* times is always a valid
/// restriction of any occurrence range whatsoever, however narrow — that is
/// how a restriction can prohibit a particle its base requires outright
/// rather than merely narrowing how often it may appear
/// (`ModelGroups_w3c/mgH014`: `<xs:element name="e1" minOccurs="0"
/// maxOccurs="0"/>` restricting a required, exactly-once `e1`). It occurs
/// zero times either way, so what its own base counterpart would have
/// otherwise demanded is moot.
fn occurrence_ok(derived: &Particle, base: &Particle, what: &str) -> Result<(), SchemaError> {
    if derived.min_occurs == 0 && derived.max_occurs == MaxOccurs::Bounded(0) {
        return Ok(());
    }
    if derived.min_occurs < base.min_occurs {
        return Err(SchemaError::new(
            "rcase-Recurse.1",
            format!(
                "{what}: `minOccurs` {} is below the base's {}",
                derived.min_occurs, base.min_occurs
            ),
        ));
    }
    let ok = match (derived.max_occurs, base.max_occurs) {
        (_, MaxOccurs::Unbounded) => true,
        (MaxOccurs::Unbounded, MaxOccurs::Bounded(_)) => false,
        (MaxOccurs::Bounded(r), MaxOccurs::Bounded(b)) => r <= b,
    };
    if !ok {
        return Err(SchemaError::new(
            "rcase-Recurse.1",
            format!(
                "{what}: `maxOccurs` {} exceeds the base's {}",
                derived.max_occurs, base.max_occurs
            ),
        ));
    }
    Ok(())
}

fn name_and_type_ok(
    schema: &Schema,
    derived: &Particle,
    element: ElementId,
    base: &Particle,
    base_element: ElementId,
    what: &str,
) -> Result<(), SchemaError> {
    let r = schema.element_declaration(element);
    let b = schema.element_declaration(base_element);
    if r.name != b.name {
        return Err(SchemaError::new(
            "rcase-NameAndTypeOK.1",
            format!("{what}: `{}` does not restrict `{}`", r.name, b.name),
        ));
    }
    occurrence_ok(derived, base, what)?;
    if r.nillable && !b.nillable {
        return Err(SchemaError::new(
            "rcase-NameAndTypeOK.2",
            format!("{what}: `{}` is nillable but its base is not", r.name),
        ));
    }
    if let Some(constraint) = &b.value_constraint
        && constraint.fixed
    {
        let matches = r
            .value_constraint
            .as_ref()
            .is_some_and(|own| own.fixed && own.value == constraint.value);
        if !matches {
            return Err(SchemaError::new(
                "rcase-NameAndTypeOK.4",
                format!("{what}: `{}` is fixed in the base type", r.name),
            ));
        }
    }
    // §3.9.6 *rcase-NameAndTypeOK.6*: `R`'s `{disallowed substitutions}` must
    // be a superset of `B`'s, so a restriction may not re-open a substitution
    // the base blocked (`msData/particles/particlesL014`).
    if (b.block.extension && !r.block.extension)
        || (b.block.restriction && !r.block.restriction)
        || (b.block.substitution && !r.block.substitution)
    {
        return Err(SchemaError::new(
            "rcase-NameAndTypeOK.6",
            format!(
                "{what}: `{}` blocks less than the same element does in the base type",
                r.name
            ),
        ));
    }
    // *rcase-NameAndTypeOK.5*: every identity constraint of `B` must also be
    // one of `R`.
    if b.identity_constraints
        .iter()
        .any(|constraint| !r.identity_constraints.contains(constraint))
    {
        return Err(SchemaError::new(
            "rcase-NameAndTypeOK.5",
            format!(
                "{what}: `{}` drops an identity constraint the base type declares",
                r.name
            ),
        ));
    }
    if r.type_id != b.type_id && !schema.is_derived_from(r.type_id, b.type_id) {
        return Err(SchemaError::new(
            "rcase-NameAndTypeOK.7",
            format!(
                "{what}: the type of `{}` is not derived from its type in the base",
                r.name
            ),
        ));
    }
    Ok(())
}

fn ns_compat(
    schema: &Schema,
    derived: &Particle,
    element: ElementId,
    base: &Particle,
    wildcard: &Wildcard,
    what: &str,
) -> Result<(), SchemaError> {
    let name = &schema.element_declaration(element).name;
    if !wildcard.namespace.allows(name.namespace()) {
        return Err(SchemaError::new(
            "rcase-NSCompat.1",
            format!("{what}: the base wildcard does not admit `{name}`"),
        ));
    }
    occurrence_ok(derived, base, what)
}

fn ns_subset(
    derived: &Particle,
    r: &Wildcard,
    base: &Particle,
    b: &Wildcard,
    what: &str,
) -> Result<(), SchemaError> {
    occurrence_ok(derived, base, what)?;
    if !b.namespace.is_superset_of(&r.namespace) {
        return Err(SchemaError::new(
            "rcase-NSSubset.2",
            format!("{what}: the wildcard is not a subset of the base's"),
        ));
    }
    if process_rank(r.process_contents) < process_rank(b.process_contents) {
        return Err(SchemaError::new(
            "rcase-NSSubset.3",
            format!("{what}: the wildcard weakens the base's `processContents`"),
        ));
    }
    Ok(())
}

fn process_rank(process: ProcessContents) -> u8 {
    match process {
        ProcessContents::Skip => 0,
        ProcessContents::Lax => 1,
        ProcessContents::Strict => 2,
    }
}

fn ns_recurse_check_cardinality(
    schema: &Schema,
    derived: &Particle,
    group: &ModelGroup,
    base: &Particle,
    wildcard: &Wildcard,
    what: &str,
    depth: usize,
) -> Result<(), SchemaError> {
    let unbounded_base = Particle {
        min_occurs: 0,
        max_occurs: MaxOccurs::Unbounded,
        term: Term::Wildcard(wildcard.clone()),
    };
    for particle in &group.particles {
        particle_valid_restriction(schema, particle, &unbounded_base, what, depth + 1)?;
    }
    // The effective total range of the group must fit inside the base's.
    let (min, max) = effective_total_range(derived, group);
    let bounded = match (max, base.max_occurs) {
        (_, MaxOccurs::Unbounded) => true,
        (MaxOccurs::Unbounded, MaxOccurs::Bounded(_)) => false,
        (MaxOccurs::Bounded(r), MaxOccurs::Bounded(b)) => r <= b,
    };
    if min < base.min_occurs || !bounded {
        return Err(SchemaError::new(
            "rcase-NSRecurseCheckCardinality.2",
            format!("{what}: the group's occurrence range exceeds the base wildcard's"),
        ));
    }
    Ok(())
}

/// The *effective total range* of a group particle (§3.8.6).
fn effective_total_range(particle: &Particle, group: &ModelGroup) -> (u32, MaxOccurs) {
    let (inner_min, inner_max) = match group.compositor {
        Compositor::Choice => {
            let min = group
                .particles
                .iter()
                .map(|member| member.min_occurs)
                .min()
                .unwrap_or(0);
            let max = group
                .particles
                .iter()
                .fold(MaxOccurs::Bounded(0), |acc, member| {
                    match (acc, member.max_occurs) {
                        (MaxOccurs::Unbounded, _) | (_, MaxOccurs::Unbounded) => {
                            MaxOccurs::Unbounded
                        }
                        (MaxOccurs::Bounded(a), MaxOccurs::Bounded(b)) => {
                            MaxOccurs::Bounded(a.max(b))
                        }
                    }
                });
            (min, max)
        }
        Compositor::Sequence | Compositor::All => {
            let min = group
                .particles
                .iter()
                .fold(0_u32, |acc, member| acc.saturating_add(member.min_occurs));
            let max = group
                .particles
                .iter()
                .fold(MaxOccurs::Bounded(0), |acc, member| {
                    match (acc, member.max_occurs) {
                        (MaxOccurs::Unbounded, _) | (_, MaxOccurs::Unbounded) => {
                            MaxOccurs::Unbounded
                        }
                        (MaxOccurs::Bounded(a), MaxOccurs::Bounded(b)) => {
                            MaxOccurs::Bounded(a.saturating_add(b))
                        }
                    }
                });
            (min, max)
        }
    };
    let min = inner_min.saturating_mul(particle.min_occurs);
    let max = match (inner_max, particle.max_occurs) {
        (MaxOccurs::Unbounded, _) | (_, MaxOccurs::Unbounded) => MaxOccurs::Unbounded,
        (MaxOccurs::Bounded(a), MaxOccurs::Bounded(b)) => MaxOccurs::Bounded(a.saturating_mul(b)),
    };
    (min, max)
}

/// `Recurse` (strict) and `RecurseLax` (lenient about skipped base particles).
///
/// The mapping has to preserve order but need not be greedy — `(a)` is a valid
/// restriction of `(a?, a)` only by skipping the *first* base particle — so the
/// search back-tracks, bounded by a step budget.
fn recurse(
    schema: &Schema,
    derived: &[Particle],
    base: &[Particle],
    what: &str,
    depth: usize,
    skipped_must_be_emptiable: bool,
) -> Result<(), SchemaError> {
    let mut budget = 4_000_usize;
    if recurse_from(
        schema,
        derived,
        base,
        0,
        0,
        what,
        depth,
        skipped_must_be_emptiable,
        &mut budget,
    ) {
        Ok(())
    } else if budget == 0 {
        // The search ran out of steps: accept rather than reject a schema that
        // may well be legal.
        Ok(())
    } else {
        Err(SchemaError::new(
            "rcase-Recurse.2",
            format!("{what}: the content model does not map onto the base type's"),
        ))
    }
}

#[allow(clippy::too_many_arguments)]
fn recurse_from(
    schema: &Schema,
    derived: &[Particle],
    base: &[Particle],
    di: usize,
    bi: usize,
    what: &str,
    depth: usize,
    strict: bool,
    budget: &mut usize,
) -> bool {
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    if di == derived.len() {
        return !strict
            || base[bi.min(base.len())..]
                .iter()
                .all(Particle::is_emptiable);
    }
    let mut index = bi;
    while index < base.len() {
        if particle_valid_restriction(schema, &derived[di], &base[index], what, depth + 1).is_ok()
            && recurse_from(
                schema,
                derived,
                base,
                di + 1,
                index + 1,
                what,
                depth,
                strict,
                budget,
            )
        {
            return true;
        }
        if strict && !base[index].is_emptiable() {
            return false;
        }
        index += 1;
    }
    false
}

/// `RecurseUnordered`: a sequence restricting an `all` group.
fn recurse_unordered(
    schema: &Schema,
    derived: &[Particle],
    base: &[Particle],
    what: &str,
    depth: usize,
) -> Result<(), SchemaError> {
    let mut used = vec![false; base.len()];
    for particle in derived {
        let mut matched = false;
        for (index, candidate) in base.iter().enumerate() {
            if used[index] {
                continue;
            }
            if particle_valid_restriction(schema, particle, candidate, what, depth + 1).is_ok() {
                used[index] = true;
                matched = true;
                break;
            }
        }
        if !matched {
            return Err(SchemaError::new(
                "rcase-RecurseUnordered.2",
                format!("{what}: a particle has no counterpart in the base `all` group"),
            ));
        }
    }
    for (index, candidate) in base.iter().enumerate() {
        if !used[index] && !candidate.is_emptiable() {
            return Err(SchemaError::new(
                "rcase-RecurseUnordered.2",
                format!("{what}: a required particle of the base `all` group is dropped"),
            ));
        }
    }
    Ok(())
}

/// `MapAndSum`: a sequence restricting a choice.
fn map_and_sum(
    schema: &Schema,
    derived: &Particle,
    derived_group: &ModelGroup,
    base: &Particle,
    base_group: &ModelGroup,
    what: &str,
    depth: usize,
) -> Result<(), SchemaError> {
    let derived_particles = flatten(derived_group.compositor, &derived_group.particles);
    let base_particles = flatten(base_group.compositor, &base_group.particles);
    for particle in &derived_particles {
        let matched = base_particles.iter().any(|candidate| {
            particle_valid_restriction(schema, particle, candidate, what, depth + 1).is_ok()
        });
        if !matched {
            return Err(SchemaError::new(
                "rcase-MapAndSum.1",
                format!("{what}: a particle matches no branch of the base choice"),
            ));
        }
    }
    let count = u32::try_from(derived_particles.len()).unwrap_or(u32::MAX);
    let min = derived.min_occurs.saturating_mul(count);
    let max = match derived.max_occurs {
        MaxOccurs::Unbounded => MaxOccurs::Unbounded,
        MaxOccurs::Bounded(value) => MaxOccurs::Bounded(value.saturating_mul(count)),
    };
    if min < base.min_occurs {
        return Err(SchemaError::new(
            "rcase-MapAndSum.2",
            format!("{what}: the sequence cannot occur as often as the base choice requires"),
        ));
    }
    let bounded = match (max, base.max_occurs) {
        (_, MaxOccurs::Unbounded) => true,
        (MaxOccurs::Unbounded, MaxOccurs::Bounded(_)) => false,
        (MaxOccurs::Bounded(r), MaxOccurs::Bounded(b)) => r <= b,
    };
    if !bounded {
        return Err(SchemaError::new(
            "rcase-MapAndSum.2",
            format!("{what}: the sequence can occur more often than the base choice allows"),
        ));
    }
    Ok(())
}

/// *Particle Valid (Restriction)* between two free-standing particles, used by
/// the `xs:redefine` rules of §4.2.2.
pub(crate) fn particle_restricts(
    schema: &Schema,
    derived: &Particle,
    base: &Particle,
    what: &str,
) -> Result<(), SchemaError> {
    particle_valid_restriction(schema, derived, base, what, 0)
}

/// The attribute half of the same, for `xs:attributeGroup` redefinitions:
/// every use the redefinition keeps must narrow the original's, and no
/// required use of the original may be dropped or added to.
pub(crate) fn attribute_uses_restrict(
    schema: &Schema,
    derived: &crate::components::AttributeGroupDefinition,
    base: &crate::components::AttributeGroupDefinition,
    what: &str,
) -> Result<(), SchemaError> {
    for use_ in &derived.attribute_uses {
        let declaration = schema.attribute_declaration(use_.attribute);
        let Some(base_use) = base.attribute_uses.iter().find(|candidate| {
            schema.attribute_declaration(candidate.attribute).name == declaration.name
        }) else {
            let admitted = base
                .attribute_wildcard
                .as_ref()
                .is_some_and(|wildcard| wildcard.namespace.allows(declaration.name.namespace()));
            if admitted {
                continue;
            }
            return Err(SchemaError::new(
                "src-redefine.7.2.2",
                format!("{what}: it adds the attribute `{}`", declaration.name),
            ));
        };
        let base_type = schema.attribute_declaration(base_use.attribute).type_id;
        if base_type != declaration.type_id
            && !schema.is_derived_from(declaration.type_id, base_type)
        {
            return Err(SchemaError::new(
                "src-redefine.7.2.2",
                format!(
                    "{what}: the type of `{}` is not derived from its type in the original",
                    declaration.name
                ),
            ));
        }
    }
    for base_use in &base.attribute_uses {
        if base_use.kind != AttributeUseKind::Required {
            continue;
        }
        let name = &schema.attribute_declaration(base_use.attribute).name;
        if !derived
            .attribute_uses
            .iter()
            .any(|candidate| &schema.attribute_declaration(candidate.attribute).name == name)
        {
            return Err(SchemaError::new(
                "src-redefine.7.2.2",
                format!("{what}: it drops the required attribute `{name}`"),
            ));
        }
    }
    Ok(())
}
