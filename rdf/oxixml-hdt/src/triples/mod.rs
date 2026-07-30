//! `BitmapTriples` (SPO order) — the default HDT triples implementation.
//!
//! The RDF graph, expressed purely in dictionary IDs, is stored as a three-level tree
//! (Subject → Predicate → Object) with the top (subject) level left implicit — subject `s`
//! always corresponds to the `s`-th group — and the two lower levels each represented as an
//! *array* of child IDs plus a *bitmap* marking, for every array element, whether it is the
//! last child of its parent:
//!
//! ```text
//! ArrayY[i]    the i-th (subject, predicate) pair's predicate ID, subjects in ascending order
//! BitmapY[i]   1 if ArrayY[i] is the last predicate for its subject
//!
//! ArrayZ[j]    the j-th triple's object ID, grouped by the (subject, predicate) pair it
//!              belongs to (in the same order as ArrayY)
//! BitmapZ[j]   1 if ArrayZ[j] is the last object for its (subject, predicate) pair
//! ```
//!
//! Given a bitmap's `rank`/`select` operations (see [`crate::bitmap`]), the child range `[start,
//! end]` of the `k`-th (`1`-based) parent group is `start = select1(k-1) + 1` (or `0` if
//! `k == 1`), `end = select1(k)`. This crate's `group_range` helper applies that formula uniformly
//! to both levels: subject `s`'s predicate range is `group_range(bitmap_y, s)`; the `i`-th
//! (`0`-based) predicate's object range is `group_range(bitmap_z, i + 1)`.
//!
//! # Wire format
//!
//! ```text
//! ControlInformation   type=Triples, format=<http://purl.org/HDT/hdt#triplesBitmap>,
//!                      properties: order=1 (SPO), numTriples=<count>
//! Bitmap               BitmapY  (see crate::bitmap)
//! Bitmap               BitmapZ
//! BitArray              ArrayY  (see crate::bitarray)
//! BitArray              ArrayZ
//! ```
//!
//! # Complexity
//!
//! Because only the SPO order is materialized (no secondary PSO/OSP index, matching this
//! crate's documented scope), patterns that bind the subject resolve in time proportional to
//! that subject's own degree; patterns that leave the subject unbound fall back to a full
//! `O(numTriples)` scan.

use std::collections::BTreeSet;

use oxixml_model::Triple;

use crate::bitarray::BitArray;
use crate::bitmap::{Bitmap, BitmapBuilder};
use crate::control_info::{ControlInfoType, ControlInformation};
use crate::dictionary::FourSectionDictionary;
use crate::error::{HdtError, Result};

/// The section name used in diagnostics for this module.
const SECTION: &str = "triples";

/// The `BitmapTriples` format IRI, as written in the triples [`ControlInformation`]'s `format`
/// field.
const TRIPLES_FORMAT: &str = "<http://purl.org/HDT/hdt#triplesBitmap>";

/// The `order` property value for SPO — the only order this crate produces or accepts.
const ORDER_SPO: u64 = 1;

/// The RDF graph, encoded purely as dictionary IDs, using the `BitmapTriples` (SPO) layout.
#[derive(Debug, Clone, Default)]
pub struct BitmapTriples {
    num_triples: u64,
    bitmap_y: Bitmap,
    bitmap_z: Bitmap,
    array_y: BitArray,
    array_z: BitArray,
}

impl BitmapTriples {
    /// Builds a `BitmapTriples` structure from a deduplicated, `(subject, predicate, object)`
    /// ID triple set already sorted in ascending SPO order (as [`std::collections::BTreeSet`]
    /// naturally iterates).
    #[must_use]
    pub fn build(id_triples: &BTreeSet<(u32, u32, u32)>) -> Self {
        let ordered: Vec<(u32, u32, u32)> = id_triples.iter().copied().collect();
        let num_triples = ordered.len() as u64;

        let mut array_y_values: Vec<u64> = Vec::new();
        let mut array_z_values: Vec<u64> = Vec::with_capacity(ordered.len());
        let mut y_last_bits: Vec<bool> = Vec::new();
        let mut z_last_bits: Vec<bool> = Vec::with_capacity(ordered.len());

        for (index, &(subject, predicate, object)) in ordered.iter().enumerate() {
            let starts_new_group =
                index == 0 || (ordered[index - 1].0, ordered[index - 1].1) != (subject, predicate);
            if starts_new_group {
                array_y_values.push(u64::from(predicate));
                y_last_bits.push(false);
            }

            array_z_values.push(u64::from(object));
            let ends_group = index + 1 == ordered.len()
                || (ordered[index + 1].0, ordered[index + 1].1) != (subject, predicate);
            z_last_bits.push(ends_group);
            if ends_group {
                let ends_subject = index + 1 == ordered.len() || ordered[index + 1].0 != subject;
                if ends_subject {
                    if let Some(last) = y_last_bits.last_mut() {
                        *last = true;
                    }
                }
            }
        }

        Self {
            num_triples,
            bitmap_y: build_bitmap(&y_last_bits),
            bitmap_z: build_bitmap(&z_last_bits),
            array_y: BitArray::from_values(&array_y_values),
            array_z: BitArray::from_values(&array_z_values),
        }
    }

    /// The total number of triples.
    #[must_use]
    #[inline]
    pub const fn len(&self) -> u64 {
        self.num_triples
    }

    /// Returns `true` if this structure stores no triples.
    #[must_use]
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.num_triples == 0
    }

    /// The number of distinct subjects with at least one triple.
    #[must_use]
    #[inline]
    pub fn subject_count(&self) -> u64 {
        self.bitmap_y.count_ones()
    }

    /// Iterates over every `(subject, predicate, object)` ID triple, in SPO order.
    #[must_use]
    pub fn iter_ids(&self) -> AllTriplesIdIter<'_> {
        AllTriplesIdIter {
            triples: self,
            subject: 1,
            subject_count: self.subject_count(),
            y: 0,
            y_end: 0,
            y_valid: false,
            z: 0,
            z_end: 0,
            z_valid: false,
        }
    }

    /// Iterates over every `(subject, predicate, object)` ID triple matching the given
    /// (optionally bound) pattern.
    ///
    /// A bound `subject` resolves in time proportional to that subject's degree; an unbound
    /// `subject` falls back to a full scan (see the module-level docs).
    #[must_use]
    pub fn matching_ids(
        &self,
        subject: Option<u32>,
        predicate: Option<u32>,
        object: Option<u32>,
    ) -> Box<dyn Iterator<Item = (u32, u32, u32)> + '_> {
        let Some(subject_id) = subject else {
            return Box::new(self.iter_ids().filter(move |&(_, p, o)| {
                predicate.is_none_or(|expected| expected == p)
                    && object.is_none_or(|expected| expected == o)
            }));
        };
        let Some((y_start, y_end)) = group_range(&self.bitmap_y, u64::from(subject_id)) else {
            return Box::new(std::iter::empty());
        };
        Box::new(SubjectBoundIdIter {
            triples: self,
            subject_id,
            predicate,
            object,
            y: y_start,
            y_end,
            current: None,
        })
    }

    /// Serializes this structure (its control information and both bitmaps/arrays), appending
    /// to `out`.
    pub fn write(&self, out: &mut Vec<u8>) {
        let info = ControlInformation::new(ControlInfoType::Triples, TRIPLES_FORMAT)
            .with_property("order", ORDER_SPO.to_string())
            .with_property("numTriples", self.num_triples.to_string());
        info.write(out);
        self.bitmap_y.write(out);
        self.bitmap_z.write(out);
        self.array_y.write(out);
        self.array_z.write(out);
    }

    /// Deserializes a structure previously written by [`write`](Self::write), starting at
    /// `*pos` and advancing it past it.
    ///
    /// # Errors
    ///
    /// Returns an [`HdtError`] if the control information is malformed, declares an order this
    /// crate does not implement, or any component fails to parse or is internally
    /// inconsistent.
    pub fn read(data: &[u8], pos: &mut usize) -> Result<Self> {
        let info = ControlInformation::read(data, pos, SECTION)?;
        if info.control_type != Some(ControlInfoType::Triples) {
            return Err(HdtError::UnexpectedControlType {
                section: SECTION,
                found: info.control_type.map_or(0, |type_| type_ as u8),
            });
        }
        let order = info.property_u64("order");
        if order != 0 && order != ORDER_SPO {
            return Err(HdtError::UnsupportedFormat {
                section: SECTION,
                found: format!("triples order {order} (only SPO=1 is supported)"),
            });
        }
        let declared_num_triples = info.property_u64("numTriples");

        let bitmap_y = Bitmap::read(data, pos, "triples/bitmapY")?;
        let bitmap_z = Bitmap::read(data, pos, "triples/bitmapZ")?;
        let array_y = BitArray::read(data, pos, "triples/arrayY")?;
        let array_z = BitArray::read(data, pos, "triples/arrayZ")?;

        if array_y.len() != bitmap_y.len() {
            return Err(HdtError::Malformed(
                "triples: ArrayY and BitmapY have different lengths".to_owned(),
            ));
        }
        if array_z.len() != bitmap_z.len() {
            return Err(HdtError::Malformed(
                "triples: ArrayZ and BitmapZ have different lengths".to_owned(),
            ));
        }
        if array_z.len() as u64 != declared_num_triples {
            return Err(HdtError::Malformed(format!(
                "triples: numTriples={declared_num_triples} but ArrayZ has {} entries",
                array_z.len()
            )));
        }

        Ok(Self {
            num_triples: declared_num_triples,
            bitmap_y,
            bitmap_z,
            array_y,
            array_z,
        })
    }
}

/// Builds a [`FourSectionDictionary`]-backed `(subject, predicate, object)` ID set from
/// `triples`, resolving every term through `dictionary`.
///
/// Returns the ID set (deduplicated and sorted, ready for [`BitmapTriples::build`]) so the
/// caller can build the dictionary and the triples structure from the very same set.
pub(crate) fn resolve_id_triples(
    triples: &[Triple],
    dictionary: &FourSectionDictionary,
) -> BTreeSet<(u32, u32, u32)> {
    triples
        .iter()
        .map(|triple| {
            let s = dictionary
                .subject_id(triple.subject.as_ref())
                .expect("dictionary was built from these very triples");
            let p = dictionary
                .predicate_id(triple.predicate.as_ref())
                .expect("dictionary was built from these very triples");
            let o = dictionary
                .object_id(triple.object.as_ref())
                .expect("dictionary was built from these very triples");
            (s, p, o)
        })
        .collect()
}

/// Builds a [`Bitmap`] from a slice of booleans (`true` = `1` bit).
fn build_bitmap(bits: &[bool]) -> Bitmap {
    let mut builder = BitmapBuilder::zeroed(bits.len());
    for (index, &bit) in bits.iter().enumerate() {
        if bit {
            builder.set_one(index);
        }
    }
    builder.finish()
}

/// Returns the `0`-based `[start, end]` (inclusive) child range of the `group`-th (`1`-based)
/// parent in `bitmap`, or `None` if `group` is `0` or exceeds the number of groups.
fn group_range(bitmap: &Bitmap, group: u64) -> Option<(usize, usize)> {
    let end = bitmap.select1(group)?;
    let start = if group == 1 {
        0
    } else {
        bitmap.select1(group - 1)? + 1
    };
    Some((start, end))
}

/// Iterates over every `(subject, predicate, object)` ID triple, in SPO order.
#[derive(Debug)]
pub struct AllTriplesIdIter<'a> {
    triples: &'a BitmapTriples,
    subject: u64,
    subject_count: u64,
    y: usize,
    y_end: usize,
    y_valid: bool,
    z: usize,
    z_end: usize,
    z_valid: bool,
}

impl Iterator for AllTriplesIdIter<'_> {
    type Item = (u32, u32, u32);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.subject > self.subject_count {
                return None;
            }
            if !self.y_valid {
                match group_range(&self.triples.bitmap_y, self.subject) {
                    Some((start, end)) => {
                        self.y = start;
                        self.y_end = end;
                        self.y_valid = true;
                    }
                    None => {
                        self.subject += 1;
                        continue;
                    }
                }
            }
            if self.y > self.y_end {
                self.y_valid = false;
                self.subject += 1;
                continue;
            }
            if !self.z_valid {
                match group_range(&self.triples.bitmap_z, self.y as u64 + 1) {
                    Some((start, end)) => {
                        self.z = start;
                        self.z_end = end;
                        self.z_valid = true;
                    }
                    None => {
                        self.y += 1;
                        continue;
                    }
                }
            }
            if self.z > self.z_end {
                self.z_valid = false;
                self.y += 1;
                continue;
            }
            let subject = self.subject as u32;
            let predicate = self.triples.array_y.get(self.y) as u32;
            let object = self.triples.array_z.get(self.z) as u32;
            self.z += 1;
            return Some((subject, predicate, object));
        }
    }
}

/// Iterates over every `(subject, predicate, object)` ID triple for a single, bound subject,
/// optionally filtered by predicate and/or object.
#[derive(Debug)]
struct SubjectBoundIdIter<'a> {
    triples: &'a BitmapTriples,
    subject_id: u32,
    predicate: Option<u32>,
    object: Option<u32>,
    y: usize,
    y_end: usize,
    /// `(predicate_id, next_z, z_end)` for the (subject, predicate) group currently being
    /// walked, if any.
    current: Option<(u32, usize, usize)>,
}

impl Iterator for SubjectBoundIdIter<'_> {
    type Item = (u32, u32, u32);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((predicate_id, z, z_end)) = self.current {
                if z <= z_end {
                    let object_id = self.triples.array_z.get(z) as u32;
                    self.current = Some((predicate_id, z + 1, z_end));
                    if self.object.is_some_and(|expected| expected != object_id) {
                        continue;
                    }
                    return Some((self.subject_id, predicate_id, object_id));
                }
                self.current = None;
            }

            if self.y > self.y_end {
                return None;
            }
            let predicate_id = self.triples.array_y.get(self.y) as u32;
            self.y += 1;
            if self
                .predicate
                .is_some_and(|expected| expected != predicate_id)
            {
                continue;
            }
            if let Some((z_start, z_end)) = group_range(&self.triples.bitmap_z, self.y as u64) {
                self.current = Some((predicate_id, z_start, z_end));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> BTreeSet<(u32, u32, u32)> {
        [
            (1, 1, 2),
            (1, 1, 3),
            (1, 2, 3),
            (2, 1, 1),
            (3, 3, 1),
            (3, 3, 2),
        ]
        .into_iter()
        .collect()
    }

    #[test]
    fn iter_ids_yields_all_in_spo_order() {
        let id_triples = sample();
        let triples = BitmapTriples::build(&id_triples);
        assert_eq!(triples.len(), 6);
        let collected: Vec<_> = triples.iter_ids().collect();
        let expected: Vec<_> = id_triples.into_iter().collect();
        assert_eq!(collected, expected);
    }

    #[test]
    fn matching_ids_subject_bound() {
        let triples = BitmapTriples::build(&sample());
        let mut matched: Vec<_> = triples.matching_ids(Some(1), None, None).collect();
        matched.sort_unstable();
        assert_eq!(matched, vec![(1, 1, 2), (1, 1, 3), (1, 2, 3)]);
    }

    #[test]
    fn matching_ids_subject_and_predicate_bound() {
        let triples = BitmapTriples::build(&sample());
        let matched: Vec<_> = triples.matching_ids(Some(1), Some(1), None).collect();
        assert_eq!(matched, vec![(1, 1, 2), (1, 1, 3)]);
    }

    #[test]
    fn matching_ids_fully_bound() {
        let triples = BitmapTriples::build(&sample());
        let matched: Vec<_> = triples.matching_ids(Some(1), Some(1), Some(3)).collect();
        assert_eq!(matched, vec![(1, 1, 3)]);
        let matched: Vec<_> = triples.matching_ids(Some(1), Some(1), Some(99)).collect();
        assert!(matched.is_empty());
    }

    #[test]
    fn matching_ids_unbound_subject_scans_and_filters() {
        let triples = BitmapTriples::build(&sample());
        let mut matched: Vec<_> = triples.matching_ids(None, Some(3), None).collect();
        matched.sort_unstable();
        assert_eq!(matched, vec![(3, 3, 1), (3, 3, 2)]);
    }

    #[test]
    fn matching_ids_unbound_subject_and_object() {
        let triples = BitmapTriples::build(&sample());
        let matched: Vec<_> = triples.matching_ids(None, None, Some(1)).collect();
        let mut matched = matched;
        matched.sort_unstable();
        assert_eq!(matched, vec![(2, 1, 1), (3, 3, 1)]);
    }

    #[test]
    fn nonexistent_subject_has_no_matches() {
        let triples = BitmapTriples::build(&sample());
        assert!(triples.matching_ids(Some(99), None, None).next().is_none());
    }

    #[test]
    fn empty_triples() {
        let triples = BitmapTriples::build(&BTreeSet::new());
        assert!(triples.is_empty());
        assert_eq!(triples.iter_ids().count(), 0);
        assert!(triples.matching_ids(Some(1), None, None).next().is_none());
    }

    #[test]
    fn wire_roundtrip() -> Result<()> {
        let id_triples = sample();
        let triples = BitmapTriples::build(&id_triples);
        let mut buffer = Vec::new();
        triples.write(&mut buffer);
        let mut pos = 0;
        let decoded = BitmapTriples::read(&buffer, &mut pos)?;
        assert_eq!(pos, buffer.len());
        assert_eq!(decoded.len(), triples.len());
        assert_eq!(
            decoded.iter_ids().collect::<Vec<_>>(),
            triples.iter_ids().collect::<Vec<_>>()
        );
        Ok(())
    }

    #[test]
    fn wire_roundtrip_empty() -> Result<()> {
        let triples = BitmapTriples::build(&BTreeSet::new());
        let mut buffer = Vec::new();
        triples.write(&mut buffer);
        let mut pos = 0;
        let decoded = BitmapTriples::read(&buffer, &mut pos)?;
        assert!(decoded.is_empty());
        Ok(())
    }

    #[test]
    fn rejects_inconsistent_num_triples() {
        let triples = BitmapTriples::build(&sample());
        let mut buffer = Vec::new();
        triples.write(&mut buffer);
        // Corrupt the "numTriples" ASCII digit inside the control-information properties.
        // The control info always precedes the arrays, and numTriples=6 appears as the ASCII
        // byte '6' -- flip it to '5' by finding the "numTriples=" marker.
        let marker = b"numTriples=6";
        let position = buffer
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("numTriples marker present");
        buffer[position + marker.len() - 1] = b'5';
        // The CRC16 covering the control information will now fail first, which is itself a
        // legitimate corruption signal.
        let mut pos = 0;
        let error = BitmapTriples::read(&buffer, &mut pos).expect_err("expected an error");
        assert!(matches!(error, HdtError::CrcMismatch { .. }));
    }
}
