//! [`Compiled::validate`] and [`Compiled::validate_tree`] — running a compiled schema over a
//! document.
//!
//! # Algorithm
//!
//! [ISO/IEC 19757-3 §5.3](https://www.iso.org/standard/55982.html) says a pattern's rules fire
//! "for each node selected by exactly one rule of the pattern, namely the first rule (in
//! document order of the rules within the pattern) whose context matches that node". This is
//! implemented directly:
//!
//! 1. For every rule of the pattern, in schema order, find the set of nodes of the document its
//!    context matches: by evaluating the context, already rewritten (see
//!    [`crate::compile::context_selecting_expression`] and [`crate::pattern`]), once from the
//!    document root — or, under `xslt2` and `xslt3`, one alternative at a time, and node by node
//!    where the alternative calls `current()` or raises a dynamic error. The context sees the
//!    schema's, the active phase's and the pattern's variables.
//! 2. Walk the rules in schema order, and for every node a rule matches that has not already
//!    been claimed by an earlier rule, claim it for this rule. A node claimed by no rule is
//!    never visited.
//! 3. Process the claimed `(node, rule)` pairs in document order of the node — not rule order —
//!    which is what makes the SVRL output read top-to-bottom the way the source document does.
//!
//! Each firing binds the schema's, the phase's, the pattern's and finally the rule's `let`
//! variables, in that order (so a rule's own binding shadows a pattern's binding of the same
//! name, and a pattern's shadows a schema's), then evaluates every `sch:assert`/`sch:report`
//! test with the context node in focus.
//!
//! Only a `let` *inside a rule* is evaluated per firing, with the rule's context node as the
//! context item. Every other `let` — the schema's, the active phase's and the pattern's — is a
//! *global* variable ([ISO/IEC 19757-3 §5.4.5]): it is evaluated **once per validation run, with
//! the document root as the context node**, not once per firing with the rule's context node — so a
//! top-level `<let name="n" value="count(//item)"/>`, and likewise a pattern's `<let name="n"
//! value="count(*)"/>` (which counts the root's children, not the firing node's), mean the same
//! thing here as they do under an XSLT-skeleton implementation, which compiles them into
//! stylesheet-level variables. A pattern's variables are bound only for the rules of that pattern,
//! after the schema's and the phase's — which they may refer to — and are evaluated once the
//! pattern is known to fire, unless the context of one of its rules refers to one of them (`$name`
//! anywhere in it as written, in a part the rewriting leaves out too, where the context does not
//! bind a variable of that name itself): they are then evaluated before the rules are matched,
//! whether the pattern fires or not.
//!
//! The rules are matched in one context per document that holds the schema's and the phase's
//! variables, made as they are evaluated and shared by every pattern, which binds its own on top
//! of it only when they are evaluated before matching.
//!
//! `current()` is available under the `xslt` query bindings, see [`crate::current`]: it is the
//! rule's context node while a firing is evaluated and the root while a global `let` is — and,
//! in a rule's context under `xslt2` and `xslt3`, the node being matched.
//!
//! [ISO/IEC 19757-3 §5.4.5]: https://www.iso.org/standard/55982.html

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use oxixml_fn::strings::resolve_uri_against;
use oxixml_infoset::{NodeRef, Tree, XdmNode};
use oxixml_xpath::{CompiledXPath, DynamicContext, XpathValue};

use crate::compile::{Compiled, CompiledCheck, CompiledLet, CompiledPattern, CompiledRule};
use crate::current;
use crate::error::{SchematronError, SchematronResult};
use crate::location::location_path;
use crate::message::render_message;
use crate::model::CheckKind;
use crate::report::{ActivePatternReport, CheckOutcome, CheckResult, FiredRule, SchematronReport};

/// What every pattern of a validation run sees.
struct Scope {
    /// A context with the document resolver, but no variable and no node in focus.
    unfocused: DynamicContext,
    /// The values of the schema's and the phase's `let`s, and the context they were evaluated in,
    /// with them bound.
    globals: (Vec<(String, XpathValue)>, DynamicContext),
}

impl Compiled {
    /// Parses `document` and validates it.
    ///
    /// # Errors
    ///
    /// [`SchematronError::Xml`] if `document` is not well-formed, or
    /// [`SchematronError::Evaluation`] if a context, test, `let`, `subject`, `value-of` or
    /// `name` expression fails at run time (an XPath dynamic error, not a validation failure —
    /// those are reported through [`SchematronReport`], never as an `Err`), or
    /// [`SchematronError::Document`] if a document that a pattern's `documents` attribute names
    /// cannot be had (see [`Compiled::with_document_resolver`]).
    pub fn validate(&self, document: &str) -> SchematronResult<SchematronReport> {
        let tree = Tree::parse_str(document)?;
        self.validate_tree(&tree)
    }

    /// Validates an already-parsed document, so that the same [`Tree`] can be reused across
    /// several schemas without reparsing.
    ///
    /// # Errors
    ///
    /// As [`Compiled::validate`], minus [`SchematronError::Xml`].
    pub fn validate_tree(&self, document: &Tree) -> SchematronResult<SchematronReport> {
        let root = document.root();
        let mut unfocused =
            DynamicContext::new(Arc::clone(&self.static_context)).with_version(self.xpath_version);
        if let Some(resolver) = &self.documents {
            unfocused = unfocused.with_document_resolver(Arc::clone(resolver));
        }
        let scope = Scope {
            globals: self
                .evaluate_lets(&self.globals, current::refocus(&unfocused, &root, &root))?,
            unfocused,
        };
        let mut active_patterns = Vec::with_capacity(self.patterns.len());
        for pattern in &self.patterns {
            match &pattern.documents {
                None => active_patterns.push(self.validate_pattern(pattern, None, &root, &scope)?),
                Some(documents) => {
                    for (uri, document) in self.documents_of(documents, &root, &scope)? {
                        active_patterns.push(self.validate_pattern(
                            pattern,
                            Some(uri),
                            &document,
                            &scope,
                        )?);
                    }
                }
            }
        }
        Ok(SchematronReport {
            title: self.title.clone(),
            phase: self.phase.clone(),
            active_patterns,
        })
    }

    /// The documents that `expression`, the `documents` attribute of a pattern, names, each with its
    /// IRI: the string value of each item of its value, resolved against the base URI of `root`, the
    /// document being validated, if that has one.
    fn documents_of(
        &self,
        expression: &CompiledXPath,
        root: &NodeRef,
        scope: &Scope,
    ) -> SchematronResult<Vec<(String, NodeRef)>> {
        let failed = |error| SchematronError::Evaluation(Box::new(error));
        let value = expression
            .evaluate_value_in(&scope.globals.1)
            .map_err(failed)?;
        let base = root.document_uri().or_else(|| root.base_uri());
        value
            .iter()
            .map(|item| {
                let written = item.string_value().map_err(failed)?;
                let written = written.trim_matches([' ', '\t', '\r', '\n']);
                let uri = match &base {
                    Some(base) => resolve_uri_against(written, base).map_err(|error| {
                        SchematronError::Document {
                            uri: written.to_owned(),
                            reason: error.to_string(),
                        }
                    })?,
                    None => written.to_owned(),
                };
                let found = match &self.documents {
                    Some(resolver) => resolver
                        .document_result(&uri)
                        .map_err(|error| error.to_string()),
                    None => Err("the schema has no document resolver".to_owned()),
                };
                match found {
                    Ok(document) => Ok((uri, document)),
                    Err(reason) => Err(SchematronError::Document { uri, reason }),
                }
            })
            .collect()
    }

    /// Evaluates `lets` in declaration order in `context` — the document root in focus and as
    /// `current()`, with the variables they may refer to bound — and returns their values, in
    /// order, with `context` as it is once they are bound in it.
    ///
    /// A `let` sees the variables of `context` plus the `let`s before it, and shadows a binding of
    /// the same name. This is the one place a `let` that is not inside a rule is evaluated, for
    /// the schema's and the phase's, together, and for a pattern's: each is evaluated once per
    /// validation run.
    fn evaluate_lets(
        &self,
        lets: &[CompiledLet],
        mut context: DynamicContext,
    ) -> SchematronResult<(Vec<(String, XpathValue)>, DynamicContext)> {
        let mut values = Vec::with_capacity(lets.len());
        for (name, expr) in lets {
            let value = expr
                .evaluate_value_in(&context)
                .map_err(|error| SchematronError::Evaluation(Box::new(error)))?;
            context = context.with_variable(name.clone(), value.clone());
            values.push((name.clone(), value));
        }
        Ok((values, context))
    }

    /// Applies `pattern` to the document whose root is `root`, which is named `document` where a
    /// `documents` attribute gives it.
    fn validate_pattern(
        &self,
        pattern: &CompiledPattern,
        document: Option<String>,
        root: &NodeRef,
        scope: &Scope,
    ) -> SchematronResult<ActivePatternReport> {
        let (globals, globals_context) = &scope.globals;
        // The pattern's own `let`s are evaluated once, on the document root: before its rules are
        // matched when a rule's context names one of them, and otherwise only for a pattern that
        // fires — one whose rules match nothing never needs them. The rules are matched in the
        // context the globals were evaluated in, which shares their values rather than copying
        // them.
        let (early_lets, base) = if pattern.lets_needed_for_matching {
            let (values, context) = self.evaluate_lets(&pattern.lets, globals_context.clone())?;
            (Some(values), context)
        } else {
            (None, globals_context.clone())
        };
        // The variables are those of the document being validated, whichever document is matched.
        let base = if document.is_some() {
            current::refocus(&base, root, root)
        } else {
            base
        };
        let mut claimed: HashMap<NodeRef, usize> = HashMap::new();
        for (rule_index, rule) in pattern.rules.iter().enumerate() {
            let matched = rule.context.matched_nodes(root, &base, &claimed)?;
            for node in matched {
                claimed.entry(node).or_insert(rule_index);
            }
        }

        let mut firings: Vec<(NodeRef, usize)> = claimed.into_iter().collect();
        firings.sort_by(|left, right| left.0.cmp(&right.0));

        let fired_rules = if firings.is_empty() {
            Vec::new()
        } else {
            let lets = match early_lets {
                Some(values) => values,
                None => {
                    self.evaluate_lets(&pattern.lets, globals_context.clone())?
                        .0
                }
            };
            // The variables the rules of the pattern see on top of their own: the schema's and
            // the phase's, then the pattern's.
            let variables: Cow<'_, [(String, XpathValue)]> = if lets.is_empty() {
                Cow::Borrowed(globals)
            } else {
                Cow::Owned(globals.iter().cloned().chain(lets).collect())
            };
            firings
                .into_iter()
                .map(|(node, rule_index)| {
                    self.fire_rule(
                        &pattern.rules[rule_index],
                        &node,
                        &variables,
                        &scope.unfocused,
                    )
                })
                .collect::<SchematronResult<Vec<_>>>()?
        };

        Ok(ActivePatternReport {
            pattern_id: pattern.id.clone(),
            title: pattern.title.clone(),
            document,
            fired_rules,
        })
    }

    /// `scope` holds the variables bound outside the rule: the schema's, the phase's and the
    /// rule's pattern's, in that order; `unfocused` is the context of the validation run with no
    /// variable and no node in focus.
    fn fire_rule(
        &self,
        rule: &CompiledRule,
        node: &NodeRef,
        scope: &[(String, XpathValue)],
        unfocused: &DynamicContext,
    ) -> SchematronResult<FiredRule> {
        // Everything this firing evaluates — each test, rule-level `let`, `subject`, `value-of`,
        // `name` path and diagnostic — has the matched node as its context item and as
        // `current()`, and sees the same outer variables, so the context is made once.
        // Seeding the variables first lets a rule's own `let` shadow a pattern's, a phase's or
        // a schema's of the same name (§5.4.5).
        let focus = bind(current::refocus(unfocused, node, node), scope);
        let checks = rule
            .checks
            .iter()
            .map(|check| self.evaluate_check(check, node, &focus))
            .collect::<SchematronResult<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect();

        Ok(FiredRule {
            rule_id: rule.id.clone(),
            context: rule.context_source.clone(),
            role: rule.role.clone(),
            flag: rule.flag.clone(),
            location: location_path(node),
            checks,
        })
    }

    /// `focus` is the firing's context: `node` in focus and as `current()`, with the variables
    /// bound outside the rule already in scope.
    fn evaluate_check(
        &self,
        check: &CompiledCheck,
        node: &NodeRef,
        focus: &DynamicContext,
    ) -> SchematronResult<Option<CheckResult>> {
        let mut dynamic_context = focus.clone();
        for (name, expr) in &check.lets {
            let value = expr
                .evaluate_value_in(&dynamic_context)
                .map_err(|error| SchematronError::Evaluation(Box::new(error)))?;
            dynamic_context = dynamic_context.with_variable(name.clone(), value);
        }

        let holds = check
            .test
            .evaluate_to_boolean_in(&dynamic_context)
            .map_err(|error| SchematronError::Evaluation(Box::new(error)))?;
        let fires = match check.kind {
            CheckKind::Assert => !holds,
            CheckKind::Report => holds,
        };
        if !fires {
            return Ok(None);
        }

        let outcome = match check.kind {
            CheckKind::Assert => CheckOutcome::FailedAssert,
            CheckKind::Report => CheckOutcome::SuccessfulReport,
        };

        let subject_node = match &check.subject {
            Some(subject) => subject
                .evaluate_to_nodes_in(&dynamic_context)
                .map_err(|error| SchematronError::Evaluation(Box::new(error)))?
                .into_iter()
                .next()
                .unwrap_or_else(|| node.clone()),
            None => node.clone(),
        };

        let message = render_message(&check.message, &dynamic_context, node)?;
        let mut diagnostics = Vec::new();
        for id in &check.diagnostics {
            if let Some(diagnostic) = self.diagnostics.get(id) {
                diagnostics.push(render_message(&diagnostic.message, &dynamic_context, node)?);
            }
        }

        Ok(Some(CheckResult {
            outcome,
            id: check.id.clone(),
            role: check.role.clone(),
            flag: check.flag.clone(),
            test: check.test_source.clone(),
            location: location_path(&subject_node),
            message,
            diagnostics,
        }))
    }
}

/// `context` with every variable of `scope` bound, in order, so that a later binding of a name
/// shadows an earlier one.
fn bind(context: DynamicContext, scope: &[(String, XpathValue)]) -> DynamicContext {
    scope.iter().fold(context, |context, (name, value)| {
        context.with_variable(name.clone(), value.clone())
    })
}
