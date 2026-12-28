//! The equivalent expression of a pattern alternative the step chain does not model — one that
//! uses `intersect` or `except`, or a parenthesized pattern as a step.
//!
//! [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics) defines such a pattern by
//! the expression that "takes the same lexical form as the Pattern as written", with one
//! adjustment: in every `PathExprP` that is a `RelativePathExprP`, wherever it stands — the whole
//! pattern, an operand of `intersect` or `except`, the inside of a parenthesized step — the first
//! step takes a widened axis. A `child` step becomes `child-or-top`, which at a parentless
//! element, text node, comment or processing instruction selects that node itself as well as the
//! children; an `attribute` or `namespace` step likewise selects a parentless attribute or
//! namespace node itself; and `document-node(…)` written without an axis takes the `self` axis.
//!
//! Those axes cannot be written in XPath, so a widened step is written as the union of two
//! steps: the `self` step the widened axis takes at a parentless node, and the step as written.
//! Each keeps its own predicates, so the positions a predicate counts are the ones of the axis it
//! applies to — the node alone at the top, the siblings below it. A predicate on a parenthesized
//! step counts the same way: the parentless node is a sequence of its own, and the nodes below
//! it are counted among their siblings — the reading the specification gives `para[1]`, "any
//! para element that is the first para child of its parent, or a para element that has no
//! parent". Such a step is written twice, in two *worlds* ([`World`]) whose selections are
//! united: once with the widened first steps of the paths it holds taking the parentless node,
//! once with them taking what is below the context node. So `(para | note)[1]` matches a
//! parentless `para` and the first `para` or `note` child of a parent, as `para[1]` does. In the
//! top world only a path whose first step is widened selects anything — the parentless node
//! itself, and what the steps after it select from there; any other path selects nodes below the
//! context node or elsewhere, which are counted in the world below: from an element with an `i`
//! attribute, `(@i | self::node()/b)[1]` selects the attribute alone, as the expression does.
//! From a node that is not parentless the top world is empty, and the step is written for the
//! world below alone.
//!
//! The pattern matches a node `N` when `root(N)//(EE)` selects `N`, which is to say when `EE`
//! selects `N` from some node `X` of `root(N)//.`. Where `X` need be looked for depends on the
//! pattern ([`Domain`]).

use super::focus;
use crate::compile::{StaticEnv, collapse_xml_whitespace};
use crate::error::XsltResult;
use crate::pattern30::{FORWARD_AXES, Token, lexemes, outer_function_local};
use oxixml_xpath::XPathVersion;
use oxixml_xpath::ast::Expr;
use std::collections::{BTreeMap, HashMap};

/// Where the node `X` that the equivalent expression is evaluated from is looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Domain {
    /// Among the ancestors-or-self of the node being matched, leaving out an attribute or a
    /// namespace node that has a parent, which `root(.)//.` does not reach.
    ///
    /// Every step of a relative path selects nodes at or below its context node, so a node that
    /// is not an ancestor-or-self of `N` cannot lead to `N` that way, and what a path rooted at
    /// `/`, `//`, a variable or a call selects does not depend on `X` at all. With `except`, a
    /// rooted operand minus a relative one can hold `N` from an `X` that is *not* an
    /// ancestor-or-self of `N` and from no ancestor: `/a except descendant-or-self::node()`
    /// selects the `a` element from any node outside its own ancestry. `outside` says so, and the
    /// matcher then tries one such node as well — any one does, since from every node outside
    /// the ancestry of `N` the relative operands select nothing that leads to `N`.
    AncestorsOrSelf { outside: bool },
    /// Anywhere in the tree, the root included: every path at the top of the expression is
    /// rooted, or is a parenthesized step holding rooted paths alone and the steps after it, so
    /// the expression selects the same nodes from every `X` — `(//para)[1]`, `//(a | b)[1]`,
    /// `/a except //b`.
    Anywhere,
    /// Anywhere in the tree, the root included, and depending on `X`.
    ///
    /// A parenthesized step that holds a rooted path selects the same nodes from wherever the
    /// steps to its left arrived — `x/(/a)` selects the `a` element below the document node
    /// from any node that has an `x` child — so `X` can be anywhere in the tree. So can it when
    /// such a step also holds a relative path and carries a predicate, which sees what the rooted
    /// path selects alongside what the relative one selects from `X`.
    ///
    /// And so can it when a call at the head of a rooted path reads `X`, as `id(string(@ref))` does.
    ///
    /// The expression depends on `X` only through what the steps that start from `X` select
    /// ([`Text::from_x`]), so from every node where those select nothing it selects the same
    /// nodes, and one such node stands for them all: it is evaluated from the nodes where one of
    /// them selects something, and from one node where none does.
    Whole,
}

/// An equivalent expression, as text.
pub(super) struct Text {
    pub(super) text: String,
    /// For [`Domain::Whole`]: the union of what the steps that start from `X` select, as both
    /// worlds take them — the first step of each relative path that starts there, and the call
    /// at the head of a rooted path when an argument of it may read `X`, as `id(@ref)` does —
    /// or `None` when no step starts there, and the expression selects the same nodes from every
    /// node of the tree.
    pub(super) from_x: Option<String>,
}

/// The equivalent expression of a pattern alternative, as text, and where to evaluate it from.
pub(super) struct Equivalent {
    pub(super) text: Text,
    /// The expression to use instead of `text` when the root of the tree is a parentless
    /// attribute, and when it is a parentless namespace node — only where XPath 1.0, which has no
    /// kind test to tell them apart, compiles a widened `attribute` or `namespace` step.
    pub(super) for_attribute: Option<Text>,
    pub(super) for_namespace: Option<Text>,
    pub(super) domain: Domain,
}

/// Which part of a widened step is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum World {
    /// Both: the `self` step a widened axis takes at a parentless node, and the step as written.
    Both,
    /// The `self` step alone — the top world of a parenthesized step with predicates.
    Top,
    /// The step as written alone — the world below.
    Below,
}

/// How a widened `attribute` or `namespace` step tells a parentless attribute or namespace node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kinds {
    /// By the kind tests `attribute()` and `namespace-node()`.
    Tested,
    /// XPath 1.0 has neither, and the expression is written for one kind of root at a time — a
    /// parentless attribute, a parentless namespace node, or anything else — which is all a
    /// widened step at a parentless node can meet: such a node is the root of its tree.
    Attribute,
    Namespace,
    Neither,
}

/// The empty sequence, written so that XPath 1.0 reads it too.
const NOTHING: &str = "self::node()[false()]";

/// The equivalent expression of `source`, a single alternative of a pattern that passed the
/// grammar check — or `None` when the text does not have the shape the grammar gives it.
///
/// # Errors
///
/// `XTSE0280` when a prefix in a name test of a widened `attribute` or `namespace` step is not
/// bound.
pub(super) fn equivalent(source: &str, env: &StaticEnv) -> XsltResult<Option<Equivalent>> {
    let Some(lexemes) = lexemes(source) else {
        return Ok(None);
    };
    let xpath10 = env.version().xpath_version() == XPathVersion::XPath10;
    let closing = closing_parentheses(&lexemes);
    let write = |kinds: Kinds| -> XsltResult<Option<Writer<'_>>> {
        let mut writer = Writer::new(source, &lexemes, &closing, env, kinds);
        if writer.union(World::Both)?.is_none() || writer.at != lexemes.len() {
            return Ok(None);
        }
        Ok(Some(writer))
    };
    let Some(writer) = write(if xpath10 {
        Kinds::Neither
    } else {
        Kinds::Tested
    })?
    else {
        return Ok(None);
    };
    let domain = if writer.escapes || writer.head_reads_x {
        Domain::Whole
    } else if !writer.dependent {
        Domain::Anywhere
    } else {
        Domain::AncestorsOrSelf {
            outside: writer.except && writer.rooted,
        }
    };
    let variant = |kinds: Kinds| -> XsltResult<Option<Text>> {
        Ok(write(kinds)?.map(|writer| finish(domain, writer)))
    };
    let (for_attribute, for_namespace) = if xpath10 && writer.widened_nodes {
        (variant(Kinds::Attribute)?, variant(Kinds::Namespace)?)
    } else {
        (None, None)
    };
    Ok(Some(Equivalent {
        text: finish(domain, writer),
        for_attribute,
        for_namespace,
        domain,
    }))
}

/// The expression a writer wrote, and — where [`Domain::Whole`] needs it — the union of what its
/// steps that start from `X` select.
fn finish(domain: Domain, writer: Writer<'_>) -> Text {
    let from_x = (domain == Domain::Whole && !writer.from_x.is_empty())
        .then(|| writer.from_x.into_values().collect::<Vec<_>>().join(" | "));
    Text {
        text: writer.out,
        from_x,
    }
}

/// The parts of an alternative that is a parenthesized union with predicates, as text.
pub(super) struct Operands {
    /// The union of the operands that select the same nodes from every node of the tree.
    pub(super) constant: String,
    /// The union of the other operands, as they select from a node that has a parent.
    pub(super) from_x: String,
    /// The predicates, as written.
    pub(super) predicates: String,
}

/// Takes apart `source`, a single alternative that is one parenthesized step with predicates whose
/// content is a union of operands of both kinds — or returns `None` when it is not.
///
/// # Errors
///
/// The errors of [`equivalent`].
pub(super) fn operands(source: &str, env: &StaticEnv) -> XsltResult<Option<Operands>> {
    let Some(lexemes) = lexemes(source) else {
        return Ok(None);
    };
    let closing = closing_parentheses(&lexemes);
    let is = |index: usize, text: &str| matches!(lexemes.get(index), Some((Token::Punct(punct), _)) if punct == text);
    let Some(&close) = closing.get(&0) else {
        return Ok(None);
    };
    let predicated = close + 1 < lexemes.len();
    if !is(0, "(") || !predicated || !(close + 1..lexemes.len()).all(|index| is(index, "[]")) {
        return Ok(None);
    }
    let kinds = if env.version().xpath_version() == XPathVersion::XPath10 {
        Kinds::Neither
    } else {
        Kinds::Tested
    };
    let (mut constant, mut from_x) = (Vec::new(), Vec::new());
    let mut at = 1;
    loop {
        let mut writer = Writer::new(source, &lexemes, &closing, env, kinds);
        writer.at = at;
        writer.topless = true;
        if writer.intersect_except(World::Below)?.is_none() {
            return Ok(None);
        }
        at = writer.at;
        if writer.dependent || writer.escapes || !writer.from_x.is_empty() {
            from_x.push(writer.out);
        } else {
            constant.push(writer.out);
        }
        if at == close {
            break;
        }
        if !is(at, "|")
            && !matches!(lexemes.get(at), Some((Token::Name(name), _)) if name == "union")
        {
            return Ok(None);
        }
        at += 1;
    }
    if constant.is_empty() || from_x.is_empty() {
        return Ok(None);
    }
    let predicates = lexemes
        .get(close + 1)
        .and_then(|(_, range)| source.get(range.start..))
        .unwrap_or_default();
    Ok(Some(Operands {
        constant: constant.join(" | "),
        from_x: from_x.join(" | "),
        predicates: predicates.to_owned(),
    }))
}

/// The `)` that closes each `(` of a parenthesized step, by token index.
fn closing_parentheses(lexemes: &[(Token, std::ops::Range<usize>)]) -> HashMap<usize, usize> {
    let mut closing = HashMap::new();
    let mut open = Vec::new();
    for (index, (token, _)) in lexemes.iter().enumerate() {
        match token {
            Token::Punct(punct) if punct == "(" => open.push(index),
            Token::Punct(punct) if punct == ")" => {
                if let Some(opened) = open.pop() {
                    closing.insert(opened, index);
                }
            }
            _ => {}
        }
    }
    closing
}

/// Writes the equivalent expression while walking the tokens of the pattern by its grammar.
///
/// Each production returns `Some(rooted)` once it has written itself — `rooted` saying whether it
/// holds a path rooted at `/`, `//`, a variable or a call — and `None` when the tokens do not fit.
struct Writer<'a> {
    source: &'a str,
    lexemes: &'a [(Token, std::ops::Range<usize>)],
    /// The `)` that closes each `(` of a parenthesized step, by token index.
    closing: &'a HashMap<usize, usize>,
    at: usize,
    env: &'a StaticEnv,
    /// How a widened `attribute` or `namespace` step tells the node it takes at the top.
    kinds: Kinds,
    out: String,
    /// Whether the pattern uses `except`.
    except: bool,
    /// Whether the pattern holds a rooted path anywhere.
    rooted: bool,
    /// Whether a parenthesized step holds a rooted path and either follows another step of its
    /// path or carries predicates while holding a relative path as well.
    escapes: bool,
    /// Whether a call at the head of a rooted path that starts from `X` may select differently
    /// from two nodes `X` ([`Writer::head_reads_context`]).
    head_reads_x: bool,
    /// Whether the innermost parenthesized step being written so far holds a path that is not
    /// rooted, and so selects from wherever the step starts.
    dependent: bool,
    /// Whether the step written last selects from wherever it starts: an axis step does, and a
    /// parenthesized step when what it holds does.
    step_dependent: bool,
    /// Whether a widened `attribute` or `namespace` step was written.
    widened_nodes: bool,
    /// Whether the node the step about to be written starts from — or, once it is written, every
    /// node it selects — is not one a widened step takes at the top: it has a parent, or it is a
    /// document node. From such a node, the top world of a parenthesized step is empty.
    topless: bool,
    /// Whether the path being written adds the nodes it selects to what the enclosing
    /// parenthesized step selects, rather than standing on the right of `intersect` or `except`.
    contributing: bool,
    /// Whether the top world being written takes the parentless node itself somewhere.
    top_taken: bool,
    /// Where each path written so far ends, by the token it starts at.
    path_ends: HashMap<usize, usize>,
    /// Whether the paths being written start from `X`, the node the expression is evaluated from.
    at_x: bool,
    /// What the steps that start from `X` select, as both worlds take them, by the token each
    /// starts at: the first step of each relative path that starts there, and the call at the
    /// head of a rooted path when an argument of it may read `X` ([`Text::from_x`]).
    from_x: BTreeMap<usize, String>,
    /// What each parenthesized step was written as, by the token of its `(`, the world its paths
    /// take, and [`Writer::topless`] and [`Writer::contributing`] where it starts.
    written: HashMap<(usize, World, bool, bool), Kept>,
}

/// What a parenthesized step was written as, and what writing it found.
struct Kept {
    text: String,
    /// The token after it.
    end: usize,
    rooted: bool,
    /// What [`Writer::dependent`] became for what it holds.
    dependent: bool,
    /// Whether it carries predicates.
    predicated: bool,
    /// What [`Writer::topless`] became after it.
    topless: bool,
    /// Whether it took the parentless node itself in the top world.
    top_taken: bool,
}

type Written = XsltResult<Option<bool>>;

impl<'a> Writer<'a> {
    /// A writer at the first token, in a place where the node `X` may be parentless.
    fn new(
        source: &'a str,
        lexemes: &'a [(Token, std::ops::Range<usize>)],
        closing: &'a HashMap<usize, usize>,
        env: &'a StaticEnv,
        kinds: Kinds,
    ) -> Self {
        Self {
            source,
            lexemes,
            closing,
            at: 0,
            env,
            kinds,
            out: String::with_capacity(source.len() * 2),
            except: false,
            rooted: false,
            escapes: false,
            head_reads_x: false,
            dependent: false,
            step_dependent: false,
            widened_nodes: false,
            topless: false,
            contributing: true,
            top_taken: false,
            path_ends: HashMap::new(),
            at_x: true,
            from_x: BTreeMap::new(),
            written: HashMap::new(),
        }
    }
}

impl Writer<'_> {
    fn token(&self, index: usize) -> Option<&Token> {
        self.lexemes.get(index).map(|(token, _)| token)
    }

    fn peek_punct(&self, text: &str) -> bool {
        matches!(self.token(self.at), Some(Token::Punct(found)) if found == text)
    }

    fn peek_name(&self, text: &str) -> bool {
        matches!(self.token(self.at), Some(Token::Name(found)) if found == text)
    }

    /// The source text from the start of token `from` to the end of token `to - 1`.
    fn text(&self, from: usize, to: usize) -> &str {
        let start = self.lexemes.get(from).map(|(_, range)| range.start);
        let end = to
            .checked_sub(1)
            .and_then(|last| self.lexemes.get(last))
            .map(|(_, range)| range.end);
        match (start, end) {
            (Some(start), Some(end)) if start <= end => self.source.get(start..end).unwrap_or(""),
            _ => "",
        }
    }

    /// Writes the `/` or `//` at the cursor.
    fn connector(&mut self) {
        let connector = self.text(self.at, self.at + 1).to_owned();
        self.out.push_str(&connector);
        self.at += 1;
    }

    /// Consumes the `[…]` predicates at the cursor and returns their text.
    fn predicates(&mut self) -> String {
        let start = self.at;
        while self.peek_punct("[]") {
            self.at += 1;
        }
        self.text(start, self.at).to_owned()
    }

    /// `UnionExprP ::= IntersectExceptExprP (("|" | "union") IntersectExceptExprP)*`, its paths'
    /// widened first steps written as `world` says.
    fn union(&mut self, world: World) -> Written {
        let context = self.topless;
        let Some(mut rooted) = self.intersect_except(world)? else {
            return Ok(None);
        };
        let mut topless = self.topless;
        while self.peek_punct("|") || self.peek_name("union") {
            self.at += 1;
            self.out.push_str(" | ");
            self.topless = context;
            let Some(more) = self.intersect_except(world)? else {
                return Ok(None);
            };
            rooted |= more;
            topless &= self.topless;
        }
        self.topless = topless;
        Ok(Some(rooted))
    }

    /// `IntersectExceptExprP ::= PathExprP (("intersect" | "except") PathExprP)*`
    fn intersect_except(&mut self, world: World) -> Written {
        let context = self.topless;
        let Some(mut rooted) = self.path(world)? else {
            return Ok(None);
        };
        let topless = self.topless;
        loop {
            let operator = if self.peek_name("intersect") {
                "intersect"
            } else if self.peek_name("except") {
                self.except = true;
                "except"
            } else {
                break;
            };
            self.at += 1;
            self.out.push(' ');
            self.out.push_str(operator);
            self.out.push(' ');
            // The right-hand side keeps or takes away nodes of the left; it adds none.
            let contributing = std::mem::replace(&mut self.contributing, false);
            self.topless = context;
            let more = self.path(world);
            self.contributing = contributing;
            let Some(more) = more? else {
                return Ok(None);
            };
            rooted |= more;
        }
        self.topless = topless;
        Ok(Some(rooted))
    }

    /// A `PathExprP`, which in the top world adds a node to what its parenthesized step selects
    /// only through a widened first step, the one step that takes the parentless node itself:
    /// any other path selects nodes below that node or elsewhere, which belong to the world
    /// below. So in the top world such a path is written as nothing — skipped, since the world
    /// below, written first, recorded where it ends.
    fn path(&mut self, world: World) -> Written {
        let start = self.at;
        if world == World::Top && self.contributing && !self.starts_widened() {
            if let Some(&end) = self.path_ends.get(&start) {
                self.at = end;
                self.out.push_str(NOTHING);
                return Ok(Some(false));
            }
            let mark = self.out.len();
            let written = self.path_as_written(world);
            self.out.truncate(mark);
            self.out.push_str(NOTHING);
            return written;
        }
        let written = self.path_as_written(world)?;
        if written.is_some() {
            self.path_ends.insert(start, self.at);
        }
        Ok(written)
    }

    /// Whether the path at the cursor is relative and its first step takes a widened axis, or is
    /// a parenthesized step, whose paths are judged one by one.
    fn starts_widened(&self) -> bool {
        let document_test = |index: usize| matches!(self.token(index), Some(Token::Name(name)) if name == "document-node");
        match (self.token(self.at), self.token(self.at + 1)) {
            (Some(Token::Punct(punct)), _) => matches!(punct.as_str(), "(" | "@" | "*"),
            (Some(Token::Name(axis)), Some(Token::Punct(colons))) if colons == "::" => {
                matches!(axis.as_str(), "attribute" | "namespace")
                    || (axis == "child" && !document_test(self.at + 2))
            }
            (Some(Token::Name(name)), Some(Token::Args(_))) => {
                outer_function_local(name).is_none() && name != "document-node"
            }
            (Some(Token::Name(_)), _) => true,
            _ => false,
        }
    }

    /// `PathExprP ::= RootedPath | ("/" RelativePathExprP?) | ("//" RelativePathExprP)
    ///              | RelativePathExprP` — only the last form has its first step widened.
    fn path_as_written(&mut self, world: World) -> Written {
        let start = self.at;
        if self.rooted_head() {
            self.rooted = true;
            if self.at_x && self.head_reads_context(start) {
                let head = self.text(start, self.at).to_owned();
                self.from_x.insert(start, head);
                self.head_reads_x = true;
            }
            self.topless = false;
            if self.peek_punct("//") || self.peek_punct("/") {
                self.connector();
                if self
                    .away_from_x(|writer| writer.relative(false, world))?
                    .is_none()
                {
                    return Ok(None);
                }
            }
            return Ok(Some(true));
        }
        if self.peek_punct("//") {
            self.rooted = true;
            self.out.push_str("//");
            self.at += 1;
            self.topless = true;
            if self
                .away_from_x(|writer| writer.relative(false, world))?
                .is_none()
            {
                return Ok(None);
            }
            return Ok(Some(true));
        }
        if self.peek_punct("/") {
            self.rooted = true;
            self.out.push('/');
            self.at += 1;
            self.topless = true;
            // A lone `/` is a path of its own; a name after it is always a step, even `union`.
            let step_follows = matches!(self.token(self.at), Some(Token::Name(_)))
                || self.peek_punct("*")
                || self.peek_punct("@")
                || self.peek_punct("(");
            if step_follows
                && self
                    .away_from_x(|writer| writer.relative(false, world))?
                    .is_none()
            {
                return Ok(None);
            }
            return Ok(Some(true));
        }
        self.relative(true, world)
    }

    /// Writes with `write` the steps of a path that do not start from `X`.
    fn away_from_x(&mut self, write: impl FnOnce(&mut Self) -> Written) -> Written {
        let at_x = std::mem::replace(&mut self.at_x, false);
        let written = write(self);
        self.at_x = at_x;
        written
    }

    /// Writes a `VarRef` or `FunctionCallP` and its predicates, when one stands at the cursor.
    fn rooted_head(&mut self) -> bool {
        let start = self.at;
        let head = match (self.token(self.at), self.token(self.at + 1)) {
            (Some(Token::Punct(dollar)), Some(Token::Name(_))) if dollar == "$" => true,
            (Some(Token::Name(name)), Some(Token::Args(_))) => outer_function_local(name).is_some(),
            _ => false,
        };
        if !head {
            return false;
        }
        self.at += 2;
        let written = self.text(start, self.at).to_owned();
        self.out.push_str(&written);
        let predicates = self.predicates();
        self.out.push_str(&predicates);
        true
    }

    /// Whether the call at token `start`, at the head of a rooted path, may select differently
    /// from two nodes of one tree — as `id(string(@ref))` does ([`focus::reads_context`]).
    fn head_reads_context(&self, start: usize) -> bool {
        let Some(Token::Args(arguments)) = self.token(start + 1) else {
            return false;
        };
        let Ok(compiled) = self
            .env
            .compile_for_pattern(&format!("({arguments})"), arguments)
        else {
            return true;
        };
        let root = matches!(self.token(start), Some(Token::Name(name)) if outer_function_local(name) == Some("root"));
        if root && matches!(compiled.syntax_tree(), Expr::ContextItem) {
            // The root of the tree is the same from every node of it.
            return false;
        }
        focus::reads_context(compiled.syntax_tree(), &|name, arity| {
            self.env.calls_stylesheet_function(name, arity)
        })
    }

    /// `RelativePathExprP ::= StepExprP (("/" | "//") StepExprP)*`, its first step widened when
    /// `widen` says the path is a `PathExprP` of its own.
    ///
    /// Such a path selects from wherever it starts — unless its first step is a parenthesized
    /// step holding rooted paths alone, which selects the same nodes from everywhere, and so then
    /// do the steps after it: `((//item))[1]` and `(/list)/item` are as rooted as `(//item)[1]`.
    ///
    /// `world` reaches the first step only when it is widened: the paths a parenthesized step
    /// holds start from the node it starts from, and any other step from a node a step selected.
    fn relative(&mut self, widen: bool, world: World) -> Written {
        let first = if widen { world } else { World::Both };
        let start = self.at;
        let axis_first = !self.peek_punct("(");
        let Some(mut rooted) = self.step(widen, false, first)? else {
            return Ok(None);
        };
        if widen && axis_first && self.at_x {
            self.note_from_x(start)?;
        }
        if widen && self.step_dependent {
            self.dependent = true;
        }
        let at_x = std::mem::replace(&mut self.at_x, false);
        while self.peek_punct("/") || self.peek_punct("//") {
            self.connector();
            let Some(more) = self.step(false, true, World::Both)? else {
                return Ok(None);
            };
            rooted |= more;
        }
        self.at_x = at_x;
        Ok(Some(rooted))
    }

    /// Records what the first step at token `start` of a path that starts from `X` selects, as
    /// both worlds take it ([`Writer::from_x`]).
    fn note_from_x(&mut self, start: usize) -> XsltResult<()> {
        if self.from_x.contains_key(&start) {
            return Ok(());
        }
        let saved = (self.at, self.topless, self.top_taken);
        let outer = std::mem::take(&mut self.out);
        self.at = start;
        let written = self.axis_step(true, World::Both);
        let step = std::mem::replace(&mut self.out, outer);
        (self.at, self.topless, self.top_taken) = saved;
        if written?.is_some() {
            self.from_x.insert(start, step);
        }
        Ok(())
    }

    /// `StepExprP ::= PostfixExprP | AxisStepP`, the paths a parenthesized step holds written in
    /// `world`.
    ///
    /// A predicate on a parenthesized step counts positions among what the step selects, in
    /// which the parentless node is a sequence of its own — the top world — and what is below it
    /// another — the world below. From a node that is not parentless the top world is empty, and
    /// the step is written for the world below alone; otherwise once for each world
    /// ([`Writer::both_worlds`]). What a parenthesized step is written as depends on nothing but
    /// where it stands, the world its paths take and whether the node it starts from is
    /// parentless, so each is written once for each of those and kept ([`Writer::written`]):
    /// a step nested in another is written a bounded number of times, however deep the nesting.
    fn step(&mut self, widen: bool, later: bool, world: World) -> Written {
        if !self.peek_punct("(") {
            self.step_dependent = true;
            return self.axis_step(widen, world);
        }
        let open = self.at;
        // The paths a parenthesized step that follows another step holds start from a node
        // that step selected, and their widened steps are their own.
        let inside = if later { World::Both } else { world };
        let key = (open, inside, self.topless, self.contributing);
        let (rooted, dependent, predicated) = match self.written.get(&key) {
            Some(kept) => {
                self.out.push_str(&kept.text);
                self.at = kept.end;
                self.topless = kept.topless;
                self.top_taken |= kept.top_taken;
                (kept.rooted, kept.dependent, kept.predicated)
            }
            None => {
                let Some(kept) = self.parenthesized(inside)? else {
                    return Ok(None);
                };
                let written = (kept.rooted, kept.dependent, kept.predicated);
                self.written.insert(key, kept);
                written
            }
        };
        // A predicate on the parenthesized step judges the nodes a rooted path selects
        // together with those a relative one selects from `X`: `(* | /)[last() = 1]` selects
        // the document node from every node without an element child, none of which is an
        // ancestor of it. When every path inside is rooted — or starts at a parenthesized
        // step that holds rooted paths alone — what the step selects is the same from every
        // `X`: `(//para)[1]` and `((//para))[1]` are evaluated once, from the root
        // ([`Domain::Anywhere`]).
        if rooted && (later || (dependent && predicated)) {
            self.escapes = true;
        }
        self.step_dependent = dependent;
        Ok(Some(rooted))
    }

    /// Writes the parenthesized step at the cursor, its paths' widened first steps in `inside`,
    /// and returns what it wrote.
    fn parenthesized(&mut self, inside: World) -> XsltResult<Option<Kept>> {
        #[cfg(test)]
        super::cost_tests::note(super::cost_tests::Counted::Writing);
        let mark = self.out.len();
        let taken = std::mem::replace(&mut self.top_taken, false);
        let outer = std::mem::replace(&mut self.dependent, false);
        let open = self.at;
        self.at += 1;
        let start = self.at;
        let predicated = self.closing.get(&open).is_some_and(
            |close| matches!(self.token(close + 1), Some(Token::Punct(bracket)) if bracket == "[]"),
        );
        let context = self.topless;
        let written = if predicated && inside == World::Both && !context {
            self.both_worlds(start, context)?
        } else {
            let world = if predicated && inside == World::Both {
                World::Below
            } else {
                inside
            };
            self.out.push('(');
            let rooted = self.held(world)?;
            self.out.push(')');
            let predicates = self.predicates();
            self.out.push_str(&predicates);
            rooted
        };
        let dependent = std::mem::replace(&mut self.dependent, outer);
        let Some(rooted) = written else {
            return Ok(None);
        };
        let kept = Kept {
            text: self.out.get(mark..).unwrap_or_default().to_owned(),
            end: self.at,
            rooted,
            dependent,
            predicated,
            topless: self.topless,
            top_taken: self.top_taken,
        };
        self.top_taken |= taken;
        Ok(Some(kept))
    }

    /// Writes what a parenthesized step holds, with its paths' widened first steps in `world`,
    /// and consumes the `)` after it.
    fn held(&mut self, world: World) -> Written {
        let Some(rooted) = self.union(world)? else {
            return Ok(None);
        };
        if !self.peek_punct(")") {
            return Ok(None);
        }
        self.at += 1;
        Ok(Some(rooted))
    }

    /// Writes the parenthesized step with predicates whose content starts at token `start` once
    /// for each world: the world below first, which records where each of its paths ends, then
    /// the top world — or the world below alone when the top world takes no node. The step starts
    /// from a node that is `context` ([`Writer::topless`]).
    fn both_worlds(&mut self, start: usize, context: bool) -> Written {
        let outer = std::mem::take(&mut self.out);
        let contributing = std::mem::replace(&mut self.contributing, true);
        let rooted = self.held(World::Below);
        let below = std::mem::replace(&mut self.out, outer);
        let Some(rooted) = rooted? else {
            self.contributing = contributing;
            return Ok(None);
        };
        let predicates = self.predicates();
        let end = self.at;
        let topless = self.topless;
        let top = self.top_world(start, context);
        self.contributing = contributing;
        self.at = end;
        match top? {
            Some(top) => {
                self.out
                    .push_str(&format!("(({top}){predicates} | ({below}){predicates})"));
                self.topless = false;
            }
            None => {
                self.out.push_str(&format!("({below}){predicates}"));
                self.topless = topless;
            }
        }
        Ok(Some(rooted))
    }

    /// The top world of the parenthesized step whose content starts at token `start`, written
    /// again from a node that is `context` — or `None` when it takes no node. What the first
    /// writing set is left as it was.
    fn top_world(&mut self, start: usize, context: bool) -> XsltResult<Option<String>> {
        let saved = (
            self.dependent,
            self.step_dependent,
            self.topless,
            self.at_x,
            self.top_taken,
        );
        let outer = std::mem::take(&mut self.out);
        self.at = start;
        self.topless = context;
        self.top_taken = false;
        let written = self.held(World::Top);
        let top = std::mem::replace(&mut self.out, outer);
        let taken = self.top_taken;
        (
            self.dependent,
            self.step_dependent,
            self.topless,
            self.at_x,
            self.top_taken,
        ) = saved;
        Ok(written?.filter(|_| taken).map(|_| top))
    }

    /// `AxisStepP ::= ForwardStepP PredicateList`, written as it stands or, as the first step of
    /// a relative path, with its axis widened.
    fn axis_step(&mut self, widen: bool, world: World) -> Written {
        let context = self.topless;
        let mut written: Option<&'static str> = None;
        if let (Some(Token::Name(name)), Some(Token::Punct(colons))) =
            (self.token(self.at), self.token(self.at + 1))
            && colons == "::"
        {
            let Some(axis) = FORWARD_AXES.iter().copied().find(|axis| axis == name) else {
                return Ok(None);
            };
            written = Some(axis);
            self.at += 2;
        } else if self.peek_punct("@") {
            written = Some("attribute");
            self.at += 1;
        }
        let test_start = self.at;
        let keyword = match self.token(self.at) {
            Some(Token::Name(name)) => {
                if matches!(self.token(self.at + 1), Some(Token::Args(_))) {
                    let keyword = name.clone();
                    self.at += 2;
                    Some(keyword)
                } else {
                    self.at += 1;
                    None
                }
            }
            Some(Token::Punct(star)) if star == "*" => {
                self.at += 1;
                None
            }
            _ => return Ok(None),
        };
        let test = self.text(test_start, self.at).to_owned();
        let predicates = self.predicates();
        // XPath 3.1 §3.3.5: an abbreviated step takes the attribute axis for an attribute test
        // and the namespace axis for a namespace-node test, and the child axis otherwise.
        let implicit = match keyword.as_deref() {
            Some("attribute" | "schema-attribute") => "attribute",
            Some("namespace-node") => "namespace",
            _ => "child",
        };
        let axis = written.unwrap_or(implicit);
        let document_test = keyword.as_deref() == Some("document-node");
        let takes_top = world == World::Top && self.contributing;
        let widened = if !widen {
            None
        } else if written.is_none() && document_test {
            Some(format!("self::{test}{predicates}"))
        } else if axis == "child" && !document_test {
            let top = format!(
                "self::{test}[not(parent::node())][self::* or self::text() or self::comment() \
                 or self::processing-instruction()]{predicates}"
            );
            let below = format!("child::{test}{predicates}");
            self.top_taken |= takes_top;
            Some(match world {
                World::Both => format!("({top} | {below})"),
                World::Top => top,
                World::Below => below,
            })
        } else if matches!(axis, "attribute" | "namespace") {
            self.widened_nodes = true;
            let fits = match self.kinds {
                Kinds::Tested => true,
                Kinds::Attribute => axis == "attribute",
                Kinds::Namespace => axis == "namespace",
                Kinds::Neither => false,
            };
            // XPath 1.0 has no kind test to write, and the expression is only used where the
            // root of the tree — the one node a widened step can take itself — is of the kind
            // it is written for.
            let top = if fits {
                let kind = match (self.kinds, axis) {
                    (Kinds::Tested, "attribute") => "attribute()",
                    (Kinds::Tested, _) => "namespace-node()",
                    _ => "node()",
                };
                let filter = self.self_filter(&test, keyword.is_some())?;
                Some(format!(
                    "self::{kind}[not(parent::node())]{filter}{predicates}"
                ))
            } else {
                None
            };
            self.top_taken |= takes_top && top.is_some();
            let below = format!("{axis}::{test}{predicates}");
            Some(match (world, top) {
                (World::Both, Some(top)) => format!("({top} | {below})"),
                (World::Top, Some(top)) => top,
                (World::Top, None) => NOTHING.to_owned(),
                (World::Both | World::Below, _) => below,
            })
        } else {
            None
        };
        // What a step selects is below the node it starts from — or that node itself, on the
        // `self` and `descendant-or-self` axes and at the top of a widened step, which takes it
        // only when it has no parent, or for `document-node()`, only when it is a document node.
        self.topless = match &widened {
            Some(_) => (written.is_none() && document_test) || world == World::Below || context,
            None => !matches!(axis, "self" | "descendant-or-self") || context,
        };
        match widened {
            Some(text) => self.out.push_str(&text),
            None => {
                self.out.push_str(axis);
                self.out.push_str("::");
                self.out.push_str(&test);
                self.out.push_str(&predicates);
            }
        }
        Ok(Some(false))
    }

    /// The predicate that tests a parentless attribute or namespace node against the node test
    /// `test` of an `attribute` or `namespace` step, whose principal node kind is the node's own:
    /// a name test names the node in no namespace when it is unprefixed.
    fn self_filter(&self, test: &str, kind_test: bool) -> XsltResult<String> {
        if kind_test {
            return Ok(format!("[self::{test}]"));
        }
        if test == "*" {
            return Ok(String::new());
        }
        if let Some(local) = test.strip_prefix("*:") {
            return Ok(format!("[local-name() = {}]", literal(local)));
        }
        if let Some(rest) = test.strip_prefix("Q{")
            && let Some(namespace) = rest.strip_suffix("}*")
        {
            let namespace = collapse_xml_whitespace(namespace);
            return Ok(format!("[namespace-uri() = {}]", literal(&namespace)));
        }
        if let Some(prefix) = test.strip_suffix(":*") {
            let namespace = self.env.resolve_prefix(prefix)?;
            return Ok(format!("[namespace-uri() = {}]", literal(&namespace)));
        }
        let name = self.env.resolve_attribute_name(test)?;
        Ok(format!(
            "[local-name() = {}][namespace-uri() = {}]",
            literal(name.local_name()),
            literal(name.namespace().unwrap_or(""))
        ))
    }
}

/// `text` as an XPath string literal.
fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}
