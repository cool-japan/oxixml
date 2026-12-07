//! The scanner the step-chain compiler reads a path pattern with: steps, node tests,
//! predicates, and the expression a path may be rooted at.

use super::{Connector, PatternAxis, PatternStep, PatternTest, StepPredicate, kind};
use crate::compile::{StaticEnv, collapse_xml_whitespace, is_eqname, is_xml_whitespace_char};
use crate::error::{XsltError, XsltResult};
use oxixml_xpath::CompiledXPath;

/// The forward axes a step may write — every axis of the `ForwardAxisP` production of
/// [XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax).
const STEP_AXES: &[(&str, PatternAxis)] = &[
    ("child", PatternAxis::Child),
    ("descendant-or-self", PatternAxis::DescendantOrSelf),
    ("descendant", PatternAxis::Descendant),
    ("attribute", PatternAxis::Attribute),
    ("self", PatternAxis::SelfAxis),
    ("namespace", PatternAxis::Namespace),
];

pub(super) struct Scanner {
    characters: Vec<char>,
    position: usize,
}

impl Scanner {
    pub(super) fn new(source: &str) -> Self {
        Self {
            characters: source.chars().collect(),
            position: 0,
        }
    }

    pub(super) fn at_end(&self) -> bool {
        self.position >= self.characters.len()
    }

    pub(super) fn peek(&self) -> Option<char> {
        self.characters.get(self.position).copied()
    }

    /// Skips whitespace, and the XPath comments that may stand wherever whitespace may.
    ///
    /// The whitespace is XML's `S` production and nothing more, which is all
    /// [XPath 3.1 §A.2.4.1](https://www.w3.org/TR/xpath-31/#DefaultWhitespaceHandling) lets
    /// separate two tokens: a no-break space stays where it is, and the step it interrupts is no
    /// step. [XPath 3.1 §2.6](https://www.w3.org/TR/xpath-31/#comments) writes a comment as
    /// `(: … :)` and nests them, and a pattern is XPath text: `match-215` opens two of its rules
    /// with one. Without this the pattern reads as a parenthesized expression and falls back to
    /// being matched as an expression, which answers differently for a parentless node.
    pub(super) fn skip_whitespace(&mut self) {
        loop {
            while self.peek().is_some_and(is_xml_whitespace_char) {
                self.position += 1;
            }
            if !self.skip_comment() {
                return;
            }
        }
    }

    /// Consumes one nested `(: … :)` comment, reporting whether there was one.
    ///
    /// An unterminated comment is left where it stands rather than swallowing the rest of the
    /// pattern: the text is not a pattern at all, and the caller's own diagnosis names it.
    fn skip_comment(&mut self) -> bool {
        let start = self.position;
        if !self.eat("(:") {
            return false;
        }
        let mut depth = 1_usize;
        while depth > 0 {
            if self.at_end() {
                self.position = start;
                return false;
            }
            if self.eat("(:") {
                depth += 1;
            } else if self.eat(":)") {
                depth -= 1;
            } else {
                self.position += 1;
            }
        }
        true
    }

    pub(super) fn eat(&mut self, text: &str) -> bool {
        let wanted: Vec<char> = text.chars().collect();
        if self.characters[self.position..].starts_with(&wanted[..]) {
            self.position += wanted.len();
            true
        } else {
            false
        }
    }

    /// Recognizes the expression a path pattern may be rooted at, with the predicates the
    /// `RootedPath` production lets follow it: a call to one of the functions of XSLT 3.0's
    /// `OuterFunctionName` — `doc`, `id`, `element-with-id`, `key` or `root`, which
    /// [`super::calls::check_calls`] has written without a prefix by now, whatever spelling the
    /// stylesheet used — or a variable reference.
    pub(super) fn rooted_expression(&mut self) -> Option<String> {
        let start = self.position;
        let mut head = None;
        for name in ["id", "key", "doc", "root", "element-with-id"] {
            if self.eat(name) {
                self.skip_whitespace();
                if self.peek() == Some('(') {
                    let Some(arguments) = self.balanced('(', ')') else {
                        self.position = start;
                        return None;
                    };
                    head = Some(format!("{name}({arguments})"));
                    break;
                }
                self.position = start;
            }
        }
        if head.is_none() && self.eat("$") {
            let name = self.name();
            if name.is_empty() {
                self.position = start;
                return None;
            }
            head = Some(format!("${name}"));
        }
        let mut expression = head?;
        loop {
            let before = self.position;
            self.skip_whitespace();
            if self.peek() != Some('[') {
                self.position = before;
                break;
            }
            let Some(predicate) = self.balanced('[', ']') else {
                self.position = before;
                break;
            };
            expression.push('[');
            expression.push_str(&predicate);
            expression.push(']');
        }
        Some(expression)
    }

    /// Consumes a balanced `open`…`close` run and returns its interior.
    pub(super) fn balanced(&mut self, open: char, close: char) -> Option<String> {
        if self.peek() != Some(open) {
            return None;
        }
        self.position += 1;
        let mut depth = 1_usize;
        let mut text = String::new();
        let mut quote: Option<char> = None;
        while let Some(character) = self.peek() {
            self.position += 1;
            match quote {
                Some(mark) => {
                    text.push(character);
                    if character == mark {
                        quote = None;
                    }
                }
                None => {
                    if character == '(' && self.peek() == Some(':') {
                        // An XPath comment, nested or not, may stand here as anywhere white space
                        // may (XPath 3.1 §2.6). It is kept as written, and neither its brackets
                        // nor a quote inside it count: `element(foo (: ( :))` closes at its last
                        // `)`. One that never ends leaves the run unclosed.
                        self.position += 1;
                        text.push_str("(:");
                        let mut level = 1_usize;
                        while level > 0 {
                            let next = self.peek()?;
                            self.position += 1;
                            text.push(next);
                            if next == '(' && self.peek() == Some(':') {
                                self.position += 1;
                                text.push(':');
                                level += 1;
                            } else if next == ':' && self.peek() == Some(')') {
                                self.position += 1;
                                text.push(')');
                                level -= 1;
                            }
                        }
                    } else if character == '\'' || character == '"' {
                        quote = Some(character);
                        text.push(character);
                    } else if character == open {
                        depth += 1;
                        text.push(character);
                    } else if character == close {
                        depth -= 1;
                        if depth == 0 {
                            return Some(text);
                        }
                        text.push(character);
                    } else {
                        text.push(character);
                    }
                }
            }
        }
        None
    }

    /// Consumes one of `axes` and the `::` after it, with XML white space or a comment allowed on
    /// either side of the `::`, as between any two XPath tokens: `child :: e` is `child::e`.
    pub(super) fn forward_axis(&mut self, axes: &[(&str, PatternAxis)]) -> Option<PatternAxis> {
        let start = self.position;
        for (name, axis) in axes {
            if self.eat(name) {
                self.skip_whitespace();
                if self.eat("::") {
                    return Some(*axis);
                }
                self.position = start;
            }
        }
        None
    }

    pub(super) fn name(&mut self) -> String {
        let start = self.position;
        // `EQName` also has the braced form `Q{uri}local` (XPath 3.1 §2.5.5), whose URI may hold
        // any character but a brace — colons and slashes among them, which is why it is consumed
        // whole here rather than left to the name characters below.
        if self.peek() == Some('Q') && self.characters.get(self.position + 1) == Some(&'{') {
            self.position += 2;
            while let Some(character) = self.peek() {
                self.position += 1;
                if character == '}' {
                    break;
                }
            }
        }
        // The characters of an XML name: a no-break space, or any other character outside the
        // `NameChar` production, ends the name rather than being swallowed into it.
        while self.peek().is_some_and(oxixml_unicode::xml::is_name_char) {
            self.position += 1;
        }
        self.characters[start..self.position].iter().collect()
    }

    /// Reads one axis step, returning it with whether its axis was written out rather than left
    /// abbreviated.
    pub(super) fn step(
        &mut self,
        env: &StaticEnv,
        connector: Connector,
    ) -> XsltResult<(PatternStep, bool)> {
        let mut written = true;
        let axis = if self.eat("@") {
            PatternAxis::Attribute
        } else if let Some(axis) = self.forward_axis(STEP_AXES) {
            axis
        } else {
            written = false;
            PatternAxis::Child
        };
        self.skip_whitespace();
        let test = self.node_test(env, axis)?;
        // [XPath 3.1 §3.3.5](https://www.w3.org/TR/xpath-31/#abbrev): the axis an abbreviated
        // step takes is `child`, "unless the NodeTest is an AttributeTest or
        // SchemaAttributeTest, in which case it is attribute", and likewise the namespace axis
        // for a NamespaceNodeTest. So an unprefixed `attribute()` step selects attributes and an
        // unprefixed `namespace-node()` step selects namespace nodes — on the child axis neither
        // could ever match anything. XSLT 3.0 §5.5.3 relies on the implicit form: its rewriting
        // of a pattern's first step speaks of a step that "uses the namespace axis (explicitly or
        // implicitly)". `key-087` writes `match="namespace-node()"` and expects it to match.
        let axis = match (written, &test) {
            (false, PatternTest::Attribute(_)) => PatternAxis::Attribute,
            (false, PatternTest::Namespace) => PatternAxis::Namespace,
            _ => axis,
        };
        let predicates = self.predicates(env)?;
        Ok((
            PatternStep {
                axis,
                test,
                predicates: predicates
                    .into_iter()
                    .map(|expression| StepPredicate::new(expression, env))
                    .collect(),
                connector,
            },
            written,
        ))
    }

    /// Reads the `[…]` predicates that follow a step.
    pub(super) fn predicates(&mut self, env: &StaticEnv) -> XsltResult<Box<[CompiledXPath]>> {
        let mut predicates = Vec::new();
        loop {
            self.skip_whitespace();
            if self.peek() != Some('[') {
                break;
            }
            let Some(text) = self.balanced('[', ']') else {
                return Err(XsltError::stat1c(
                    "XTSE0340",
                    "a predicate in a pattern has no closing `]`",
                ));
            };
            predicates.push(env.compile_expression(&text)?);
        }
        Ok(predicates.into_boxed_slice())
    }

    pub(super) fn node_test(
        &mut self,
        env: &StaticEnv,
        axis: PatternAxis,
    ) -> XsltResult<PatternTest> {
        if self.eat("*") {
            self.skip_whitespace();
            if self.eat(":") {
                let local = self.name();
                return Ok(PatternTest::AnyNamespace(local));
            }
            return Ok(PatternTest::AnyName);
        }
        let name = self.name();
        if name.is_empty() {
            return Err(XsltError::stat1c(
                "XTSE0340",
                "a pattern step must have a node test",
            ));
        }
        let saved = self.position;
        self.skip_whitespace();
        if self.eat("::") {
            // An axis no pattern step may take, written with white space before its `::`, as in
            // `parent :: foo`. `pattern30::check` has rejected it already; it is reported as below
            // should it get this far, its name test resolved first.
            self.skip_whitespace();
            let test = self.name();
            if is_eqname(&test) {
                env.resolve_element_name(&test)?;
            }
            return Err(XsltError::stat1c(
                "XTSE0340",
                format!("`{name}` is not an axis of a pattern step"),
            ));
        }
        if self.peek() == Some('(') {
            // A run that never closes — a missing `)`, or a string literal left open so that it
            // swallows the `)` — is a syntax error, not a test with no argument: read as empty,
            // `element(foo` would match every element.
            let Some(inner) = self.balanced('(', ')') else {
                return Err(XsltError::stat1c(
                    "XTSE0340",
                    format!("`{name}(` in a pattern has no closing `)`"),
                ));
            };
            // Only XML white space may stand between the parentheses and the argument. A
            // no-break space, or any other character only Unicode counts as white space, stays
            // part of the argument, and the kind test rejects it — as the XPath parser rejects
            // it in an expression.
            return kind::kind_test(&name, &inner, env);
        }
        self.position = saved;
        // `Q{uri}*` is the braced spelling of `prefix:*`, and carries the same default priority
        // of -0.25 — which is the whole of `match-261`. Its URI is whitespace-collapsed, as
        // [XPath 3.1 §2.4.5](https://www.w3.org/TR/xpath-31/#id-uri-literals) has it.
        if let Some(rest) = name.strip_prefix("Q{")
            && let Some((namespace, local)) = rest.split_once('}')
        {
            if local.is_empty() && self.eat("*") {
                return Ok(PatternTest::AnyLocal(collapse_xml_whitespace(namespace)));
            }
            if local == "*" {
                return Ok(PatternTest::AnyLocal(collapse_xml_whitespace(namespace)));
            }
        }
        if let Some(prefix) = name.strip_suffix(":*") {
            let namespace = env.resolve_prefix(prefix)?;
            return Ok(PatternTest::AnyLocal(namespace));
        }
        if name.ends_with(':') {
            // `prefix:` followed by `*` with intervening whitespace.
            let prefix = name.trim_end_matches(':');
            self.skip_whitespace();
            if self.eat("*") {
                let namespace = env.resolve_prefix(prefix)?;
                return Ok(PatternTest::AnyLocal(namespace));
            }
        }
        // What is left has to be the `EQName` of a name test. Anything else read as a name is a
        // step on an axis no pattern step may take, as in `parent::foo`, and is reported as
        // `XTSE0340`; `pattern30::check` has rejected such a step already. The name test after
        // the axis is resolved first, so that a prefix with no namespace declaration is reported
        // as the `XTSE0280` it is. (A reverse step such as `..` never gets this far either.)
        if !is_eqname(&name) {
            if let Some((_, test)) = name.split_once("::")
                && is_eqname(test)
            {
                env.resolve_element_name(test)?;
            }
            return Err(XsltError::stat1c(
                "XTSE0340",
                format!("`{name}` is not a name test"),
            ));
        }
        // [XPath 3.1 §3.3.2.2](https://www.w3.org/TR/xpath-31/#node-tests) gives an unprefixed
        // name test the default element namespace only on an axis whose principal node kind is
        // element: on the attribute and the namespace axis it names a node in no namespace.
        let resolved = match axis {
            PatternAxis::Attribute | PatternAxis::Namespace => env.resolve_attribute_name(&name)?,
            _ => env.resolve_element_name(&name)?,
        };
        Ok(PatternTest::Name(resolved))
    }
}
