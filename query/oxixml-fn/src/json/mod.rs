//! The JSON functions of
//! [F&O 3.1 §17.5–§17.6](https://www.w3.org/TR/xpath-functions-31/#json-functions):
//! `fn:parse-json`, `fn:json-doc`, `fn:json-to-xml` and `fn:xml-to-json`, plus the `json`
//! output method the serializer uses.
//!
//! The three directions are all expressed over one scanner, [`parser`]:
//!
//! * [`parse_json`] builds the XDM value — maps, arrays, `xs:double`, `xs:string`, `xs:boolean`
//!   and the empty sequence for `null`;
//! * [`json_to_xml`] builds the XML representation of §17.6, in the
//!   `http://www.w3.org/2005/xpath-functions` namespace;
//! * [`xml_to_json`] walks that representation back to JSON text.
//!
//! # Options
//!
//! [`JsonOptions`] carries the option map the specification defines. `fallback` is a *function*,
//! which the data model has no item for, so it is supplied here as a Rust closure and wired up by
//! whichever evaluator owns function items.
//!
//! # Examples
//!
//! ```
//! use oxixml_fn::json::{json_to_xml, parse_json, xml_to_json, JsonOptions};
//! use oxixml_infoset::XdmNode;
//!
//! let value = parse_json("{\"a\":[1,true,null]}", &JsonOptions::default())?;
//! assert_eq!(value.len(), 1);
//!
//! let document = json_to_xml("[1]", &JsonOptions::default())?;
//! assert_eq!(document.string_value(), "1");
//!
//! let root = document.children().into_iter().next().expect("the root element");
//! assert_eq!(xml_to_json(&root, &JsonOptions::default())?, "[1]");
//! # Ok::<(), oxixml_fn::FnError>(())
//! ```

pub mod parser;

mod xml;

use crate::error::{FnError, FnErrorCode, FnResult};
use oxixml_infoset::{AtomicType, AtomicValue, Item, Sequence, XdmArray, XdmMap};
use parser::{Duplicates, JsonValue, StringPolicy};

pub use xml::{json_to_xml, json_to_xml_with_base, xml_to_json};

/// Which function's option rules apply.
///
/// The two families differ in the `duplicates` values they accept:
/// [F&O 3.1 §17.5.1](https://www.w3.org/TR/xpath-functions-31/#func-parse-json) gives
/// `fn:parse-json` and `fn:json-doc` `reject`, `use-first` and `use-last` — `retain` cannot be
/// represented by a map — while
/// [§17.5.3](https://www.w3.org/TR/xpath-functions-31/#func-json-to-xml) gives `fn:json-to-xml`
/// `reject`, `use-first` and `retain`, since its representation preserves order and has no way
/// to express "the last one wins".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JsonFunction {
    /// `fn:parse-json` and `fn:json-doc`.
    #[default]
    ParseJson,
    /// `fn:json-to-xml`.
    JsonToXml,
}

impl JsonFunction {
    /// Whether this function accepts `value` as its `duplicates` option.
    const fn accepts(self, duplicates: Duplicates) -> bool {
        match self {
            Self::ParseJson => !matches!(duplicates, Duplicates::Retain),
            Self::JsonToXml => !matches!(duplicates, Duplicates::UseLast),
        }
    }
}

/// The namespace the XML representation of JSON lives in,
/// `http://www.w3.org/2005/xpath-functions`.
pub const JSON_XML_NAMESPACE: &str = "http://www.w3.org/2005/xpath-functions";

/// The options the JSON functions accept.
///
/// The defaults are the specification's: `liberal=false`, `escape=false`, `indent=false`, and
/// `duplicates=use-first` — `fn:json-to-xml` overrides the last with
/// [`Duplicates::Retain`], which its caller sets explicitly.
pub struct JsonOptions<'a> {
    /// The `liberal` option. Deviations from RFC 7159 are implementation-defined, and this
    /// implementation defines them as *none*: the grammar is the strict one either way.
    pub liberal: bool,
    /// The `duplicates` option.
    pub duplicates: Duplicates,
    /// The `escape` option.
    pub escape: bool,
    /// The `indent` option, which only `fn:xml-to-json` and the `json` output method read.
    pub indent: bool,
    /// The `fallback` option: what replaces a character the XDM string type cannot hold.
    pub fallback: Option<parser::Fallback<'a>>,
    /// Which function these options belong to, which decides the `duplicates` domain.
    pub function: JsonFunction,
}

impl Default for JsonOptions<'_> {
    fn default() -> Self {
        Self {
            liberal: false,
            duplicates: Duplicates::UseFirst,
            escape: false,
            indent: false,
            fallback: None,
            function: JsonFunction::ParseJson,
        }
    }
}

impl std::fmt::Debug for JsonOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonOptions")
            .field("liberal", &self.liberal)
            .field("duplicates", &self.duplicates)
            .field("escape", &self.escape)
            .field("indent", &self.indent)
            .field("fallback", &self.fallback.is_some())
            .field("function", &self.function)
            .finish()
    }
}

impl<'a> JsonOptions<'a> {
    /// The string handling these options prescribe.
    #[must_use]
    pub fn string_policy(&self) -> StringPolicy<'a> {
        StringPolicy {
            escape: self.escape,
            fallback: self.fallback,
        }
    }

    /// Reads the option map `fn:parse-json` and friends take as their second argument.
    ///
    /// Unrecognised options are ignored, as [F&O 3.1
    /// §2.1.1](https://www.w3.org/TR/xpath-functions-31/#options) requires; `escape` and
    /// `fallback` may not both be supplied.
    ///
    /// # Errors
    ///
    /// [`FnErrorCode::Fojs0005`] for an option value outside the set the specification defines,
    /// and [`FnErrorCode::Xpty0004`] for one of the wrong type.
    pub fn from_map(map: &XdmMap, mut defaults: Self) -> FnResult<Self> {
        let mut escape_given = false;
        for (key, value) in map.entries() {
            let name = key.string_value();
            match name.as_str() {
                "liberal" => defaults.liberal = boolean_option(&name, value)?,
                "escape" => {
                    defaults.escape = boolean_option(&name, value)?;
                    escape_given = true;
                }
                "indent" => defaults.indent = boolean_option(&name, value)?,
                "duplicates" => {
                    let duplicates = Duplicates::parse(&string_option(&name, value)?)?;
                    if !defaults.function.accepts(duplicates) {
                        return Err(FnError::new(
                            FnErrorCode::Fojs0005,
                            format!(
                                "`duplicates={}` is not a value this function accepts",
                                string_option(&name, value)?
                            ),
                        ));
                    }
                    defaults.duplicates = duplicates;
                }
                _ => {}
            }
        }
        // The `fallback` option is a function item, which this crate can inspect but not call;
        // validating it here means an ill-typed one is reported even by a caller — `fn:xml-to-json`
        // among them — that never invokes it.
        let fallback = fallback_is_supplied(map)?;
        // F&O 3.1 §17.5.1: supplying `fallback` together with `escape=true` is FOJS0005 — the
        // two options prescribe different treatments of the same characters.
        if fallback && escape_given && defaults.escape {
            return Err(FnError::new(
                FnErrorCode::Fojs0005,
                "the `fallback` option cannot be combined with `escape=true`",
            ));
        }
        Ok(defaults)
    }
}

/// Whether the option map supplies a `fallback` function, checking that it is one.
///
/// [F&O 3.1 §17.5.1](https://www.w3.org/TR/xpath-functions-31/#func-parse-json) types the option
/// `function(xs:string) as xs:string`, so anything that is not a single function item of arity
/// one — a string, or a function of the wrong arity — is a type error, whether or not the input
/// ever makes the processor call it.
///
/// The item itself stays where it is: a general function item is
/// [`oxixml_infoset::XdmFunction`], an opaque handle only its own evaluator can invoke, so the
/// caller that owns function items builds the [`parser::Fallback`] closure.
///
/// # Errors
///
/// [`FnErrorCode::Xpty0004`] when the option's value is not a single arity-one function item.
pub fn fallback_is_supplied(map: &XdmMap) -> FnResult<bool> {
    for (key, value) in map.entries() {
        if key.string_value() != "fallback" {
            continue;
        }
        let acceptable = match value.as_slice() {
            [Item::Function(function)] => function.arity() == 1,
            // XDM 3.1 §2.8.2 makes maps and arrays function items of arity one too.
            [Item::Map(_) | Item::Array(_)] => true,
            _ => false,
        };
        return if acceptable {
            Ok(true)
        } else {
            Err(FnError::new(
                FnErrorCode::Xpty0004,
                "the `fallback` option must be a single function of arity one",
            ))
        };
    }
    Ok(false)
}

/// Turns the sequence a `fallback` function returned into the replacement text.
///
/// # Errors
///
/// [`FnErrorCode::Xpty0004`] when the result is not a single string.
pub fn fallback_result(result: &Sequence) -> FnResult<String> {
    match result.as_slice() {
        [Item::Atomic(atomic)] if atomic.atomic_type().is_text() => Ok(atomic.string_value()),
        _ => Err(FnError::new(
            FnErrorCode::Xpty0004,
            "the `fallback` function must return a single xs:string",
        )),
    }
}

/// Whether the value carries no type information of its own, so that the option's required type
/// governs how its lexical form is read.
fn is_untyped(atomic: &AtomicValue) -> bool {
    atomic.atomic_type() == AtomicType::UntypedAtomic
}

fn boolean_option(name: &str, value: &Sequence) -> FnResult<bool> {
    let atomic = single_atomic(name, value)?;
    if let Some(flag) = atomic.as_bool() {
        return Ok(flag);
    }
    // An untyped value — a node's content, say — is cast to the option's required type.
    if is_untyped(&atomic) {
        match atomic.string_value().trim() {
            "true" | "1" => return Ok(true),
            "false" | "0" => return Ok(false),
            _ => {}
        }
    }
    Err(FnError::new(
        FnErrorCode::Xpty0004,
        format!("the `{name}` option must be an xs:boolean"),
    ))
}

fn string_option(name: &str, value: &Sequence) -> FnResult<String> {
    let atomic = single_atomic(name, value)?;
    if atomic.atomic_type().is_text() || is_untyped(&atomic) {
        Ok(atomic.string_value())
    } else {
        Err(FnError::new(
            FnErrorCode::Xpty0004,
            format!("the `{name}` option must be an xs:string"),
        ))
    }
}

fn single_atomic(name: &str, value: &Sequence) -> FnResult<AtomicValue> {
    let atomized = value.clone().atomize()?;
    match atomized.as_slice() {
        [Item::Atomic(atomic)] => Ok(atomic.clone()),
        _ => Err(FnError::new(
            FnErrorCode::Xpty0004,
            format!("the `{name}` option must be a single atomic value"),
        )),
    }
}

/// [`fn:parse-json`](https://www.w3.org/TR/xpath-functions-31/#func-parse-json).
///
/// # Errors
///
/// [`FnErrorCode::Fojs0001`] for a syntax error, [`FnErrorCode::Fojs0003`] for a duplicate key
/// under `duplicates=reject`, and [`FnErrorCode::Fojs0005`] when `duplicates=retain`, which only
/// `fn:json-to-xml` can honour.
///
/// # Examples
///
/// ```
/// use oxixml_fn::json::{parse_json, JsonOptions};
///
/// let value = parse_json("[1,2]", &JsonOptions::default())?;
/// assert_eq!(value.len(), 1);
/// assert!(parse_json("[1,", &JsonOptions::default()).is_err());
/// # Ok::<(), oxixml_fn::FnError>(())
/// ```
pub fn parse_json(json: &str, options: &JsonOptions<'_>) -> FnResult<Sequence> {
    if options.duplicates == Duplicates::Retain {
        return Err(FnError::new(
            FnErrorCode::Fojs0005,
            "`duplicates=retain` is only defined for fn:json-to-xml",
        ));
    }
    let value = parser::parse(json, options.duplicates, &options.string_policy())?;
    Ok(to_sequence(&value))
}

/// Converts one parsed JSON value into the XDM value the specification prescribes.
fn to_sequence(value: &JsonValue) -> Sequence {
    match value {
        JsonValue::Null => Sequence::empty(),
        JsonValue::Bool(flag) => Sequence::from(AtomicValue::boolean(*flag)),
        JsonValue::Number(number, _) => Sequence::from(AtomicValue::double(*number)),
        JsonValue::String(text) => Sequence::from(AtomicValue::string(text.clone())),
        JsonValue::Array(members) => Sequence::from(Item::Array(XdmArray::from_members(
            members.iter().map(to_sequence),
        ))),
        JsonValue::Object(entries) => {
            let mut map = XdmMap::new();
            for (key, member) in entries {
                map.insert(AtomicValue::string(key.clone()), to_sequence(member));
            }
            Sequence::from(Item::Map(map))
        }
    }
}

/// The `json` output method's serialization of an arbitrary XDM value, as
/// [Serialization 3.1 §4.7](https://www.w3.org/TR/xslt-xquery-serialization-31/#json-output)
/// defines it.
///
/// # Errors
///
/// [`FnErrorCode::Sere0023`] when the value contains an item the JSON output method cannot
/// represent — a node, or a sequence of more than one item.
pub fn serialize_json(value: &Sequence, indent: bool) -> FnResult<String> {
    serialize_json_with(value, &JsonOutputOptions::new(indent))
}

/// Writes one node the way the `json-node-output-method` parameter asks for.
pub type NodeSerializer<'a> = dyn Fn(&oxixml_infoset::NodeRef) -> FnResult<String> + 'a;

/// How the `json` output method behaves, beyond the `indent` flag
/// [`serialize_json`] takes.
///
/// The defaults are Serialization 3.1's: duplicate keys are an error, nodes are written with the
/// `xml` output method, and the output is Unicode, so nothing outside JSON's own escape set is
/// escaped.
pub struct JsonOutputOptions<'a> {
    /// The `indent` parameter.
    pub indent: bool,
    /// The `allow-duplicate-names` parameter. When it is `false` — the default — two keys whose
    /// *string values* are equal are [`FnErrorCode::Sere0022`], even though the map itself holds
    /// them as distinct keys (`xs:QName("foo")` and `"foo"`, say).
    pub allow_duplicate_names: bool,
    /// Writes a node the way the `json-node-output-method` parameter asks for; the result is
    /// wrapped in a JSON string. `None` restores the pre-3.1 behaviour of refusing nodes.
    pub node_serializer: Option<&'a NodeSerializer<'a>>,
    /// Whether a character outside the target encoding's repertoire must be written as a
    /// `\uXXXX` escape (a surrogate *pair* above the BMP). See [`escapes_non_ascii`].
    pub escape_beyond: Option<u32>,
}

impl JsonOutputOptions<'_> {
    /// The defaults, with `indent` as given.
    #[must_use]
    pub const fn new(indent: bool) -> Self {
        Self {
            indent,
            allow_duplicate_names: false,
            node_serializer: None,
            escape_beyond: None,
        }
    }
}

/// The highest code point an encoding can write directly, for the encodings whose repertoire is
/// decidable without a full transcoder; `None` means "Unicode, so all of them".
///
/// Serialization 3.1 §10 requires a character the target encoding cannot represent to be written
/// as a JSON `\uXXXX` escape. Only the encodings below are treated as limited: guessing at the
/// repertoire of an arbitrary named encoding would escape characters that need not be escaped.
#[must_use]
pub fn escapes_non_ascii(encoding: &str) -> Option<u32> {
    let normalized = encoding.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "us-ascii" | "ascii" => Some(0x7f),
        "iso-8859-1" | "iso8859-1" | "latin1" | "latin-1" => Some(0xff),
        _ => None,
    }
}

/// [`serialize_json`] with the rest of the `json` output method's parameters.
///
/// # Errors
///
/// As [`serialize_json`], plus [`FnErrorCode::Sere0022`] for a duplicate key and
/// [`FnErrorCode::Sere0020`] for `NaN` or an infinity.
pub fn serialize_json_with(value: &Sequence, options: &JsonOutputOptions) -> FnResult<String> {
    let mut out = String::new();
    match value.as_slice() {
        // Serialization 3.1 §10: the empty sequence is the JSON `null`, not the empty string.
        [] => return Ok("null".to_owned()),
        [item] => write_json_item(&mut out, item, options, 0)?,
        _ => {
            return Err(FnError::new(
                FnErrorCode::Sere0023,
                "the JSON output method serializes at most one item",
            ));
        }
    }
    Ok(out)
}

fn write_json_item(
    out: &mut String,
    item: &Item,
    options: &JsonOutputOptions,
    depth: usize,
) -> FnResult<()> {
    let indent = options.indent;
    match item {
        Item::Atomic(atomic) => out.push_str(&json_output_atomic(atomic, options)?),
        Item::Array(array) => {
            let members: Vec<&Sequence> = array.members().collect();
            write_json_group(out, '[', ']', members.len(), indent, depth, |out, index| {
                write_json_sequence(out, members[index], options, depth + 1)
            })?;
        }
        Item::Map(map) => {
            let entries: Vec<(&AtomicValue, &Sequence)> = map.entries().collect();
            if !options.allow_duplicate_names {
                let mut seen: Vec<String> = Vec::with_capacity(entries.len());
                for (key, _) in &entries {
                    let rendered = key.string_value();
                    if seen.contains(&rendered) {
                        return Err(FnError::new(
                            FnErrorCode::Sere0022,
                            format!("`{rendered}` is used as a key twice"),
                        ));
                    }
                    seen.push(rendered);
                }
            }
            write_json_group(out, '{', '}', entries.len(), indent, depth, |out, index| {
                let (key, value) = entries[index];
                out.push_str(&json_output_string(&key.string_value(), options));
                out.push(':');
                if indent {
                    out.push(' ');
                }
                write_json_sequence(out, value, options, depth + 1)
            })?;
        }
        Item::Function(_) => {
            return Err(FnError::new(
                FnErrorCode::Sere0021,
                "the JSON output method cannot serialize a function item",
            ));
        }
        Item::Node(node) => {
            // Serialization 3.1 §10: a node is serialized with the `json-node-output-method`
            // and the resulting *lexical XML* is written as a JSON string.
            let Some(serializer) = options.node_serializer else {
                return Err(FnError::new(
                    FnErrorCode::Sere0023,
                    "the JSON output method cannot serialize a node",
                ));
            };
            let text = serializer(node)?;
            out.push_str(&json_output_string(&text, options));
        }
    }
    Ok(())
}

fn write_json_sequence(
    out: &mut String,
    value: &Sequence,
    options: &JsonOutputOptions,
    depth: usize,
) -> FnResult<()> {
    match value.as_slice() {
        [] => out.push_str("null"),
        [item] => write_json_item(out, item, options, depth)?,
        _ => {
            return Err(FnError::new(
                FnErrorCode::Sere0023,
                "the JSON output method serializes at most one item per entry",
            ));
        }
    }
    Ok(())
}

/// The `json` output method's spelling of an atomic value.
///
/// `NaN` and the infinities are [`FnErrorCode::Sere0020`], and the string escaping is the
/// output method's — the solidus escaped, and whatever the encoding cannot carry escaped too.
fn json_output_atomic(value: &AtomicValue, options: &JsonOutputOptions) -> FnResult<String> {
    if let Some(flag) = value.as_bool() {
        return Ok(if flag { "true" } else { "false" }.to_owned());
    }
    if value.atomic_type().is_numeric() {
        let rendered = value.string_value();
        if rendered == "NaN" || rendered.ends_with("INF") {
            return Err(FnError::new(
                FnErrorCode::Sere0020,
                "the JSON output method cannot serialize NaN or infinity",
            ));
        }
        return Ok(rendered);
    }
    Ok(json_output_string(&value.string_value(), options))
}

/// A JSON string literal as the `json` output method writes it: the solidus is escaped, and a
/// character the target encoding cannot carry becomes a `\uXXXX` escape — a surrogate pair above
/// the BMP, since JSON's escape is a UTF-16 code unit.
fn json_output_string(text: &str, options: &JsonOutputOptions) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        let code = character as u32;
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            // Serialization 3.1 §10 lists the solidus among the characters this method escapes.
            '/' => out.push_str("\\/"),
            _ if code < 0x20
                || !parser::is_xml_character(character)
                || options.escape_beyond.is_some_and(|limit| code > limit) =>
            {
                out.push_str(&xml::json_escape(character));
            }
            _ => out.push(character),
        }
    }
    out.push('"');
    out
}

fn write_json_group(
    out: &mut String,
    open: char,
    close: char,
    count: usize,
    indent: bool,
    depth: usize,
    mut member: impl FnMut(&mut String, usize) -> FnResult<()>,
) -> FnResult<()> {
    out.push(open);
    for index in 0..count {
        if index > 0 {
            out.push(',');
        }
        if indent {
            out.push('\n');
            for _ in 0..=depth {
                out.push_str("  ");
            }
        }
        member(out, index)?;
    }
    if indent && count > 0 {
        out.push('\n');
        for _ in 0..depth {
            out.push_str("  ");
        }
    }
    out.push(close);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::XdmNode;

    fn string_of(value: &Sequence) -> String {
        value
            .first()
            .and_then(Item::as_atomic)
            .map(AtomicValue::string_value)
            .unwrap_or_default()
    }

    #[test]
    fn scalars_map_onto_the_data_model() -> FnResult<()> {
        let options = JsonOptions::default();
        assert!(parse_json("null", &options)?.is_empty());
        assert_eq!(string_of(&parse_json("true", &options)?), "true");
        assert_eq!(string_of(&parse_json("93.7", &options)?), "93.7");
        assert_eq!(string_of(&parse_json("4e2", &options)?), "400");
        Ok(())
    }

    fn option(name: &str, value: AtomicValue) -> XdmMap {
        XdmMap::new().put(AtomicValue::string(name), Sequence::from(value))
    }

    /// The two families accept different `duplicates` values: `retain` cannot be represented by
    /// a map, and `use-last` cannot be represented by the ordered XML vocabulary.
    #[test]
    fn each_function_rejects_the_duplicates_value_it_cannot_express() {
        let json_to_xml = JsonOptions {
            duplicates: Duplicates::Retain,
            function: JsonFunction::JsonToXml,
            ..JsonOptions::default()
        };
        let error = JsonOptions::from_map(
            &option("duplicates", AtomicValue::string("use-last")),
            json_to_xml,
        )
        .expect_err("use-last is not a fn:json-to-xml value");
        assert!(error.is(FnErrorCode::Fojs0005));

        let error = JsonOptions::from_map(
            &option("duplicates", AtomicValue::string("retain")),
            JsonOptions::default(),
        )
        .expect_err("retain is not a fn:parse-json value");
        assert!(error.is(FnErrorCode::Fojs0005));

        // The values each function *does* accept still read through.
        let options = JsonOptions::from_map(
            &option("duplicates", AtomicValue::string("use-first")),
            JsonOptions::default(),
        )
        .expect("use-first is a fn:parse-json value");
        assert_eq!(options.duplicates, Duplicates::UseFirst);
    }

    #[test]
    fn an_ill_typed_fallback_is_a_type_error() {
        let error = fallback_is_supplied(&option("fallback", AtomicValue::string("dummy")))
            .expect_err("a string is not a function item");
        assert!(error.is(FnErrorCode::Xpty0004));
        assert!(!fallback_is_supplied(&XdmMap::new()).expect("no fallback was supplied"));
    }

    /// W3C bug #28995: `escape=true` escapes the backslash and whatever XML cannot spell, and
    /// leaves the quotation mark — which needs an escape only inside a JSON literal — alone.
    #[test]
    fn the_escape_option_does_not_re_escape_a_quotation_mark() -> FnResult<()> {
        let options = JsonOptions {
            escape: true,
            ..JsonOptions::default()
        };
        assert_eq!(
            string_of(&parse_json("\"a\\\"b\\\\c\\td\"", &options)?),
            "a\"b\\\\c\\td"
        );
        Ok(())
    }

    #[test]
    fn retain_is_rejected_for_parse_json() {
        let options = JsonOptions {
            duplicates: Duplicates::Retain,
            ..JsonOptions::default()
        };
        let error = parse_json("{}", &options).expect_err("retain is not allowed");
        assert!(error.is(FnErrorCode::Fojs0005));
    }

    #[test]
    fn the_xml_representation_round_trips() -> FnResult<()> {
        let options = JsonOptions::default();
        let document = json_to_xml("{\"a\":[1,\"x\",true,null]}", &options)?;
        let root = document
            .children()
            .into_iter()
            .next()
            .expect("the root element");
        assert_eq!(xml_to_json(&root, &options)?, "{\"a\":[1,\"x\",true,null]}");
        Ok(())
    }
}
