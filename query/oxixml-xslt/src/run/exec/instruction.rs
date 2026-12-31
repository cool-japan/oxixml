//! The instruction dispatcher and the node-construction instructions.
//!
//! [`Transformer::run_instruction`] is the interpreter's central `match`; the methods below
//! it are the constructors and helpers that a single instruction reaches for, and the free
//! functions resolve the names an `xsl:element`, `xsl:attribute` or `xsl:namespace` computes
//! at run time.

use super::super::{Bindings, Context, Emitter, Transformer};
use super::Flow;
use crate::compile::{Instruction, LiteralElement};
use crate::error::{XsltError, XsltResult};
use crate::location::Location;
use crate::names::XSLT_NAMESPACE;
use crate::names::XmlText as _;
use crate::output::{OutputDefinition, OutputProperties};
use oxixml_infoset::memory;
use oxixml_infoset::{ExpandedName, Item, NodeKind, Sequence, XdmNode};
use oxixml_qname::{XML_NAMESPACE, XMLNS_NAMESPACE, is_ncname};
use std::sync::Arc;

/// The namespace and the local part of the error `lexical` names, `None` when it is no `EQName` or
/// its prefix is not among `namespaces`.
fn expand_error_code(
    lexical: &str,
    namespaces: &[(String, String)],
) -> Option<(Option<String>, String)> {
    let name = crate::compile::trim_xml_whitespace(lexical);
    if !crate::compile::is_eqname(name) {
        return None;
    }
    if let Some((uri, local)) = name
        .strip_prefix("Q{")
        .and_then(|rest| rest.split_once('}'))
    {
        let uri = crate::compile::collapse_xml_whitespace(uri);
        return Some(((!uri.is_empty()).then_some(uri), local.to_owned()));
    }
    let Some((prefix, local)) = name.split_once(':') else {
        return Some((None, name.to_owned()));
    };
    let uri = match prefix {
        "xml" => oxixml_qname::XML_NAMESPACE,
        _ => namespaces
            .iter()
            .find(|(bound, _)| bound == prefix)
            .map(|(_, uri)| uri.as_str())?,
    };
    Some((Some(uri.to_owned()), local.to_owned()))
}

impl Transformer {
    pub(super) fn run_instruction(
        &mut self,
        instruction: &Instruction,
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        self.charge()?;
        // An instruction the compiler gave a position to hands it to whatever it raises, so that
        // an `xsl:catch` body can say where the failure is written; `XsltError::at` keeps the
        // innermost attachment, which is the one XSLT 3.0 §8.3 asks for. The wrapper is peeled
        // here rather than dispatched through, because the dispatcher's own frame is large and a
        // second one for every located instruction would halve the recursion depth that fits on
        // a thread — the wrapper is not an instruction of the stylesheet's, and it costs nothing.
        let mut inner = instruction;
        let mut location = None;
        while let Instruction::Positioned(positioned) = inner {
            let (written_at, nested) = positioned.as_ref();
            location = location.or(Some(written_at));
            inner = nested;
        }
        let origins = self.runtime.origins.get().map(std::rc::Rc::clone);
        if let Some(origins) = &origins {
            origins.enter(location, context.item.as_ref().and_then(Item::as_node));
        }
        let outcome = self.dispatch_instruction(inner, location, context, out);
        if let Some(origins) = &origins {
            origins.leave();
        }
        match location {
            Some(_) => outcome.map_err(|error| error.at(location.cloned())),
            None => outcome,
        }
    }

    /// Runs one instruction, without charging the budget for it — the caller has done that.
    fn dispatch_instruction(
        &mut self,
        instruction: &Instruction,
        location: Option<&Location>,
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        match instruction {
            // `run_instruction` peels the provenance wrapper before dispatching, so this arm
            // stands for exhaustiveness; delegating keeps it right whatever else arrives here.
            Instruction::Positioned(_) => self.run_instruction(instruction, context, out),
            Instruction::Variable(_) => Ok(Flow::Normal),
            Instruction::Text {
                text,
                disable_escaping,
            } => {
                out.text_node(text, *disable_escaping && self.escaping_may_be_disabled())?;
                Ok(Flow::Normal)
            }
            Instruction::TextTemplate {
                template,
                disable_escaping,
            } => self.text_template_instruction(template, *disable_escaping, context, out),
            Instruction::Literal(literal) => self.literal_element(literal, context, out),
            Instruction::ValueOf {
                select,
                content,
                separator,
                disable_escaping,
            } => self.value_of_instruction(
                select.as_ref(),
                content,
                separator.as_ref(),
                *disable_escaping,
                context,
                out,
            ),
            Instruction::Sequence { select, content } => {
                self.sequence_instruction(select.as_ref(), content, context, out)
            }
            Instruction::CopyOf {
                select,
                copy_namespaces,
            } => self.copy_of_instruction(select, *copy_namespaces, context, out),
            Instruction::Copy {
                select,
                content,
                use_attribute_sets,
                copy_namespaces,
                inherit_namespaces,
            } => self.shallow_copy_instruction(
                select.as_ref(),
                content,
                use_attribute_sets,
                *copy_namespaces,
                *inherit_namespaces,
                context,
                out,
            ),
            Instruction::ApplyTemplates {
                select,
                mode,
                sort,
                params,
                tail,
            } => {
                let flow =
                    self.apply_templates(select.as_ref(), mode, sort, params, *tail, context, out)?;
                Ok(flow.called_from(location))
            }
            Instruction::ApplyImports { params } => self.apply_next(params, context, out, true),
            Instruction::NextMatch { params } => self.apply_next(params, context, out, false),
            Instruction::CallTemplate { name, params, tail } => {
                let call = self.template_call(name, params, context)?;
                if *tail {
                    return Ok(Flow::TailCall(call).called_from(location));
                }
                self.invoke(call, out)
            }
            Instruction::ForEach {
                select,
                sort,
                content,
            } => self.for_each_instruction(select, sort, content, context, out),
            Instruction::ForEachGroup {
                select,
                grouping,
                composite,
                collation,
                sort,
                content,
            } => self.for_each_group(
                select,
                grouping,
                *composite,
                collation.as_ref(),
                sort,
                content,
                context,
                out,
            ),
            Instruction::If { test, content } => {
                if self.evaluate_boolean(test, context)? {
                    return self.run_sequence(content, context, out);
                }
                Ok(Flow::Normal)
            }
            Instruction::Choose { branches } => {
                for (test, content) in branches {
                    let taken = match test {
                        Some(test) => self.evaluate_boolean(test, context)?,
                        None => true,
                    };
                    if taken {
                        return self.run_sequence(content, context, out);
                    }
                }
                Ok(Flow::Normal)
            }
            Instruction::Element {
                name,
                namespace,
                prefixes,
                use_attribute_sets,
                inherit_namespaces,
                content,
            } => self.element_instruction(
                name,
                namespace.as_ref(),
                prefixes,
                use_attribute_sets,
                *inherit_namespaces,
                content,
                context,
                out,
            ),
            Instruction::Attribute {
                name,
                namespace,
                prefixes,
                select,
                separator,
                content,
            } => self.attribute_instruction(
                name,
                namespace.as_ref(),
                prefixes,
                select.as_ref(),
                separator.as_ref(),
                content,
                context,
                out,
            ),
            Instruction::Namespace {
                name,
                select,
                content,
            } => self.namespace_instruction(name, select.as_ref(), content, context, out),
            Instruction::Comment { select, content } => {
                self.comment_instruction(select.as_ref(), content, context, out)
            }
            Instruction::ProcessingInstruction {
                name,
                select,
                content,
            } => self.processing_instruction_instruction(
                name,
                select.as_ref(),
                content,
                context,
                out,
            ),
            Instruction::Document { content } => self.document_instruction(content, context, out),
            Instruction::Number(spec) => {
                let text = self.format_number_instruction(spec, context)?;
                out.text(&text, false)?;
                Ok(Flow::Normal)
            }
            Instruction::Message {
                select,
                content,
                terminate,
                error_code,
            } => self.message_instruction(
                select.as_ref(),
                content,
                terminate,
                error_code.as_ref(),
                context,
                location,
            ),
            Instruction::AnalyzeString {
                select,
                regex,
                flags,
                matching,
                non_matching,
            } => self.analyze_string(select, regex, flags, matching, non_matching, context, out),
            Instruction::PerformSort {
                select,
                sort,
                content,
            } => self.perform_sort_instruction(select.as_ref(), sort, content, context, out),
            Instruction::ResultDocument {
                href,
                output,
                deferred,
                content,
            } => self.result_document_instruction(
                href.as_ref(),
                output,
                deferred.as_deref(),
                content,
                context,
            ),
            Instruction::Try {
                select,
                content,
                catches,
            } => self.run_try(select.as_ref(), content, catches, context, out),
            Instruction::Assert {
                test,
                select,
                content,
                error_code,
            } => self.assert_instruction(
                test,
                select.as_ref(),
                content,
                error_code.as_ref(),
                context,
                location,
            ),
            Instruction::Iterate {
                select,
                params,
                content,
                on_completion,
            } => self.iterate(select, params, content, on_completion, context, out),
            Instruction::NextIteration { params } => {
                self.next_iteration_instruction(params, context)
            }
            Instruction::Break { select, content } => {
                self.break_iteration_instruction(select.as_ref(), content, context)
            }
            Instruction::OnEmpty {
                select, content, ..
            } => {
                // Reached only when the instruction stands alone; `run_sequence` handles the
                // usual case, where its siblings decide whether it fires.
                self.emit_selected(select.as_ref(), content, context, out)
            }
            Instruction::WherePopulated { select, content } => {
                self.where_populated_instruction(select.as_ref(), content, context, out)
            }
            Instruction::Map { content } => {
                let map = self.evaluate_map(content, context)?;
                out.item(&Item::Map(map))?;
                Ok(Flow::Normal)
            }
            Instruction::MapEntry {
                key,
                select,
                content,
            } => {
                let entry = self.evaluate_map_entry(key, select.as_ref(), content, context)?;
                out.item(&Item::Map(entry))?;
                Ok(Flow::Normal)
            }
            Instruction::BackwardsCompatible { name } => Err(XsltError::dynamic(
                "XTDE0160",
                format!(
                    "`{name}` has an effective version of 1.0, and this processor does not \
                     implement backwards compatible behaviour for XSLT 1.0"
                ),
            )),
            Instruction::Fallback => Ok(Flow::Normal),
            Instruction::Unknown {
                name,
                has_fallback,
                fallback,
            } => {
                if !has_fallback {
                    return Err(XsltError::dynamic(
                        "XTDE1450",
                        format!("`{name}` is not implemented and has no xsl:fallback"),
                    ));
                }
                self.run_sequence(fallback, context, out)
            }
        }
    }

    /// What an `xsl:message` produced: its text, and the sequence a catching `xsl:catch` reads
    /// as `$err:value`.
    ///
    /// The two are formed exactly as [XSLT 3.0
    /// §23.1](https://www.w3.org/TR/xslt-30/#element-message) prescribes and as this instruction
    /// has always formed the text: a `select` attribute is reduced by the simple-content rule with
    /// a single space between adjacent atomic values, while a sequence constructor builds a tree,
    /// whose string value runs the parts together. The value is the same content seen as a sequence
    /// — the children of that tree, or the items the expression selected.
    ///
    /// # Errors
    ///
    /// Whatever the expression or the constructor raises. The caller recovers from it: §23.1 (and
    /// the suite's bug 30283) require a message whose own content fails not to abort the
    /// transformation.
    pub(super) fn message_content(
        &mut self,
        select: Option<&oxixml_xpath::CompiledXPath>,
        content: &[Instruction],
        context: &Context,
    ) -> XsltResult<(String, Sequence)> {
        match select {
            Some(select) => {
                let value = self.evaluate(select, context)?;
                let text = crate::run::simple_content_of(select, value.clone(), " ")?;
                Ok((text, value.into_sequence()?))
            }
            None => {
                let tree = self.run_to_tree(content, None, context)?;
                let root = tree.root();
                let items = root.children().into_iter().map(Item::Node);
                Ok((root.string_value(), Sequence::from_items(items)))
            }
        }
    }

    /// The same for a message, which an error in its content leaves empty (XSLT 3.0 §23.1). The
    /// error is done with here, so it is not to be taken for a later one that is equal to it.
    pub(super) fn message_content_or_nothing(
        &mut self,
        select: Option<&oxixml_xpath::CompiledXPath>,
        content: &[Instruction],
        context: &Context,
    ) -> XsltResult<(String, Sequence)> {
        self.message_content(select, content, context)
            .or_else(|error| {
                if error.is_limit() {
                    return Err(error);
                }
                self.runtime.global_failure.take();
                Ok(Default::default())
            })
    }

    /// Settles the serialization parameters of an `xsl:result-document` whose `format` or whose
    /// serialization attributes are attribute value templates with an embedded expression.
    ///
    /// The properties the compiler folded the constant attributes into are the starting point
    /// only when no `format` is deferred; a deferred `format` names an output definition of its
    /// own, so the effective value decides the base and the instruction's own parameters are
    /// applied over it — the order [XSLT 3.0
    /// §25.1](https://www.w3.org/TR/xslt-30/#element-result-document) prescribes.
    ///
    /// # Errors
    ///
    /// `XTDE1460` when a deferred `format` is not an `EQName` or names no output definition, and
    /// whatever the serialization specification gives a parameter whose effective value is
    /// outside its lexical space.
    ///
    /// The properties are built and returned behind an [`Arc`] rather than by value, and the
    /// method is never inlined: `run_instruction` is the interpreter's recursion point, and a
    /// several-hundred-byte temporary in its frame costs every nested instruction that much
    /// native stack.
    #[inline(never)]
    pub(super) fn settle_output(
        &mut self,
        compiled: &OutputDefinition,
        deferred: &crate::compile::DeferredOutput,
        context: &Context,
    ) -> XsltResult<Arc<OutputDefinition>> {
        let mut output = match &deferred.format {
            None => {
                memory::reserve(compiled.properties.size())?;
                compiled.clone()
            }
            Some(template) => {
                let format = self.evaluate_avt(template, context)?;
                let names = crate::compile::decl::OutputNames::Snapshot(&deferred.namespaces);
                let name = names.resolve_output_definition(&format)?;
                match self.ir().named_outputs.get(&name) {
                    Some(named) => {
                        memory::reserve(named.properties.size())?;
                        (**named).clone()
                    }
                    None => {
                        return Err(XsltError::dynamic(
                            "XTDE1460",
                            format!("no `xsl:output` is named `{format}`"),
                        ));
                    }
                }
            }
        };
        let names = crate::compile::decl::OutputNames::Snapshot(&deferred.namespaces);
        for (local, template) in &deferred.parameters {
            let value = self.evaluate_avt(template, context)?;
            crate::compile::decl::apply_output_attribute(
                &mut output,
                local,
                &value,
                &names,
                deferred.version,
            )?;
        }
        memory::reserve(crate::output::map_size(&deferred.character_map))?;
        output.properties.character_map.extend(
            deferred
                .character_map
                .iter()
                .map(|(key, value)| (*key, value.clone())),
        );
        Ok(Arc::new(output))
    }

    /// Runs an `xsl:try`, handing any dynamic error to the first `xsl:catch` that admits it.
    ///
    /// The try body is written to a private emitter so that output produced before the failure
    /// is discarded — the *rollback* [XSLT 3.0 §8.3](https://www.w3.org/TR/xslt-30/#try-catch)
    /// requires.
    /// Runs the body of an `xsl:result-document` that names the *principal* result destination.
    ///
    /// A destination whose serialization method builds no final result tree — `json`, `adaptive`
    /// ([XSLT 3.0 §26](https://www.w3.org/TR/xslt-30/#serialization)) — produces a raw result
    /// instead, which is serialized here, where the errors that raises can still be reported, and
    /// carried on the (empty) tree that stands for the destination. Every other method builds its
    /// tree as before.
    ///
    /// # Errors
    ///
    /// Any dynamic error the body raises, plus the serialization errors the method raises over
    /// the raw result.
    pub(super) fn principal_destination(
        &mut self,
        content: &[crate::compile::Instruction],
        context: &Context,
        output: &OutputProperties,
        item_separator: Option<&str>,
    ) -> XsltResult<crate::tree::ResultTree> {
        if crate::serialize::builds_a_tree(output) {
            return self.run_to_final_tree(content, context, item_separator, None);
        }
        let raw = self.run_to_raw_result(content, context, item_separator)?;
        let text = crate::serialize::serialize_raw(&raw, output)?;
        Ok(self
            .run_to_final_tree(&[], context, None, None)?
            .with_raw_serialization(text))
    }

    fn run_try(
        &mut self,
        select: Option<&oxixml_xpath::CompiledXPath>,
        content: &[Instruction],
        catches: &[crate::compile::CatchClause],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        // A failure an expression before this one met and did without is no concern of this body.
        self.runtime.global_failure.take();
        let attempt = match select {
            Some(select) => self
                .evaluate(select, context)
                .and_then(|value| Ok(value.into_sequence()?))
                .map(|sequence| (Flow::Normal, sequence.iter().cloned().collect::<Vec<_>>())),
            // The body is collected so that it can be discarded when it fails, not because it
            // is building a value: `xsl:try` does not enter temporary output state, which is
            // what lets `doe-0190` and `doe-0191` keep their disabled escaping.
            None => self
                .run_to_sequence_in_place(content, context)
                .map(|(flow, _, sequence)| (flow, sequence.iter().cloned().collect::<Vec<_>>())),
        };
        // Something in the body may have done without what a limit kept it from getting.
        if let Some(exceeded) = crate::tree::limit_exceeded() {
            return Err(match attempt {
                Err(error) => error.because_of(exceeded),
                Ok(_) => exceeded,
            });
        }
        let error = match attempt {
            // XSLT 3.0 §8.8: `xsl:try` is not a barrier to `xsl:break`. The body succeeded, so
            // what it produced is written and the outcome it ended on — an `xsl:break` that
            // must still end the enclosing `xsl:iterate` (the suite's iterate-035) — is handed
            // on rather than settled here.
            Ok((flow, items)) => {
                for item in &items {
                    out.item(item)?;
                }
                return Ok(flow);
            }
            Err(error) => error,
        };
        // A failure that is this implementation's is the caller's business, not the stylesheet's.
        if error.is_limit() {
            return Err(error);
        }
        // What is caught "does not include errors that occur while evaluating references to
        // variables whose declaration and initialization is outside the xsl:try" (XSLT 3.0 §8.3),
        // which is where every global is declared (`try-028`).
        if let Some(failure) = crate::run::global_failure(&error) {
            return Err(failure);
        }
        // One that something in the body did without is not to be taken for a later equal error.
        self.runtime.global_failure.take();
        let namespace = error.namespace().map(str::to_owned);
        let local = error.code().unwrap_or_default().to_owned();
        for clause in catches {
            if !clause
                .errors
                .iter()
                .any(|test| test.admits(namespace.as_deref(), &local))
            {
                continue;
            }
            let scoped = self.with_error_variables(context, &error);
            return self.emit_selected(clause.select.as_ref(), &clause.content, &scoped, out);
        }
        Err(error)
    }

    /// Binds the `err:` variables an `xsl:catch` body sees.
    fn with_error_variables(&self, context: &Context, error: &XsltError) -> Context {
        let mut scoped = context.clone();
        let bind = |bindings: Bindings, local: &str, value: oxixml_infoset::AtomicValue| {
            bindings.bind(
                ExpandedName::new(Some(crate::error::ERROR_NAMESPACE), local),
                oxixml_xpath::XpathValue::from(Sequence::from(value)),
            )
        };
        // The prefix is part of the value: `{$err:code}` stringifies a `QName` through its
        // lexical form, and every processor writes a specification error as `err:FOAR0001`.
        // `err` is the prefix the compiler already binds to the error namespace whether or not
        // the stylesheet declares it, so it is the one the value carries; an error in some
        // other namespace keeps no prefix, having none to take.
        let prefix = error
            .namespace()
            .filter(|namespace| *namespace == crate::error::ERROR_NAMESPACE)
            .map(|_| "err".to_owned());
        let code = oxixml_infoset::AtomicValue::qname(oxixml_infoset::QNameValue::new(
            prefix,
            error.namespace().map(str::to_owned),
            error.code().unwrap_or_default().to_owned(),
        ));
        let mut bindings = scoped.bindings.bind(
            ExpandedName::new(Some(crate::error::ERROR_NAMESPACE), "code"),
            oxixml_xpath::XpathValue::from(Sequence::from(code)),
        );
        bindings = bind(
            bindings,
            "description",
            oxixml_infoset::AtomicValue::string(error.message()),
        );
        // XSLT 3.0 §8.3 makes `$err:value` "a value associated with the error", which only a
        // construct that supplies one has: a terminating `xsl:message` passes its content
        // (message-0501), and the conditions the specification names raise no value at all.
        bindings = bindings.bind(
            ExpandedName::new(Some(crate::error::ERROR_NAMESPACE), "value"),
            oxixml_xpath::XpathValue::from(error.value().cloned().unwrap_or_else(Sequence::empty)),
        );
        bindings = bind(
            bindings,
            "module",
            oxixml_infoset::AtomicValue::string(
                error
                    .location()
                    .and_then(Location::system_id)
                    .or(self.runtime.base_uri.as_deref())
                    .unwrap_or_default(),
            ),
        );
        // §8.3 declares `$err:line-number` and `$err:column-number` as `xs:integer?`: "the value
        // will be an empty sequence if the information is not available". It is available when
        // the stylesheet was parsed with source positions recorded and the failure came out of
        // an instruction the compiler located; otherwise the *empty* sequence says so, where a
        // sentinel such as `-1` would be read as a real line number (`try-002` accepts the line
        // only as `17` or as nothing at all).
        let location = error.location();
        for (local, coordinate) in [
            ("line-number", location.and_then(Location::line)),
            ("column-number", location.and_then(Location::column)),
        ] {
            let value = match coordinate {
                Some(number) => {
                    Sequence::from(oxixml_infoset::AtomicValue::integer(i64::from(number)))
                }
                None => Sequence::empty(),
            };
            bindings = bindings.bind(
                ExpandedName::new(Some(crate::error::ERROR_NAMESPACE), local),
                oxixml_xpath::XpathValue::from(value),
            );
        }
        scoped.bindings = bindings;
        scoped
    }

    /// Resolves an `error-code` attribute to the name the error is raised under.
    ///
    /// [XSLT 3.0 §23.1](https://www.w3.org/TR/xslt-30/#element-message) expects the effective
    /// value to be an `EQName`, "if the effective value is not a valid EQName, the error code
    /// will have local part XTMM9000", and §23.2 applies the same rule to `xsl:assert`, whose
    /// own default `XTMM9001` stands only for an omitted attribute. The value is an `EQName` once
    /// the XML white space at either end is removed ([`crate::compile::is_eqname`]): one token,
    /// so a no-break space or any white space between its parts — `Q{urn:p} t`, `p: t` — leaves
    /// something that is not one, as do a local part that is no `NCName` (`Q{urn:p}1t`) or
    /// none at all (`Q{urn:p}`). Such a value takes the default code, `XTMM9000`.
    ///
    /// Of an `EQName`, `Q{uri}local` names the namespace outright, its URI collapsed as in any
    /// other `URIQualifiedName` ([`crate::compile::collapse_xml_whitespace`]), so `Q{ urn:p }t`
    /// is `t` in `urn:p`; a prefix is resolved against the namespaces in scope where the
    /// attribute was written, and an unprefixed name is in no namespace.
    ///
    /// A name that cannot be had at all, because the value template raises an error or a prefix is
    /// not bound, is no valid `EQName` either: a message "must not" make the transformation fail
    /// in a way of its own.
    pub(super) fn error_name(
        &self,
        code: Option<&crate::compile::ErrorCode>,
        absent: &str,
        context: &Context,
    ) -> (Option<String>, String) {
        let specification = |local: &str| {
            (
                Some(crate::error::ERROR_NAMESPACE.to_owned()),
                local.to_owned(),
            )
        };
        match code {
            None => specification(absent),
            Some(code) => self
                .evaluate_avt(&code.template, context)
                .ok()
                .and_then(|lexical| expand_error_code(&lexical, &code.namespaces))
                .unwrap_or_else(|| specification("XTMM9000")),
        }
    }

    /// Emits either a `select` expression's items or a sequence constructor's output.
    pub(super) fn emit_selected(
        &mut self,
        select: Option<&oxixml_xpath::CompiledXPath>,
        content: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        match select {
            Some(select) => {
                let value = self.evaluate(select, context)?.into_sequence()?;
                for item in value.iter() {
                    out.item(item)?;
                }
                Ok(Flow::Normal)
            }
            None => self.run_plain(content, context, out),
        }
    }

    fn literal_element(
        &mut self,
        literal: &LiteralElement,
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let name = self.aliased_element_name(&literal.name);
        let prefix = (name.namespace() == literal.name.namespace())
            .then(|| literal.prefix.clone())
            .flatten();
        out.start_element_with(name, prefix, literal.inherit_namespaces)?;
        for (prefix, uri) in &literal.namespaces {
            let uri = self.aliased_namespace(uri);
            out.namespace(prefix.clone(), &uri)?;
        }
        self.apply_attribute_sets(&literal.use_attribute_sets, context, out)?;
        for (name, prefix, value) in &literal.attributes {
            let value = self.evaluate_avt(value, context)?;
            out.attribute(self.aliased_name(name), prefix.clone(), value)?;
        }
        let flow = self.run_sequence(&literal.content, context, out)?;
        out.end_element()?;
        Ok(flow)
    }

    /// Applies `xsl:namespace-alias` to an *attribute* name written in the stylesheet.
    ///
    /// An unprefixed attribute name is in no namespace and stays there: the default namespace
    /// never applies to an attribute, so `xsl:namespace-alias` declaring `#default` as its
    /// stylesheet-prefix leaves `proc="bah"` alone while it rewrites the element around it
    /// (`namespace-alias-1904`).
    fn aliased_name(&self, name: &ExpandedName) -> ExpandedName {
        match name.namespace() {
            Some(namespace) => self.rename(name, namespace),
            None => name.clone(),
        }
    }

    /// Applies `xsl:namespace-alias` to a literal result *element* name.
    ///
    /// [XSLT 3.0 §11.1.4](https://www.w3.org/TR/xslt-30/#namespace-aliasing) lets the
    /// stylesheet-prefix be `#default`, which names the null namespace — so an element written
    /// with no prefix at all is aliased too. `namespace-alias-1901` and `namespace-alias-1904`
    /// both alias `#default` to the XSLT namespace and expect a bare `<stylesheet>` in the
    /// stylesheet to become `{http://www.w3.org/1999/XSL/Transform}stylesheet` in the result.
    fn aliased_element_name(&self, name: &ExpandedName) -> ExpandedName {
        self.rename(name, name.namespace().unwrap_or_default())
    }

    /// `name` with `namespace` replaced by whatever the alias table maps it to.
    fn rename(&self, name: &ExpandedName, namespace: &str) -> ExpandedName {
        let replacement = self.aliased_namespace(namespace);
        if replacement == namespace {
            return name.clone();
        }
        ExpandedName::new(
            (!replacement.is_empty()).then_some(replacement),
            name.local_name(),
        )
    }

    fn aliased_namespace(&self, namespace: &str) -> String {
        let mut best: Option<(usize, &str)> = None;
        for (from, to, precedence) in &self.ir().namespace_aliases {
            if from == namespace && best.is_none_or(|(current, _)| *precedence >= current) {
                best = Some((*precedence, to.as_str()));
            }
        }
        best.map_or_else(|| namespace.to_owned(), |(_, to)| to.to_owned())
    }

    pub(super) fn copy(
        &mut self,
        content: &[Instruction],
        use_attribute_sets: &[ExpandedName],
        copy_namespaces: bool,
        inherit_namespaces: bool,
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let Some(Item::Node(node)) = &context.item else {
            if let Some(Item::Atomic(value)) = &context.item {
                out.atomic(value.clone())?;
                return Ok(Flow::Normal);
            }
            if context.item.is_some() {
                return Ok(Flow::Normal);
            }
            // XSLT 3.0 §11.9.1: with no `select`, `xsl:copy` needs a context item.
            return Err(XsltError::dynamic(
                "XTTE0945",
                "xsl:copy has no select attribute and there is no context item",
            ));
        };
        match node.node_kind() {
            NodeKind::Element => {
                let name = node
                    .node_name()
                    .unwrap_or_else(|| ExpandedName::new(None::<&str>, "element"));
                let prefix = node.namespaces().into_iter().find_map(|binding| {
                    (Some(binding.string_value().as_str()) == name.namespace())
                        .then(|| binding.node_name().map(|n| n.local_name().to_owned()))
                        .flatten()
                });
                out.start_element_with(name, prefix, inherit_namespaces)?;
                // XSLT 3.0 §11.9.1: "when a node is copied, its base URI is copied".
                out.note_copied_base_uri(node.base_uri());
                if copy_namespaces {
                    for binding in node.namespaces() {
                        let prefix = binding.node_name().map(|n| n.local_name().to_owned());
                        if prefix.as_deref() == Some("xml") {
                            continue;
                        }
                        out.namespace(prefix, &binding.string_value())?;
                    }
                }
                self.apply_attribute_sets(use_attribute_sets, context, out)?;
                let flow = self.run_sequence(content, context, out)?;
                out.end_element()?;
                Ok(flow)
            }
            // The copy survives as a document node of its own, so it carries the original's
            // document URI and DTD declarations — `unparsed-entity-06` reads back through
            // `fn:unparsed-entity-uri` what `<xsl:copy/>` produced.
            NodeKind::Document if out.wants_document_item() => {
                let tree = self.run_to_document_copy(content, context, node)?;
                out.append_node(&tree.root())?;
                Ok(Flow::Normal)
            }
            NodeKind::Document => {
                // XSLT 3.0 §11.9.1 makes this build a *document node*, whose content may hold
                // neither an attribute nor a namespace node; writing the content straight into
                // whatever element happens to be open around the instruction would silently
                // attach one to that element instead of reporting `XTDE0420`. Only the content
                // survives here — the document node itself is replaced by its children — so
                // there are no document properties to carry.
                let tree = self.run_to_tree_in_place(content, context)?;
                for child in tree.root().children() {
                    out.copy_node(&child)?;
                }
                Ok(Flow::Normal)
            }
            NodeKind::Attribute | NodeKind::Namespace => {
                out.copy_node(node)?;
                Ok(Flow::Normal)
            }
            _ => {
                out.copy_node(node)?;
                Ok(Flow::Normal)
            }
        }
    }

    pub(super) fn apply_attribute_sets(
        &mut self,
        names: &[ExpandedName],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<()> {
        // Sets that use each other may form a long chain, though never a circle.
        self.check_stack()?;
        // XSLT 3.0 §10.2: an attribute set is a *declaration*, so only global variables and
        // parameters are in scope inside it — the local variables in force where the set is
        // used are not (the suite's attribute-set-1802). The focus, by contrast, is the one the
        // using instruction has.
        let mut context = context.clone();
        context.bindings = Bindings::default();
        let context = &context;
        for name in names {
            let sets = Arc::clone(&self.runtime.ir);
            let Some(definitions) = sets.attribute_sets.get(name) else {
                return Err(XsltError::dynamic(
                    "XTSE0710",
                    format!("no xsl:attribute-set named `{name}` is declared"),
                ));
            };
            let mut ordered: Vec<&crate::compile::AttributeSet> = definitions.iter().collect();
            ordered.sort_by_key(|definition| definition.import_precedence);
            for definition in ordered {
                self.apply_attribute_sets(&definition.uses, context, out)?;
                self.run_sequence(&definition.content, context, out)?;
            }
        }
        Ok(())
    }
}

/// Resolves a `QName` computed at run time against the namespace bindings the instruction saw.
///
/// [XSLT 3.0 §11.3](https://www.w3.org/TR/xslt-30/#creating-attributes) and
/// [§11.2.2](https://www.w3.org/TR/xslt-30/#xsl-element-name) give `xsl:attribute` and
/// `xsl:element` the *same* two failure conditions — the effective `name` is not a lexical
/// `QName`, or its prefix is not bound — but under *different* codes: `XTDE0850`/`XTDE0860` for
/// an attribute, `XTDE0820`/`XTDE0830` for an element, which `attribute` tells apart. A lexical
/// `QName` is what remains once leading and trailing white space is removed
/// ([§5.1.1](https://www.w3.org/TR/xslt-30/#dt-lexical-qname)), and only XML white space is, so a
/// name padded with a no-break space is malformed.
///
/// # Errors
///
/// A malformed name is `XTDE0850` (`attribute`) or `XTDE0820` (element); an unbound prefix is
/// `XTDE0860` (`attribute`) or `XTDE0830` (element).
pub(crate) fn resolve_computed_name(
    lexical: &str,
    namespace: Option<&str>,
    prefixes: &[(String, String)],
    attribute: bool,
) -> XsltResult<(ExpandedName, Option<String>)> {
    let malformed_name_code = if attribute { "XTDE0850" } else { "XTDE0820" };
    let unbound_prefix_code = if attribute { "XTDE0860" } else { "XTDE0830" };
    let lexical = crate::compile::trim_xml_whitespace(lexical);
    let (prefix, local) = match lexical.split_once(':') {
        Some((prefix, local)) => (Some(prefix.to_owned()), local),
        None => (None, lexical),
    };
    if !is_ncname(local) || prefix.as_deref().is_some_and(|prefix| !is_ncname(prefix)) {
        return Err(XsltError::dynamic(
            malformed_name_code,
            format!("`{lexical}` is not a valid QName"),
        ));
    }
    if local == "xmlns" && prefix.is_none() && attribute {
        return Err(XsltError::dynamic(
            "XTDE0855",
            "an attribute may not be named `xmlns`",
        ));
    }
    let uri = match namespace {
        Some(namespace) => (!namespace.is_empty()).then(|| namespace.to_owned()),
        None => match &prefix {
            Some(prefix) if prefix == "xml" => Some(XML_NAMESPACE.to_owned()),
            Some(prefix) => Some(
                prefixes
                    .iter()
                    .find(|(candidate, _)| candidate == prefix)
                    .map(|(_, uri)| uri.clone())
                    .ok_or_else(|| {
                        XsltError::dynamic(
                            unbound_prefix_code,
                            format!("the prefix `{prefix}` is not bound"),
                        )
                    })?,
            ),
            None if attribute => None,
            None => prefixes
                .iter()
                .find(|(candidate, _)| candidate.is_empty())
                .map(|(_, uri)| uri.clone()),
        },
    };
    if uri.as_deref() == Some(XMLNS_NAMESPACE) {
        // The two instructions part company again here: [§11.3](https://www.w3.org/TR/xslt-30/#creating-attributes)
        // makes an `xsl:attribute` whose namespace is the `xmlns` namespace `XTDE0865`
        // (`namespace-2623` builds the URI out of an attribute value template so that no static
        // check can see it), while [§11.2.2](https://www.w3.org/TR/xslt-30/#xsl-element-name)
        // gives `xsl:element` `XTDE0835` for the same fault.
        return Err(XsltError::dynamic(
            if attribute { "XTDE0865" } else { "XTDE0835" },
            "a name may not be in the xmlns namespace",
        ));
    }
    let prefix = match (&uri, prefix) {
        (Some(_), Some(prefix)) => Some(prefix),
        (Some(uri), None) if uri == XSLT_NAMESPACE => None,
        (Some(_), None) if attribute => None,
        (_, prefix) => prefix,
    };
    Ok((ExpandedName::new(uri, local), prefix))
}

/// The checks [XSLT 3.0 §11.7](https://www.w3.org/TR/xslt-30/#creating-namespace-nodes) puts
/// on the namespace node `xsl:namespace` constructs.
///
/// The instruction's `name` is a prefix and its content is a URI, and each has its own error
/// code: a name that is neither empty nor an `NCName`, or that is `xmlns`, is `XTDE0920`; an
/// empty URI is `XTDE0930`; a URI outside the lexical space of `xs:anyURI`, or the reserved
/// `http://www.w3.org/2000/xmlns/`, is `XTDE0905`; and binding the `xml` prefix to anything but
/// the XML namespace — or that namespace to anything but `xml` — is `XTDE0925`.
pub(super) fn check_namespace_instruction(prefix: &str, uri: &str) -> XsltResult<()> {
    if prefix == "xmlns" || (!prefix.is_empty() && !oxixml_qname::is_ncname(prefix)) {
        return Err(XsltError::dynamic(
            "XTDE0920",
            format!("`{prefix}` is not a namespace prefix xsl:namespace may create"),
        ));
    }
    if uri.is_empty() {
        return Err(XsltError::dynamic(
            "XTDE0930",
            "xsl:namespace was given a zero-length namespace URI",
        ));
    }
    if (prefix == "xml") != (uri == oxixml_qname::XML_NAMESPACE) {
        return Err(XsltError::dynamic(
            "XTDE0925",
            "the `xml` prefix and the XML namespace may only be bound to each other",
        ));
    }
    // `xs:anyURI` has `whiteSpace="collapse"`, so a value that is only whitespace has nothing
    // left to validate — `on-empty-115b` builds exactly that and expects no error.
    //
    // The lexical space itself is the data type's, not the IRI grammar's: XSD 1.1 §3.3.17 maps a
    // lexical form to an IRI by escaping the characters an IRI may not carry ("disallowed
    // characters … are escaped"), so a URI holding a space or a quotation mark is a perfectly
    // good `xs:anyURI` (`snapshot-0103` binds a namespace to `http://www.example.com/"` and
    // expects it to be accepted). Asking the atomic type settles it the same way every cast to
    // `xs:anyURI` in this workspace does, rather than a second, stricter rule written here.
    let candidate = uri.xml_trim();
    if uri == "http://www.w3.org/2000/xmlns/"
        || (!candidate.is_empty()
            && oxixml_infoset::AtomicValue::parse(oxixml_infoset::AtomicType::AnyUri, candidate)
                .is_err())
    {
        return Err(XsltError::dynamic(
            "XTDE0905",
            format!("`{uri}` is not in the lexical space of xs:anyURI"),
        ));
    }
    Ok(())
}

/// Inserts a space after every hyphen that is followed by another hyphen or that ends the
/// string, which [XSLT 3.0 §11.8](https://www.w3.org/TR/xslt-30/#creating-comments) requires of
/// the content of a comment.
pub(super) fn space_out_hyphens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        out.push(character);
        if character == '-' && matches!(characters.peek(), Some('-') | None) {
            out.push(' ');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computed_names_resolve_against_the_snapshot() -> XsltResult<()> {
        let prefixes = vec![
            ("p".to_owned(), "urn:p".to_owned()),
            (String::new(), "urn:default".to_owned()),
        ];
        let (name, prefix) = resolve_computed_name("p:a", None, &prefixes, false)?;
        assert_eq!(name, ExpandedName::new(Some("urn:p"), "a"));
        assert_eq!(prefix.as_deref(), Some("p"));

        let (name, _) = resolve_computed_name("a", None, &prefixes, false)?;
        assert_eq!(name, ExpandedName::new(Some("urn:default"), "a"));

        let (name, _) = resolve_computed_name("a", None, &prefixes, true)?;
        assert_eq!(name, ExpandedName::new(None::<&str>, "a"));

        assert_eq!(
            resolve_computed_name("q:a", None, &prefixes, false)
                .expect_err("unbound")
                .code(),
            Some("XTDE0830")
        );
        assert_eq!(
            resolve_computed_name("not a name", None, &prefixes, false)
                .expect_err("malformed")
                .code(),
            Some("XTDE0820")
        );
        Ok(())
    }

    /// `xsl:attribute`'s computed name shares `xsl:element`'s two failure conditions but not
    /// their codes — the suite's error-0850a and error-0860a turn on exactly this distinction.
    #[test]
    fn attribute_computed_names_use_their_own_codes() {
        let prefixes = vec![("p".to_owned(), "urn:p".to_owned())];
        assert_eq!(
            resolve_computed_name("a#", None, &prefixes, true)
                .expect_err("`a#` is not a QName")
                .code(),
            Some("XTDE0850")
        );
        assert_eq!(
            resolve_computed_name("your:ns", None, &prefixes, true)
                .expect_err("`your` is not bound")
                .code(),
            Some("XTDE0860")
        );
        // The element codes are unaffected.
        assert_eq!(
            resolve_computed_name("a#", None, &prefixes, false)
                .expect_err("`a#` is not a QName")
                .code(),
            Some("XTDE0820")
        );
        assert_eq!(
            resolve_computed_name("your:ns", None, &prefixes, false)
                .expect_err("`your` is not bound")
                .code(),
            Some("XTDE0830")
        );
    }
}
