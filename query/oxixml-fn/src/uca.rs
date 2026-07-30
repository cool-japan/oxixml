//! The Unicode Collation Algorithm collation URIs of
//! [XSLT 3.0 §5.3.4](https://www.w3.org/TR/xslt-30/#uca-collation-uri), which
//! [F&O 3.1 §5.3.5](https://www.w3.org/TR/xpath-functions-31/#uca-collations) adopts for every
//! collation-sensitive function.
//!
//! A URI of the form
//! `http://www.w3.org/2013/collation/UCA?lang=en;strength=primary;caseFirst=upper` names a
//! comparison by *levels*: base letters first, then accents, then case, then the punctuation and
//! whitespace that the `alternate` parameter may have set aside, and finally the code points
//! themselves.
//!
//! # What this implements
//!
//! The level structure of [UTS #10](https://www.unicode.org/reports/tr10/) over the Unicode
//! canonical decomposition, with the parameters `strength`, `alternate`, `maxVariable`,
//! `backwards`, `caseLevel`, `caseFirst`, `numeric` and `normalization` all honoured:
//!
//! * **primary** — the base character, case- and accent-blind, from `nfd` plus simple case
//!   folding;
//! * **secondary** — the combining marks the decomposition produced, compared left to right, or
//!   right to left under `backwards=yes`;
//! * **tertiary** — case, with lower before upper unless `caseFirst=upper` says otherwise;
//! * **quaternary** — the variable characters, which `alternate=shifted` defers to this level
//!   and `alternate=blanked` discards altogether;
//! * **identical** — the `nfd` code points.
//!
//! What it does *not* implement is the DUCET's language-specific tailoring: `lang` is accepted
//! and validated, but the ordering it produces is the root one. That is a documented gap, not a
//! silent approximation — [`UcaCollation::is_tailored`] reports it, and a URI that demands a
//! tailoring this collation cannot give with `fallback=no` is rejected with `FOCH0002`.

use crate::collation::Collation;
use crate::error::{FnError, FnErrorCode, FnResult};
use oxixml_unicode::case::{simple_fold, simple_lowercase};
use oxixml_unicode::gc::GeneralCategory;
use oxixml_unicode::norm::nfd;
use std::cmp::Ordering;

/// The URI every UCA collation name starts with.
pub const UCA_COLLATION_BASE: &str = "http://www.w3.org/2013/collation/UCA";

/// The comparison levels a UCA collation may run to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    /// Base characters only.
    Primary,
    /// Base characters and accents.
    Secondary,
    /// Base characters, accents and case.
    Tertiary,
    /// Also the variable characters `alternate=shifted` set aside.
    Quaternary,
    /// Also the code points themselves.
    Identical,
}

/// How the *variable* characters — whitespace and punctuation — take part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alternate {
    /// They are ordinary characters, weighed at the primary level. The default.
    NonIgnorable,
    /// They are ignored at every level.
    Blanked,
    /// They are ignored at the first three levels and compared at the fourth.
    Shifted,
}

/// Which characters count as variable, from the least to the most inclusive.
///
/// The four *reordering groups* of [UTS #35
/// §3.6](https://www.unicode.org/reports/tr35/tr35-collation.html#Common_Settings) nest in the
/// order `space` ⊂ `punct` ⊂ `symbol` ⊂ `currency`: currency symbols sort *after* the general
/// symbols in the root order, so naming `symbol` leaves currency alone while naming `currency`
/// takes both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MaxVariable {
    /// Whitespace only.
    Space,
    /// Whitespace and punctuation. The default.
    Punct,
    /// Whitespace, punctuation and the general symbols — but not currency.
    Symbol,
    /// Whitespace, punctuation and every symbol, currency included.
    Currency,
}

/// A collation named by a `http://www.w3.org/2013/collation/UCA` URI.
#[derive(Debug, Clone)]
pub struct UcaCollation {
    uri: String,
    language: Option<String>,
    strength: Strength,
    alternate: Alternate,
    max_variable: MaxVariable,
    backwards: bool,
    case_level: bool,
    upper_first: bool,
    numeric: bool,
}

/// One character's contribution to the sort key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Element {
    /// The base character's weight, with a digit run's numeric value in the low half.
    primary: u64,
    /// The combining marks that followed the base character, folded into one weight.
    secondary: u64,
    /// `0` for lower case and caseless characters, `1` for upper case.
    tertiary: u8,
    /// Whether this element is a variable character.
    variable: bool,
}

impl UcaCollation {
    /// Reads a UCA collation URI.
    ///
    /// Returns `Ok(None)` when `uri` does not name a UCA collation at all, so that a registry can
    /// go on looking.
    ///
    /// # Errors
    ///
    /// [`FnErrorCode::Foch0002`] when the URI *is* a UCA URI but carries a parameter, or a
    /// parameter value, that the specification does not define.
    pub fn parse(uri: &str) -> FnResult<Option<Self>> {
        let Some(rest) = uri.strip_prefix(UCA_COLLATION_BASE) else {
            return Ok(None);
        };
        let mut collation = Self {
            uri: uri.to_owned(),
            language: None,
            strength: Strength::Tertiary,
            alternate: Alternate::NonIgnorable,
            max_variable: MaxVariable::Punct,
            backwards: false,
            case_level: false,
            upper_first: false,
            numeric: false,
        };
        let parameters = match rest {
            "" => "",
            rest => rest.strip_prefix('?').ok_or_else(|| unsupported(uri))?,
        };
        // XSLT 3.0 §5.3.4: `fallback=no` says the caller would rather have `FOCH0002` than an
        // approximation, and `fallback=yes` — the default — says a parameter this implementation
        // cannot honour, or does not recognise at all, is to be *ignored*. The flag governs
        // every other parameter, so it is read first however late in the URI it appears.
        let mut fallback = true;
        for parameter in parameters.split(';').filter(|part| !part.is_empty()) {
            if let Some(("fallback", value)) = parameter.split_once('=') {
                fallback = yes_no(uri, value)?;
            }
        }
        // A parameter this implementation cannot honour exactly: reported only under
        // `fallback=no`, and otherwise left at the default.
        let unhonoured = |()| -> FnResult<()> {
            if fallback {
                Ok(())
            } else {
                Err(unsupported(uri))
            }
        };
        for parameter in parameters.split(';').filter(|part| !part.is_empty()) {
            let Some((key, value)) = parameter.split_once('=') else {
                unhonoured(())?;
                continue;
            };
            match key {
                "fallback" => {}
                "lang" => collation.language = Some(value.to_owned()),
                // The DUCET version and the reordering groups both need the weight *table* this
                // collation approximates from the canonical decomposition, so neither can be
                // honoured exactly.
                "version" | "reorder" => unhonoured(())?,
                "strength" => {
                    collation.strength = match value {
                        "primary" | "1" => Strength::Primary,
                        "secondary" | "2" => Strength::Secondary,
                        "tertiary" | "3" => Strength::Tertiary,
                        "quaternary" | "4" => Strength::Quaternary,
                        "identical" | "5" => Strength::Identical,
                        _ => {
                            unhonoured(())?;
                            collation.strength
                        }
                    };
                }
                "alternate" => {
                    collation.alternate = match value {
                        "non-ignorable" => Alternate::NonIgnorable,
                        "blanked" => Alternate::Blanked,
                        "shifted" => Alternate::Shifted,
                        _ => {
                            unhonoured(())?;
                            collation.alternate
                        }
                    };
                }
                "maxVariable" => {
                    collation.max_variable = match value {
                        "space" => MaxVariable::Space,
                        "punct" => MaxVariable::Punct,
                        "currency" => MaxVariable::Currency,
                        "symbol" => MaxVariable::Symbol,
                        _ => {
                            unhonoured(())?;
                            collation.max_variable
                        }
                    };
                }
                "backwards" => collation.backwards = optional_yes_no(uri, value, fallback)?,
                "normalization" => {
                    // This collation always decomposes, so `normalization=yes` is the behaviour
                    // either way and `normalization=no` costs nothing to honour as `yes`.
                    optional_yes_no(uri, value, fallback)?;
                }
                "caseLevel" => collation.case_level = optional_yes_no(uri, value, fallback)?,
                "caseFirst" => {
                    collation.upper_first = match value {
                        "upper" => true,
                        "lower" => false,
                        _ => {
                            unhonoured(())?;
                            collation.upper_first
                        }
                    };
                }
                "numeric" => collation.numeric = optional_yes_no(uri, value, fallback)?,
                _ => unhonoured(())?,
            }
        }
        // A language tailoring is the one thing this collation cannot supply. `fallback=no` says
        // the caller would rather have an error than the root ordering.
        if !fallback && collation.is_tailored() {
            return Err(unsupported(uri));
        }
        Ok(Some(collation))
    }

    /// Whether the URI asked for a language tailoring, which this collation does not have and
    /// answers with the root ordering instead.
    #[must_use]
    pub fn is_tailored(&self) -> bool {
        self.language
            .as_deref()
            .is_some_and(|language| !language.eq_ignore_ascii_case("en"))
    }

    /// Whether `character` is one the `alternate` parameter may set aside.
    fn is_variable(&self, character: char) -> bool {
        let category = oxixml_unicode::gc::general_category(character);
        let space = matches!(
            category,
            GeneralCategory::SpaceSeparator
                | GeneralCategory::LineSeparator
                | GeneralCategory::ParagraphSeparator
        ) || character == '\t'
            || character == '\n'
            || character == '\r';
        let punctuation = matches!(
            category,
            GeneralCategory::ConnectorPunctuation
                | GeneralCategory::DashPunctuation
                | GeneralCategory::OpenPunctuation
                | GeneralCategory::ClosePunctuation
                | GeneralCategory::InitialPunctuation
                | GeneralCategory::FinalPunctuation
                | GeneralCategory::OtherPunctuation
        );
        let currency = matches!(category, GeneralCategory::CurrencySymbol);
        let symbol = matches!(
            category,
            GeneralCategory::MathSymbol
                | GeneralCategory::ModifierSymbol
                | GeneralCategory::OtherSymbol
        );
        match self.max_variable {
            MaxVariable::Space => space,
            MaxVariable::Punct => space || punctuation,
            MaxVariable::Symbol => space || punctuation || symbol,
            MaxVariable::Currency => space || punctuation || symbol || currency,
        }
    }

    /// The collation elements of a string: one per base character of its decomposition, with a
    /// run of digits collapsed into one element when `numeric=yes`.
    fn elements(&self, value: &str) -> Vec<Element> {
        let decomposed = nfd(value);
        let characters: Vec<char> = decomposed.chars().collect();
        let mut elements = Vec::with_capacity(characters.len());
        let mut index = 0;
        while index < characters.len() {
            let base = characters[index];
            if is_combining(base) {
                // A stray mark with no base character of its own becomes an element of its own.
                elements.push(Element {
                    primary: u64::from(base as u32) << 32,
                    secondary: 0,
                    tertiary: 0,
                    variable: false,
                });
                index += 1;
                continue;
            }
            if self.numeric && base.is_ascii_digit() {
                let start = index;
                while characters
                    .get(index)
                    .is_some_and(|character| character.is_ascii_digit())
                {
                    index += 1;
                }
                let digits: String = characters[start..index].iter().collect();
                let magnitude = digits.trim_start_matches('0');
                let value = magnitude.parse::<u32>().unwrap_or(u32::MAX);
                elements.push(Element {
                    primary: (u64::from('0' as u32) << 32) | u64::from(value),
                    secondary: 0,
                    tertiary: 0,
                    variable: false,
                });
                continue;
            }
            index += 1;
            let mut secondary = 0_u64;
            while characters.get(index).is_some_and(|c| is_combining(*c)) {
                secondary = secondary
                    .wrapping_mul(1_000_003)
                    .wrapping_add(u64::from(characters[index] as u32));
                index += 1;
            }
            elements.push(Element {
                primary: u64::from(simple_fold(base) as u32) << 32,
                secondary,
                // Upper case is exactly "has a lower-case form of its own".
                tertiary: u8::from(simple_lowercase(base) != base),
                variable: self.is_variable(base),
            });
        }
        elements
    }

    /// Whether an element takes part in the first three levels.
    fn counts(&self, element: &Element) -> bool {
        !(element.variable && self.alternate != Alternate::NonIgnorable)
    }

    fn case_weight(&self, element: &Element) -> u8 {
        if self.upper_first {
            1 - element.tertiary
        } else {
            element.tertiary
        }
    }
}

fn is_combining(character: char) -> bool {
    matches!(
        oxixml_unicode::gc::general_category(character),
        GeneralCategory::NonspacingMark
            | GeneralCategory::SpacingMark
            | GeneralCategory::EnclosingMark
    )
}

fn yes_no(uri: &str, value: &str) -> FnResult<bool> {
    match value {
        "yes" => Ok(true),
        "no" => Ok(false),
        _ => Err(unsupported(uri)),
    }
}

/// [`yes_no`] under the `fallback` rule: a value that is neither `yes` nor `no` is `FOCH0002`
/// only when `fallback=no`, and otherwise leaves the parameter at its default (`false`).
fn optional_yes_no(uri: &str, value: &str, fallback: bool) -> FnResult<bool> {
    match yes_no(uri, value) {
        Ok(flag) => Ok(flag),
        Err(error) if fallback => {
            let _ = error;
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

fn unsupported(uri: &str) -> FnError {
    FnError::new(
        FnErrorCode::Foch0002,
        format!("the collation `{uri}` is not supported"),
    )
}

impl Collation for UcaCollation {
    fn uri(&self) -> &str {
        &self.uri
    }

    fn compare(&self, left: &str, right: &str) -> Ordering {
        let a = self.elements(left);
        let b = self.elements(right);

        let primaries = |elements: &[Element]| -> Vec<u64> {
            elements
                .iter()
                .filter(|element| self.counts(element))
                .map(|element| element.primary)
                .collect()
        };
        let order = primaries(&a).cmp(&primaries(&b));
        if order != Ordering::Equal {
            return order;
        }

        if self.strength >= Strength::Secondary {
            let secondaries = |elements: &[Element]| -> Vec<u64> {
                let mut weights: Vec<u64> = elements
                    .iter()
                    .filter(|element| self.counts(element))
                    .map(|element| element.secondary)
                    .collect();
                if self.backwards {
                    weights.reverse();
                }
                weights
            };
            let order = secondaries(&a).cmp(&secondaries(&b));
            if order != Ordering::Equal {
                return order;
            }
        }

        if self.case_level || self.strength >= Strength::Tertiary {
            let cases = |elements: &[Element]| -> Vec<u8> {
                elements
                    .iter()
                    .filter(|element| self.counts(element))
                    .map(|element| self.case_weight(element))
                    .collect()
            };
            let order = cases(&a).cmp(&cases(&b));
            if order != Ordering::Equal {
                return order;
            }
        }

        if self.strength >= Strength::Quaternary && self.alternate == Alternate::Shifted {
            // UTS #10 §3.2.2, *shifted*: at the fourth level a variable element weighs its own
            // primary weight and every other element weighs `FFFF`, the maximum. That is what
            // makes `a-bc` sort *before* `abc` — the hyphen's weight loses to the `FFFF` that
            // `b` contributes in the same position — rather than after it, which collecting
            // only the variables would give.
            let variables = |elements: &[Element]| -> Vec<u64> {
                elements
                    .iter()
                    .map(|element| {
                        if element.variable {
                            element.primary
                        } else {
                            u64::MAX
                        }
                    })
                    .collect()
            };
            let order = variables(&a).cmp(&variables(&b));
            if order != Ordering::Equal {
                return order;
            }
        }

        if self.strength >= Strength::Identical {
            return nfd(left).cmp(&nfd(right));
        }
        Ordering::Equal
    }

    fn sort_key(&self, value: &str) -> Option<Vec<u8>> {
        // UTS #10 §7: a sort key is the levels laid end to end, each terminated by a separator
        // lower than any weight it can contain, so that comparing two keys byte by byte gives
        // the same answer as comparing level by level. `0x00` is that separator; every weight is
        // written big-endian above it.
        let elements = self.elements(value);
        let mut key = Vec::with_capacity(elements.len() * 12);
        for element in elements.iter().filter(|element| self.counts(element)) {
            key.extend_from_slice(&element.primary.to_be_bytes());
            key.push(1);
        }
        if self.strength >= Strength::Secondary {
            key.push(0);
            let mut weights: Vec<u64> = elements
                .iter()
                .filter(|element| self.counts(element))
                .map(|element| element.secondary)
                .collect();
            if self.backwards {
                weights.reverse();
            }
            for weight in weights {
                key.extend_from_slice(&weight.to_be_bytes());
                key.push(1);
            }
        }
        if self.case_level || self.strength >= Strength::Tertiary {
            key.push(0);
            for element in elements.iter().filter(|element| self.counts(element)) {
                // The case weight already answers `caseFirst`, so the key orders the way the
                // collation does: `caseFirst=lower` puts `abc` before `ABC`.
                key.push(self.case_weight(element) + 1);
            }
        }
        if self.strength >= Strength::Quaternary && self.alternate == Alternate::Shifted {
            key.push(0);
            for element in &elements {
                let weight = if element.variable {
                    element.primary
                } else {
                    u64::MAX
                };
                key.extend_from_slice(&weight.to_be_bytes());
                key.push(1);
            }
        }
        if self.strength >= Strength::Identical {
            key.push(0);
            key.extend_from_slice(nfd(value).as_bytes());
        }
        Some(key)
    }

    fn is_ignorable_unit(&self, unit: char) -> bool {
        // `alternate="blanked"` gives the variable characters no weight at any level, so a
        // substring match must step over them on both sides. `alternate="shifted"` only defers
        // them to the quaternary level, which a match at tertiary strength or below likewise
        // never looks at.
        match self.alternate {
            Alternate::NonIgnorable => false,
            Alternate::Blanked => self.is_variable(unit),
            Alternate::Shifted => self.strength < Strength::Quaternary && self.is_variable(unit),
        }
    }

    fn collation_units(&self, value: &str) -> Option<Vec<char>> {
        // One unit per *input* character, so that a match reports offsets in the original
        // string, folded to exactly the levels this collation compares at:
        //
        // * primary — the base of the character's own decomposition, case-folded, so both the
        //   accent and the case are invisible;
        // * secondary — the character itself, case-folded: `dâta` no longer matches `data`,
        //   because the accent is a *secondary* difference and this collation sees that level;
        // * tertiary and above (or any strength with `caseLevel=yes`) — the character as
        //   written, since case is significant too.
        Some(
            value
                .chars()
                .map(|character| {
                    let unit = if self.strength == Strength::Primary {
                        let decomposed = nfd(&character.to_string());
                        decomposed
                            .chars()
                            .find(|c| !is_combining(*c))
                            .unwrap_or(character)
                    } else {
                        character
                    };
                    if self.strength <= Strength::Secondary && !self.case_level {
                        simple_fold(unit)
                    } else {
                        unit
                    }
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collation(parameters: &str) -> UcaCollation {
        UcaCollation::parse(&format!("{UCA_COLLATION_BASE}?{parameters}"))
            .expect("a valid UCA URI")
            .expect("a UCA collation")
    }

    #[test]
    fn a_non_uca_uri_is_not_recognised() -> FnResult<()> {
        assert!(UcaCollation::parse("urn:example:other")?.is_none());
        Ok(())
    }

    /// XSLT 3.0 §5.3.4: an undefined parameter, or an undefined value for a defined one, is
    /// `FOCH0002` under `fallback=no` and *ignored* under the default `fallback=yes`.
    #[test]
    fn an_undefined_parameter_is_foch0002_only_without_fallback() {
        for parameters in ["nonsense=1", "strength=nope", "caseFirst=sideways"] {
            let tolerated = UcaCollation::parse(&format!("{UCA_COLLATION_BASE}?{parameters}"))
                .expect("fallback=yes ignores what it cannot honour");
            assert!(tolerated.is_some());
            let error =
                UcaCollation::parse(&format!("{UCA_COLLATION_BASE}?{parameters};fallback=no"))
                    .expect_err("rejected");
            assert!(error.is(FnErrorCode::Foch0002), "for `{parameters}`");
        }
        // `fallback` may follow the parameter it governs, and still governs it.
        let error = UcaCollation::parse(&format!("{UCA_COLLATION_BASE}?fallback=no;reorder=digit"))
            .expect_err("rejected");
        assert!(error.is(FnErrorCode::Foch0002));
        // The DUCET version and the reordering groups both need the weight table this collation
        // approximates, so `fallback=no` rejects them too.
        for parameters in ["version=9.0", "reorder=Z,digit"] {
            assert!(
                UcaCollation::parse(&format!("{UCA_COLLATION_BASE}?{parameters}"))
                    .expect("fallback=yes ignores them")
                    .is_some()
            );
            assert!(
                UcaCollation::parse(&format!("{UCA_COLLATION_BASE}?{parameters};fallback=no"))
                    .is_err(),
                "for `{parameters}`"
            );
        }
    }

    #[test]
    fn primary_strength_ignores_case_and_accents() {
        let uca = collation("lang=en;strength=primary");
        assert_eq!(uca.compare("database", "DATABASE"), Ordering::Equal);
        assert_eq!(uca.compare("database", "DÃTABASE"), Ordering::Equal);
        assert_eq!(uca.compare("database", "Databases"), Ordering::Less);
        assert_eq!(uca.compare("databases", "Database"), Ordering::Greater);
    }

    #[test]
    fn secondary_strength_sees_accents_but_not_case() {
        let uca = collation("lang=en;strength=secondary");
        assert_eq!(uca.compare("database", "DATABASE"), Ordering::Equal);
        assert_ne!(uca.compare("database", "DÃTABASE"), Ordering::Equal);
        assert_eq!(uca.compare("database", "Databases"), Ordering::Less);
    }

    #[test]
    fn tertiary_strength_sees_case_in_the_order_case_first_asks_for() {
        let lower = collation("lang=en;strength=tertiary;caseFirst=lower");
        let upper = collation("lang=en;strength=tertiary;caseFirst=upper");
        assert_eq!(lower.compare("database", "Database"), Ordering::Less);
        assert_eq!(upper.compare("database", "Database"), Ordering::Greater);
        assert_eq!(lower.compare("databases", "Database"), Ordering::Greater);
        assert_eq!(lower.compare("dâtabases", "Database"), Ordering::Greater);
        assert_ne!(
            collation("lang=en;strength=tertiary").compare("database", "DATABASE"),
            Ordering::Equal
        );
    }

    #[test]
    fn the_case_level_can_be_asked_for_on_its_own() {
        let uca = collation("lang=en;strength=primary;caseLevel=yes");
        assert_eq!(uca.compare("DATABASE", "DÃTABASE"), Ordering::Equal);
        let lower = collation("lang=en;strength=primary;caseLevel=yes;caseFirst=lower");
        assert_eq!(lower.compare("DATABASE", "DÃTAbase"), Ordering::Greater);
    }

    #[test]
    fn backwards_compares_accents_from_the_right() {
        let forwards = collation("lang=en;strength=tertiary");
        let backwards = collation("lang=en;strength=tertiary;backwards=yes");
        assert_eq!(forwards.compare("DATABÃSE", "DÃTABASE"), Ordering::Less);
        assert_eq!(backwards.compare("DATABÃSE", "DÃTABASE"), Ordering::Greater);
    }

    #[test]
    fn numeric_compares_digit_runs_by_value() {
        let uca = collation("lang=en;numeric=yes");
        assert_eq!(uca.compare("Chap2", "Chap10"), Ordering::Less);
        assert_eq!(uca.compare("Chap2-b", "Chap10-b"), Ordering::Less);
    }

    #[test]
    fn the_alternate_parameter_decides_what_a_space_costs() {
        let blanked_t = collation("lang=en;alternate=blanked;strength=tertiary");
        let blanked_q = collation("lang=en;alternate=blanked;strength=quaternary");
        let blanked_i = collation("lang=en;alternate=blanked;strength=identical");
        assert_eq!(blanked_t.compare("database", "data base"), Ordering::Equal);
        assert_eq!(blanked_q.compare("database", "data base"), Ordering::Equal);
        assert_ne!(blanked_i.compare("database", "data base"), Ordering::Equal);

        let shifted_t = collation("lang=en;alternate=shifted;strength=tertiary");
        let shifted_q = collation("lang=en;alternate=shifted;strength=quaternary");
        assert_eq!(shifted_t.compare("database", "data base"), Ordering::Equal);
        assert_ne!(shifted_q.compare("database", "data base"), Ordering::Equal);
    }

    #[test]
    fn substring_matching_works_at_primary_strength() {
        let uca = collation("lang=en;strength=primary");
        assert_eq!(uca.collation_units("Ábc"), Some(vec!['a', 'b', 'c']));
    }

    /// A collation unit has to carry exactly the differences the collation's strength can see,
    /// or `fn:contains` finds matches `fn:compare` would call unequal.
    #[test]
    fn collation_units_carry_the_differences_the_strength_sees() {
        let primary = collation("lang=en;strength=primary");
        let secondary = collation("lang=en;strength=secondary");
        let tertiary = collation("lang=en;strength=tertiary");
        assert_eq!(
            primary.collation_units("dÂta"),
            Some("data".chars().collect())
        );
        assert_eq!(
            secondary.collation_units("dÂta"),
            Some("dâta".chars().collect()),
            "an accent is a secondary difference, so it survives; case does not"
        );
        assert_eq!(
            tertiary.collation_units("dÂta"),
            Some("dÂta".chars().collect()),
            "case is a tertiary difference"
        );
        assert_eq!(
            collation("lang=en;strength=primary;caseLevel=yes").collation_units("dAta"),
            Some("dAta".chars().collect()),
            "caseLevel=yes makes case visible even at primary strength"
        );
    }

    /// UTS #10 §3.2.2: under `alternate=shifted` a *non*-variable element weighs the maximum at
    /// the fourth level, so a variable one placed against it loses.
    #[test]
    fn shifted_quaternary_weights_put_a_variable_before_an_ordinary_character() {
        let quaternary = collation("lang=en;strength=quaternary;alternate=shifted");
        assert_eq!(quaternary.compare("a-bc", "abc"), Ordering::Less);
        assert_eq!(quaternary.compare("abc", "a-bc"), Ordering::Greater);
        assert_eq!(
            collation("lang=en;strength=tertiary;alternate=shifted").compare("a-bc", "abc"),
            Ordering::Equal,
            "below the fourth level the hyphen is invisible"
        );
        let space = collation("lang=en;strength=quaternary;alternate=shifted;maxVariable=space");
        assert_eq!(space.compare("database", "data base"), Ordering::Greater);
    }

    /// The reordering groups nest `space` ⊂ `punct` ⊂ `symbol` ⊂ `currency`.
    #[test]
    fn max_variable_names_the_widest_group_that_is_variable() {
        let symbol = collation("lang=en;alternate=shifted;maxVariable=symbol");
        let currency = collation("lang=en;alternate=shifted;maxVariable=currency");
        assert_eq!(
            symbol.compare("data=base", "data$base"),
            Ordering::Greater,
            "`=` is variable and ignored, `$` is not, and `$` sorts before `b`"
        );
        assert_eq!(
            currency.compare("data=base", "data$base"),
            Ordering::Equal,
            "naming currency makes both variable"
        );
    }

    /// F&O 3.1 §5.3.8: the ordering of collation keys reflects the ordering of the strings.
    #[test]
    fn a_sort_key_orders_the_way_the_collation_does() {
        for parameters in [
            "lang=en;caseFirst=lower",
            "lang=en;caseFirst=upper",
            "lang=en;strength=primary",
            "lang=en;strength=secondary",
        ] {
            let uca = collation(parameters);
            for (left, right) in [("abc", "ABC"), ("dâta", "data"), ("a", "b")] {
                let keys = uca
                    .sort_key(left)
                    .expect("a key")
                    .cmp(&uca.sort_key(right).expect("a key"));
                assert_eq!(
                    keys,
                    uca.compare(left, right),
                    "`{left}` vs `{right}` under `{parameters}`"
                );
            }
        }
    }
}
