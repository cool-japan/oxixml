//! Shared parser implementation for Turtle and TriG.

use crate::MIN_BUFFER_SIZE;
use crate::lexer::{
    N3Lexer, N3LexerMode, N3LexerOptions, N3Token, resolve_local_name, to_lowercase,
};
use crate::toolkit::{Lexer, Parser, RuleRecognizer, RuleRecognizerError, TokenOrLineJump};
#[cfg(feature = "rdf-12")]
use crate::{MAX_TRIPLE_TERM_NESTING, TRIPLE_TERM_NESTING_ERROR};
use oxixml_iri::Iri;
#[cfg(feature = "rdf-12")]
use oxixml_model::Triple;
use oxixml_model::vocab::{rdf, xsd};
use oxixml_model::{
    BlankNode, GraphName, Literal, NamedNode, NamedOrBlankNode, OxString, Quad, Term,
};
use std::collections::HashMap;
use std::collections::hash_map::Iter;

pub struct TriGRecognizer {
    stack: Vec<TriGState>,
    cur_subject: Vec<NamedOrBlankNode>,
    cur_predicate: Vec<NamedNode>,
    cur_object: Vec<Term>,
    cur_graph: GraphName,
    #[cfg(feature = "rdf-12")]
    cur_reifier: Vec<NamedOrBlankNode>,
    lenient: bool,
    /// The graph name `cur_graph` held right before the most recent
    /// [`Self::error`]/[`error_recovery_state`](RuleRecognizer::error_recovery_state) reset it to
    /// [`GraphName::DefaultGraph`], captured only when `stack` also held a
    /// [`TriGState::WrappedGraphPossibleEnd`] frame at that point -- i.e. only when the error
    /// happened while inside an open `GRAPH { ... }` block, never for a bare top-level statement.
    /// Neither `stack` nor `cur_graph` themselves carry any memory of this past the clear, so it
    /// is captured here instead: the next `.`/`}` that resynchronizes the parser (in
    /// [`Self::recognize_next`]) needs it to tell "end of one statement inside the block" apart
    /// from "end of the document's top level", and to restore the right graph name for whatever
    /// comes after, rather than unconditionally resetting to the top level -- which used to both
    /// misparse every following token until the block's real closing `}`, and lose track of the
    /// graph name for any triple recovery did manage to parse before that.
    recovering_graph_name: Option<GraphName>,
}

#[expect(clippy::partial_pub_fields)]
pub struct TriGRecognizerContext {
    pub lexer_options: N3LexerOptions,
    pub with_graph_name: bool,
    prefixes: HashMap<OxString, Iri<OxString>>,
}

impl TriGRecognizerContext {
    pub fn prefixes(&self) -> Iter<'_, OxString, Iri<OxString>> {
        self.prefixes.iter()
    }
}

impl RuleRecognizer for TriGRecognizer {
    type TokenRecognizer = N3Lexer;
    type Output = Quad;
    type Context = TriGRecognizerContext;

    fn error_recovery_state(mut self) -> Self {
        self.recovering_graph_name = self.graph_name_to_recover();
        self.stack.clear();
        self.cur_subject.clear();
        self.cur_predicate.clear();
        self.cur_object.clear();
        #[cfg(feature = "rdf-12")]
        self.cur_reifier.clear();
        self.cur_graph = GraphName::DefaultGraph;
        self
    }

    fn recognize_next(
        mut self,
        token: TokenOrLineJump<N3Token<'_>>,
        context: &mut TriGRecognizerContext,
        results: &mut Vec<Quad>,
        errors: &mut Vec<RuleRecognizerError>,
    ) -> Self {
        let TokenOrLineJump::Token(token) = token else {
            return self;
        };
        if let Some(rule) = self.stack.pop() {
            match rule {
                // [1] 	trigDoc 	::= 	(directive | block)*
                // [2] 	block 	::= 	triplesOrGraph | wrappedGraph | triples2 | ("GRAPH" labelOrSubject wrappedGraph)
                // [8] 	directive 	::= 	prefixID | base | version | sparqlPrefix | sparqlBase | sparqlVersion
                // [9] 	prefixID 	::= 	'@prefix' PNAME_NS IRIREF '.'
                // [10] base 	::= 	'@base' IRIREF '.'
                // [11] version 	::= 	'@version' VersionSpecifier '.'
                // [12] sparqlPrefix 	::= 	"PREFIX" PNAME_NS IRIREF
                // [13] sparqlBase 	::= 	"BASE" IRIREF
                // [14] sparqlVersion 	::= 	"VERSION" VersionSpecifier
                TriGState::TriGDoc => {
                    self.cur_graph = GraphName::DefaultGraph;
                    self.stack.push(TriGState::TriGDoc);
                    match token {
                        N3Token::PlainKeyword(k) if k.eq_ignore_ascii_case("base") => {
                            self.stack.push(TriGState::BaseExpectIri);
                            self
                        }
                        N3Token::PlainKeyword(k) if k.eq_ignore_ascii_case("prefix") => {
                            self.stack.push(TriGState::PrefixExpectPrefix);
                            self
                        }
                        #[cfg(feature = "rdf-12")]
                        N3Token::PlainKeyword(k) if k.eq_ignore_ascii_case("version") => {
                            self.stack.push(TriGState::VersionExpectVersion);
                            self
                        }
                        N3Token::LangTag {
                            language: "prefix",
                            #[cfg(feature = "rdf-12")]
                                direction: None,
                        } => {
                            self.stack.push(TriGState::ExpectDot);
                            self.stack.push(TriGState::PrefixExpectPrefix);
                            self
                        }
                        N3Token::LangTag {
                            language: "base",
                            #[cfg(feature = "rdf-12")]
                                direction: None,
                        } => {
                            self.stack.push(TriGState::ExpectDot);
                            self.stack.push(TriGState::BaseExpectIri);
                            self
                        }
                        #[cfg(feature = "rdf-12")]
                        N3Token::LangTag {
                            language: "version",
                            direction: None,
                        } => {
                            self.stack.push(TriGState::ExpectDot);
                            self.stack.push(TriGState::VersionExpectVersion);
                            self
                        }
                        N3Token::PlainKeyword(k)
                            if k.eq_ignore_ascii_case("graph") && context.with_graph_name =>
                        {
                            self.stack.push(TriGState::WrappedGraph);
                            self.stack.push(TriGState::GraphName);
                            self
                        }
                        N3Token::Punctuation("{") if context.with_graph_name => {
                            self.stack.push(TriGState::WrappedGraph);
                            self.recognize_next(
                                TokenOrLineJump::Token(token),
                                context,
                                results,
                                errors,
                            )
                        }
                        _ => {
                            self.stack.push(TriGState::TriplesOrGraph);
                            self.recognize_next(
                                TokenOrLineJump::Token(token),
                                context,
                                results,
                                errors,
                            )
                        }
                    }
                }
                TriGState::ExpectDot => {
                    self.cur_subject.pop();
                    if token == N3Token::Punctuation(".") {
                        self
                    } else {
                        errors.push("A dot is expected at the end of statements".into());
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::BaseExpectIri => {
                    if let N3Token::IriRef(iri) = token {
                        context.lexer_options.base_iri = Some(Iri::parse_unchecked(iri));
                        self
                    } else {
                        self.error(errors, "The BASE keyword should be followed by an IRI")
                    }
                }
                TriGState::PrefixExpectPrefix => match token {
                    N3Token::PrefixedName { prefix, local, .. } if local.is_empty() => {
                        self.stack.push(TriGState::PrefixExpectIri {
                            name: OxString::new_owned(prefix),
                        });
                        self
                    }
                    _ => self.error(
                        errors,
                        "The PREFIX keyword should be followed by a prefix like 'ex:'",
                    ),
                },
                TriGState::PrefixExpectIri { name } => {
                    if let N3Token::IriRef(iri) = token {
                        context.prefixes.insert(name, Iri::parse_unchecked(iri));
                        self
                    } else {
                        self.error(errors, "The PREFIX declaration should be followed by a prefix and its value as an IRI")
                    }
                }
                #[cfg(feature = "rdf-12")]
                TriGState::VersionExpectVersion => {
                    if let N3Token::String(_) = token {
                        self
                    } else {
                        self.error(errors, "The VERSION keyword should be followed by a single quoted string like \"1.2\"")
                    }
                }
                // [3] 	triplesOrGraph 	::= 	(labelOrSubject (wrappedGraph | (predicateObjectList '.'))) | (reifiedTriple predicateObjectList? '.')
                // [4] 	triples2 	::= 	(blankNodePropertyList predicateObjectList? '.') | (collection predicateObjectList '.')'
                TriGState::TriplesOrGraph => match token {
                    N3Token::IriRef(iri) => {
                        self.stack
                            .push(TriGState::WrappedGraphOrPredicateObjectList {
                                term: NamedNode::new_unchecked(iri).into(),
                            });
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.stack
                                .push(TriGState::WrappedGraphOrPredicateObjectList {
                                    term: t.into(),
                                });
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    N3Token::BlankNodeLabel(label) => {
                        self.stack
                            .push(TriGState::WrappedGraphOrPredicateObjectList {
                                term: BlankNode::new_unchecked(OxString::new_owned(label)).into(),
                            });
                        self
                    }
                    N3Token::Punctuation("[") => {
                        self.stack
                            .push(TriGState::WrappedGraphBlankNodePropertyListCurrent);
                        self
                    }
                    N3Token::Punctuation("(") => {
                        self.stack.push(TriGState::ExpectDot);
                        self.stack.push(TriGState::PredicateObjectList);
                        self.stack.push(TriGState::SubjectCollectionBeginning);
                        self
                    }
                    #[cfg(feature = "rdf-12")]
                    N3Token::Punctuation("<<") => {
                        self.stack.push(TriGState::ExpectDot);
                        self.stack.push(TriGState::MaybePredicateObjectList);
                        self.stack.push(TriGState::SubjectReifiedTripleEnd);
                        self.stack.push(TriGState::EndOfReifiedTripleBeforeReifier);
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: true });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: true });
                        self
                    }
                    _ => self.error(errors, "TOKEN is not a valid subject or graph name"),
                },
                TriGState::WrappedGraphOrPredicateObjectList { term } => {
                    if token == N3Token::Punctuation("{") && context.with_graph_name {
                        self.cur_graph = term.into();
                        self.stack.push(TriGState::WrappedGraph);
                    } else {
                        self.cur_subject.push(term);
                        self.stack.push(TriGState::ExpectDot);
                        self.stack.push(TriGState::PredicateObjectList);
                    }
                    self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                }
                TriGState::WrappedGraphBlankNodePropertyListCurrent => {
                    if token == N3Token::Punctuation("]") {
                        self.stack
                            .push(TriGState::WrappedGraphOrPredicateObjectList {
                                term: BlankNode::default().into(),
                            });
                        self
                    } else {
                        self.cur_subject.push(BlankNode::default().into());
                        self.stack.push(TriGState::ExpectDot);
                        self.stack.push(TriGState::SubjectBlankNodePropertyListEnd);
                        self.stack.push(TriGState::PredicateObjectList);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::SubjectBlankNodePropertyListEnd => {
                    if token == N3Token::Punctuation("]") {
                        self.stack
                            .push(TriGState::SubjectBlankNodePropertyListAfter);
                        self
                    } else {
                        errors.push("blank node property lists should end with a ']'".into());
                        self.stack
                            .push(TriGState::SubjectBlankNodePropertyListAfter);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::SubjectBlankNodePropertyListAfter => {
                    if matches!(token, N3Token::Punctuation("." | "}")) {
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    } else {
                        self.stack.push(TriGState::PredicateObjectList);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::SubjectCollectionBeginning => {
                    if let N3Token::Punctuation(")") = token {
                        self.cur_subject.push(rdf::NIL.into());
                        self
                    } else {
                        let root = BlankNode::default();
                        self.cur_subject.push(root.clone().into());
                        self.cur_subject.push(root.into());
                        self.cur_predicate.push(rdf::FIRST.into());
                        self.stack.push(TriGState::SubjectCollectionPossibleEnd);
                        self.stack.push(TriGState::Object);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::SubjectCollectionPossibleEnd => {
                    let old = self
                        .cur_subject
                        .pop()
                        .expect("non-empty parser stack (grammar invariant)");
                    self.cur_object.pop();
                    if let N3Token::Punctuation(")") = token {
                        self.cur_predicate.pop();
                        results.push(Quad::new(old, rdf::REST, rdf::NIL, self.cur_graph.clone()));
                        self
                    } else {
                        let new = BlankNode::default();
                        results.push(Quad::new(
                            old,
                            rdf::REST,
                            new.clone(),
                            self.cur_graph.clone(),
                        ));
                        self.cur_subject.push(new.into());
                        self.stack.push(TriGState::ObjectCollectionPossibleEnd);
                        self.stack.push(TriGState::Object);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                // [5]  wrappedGraph  ::=  '{' triplesBlock? '}'
                // [6]  triplesBlock  ::=  triples ('.' triplesBlock?)?
                TriGState::WrappedGraph => {
                    if token == N3Token::Punctuation("{") {
                        self.stack.push(TriGState::WrappedGraphPossibleEnd);
                        self.stack.push(TriGState::Triples);
                        self
                    } else {
                        self.error(errors, "The GRAPH keyword should be followed by a graph name and a value in '{'")
                    }
                }
                TriGState::WrappedGraphPossibleEnd => {
                    self.cur_subject.pop();
                    match token {
                        N3Token::Punctuation("}") => self,
                        N3Token::Punctuation(".") => {
                            self.stack.push(TriGState::WrappedGraphPossibleEnd);
                            self.stack.push(TriGState::Triples);
                            self
                        }
                        _ => {
                            errors.push(
                                "A '}' or a '.' is expected at the end of a graph block".into(),
                            );
                            self.recognize_next(
                                TokenOrLineJump::Token(token),
                                context,
                                results,
                                errors,
                            )
                        }
                    }
                }
                // [16] triples 	::= 	(subject predicateObjectList) | (blankNodePropertyList predicateObjectList?) | (reifiedTriple predicateObjectList?)
                // [20] 	subject 	::= 	iri | BlankNode | collection
                TriGState::Triples => match token {
                    N3Token::Punctuation("}") => {
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                        // Early end
                    }
                    N3Token::Punctuation("[") => {
                        self.cur_subject.push(BlankNode::default().into());
                        self.stack
                            .push(TriGState::TriplesBlankNodePropertyListCurrent);
                        self
                    }
                    N3Token::IriRef(iri) => {
                        self.cur_subject.push(NamedNode::new_unchecked(iri).into());
                        self.stack.push(TriGState::PredicateObjectList);
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.cur_subject.push(t.into());
                            self.stack.push(TriGState::PredicateObjectList);
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    N3Token::BlankNodeLabel(label) => {
                        self.cur_subject
                            .push(BlankNode::new_unchecked(OxString::new_owned(label)).into());
                        self.stack.push(TriGState::PredicateObjectList);
                        self
                    }
                    N3Token::Punctuation("(") => {
                        self.stack.push(TriGState::PredicateObjectList);
                        self.stack.push(TriGState::SubjectCollectionBeginning);
                        self
                    }
                    #[cfg(feature = "rdf-12")]
                    N3Token::Punctuation("<<") => {
                        self.stack.push(TriGState::MaybePredicateObjectList);
                        self.stack.push(TriGState::SubjectReifiedTripleEnd);
                        self.stack.push(TriGState::EndOfReifiedTripleBeforeReifier);
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: true });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: true });
                        self
                    }
                    _ => self.error(errors, "TOKEN is not a valid RDF subject"),
                },
                TriGState::TriplesBlankNodePropertyListCurrent => {
                    if token == N3Token::Punctuation("]") {
                        self.stack.push(TriGState::PredicateObjectList);
                        self
                    } else {
                        self.stack.push(TriGState::SubjectBlankNodePropertyListEnd);
                        self.stack.push(TriGState::PredicateObjectList);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                // [7]  labelOrSubject  ::=  iri | BlankNode
                TriGState::GraphName => match token {
                    N3Token::IriRef(iri) => {
                        self.cur_graph = NamedNode::new_unchecked(iri).into();
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.cur_graph = t.into();
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    N3Token::BlankNodeLabel(label) => {
                        self.cur_graph =
                            BlankNode::new_unchecked(OxString::new_owned(label)).into();
                        self
                    }
                    N3Token::Punctuation("[") => {
                        self.stack.push(TriGState::GraphNameAnonEnd);
                        self
                    }
                    _ => self.error(errors, "TOKEN is not a valid graph name"),
                },
                TriGState::GraphNameAnonEnd => {
                    if token == N3Token::Punctuation("]") {
                        self.cur_graph = BlankNode::default().into();
                        self
                    } else {
                        self.error(errors, "Anonymous blank node with a property list are not allowed as graph name")
                    }
                }
                // [17] 	predicateObjectList 	::= 	verb objectList (';' (verb objectList)?)*
                #[cfg(feature = "rdf-12")]
                TriGState::MaybePredicateObjectList => {
                    if token != N3Token::Punctuation(".") {
                        self.stack.push(TriGState::PredicateObjectList);
                    }
                    self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                }
                TriGState::PredicateObjectList => {
                    self.stack.push(TriGState::PredicateObjectListEnd);
                    self.stack.push(TriGState::ObjectsList);
                    self.stack.push(TriGState::Verb);
                    self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                }
                TriGState::PredicateObjectListEnd => {
                    self.cur_predicate.pop();
                    if token == N3Token::Punctuation(";") {
                        self.stack
                            .push(TriGState::PredicateObjectListPossibleContinuation);
                        self
                    } else {
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::PredicateObjectListPossibleContinuation => {
                    if token == N3Token::Punctuation(";") {
                        self.stack
                            .push(TriGState::PredicateObjectListPossibleContinuation);
                        self
                    } else if matches!(token, N3Token::Punctuation("." | "}" | "]" | "|}")) {
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    } else {
                        self.stack.push(TriGState::PredicateObjectListEnd);
                        self.stack.push(TriGState::ObjectsList);
                        self.stack.push(TriGState::Verb);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                // [18] 	objectList 	::= 	object annotation (',' object annotation)*
                // [40] 	annotation 	::= 	(reifier | annotationBlock)*
                // [41] 	annotationBlock 	::= 	'{|' predicateObjectList '|}'
                TriGState::ObjectsList => {
                    self.stack.push(TriGState::AnnotationBlock {
                        #[cfg(feature = "rdf-12")]
                        with_reifier: false,
                    });
                    self.stack.push(TriGState::Object);
                    self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                }
                TriGState::AnnotationBlock {
                    #[cfg(feature = "rdf-12")]
                    with_reifier,
                } => match token {
                    N3Token::Punctuation(",") => {
                        self.cur_object.pop();
                        #[cfg(feature = "rdf-12")]
                        if with_reifier {
                            self.cur_reifier.pop();
                        }
                        self.stack.push(TriGState::AnnotationBlock {
                            #[cfg(feature = "rdf-12")]
                            with_reifier: false,
                        });
                        self.stack.push(TriGState::Object);
                        self
                    }
                    #[cfg(feature = "rdf-12")]
                    N3Token::Punctuation("~") => {
                        self.stack
                            .push(TriGState::AnnotationBlock { with_reifier: true });
                        self.stack.push(TriGState::Reifier {
                            triple: Triple::new(
                                self.cur_subject
                                    .last()
                                    .expect("non-empty parser stack (grammar invariant)")
                                    .clone(),
                                self.cur_predicate
                                    .last()
                                    .expect("non-empty parser stack (grammar invariant)")
                                    .clone(),
                                self.cur_object
                                    .last()
                                    .expect("non-empty parser stack (grammar invariant)")
                                    .clone(),
                            ),
                        });
                        self
                    }
                    #[cfg(feature = "rdf-12")]
                    N3Token::Punctuation("{|") => {
                        let reifier = if with_reifier {
                            self.cur_reifier
                                .last()
                                .expect("non-empty parser stack (grammar invariant)")
                                .clone()
                        } else {
                            let reifier = BlankNode::default();
                            results.push(Quad::new(
                                reifier.clone(),
                                rdf::REIFIES,
                                Triple::new(
                                    self.cur_subject
                                        .last()
                                        .expect("non-empty parser stack (grammar invariant)")
                                        .clone(),
                                    self.cur_predicate
                                        .last()
                                        .expect("non-empty parser stack (grammar invariant)")
                                        .clone(),
                                    self.cur_object
                                        .last()
                                        .expect("non-empty parser stack (grammar invariant)")
                                        .clone(),
                                ),
                                self.cur_graph.clone(),
                            ));
                            reifier.into()
                        };
                        self.cur_subject.push(reifier);
                        self.stack.push(TriGState::AnnotationEnd { with_reifier });
                        self.stack.push(TriGState::PredicateObjectList);
                        self
                    }
                    _ => {
                        self.cur_object.pop();
                        #[cfg(feature = "rdf-12")]
                        if with_reifier {
                            self.cur_reifier.pop();
                        }
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                },
                #[cfg(feature = "rdf-12")]
                TriGState::AnnotationEnd { with_reifier } => {
                    self.cur_subject.pop();
                    self.stack.push(TriGState::AnnotationBlock { with_reifier });
                    if token == N3Token::Punctuation("|}") {
                        self
                    } else {
                        self.error(errors, "Annotations should end with '|}'")
                            .recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                // [19] 	verb 	::= 	predicate | 'a'
                // [21] 	predicate 	::= 	iri
                TriGState::Verb => match token {
                    N3Token::PlainKeyword("a") => {
                        self.cur_predicate.push(rdf::TYPE.into());
                        self
                    }
                    N3Token::IriRef(iri) => {
                        self.cur_predicate.push(NamedNode::new_unchecked(iri));
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.cur_predicate.push(t);
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    _ => self.error(errors, "TOKEN is not a valid predicate"),
                },
                // [22] object 	::= 	iri | BlankNode | collection | blankNodePropertyList | literal | tripleTerm | reifiedTriple
                // [23] literal 	::= 	RDFLiteral | NumericLiteral | BooleanLiteral
                // [24] blankNodePropertyList 	::= 	'[' predicateObjectList ']'
                // [25] collection 	::= 	'(' object* ')'
                // [26] NumericLiteral 	::= 	INTEGER | DECIMAL | DOUBLE
                // [27] RDFLiteral 	::= 	String (LANG_DIR | ('^^' iri))?
                // [28] BooleanLiteral 	::= 	'true' | 'false'
                // [29] String 	::= 	STRING_LITERAL_QUOTE | STRING_LITERAL_SINGLE_QUOTE | STRING_LITERAL_LONG_SINGLE_QUOTE | STRING_LITERAL_LONG_QUOTE
                // [30] iri 	::= 	IRIREF | PrefixedName
                // [31] PrefixedName 	::= 	PNAME_LN | PNAME_NS
                // [32] BlankNode 	::= 	BLANK_NODE_LABEL | ANON
                TriGState::Object => match token {
                    N3Token::IriRef(iri) => {
                        self.cur_object.push(NamedNode::new_unchecked(iri).into());
                        self.emit_quad(results);
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.cur_object.push(t.into());
                            self.emit_quad(results);
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    N3Token::BlankNodeLabel(label) => {
                        self.cur_object
                            .push(BlankNode::new_unchecked(OxString::new_owned(label)).into());
                        self.emit_quad(results);
                        self
                    }
                    N3Token::Punctuation("[") => {
                        self.stack
                            .push(TriGState::ObjectBlankNodePropertyListCurrent);
                        self
                    }
                    N3Token::Punctuation("(") => {
                        self.stack.push(TriGState::ObjectCollectionBeginning);
                        self
                    }
                    N3Token::String(value) | N3Token::LongString(value) => {
                        self.stack
                            .push(TriGState::LiteralPossibleSuffix { value, emit: true });
                        self
                    }
                    N3Token::Integer(v) => {
                        self.cur_object.push(
                            Literal::new_typed_literal(OxString::new_owned(v), xsd::INTEGER).into(),
                        );
                        self.emit_quad(results);
                        self
                    }
                    N3Token::Decimal(v) => {
                        self.cur_object.push(
                            Literal::new_typed_literal(OxString::new_owned(v), xsd::DECIMAL).into(),
                        );
                        self.emit_quad(results);
                        self
                    }
                    N3Token::Double(v) => {
                        self.cur_object.push(
                            Literal::new_typed_literal(OxString::new_owned(v), xsd::DOUBLE).into(),
                        );
                        self.emit_quad(results);
                        self
                    }
                    N3Token::PlainKeyword("true") => {
                        self.cur_object
                            .push(Literal::new_typed_literal("true", xsd::BOOLEAN).into());
                        self.emit_quad(results);
                        self
                    }
                    N3Token::PlainKeyword("false") => {
                        self.cur_object
                            .push(Literal::new_typed_literal("false", xsd::BOOLEAN).into());
                        self.emit_quad(results);
                        self
                    }
                    #[cfg(feature = "rdf-12")]
                    N3Token::Punctuation("<<") => {
                        self.stack
                            .push(TriGState::ObjectReifiedTripleEnd { emit: true });
                        self.stack.push(TriGState::EndOfReifiedTripleBeforeReifier);
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: true });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: true });
                        self
                    }
                    #[cfg(feature = "rdf-12")]
                    N3Token::Punctuation("<<(") => {
                        self.stack.push(TriGState::TripleTermEnd { emit: true });
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: false });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: false });
                        self
                    }
                    _ => self.error(errors, "TOKEN is not a valid RDF object"),
                },
                TriGState::ObjectBlankNodePropertyListCurrent => {
                    if token == N3Token::Punctuation("]") {
                        self.cur_object.push(BlankNode::default().into());
                        self.emit_quad(results);
                        self
                    } else {
                        self.cur_subject.push(BlankNode::default().into());
                        self.stack.push(TriGState::ObjectBlankNodePropertyListEnd);
                        self.stack.push(TriGState::PredicateObjectList);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::ObjectBlankNodePropertyListEnd => {
                    if token == N3Token::Punctuation("]") {
                        self.cur_object.push(
                            self.cur_subject
                                .pop()
                                .expect("non-empty parser stack (grammar invariant)")
                                .into(),
                        );
                        self.emit_quad(results);
                        self
                    } else {
                        self.error(errors, "blank node property lists should end with a ']'")
                    }
                }
                TriGState::ObjectCollectionBeginning => {
                    if let N3Token::Punctuation(")") = token {
                        self.cur_object.push(rdf::NIL.into());
                        self.emit_quad(results);
                        self
                    } else {
                        let root = BlankNode::default();
                        self.cur_object.push(root.clone().into());
                        self.emit_quad(results);
                        self.cur_subject.push(root.into());
                        self.cur_predicate.push(rdf::FIRST.into());
                        self.stack.push(TriGState::ObjectCollectionPossibleEnd);
                        self.stack.push(TriGState::Object);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::ObjectCollectionPossibleEnd => {
                    let old = self
                        .cur_subject
                        .pop()
                        .expect("non-empty parser stack (grammar invariant)");
                    self.cur_object.pop();
                    if let N3Token::Punctuation(")") = token {
                        self.cur_predicate.pop();
                        results.push(Quad::new(old, rdf::REST, rdf::NIL, self.cur_graph.clone()));
                        self
                    } else {
                        let new = BlankNode::default();
                        results.push(Quad::new(
                            old,
                            rdf::REST,
                            new.clone(),
                            self.cur_graph.clone(),
                        ));
                        self.cur_subject.push(new.into());
                        self.stack.push(TriGState::ObjectCollectionPossibleEnd);
                        self.stack.push(TriGState::Object);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::LiteralPossibleSuffix { value, emit } => match token {
                    #[cfg(feature = "rdf-12")]
                    N3Token::LangTag {
                        language,
                        direction,
                    } => {
                        self.cur_object.push(
                            if let Some(direction) = direction {
                                Literal::new_directional_language_tagged_literal_unchecked(
                                    value,
                                    to_lowercase(language),
                                    direction,
                                )
                            } else {
                                Literal::new_language_tagged_literal_unchecked(
                                    value,
                                    to_lowercase(language),
                                )
                            }
                            .into(),
                        );
                        if emit {
                            self.emit_quad(results);
                        }
                        self
                    }
                    #[cfg(not(feature = "rdf-12"))]
                    N3Token::LangTag { language } => {
                        self.cur_object.push(
                            Literal::new_language_tagged_literal_unchecked(
                                value,
                                to_lowercase(language),
                            )
                            .into(),
                        );
                        if emit {
                            self.emit_quad(results);
                        }
                        self
                    }
                    N3Token::Punctuation("^^") => {
                        self.stack
                            .push(TriGState::LiteralExpectDatatype { value, emit });
                        self
                    }
                    _ => {
                        self.cur_object
                            .push(Literal::new_simple_literal(value).into());
                        if emit {
                            self.emit_quad(results);
                        }
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                },
                TriGState::LiteralExpectDatatype { value, emit } => match token {
                    N3Token::IriRef(datatype) => {
                        if !self.lenient && datatype == rdf::LANG_STRING.as_str() {
                            errors.push("The datatype of a literal without a language tag must not be rdf:langString".into());
                        }
                        #[cfg(feature = "rdf-12")]
                        if !self.lenient && datatype == rdf::DIR_LANG_STRING.as_str() {
                            errors.push("The datatype of a literal without a base direction must not be rdf:dirLangString".into());
                        }
                        self.cur_object.push(
                            Literal::new_typed_literal(value, NamedNode::new_unchecked(datatype))
                                .into(),
                        );
                        if emit {
                            self.emit_quad(results);
                        }
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            if !self.lenient && t == rdf::LANG_STRING {
                                errors.push("The datatype of a literal without a language tag must not be rdf:langString".into());
                            }
                            #[cfg(feature = "rdf-12")]
                            if !self.lenient && t == rdf::DIR_LANG_STRING {
                                errors.push("The datatype of a literal without a base direction must not be rdf:dirLangString".into());
                            }
                            self.cur_object
                                .push(Literal::new_typed_literal(value, t).into());
                            if emit {
                                self.emit_quad(results);
                            }
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    _ => self
                        .error(errors, "Expecting a datatype IRI after ^^, found TOKEN")
                        .recognize_next(TokenOrLineJump::Token(token), context, results, errors),
                },
                // [29] reifiedTriple 	::= 	'<<' rtSubject verb rtObject reifier? '>>'
                #[cfg(feature = "rdf-12")]
                TriGState::SubjectReifiedTripleEnd => {
                    self.cur_subject.push(
                        self.cur_reifier
                            .pop()
                            .expect("non-empty parser stack (grammar invariant)"),
                    );
                    if token == N3Token::Punctuation(">>") {
                        self
                    } else {
                        self.error(
                            errors,
                            "Expecting '>>' to close a reified triple, found TOKEN",
                        )
                        .recognize_next(
                            TokenOrLineJump::Token(token),
                            context,
                            results,
                            errors,
                        )
                    }
                }
                #[cfg(feature = "rdf-12")]
                TriGState::ObjectReifiedTripleEnd { emit } => {
                    self.cur_object.push(
                        self.cur_reifier
                            .pop()
                            .expect("non-empty parser stack (grammar invariant)")
                            .into(),
                    );
                    if emit {
                        self.emit_quad(results);
                    }
                    if token == N3Token::Punctuation(">>") {
                        self
                    } else {
                        self.error(
                            errors,
                            "Expecting '>>' to close a reified triple, found TOKEN",
                        )
                        .recognize_next(
                            TokenOrLineJump::Token(token),
                            context,
                            results,
                            errors,
                        )
                    }
                }
                #[cfg(feature = "rdf-12")]
                TriGState::TripleTermEnd { emit } => {
                    let triple = Triple::new(
                        self.cur_subject
                            .pop()
                            .expect("non-empty parser stack (grammar invariant)"),
                        self.cur_predicate
                            .pop()
                            .expect("non-empty parser stack (grammar invariant)"),
                        self.cur_object
                            .pop()
                            .expect("non-empty parser stack (grammar invariant)"),
                    );
                    self.cur_object.push(triple.into());
                    if emit {
                        self.emit_quad(results);
                    }
                    if token == N3Token::Punctuation(")>>") {
                        self
                    } else {
                        self.error(
                            errors,
                            "Expecting ')>>' to close a triple term, found TOKEN",
                        )
                        .recognize_next(
                            TokenOrLineJump::Token(token),
                            context,
                            results,
                            errors,
                        )
                    }
                }
                #[cfg(feature = "rdf-12")]
                TriGState::EndOfReifiedTripleBeforeReifier => {
                    let triple = Triple::new(
                        self.cur_subject
                            .pop()
                            .expect("non-empty parser stack (grammar invariant)"),
                        self.cur_predicate
                            .pop()
                            .expect("non-empty parser stack (grammar invariant)"),
                        self.cur_object
                            .pop()
                            .expect("non-empty parser stack (grammar invariant)"),
                    );
                    if token == N3Token::Punctuation("~") {
                        self.stack.push(TriGState::Reifier { triple });
                        self
                    } else {
                        let reifier = BlankNode::default();
                        results.push(Quad::new(
                            reifier.clone(),
                            rdf::REIFIES,
                            triple,
                            self.cur_graph.clone(),
                        ));
                        self.cur_reifier.push(reifier.into());
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                #[cfg(feature = "rdf-12")]
                TriGState::Reifier { triple } => match token {
                    N3Token::IriRef(iri) => {
                        let reifier = NamedNode::new_unchecked(iri);
                        results.push(Quad::new(
                            reifier.clone(),
                            rdf::REIFIES,
                            triple,
                            self.cur_graph.clone(),
                        ));
                        self.cur_reifier.push(reifier.into());
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(reifier) => {
                            results.push(Quad::new(
                                reifier.clone(),
                                rdf::REIFIES,
                                triple,
                                self.cur_graph.clone(),
                            ));
                            self.cur_reifier.push(reifier.into());
                            self
                        }
                        Err(e) => {
                            let reifier = BlankNode::default();
                            results.push(Quad::new(
                                reifier.clone(),
                                rdf::REIFIES,
                                triple,
                                self.cur_graph.clone(),
                            ));
                            self.cur_reifier.push(reifier.into());
                            self.error(errors, e)
                        }
                    },
                    N3Token::BlankNodeLabel(bnode) => {
                        let reifier = BlankNode::new_unchecked(OxString::new_owned(bnode));
                        results.push(Quad::new(
                            reifier.clone(),
                            rdf::REIFIES,
                            triple,
                            self.cur_graph.clone(),
                        ));
                        self.cur_reifier.push(reifier.into());
                        self
                    }
                    _ => {
                        let reifier = BlankNode::default();
                        results.push(Quad::new(
                            reifier.clone(),
                            rdf::REIFIES,
                            triple,
                            self.cur_graph.clone(),
                        ));
                        self.cur_reifier.push(reifier.into());
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                },
                // [30] 	rtSubject 	::= 	iri | BlankNode | reifiedTriple
                // [33] 	ttSubject 	::= 	iri | BlankNode
                #[cfg(feature = "rdf-12")]
                TriGState::ReifiedTripleSubject { is_reified } => match token {
                    N3Token::Punctuation("[") => {
                        self.cur_subject.push(BlankNode::default().into());
                        self.stack.push(TriGState::QuotedAnonEnd);
                        self
                    }
                    N3Token::IriRef(iri) => {
                        self.cur_subject.push(NamedNode::new_unchecked(iri).into());
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.cur_subject.push(t.into());
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    N3Token::BlankNodeLabel(label) => {
                        self.cur_subject
                            .push(BlankNode::new_unchecked(OxString::new_owned(label)).into());
                        self
                    }
                    N3Token::Punctuation("<<") if is_reified => {
                        self.stack.push(TriGState::SubjectReifiedTripleEnd);
                        self.stack.push(TriGState::EndOfReifiedTripleBeforeReifier);
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: true });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: true });
                        self
                    }
                    _ => self.error(
                        errors,
                        "TOKEN is not a valid RDF quoted triple subject: TOKEN",
                    ),
                },
                // [31] 	rtObject 	::= 	iri | BlankNode | literal | tripleTerm | reifiedTriple
                // [34] 	ttObject 	::= 	iri | BlankNode | literal | tripleTerm
                #[cfg(feature = "rdf-12")]
                TriGState::ReifiedTripleObject { is_reified } => match token {
                    N3Token::Punctuation("[") => {
                        self.cur_object.push(BlankNode::default().into());
                        self.stack.push(TriGState::QuotedAnonEnd);
                        self
                    }
                    N3Token::IriRef(iri) => {
                        self.cur_object.push(NamedNode::new_unchecked(iri).into());
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.cur_object.push(t.into());
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    N3Token::BlankNodeLabel(label) => {
                        self.cur_object
                            .push(BlankNode::new_unchecked(OxString::new_owned(label)).into());
                        self
                    }
                    N3Token::String(value) | N3Token::LongString(value) => {
                        self.stack
                            .push(TriGState::LiteralPossibleSuffix { value, emit: false });
                        self
                    }
                    N3Token::Integer(v) => {
                        self.cur_object.push(
                            Literal::new_typed_literal(OxString::new_owned(v), xsd::INTEGER).into(),
                        );
                        self
                    }
                    N3Token::Decimal(v) => {
                        self.cur_object.push(
                            Literal::new_typed_literal(OxString::new_owned(v), xsd::DECIMAL).into(),
                        );
                        self
                    }
                    N3Token::Double(v) => {
                        self.cur_object.push(
                            Literal::new_typed_literal(OxString::new_owned(v), xsd::DOUBLE).into(),
                        );
                        self
                    }
                    N3Token::PlainKeyword("true") => {
                        self.cur_object
                            .push(Literal::new_typed_literal("true", xsd::BOOLEAN).into());
                        self
                    }
                    N3Token::PlainKeyword("false") => {
                        self.cur_object
                            .push(Literal::new_typed_literal("false", xsd::BOOLEAN).into());
                        self
                    }
                    N3Token::Punctuation("<<(") => {
                        // Nothing but a triple term can be around one inside a triple term.
                        let around = self.stack.iter().rev();
                        if around
                            .take_while(|state| matches!(state, TriGState::TripleTermEnd { .. }))
                            .count()
                            >= MAX_TRIPLE_TERM_NESTING
                        {
                            return self.error(errors, TRIPLE_TERM_NESTING_ERROR);
                        }
                        self.stack.push(TriGState::TripleTermEnd { emit: false });
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: false });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: false });
                        self
                    }
                    N3Token::Punctuation("<<") if is_reified => {
                        self.stack
                            .push(TriGState::ObjectReifiedTripleEnd { emit: false });
                        self.stack.push(TriGState::EndOfReifiedTripleBeforeReifier);
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: true });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: true });
                        self
                    }
                    _ => self.error(errors, "TOKEN is not a valid RDF quoted triple object"),
                },
                #[cfg(feature = "rdf-12")]
                TriGState::QuotedAnonEnd => {
                    if token == N3Token::Punctuation("]") {
                        self
                    } else {
                        self.error(errors, "Anonymous blank node with a property list are not allowed in quoted triples")
                    }
                }
            }
        } else if token == N3Token::Punctuation(".") || token == N3Token::Punctuation("}") {
            // The empty stack means a previous error cleared it (see `error` /
            // `error_recovery_state`); this token is the resynchronization point recovery scans
            // forward for. `TriGDoc` always sits back at the bottom once we resync, but a `.`
            // reached while the error happened *inside* an open `GRAPH { ... }` block only ends
            // one statement of that block, not the block itself: staying unconditionally at the
            // top level would then misparse every following token as top-level input until the
            // block's real closing `}` turned up unexpectedly. So a `.` in that situation resumes
            // inside the block instead, exactly mirroring `WrappedGraphPossibleEnd`'s own
            // response to a `.` (ready for the block's next statement, or its closing `}`) rather
            // than the fresh "expect a directive or a top-level block" `TriGDoc` gives; a `}`
            // closes the block either way, exactly like reaching it at the top level closes
            // nothing further.
            self.stack.push(TriGState::TriGDoc);
            if let (Some(graph_name), true) = (
                self.recovering_graph_name.take(),
                token == N3Token::Punctuation("."),
            ) {
                self.cur_graph = graph_name;
                self.stack.push(TriGState::WrappedGraphPossibleEnd);
                self.stack.push(TriGState::Triples);
            } else {
                self.recovering_graph_name = None;
            }
            self
        } else {
            self
        }
    }

    fn recognize_end(
        mut self,
        _context: &mut TriGRecognizerContext,
        results: &mut Vec<Self::Output>,
        errors: &mut Vec<RuleRecognizerError>,
    ) {
        match &*self.stack {
            [] | [TriGState::TriGDoc] => {
                debug_assert!(
                    self.cur_subject.is_empty(),
                    "The cur_subject stack must be empty if the state stack is empty"
                );
                debug_assert!(
                    self.cur_predicate.is_empty(),
                    "The cur_predicate stack must be empty if the state stack is empty"
                );
                debug_assert!(
                    self.cur_object.is_empty(),
                    "The cur_object stack must be empty if the state stack is empty"
                );
            }
            [.., TriGState::LiteralPossibleSuffix { value, emit: true }] => {
                self.cur_object
                    .push(Literal::new_simple_literal(value.clone()).into());
                self.emit_quad(results);
                errors.push("Triples should be followed by a dot".into())
            }
            // The handful of states below cover the truncation points a malformed document most
            // commonly ends on; every other state falls through to the generic arm at the end,
            // which names the exact parser state rather than trying to enumerate the full
            // grammar (well over two dozen states, most only reachable while nested inside a
            // collection, a blank node property list, or -- with the `rdf-12` feature -- a
            // quoted or reified triple) one by one for marginal benefit over that name alone.
            [
                ..,
                TriGState::WrappedGraph | TriGState::WrappedGraphPossibleEnd,
            ] => {
                errors.push("a GRAPH block was not closed with '}'".into());
            }
            [.., TriGState::Verb] => {
                errors.push("expected a predicate, found the end of the file".into());
            }
            [.., TriGState::Object | TriGState::ObjectsList] => {
                errors.push("expected an object, found the end of the file".into());
            }
            [
                ..,
                TriGState::SubjectCollectionBeginning
                | TriGState::SubjectCollectionPossibleEnd
                | TriGState::ObjectCollectionBeginning
                | TriGState::ObjectCollectionPossibleEnd,
            ] => {
                errors.push("a collection '(' was not closed with ')'".into());
            }
            [
                ..,
                TriGState::SubjectBlankNodePropertyListEnd
                | TriGState::SubjectBlankNodePropertyListAfter
                | TriGState::WrappedGraphBlankNodePropertyListCurrent
                | TriGState::TriplesBlankNodePropertyListCurrent
                | TriGState::ObjectBlankNodePropertyListCurrent
                | TriGState::ObjectBlankNodePropertyListEnd,
            ] => {
                errors.push("a blank node property list '[' was not closed with ']'".into());
            }
            [.., last] => {
                errors.push(format!("unexpected end of file (parser state: {last:?})").into());
            }
        }
    }

    fn lexer_options(context: &TriGRecognizerContext) -> &N3LexerOptions {
        &context.lexer_options
    }
}

impl TriGRecognizer {
    pub fn new_parser<B>(
        data: B,
        is_ending: bool,
        with_graph_name: bool,
        lenient: bool,
        base_iri: Option<Iri<OxString>>,
        prefixes: HashMap<OxString, Iri<OxString>>,
        max_buffer_size: usize,
    ) -> Parser<B, Self> {
        Parser::new(
            Lexer::new(
                N3Lexer::new(N3LexerMode::Turtle, lenient),
                data,
                is_ending,
                MIN_BUFFER_SIZE,
                max_buffer_size,
                Some(b"#"),
            ),
            Self {
                stack: vec![TriGState::TriGDoc],
                cur_subject: Vec::new(),
                cur_predicate: Vec::new(),
                cur_object: Vec::new(),
                cur_graph: GraphName::DefaultGraph,
                #[cfg(feature = "rdf-12")]
                cur_reifier: Vec::new(),
                lenient,
                recovering_graph_name: None,
            },
            TriGRecognizerContext {
                with_graph_name,
                prefixes,
                lexer_options: N3LexerOptions { base_iri },
            },
        )
    }

    #[must_use]
    fn error(
        mut self,
        errors: &mut Vec<RuleRecognizerError>,
        msg: impl Into<RuleRecognizerError>,
    ) -> Self {
        errors.push(msg.into());
        self.recovering_graph_name = self.graph_name_to_recover();
        self.stack.clear();
        self.cur_subject.clear();
        self.cur_predicate.clear();
        self.cur_object.clear();
        self.cur_graph = GraphName::DefaultGraph;
        self
    }

    /// Returns `cur_graph`, if `stack` currently holds a [`TriGState::WrappedGraphPossibleEnd`]
    /// frame -- i.e. if parsing is anywhere inside an open `GRAPH { ... }` block -- or `None`
    /// otherwise. TriG blocks do not nest, so at most one such frame can ever be on the stack at
    /// a time. `cur_graph` alone is not a reliable enough signal: it is set as soon as a graph
    /// name is read, before the `{` that would actually open the block is even confirmed present.
    fn graph_name_to_recover(&self) -> Option<GraphName> {
        self.stack
            .iter()
            .any(|state| matches!(state, TriGState::WrappedGraphPossibleEnd))
            .then(|| self.cur_graph.clone())
    }

    fn emit_quad(&mut self, results: &mut Vec<Quad>) {
        results.push(Quad::new(
            self.cur_subject
                .last()
                .expect("non-empty parser stack (grammar invariant)")
                .clone(),
            self.cur_predicate
                .last()
                .expect("non-empty parser stack (grammar invariant)")
                .clone(),
            self.cur_object
                .last()
                .expect("non-empty parser stack (grammar invariant)")
                .clone(),
            self.cur_graph.clone(),
        ));
    }
}

#[derive(Debug)]
enum TriGState {
    TriGDoc,
    ExpectDot,
    BaseExpectIri,
    PrefixExpectPrefix,
    PrefixExpectIri {
        name: OxString,
    },
    #[cfg(feature = "rdf-12")]
    VersionExpectVersion,
    TriplesOrGraph,
    WrappedGraphBlankNodePropertyListCurrent,
    SubjectBlankNodePropertyListEnd,
    SubjectBlankNodePropertyListAfter,
    SubjectCollectionBeginning,
    SubjectCollectionPossibleEnd,
    WrappedGraphOrPredicateObjectList {
        term: NamedOrBlankNode,
    },
    WrappedGraph,
    WrappedGraphPossibleEnd,
    GraphName,
    GraphNameAnonEnd,
    Triples,
    TriplesBlankNodePropertyListCurrent,
    #[cfg(feature = "rdf-12")]
    MaybePredicateObjectList,
    PredicateObjectList,
    PredicateObjectListEnd,
    PredicateObjectListPossibleContinuation,
    ObjectsList,
    AnnotationBlock {
        #[cfg(feature = "rdf-12")]
        with_reifier: bool,
    },
    #[cfg(feature = "rdf-12")]
    AnnotationEnd {
        with_reifier: bool,
    },
    Verb,
    Object,
    ObjectBlankNodePropertyListCurrent,
    ObjectBlankNodePropertyListEnd,
    ObjectCollectionBeginning,
    ObjectCollectionPossibleEnd,
    LiteralPossibleSuffix {
        value: OxString,
        emit: bool,
    },
    LiteralExpectDatatype {
        value: OxString,
        emit: bool,
    },
    #[cfg(feature = "rdf-12")]
    SubjectReifiedTripleEnd,
    #[cfg(feature = "rdf-12")]
    ObjectReifiedTripleEnd {
        emit: bool,
    },
    #[cfg(feature = "rdf-12")]
    TripleTermEnd {
        emit: bool,
    },
    #[cfg(feature = "rdf-12")]
    EndOfReifiedTripleBeforeReifier,
    #[cfg(feature = "rdf-12")]
    Reifier {
        triple: Triple,
    },
    #[cfg(feature = "rdf-12")]
    ReifiedTripleSubject {
        is_reified: bool,
    },
    #[cfg(feature = "rdf-12")]
    ReifiedTripleObject {
        is_reified: bool,
    },
    #[cfg(feature = "rdf-12")]
    QuotedAnonEnd,
}
