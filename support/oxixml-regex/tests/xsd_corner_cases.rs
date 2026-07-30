//! Regression tests for the XSD-flavour (`Regex::xsd`) corner cases audited
//! against the [XSD Schema Test Suite][xsts] (`xsdtests`), which the ~62
//! pattern-facet failures reported by `oxixml-schema` point back to. Every
//! `pattern value='...'` facet across the whole suite (2577 schemas that use
//! exactly one `xs:pattern`) was checked against `Regex::xsd`; this file
//! reproduces the ones that came out wrong, cross-referenced by XSTS test
//! name (`msData/regex/<name>.xsd` in the suite).
//!
//! [xsts]: https://github.com/w3c/xsdtests

use oxixml_regex::{ForxCode, Regex};

// ---------------------------------------------------------------------------
// \p{Is...} block-escape legacy aliases (XSD 1.0/Unicode-3.1 spellings).
// ---------------------------------------------------------------------------

#[test]
fn legacy_block_alias_greek() {
    // XSTS reN8: `\p{IsGreek}`. Unicode has since renamed this block "Greek
    // and Coptic"; XSD's block-name table was never updated to match (W3C
    // www-xml-schema-comments bug 5486), so the legacy spelling must keep
    // working.
    let re = Regex::xsd("\\p{IsGreek}+").expect("known legacy block name");
    assert!(re.is_match("\u{03B1}\u{03B2}\u{03B3}")); // alpha beta gamma
    assert!(!re.is_match("abc"));
}

#[test]
fn legacy_block_alias_private_use() {
    // XSTS reL78/reL98/reL99/reM78/reM98/reM99/reN98/reN99: `\p{IsPrivateUse}`,
    // renamed "Private Use Area".
    let re = Regex::xsd("\\p{IsPrivateUse}+").expect("known legacy block name");
    assert!(re.is_match("\u{E000}"));
    assert!(!re.is_match("A"));
}

#[test]
fn legacy_block_alias_combining_marks_for_symbols() {
    // XSTS reL43/reM43/reN43: `\p{IsCombiningMarksforSymbols}`, renamed
    // "Combining Diacritical Marks for Symbols".
    let re = Regex::xsd("\\p{IsCombiningMarksforSymbols}+").expect("known legacy block name");
    assert!(re.is_match("\u{20D0}"));
    assert!(!re.is_match("A"));
}

#[test]
fn legacy_block_alias_combined_with_subtraction() {
    // XSTS RegexTest_433: exercises the alias resolution feeding straight
    // into ordinary class-subtraction parsing, with no separate fix needed.
    let re = Regex::xsd("[\\p{IsGreek}-[\\P{Lu}]]+").expect("alias plus subtraction");
    assert!(re.is_match("\u{0391}")); // GREEK CAPITAL LETTER ALPHA (Lu)
    assert!(!re.is_match("\u{03B1}")); // GREEK SMALL LETTER ALPHA (Ll), subtracted out
}

// ---------------------------------------------------------------------------
// \p{Is...} blocks that fall entirely inside the UTF-16 surrogate range.
// ---------------------------------------------------------------------------

#[test]
fn surrogate_blocks_compile_and_match_nothing() {
    // XSTS reN75 / "HighSurrogates": `\p{IsHighSurrogates}`.
    let high = Regex::xsd("\\p{IsHighSurrogates}+").expect("known block, unrepresentable range");
    // XSTS reM77: `\p{IsLowSurrogates}`.
    let low = Regex::xsd("\\p{IsLowSurrogates}?").expect("known block, unrepresentable range");
    // No `char` can ever be a surrogate code point (Rust's `char` is a
    // Unicode *scalar value*), so both must be incapable of matching
    // anything, over ordinary text and over the empty string alike.
    for sample in ["", "a", "\u{10000}", "\u{FFFF}"] {
        assert!(!high.is_match(sample), "high surrogates matched {sample:?}");
    }
    assert!(low.is_match("")); // `?` — zero occurrences is still a match.
    assert!(!low.is_match("a"));
}

// ---------------------------------------------------------------------------
// Degenerate character-class ranges (regression protection: XSD 1.1 accepts
// these; the crate already handled them correctly).
// ---------------------------------------------------------------------------

#[test]
fn degenerate_single_char_range_in_class() {
    // XSTS reH19/reH20/reH21: each carries two `<expected>` elements,
    // `version="1.0" validity="invalid"` and `version="1.1" validity="valid"`
    // — this crate targets XSD 1.1, so `valid` is the relevant one.
    // `[a-a-x-x]` is a class of "a", "-", and "x": two single-character
    // ranges (`a-a`, `x-x`) either side of a literal `-` that does not
    // itself start a second range.
    let re = Regex::xsd("[a-a-x-x]+").expect("valid under XSD 1.1");
    assert!(re.is_match("a-x"));
    assert!(re.is_match("xx--aa"));
    assert!(!re.is_match("b"));
}

#[test]
fn multiple_ranges_separated_by_literal_hyphens() {
    // XSTS reG26-reG33: same dual-`<expected>` shape, `valid` under 1.1.
    // `[a-c-1-4x-z-7-9]` chains three ranges (a-c, 1-4, x-z... reading
    // greedily) separated by literal '-' members.
    let re = Regex::xsd("[a-c-1-4x-z-7-9]*").expect("valid under XSD 1.1");
    assert!(re.is_match("a-1x-7"));
    assert!(re.is_match(""));
}

#[test]
fn hyphen_heavy_class_still_parses() {
    // XSTS reF20/reF21/reF22/reF23: same dual-`<expected>` shape as
    // reH19-reH21 above (`invalid` under 1.0, `valid` under 1.1, this
    // crate's target). `[^a-d-b-c]` is "not (a-d, or '-', or b-c)".
    let re = Regex::xsd("[^a-d-b-c]").expect("valid under XSD 1.1");
    assert!(re.is_match("z"));
    assert!(!re.is_match("a"));
    assert!(!re.is_match("-"));
}

#[test]
fn class_range_chaining_valid_in_xpath_dialect_too() {
    // Round-3 conformance uplift: a prior pass flagged the three tests
    // above (`[^a-d-b-c]`, `[a-c-1-4x-z-7-9]*`, `[a-a-x-x]+`) as needing a
    // fix in the *opposite* direction -- a second `-` opening a new range
    // right after a completed one "must be REJECTED per the XSD regex
    // grammar". Reproduced mechanically against the compiled crate and
    // both reference suites before touching any code, per the working
    // instructions; that claim does not hold for the XSD-1.1-targeting
    // dialect this crate implements (`Parser`'s doc comment; there is no
    // XSD-1.0 mode), and "reject" would be a regression, not a fix:
    //
    // * XSTS msMeta's `<schemaTest>` for reF20-23/reG26-33/reH19-21 all
    //   carry *both* `<expected version="1.0" validity="invalid"/>` *and*
    //   `<expected version="1.1" validity="valid"/>` -- XSD 1.1's errata
    //   (`RULE='14'`/`'15,16'`/`'22'` in the test annotations) relaxed
    //   exactly this rule: a `-` that cannot attach to a range falls back
    //   to a literal member instead of being a hard parse error.
    // * QT3 `fn-matches.re` encodes the identical split as sibling test
    //   cases carrying `<dependency type="xsd-version" value="..."/>`:
    //   `re00056` (`xsd-version=1.0`) expects `FORX0002` for
    //   `[^a-d-b-c]`, while `re00056a` (byte-for-byte the same pattern,
    //   `xsd-version=1.1`) expects success. Likewise `re00086`/`re00086a`
    //   for `[a-c-1-4x-z-7-9]*` and `re00102`/`re00102a` for `[a-a-x-x]+`.
    //
    // Confirmed here for the XPath dialect specifically (`Regex::xpath`),
    // which the XSD-only tests above do not exercise, using QT3's own
    // `re00086a` value list.
    let f = Regex::xpath("^(?:[^a-d-b-c])$", "").expect("valid under XSD 1.1");
    assert!(f.is_match("z"));
    assert!(!f.is_match("a"));
    assert!(!f.is_match("-"));

    let g = Regex::xpath("^(?:[a-c-1-4x-z-7-9]*)$", "").expect("valid under XSD 1.1");
    for s in [
        "",
        "a-1x-7",
        "c-4z-9",
        "a-1z-8a-1z-9",
        "a1z-9",
        "a-1z8",
        "a-1",
        "z-9",
    ] {
        assert!(g.is_match(s), "{s:?} should match (QT3 re00086a)");
    }

    let h = Regex::xpath("^(?:[a-a-x-x]+)$", "").expect("valid under XSD 1.1");
    assert!(h.is_match("a-x"));
    assert!(!h.is_match("j"));
    assert!(!h.is_match("a-b"));
}

// ---------------------------------------------------------------------------
// A raw (unescaped) '-' may never be a range *endpoint*, on either side,
// distinct from the chaining rule confirmed just above. This is the mirror
// image of that rule: a lone `-` that cannot attach to a range falls back to
// a literal member (never an error); but a `-` that a lookahead has already
// committed to treating as a range operator or endpoint, and which turns out
// to itself be a second, unescaped `-`, is a hard parse error in both
// dialects, unconditionally (no XSD-version split).
// ---------------------------------------------------------------------------

#[test]
fn adjacent_raw_hyphens_may_not_form_a_range() {
    // XSTS `saxonData/Simple/simple041.bad.xsd`: `[--z]*`. The file's own
    // ".bad.xsd" name (contrasted with `simple043.xsd`, literally renamed
    // *away* from ".bad" once its own hyphen pattern -- `[+-]*` -- was ruled
    // valid by the WG in Nov 2010 per bug 13922) and its unrevised
    // `<current status="accepted" date="2010-10-11"/>` with no `<prior>`
    // split (unlike simple043's, which *was* revised) both signal this test
    // was never swept up in that relaxation and stays invalid under 1.1.
    // Confirmed: `<schemaTest>` carries a single, unconditional
    // `<expected validity="invalid"/>`.
    //
    // Per XSD Appendix G.3, `seRange ::= charOrEsc '-' charOrEsc` (rule 16)
    // and `charOrEsc ::= XmlChar | SingleCharEsc` (rule 17), where `XmlChar`
    // excludes '-', '[', and ']' (rule 18). A raw hyphen therefore never
    // satisfies `charOrEsc`, so it can never be the *start* of a range:
    // `[--z]`'s first '-' cannot open `'-' '-' charOrEsc('z')`, because the
    // grammar has no production under which a bare '-' begins a `seRange`.
    let simple041 = Regex::xsd("[--z]*")
        .expect_err("simple041: [--z]* must be invalid (XSTS <expected validity=\"invalid\"/>)");
    assert_eq!(simple041.forx_code(), Some(ForxCode::Forx0002));

    // XSTS `saxonData/Simple/simple042.bad.xsd`: `[!--]*`, same ".bad.xsd" /
    // unrevised-metadata signal as simple041, single unconditional
    // `<expected validity="invalid"/>`. Here the *second* '-' (immediately
    // after the range-operator '-' that follows '!') is the one that fails
    // `charOrEsc`: `'!' '-' '-'` cannot complete `charOrEsc('!') '-'
    // charOrEsc(???)` because a bare '-' isn't a valid `charOrEsc` end either.
    let simple042 = Regex::xsd("[!--]*")
        .expect_err("simple042: [!--]* must be invalid (XSTS <expected validity=\"invalid\"/>)");
    assert_eq!(simple042.forx_code(), Some(ForxCode::Forx0002));

    // QT3 `fn-matches.re` `re00071`: `matches('qwerty','[a--b]')`, an
    // *unconditional* `<error code="FORX0002"/>` with no
    // `<dependency type="xsd-version">` and no `<any-of>` -- i.e. this is not
    // an XSD-1.0-vs-1.1 split like the chaining cases above, it is invalid in
    // both dialects and both XSD versions. The XML Schema Test Suite carries
    // the identical pattern independently as `msData/regex/reF57.xsd`
    // (`RULE='15,16'`, i.e. the same `charRange`/`seRange` productions),
    // also with a single unconditional `<expected validity="invalid"/>` --
    // two independent suites agreeing this exact shape is invalid confirms
    // it is not a suite quirk. Checked in the XPath dialect (QT3's own),
    // matching the literal value used in `matches('qwerty', ...)`.
    let re00071 = Regex::xpath("[a--b]", "")
        .expect_err("re00071/reF57: [a--b] must be invalid in both dialects");
    assert_eq!(re00071.forx_code(), Some(ForxCode::Forx0002));
    // Also invalid in the XSD dialect (the two dialects share one grammar
    // for character classes; `reF57.xsd` exercises exactly this).
    assert_eq!(
        Regex::xsd("[a--b]").err().and_then(|e| e.forx_code()),
        Some(ForxCode::Forx0002)
    );
}

#[test]
fn adjacent_hyphens_before_subtraction_are_unaffected() {
    // XSTS `msData/regex/reF56.xsd`: `[a-z--[b-z]]`, `RULE='15,16'` (the same
    // annotation as reF57 immediately above), but `<expected
    // validity="valid"/>` -- the crucial difference from `[a--b]` is that the
    // second '-' here is immediately followed by '[', so it is never a range
    // attempt in the first place: it opens a class subtraction
    // (`charClassSub ::= posCharGroup '-' charClassExpr`, rule 14) on the
    // preceding `posCharGroup` ("a-z" then the literal '-' via
    // `XmlCharIncDash`). `[a-z] + {'-'}` minus `[b-z]` leaves just `{a, '-'}`.
    let re = Regex::xsd("[a-z--[b-z]]").expect("reF56: valid, adjacent '-' starts a subtraction");
    assert!(re.is_match("a"));
    assert!(re.is_match("-"));
    assert!(!re.is_match("b"));
    assert!(!re.is_match("z"));
}

#[test]
fn escaped_hyphen_is_a_legal_range_endpoint() {
    // The mirror-image positive case: `charOrEsc ::= XmlChar | SingleCharEsc`
    // (rule 17) excludes a *raw* '-' but the escape `\-` satisfies
    // `SingleCharEsc`, so it legally names U+002D as either endpoint of a
    // `seRange` -- unlike the raw '-' rejected by
    // `adjacent_raw_hyphens_may_not_form_a_range` above. `[\--z]` names
    // exactly the range U+002D..='z'.
    let start = Regex::xsd("[\\--z]*").expect("escaped start must be a legal range endpoint");
    assert!(start.is_match("-"));
    assert!(start.is_match("A"));
    assert!(start.is_match("z"));
    assert!(
        !start.is_match(","),
        "U+002C is just below the U+002D start"
    );
    assert!(!start.is_match("{"), "'{{' is just past 'z'");

    // `[!-\-]` names the range '!'..=U+002D.
    let end = Regex::xsd("[!-\\-]*").expect("escaped end must be a legal range endpoint");
    assert!(end.is_match("!"));
    assert!(end.is_match("#"));
    assert!(end.is_match("-"));
    assert!(!end.is_match(" "), "space U+0020 is just below '!'");
    assert!(!end.is_match("."), "'.' U+002E is just past the U+002D end");
}

// ---------------------------------------------------------------------------
// \p{Ll} / \p{M} category-membership audit (round-3 conformance uplift): the
// mapping in `src/charclass.rs` is unchanged, verified correct as-is. See
// the doc comment on `charclass::PropName` for the full evidence trail.
// ---------------------------------------------------------------------------

#[test]
fn category_escapes_use_current_unicode_not_stale_xsts_metadata() {
    // XSTS reJ13 (`\p{Ll}*` against U+0061, U+1D7C9) and reJ21 (`\p{M}*`
    // against a nine-code-point run of combining marks) both carry a
    // `<instanceTest>` `<expected validity="invalid"/>` in msMeta, i.e. the
    // suite asserts these values should *not* fully match. This crate
    // deliberately disagrees, because every code point involved really is
    // `Ll` / `Mn`/`Mc`/`Me` in Unicode 17 (`oxixml_unicode::UNICODE_VERSION`)
    // -- confirmed directly against `oxixml_unicode::gc::general_category`,
    // not just this crate's own logic.
    //
    // That "invalid" is not settled ground truth: it *contradicts* the
    // original test author's own comment in reJ13.xsd/reJ21.xsd
    // (`type='valid'`), is marked `status="queried"` (not `"accepted"`) in
    // msMeta, and cites W3C Bugzilla #4113 (filed by Michael Kay -- Saxon's
    // author and the editor of the QT3 `fn-matches.re` catalogue this crate
    // is also graded against), which states plainly that the "invalid"
    // correction is itself the mistake and traces it to Unicode code points
    // (overwhelmingly in the Supplementary Multilingual Plane) that were
    // unassigned when XSTS's regex suite was authored (circa 2001-2004) and
    // have since been allocated a real category. The bug was never
    // resolved before the old W3C Bugzilla was archived in 2019.
    let ll = Regex::xsd("\\p{Ll}*").expect("valid pattern");
    assert!(
        ll.is_match("a\u{1D7C9}"),
        "U+1D7C9 is Ll in Unicode 17 (XSTS reJ13; W3C bug 4113)"
    );

    let m = Regex::xsd("\\p{M}*").expect("valid pattern");
    let nine_marks = "\u{64B}\u{1D1AD}\u{903}\u{1D172}\u{903}\u{1D172}\u{20DD}\u{20DD}\u{20E0}";
    assert!(
        m.is_match(nine_marks),
        "every code point here is Mn/Mc/Me in Unicode 17 (XSTS reJ21; W3C bug 4113)"
    );

    // Paired negative control from the same two testGroups (reJ14 / reJ22,
    // both plainly "accepted" in msMeta -- not disputed): U+01C5 is `Lt`
    // (titlecase), not `Ll` or `M`, and both patterns correctly reject it,
    // both positively and through `\P`.
    assert!(!ll.is_match("\u{1C5}"));
    assert!(!m.is_match("\u{1C5}"));
    assert!(
        Regex::xsd("\\P{Ll}")
            .expect("valid pattern")
            .is_match("\u{1C5}")
    );
    assert!(
        Regex::xsd("\\P{M}")
            .expect("valid pattern")
            .is_match("\u{1C5}")
    );
}

// ---------------------------------------------------------------------------
// Universal fixes also confirmed by the XSD Schema Test Suite (the same
// underlying defects as tests/qt3_forx0002.rs, since these patterns are
// invalid in *both* dialects — see `Parser::parse_atom` / `parse_class`).
// ---------------------------------------------------------------------------

#[test]
fn bare_brace_is_invalid_in_xsd_too() {
    // XSTS reB65, RegexTest_24, RegexTest_25, RegexTest_26: all
    // `<expected validity="invalid"/>` unconditionally (no XSD-version
    // split), contradicting the once-common assumption that XSD treats an
    // unparseable '{' leniently as a literal character.
    for (name, pattern) in [
        ("reB65", "{1}a"),
        ("RegexTest_24", "{5"),
        ("RegexTest_25", "{5,"),
        ("RegexTest_26", "{5,6"),
    ] {
        let err = Regex::xsd(pattern)
            .err()
            .unwrap_or_else(|| panic!("XSTS {name} ({pattern:?}) should be invalid"));
        assert_eq!(err.forx_code(), Some(ForxCode::Forx0002));
    }
}

#[test]
fn double_quantifier_is_invalid_in_xsd_too() {
    // XSTS RegexTest_311/312/313, annotated "bogus double exponent in a
    // pattern": a second quantifier directly after one that already applies.
    for (name, pattern) in [
        ("RegexTest_311", "^[abcd]*{0,5}$"),
        ("RegexTest_312", "^[abcd]+{0,5}$"),
        ("RegexTest_313", "^[abcd]?{0,5}$"),
    ] {
        let err = Regex::xsd(pattern)
            .err()
            .unwrap_or_else(|| panic!("XSTS {name} ({pattern:?}) should be invalid"));
        assert_eq!(err.forx_code(), Some(ForxCode::Forx0002));
    }
}

#[test]
fn empty_group_before_subtraction_is_invalid_in_xsd_too() {
    // XSTS RegexTest_469/RegexTest_470: `[^-[bc]]`.
    for (name, pattern) in [("RegexTest_469", "[^-[bc]]"), ("RegexTest_470", "[^-[bc]]")] {
        let err = Regex::xsd(pattern)
            .err()
            .unwrap_or_else(|| panic!("XSTS {name} ({pattern:?}) should be invalid"));
        assert_eq!(err.forx_code(), Some(ForxCode::Forx0002));
    }
}

#[test]
fn bare_close_bracket_is_invalid_in_xsd_too() {
    // XSTS RegexTest_586/755/1070/1239: `a]`.
    for name in [
        "RegexTest_586",
        "RegexTest_755",
        "RegexTest_1070",
        "RegexTest_1239",
    ] {
        let err = Regex::xsd("a]")
            .err()
            .unwrap_or_else(|| panic!("XSTS {name} (\"a]\") should be invalid"));
        assert_eq!(err.forx_code(), Some(ForxCode::Forx0002));
    }
}

// ---------------------------------------------------------------------------
// replace/tokenize honour the same strictness: they operate on an
// already-compiled `Regex`, so an invalid pattern never reaches them at all —
// parsing (shared by every entry point) is where the rejection happens.
// ---------------------------------------------------------------------------

#[test]
fn replace_and_tokenize_share_the_same_parser() {
    for pattern in ["{1}a", "a]", "[^-[bc]]"] {
        assert_eq!(
            Regex::xsd(pattern).err().and_then(|e| e.forx_code()),
            Some(ForxCode::Forx0002),
            "XSD construction should reject {pattern:?} before replace/tokenize are reachable"
        );
        assert_eq!(
            Regex::xpath(pattern, "").err().and_then(|e| e.forx_code()),
            Some(ForxCode::Forx0002),
            "XPath construction should reject {pattern:?} before replace/tokenize are reachable"
        );
    }
}
