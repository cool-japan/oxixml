//! The `Pattern30` production of
//! [XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax), checked syntactically.
//!
//! A pattern is *not* simply an XPath expression that a processor happens to evaluate
//! right-to-left: the specification gives it its own grammar, deliberately narrower than
//! `Expr`. `a/preceding-sibling::b` and `e/..` parse perfectly well as expressions and are
//! nonetheless `XTSE0340`, because a step of a pattern takes a forward axis or none: the grammar
//! has no reverse step at all, written out or abbreviated, and `parent::` and `..` are no more a
//! pattern step than `ancestor::` is. Handing a pattern straight to the XPath parser therefore
//! accepts a language larger than XSLT defines, so this module walks the pattern against the
//! grammar itself before anything else looks at it — in a stylesheet of any version, since the
//! patterns of [XSLT 1.0 §5.2](https://www.w3.org/TR/1999/REC-xslt-19991116#patterns) and of XSLT 2.0
//! have no reverse step either.
//!
//! The grammar of the specification, verbatim; a name with the suffix `XP30` is a production of
//! XPath 3.0, which a processor implementing XPath 3.1 reads as XPath 3.1's:
//!
//! ```text
//! [1]  Pattern30            ::= PredicatePattern | UnionExprP
//! [2]  PredicatePattern     ::= "." PredicateListXP30
//! [3]  UnionExprP           ::= IntersectExceptExprP (("union" | "|") IntersectExceptExprP)*
//! [4]  IntersectExceptExprP ::= PathExprP (("intersect" | "except") PathExprP)*
//! [5]  PathExprP            ::= RootedPath | ("/" RelativePathExprP?)
//!                             | ("//" RelativePathExprP) | RelativePathExprP
//! [6]  RootedPath           ::= (VarRefXP30 | FunctionCallP) PredicateListXP30
//!                               (("/" | "//") RelativePathExprP)?
//! [7]  FunctionCallP        ::= OuterFunctionName ArgumentListP
//! [8]  OuterFunctionName    ::= "doc" | "id" | "element-with-id" | "key" | "root"
//!                             | URIQualifiedNameXP30
//! [9]  ArgumentListP        ::= "(" (ArgumentP ("," ArgumentP)*)? ")"
//! [10] ArgumentP            ::= VarRefXP30 | LiteralXP30
//! [11] RelativePathExprP    ::= StepExprP (("/" | "//") StepExprP)*
//! [12] StepExprP            ::= PostfixExprP | AxisStepP
//! [13] PostfixExprP         ::= ParenthesizedExprP PredicateListXP30
//! [14] ParenthesizedExprP   ::= "(" UnionExprP ")"
//! [15] AxisStepP            ::= ForwardStepP PredicateListXP30
//! [16] ForwardStepP         ::= (ForwardAxisP NodeTestXP30) | AbbrevForwardStepXP30
//! [17] ForwardAxisP         ::= ("child" "::") | ("descendant" "::") | ("attribute" "::")
//!                             | ("self" "::") | ("descendant-or-self" "::")
//!                             | ("namespace" "::")
//! ```
//!
//! This module checks the shape the productions give a pattern, and reads two of them more
//! loosely or more narrowly than written:
//!
//! * A predicate and an argument list are each skipped over as one balanced bracket run. A
//!   predicate holds a full `Expr`, which the XPath compiler validates in its turn — so a reverse
//!   step inside one, as in `a[..]` or `a[parent::b]`, is as legal as in any expression. The
//!   arguments of a `FunctionCallP` are checked against `ArgumentP` by the pattern compiler
//!   (`crate::pattern`'s `calls` module), wherever the call stands, except in two spellings that
//!   are read more loosely: an argument of a `doc()`, `element-with-id()` or `root()` call written
//!   without a prefix, and of any call written with the prefix `fn`, is compiled as an ordinary
//!   call's, which is wider than the grammar — `fn:key(concat('k', $n), 'v')`,
//!   `doc(concat('a', '.xml'))` and `root(.)` are accepted — and an `id()` or `key()` call written
//!   without a prefix may give the document to search as `()`.
//! * An `OuterFunctionName` is recognized by its lexical form: a bare name the production lists,
//!   a `URIQualifiedName` with such a local part in the standard function namespace, or a `QName`
//!   with such a local part and any prefix. Production [8] lists no prefixed name, while the
//!   constraint after it admits any `EQName` that uses the standard function namespace "either
//!   explicitly or implicitly"; this module cannot resolve a prefix, and the pattern compiler
//!   accepts the call only when the prefix is bound to that namespace, or is `fn` with no binding
//!   of its own, as an expression sees it predeclared.
//!
//! The productions apply in a stylesheet of every version. Where an operand may start, the words
//! `union`, `intersect` and `except` are names, and they are operators only after a complete
//! operand ([`layout`]).
//!
//! Everything else that makes a pattern legal — that its names resolve, that its kind tests are
//! well formed, that its predicates compile — is checked where the pattern is compiled.

use crate::error::{XsltError, XsltResult};

/// One lexical token of a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Token {
    /// A name: an `NCName`, a `QName`, a `Q{uri}local`, or a wildcard form such as `*:local`.
    Name(String),
    /// A numeric or string literal.
    Literal,
    /// A balanced `( … )` run that follows a kind test or an `OuterFunctionName`, holding the
    /// text between the parentheses.
    Args(String),
    /// Punctuation or an operator, held verbatim.
    Punct(String),
}

/// The axes a `ForwardStepP` may name.
pub(crate) const FORWARD_AXES: &[&str] = &[
    "child",
    "descendant",
    "attribute",
    "self",
    "descendant-or-self",
    "namespace",
];

/// The kind tests a `NodeTest` may be.
pub(crate) const KIND_TESTS: &[&str] = &[
    "document-node",
    "element",
    "attribute",
    "schema-element",
    "schema-attribute",
    "processing-instruction",
    "comment",
    "text",
    "namespace-node",
    "node",
];

/// The local parts an `OuterFunctionName` may have.
const OUTER_FUNCTIONS: &[&str] = &["doc", "id", "element-with-id", "key", "root"];

/// The local part of `name` when it is spelled as an `OuterFunctionName` may be: a bare name the
/// production lists, a `URIQualifiedName` in the standard function namespace — its URI collapsed,
/// as in any `BracedURILiteral` — or a `QName` with such a local part and any prefix.
///
/// The prefix cannot be resolved here, so a prefixed name is only a candidate: the pattern
/// compiler resolves it, and rejects a call whose prefix is not bound to the standard function
/// namespace ([`crate::pattern`]).
pub(crate) fn outer_function_local(name: &str) -> Option<&'static str> {
    let local = if let Some(rest) = name.strip_prefix("Q{") {
        let (uri, local) = rest.split_once('}')?;
        if crate::compile::collapse_xml_whitespace(uri) != oxixml_fn::FN_NAMESPACE {
            return None;
        }
        local
    } else {
        name.split_once(':').map_or(name, |(_, local)| local)
    };
    OUTER_FUNCTIONS
        .iter()
        .copied()
        .find(|candidate| *candidate == local)
}

/// Where the parts of a pattern that matches the `Pattern30` production stand in its text, as
/// byte ranges.
#[derive(Debug, Default)]
pub(crate) struct Layout {
    /// The `|` and `union` operators of the outermost `UnionExprP`, which separate the
    /// alternatives a template rule is split into.
    pub(crate) unions: Vec<std::ops::Range<usize>>,
    /// The `intersect` and `except` operators of the outermost `IntersectExceptExprP`s, in the
    /// order they are written.
    pub(crate) intersect_except: Vec<std::ops::Range<usize>>,
    /// Every `FunctionCallP`, outside the predicates.
    pub(crate) calls: Vec<Call>,
}

/// A `FunctionCallP` of a pattern.
#[derive(Debug)]
pub(crate) struct Call {
    /// The function name as written: `key`, `fn:key`, `Q{http://www.w3.org/2005/xpath-functions}key`.
    pub(crate) name: String,
    /// Its local part.
    pub(crate) local: &'static str,
    /// The byte range of the name in the text.
    pub(crate) name_range: std::ops::Range<usize>,
    /// The text between the parentheses of the argument list.
    pub(crate) arguments: String,
}

/// How many parenthesized patterns one may nest inside another — the ceiling the XPath parser
/// puts on the nesting of an expression, which the grammar here is parsed by recursive descent
/// just as that is: without one, a few kilobytes of parentheses would overflow the native stack
/// and abort the process.
const MOST_NESTING: usize = 64;

/// `source` with every pair of parentheses taken out that holds nothing but another pair, or
/// nothing but one axis step at the start of a path, so that `((((a))))` reads as `(a)`,
/// `x/((a | b))[1]` as `x/(a | b)[1]`, and `(a)[2]` as `a[2]`. None of them means anything, and
/// the nesting the grammar then follows is only the nesting that does.
///
/// [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics) widens the axis of the
/// first step of every relative path that is a `PathExprP` of its own, the path a parenthesized
/// step holds included. A step in parentheses at the start of a path is such a first step with
/// the parentheses and without them, and selects the same nodes in the same order, so a
/// predicate after the parentheses counts what a predicate on the step would — the reading the
/// specification gives `para[1]`: "any para element that is the first para child of its parent,
/// or a para element that has no parent". After `/` or `//` the parentheses do mean something:
/// `x/(a)` takes `a` on the widened axis and `x/a` does not, so that pair stays. The default
/// priority does not change: the parentheses of a whole pattern are stripped by §6.5 anyway, and
/// a step with a predicate takes 0.5 with or without them.
///
/// The pairs inside a predicate or an argument list are an expression's, and stay. Linear in the
/// length of the text; the text is returned as it is when it does not lex.
pub(crate) fn collapse_parentheses(source: &str) -> std::borrow::Cow<'_, str> {
    if !may_hold_a_pair(source) {
        return std::borrow::Cow::Borrowed(source);
    }
    let Some(lexemes) = lexemes(source) else {
        return std::borrow::Cow::Borrowed(source);
    };
    let token = |index: usize| lexemes.get(index).map(|(token, _)| token);
    let punct = |index: usize, text: &str| matches!(token(index), Some(Token::Punct(found)) if found == text);
    let mut dropped = vec![false; lexemes.len()];
    // One entry per pair open at the cursor: where it opened, and what it holds so far.
    let mut open: Vec<(usize, Held)> = Vec::new();
    let mut index = 0;
    while let Some(current) = token(index) {
        let mut next = index + 1;
        let seen = match current {
            Token::Punct(paren) if paren == "(" => {
                open.push((index, Held::Nothing));
                index = next;
                continue;
            }
            Token::Punct(paren) if paren == ")" => {
                let Some((start, held)) = open.pop() else {
                    index = next;
                    continue;
                };
                // A pair holding one step, or one pair and nothing after it, goes — where it
                // stands as a step, so that taking it out leaves every pattern as valid or as
                // invalid as it was: not after `@` or an axis, nor next to an operand. The pair
                // around it then sees what it held.
                let between = |before: Option<&Token>, after: Option<&Token>| {
                    let joins = |token: Option<&Token>, own: &str| match token {
                        None => true,
                        Some(Token::Punct(found)) => {
                            [own, "/", "//", "|"].contains(&found.as_str())
                        }
                        Some(Token::Name(name)) => {
                            matches!(name.as_str(), "union" | "intersect" | "except")
                        }
                        _ => false,
                    };
                    joins(before, "(")
                        && (joins(after, ")")
                            || matches!(after, Some(Token::Punct(p)) if p == "[]"))
                };
                let before = start.checked_sub(1).and_then(token);
                let standing = between(before, token(index + 1));
                // A step that follows `/` or `//` is not the first step of a path, and its axis
                // would no longer be widened without the parentheses.
                let first =
                    !matches!(before, Some(Token::Punct(slash)) if slash == "/" || slash == "//");
                let goes = standing
                    && (matches!(held, Held::Pair) || (first && matches!(held, Held::Step)));
                if goes {
                    for slot in [start, index] {
                        if let Some(slot) = dropped.get_mut(slot) {
                            *slot = true;
                        }
                    }
                }
                if goes && matches!(held, Held::Step) {
                    Seen::Step
                } else {
                    Seen::Pair
                }
            }
            Token::Punct(predicate) if predicate == "[]" => Seen::Predicate,
            Token::Punct(at) if at == "@" => Seen::Axis,
            Token::Punct(star) if star == "*" => Seen::Step,
            Token::Name(axis) if punct(index + 1, "::") => {
                next = index + 2;
                if FORWARD_AXES.contains(&axis.as_str()) {
                    Seen::Axis
                } else {
                    Seen::Other
                }
            }
            // A name with an argument list is a kind test, or a call.
            Token::Name(keyword) if matches!(token(index + 1), Some(Token::Args(_))) => {
                next = index + 2;
                if KIND_TESTS.contains(&keyword.as_str()) {
                    Seen::Step
                } else {
                    Seen::Other
                }
            }
            Token::Name(_) => Seen::Step,
            _ => Seen::Other,
        };
        if let Some((_, held)) = open.last_mut() {
            *held = held.then(seen);
        }
        index = next;
    }
    if !dropped.contains(&true) {
        return std::borrow::Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len());
    let mut copied = 0;
    for ((_, range), dropped) in lexemes.iter().zip(&dropped) {
        if *dropped {
            out.push_str(source.get(copied..range.start).unwrap_or_default());
            out.push(' ');
            copied = range.end;
        }
    }
    out.push_str(source.get(copied..).unwrap_or_default());
    std::borrow::Cow::Owned(out)
}

/// Whether `source` may hold a parenthesized pattern: a `(` that does not follow a name, as the
/// argument list of a kind test or a call does — or follows `union`, `intersect` or `except`.
/// Most patterns hold none and are not read again; a `(` in a predicate, a literal or a comment
/// counts too, which only costs the reading this spares.
fn may_hold_a_pair(source: &str) -> bool {
    let mut name = String::new();
    let mut in_name = false;
    let mut after_name = false;
    for character in source.chars() {
        if character == '('
            && (!after_name || matches!(name.as_str(), "union" | "intersect" | "except"))
        {
            return true;
        }
        if is_name_character(character) {
            if !in_name {
                name.clear();
            }
            name.push(character);
            in_name = true;
            after_name = true;
        } else if crate::compile::is_xml_whitespace_char(character) {
            in_name = false;
        } else {
            in_name = false;
            after_name = false;
        }
    }
    false
}

/// What a pair of parentheses holds, as far as [`collapse_parentheses`] has read it.
#[derive(Clone, Copy)]
enum Held {
    Nothing,
    /// An axis, written out or as `@`.
    Axis,
    /// One axis step, and perhaps predicates after it.
    Step,
    /// One pair of parentheses.
    Pair,
    /// One pair of parentheses with predicates after it.
    PredicatedPair,
    /// Anything else.
    More,
}

/// What [`collapse_parentheses`] reads next inside a pair of parentheses.
#[derive(Clone, Copy)]
enum Seen {
    Axis,
    /// A node test — or a pair that held one step, and goes.
    Step,
    /// A pair that stays.
    Pair,
    Predicate,
    Other,
}

impl Held {
    const fn then(self, seen: Seen) -> Self {
        match (self, seen) {
            (Self::Nothing, Seen::Axis) => Self::Axis,
            (Self::Nothing | Self::Axis, Seen::Step) | (Self::Step, Seen::Predicate) => Self::Step,
            (Self::Nothing, Seen::Pair) => Self::Pair,
            (Self::Pair | Self::PredicatedPair, Seen::Predicate) => Self::PredicatedPair,
            _ => Self::More,
        }
    }
}

/// Checks `source` against the `Pattern30` production.
///
/// # Errors
///
/// `XTSE0340` when the text does not match the production, or nests parenthesized patterns more
/// than [`MOST_NESTING`] deep once [`collapse_parentheses`] has taken out the pairs that mean
/// nothing. A pattern this function accepts is not thereby known to compile — the predicates it
/// contains are still ordinary expressions.
pub(crate) fn check(source: &str) -> XsltResult<()> {
    let Some(lexed) = tokenize(source) else {
        // The text does not even lex — the XPath compiler will report the detail, and its
        // diagnosis is more useful than this module's.
        return Ok(());
    };
    let mut parser = Parser::new(&lexed.tokens);
    if parser.parse() {
        return Ok(());
    }
    if parser.too_deep {
        return Err(XsltError::stat1c(
            "XTSE0340",
            format!(
                "`{}` nests parenthesized patterns more than {MOST_NESTING} levels deep",
                crate::compile::trim_xml_whitespace(source)
            ),
        ));
    }
    Err(XsltError::stat1c(
        "XTSE0340",
        format!(
            "`{}` does not match the Pattern production",
            crate::compile::trim_xml_whitespace(source)
        ),
    ))
}

/// The kind tests `source` holds outside its predicates and the arguments of its function
/// calls, as `(keyword, text between the parentheses)` pairs in the order they are written —
/// none when the text does not lex.
pub(crate) fn kind_tests(source: &str) -> Vec<(String, String)> {
    let Some(lexed) = tokenize(source) else {
        return Vec::new();
    };
    lexed
        .tokens
        .windows(2)
        .filter_map(|pair| match pair {
            [Token::Name(keyword), Token::Args(argument)]
                if KIND_TESTS.contains(&keyword.as_str()) =>
            {
                Some((keyword.clone(), argument.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Where the operators and the function calls of `source` stand — `None` when the text does not
/// lex or does not match the `Pattern30` production.
///
/// The operators are told from names by where they stand, as
/// [XPath 3.1 §A.2.1](https://www.w3.org/TR/xpath-31/#terminal-symbols) tells them in an
/// expression: `union`, `intersect` and `except` are operators only after a complete operand, and
/// a name test anywhere an operand may start. So `union`, `union | e` and `(union)` are patterns
/// for the elements named `union`, `union union union` is two alternatives that are both the name
/// test `union`, and `/ union /*` is the path `/union/*`, as the note in
/// [XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax) has it.
pub(crate) fn layout(source: &str) -> Option<Layout> {
    let lexed = tokenize(source)?;
    let mut parser = Parser::new(&lexed.tokens);
    if !parser.parse() {
        return None;
    }
    // The lexer counts characters; the caller slices the text, which takes bytes.
    let offsets: Vec<usize> = source
        .char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(source.len()))
        .collect();
    let bytes = |token: usize| -> Option<std::ops::Range<usize>> {
        let (start, end) = lexed.spans.get(token)?;
        Some(*offsets.get(*start)?..*offsets.get(*end)?)
    };
    let mut layout = Layout::default();
    for token in &parser.unions {
        layout.unions.push(bytes(*token)?);
    }
    for token in &parser.intersect_except {
        layout.intersect_except.push(bytes(*token)?);
    }
    for (index, pair) in lexed.tokens.windows(2).enumerate() {
        if let [Token::Name(name), Token::Args(arguments)] = pair
            && let Some(local) = outer_function_local(name)
        {
            layout.calls.push(Call {
                name: name.clone(),
                local,
                name_range: bytes(index)?,
                arguments: arguments.clone(),
            });
        }
    }
    Some(layout)
}

/// The tokens of `source` with the byte range each was read from — `None` when the text does not
/// lex. Every balanced `[…]` predicate is one `Punct("[]")` token, and the argument list of a kind
/// test or of an `OuterFunctionName` one [`Token::Args`].
pub(crate) fn lexemes(source: &str) -> Option<Vec<(Token, std::ops::Range<usize>)>> {
    let lexed = tokenize(source)?;
    // The lexer counts characters; the caller slices the text, which takes bytes.
    let offsets: Vec<usize> = source
        .char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(source.len()))
        .collect();
    lexed
        .tokens
        .into_iter()
        .zip(lexed.spans)
        .map(|(token, (start, end))| Some((token, *offsets.get(start)?..*offsets.get(end)?)))
        .collect()
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    /// How many `ParenthesizedExprP`s the parser is inside.
    depth: usize,
    /// Whether the parser was refused a level of nesting past [`MOST_NESTING`].
    too_deep: bool,
    /// The tokens that are operators of the outermost `UnionExprP`.
    unions: Vec<usize>,
    /// The tokens that are operators of the outermost `IntersectExceptExprP`s.
    intersect_except: Vec<usize>,
}

impl<'a> Parser<'a> {
    const fn new(tokens: &'a [Token]) -> Self {
        Self {
            tokens,
            at: 0,
            depth: 0,
            too_deep: false,
            unions: Vec::new(),
            intersect_except: Vec::new(),
        }
    }

    /// Whether the tokens are a `Pattern30`, all of them.
    fn parse(&mut self) -> bool {
        self.pattern() && self.at == self.tokens.len()
    }
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn peek_punct(&self, text: &str) -> bool {
        matches!(self.peek(), Some(Token::Punct(found)) if found == text)
    }

    fn peek_name(&self, text: &str) -> bool {
        matches!(self.peek(), Some(Token::Name(found)) if found == text)
    }

    fn eat_punct(&mut self, text: &str) -> bool {
        let found = self.peek_punct(text);
        if found {
            self.at += 1;
        }
        found
    }

    /// `Pattern ::= PredicatePattern | UnionExprP`
    fn pattern(&mut self) -> bool {
        let start = self.at;
        if self.predicate_pattern() && self.at == self.tokens.len() {
            return true;
        }
        self.at = start;
        self.union()
    }

    /// `PredicatePattern ::= "." PredicateList`
    fn predicate_pattern(&mut self) -> bool {
        if !self.eat_punct(".") {
            return false;
        }
        self.predicate_list()
    }

    /// `UnionExprP ::= IntersectExceptExprP (("|" | "union") IntersectExceptExprP)*`
    ///
    /// `union` is an operator only here, after a complete operand; where an operand starts it is
    /// a name test like any other name.
    fn union(&mut self) -> bool {
        if !self.intersect_except() {
            return false;
        }
        while self.peek_punct("|") || self.peek_name("union") {
            if self.depth == 0 {
                self.unions.push(self.at);
            }
            self.at += 1;
            if !self.intersect_except() {
                return false;
            }
        }
        true
    }

    /// `IntersectExceptExprP ::= PathExprP (("intersect" | "except") PathExprP)*`
    fn intersect_except(&mut self) -> bool {
        if !self.path() {
            return false;
        }
        while self.peek_name("intersect") || self.peek_name("except") {
            if self.depth == 0 {
                self.intersect_except.push(self.at);
            }
            self.at += 1;
            if !self.path() {
                return false;
            }
        }
        true
    }

    /// `PathExprP ::= RootedPath | ("/" RelativePathExprP?) | ("//" RelativePathExprP)
    ///              | RelativePathExprP`
    fn path(&mut self) -> bool {
        let start = self.at;
        if self.rooted_path() {
            return true;
        }
        self.at = start;
        if self.eat_punct("//") {
            return self.relative_path();
        }
        if self.eat_punct("/") {
            let after = self.at;
            if self.relative_path() {
                return true;
            }
            // A lone `/` is a whole pattern; anything that follows it has to be a step, so
            // `/[doc]` is rejected rather than read as a filtered root.
            self.at = after;
            return true;
        }
        self.at = start;
        self.relative_path()
    }

    /// `RootedPath ::= (VarRef | FunctionCallP) PredicateList (("/" | "//") RelativePathExprP)?`
    fn rooted_path(&mut self) -> bool {
        if !(self.var_ref() || self.function_call()) {
            return false;
        }
        if !self.predicate_list() {
            return false;
        }
        if self.eat_punct("//") || self.eat_punct("/") {
            return self.relative_path();
        }
        true
    }

    fn var_ref(&mut self) -> bool {
        if !self.peek_punct("$") {
            return false;
        }
        self.at += 1;
        match self.peek() {
            Some(Token::Name(_)) => {
                self.at += 1;
                true
            }
            _ => false,
        }
    }

    /// `FunctionCallP ::= OuterFunctionName ArgumentList`
    fn function_call(&mut self) -> bool {
        let Some(Token::Name(name)) = self.peek() else {
            return false;
        };
        if outer_function_local(name).is_none() {
            return false;
        }
        if !matches!(self.tokens.get(self.at + 1), Some(Token::Args(_))) {
            return false;
        }
        self.at += 2;
        true
    }

    /// `RelativePathExprP ::= StepExprP (("/" | "//") StepExprP)*`
    fn relative_path(&mut self) -> bool {
        if !self.step() {
            return false;
        }
        while self.peek_punct("/") || self.peek_punct("//") {
            self.at += 1;
            if !self.step() {
                return false;
            }
        }
        true
    }

    /// `StepExprP ::= PostfixExprP | AxisStepP`
    fn step(&mut self) -> bool {
        let start = self.at;
        if self.postfix() {
            return true;
        }
        self.at = start;
        self.axis_step()
    }

    /// `PostfixExprP ::= ParenthesizedExprP PredicateList`
    fn postfix(&mut self) -> bool {
        if !self.eat_punct("(") {
            return false;
        }
        if self.depth >= MOST_NESTING {
            self.too_deep = true;
            return false;
        }
        self.depth += 1;
        let inner = self.union();
        self.depth -= 1;
        if !inner || !self.eat_punct(")") {
            return false;
        }
        self.predicate_list()
    }

    /// `AxisStepP ::= ForwardStepP PredicateListXP30`
    ///
    /// An axis name followed by `::` is committed to as an axis: one `ForwardAxisP` does not
    /// list — `parent` and every other reverse axis, and the forward axes `following` and
    /// `following-sibling` — fails the whole step rather than being re-read as the name test of
    /// an `AbbrevForwardStep`. The abbreviated parent step `..` is no `NodeTest` either, so it
    /// fails here too: a pattern has no reverse step.
    fn axis_step(&mut self) -> bool {
        if let Some(Token::Name(name)) = self.peek().cloned()
            && matches!(self.tokens.get(self.at + 1), Some(Token::Punct(p)) if p == "::")
        {
            if !FORWARD_AXES.contains(&name.as_str()) {
                return false;
            }
            self.at += 2;
            return self.node_test() && self.predicate_list();
        }
        // `AbbrevForwardStep ::= "@"? NodeTest`
        self.eat_punct("@");
        self.node_test() && self.predicate_list()
    }

    /// `NodeTest ::= KindTest | NameTest`
    fn node_test(&mut self) -> bool {
        match self.peek().cloned() {
            Some(Token::Name(name)) => {
                if let Some(Token::Args(inner)) = self.tokens.get(self.at + 1).cloned() {
                    if !KIND_TESTS.contains(&name.as_str()) {
                        return false;
                    }
                    self.at += 2;
                    return name != "processing-instruction" || is_pi_target(&inner);
                }
                self.at += 1;
                true
            }
            Some(Token::Punct(text)) if text == "*" => {
                self.at += 1;
                true
            }
            _ => false,
        }
    }

    /// `PredicateList ::= Predicate*`, each predicate already lexed as a single balanced token.
    fn predicate_list(&mut self) -> bool {
        while self.peek_punct("[]") {
            self.at += 1;
        }
        true
    }
}

/// The tokens of a pattern, each with the range of characters it was read from.
struct Lexed {
    tokens: Vec<Token>,
    /// `(start, end)` character offsets, one per token.
    spans: Vec<(usize, usize)>,
}

impl Lexed {
    fn push(&mut self, token: Token, start: usize, end: usize) {
        self.tokens.push(token);
        self.spans.push((start, end));
    }
}

/// Lexes a pattern, collapsing every balanced `[…]` predicate and `(…)` argument list that
/// belongs to a function call into a single token, and returning `None` when the text does not
/// lex at all.
fn tokenize(source: &str) -> Option<Lexed> {
    let characters: Vec<char> = source.chars().collect();
    let mut lexed = Lexed {
        tokens: Vec::new(),
        spans: Vec::new(),
    };
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        let start = index;
        // [XPath 3.1 §A.2.4.1](https://www.w3.org/TR/xpath-31/#DefaultWhitespaceHandling): the
        // white space that may separate two tokens is the `S` production of XML, and nothing
        // else. A no-break space, an ideographic space or a line separator is a character of
        // the pattern like any other, one the grammar admits nowhere outside a literal, so
        // `r&#xA0;/foo` is not read as `r /foo`.
        if crate::compile::is_xml_whitespace_char(character) {
            index += 1;
            continue;
        }
        // An XPath comment, which may nest.
        if character == '(' && characters.get(index + 1) == Some(&':') {
            index = skip_comment(&characters, index).unwrap_or(characters.len());
            continue;
        }
        if character == '\'' || character == '"' {
            index = skip_string(&characters, index)?;
            lexed.push(Token::Literal, start, index);
            continue;
        }
        if character.is_ascii_digit() {
            while index < characters.len()
                && (characters[index].is_ascii_digit()
                    || characters[index] == '.'
                    || characters[index] == 'e'
                    || characters[index] == 'E'
                    || ((characters[index] == '+' || characters[index] == '-')
                        && matches!(
                            index.checked_sub(1).and_then(|back| characters.get(back)),
                            Some('e' | 'E')
                        )))
            {
                index += 1;
            }
            lexed.push(Token::Literal, start, index);
            continue;
        }
        if character == '[' {
            index = skip_balanced(&characters, index, '[', ']')?;
            lexed.push(Token::Punct("[]".to_owned()), start, index);
            continue;
        }
        if character == '(' {
            // A parenthesis that opens a kind test or an `OuterFunctionName`'s argument list is
            // collapsed with its partner, because its contents are an ordinary `Expr` that the
            // XPath compiler validates. Every other parenthesis stays visible: it either opens
            // a `ParenthesizedExprP`, or it belongs to a general function call, which is not a
            // `FunctionCallP` and must therefore fail.
            let collapse = matches!(
                lexed.tokens.last(),
                Some(Token::Name(name))
                    if KIND_TESTS.contains(&name.as_str()) || outer_function_local(name).is_some()
            );
            if collapse {
                let end = skip_balanced(&characters, index, '(', ')')?;
                lexed.push(
                    Token::Args(characters[index + 1..end - 1].iter().collect()),
                    start,
                    end,
                );
                index = end;
                continue;
            }
            index += 1;
            lexed.push(Token::Punct("(".to_owned()), start, index);
            continue;
        }
        if character == 'Q' && characters.get(index + 1) == Some(&'{') {
            let end = skip_balanced(&characters, index + 1, '{', '}')?;
            let mut name: String = characters[index..end].iter().collect();
            index = end;
            while index < characters.len() && is_name_character(characters[index]) {
                name.push(characters[index]);
                index += 1;
            }
            if characters.get(index) == Some(&'*') {
                name.push('*');
                index += 1;
            }
            lexed.push(Token::Name(name), start, index);
            continue;
        }
        if is_name_start(character) {
            while index < characters.len() && is_name_character(characters[index]) {
                index += 1;
            }
            let mut name: String = characters[start..index].iter().collect();
            // A `QName` or a `prefix:*` wildcard, but never the `::` of an axis.
            if characters.get(index) == Some(&':') && characters.get(index + 1) != Some(&':') {
                index += 1;
                name.push(':');
                if characters.get(index) == Some(&'*') {
                    name.push('*');
                    index += 1;
                } else {
                    while index < characters.len() && is_name_character(characters[index]) {
                        name.push(characters[index]);
                        index += 1;
                    }
                }
            }
            lexed.push(Token::Name(name), start, index);
            continue;
        }
        if character == '*' {
            // `*:local` is a name test, a bare `*` is the wildcard.
            if characters.get(index + 1) == Some(&':') {
                index += 2;
                while index < characters.len() && is_name_character(characters[index]) {
                    index += 1;
                }
                lexed.push(
                    Token::Name(characters[start..index].iter().collect()),
                    start,
                    index,
                );
            } else {
                index += 1;
                lexed.push(Token::Punct("*".to_owned()), start, index);
            }
            continue;
        }
        let two: String = characters[index..(index + 2).min(characters.len())]
            .iter()
            .collect();
        if two == "//" || two == "::" || two == ".." {
            index += 2;
            lexed.push(Token::Punct(two), start, index);
            continue;
        }
        index += 1;
        lexed.push(Token::Punct(character.to_string()), start, index);
    }
    Some(lexed)
}

fn skip_string(characters: &[char], start: usize) -> Option<usize> {
    let quote = characters[start];
    let mut index = start + 1;
    while index < characters.len() {
        if characters[index] == quote {
            if characters.get(index + 1) == Some(&quote) {
                index += 2;
                continue;
            }
            return Some(index + 1);
        }
        index += 1;
    }
    None
}

/// The index just past the XPath comment that starts at `start`, with the comments nested in it
/// (XPath 3.1 §2.6), or `None` when it never ends.
fn skip_comment(characters: &[char], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = start;
    while index < characters.len() {
        if characters[index] == '(' && characters.get(index + 1) == Some(&':') {
            depth += 1;
            index += 2;
        } else if characters[index] == ':' && characters.get(index + 1) == Some(&')') {
            depth -= 1;
            index += 2;
            if depth == 0 {
                return Some(index);
            }
        } else {
            index += 1;
        }
    }
    None
}

/// The index just past the `close` that balances the `open` at `start`, skipping over string
/// literals and XPath comments so that a bracket inside one does not count.
fn skip_balanced(characters: &[char], start: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = start;
    while index < characters.len() {
        let character = characters[index];
        if character == '\'' || character == '"' {
            index = skip_string(characters, index)?;
            continue;
        }
        if character == '(' && characters.get(index + 1) == Some(&':') {
            index = skip_comment(characters, index)?;
            continue;
        }
        if character == open {
            depth += 1;
        } else if character == close {
            depth -= 1;
            if depth == 0 {
                return Some(index + 1);
            }
        }
        index += 1;
    }
    None
}

/// Whether the argument of a `processing-instruction()` test is a legal target: an `NCName` or
/// a single string literal (`PITest ::= "processing-instruction" "(" (NCName | StringLiteral)?
/// ")"`). `error-0340c` pins the `NCName` requirement down — a target written with a colon, as
/// `proc:inst-2`, is `XTSE0340` because a processing instruction has no namespace — and two
/// literals side by side, `'a' 'b'`, are no more one literal than they are in an expression.
///
/// Only XML white space is trimmed: a no-break space before the opening quote or after the
/// closing one leaves an argument that is neither, as it would be in an expression.
fn is_pi_target(inner: &str) -> bool {
    let trimmed = crate::compile::trim_xml_whitespace(inner);
    if trimmed.is_empty() {
        return true;
    }
    let characters: Vec<char> = trimmed.chars().collect();
    if matches!(characters.first(), Some('\'' | '"')) {
        // A doubled delimiter stands for one and leaves the literal open.
        return skip_string(&characters, 0) == Some(characters.len());
    }
    oxixml_qname::is_ncname(trimmed)
}

/// The XML `NameStartChar` production less the colon, which the lexer reads as the separator
/// of a `QName` — the first character of an `NCName`, as the XPath lexer has it.
fn is_name_start(character: char) -> bool {
    character != ':' && oxixml_unicode::xml::is_name_start_char(character)
}

/// The XML `NameChar` production less the colon — any later character of an `NCName`.
fn is_name_character(character: char) -> bool {
    character != ':' && oxixml_unicode::xml::is_name_char(character)
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn the_ordinary_forms_are_accepted() {
        for pattern in [
            "/",
            "*",
            "node()",
            "a",
            "a/b",
            "a//b",
            "/a/b",
            "//a",
            "@id",
            "attribute::id",
            "child::a/descendant::b",
            "a[1]",
            "a[b/c = 'x'][2]",
            "a | b",
            "a union b",
            "a intersect b except c",
            "processing-instruction('x')",
            "element(a, b)",
            "document-node(element(a))",
            "prefix:a/*:b/c:*",
            "Q{http://example.com/}a",
            ".",
            ".[. instance of xs:integer]",
            "$v/a/b",
            "key('k', 'v')",
            "id('x')/a",
            "doc('x.xml')//a",
            "(a | b)[1]/c",
            "text()",
            "@* except @q except @xml:id",
            "* except (xxx | yyy)",
            "* except Q{http://my.com/}z",
            "processing-instruction(proc)",
            "processing-instruction('proc')",
            // A predicate holds an expression, where a reverse step is as good as any other.
            "a[..]",
            "a[parent::b]/c[../d]",
            "key('k', 'v')[..]",
        ] {
            assert!(check(pattern).is_ok(), "`{pattern}` should be a pattern");
        }
    }

    #[test]
    fn the_restricted_forms_are_rejected() {
        for pattern in [
            // A step takes a forward axis or none: there is no reverse step, and the forward
            // axes `following` and `following-sibling` are not among those a pattern may use.
            "a/preceding-sibling::b[1]",
            "following-sibling::a",
            "ancestor::a",
            "parent::a/b",
            "a/parent::node()",
            "../a",
            "e/..",
            "@*/..",
            "/..",
            "..",
            "(..)",
            "a | ..",
            "a except ..",
            "$v/..",
            "key('k', 'v')/..",
            "..[1]",
            // A filtered root is not a `PathExprP`.
            "/[doc]",
            // A predicate pattern is a whole pattern, never a branch of a union or the body of
            // a parenthesized expression.
            "element(foo) | .[. instance of xs:integer]",
            "(.[. instance of xs:integer])",
            // A literal is not a `StepExprP`.
            "name/1223",
            "'abc'",
            // A general function call is not a `FunctionCallP`.
            "my:test(.)",
            // A processing-instruction target is an `NCName`, never a `QName`.
            "processing-instruction(proc:inst-2)",
            // Nor two string literals, written apart or together.
            "processing-instruction('a' 'b')",
            "processing-instruction(\"a\"'b')",
            // Only XML white space separates two tokens.
            "r\u{a0}/foo",
            "foo\u{a0}|\u{a0}e",
            "foo\u{3000}|e",
            "r/\u{2028}foo",
            "r\u{85}",
            "element\u{a0}(foo)",
        ] {
            assert!(check(pattern).is_err(), "`{pattern}` is not a pattern");
        }
    }

    #[test]
    fn xml_white_space_still_separates_tokens() {
        for pattern in [
            " r /\tfoo\r\n",
            "foo | e",
            "processing-instruction( 'a' )",
            // A doubled delimiter stands for one, inside the literal or at its end.
            "processing-instruction('it''s')",
            "processing-instruction('a''')",
            "element (foo)",
            // A name may hold any XML name character, the middle dot among them.
            "a\u{b7}b",
        ] {
            assert!(check(pattern).is_ok(), "`{pattern:?}` should be a pattern");
        }
    }

    #[test]
    fn an_outer_function_name_takes_three_spellings() {
        for pattern in [
            "key('k', 'v')",
            "fn:key('k', 'v')",
            "f:key($k, 'v')/a",
            "Q{http://www.w3.org/2005/xpath-functions}key('k', 'v')",
            "Q{ http://www.w3.org/2005/xpath-functions }root()//a",
            "e except Q{http://www.w3.org/2005/xpath-functions}id('x')",
        ] {
            assert!(check(pattern).is_ok(), "`{pattern}` should be a pattern");
        }
        for pattern in [
            "Q{urn:other}key('k', 'v')",
            "Q{http://www.w3.org/2005/xpath-functions}concat('a', 'b')",
            "f:concat('a', 'b')",
        ] {
            assert!(check(pattern).is_err(), "`{pattern}` is not a pattern");
        }
    }

    #[test]
    fn an_operator_keyword_is_a_name_where_an_operand_starts() {
        for pattern in [
            "union",
            "union | e",
            "(union)",
            "union union union",
            "intersect except except",
            "/ union /*",
            "a/union",
            "union/a",
            "@union",
            "union[except]",
        ] {
            assert!(check(pattern).is_ok(), "`{pattern}` should be a pattern");
        }
        let operators = |pattern: &str| {
            let layout = super::layout(pattern).expect("the pattern matches the grammar");
            let text = |ranges: &[std::ops::Range<usize>]| -> Vec<String> {
                ranges
                    .iter()
                    .map(|range| pattern.get(range.clone()).unwrap_or_default().to_owned())
                    .collect()
            };
            (text(&layout.unions), text(&layout.intersect_except))
        };
        assert_eq!(
            operators("union union union"),
            (vec!["union".to_owned()], vec![])
        );
        assert_eq!(operators("union | e"), (vec!["|".to_owned()], vec![]));
        assert_eq!(operators("(a | b) | c"), (vec!["|".to_owned()], vec![]));
        assert_eq!(operators("/ union /*"), (vec![], vec![]));
        assert_eq!(
            operators("intersect except except"),
            (vec![], vec!["except".to_owned()])
        );
        assert_eq!(
            operators("a except (b intersect c) union d"),
            (vec!["union".to_owned()], vec!["except".to_owned()])
        );
    }

    #[test]
    fn the_kind_tests_outside_predicates_are_listed() {
        assert_eq!(
            super::kind_tests(
                "* except schema-element(e) | a[element(x)]/document-node(element(r))"
            ),
            [
                ("schema-element".to_owned(), "e".to_owned()),
                ("document-node".to_owned(), "element(r)".to_owned()),
            ]
        );
        assert!(super::kind_tests("key('k', element(x))").is_empty());
    }
}
