//! Constructing simple content: a sequence reduced to one string.

use crate::error::XsltResult;
use oxixml_infoset::memory::TextBuffer;
use oxixml_infoset::{AtomicValue, Item, NodeKind, XdmNode};
use oxixml_xpath::{CompiledXPath, XpathItem, XpathValue};

/// Reduces a sequence to the string
/// [XSLT 3.0 §5.7.2](https://www.w3.org/TR/xslt-30/#constructing-simple-content) prescribes.
///
/// The steps of *constructing simple content* run in a fixed order, and the order is the whole
/// point: **first** every zero-length text node is discarded, **then** adjacent text nodes are
/// merged into one, and only **then** is what survives atomized, cast to strings and joined with
/// `separator` between adjacent values. Joining item by item — the obvious implementation —
/// separates text nodes that the merge would have made one, so a function returning the three
/// text nodes `'`, `test` and `'` comes out as `' test '` where `'test'` is required
/// (`whitespace-025`), and a text value template over a recursive function acquires a space
/// between every character (`seqtor-029`, `seqtor-034`, `seqtor-035`).
///
/// Discarding runs before merging, so a zero-length text node between two others does not keep
/// them apart: `avt-1205` builds `<xsl:text/>[<xsl:value-of select="$p"/>]<xsl:text/>` and wants
/// `[0]`.
///
/// # Errors
///
/// Whatever atomizing an item raises.
pub(super) fn simple_content<'a, I: SimpleContentItem + 'a>(
    items: impl Iterator<Item = &'a I>,
    separator: &str,
) -> XsltResult<String> {
    let mut out = TextBuffer::new();
    let mut any = false;
    let mut previous_was_text = false;
    for item in items {
        if let Some(text) = item.text_node_value() {
            if text.is_empty() {
                continue;
            }
            if any && !previous_was_text {
                out.push_str(separator)?;
            }
            out.push_str(&text)?;
            any = true;
            previous_was_text = true;
            continue;
        }
        previous_was_text = false;
        item.atomized_strings(&mut |text| {
            if any {
                out.push_str(separator)?;
            }
            any = true;
            Ok(out.push_str(text)?)
        })?;
    }
    Ok(out.into_string())
}

/// The string the value of `compiled` reduces to under the simple-content rule, its numbers
/// converted as the version of the expression has it ([`CompiledXPath::atomic_string`]).
///
/// # Errors
///
/// Whatever atomizing an item raises — a map or a function item has no string value.
pub(crate) fn simple_content_of(
    compiled: &CompiledXPath,
    value: XpathValue,
    separator: &str,
) -> XsltResult<String> {
    if !compiled.version().is_xpath_10() {
        return simple_content(value.iter(), separator);
    }
    let converted: Vec<XpathItem> = value
        .iter()
        .map(|item| match item {
            XpathItem::Value(Item::Atomic(atomic)) => {
                XpathItem::from(AtomicValue::string(compiled.atomic_string(atomic)))
            }
            other => other.clone(),
        })
        .collect();
    simple_content(converted.iter(), separator)
}

/// What [`simple_content`] needs of an item.
///
/// Simple content is constructed both from the data-model items a sequence constructor yields
/// and from the result of an expression, which may additionally hold a function item; the two
/// item types are distinct, so the shared step asks for the two operations it uses rather than
/// for one of them.
pub(super) trait SimpleContentItem {
    /// The string value of this item when it is a text node, and nothing otherwise.
    fn text_node_value(&self) -> Option<String>;

    /// Hands on the strings this item contributes once the sequence has been atomized — one per atomic
    /// value, which is *not* always one per item: an array atomizes to the atomized values of
    /// all its members, so `array{1, 2, 3}` contributes three strings and is joined with the
    /// separator like any other three values (the suite's `arrays-303`, `cvt-041`).
    ///
    /// Taking the item's string value instead would report `FOTY0014` — "a function item has no
    /// string value" — for an array, which does have one member-wise, and would report it for a
    /// map where §5.7.2's atomization step raises `FOTY0013` (`maps-907`).
    ///
    /// # Errors
    ///
    /// Whatever atomizing the item raises — `FOTY0013` for a map or a function item — and what
    /// `each` does.
    fn atomized_strings(&self, each: &mut dyn FnMut(&str) -> XsltResult<()>) -> XsltResult<()>;
}

impl SimpleContentItem for Item {
    fn text_node_value(&self) -> Option<String> {
        self.as_node()
            .and_then(|node| (node.node_kind() == NodeKind::Text).then(|| node.string_value()))
    }

    fn atomized_strings(&self, each: &mut dyn FnMut(&str) -> XsltResult<()>) -> XsltResult<()> {
        if let Some(text) = self.as_atomic().and_then(AtomicValue::as_str) {
            return each(text);
        }
        for atomic in self.atomize()? {
            each(&atomic.string_value()?)?;
        }
        Ok(())
    }
}

impl SimpleContentItem for XpathItem {
    fn text_node_value(&self) -> Option<String> {
        self.as_node()
            .and_then(|node| (node.node_kind() == NodeKind::Text).then(|| node.string_value()))
    }

    fn atomized_strings(&self, each: &mut dyn FnMut(&str) -> XsltResult<()>) -> XsltResult<()> {
        if let Some(text) = self.as_atomic().and_then(AtomicValue::as_str) {
            return each(text);
        }
        for atomic in self.atomize()? {
            each(&atomic.string_value())?;
        }
        Ok(())
    }
}
