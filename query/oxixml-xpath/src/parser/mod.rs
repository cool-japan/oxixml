//! The recursive-descent parser for the XPath 3.1 grammar.
//!
//! One function per production, except for the operators from `or` to `=>`, which are parsed by
//! precedence climbing over the table in `operators`:
//!
//! ```text
//! ExprSingle → operators → UnaryExpr → SimpleMapExpr → PathExpr → StepExpr
//! ```
//!
//! Because XPath has no reserved words, every keyword operator is recognized by *position*: the
//! parser asks "is the next token the name `div`?" only where an operator may appear, so
//! `child::div`, `a div b` and `div(1)` all resolve correctly with no lexer state.
//!
//! The parser also does the whole of the crate's static analysis, since XPath has no separate
//! static-typing pass: it resolves every lexical `QName` against the
//! [`StaticContext`](crate::StaticContext) (raising `XPST0081` for an unbound prefix), checks
//! that every `$name` is in scope (`XPST0008`), checks that every statically named function
//! exists at the arity it is called with (`XPST0017`), and rejects every construct that is not
//! part of the [`XPathVersion`] being compiled (`XPST0003`).

mod operators;
mod steps;
#[cfg(test)]
mod tests;
mod typing;

use crate::ast::{
    BinaryOp, Expr, GeneralOp, InlineFunction, KeySpecifier, NodeOp, ValueOp, VarBinding,
};
use crate::context::StaticContext;
use crate::error::{XPathError, XPathErrorCode, XPathResult};
use crate::lexer::{Spanned, Token, is_ncname, tokenize_with_references, tokenize_xpath10};
use crate::parser::operators::{Level, Operator};
use crate::parser::typing::CastTarget;
use crate::types::{ItemType, Occurrence, SequenceType, SingleType};
use crate::version::XPathVersion;
use oxixml_infoset::memory::{self, Held};
use oxixml_infoset::{AtomicType, AtomicValue, ExpandedName};

/// The namespace of the `xmlns` attributes, which no name may be in.
const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";

/// The sequence type `xs:numeric`, with `?` when the cast target carried one.
fn numeric_sequence_type(optional: bool) -> SequenceType {
    SequenceType::new(
        ItemType::Numeric,
        if optional {
            Occurrence::ZeroOrOne
        } else {
            Occurrence::One
        },
    )
}
use std::sync::Arc;

/// The names that may not be used as a function name in a `FunctionCall`, because the grammar
/// gives them another meaning followed by `(`.
///
/// XPath 2.0 §3.1.5 lists thirteen; a name only becomes reserved with the version that gives it
/// its other meaning, so `map()` and `array()` are ordinary (unknown, hence `XPST0017`) function
/// calls before 3.1 and `function()`, `switch()` and `namespace-node()` are before 3.0.
const RESERVED_FUNCTION_NAMES: &[&str] = &[
    "attribute",
    "comment",
    "document-node",
    "element",
    "empty-sequence",
    "if",
    "item",
    "node",
    "processing-instruction",
    "schema-attribute",
    "schema-element",
    "text",
    "typeswitch",
];

/// The names XPath 3.0 added to [`RESERVED_FUNCTION_NAMES`].
const RESERVED_IN_30: &[&str] = &["function", "namespace-node", "switch"];

/// The names XPath 3.1 added to [`RESERVED_FUNCTION_NAMES`].
const RESERVED_IN_31: &[&str] = &["array", "map"];

/// Whether `name` may not be used as a function name in `version`.
fn is_reserved_function_name(name: &str, version: XPathVersion) -> bool {
    RESERVED_FUNCTION_NAMES.contains(&name)
        || (version.at_least(XPathVersion::XPath30) && RESERVED_IN_30.contains(&name))
        || (version.at_least(XPathVersion::XPath31) && RESERVED_IN_31.contains(&name))
}

/// Parses `source` into an expression tree.
///
/// # Errors
///
/// Any of the static error codes: `XPST0003` for a syntax error or a construct the version does
/// not have, `XPST0008` for an out-of-scope variable, `XPST0017` for an unknown function,
/// `XPST0051` for an unknown atomic type, `XPST0080` for an illegal cast target, and `XPST0081`
/// for an unbound namespace prefix.
pub(crate) fn parse_source(
    source: &str,
    version: XPathVersion,
    context: &StaticContext,
) -> XPathResult<Parsed> {
    let tokens = if version.is_xpath_10() {
        tokenize_xpath10(source)?
    } else {
        tokenize_with_references(source, context.is_xquery_host_language())?
    };
    parse_tokens(tokens, source.len(), version, context, false)
}

/// As [`parse_source`], for text that a host derived from an expression rather than one a user wrote: with
/// XPath 1.0 it may have what [`crate::XPath::compile_derived`] says.
pub(crate) fn parse_derived(
    source: &str,
    version: XPathVersion,
    context: &StaticContext,
) -> XPathResult<Parsed> {
    let tokens = tokenize_with_references(source, context.is_xquery_host_language())?;
    parse_tokens(tokens, source.len(), version, context, true)
}

/// The expression [`parse_source`] reads.
#[cfg(test)]
pub(crate) fn parse(
    source: &str,
    version: XPathVersion,
    context: &StaticContext,
) -> XPathResult<Expr> {
    parse_source(source, version, context).map(|parsed| parsed.expression)
}

/// An expression, and the variables it leaves to its host.
pub(crate) struct Parsed {
    pub(crate) expression: Expr,
    /// The variables the expression refers to that neither it nor the static context declares, in
    /// the order of their first use: some only where
    /// [`StaticContext::allows_undeclared_variables`].
    pub(crate) undeclared: Vec<ExpandedName>,
    /// What the expression takes.
    pub(crate) held: Held,
}

/// The expression `tokens` make up. An `XPST0081` gets the names of all the prefixes that are not
/// bound, which takes a second pass: one that stands in a namespace for each of them and goes on.
fn parse_tokens(
    tokens: Vec<Spanned>,
    end: usize,
    version: XPathVersion,
    context: &StaticContext,
    derived: bool,
) -> XPathResult<Parsed> {
    // A token makes for a node of the tree at most, in a list that doubles as it grows.
    let nodes = tokens.len().saturating_mul(size_of::<Expr>());
    memory::reserve(nodes.saturating_mul(2))?;
    let mut parser = Parser::new(tokens, end, version, context);
    parser.derived = derived;
    let error = match parser.parse_whole() {
        Err(error) if error.is(XPathErrorCode::Xpst0081) => error,
        parsed => {
            return parsed.map(|expression| Parsed {
                expression,
                undeclared: parser.undeclared,
                held: Held::new(nodes.saturating_add(end)),
            });
        }
    };
    let mut parser = Parser::new(parser.tokens, end, version, context);
    parser.derived = derived;
    parser.unbound = Some(Vec::new());
    // Whatever else is wrong with the expression ends the pass; the first error is what counts.
    let _ = parser.parse_whole();
    Err(match parser.unbound {
        Some(prefixes) if !prefixes.is_empty() => error.with_unbound_prefixes(prefixes),
        _ => error,
    })
}

/// What the namespace that stands in for one of an unbound prefix starts with. XML allows it
/// nowhere, so no namespace of a document or of a static context starts so.
const STAND_IN: char = '\u{0}';

/// Whether `name` is one whose prefix is not bound.
fn is_stand_in(name: &ExpandedName) -> bool {
    name.namespace()
        .is_some_and(|namespace| namespace.starts_with(STAND_IN))
}

/// Parses a `SequenceType` on its own, for a host that declares types outside an expression.
///
/// # Errors
///
/// `XPST0003` when the text is not a sequence type or is followed by anything else, and the
/// static errors [`parse`] lists for the names inside it.
pub(crate) fn parse_type(source: &str, context: &StaticContext) -> XPathResult<SequenceType> {
    let tokens = tokenize_with_references(source, context.is_xquery_host_language())?;
    let mut parser = Parser::new(tokens, source.len(), XPathVersion::XPath31, context);
    let declared = parser.parse_sequence_type()?;
    if let Some(spanned) = parser.peek_spanned() {
        return Err(XPathError::syntax(
            spanned.offset,
            format!(
                "unexpected {} after a complete sequence type",
                spanned.token.describe()
            ),
        ));
    }
    Ok(declared)
}

/// How deeply one expression may nest inside another.
///
/// The grammar is parsed by recursive descent, so a parenthesized expression, a predicate or an
/// argument list re-enters the whole precedence chain and every level costs several stack
/// frames. Without a ceiling a few hundred bytes of `((((…1…))))` overflows the stack, which is
/// a process abort (`SIGABRT`) rather than a catchable Rust panic — so a host that compiles
/// externally supplied query text could not defend against it. This mirrors the evaluator's own
/// `XPDY0130` call-depth guard.
pub(crate) const MAX_NESTING_DEPTH: usize = 64;

pub(crate) struct Parser<'a> {
    tokens: Vec<Spanned>,
    index: usize,
    end: usize,
    pub(crate) version: XPathVersion,
    pub(crate) context: &'a StaticContext,
    scopes: Vec<ExpandedName>,
    /// How many expressions are currently open around the one being parsed.
    depth: usize,
    /// Whether the text is one a host derived ([`parse_derived`]).
    derived: bool,
    /// The prefixes found not to be bound, while [`parse_tokens`] looks for all of them.
    unbound: Option<Vec<String>>,
    /// What [`Parsed::undeclared`] will be.
    undeclared: Vec<ExpandedName>,
}

impl<'a> Parser<'a> {
    fn new(
        tokens: Vec<Spanned>,
        end: usize,
        version: XPathVersion,
        context: &'a StaticContext,
    ) -> Self {
        Self {
            tokens,
            index: 0,
            end,
            version,
            context,
            scopes: Vec::new(),
            depth: 0,
            derived: false,
            unbound: None,
            undeclared: Vec::new(),
        }
    }

    /// The expression that all the tokens make up.
    fn parse_whole(&mut self) -> XPathResult<Expr> {
        let expression = self.parse_expr()?;
        match self.peek_spanned() {
            Some(spanned) => Err(XPathError::syntax(
                spanned.offset,
                format!(
                    "unexpected {} after a complete expression",
                    spanned.token.describe()
                ),
            )),
            None => Ok(expression),
        }
    }

    /// Whether a step of a path is only what
    /// [XPath 1.0 §2.1](https://www.w3.org/TR/1999/REC-xpath-19991116/#section-Location-Steps) calls one.
    pub(crate) const fn has_only_location_steps(&self) -> bool {
        self.version.is_xpath_10() && !self.derived
    }

    // --- token plumbing ------------------------------------------------------------------

    pub(crate) fn peek_spanned(&self) -> Option<&Spanned> {
        self.tokens.get(self.index)
    }

    pub(crate) fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.index).map(|spanned| &spanned.token)
    }

    pub(crate) fn peek_at(&self, ahead: usize) -> Option<&Token> {
        self.tokens
            .get(self.index + ahead)
            .map(|spanned| &spanned.token)
    }

    pub(crate) fn offset(&self) -> usize {
        self.tokens
            .get(self.index)
            .map_or(self.end, |spanned| spanned.offset)
    }

    /// The offset of the token `ahead` positions on, if there is one.
    pub(crate) fn offset_at(&self, ahead: usize) -> Option<usize> {
        self.tokens
            .get(self.index + ahead)
            .map(|spanned| spanned.offset)
    }

    /// Whether the next `count` tokens are written with nothing between them.
    ///
    /// The lexer discards whitespace and comments, so a production the grammar marks `/* ws:
    /// explicit */` — `Wildcard` and `ArgumentPlaceholder` among them — has to be recognized by
    /// comparing offsets. `pre:*` and `pre :*` produce the same three tokens; only the first
    /// spells a single `Wildcard` token, and XPath 3.1 §A.2.4.1 says a comment "may not occur
    /// within a terminal symbol".
    pub(crate) fn tokens_are_adjacent(&self, count: usize) -> bool {
        let mut expected = match self.offset_at(0) {
            Some(offset) => offset,
            None => return false,
        };
        for ahead in 0..count {
            let (Some(offset), Some(token)) = (self.offset_at(ahead), self.peek_at(ahead)) else {
                return false;
            };
            if offset != expected {
                return false;
            }
            expected = offset + token.width();
        }
        true
    }

    pub(crate) fn advance(&mut self) {
        self.index += 1;
    }

    pub(crate) fn eat(&mut self, token: &Token) -> bool {
        if self.peek() == Some(token) {
            self.advance();
            return true;
        }
        false
    }

    pub(crate) fn expect(&mut self, token: &Token) -> XPathResult<()> {
        if self.eat(token) {
            return Ok(());
        }
        Err(self.unexpected(&format!("`{}`", token.spelling())))
    }

    /// Opens one level of grammatical nesting, refusing to go past [`MAX_NESTING_DEPTH`].
    ///
    /// # Errors
    ///
    /// `XPST0003` once the ceiling is reached, and `XPDY0130` when a host that has declared its
    /// stack has already used most of it.
    pub(crate) fn enter_nesting(&mut self) -> XPathResult<()> {
        if self.depth >= MAX_NESTING_DEPTH {
            return Err(XPathError::syntax(
                self.offset(),
                format!("the expression nests more than {MAX_NESTING_DEPTH} levels deep"),
            ));
        }
        crate::EvaluationLimits::check_stack()?;
        self.depth += 1;
        Ok(())
    }

    /// Closes one level of grammatical nesting.
    pub(crate) fn leave_nesting(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    pub(crate) fn unexpected(&self, wanted: &str) -> XPathError {
        let offset = self.offset();
        match self.peek() {
            Some(token) => XPathError::syntax(
                offset,
                format!("expected {wanted} but found {}", token.describe()),
            ),
            None => XPathError::syntax(
                offset,
                format!("expected {wanted} but the expression ends here"),
            ),
        }
    }

    /// Whether the next token is the name `word`.
    pub(crate) fn at_word(&self, word: &str) -> bool {
        matches!(self.peek(), Some(Token::Name(name)) if name == word)
    }

    /// Whether the token `ahead` positions on is the name `word`.
    pub(crate) fn at_word_ahead(&self, ahead: usize, word: &str) -> bool {
        matches!(self.peek_at(ahead), Some(Token::Name(name)) if name == word)
    }

    /// Consumes the next token when it is the name `word`.
    pub(crate) fn eat_word(&mut self, word: &str) -> bool {
        if self.at_word(word) {
            self.advance();
            return true;
        }
        false
    }

    pub(crate) fn expect_word(&mut self, word: &str) -> XPathResult<()> {
        if self.eat_word(word) {
            return Ok(());
        }
        Err(self.unexpected(&format!("`{word}`")))
    }

    /// Rejects a construct that does not exist in the version being compiled.
    pub(crate) fn require_version(&self, minimum: XPathVersion, what: &str) -> XPathResult<()> {
        if self.version.at_least(minimum) {
            return Ok(());
        }
        Err(XPathError::syntax(
            self.offset(),
            format!(
                "{what} was introduced in XPath {}, but this expression is compiled as {}",
                minimum.as_str(),
                self.version
            ),
        ))
    }

    // --- name resolution -----------------------------------------------------------------

    /// Reads an `EQName` and resolves it as an element or type name.
    pub(crate) fn parse_element_name(&mut self) -> XPathResult<ExpandedName> {
        self.parse_eqname(|context, lexical| context.resolve_element_name(lexical))
    }

    /// Reads an `EQName` and resolves it as an attribute or variable name.
    pub(crate) fn parse_unqualified_name(&mut self) -> XPathResult<ExpandedName> {
        self.parse_eqname(|context, lexical| context.resolve_unqualified_name(lexical))
    }

    /// Reads an `EQName` and resolves it as a function name.
    pub(crate) fn parse_function_name(&mut self) -> XPathResult<ExpandedName> {
        self.parse_eqname(|context, lexical| context.resolve_function_name(lexical))
    }

    fn parse_eqname(
        &mut self,
        resolve: impl Fn(&StaticContext, &str) -> XPathResult<ExpandedName>,
    ) -> XPathResult<ExpandedName> {
        let offset = self.offset();
        match self.peek().cloned() {
            Some(Token::Name(lexical)) => {
                self.advance();
                let resolved = resolve(self.context, &lexical);
                self.or_stand_in(resolved, &lexical, offset)
            }
            Some(Token::BracedName { uri, local }) => {
                self.require_version(XPathVersion::XPath30, "a `Q{uri}local` name")?;
                self.advance();
                // XQuery 3.1 §4.1 / XPath 3.1 §2.1.1 reserve the namespace of the `xmlns`
                // attributes: no name may be in it, however it is written. A braced URI literal
                // is the one spelling that could name it without a namespace declaration, and
                // whitespace normalization does not save it (`eqname-910`).
                if uri == XMLNS_NAMESPACE {
                    return Err(XPathError::new(
                        XPathErrorCode::Xqst0070,
                        format!("`{uri}` may not be used as the namespace of a name"),
                    )
                    .at(offset));
                }
                let namespace = (!uri.is_empty()).then_some(uri);
                Ok(ExpandedName::new(namespace, local))
            }
            _ => Err(self.unexpected("a name")),
        }
    }

    /// `resolved`, the outcome of resolving `lexical`, which starts at `offset` — or, while the
    /// unbound prefixes are being looked for, a name in a namespace that stands in for the one
    /// its prefix lacks.
    fn or_stand_in(
        &mut self,
        resolved: XPathResult<ExpandedName>,
        lexical: &str,
        offset: usize,
    ) -> XPathResult<ExpandedName> {
        resolved.or_else(|error| match (&mut self.unbound, lexical.split_once(':')) {
            (Some(unbound), Some((prefix, local))) if error.is(XPathErrorCode::Xpst0081) => {
                if !unbound.iter().any(|known| known == prefix) {
                    unbound.push(prefix.to_owned());
                }
                Ok(ExpandedName::new(
                    Some(format!("{STAND_IN}{prefix}")),
                    local,
                ))
            }
            _ => Err(error.at(offset)),
        })
    }

    // --- variable scoping ----------------------------------------------------------------

    fn push_scope(&mut self, name: ExpandedName) {
        self.scopes.push(name);
    }

    fn pop_scopes(&mut self, count: usize) {
        self.scopes.truncate(self.scopes.len() - count);
    }

    fn check_variable(&mut self, name: &ExpandedName, offset: usize) -> XPathResult<()> {
        if is_stand_in(name)
            // The innermost first: a variable is mostly used close to where it is bound.
            || self.scopes.iter().rev().any(|scope| scope == name)
            || self.context.has_variable(name)
        {
            return Ok(());
        }
        if self.context.allows_undeclared_variables() {
            if !self.undeclared.contains(name) {
                self.undeclared.push(name.clone());
            }
            return Ok(());
        }
        Err(XPathError::new(
            XPathErrorCode::Xpst0008,
            format!("the variable `${name}` is not in scope"),
        )
        .at(offset))
    }

    // --- productions ---------------------------------------------------------------------

    /// `Expr ::= ExprSingle ("," ExprSingle)*`
    pub(crate) fn parse_expr(&mut self) -> XPathResult<Expr> {
        let first = self.parse_expr_single()?;
        if self.peek() != Some(&Token::Comma) {
            return Ok(first);
        }
        self.require_version(XPathVersion::XPath20, "the sequence operator `,`")?;
        let mut items = vec![first];
        while self.eat(&Token::Comma) {
            items.push(self.parse_expr_single()?);
        }
        Ok(Expr::Sequence(items))
    }

    /// `ExprSingle ::= ForExpr | LetExpr | QuantifiedExpr | IfExpr | OrExpr`
    ///
    /// Every recursive re-entry into the grammar — a parenthesized expression, a predicate, an
    /// argument, a branch of `if` — passes through here, which makes it the one place the
    /// nesting depth has to be counted.
    pub(crate) fn parse_expr_single(&mut self) -> XPathResult<Expr> {
        self.enter_nesting()?;
        let parsed = self.parse_expr_single_inner();
        self.leave_nesting();
        parsed
    }

    fn parse_expr_single_inner(&mut self) -> XPathResult<Expr> {
        if self.at_word("for") && matches!(self.peek_at(1), Some(Token::Dollar)) {
            return self.parse_for_or_let(false);
        }
        if self.at_word("let") && matches!(self.peek_at(1), Some(Token::Dollar)) {
            return self.parse_for_or_let(true);
        }
        if (self.at_word("some") || self.at_word("every"))
            && matches!(self.peek_at(1), Some(Token::Dollar))
        {
            return self.parse_quantified();
        }
        if self.at_word("if") && matches!(self.peek_at(1), Some(Token::LeftParen)) {
            return self.parse_if();
        }
        self.parse_operators(Level::Or)
    }

    fn parse_for_or_let(&mut self, is_let: bool) -> XPathResult<Expr> {
        if is_let {
            self.require_version(XPathVersion::XPath30, "a `let` expression")?;
        } else {
            self.require_version(XPathVersion::XPath20, "a `for` expression")?;
        }
        self.advance();
        let mut bindings = Vec::new();
        loop {
            self.expect(&Token::Dollar)?;
            let name = self.parse_unqualified_name()?;
            if is_let {
                self.expect(&Token::Assign)?;
            } else {
                self.expect_word("in")?;
            }
            let value = self.parse_expr_single()?;
            // A `for` binding is visible to the following bindings and to the body; a `let`
            // binding likewise. Both are pushed as soon as their value expression is parsed.
            self.push_scope(name.clone());
            bindings.push(VarBinding { name, value });
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect_word("return")?;
        let body = Box::new(self.parse_expr_single()?);
        self.pop_scopes(bindings.len());
        Ok(if is_let {
            Expr::Let { bindings, body }
        } else {
            Expr::For { bindings, body }
        })
    }

    fn parse_quantified(&mut self) -> XPathResult<Expr> {
        self.require_version(XPathVersion::XPath20, "a quantified expression")?;
        let every = self.at_word("every");
        self.advance();
        let mut bindings = Vec::new();
        loop {
            self.expect(&Token::Dollar)?;
            let name = self.parse_unqualified_name()?;
            self.expect_word("in")?;
            let value = self.parse_expr_single()?;
            self.push_scope(name.clone());
            bindings.push(VarBinding { name, value });
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect_word("satisfies")?;
        let satisfies = Box::new(self.parse_expr_single()?);
        self.pop_scopes(bindings.len());
        Ok(Expr::Quantified {
            every,
            bindings,
            satisfies,
        })
    }

    fn parse_if(&mut self) -> XPathResult<Expr> {
        self.require_version(XPathVersion::XPath20, "a conditional expression")?;
        self.advance();
        self.expect(&Token::LeftParen)?;
        let condition = Box::new(self.parse_expr()?);
        self.expect(&Token::RightParen)?;
        self.expect_word("then")?;
        let then_branch = Box::new(self.parse_expr_single()?);
        self.expect_word("else")?;
        let else_branch = Box::new(self.parse_expr_single()?);
        Ok(Expr::If {
            condition,
            then_branch,
            else_branch,
        })
    }

    /// The operators between `OrExpr` and `ArrowExpr`, by precedence climbing: an operand, and
    /// then every operator that binds at least as tightly as `minimum`.
    ///
    /// The grammar has a production for each level, and a function for each would put fourteen
    /// frames on the stack for every parenthesis, whether an operator is there or not. An
    /// operand with no operator behind it, which is what most levels of nesting have, returns
    /// from here without the frame that builds the operators.
    fn parse_operators(&mut self, minimum: Level) -> XPathResult<Expr> {
        let left = self.parse_unary()?;
        if self.peek_operator().is_none() {
            return Ok(left);
        }
        self.parse_operators_after(left, minimum)
    }

    /// The operators behind `left`, their right operands included.
    #[inline(never)]
    fn parse_operators_after(&mut self, mut left: Expr, minimum: Level) -> XPathResult<Expr> {
        // What an operator builds is an expression of that operator's level, so none that binds
        // more tightly can take it as its left operand; nor can the operator itself where the
        // grammar has it only once.
        let mut binds_below = Level::Unary;
        while let Some(operator) = self.peek_operator() {
            let level = operator.level(self.version);
            if level < minimum || level >= binds_below {
                break;
            }
            left = self.parse_operator(operator, left)?;
            binds_below = if level.repeats(self.version) {
                level.next()
            } else {
                level
            };
        }
        Ok(left)
    }

    /// One operator, which the parser is at, with the operand on its right.
    fn parse_operator(&mut self, operator: Operator, left: Expr) -> XPathResult<Expr> {
        if let Some((minimum, what)) = operator.since() {
            self.require_version(minimum, what)?;
        }
        if operator == Operator::Binary(BinaryOp::Union) && self.at_word("union") {
            self.require_version(XPathVersion::XPath20, "the operator `union`")?;
        }
        self.advance();
        let next = operator.level(self.version).next();
        match operator {
            Operator::Or => {
                let right = self.parse_operators(next)?;
                Ok(Expr::Or(Box::new(left), Box::new(right)))
            }
            Operator::And => {
                let right = self.parse_operators(next)?;
                Ok(Expr::And(Box::new(left), Box::new(right)))
            }
            Operator::General(op) => {
                let right = self.parse_operators(next)?;
                Ok(Expr::General {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                })
            }
            Operator::Node(op) => {
                let right = self.parse_operators(next)?;
                Ok(Expr::Node {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                })
            }
            Operator::Value(op) => {
                let right = self.parse_operators(next)?;
                Ok(Expr::Value {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                })
            }
            Operator::Binary(op) => {
                // `UnionExpr ::= PathExpr | UnionExpr '|' PathExpr` (XPath 1.0 §3.3).
                let right = if op == BinaryOp::Union && self.version.is_xpath_10() {
                    self.parse_path()?
                } else {
                    self.parse_operators(next)?
                };
                Ok(Expr::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                })
            }
            Operator::InstanceOf => {
                self.advance();
                let required = self.parse_sequence_type()?;
                Ok(Expr::InstanceOf(Box::new(left), required))
            }
            Operator::TreatAs => {
                self.advance();
                let required = self.parse_sequence_type()?;
                Ok(Expr::TreatAs(Box::new(left), required))
            }
            Operator::CastableAs => {
                self.advance();
                self.parse_castable_target(left)
            }
            Operator::CastAs => {
                self.advance();
                self.parse_cast_as_target(left)
            }
            Operator::Arrow => self.parse_arrow_application(left),
        }
    }

    /// The operator the parser is at, if it is at one.
    fn peek_operator(&self) -> Option<Operator> {
        let operator = match self.peek()? {
            Token::Equal => Operator::General(GeneralOp::Equal),
            Token::NotEqual => Operator::General(GeneralOp::NotEqual),
            Token::Less => Operator::General(GeneralOp::Less),
            Token::LessEqual => Operator::General(GeneralOp::LessEqual),
            Token::Greater => Operator::General(GeneralOp::Greater),
            Token::GreaterEqual => Operator::General(GeneralOp::GreaterEqual),
            Token::Precedes => Operator::Node(NodeOp::Precedes),
            Token::Follows => Operator::Node(NodeOp::Follows),
            Token::Concat => Operator::Binary(BinaryOp::Concat),
            Token::Plus => Operator::Binary(BinaryOp::Add),
            Token::Minus => Operator::Binary(BinaryOp::Subtract),
            Token::Star => Operator::Binary(BinaryOp::Multiply),
            Token::Pipe => Operator::Binary(BinaryOp::Union),
            Token::Arrow => Operator::Arrow,
            Token::Name(name) => match name.as_str() {
                "or" => Operator::Or,
                "and" => Operator::And,
                "is" => Operator::Node(NodeOp::Is),
                "eq" => Operator::Value(ValueOp::Equal),
                "ne" => Operator::Value(ValueOp::NotEqual),
                "lt" => Operator::Value(ValueOp::Less),
                "le" => Operator::Value(ValueOp::LessEqual),
                "gt" => Operator::Value(ValueOp::Greater),
                "ge" => Operator::Value(ValueOp::GreaterEqual),
                "to" => Operator::Binary(BinaryOp::Range),
                "div" => Operator::Binary(BinaryOp::Divide),
                "mod" => Operator::Binary(BinaryOp::Modulus),
                "idiv" => Operator::Binary(BinaryOp::IntegerDivide),
                "union" => Operator::Binary(BinaryOp::Union),
                "intersect" => Operator::Binary(BinaryOp::Intersect),
                "except" => Operator::Binary(BinaryOp::Except),
                "instance" if self.at_word_ahead(1, "of") => Operator::InstanceOf,
                "treat" if self.at_word_ahead(1, "as") => Operator::TreatAs,
                "castable" if self.at_word_ahead(1, "as") => Operator::CastableAs,
                "cast" if self.at_word_ahead(1, "as") => Operator::CastAs,
                _ => return None,
            },
            _ => return None,
        };
        Some(operator)
    }

    /// `CastableExpr ::= CastExpr ( "castable" "as" SingleType )?`, from the type on.
    fn parse_castable_target(&mut self, left: Expr) -> XPathResult<Expr> {
        Ok(match self.parse_cast_target()? {
            CastTarget::Single(target) => Expr::Castable(Box::new(left), target),
            CastTarget::List(target) => Expr::CastableList(Box::new(left), target),
            // XPath 3.1 §19.3: a value is castable to a union type when it is already an
            // instance of one of its member types, or castable to one of them. `xs:double`
            // is the widest of `xs:numeric`'s three members and the one its cast produces.
            CastTarget::Numeric(optional) => Expr::Or(
                Box::new(Expr::InstanceOf(
                    Box::new(left.clone()),
                    numeric_sequence_type(optional),
                )),
                Box::new(Expr::Castable(
                    Box::new(left),
                    SingleType::new(AtomicType::Double, optional),
                )),
            ),
        })
    }

    /// `CastExpr ::= ArrowExpr ( "cast" "as" SingleType )?`, from the type on.
    fn parse_cast_as_target(&mut self, left: Expr) -> XPathResult<Expr> {
        Ok(match self.parse_cast_target()? {
            CastTarget::Single(target) => Expr::Cast(Box::new(left), target),
            CastTarget::List(target) => Expr::CastList(Box::new(left), target),
            // Casting to the union type `xs:numeric` leaves a value that is already one of
            // its member types — or a subtype, so `xs:short(256)` stays an `xs:short` —
            // untouched, and otherwise casts to `xs:double`.
            CastTarget::Numeric(optional) => Expr::If {
                condition: Box::new(Expr::InstanceOf(
                    Box::new(left.clone()),
                    numeric_sequence_type(optional),
                )),
                then_branch: Box::new(left.clone()),
                else_branch: Box::new(Expr::Cast(
                    Box::new(left),
                    SingleType::new(AtomicType::Double, optional),
                )),
            },
        })
    }

    fn parse_arrow_application(&mut self, operand: Expr) -> XPathResult<Expr> {
        match self.peek() {
            Some(Token::Dollar) => {
                self.advance();
                let offset = self.offset();
                let name = self.parse_unqualified_name()?;
                self.check_variable(&name, offset)?;
                let arguments = self.parse_argument_list()?;
                Ok(dynamic_call(Expr::VarRef(name), operand, arguments))
            }
            Some(Token::LeftParen) => {
                self.advance();
                let target = self.parse_expr()?;
                self.expect(&Token::RightParen)?;
                let arguments = self.parse_argument_list()?;
                Ok(dynamic_call(target, operand, arguments))
            }
            _ => {
                let offset = self.offset();
                let name = self.parse_function_name()?;
                let arguments = self.parse_argument_list()?;
                let mut full = vec![Some(operand)];
                full.extend(arguments);
                self.build_static_call(name, full, offset)
            }
        }
    }

    /// `UnaryExpr ::= ("-" | "+")* ValueExpr`
    ///
    /// [XPath 1.0 §3.5](https://www.w3.org/TR/1999/REC-xpath-19991116/#numbers) has
    /// `UnaryExpr ::= UnionExpr | '-' UnaryExpr` instead: `|` binds more tightly than the sign, so
    /// `- a | b` is the negation of a union there, and cannot have a signed operand.
    fn parse_unary(&mut self) -> XPathResult<Expr> {
        if matches!(self.peek(), Some(Token::Minus | Token::Plus)) {
            return self.parse_signed();
        }
        self.parse_simple_map()
    }

    #[inline(never)]
    fn parse_signed(&mut self) -> XPathResult<Expr> {
        let mut negate = false;
        let mut signed = false;
        loop {
            match self.peek() {
                Some(Token::Minus) => {
                    negate = !negate;
                    signed = true;
                    self.advance();
                }
                Some(Token::Plus) => {
                    self.require_version(XPathVersion::XPath20, "unary `+`")?;
                    signed = true;
                    self.advance();
                }
                _ => break,
            }
        }
        let mut operand = self.parse_simple_map()?;
        if !signed {
            return Ok(operand);
        }
        if self.version.is_xpath_10() {
            while self.eat(&Token::Pipe) {
                let right = self.parse_path()?;
                operand = Expr::Binary {
                    op: BinaryOp::Union,
                    left: Box::new(operand),
                    right: Box::new(right),
                };
            }
        }
        Ok(Expr::Unary {
            negate,
            operand: Box::new(operand),
        })
    }

    /// `SimpleMapExpr ::= PathExpr ("!" PathExpr)*`
    fn parse_simple_map(&mut self) -> XPathResult<Expr> {
        let left = self.parse_path()?;
        if self.peek() != Some(&Token::Bang) {
            return Ok(left);
        }
        self.parse_simple_map_after(left)
    }

    #[inline(never)]
    fn parse_simple_map_after(&mut self, mut left: Expr) -> XPathResult<Expr> {
        while self.peek() == Some(&Token::Bang) {
            self.require_version(XPathVersion::XPath30, "the simple map operator `!`")?;
            self.advance();
            let right = self.parse_path()?;
            left = Expr::SimpleMap(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    // --- primary expressions -------------------------------------------------------------

    /// `PostfixExpr ::= PrimaryExpr (Predicate | ArgumentList | Lookup)*`
    pub(crate) fn parse_postfix(&mut self) -> XPathResult<Expr> {
        let expression = self.parse_primary()?;
        match self.peek() {
            Some(Token::LeftBracket | Token::LeftParen | Token::Question) => {
                self.parse_postfix_after(expression)
            }
            _ => Ok(expression),
        }
    }

    #[inline(never)]
    fn parse_postfix_after(&mut self, mut expression: Expr) -> XPathResult<Expr> {
        loop {
            match self.peek() {
                Some(Token::LeftBracket) => {
                    self.advance();
                    let predicate = self.parse_expr()?;
                    self.expect(&Token::RightBracket)?;
                    expression = Expr::Filter(Box::new(expression), Box::new(predicate));
                }
                Some(Token::LeftParen) => {
                    self.require_version(XPathVersion::XPath30, "a dynamic function call")?;
                    let arguments = self.parse_argument_list()?;
                    expression = Expr::DynamicCall {
                        target: Box::new(expression),
                        arguments,
                    };
                }
                Some(Token::Question) => {
                    self.require_version(XPathVersion::XPath31, "the lookup operator `?`")?;
                    self.advance();
                    let key = self.parse_key_specifier()?;
                    expression = Expr::Lookup {
                        base: Some(Box::new(expression)),
                        key,
                    };
                }
                _ => return Ok(expression),
            }
        }
    }

    /// `PrimaryExpr ::= Literal | VarRef | ParenthesizedExpr | ContextItemExpr | FunctionCall
    ///                | FunctionItemExpr | MapConstructor | ArrayConstructor | UnaryLookup`
    fn parse_primary(&mut self) -> XPathResult<Expr> {
        match self.peek() {
            Some(Token::LeftParen) => self.parse_parenthesized(),
            Some(Token::Name(_)) => self.parse_named_primary(),
            Some(Token::LeftBracket) => self.parse_square_array(),
            _ => self.parse_simple_primary(),
        }
    }

    /// `ParenthesizedExpr ::= "(" Expr? ")"`
    fn parse_parenthesized(&mut self) -> XPathResult<Expr> {
        self.expect(&Token::LeftParen)?;
        if self.peek() == Some(&Token::RightParen) {
            if !self.derived {
                self.require_version(XPathVersion::XPath20, "the empty sequence `()`")?;
            }
            self.advance();
            return Ok(Expr::empty_sequence());
        }
        let inner = self.parse_expr()?;
        self.expect(&Token::RightParen)?;
        Ok(inner)
    }

    /// `SquareArrayConstructor ::= "[" (ExprSingle ("," ExprSingle)*)? "]"`
    fn parse_square_array(&mut self) -> XPathResult<Expr> {
        self.require_version(XPathVersion::XPath31, "an array constructor")?;
        self.advance();
        let mut members = Vec::new();
        if !self.eat(&Token::RightBracket) {
            loop {
                members.push(self.parse_expr_single()?);
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            self.expect(&Token::RightBracket)?;
        }
        Ok(Expr::ArrayConstructor {
            curly: false,
            members,
        })
    }

    /// The primary expressions that are a token or two, and the unary lookup.
    #[inline(never)]
    fn parse_simple_primary(&mut self) -> XPathResult<Expr> {
        let offset = self.offset();
        match self.peek().cloned() {
            Some(Token::Integer(text)) => {
                self.advance();
                Ok(self.numeric_expression(AtomicType::Integer, &text, offset)?)
            }
            Some(Token::Decimal(text)) => {
                self.advance();
                Ok(Expr::Literal(self.numeric_literal(
                    AtomicType::Decimal,
                    &text,
                    offset,
                )?))
            }
            Some(Token::Double(text)) => {
                self.advance();
                Ok(Expr::Literal(self.numeric_literal(
                    AtomicType::Double,
                    &text,
                    offset,
                )?))
            }
            Some(Token::Str(text)) => {
                self.advance();
                Ok(Expr::Literal(AtomicValue::string(text)))
            }
            Some(Token::Dollar) => {
                self.advance();
                let offset = self.offset();
                let name = self.parse_unqualified_name()?;
                self.check_variable(&name, offset)?;
                Ok(Expr::VarRef(name))
            }
            Some(Token::Dot) => {
                self.advance();
                Ok(Expr::ContextItem)
            }
            Some(Token::Question) => {
                self.require_version(XPathVersion::XPath31, "the lookup operator `?`")?;
                self.advance();
                let key = self.parse_key_specifier()?;
                Ok(Expr::Lookup { base: None, key })
            }
            Some(Token::BracedName { .. }) => {
                let name = self.parse_function_name()?;
                self.parse_call_or_reference(name, offset)
            }
            _ => Err(self.unexpected("an expression")),
        }
    }

    fn parse_named_primary(&mut self) -> XPathResult<Expr> {
        let offset = self.offset();
        let Some(Token::Name(name)) = self.peek() else {
            return Err(self.unexpected("a name"));
        };
        // `function` only becomes a keyword with the inline function expressions of XPath 3.0;
        // before that it is an ordinary function name, so `function()` is a call to a function
        // that does not exist (`XPST0017`), not a malformed inline function.
        if name == "function"
            && self.version.has_function_items()
            && matches!(self.peek_at(1), Some(Token::LeftParen))
        {
            return self.parse_inline_function();
        }
        if name == "map" && matches!(self.peek_at(1), Some(Token::LeftBrace)) {
            return self.parse_map_constructor();
        }
        if name == "array" && matches!(self.peek_at(1), Some(Token::LeftBrace)) {
            return self.parse_curly_array();
        }
        // A reserved function name is reserved in a *named function reference* too: XPath 3.1
        // §3.1.6 forbids `if#0` and `element#1` exactly as it forbids `if(…)`.
        if is_reserved_function_name(name, self.version)
            && matches!(self.peek_at(1), Some(Token::LeftParen | Token::Hash))
        {
            return Err(XPathError::syntax(
                offset,
                format!("`{name}` is a reserved function name and cannot be called"),
            ));
        }
        let resolved = self.parse_function_name()?;
        self.parse_call_or_reference(resolved, offset)
    }

    fn parse_call_or_reference(&mut self, name: ExpandedName, offset: usize) -> XPathResult<Expr> {
        if self.peek() == Some(&Token::Hash) {
            return self.parse_function_reference(name, offset);
        }
        if self.peek() == Some(&Token::LeftParen) {
            let arguments = self.parse_argument_list()?;
            return self.build_static_call(name, arguments, offset);
        }
        Err(XPathError::syntax(
            offset,
            format!("the name `{name}` is used where an expression is expected"),
        ))
    }

    /// `NamedFunctionRef ::= EQName "#" IntegerLiteral`, from the `#` on.
    #[inline(never)]
    fn parse_function_reference(&mut self, name: ExpandedName, offset: usize) -> XPathResult<Expr> {
        self.require_version(XPathVersion::XPath30, "a named function reference")?;
        self.advance();
        let arity_offset = self.offset();
        let Some(Token::Integer(text)) = self.peek().cloned() else {
            return Err(self.unexpected("an arity"));
        };
        self.advance();
        // `NamedFunctionRef ::= EQName "#" IntegerLiteral`, and an `IntegerLiteral` is an
        // unbounded `xs:integer`: `fn:concat#340282366920938463463374607431768211456` is
        // *syntactically* a named function reference, not a syntax error. No function item
        // of that arity can be built, and F&O 3.1 gives an out-of-range numeric value its
        // own code — `FOAR0002`, which is what the suite accepts here.
        let arity: usize = text.parse().map_err(|_| {
            if text.chars().all(|digit| digit.is_ascii_digit()) {
                XPathError::new(
                    XPathErrorCode::Foar0002,
                    format!(
                        "the arity {text} is larger than any function item this processor \
                             can build"
                    ),
                )
                .at(arity_offset)
            } else {
                XPathError::syntax(arity_offset, format!("`{text}` is not a valid arity"))
            }
        })?;
        self.check_function_exists(&name, arity, offset, false)?;
        Ok(Expr::NamedFunctionRef { name, arity })
    }

    fn build_static_call(
        &mut self,
        name: ExpandedName,
        arguments: Vec<Option<Expr>>,
        offset: usize,
    ) -> XPathResult<Expr> {
        let complete = arguments.iter().all(Option::is_some);
        self.check_function_exists(&name, arguments.len(), offset, complete)?;
        if arguments.iter().any(Option::is_none) {
            self.require_version(XPathVersion::XPath30, "a partial function application")?;
            return Ok(Expr::PartialCall { name, arguments });
        }
        Ok(Expr::FunctionCall {
            name,
            arguments: arguments.into_iter().flatten().collect(),
        })
    }

    /// `ArgumentList ::= "(" (Argument ("," Argument)*)? ")"`, with `?` placeholders.
    fn parse_argument_list(&mut self) -> XPathResult<Vec<Option<Expr>>> {
        self.expect(&Token::LeftParen)?;
        let mut arguments = Vec::new();
        if self.eat(&Token::RightParen) {
            return Ok(arguments);
        }
        loop {
            if self.peek() == Some(&Token::Question)
                && matches!(self.peek_at(1), Some(Token::Comma | Token::RightParen))
            {
                self.require_version(XPathVersion::XPath30, "an argument placeholder `?`")?;
                self.advance();
                arguments.push(None);
            } else {
                arguments.push(Some(self.parse_expr_single()?));
            }
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(&Token::RightParen)?;
        Ok(arguments)
    }

    fn parse_key_specifier(&mut self) -> XPathResult<KeySpecifier> {
        match self.peek().cloned() {
            // `KeySpecifier ::= NCName | IntegerLiteral | ParenthesizedExpr | "*"`: the name form
            // is an `NCName`, so a lexical `QName` such as `?xs:integer` is a syntax error rather
            // than a lookup of the key `xs:integer`.
            Some(Token::Name(name)) => {
                let offset = self.offset();
                self.advance();
                if !is_ncname(&name) {
                    return Err(XPathError::syntax(
                        offset,
                        format!("a lookup key must be an NCName, and `{name}` is not"),
                    ));
                }
                Ok(KeySpecifier::Name(name))
            }
            Some(Token::Integer(text)) => {
                let offset = self.offset();
                self.advance();
                let value: i64 = text.parse().map_err(|_| {
                    XPathError::syntax(offset, format!("`{text}` is not a valid lookup key"))
                })?;
                Ok(KeySpecifier::Integer(value))
            }
            Some(Token::Star) => {
                self.advance();
                Ok(KeySpecifier::Wildcard)
            }
            Some(Token::LeftParen) => {
                self.advance();
                if self.eat(&Token::RightParen) {
                    return Ok(KeySpecifier::Computed(Box::new(Expr::empty_sequence())));
                }
                let inner = self.parse_expr()?;
                self.expect(&Token::RightParen)?;
                Ok(KeySpecifier::Computed(Box::new(inner)))
            }
            _ => Err(self.unexpected("a lookup key")),
        }
    }

    fn parse_inline_function(&mut self) -> XPathResult<Expr> {
        self.require_version(XPathVersion::XPath30, "an inline function expression")?;
        self.advance();
        self.expect(&Token::LeftParen)?;
        let mut parameters = Vec::new();
        if !self.eat(&Token::RightParen) {
            loop {
                self.expect(&Token::Dollar)?;
                let name = self.parse_unqualified_name()?;
                let declared = if self.at_word("as") {
                    self.advance();
                    Some(self.parse_sequence_type()?)
                } else {
                    None
                };
                parameters.push((name, declared));
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            self.expect(&Token::RightParen)?;
        }
        // XPath 3.1 §3.1.7: "the parameters of an inline function expression must have distinct
        // names, or a static error [err:XQST0039] is raised".
        for (index, (name, _)) in parameters.iter().enumerate() {
            if parameters[..index].iter().any(|(seen, _)| seen == name) {
                return Err(XPathError::new(
                    XPathErrorCode::Xqst0039,
                    format!("the parameter `${name}` is declared twice"),
                )
                .at(self.offset()));
            }
        }
        let result = if self.at_word("as") {
            self.advance();
            Some(self.parse_sequence_type()?)
        } else {
            None
        };
        for (name, _) in &parameters {
            self.push_scope(name.clone());
        }
        self.expect(&Token::LeftBrace)?;
        // XPath 3.0 spelled the body `EnclosedExpr ::= "{" Expr "}"`, so an empty one was a
        // syntax error; 3.1 relaxed it to `"{" Expr? "}"` and made `function(){}` the empty
        // sequence. QT3 pins both readings — `inline-fn-006` (`XP30`) against `inline-fn-007`
        // (`XP31+`), and `FunctionCall-044` against `-045`.
        let body = if self.peek() == Some(&Token::RightBrace) {
            if !self.version.at_least(XPathVersion::XPath31) {
                return Err(self.unexpected("an expression as the function's body"));
            }
            Expr::empty_sequence()
        } else {
            self.parse_expr()?
        };
        self.expect(&Token::RightBrace)?;
        self.pop_scopes(parameters.len());
        Ok(Expr::InlineFunction(Arc::new(InlineFunction {
            parameters,
            result,
            body,
        })))
    }

    fn parse_map_constructor(&mut self) -> XPathResult<Expr> {
        self.require_version(XPathVersion::XPath31, "a map constructor")?;
        self.advance();
        self.expect(&Token::LeftBrace)?;
        let mut entries = Vec::new();
        if self.eat(&Token::RightBrace) {
            return Ok(Expr::MapConstructor(entries));
        }
        loop {
            let key = self.parse_expr_single()?;
            self.expect(&Token::Colon)?;
            let value = self.parse_expr_single()?;
            entries.push((key, value));
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(&Token::RightBrace)?;
        Ok(Expr::MapConstructor(entries))
    }

    fn parse_curly_array(&mut self) -> XPathResult<Expr> {
        self.require_version(XPathVersion::XPath31, "an array constructor")?;
        self.advance();
        self.expect(&Token::LeftBrace)?;
        if self.eat(&Token::RightBrace) {
            return Ok(Expr::ArrayConstructor {
                curly: true,
                members: Vec::new(),
            });
        }
        let inner = self.parse_expr()?;
        self.expect(&Token::RightBrace)?;
        Ok(Expr::ArrayConstructor {
            curly: true,
            members: vec![inner],
        })
    }

    /// A numeric literal as an *expression*: one whose lexical form is well-formed but whose
    /// value this implementation cannot hold becomes a [`Expr::Deferred`] `FOAR0002`, so that a
    /// `try`/`catch` around it sees the overflow the specification describes.
    fn numeric_expression(
        &self,
        atomic_type: AtomicType,
        text: &str,
        offset: usize,
    ) -> XPathResult<Expr> {
        match self.numeric_literal(atomic_type, text, offset) {
            Ok(value) => Ok(Expr::Literal(value)),
            Err(error) if text.chars().all(|c| c.is_ascii_digit()) => {
                let _ = error;
                Ok(Expr::Deferred {
                    code: XPathErrorCode::Foar0002,
                    message: format!("the integer literal `{text}` overflows xs:integer"),
                })
            }
            Err(error) => Err(error),
        }
    }

    fn numeric_literal(
        &self,
        atomic_type: AtomicType,
        text: &str,
        offset: usize,
    ) -> XPathResult<AtomicValue> {
        // XPath 1.0 has exactly one numeric type, and it is the IEEE double. The XPath 1.0
        // compatibility mode of later versions leaves the type of a literal as it is.
        let effective = if self.version.is_xpath_10() && !self.context.has_exponent_numbers() {
            AtomicType::Double
        } else {
            atomic_type
        };
        AtomicValue::parse(effective, text)
            .map_err(|error| XPathError::syntax(offset, error.message().to_owned()))
    }

    /// `XPST0017` unless `name#arity` is in scope — or, for a complete static call (`deferrable`),
    /// unless the host binds the call to an [`crate::UnknownFunctionFallback`], whose error is
    /// then raised only if the call is evaluated. A named function reference or a partial
    /// application denotes the function item itself, so for those the function has to exist now.
    fn check_function_exists(
        &self,
        name: &ExpandedName,
        arity: usize,
        offset: usize,
        deferrable: bool,
    ) -> XPathResult<()> {
        if is_stand_in(name) || crate::builtins::is_known(self.context, name, arity, self.version) {
            return Ok(());
        }
        if deferrable
            && self
                .context
                .unknown_function_fallback(name, arity)
                .is_some()
        {
            return Ok(());
        }
        Err(XPathError::new(
            XPathErrorCode::Xpst0017,
            format!("no function `{name}` of arity {arity} is in scope"),
        )
        .at(offset))
    }
}

fn dynamic_call(target: Expr, operand: Expr, arguments: Vec<Option<Expr>>) -> Expr {
    let mut full = vec![Some(operand)];
    full.extend(arguments);
    Expr::DynamicCall {
        target: Box::new(target),
        arguments: full,
    }
}
