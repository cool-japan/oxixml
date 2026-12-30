//! Checks the references in an attribute value, and in the replacement text of the entities
//! it refers to.

use crate::XmlVersion;
use crate::errors::WellFormedError;
use crate::wellformed::chars::{is_name, is_ncname};
use crate::wellformed::dtd::{Checked, Dtd, Entity, check_character_reference};
use crate::wellformed::limits::{Budget, Limits, Tally};
use crate::wellformed::{CheckedEntities, CheckedEntity};

/// The replacement text of an entity open in an attribute value, or the value itself, and what
/// had been charged when it was opened.
struct Text<'t> {
    /// What remains to be checked.
    rest: &'t str,
    /// The charges made before those for the entities the text refers to.
    before: Tally,
    /// The most entities open at once so far while the text was.
    deepest: usize,
    /// The length of the replacement text.
    len: usize,
}

/// What an attribute value is checked against.
pub(crate) struct ValueChecker<'c> {
    /// The declarations in force.
    pub(crate) dtd: &'c Dtd,
    /// The version of the document.
    pub(crate) version: XmlVersion,
    /// Whether an entity name referred to must be an `NCName`.
    pub(crate) namespace_aware: bool,
    /// The budget each expansion is charged against.
    pub(crate) budget: &'c Budget,
    /// The limits of the budget and of the nesting of entities.
    pub(crate) limits: &'c Limits,
}

impl ValueChecker<'_> {
    /// Validates every `&...;` reference of an attribute value, expanding internal
    /// general entities so that the constraints apply to their replacement text too.
    ///
    /// `stack` carries the names of the entities currently being expanded and is used
    /// to detect the recursion that the [No Recursion] constraint forbids.
    ///
    /// The replacement text of each entity being expanded is followed on a list, the
    /// innermost last, rather than by a call of its own: the nesting of entities,
    /// which the limits bound, does not grow the stack.
    ///
    /// An entity that refers to others is followed once: `checked` keeps what that took, and a
    /// later reference is charged the same at once, unless that would pass a limit, in which case
    /// it is followed again, which finds where (see [`CheckedEntity`]). `checked` must come from
    /// checks of attribute values against the same declarations.
    ///
    /// [No Recursion]: https://www.w3.org/TR/xml/#norecursion
    pub(crate) fn check(
        &self,
        value: &str,
        stack: &mut Vec<String>,
        checked: &mut CheckedEntities,
    ) -> Checked<()> {
        // Most values refer to nothing, and need no list.
        if !value.contains('&') {
            return Ok(());
        }
        // The shared budget is read once and charged once.
        let start = self.budget.tally();
        let mut tally = start;
        let open = stack.len();
        let outcome = self
            .follow(value, stack, checked, &mut tally)
            .map_err(|error| told_of(stack.get(open..).unwrap_or_default(), error));
        stack.truncate(open);
        self.budget.add(tally.since(start));
        // The value may be in the content of an entity, whose own depth this adds to.
        outcome.map(|deepest| self.budget.reach(deepest))
    }

    /// Does the work of [`Self::check`], leaving in `stack` the entities open at an error, and
    /// returns the most entities that were open at once.
    fn follow(
        &self,
        value: &str,
        stack: &mut Vec<String>,
        checked: &mut CheckedEntities,
        tally: &mut Tally,
    ) -> Checked<usize> {
        let mut around: Vec<Text<'_>> = Vec::new();
        let mut text = Text {
            rest: value,
            before: *tally,
            deepest: stack.len(),
            len: 0,
        };
        loop {
            let Some(at) = find_ascii(text.rest, b'&') else {
                let Some(mut outer) = around.pop() else {
                    return Ok(text.deepest);
                };
                outer.deepest = outer.deepest.max(text.deepest);
                if let Some(name) = stack.pop() {
                    let spent = tally.since(text.before);
                    checked.entry(name).or_insert(CheckedEntity {
                        depth: text.deepest - stack.len(),
                        expansions: 1 + spent.expansions,
                        bytes: text.len + spent.bytes,
                    });
                }
                text = outer;
                continue;
            };
            let after = &text.rest[at + 1..];
            let Some(end) = find_ascii(after, b';') else {
                return Err(WellFormedError::InvalidReference(format!(
                    "&{}",
                    after.chars().take(12).collect::<String>()
                )));
            };
            let name = &after[..end];
            text.rest = &after[end + 1..];
            let Some(replacement) = self.replacement(name, stack)? else {
                continue;
            };
            // The text itself, which every reference to the entity opens one level down.
            text.deepest = text.deepest.max(stack.len() + 1);
            if replacement.refers
                && let Some(known) = checked.get(name)
                && stack.len().saturating_add(known.depth) <= self.limits.depth
                && tally.charge_all(known.expansions, known.bytes, self.limits)
            {
                text.deepest = text.deepest.max(stack.len() + known.depth);
                continue;
            }
            tally.charge(name, replacement.text.len(), self.limits)?;
            if replacement.refers {
                #[cfg(test)]
                self.budget
                    .texts_read
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                stack.push(name.to_owned());
                let inner = Text {
                    rest: &replacement.text,
                    before: *tally,
                    deepest: stack.len(),
                    len: replacement.text.len(),
                };
                around.push(std::mem::replace(&mut text, inner));
            }
        }
    }

    /// Validates one reference of an attribute value, given the text between `&`
    /// and `;`, and returns the replacement text of the internal entity it refers to,
    /// if it does.
    fn replacement(&self, name: &str, stack: &[String]) -> Checked<Option<&ReplacementText>> {
        if name.starts_with('#') {
            return check_character_reference(name, self.version).map(|()| None);
        }
        if matches!(name, "amp" | "lt" | "gt" | "apos" | "quot") {
            return Ok(None);
        }
        let Some(entity) = self.dtd.entities.get(name) else {
            // The name of a declared entity was checked with its declaration.
            return Err(if !is_name(name) {
                WellFormedError::InvalidName(name.to_owned())
            } else if self.namespace_aware && !is_ncname(name) {
                WellFormedError::InvalidNcName(name.to_owned())
            } else if self.dtd.incomplete {
                return Ok(None);
            } else {
                WellFormedError::UndeclaredEntity(name.to_owned())
            });
        };
        match entity {
            Entity::Unparsed => Err(WellFormedError::UnparsedEntityReference(name.to_owned())),
            Entity::External => Err(WellFormedError::ExternalEntityInAttributeValue(
                name.to_owned(),
            )),
            Entity::Internal(replacement) => {
                if stack.iter().any(|open| open == name) {
                    return Err(WellFormedError::RecursiveEntity(name.to_owned()));
                }
                self.limits.check_depth(name, stack.len())?;
                if replacement.less_than {
                    return Err(WellFormedError::LessThanInAttributeValue(name.to_owned()));
                }
                Ok(Some(replacement))
            }
        }
    }
}

/// The replacement text of an internal entity, with what a reference to it in an attribute value
/// depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplacementText {
    /// The text itself.
    pub(crate) text: String,
    /// Whether it holds a `&`, so that there is something to check in it.
    refers: bool,
    /// Whether it holds a `<`, which no attribute value may refer to.
    less_than: bool,
}

impl From<String> for ReplacementText {
    fn from(text: String) -> Self {
        Self {
            refers: text.contains('&'),
            less_than: text.contains('<'),
            text,
        }
    }
}

/// `error`, met in the entities `open`, told as a problem of each of them, the innermost first.
/// Exhausting the expansion budget is a property of the document as a whole, so it is reported
/// as such instead.
fn told_of(open: &[String], error: WellFormedError) -> WellFormedError {
    if matches!(error, WellFormedError::EntityExpansionLimit { .. }) {
        return error;
    }
    open.iter()
        .rev()
        .fold(error, |error, entity| WellFormedError::IllFormedEntity {
            entity: entity.clone(),
            reason: error.to_string(),
        })
}

/// Where the ASCII character `byte` is first found in `text`. References are short and often
/// close together: the first bytes are looked at one by one, before the search that reads many at
/// once is set up.
fn find_ascii(text: &str, byte: u8) -> Option<usize> {
    const NEAR: usize = 16;
    let bytes = text.as_bytes();
    let near = bytes.len().min(NEAR);
    if let Some(at) = bytes[..near].iter().position(|&found| found == byte) {
        return Some(at);
    }
    if near == bytes.len() {
        return None;
    }
    // The search may not start inside a character, and what precedes `near` holds no `byte`.
    let start = (0..=near).rev().find(|&at| text.is_char_boundary(at))?;
    text[start..]
        .find(char::from(byte))
        .map(|found| start + found)
}

#[cfg(test)]
mod tests {
    use super::find_ascii;

    #[test]
    fn an_ascii_character_is_found_wherever_it_stands() {
        for before in 0..40 {
            for filler in ["a", "é", "あ", "𠮷"] {
                let text = format!("{}&{filler}&", filler.repeat(before));
                assert_eq!(find_ascii(&text, b'&'), text.find('&'), "{text}");
                assert_eq!(find_ascii(&text, b';'), None, "{text}");
            }
        }
    }
}
