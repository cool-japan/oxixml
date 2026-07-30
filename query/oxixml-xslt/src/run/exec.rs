//! The instruction interpreter.

use super::{Bindings, Context, Emitter, Transformer};
use crate::compile::{
    Grouping, Instruction, LiteralElement, ModeRef, NoMatchPolicy, ParamDecl, SortKey, Template,
    VariableDecl, WithParam,
};
use crate::error::{XsltError, XsltResult};
use crate::names::XSLT_NAMESPACE;
use oxixml_infoset::{ExpandedName, Item, NodeKind, NodeRef, Sequence, XdmNode};
use oxixml_qname::{XML_NAMESPACE, XMLNS_NAMESPACE, is_ncname};
use oxixml_xpath::XpathValue;
use std::sync::Arc;

/// The error a terminating `xsl:message` raises when its `error-code` is absent, cannot be
/// resolved, or does not even lexically look like a `QName` —
/// [XSLT 3.0 §6.7](https://www.w3.org/TR/xslt-30/#element-message)'s default `err:XTMM9000`.
fn default_error_code() -> (Option<String>, String) {
    (
        Some(crate::error::ERROR_NAMESPACE.to_owned()),
        "XTMM9000".to_owned(),
    )
}

/// The string value of a sequence, as `xsl:assert` and `xsl:message` form their description.
fn sequence_text(sequence: &Sequence) -> XsltResult<String> {
    let mut out = String::new();
    for item in sequence.iter() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&item.string_value()?);
    }
    Ok(out)
}

/// How a sequence constructor finished.
#[derive(Debug)]
pub(crate) enum Flow {
    /// It ran to the end.
    Normal,
    /// `xsl:break` was reached, with the value it produced.
    Break(Sequence),
    /// `xsl:next-iteration` was reached, with the parameters it supplied.
    NextIteration(Vec<(ExpandedName, XpathValue)>),
}

impl Flow {
    fn is_normal(&self) -> bool {
        matches!(self, Self::Normal)
    }
}

impl Transformer {
    /// Runs a sequence constructor.
    ///
    /// # Errors
    ///
    /// Any dynamic error the instructions raise.
    pub(crate) fn run_sequence(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        // `xsl:on-empty` and `xsl:on-non-empty` ask about the *other* instructions of the same
        // sequence constructor, so their emptiness is settled before anything is written.
        if instructions
            .iter()
            .any(|instruction| matches!(instruction, Instruction::OnEmpty { .. }))
        {
            let empty = self.probe_emptiness(instructions, context)?;
            return self.run_gated(instructions, context, out, empty);
        }
        self.run_plain(instructions, context, out)
    }

    /// Runs the instructions that are not `xsl:on-empty`/`xsl:on-non-empty` into a throwaway
    /// emitter, to learn whether they produce anything.
    fn probe_emptiness(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
    ) -> XsltResult<bool> {
        let ordinary: Vec<&Instruction> = instructions
            .iter()
            .filter(|instruction| !matches!(instruction, Instruction::OnEmpty { .. }))
            .collect();
        // An attribute or namespace node counts as content for `xsl:on-empty`, but writing one
        // at the top of the free-standing probe tree is not allowed; seeing that refusal is
        // itself the answer.
        let mut attributes_written = false;
        let mut probe = Emitter::tree();
        let quiet = self.runtime.messages.borrow().len();
        let mut scoped = context.clone();
        for instruction in ordinary {
            if let Instruction::Variable(declaration) = instruction {
                let value = self.variable_value(declaration, &scoped)?;
                scoped.bindings = scoped.bindings.bind(declaration.name.clone(), value);
                continue;
            }
            match self.run_instruction(instruction, &scoped, &mut probe) {
                Ok(_) => {}
                Err(error) if error.is("XTDE0410") || error.is("XTDE0420") => {
                    attributes_written = true;
                }
                Err(error) => return Err(error),
            }
        }
        // The probe is not part of the transformation, so anything it said is forgotten.
        self.runtime.messages.borrow_mut().truncate(quiet);
        Ok(!attributes_written && probe.is_empty())
    }

    fn run_gated(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
        out: &mut Emitter,
        empty: bool,
    ) -> XsltResult<Flow> {
        let mut context = context.clone();
        for instruction in instructions {
            if let Instruction::OnEmpty {
                expect_empty,
                select,
                content,
            } = instruction
            {
                if *expect_empty == empty {
                    let flow = self.emit_selected(select.as_ref(), content, &context, out)?;
                    if !flow.is_normal() {
                        return Ok(flow);
                    }
                }
                continue;
            }
            if let Instruction::Variable(declaration) = instruction {
                let value = self.variable_value(declaration, &context)?;
                context.bindings = context.bindings.bind(declaration.name.clone(), value);
                continue;
            }
            let flow = self.run_instruction(instruction, &context, out)?;
            if !flow.is_normal() {
                return Ok(flow);
            }
        }
        Ok(Flow::Normal)
    }

    fn run_plain(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let mut context = context.clone();
        for instruction in instructions {
            if let Instruction::Variable(declaration) = instruction {
                let value = self.variable_value(declaration, &context)?;
                context.bindings = context.bindings.bind(declaration.name.clone(), value);
                continue;
            }
            let flow = self.run_instruction(instruction, &context, out)?;
            if !flow.is_normal() {
                return Ok(flow);
            }
        }
        Ok(Flow::Normal)
    }

    /// The value a variable declaration binds.
    ///
    /// # Errors
    ///
    /// Any dynamic error the declaration raises.
    pub(crate) fn variable_value(
        &mut self,
        declaration: &VariableDecl,
        context: &Context,
    ) -> XsltResult<XpathValue> {
        let value = self.bound_value(
            declaration.select.as_ref(),
            &declaration.content,
            declaration.as_type.is_some(),
            context,
        )?;
        match &declaration.as_type {
            // XSLT 3.0 §9.2: the value of an `xsl:variable` with `as` is converted to the
            // required type, and a failure is `XTTE0570`.
            Some(required) => required.convert(
                value,
                "XTTE0570",
                &format!("the value of the variable `{}`", declaration.name),
            ),
            None => Ok(value),
        }
    }

    /// The value a `select` attribute or a sequence constructor produces.
    ///
    /// Without an `as` attribute the constructor builds a *tree*, which is what XSLT 1.0 calls
    /// a result tree fragment; with one it builds a sequence.
    ///
    /// # Errors
    ///
    /// Any dynamic error the expression or the constructor raises.
    pub(crate) fn bound_value(
        &mut self,
        select: Option<&oxixml_xpath::CompiledXPath>,
        content: &[Instruction],
        typed: bool,
        context: &Context,
    ) -> XsltResult<XpathValue> {
        match select {
            Some(select) => self.evaluate(select, context),
            None if content.is_empty() && typed => Ok(XpathValue::from(Sequence::empty())),
            None if typed => {
                let (_, sequence) = self.run_to_sequence(content, context)?;
                Ok(XpathValue::from(sequence))
            }
            None => {
                let tree = self.run_to_tree(content, context)?;
                Ok(XpathValue::from(Sequence::from(tree.root())))
            }
        }
    }

    /// Calls an `xsl:function`.
    ///
    /// # Errors
    ///
    /// `XPST0017` when no such function is declared — XSLT 3.0 §10.3 makes a call on an
    /// undeclared stylesheet function that static error, and the compiler normally rejects it
    /// before a transformation starts, so this branch is defensive — plus any dynamic error the
    /// body raises.
    pub(crate) fn call_user_function(
        &mut self,
        name: &ExpandedName,
        arity: usize,
        arguments: &[Sequence],
    ) -> XsltResult<Sequence> {
        let ir = Arc::clone(&self.runtime.ir);
        let Some(function) = ir.functions.get(&(name.clone(), arity)) else {
            return Err(XsltError::dynamic(
                "XPST0017",
                format!("no xsl:function named `{name}` of arity {arity} is declared"),
            ));
        };
        let mut bindings = Bindings::default();
        for (parameter, value) in function.params.iter().zip(arguments.iter()) {
            let mut value = XpathValue::from(value.clone());
            // XSLT 3.0 §10.3 makes a call on a stylesheet function an ordinary XPath function
            // call, whose arguments are converted by the function conversion rules; a failure
            // is therefore the XPath type error `XPTY0004`. (XSLT 2.0 gave this its own code,
            // `XTTE0790`, which XSLT 3.0 dropped — the error catalogue no longer lists it, and
            // the suite forked error-0790a into an `XSLT20` case expecting `XTTE0790` and an
            // `XSLT30+` case, error-0790a3, expecting `XPTY0004`.)
            if let Some(required) = &parameter.as_type {
                value = required.convert(
                    value,
                    "XPTY0004",
                    &format!("the argument for the parameter `{}`", parameter.name),
                )?;
            }
            bindings = bindings.bind(parameter.name.clone(), value);
        }
        let mut context = Context::new(None);
        context.bindings = bindings;
        self.enter()?;
        let result = self.run_to_sequence(&function.content, &context);
        self.leave();
        let sequence = result?.1;
        match &ir
            .functions
            .get(&(name.clone(), arity))
            .and_then(|f| f.as_type.clone())
        {
            // XSLT 3.0 §10.3: the body's result is converted to the `as` type, and a failure
            // is `XTTE0780`.
            Some(required) => Ok(required
                .convert(
                    XpathValue::from(sequence),
                    "XTTE0780",
                    &format!("the result of the function `{name}`"),
                )?
                .into_sequence()?),
            None => Ok(sequence),
        }
    }

    fn run_instruction(
        &mut self,
        instruction: &Instruction,
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        self.charge()?;
        match instruction {
            Instruction::Variable(_) => Ok(Flow::Normal),
            Instruction::Text {
                text,
                disable_escaping,
            } => {
                out.text_node(text, *disable_escaping);
                Ok(Flow::Normal)
            }
            Instruction::TextTemplate {
                template,
                disable_escaping,
            } => {
                let text = self.evaluate_avt(template, context)?;
                out.text(&text, *disable_escaping);
                Ok(Flow::Normal)
            }
            Instruction::Literal(literal) => self.literal_element(literal, context, out),
            Instruction::ValueOf {
                select,
                content,
                separator,
                disable_escaping,
            } => {
                let separator = match separator {
                    Some(avt) => self.evaluate_avt(avt, context)?,
                    None if select.is_some()
                        && self.ir().version != crate::compile::XsltVersion::V10 =>
                    {
                        " ".to_owned()
                    }
                    None => String::new(),
                };
                let text = match select {
                    Some(select) => self.evaluate_string(select, context, &separator)?,
                    None => self.run_to_simple_content(content, context, &separator)?,
                };
                out.text_node(&text, *disable_escaping);
                Ok(Flow::Normal)
            }
            Instruction::Sequence { select, content } => {
                match select {
                    Some(select) => {
                        let value = self.evaluate(select, context)?;
                        let sequence = value.into_sequence()?;
                        for item in sequence.iter() {
                            out.item(item)?;
                        }
                    }
                    None => {
                        let (_, sequence) = self.run_to_sequence(content, context)?;
                        for item in sequence.iter() {
                            out.item(item)?;
                        }
                    }
                }
                Ok(Flow::Normal)
            }
            Instruction::CopyOf {
                select,
                copy_namespaces,
            } => {
                let value = self.evaluate(select, context)?;
                for item in value.into_sequence()?.iter() {
                    match item {
                        Item::Node(node) => out.copy_node_with(node, *copy_namespaces)?,
                        other => out.item(other)?,
                    }
                }
                Ok(Flow::Normal)
            }
            Instruction::Copy {
                select,
                content,
                use_attribute_sets,
                copy_namespaces,
            } => {
                let scoped = match select {
                    Some(select) => {
                        let value = self.evaluate(select, context)?;
                        // XSLT 3.0 §11.9.1: the `select` expression of `xsl:copy` must yield
                        // at most one item.
                        if value.len() > 1 {
                            return Err(XsltError::dynamic(
                                "XTTE3180",
                                "the select expression of xsl:copy produced more than one item",
                            ));
                        }
                        let Some(item) = value.first().and_then(|item| item.as_item().cloned())
                        else {
                            // An empty `select` copies nothing at all.
                            return Ok(Flow::Normal);
                        };
                        let mut scoped = context.clone();
                        scoped.item = Some(item);
                        scoped.position = 1;
                        scoped.size = 1;
                        // XSLT 3.0 §5.5: an instruction that changes the focus leaves the
                        // current template rule absent, so an `xsl:next-match` inside is
                        // `XTDE0560`.
                        scoped.rule = None;
                        scoped
                    }
                    None => context.clone(),
                };
                self.copy(content, use_attribute_sets, *copy_namespaces, &scoped, out)
            }
            Instruction::ApplyTemplates {
                select,
                mode,
                sort,
                params,
            } => self.apply_templates(select.as_ref(), mode, sort, params, context, out),
            Instruction::ApplyImports { params } => self.apply_next(params, context, out, true),
            Instruction::NextMatch { params } => self.apply_next(params, context, out, false),
            Instruction::CallTemplate { name, params } => {
                self.call_template(name, params, context, out)
            }
            Instruction::ForEach {
                select,
                sort,
                content,
            } => {
                let value = self.evaluate(select, context)?;
                let mut items: Vec<Item> = value.into_sequence()?.into_items();
                if !sort.is_empty() {
                    items = self.sort_items(items, sort, context)?;
                }
                let size = items.len();
                for (offset, item) in items.into_iter().enumerate() {
                    let scoped = context.with_focus(item, offset + 1, size);
                    let flow = self.run_sequence(content, &scoped, out)?;
                    if !flow.is_normal() {
                        return Ok(flow);
                    }
                }
                Ok(Flow::Normal)
            }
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
                content,
            } => {
                let lexical = self.evaluate_avt(name, context)?;
                let namespace = match namespace {
                    Some(avt) => Some(self.evaluate_avt(avt, context)?),
                    None => None,
                };
                let (expanded, prefix) =
                    resolve_computed_name(&lexical, namespace.as_deref(), prefixes, false)?;
                out.start_element(expanded, prefix);
                self.apply_attribute_sets(use_attribute_sets, context, out)?;
                let flow = self.run_sequence(content, context, out)?;
                out.end_element()?;
                Ok(flow)
            }
            Instruction::Attribute {
                name,
                namespace,
                prefixes,
                select,
                separator,
                content,
            } => {
                let lexical = self.evaluate_avt(name, context)?;
                let namespace = match namespace {
                    Some(avt) => Some(self.evaluate_avt(avt, context)?),
                    None => None,
                };
                let (expanded, prefix) =
                    resolve_computed_name(&lexical, namespace.as_deref(), prefixes, true)?;
                let separator = match separator {
                    Some(avt) => self.evaluate_avt(avt, context)?,
                    None if select.is_some() => " ".to_owned(),
                    None => String::new(),
                };
                let value = match select {
                    Some(select) => self.evaluate_string(select, context, &separator)?,
                    None => self.run_to_simple_content(content, context, &separator)?,
                };
                out.attribute(expanded, prefix, value)?;
                Ok(Flow::Normal)
            }
            Instruction::Namespace {
                name,
                select,
                content,
            } => {
                let prefix = self.evaluate_avt(name, context)?;
                // XSLT 3.0 §5.7.2: instructions without a `separator` attribute always use
                // a single space, whether the content came from `select` or from a sequence
                // constructor.
                let uri = match select {
                    Some(select) => self.evaluate_string(select, context, " ")?,
                    None => self.run_to_simple_content(content, context, " ")?,
                };
                check_namespace_instruction(&prefix, &uri)?;
                out.namespace((!prefix.is_empty()).then_some(prefix), &uri)?;
                Ok(Flow::Normal)
            }
            Instruction::Comment { select, content } => {
                let text = match select {
                    Some(select) => self.evaluate_string(select, context, " ")?,
                    None => self.run_to_simple_content(content, context, " ")?,
                };
                // XSLT 3.0 §11.8 replaced the 2.0 error with a recovery: "the processor must
                // insert a space after each hyphen that is followed by another hyphen or that
                // ends the comment".
                out.comment(&space_out_hyphens(&text));
                Ok(Flow::Normal)
            }
            Instruction::ProcessingInstruction {
                name,
                select,
                content,
            } => {
                let target = self.evaluate_avt(name, context)?;
                let text = match select {
                    Some(select) => self.evaluate_string(select, context, " ")?,
                    None => self.run_to_simple_content(content, context, " ")?,
                };
                // XSLT 3.0 §11.9: a `?>` in the content is repaired by inserting a space
                // between the two characters, rather than reported.
                let text = text.replace("?>", "? >");
                out.processing_instruction(&target, text.trim_start())?;
                Ok(Flow::Normal)
            }
            Instruction::Document { content } => {
                // XSLT 3.0 §11.9: the instruction constructs a document node, which at the
                // top level of a sequence is itself the item.
                let tree = self.run_to_tree(content, context)?;
                out.append_node(&tree.root())?;
                Ok(Flow::Normal)
            }
            Instruction::Number(spec) => {
                let text = self.format_number_instruction(spec, context)?;
                out.text(&text, false);
                Ok(Flow::Normal)
            }
            Instruction::Message {
                select,
                content,
                terminate,
                error_code,
            } => {
                // XSLT 3.0 §6.7 (suite: bug 30283 — "the XSLT 3.0 spec is clear that the
                // transformation must not fail"): a dynamic error evaluating the message's own
                // `select` or content — dividing by zero, or a sequence `xsl:value-of`'s string
                // reduction cannot convert, such as a map, an array or a function item — must
                // not abort the transformation. The instruction recovers, treating the message
                // text as unavailable ("the message content is undefined", as the suite's own
                // map/function-item cases put it), rather than propagating the failure.
                let text = match select {
                    Some(select) => self.evaluate_string(select, context, " "),
                    None => self
                        .run_to_tree(content, context)
                        .map(|tree| tree.root().string_value()),
                }
                .unwrap_or_default();
                self.runtime.messages.borrow_mut().push(text.clone());
                let terminate = self.evaluate_avt(terminate, context)?;
                if !matches!(terminate.trim(), "yes" | "true" | "1") {
                    return Ok(Flow::Normal);
                }
                // XSLT 3.0 §6.7: a terminating message raises `XTMM9000` unless `error-code`
                // names another error — and falls back to `XTMM9000` too when `error-code`
                // cannot be resolved at all, for the same "must not abort" reason as above.
                let (namespace, local) = match error_code {
                    Some(code) => self.resolve_error_code(code, context),
                    None => Ok(default_error_code()),
                }
                .unwrap_or_else(|_| default_error_code());
                Err(XsltError::named(namespace, local, text))
            }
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
            } => {
                let items = match select {
                    Some(select) => self
                        .evaluate(select, context)?
                        .into_sequence()?
                        .into_items(),
                    None => self.run_to_sequence(content, context)?.1.into_items(),
                };
                let sorted = self.sort_items(items, sort, context)?;
                for item in &sorted {
                    out.item(item)?;
                }
                Ok(Flow::Normal)
            }
            Instruction::ResultDocument {
                href,
                output,
                content,
            } => {
                // XSLT 3.0 §23.1: the instruction may not be evaluated in temporary output
                // state.
                if self.runtime.temporary_output.get() > 0 {
                    return Err(XsltError::dynamic(
                        "XTDE1480",
                        "xsl:result-document was evaluated in temporary output state",
                    ));
                }
                let href = match href {
                    Some(avt) => self.evaluate_avt(avt, context)?,
                    None => String::new(),
                };
                if href.is_empty() {
                    // `href=""` — and no `href` at all — names the principal result, whose
                    // serialization parameters this instruction then supplies.
                    *self.runtime.principal_output.borrow_mut() = Some(Arc::clone(output));
                    return self.run_plain(content, context, out);
                }
                let resolved = match &self.runtime.base_uri {
                    Some(base) => crate::resolve::resolve_uri(&href, Some(base)),
                    None => href,
                };
                // XSLT 3.0 §18.9: `fn:current-output-uri()` reports this destination while
                // the instruction's content is being evaluated; pop it again — even on
                // failure — so a sibling or an enclosing instruction does not inherit it.
                self.runtime
                    .open_result_document_uris
                    .borrow_mut()
                    .push(resolved.clone());
                let tree = self.run_to_final_tree(content, context);
                self.runtime.open_result_document_uris.borrow_mut().pop();
                let tree = tree?;
                let text = super::serialize(&tree, output);
                // XSLT 3.0 §23.1: no two final result trees may share a URI.
                if self
                    .runtime
                    .result_documents
                    .borrow()
                    .iter()
                    .any(|(existing, _)| *existing == resolved)
                {
                    return Err(XsltError::dynamic(
                        "XTDE1490",
                        format!("two result documents were written to `{resolved}`"),
                    ));
                }
                self.runtime
                    .result_documents
                    .borrow_mut()
                    .push((resolved, text));
                Ok(Flow::Normal)
            }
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
            } => {
                if self
                    .evaluate(test, context)?
                    .into_sequence()?
                    .effective_boolean_value()?
                {
                    return Ok(Flow::Normal);
                }
                let (namespace, local) = match error_code {
                    Some(code) => self.resolve_error_code(code, context)?,
                    // [XSLT 3.0 §4.4](https://www.w3.org/TR/xslt-30/#assert) makes `XTMM9001`
                    // the default code of a failed assertion.
                    None => (
                        Some(crate::error::ERROR_NAMESPACE.to_owned()),
                        "XTMM9001".to_owned(),
                    ),
                };
                let description = match (select, content.is_empty()) {
                    (Some(select), _) => {
                        let value = self.evaluate(select, context)?.into_sequence()?;
                        sequence_text(&value)?
                    }
                    (None, false) => {
                        let (_, items) = self.run_to_sequence(content, context)?;
                        sequence_text(&items)?
                    }
                    (None, true) => "an xsl:assert test was not satisfied".to_owned(),
                };
                Err(XsltError::named(namespace, local, description))
            }
            Instruction::Iterate {
                select,
                params,
                content,
                on_completion,
            } => self.iterate(select, params, content, on_completion, context, out),
            Instruction::NextIteration { params } => {
                let mut values = Vec::with_capacity(params.len());
                for param in params {
                    values.push((param.name.clone(), self.with_param_value(param, context)?));
                }
                Ok(Flow::NextIteration(values))
            }
            Instruction::Break { select, content } => {
                let value = match select {
                    Some(select) => self.evaluate(select, context)?.into_sequence()?,
                    None => self.run_to_sequence(content, context)?.1,
                };
                Ok(Flow::Break(value))
            }
            Instruction::OnEmpty {
                select, content, ..
            } => {
                // Reached only when the instruction stands alone; `run_sequence` handles the
                // usual case, where its siblings decide whether it fires.
                self.emit_selected(select.as_ref(), content, context, out)
            }
            Instruction::WherePopulated { select, content } => {
                // The operand is judged as the *sequence* XSLT 3.0 §8.4.1 describes, not as a
                // tree: its `deemed-empty` predicate is defined over items, and a map or an
                // array is one of the item kinds it names — which a tree-shaped probe could not
                // even hold (`XTDE0450`). The suite's coco-103 is exactly that case.
                let mut probe = Emitter::sequence();
                let quiet = self.runtime.messages.borrow().len();
                self.emit_selected(select.as_ref(), content, context, &mut probe)?;
                self.runtime.messages.borrow_mut().truncate(quiet);
                let (_, items) = probe.finish()?;
                if super::populated::is_populated(&items) {
                    return self.emit_selected(select.as_ref(), content, context, out);
                }
                Ok(Flow::Normal)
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
            Instruction::Unknown { name, fallback } => {
                if fallback.is_empty() {
                    return Err(XsltError::dynamic(
                        "XTDE1450",
                        format!("`{name}` is not implemented and has no xsl:fallback"),
                    ));
                }
                self.run_sequence(fallback, context, out)
            }
        }
    }

    /// Emits either a `select` expression's items or a sequence constructor's output.
    /// Runs an `xsl:try`, handing any dynamic error to the first `xsl:catch` that admits it.
    ///
    /// The try body is written to a private emitter so that output produced before the failure
    /// is discarded — the *rollback* [XSLT 3.0 §8.3](https://www.w3.org/TR/xslt-30/#try-catch)
    /// requires.
    fn run_try(
        &mut self,
        select: Option<&oxixml_xpath::CompiledXPath>,
        content: &[Instruction],
        catches: &[crate::compile::CatchClause],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let attempt = match select {
            Some(select) => self
                .evaluate(select, context)
                .and_then(|value| Ok(value.into_sequence()?))
                .map(|sequence| sequence.iter().cloned().collect::<Vec<_>>()),
            None => self
                .run_to_sequence(content, context)
                .map(|(_, sequence)| sequence.iter().cloned().collect::<Vec<_>>()),
        };
        let error = match attempt {
            Ok(items) => {
                for item in &items {
                    out.item(item)?;
                }
                return Ok(Flow::Normal);
            }
            Err(error) => error,
        };
        // A budget or scope failure is the harness's business, not the stylesheet's.
        if error.is("OXIXML0001") {
            return Err(error);
        }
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
        let code = oxixml_infoset::AtomicValue::qname(oxixml_infoset::QNameValue::new(
            None::<String>,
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
        bindings = bindings.bind(
            ExpandedName::new(Some(crate::error::ERROR_NAMESPACE), "value"),
            oxixml_xpath::XpathValue::from(Sequence::empty()),
        );
        bindings = bind(
            bindings,
            "module",
            oxixml_infoset::AtomicValue::string(self.runtime.base_uri.clone().unwrap_or_default()),
        );
        bindings = bind(
            bindings,
            "line-number",
            oxixml_infoset::AtomicValue::integer(-1),
        );
        bindings = bind(
            bindings,
            "column-number",
            oxixml_infoset::AtomicValue::integer(-1),
        );
        scoped.bindings = bindings;
        scoped
    }

    /// Resolves an `error-code` attribute to the name the error is raised under.
    ///
    /// [XSLT 3.0 §6.7](https://www.w3.org/TR/xslt-30/#element-message) makes the attribute an
    /// `EQName`: `Q{uri}local` names the namespace outright, a prefix is resolved against the
    /// namespaces in scope where the attribute was written, and an unprefixed name is in no
    /// namespace — *provided* the value is a lexical `QName` at all; the caller ([`Instruction::Message`]'s
    /// handler) falls back to the default `XTMM9000` both when this returns `Err` and when the
    /// value plainly is not one, which is handled here rather than there, since only this
    /// method reads the raw lexical text.
    ///
    /// # Errors
    ///
    /// `XTDE0030` when a prefix is not bound.
    fn resolve_error_code(
        &self,
        code: &crate::compile::ErrorCode,
        context: &Context,
    ) -> XsltResult<(Option<String>, String)> {
        let lexical = self.evaluate_avt(&code.template, context)?;
        let trimmed = lexical.trim();
        if let Some(rest) = trimmed.strip_prefix("Q{")
            && let Some((uri, local)) = rest.split_once('}')
        {
            let namespace = (!uri.is_empty()).then(|| uri.to_owned());
            return Ok((namespace, local.to_owned()));
        }
        // XSLT 3.0 §6.7: a value that is not even a lexical `QName` — `23CODE`, say, which
        // cannot be a `QName` because a `QName` never starts with a digit — reverts to the
        // default `XTMM9000` instead of being raised under that ill-formed name verbatim.
        if !oxixml_qname::is_qname(trimmed) {
            return Ok(default_error_code());
        }
        match trimmed.split_once(':') {
            None => Ok((None, trimmed.to_owned())),
            Some((prefix, local)) => {
                if prefix == "xml" {
                    return Ok((
                        Some(oxixml_qname::XML_NAMESPACE.to_owned()),
                        local.to_owned(),
                    ));
                }
                match code
                    .namespaces
                    .iter()
                    .find(|(bound, _)| bound == prefix)
                    .map(|(_, uri)| uri.clone())
                {
                    Some(uri) => Ok((Some(uri), local.to_owned())),
                    None => Err(XsltError::dynamic(
                        "XTDE0030",
                        format!("the prefix `{prefix}` of an error code is not bound"),
                    )),
                }
            }
        }
    }

    fn emit_selected(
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
        let name = self.aliased_name(&literal.name);
        out.start_element(name, literal.prefix.clone());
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

    /// Applies `xsl:namespace-alias` to a name written in the stylesheet.
    fn aliased_name(&self, name: &ExpandedName) -> ExpandedName {
        match name.namespace() {
            Some(namespace) => {
                let replacement = self.aliased_namespace(namespace);
                if replacement == namespace {
                    name.clone()
                } else {
                    ExpandedName::new(
                        (!replacement.is_empty()).then_some(replacement),
                        name.local_name(),
                    )
                }
            }
            None => name.clone(),
        }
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

    fn copy(
        &mut self,
        content: &[Instruction],
        use_attribute_sets: &[ExpandedName],
        copy_namespaces: bool,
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
                out.start_element(name, prefix);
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
            NodeKind::Document if out.wants_document_item() => {
                let tree = self.run_to_tree(content, context)?;
                out.append_node(&tree.root())?;
                Ok(Flow::Normal)
            }
            NodeKind::Document => self.run_sequence(content, context, out),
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

    fn apply_attribute_sets(
        &mut self,
        names: &[ExpandedName],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<()> {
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

    // --- template dispatch ---------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn apply_templates(
        &mut self,
        select: Option<&oxixml_xpath::CompiledXPath>,
        mode: &ModeRef,
        sort: &[SortKey],
        params: &[WithParam],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let items: Vec<Item> = match select {
            Some(select) => self
                .evaluate(select, context)?
                .into_sequence()?
                .into_items(),
            None => {
                // XSLT 3.0 §6.3: `xsl:apply-templates` with no `select` needs a node in focus.
                let Some(Item::Node(node)) = &context.item else {
                    return Err(XsltError::dynamic(
                        "XTTE0510",
                        "xsl:apply-templates has no select attribute and the context item is not a node",
                    ));
                };
                node.children().into_iter().map(Item::Node).collect()
            }
        };
        let items = if sort.is_empty() {
            items
        } else {
            self.sort_items(items, sort, context)?
        };
        let (bindings, tunnel) = self.parameter_bindings(params, context)?;
        let mode_key = self.ir().resolve_mode(mode, &context.mode);
        let size = items.len();
        for (offset, item) in items.into_iter().enumerate() {
            let mut scoped = context.with_focus(item, offset + 1, size);
            scoped.mode = mode_key.clone();
            scoped.bindings = Bindings::default();
            scoped.tunnel = tunnel.clone();
            scoped.rule = None;
            self.apply_one(&scoped, &bindings, out, 0)?;
        }
        Ok(Flow::Normal)
    }

    /// Applies the template rules to the initial context node, which is how a transformation
    /// starts when no initial template was named.
    ///
    /// # Errors
    ///
    /// Any dynamic error the matched rule raises.
    pub(crate) fn apply_to_initial(
        &mut self,
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<()> {
        self.apply_one(context, &Bindings::default(), out, 0)?;
        Ok(())
    }

    /// Applies the best-matching rule at or after `start` in the mode's rule list.
    fn apply_one(
        &mut self,
        context: &Context,
        supplied: &Bindings,
        out: &mut Emitter,
        start: usize,
    ) -> XsltResult<Flow> {
        let node = match &context.item {
            Some(Item::Node(node)) => node.clone(),
            // XSLT 3.0 §6.3 lets an atomic value be the item a template rule is applied to;
            // only a predicate pattern can match one, and the built-in rule copies it.
            Some(Item::Atomic(value)) => {
                let value = value.clone();
                return match self.find_atomic_rule(context, &value, start)? {
                    Some((position, index)) => {
                        let mut scoped = context.clone();
                        scoped.rule = Some(position);
                        self.instantiate(index, &scoped, supplied, out)
                    }
                    None => {
                        out.atomic(value)?;
                        Ok(Flow::Normal)
                    }
                };
            }
            _ => return Ok(Flow::Normal),
        };
        match self.find_rule(context, &node, start, None)? {
            Some((position, index)) => {
                let mut scoped = context.clone();
                scoped.rule = Some(position);
                self.instantiate(index, &scoped, supplied, out)
            }
            None => self.built_in_rule(context, &node, supplied, out),
        }
    }

    /// The first rule of `mode` at or after `start` whose pattern an atomic value matches.
    fn find_atomic_rule(
        &mut self,
        context: &Context,
        value: &oxixml_infoset::AtomicValue,
        start: usize,
    ) -> XsltResult<Option<(usize, usize)>> {
        let ir = Arc::clone(&self.runtime.ir);
        let Some(rules) = ir.modes.get(&context.mode) else {
            return Ok(None);
        };
        for (position, index) in rules.rules.iter().enumerate().skip(start) {
            let Some(template) = ir.templates.get(*index) else {
                continue;
            };
            let Some(pattern) = &template.pattern else {
                continue;
            };
            let dynamic = self.pattern_context_for(context);
            if pattern.matches_atomic_alternative(template.alternative, value, &dynamic)? {
                return Ok(Some((position, *index)));
            }
        }
        Ok(None)
    }

    /// The first rule of `mode` at or after `start` that `node` matches.
    fn find_rule(
        &mut self,
        context: &Context,
        node: &NodeRef,
        start: usize,
        below: Option<usize>,
    ) -> XsltResult<Option<(usize, usize)>> {
        let ir = Arc::clone(&self.runtime.ir);
        let Some(rules) = ir.modes.get(&context.mode) else {
            return Ok(None);
        };
        let mut context = context.clone();
        context.item = Some(Item::Node(node.clone()));
        for (position, index) in rules.rules.iter().enumerate().skip(start) {
            let Some(template) = ir.templates.get(*index) else {
                continue;
            };
            if let Some(limit) = below
                && template.import_precedence >= limit
            {
                continue;
            }
            let Some(pattern) = &template.pattern else {
                continue;
            };
            let dynamic = self.pattern_context_for(&context);
            if pattern.matches_alternative(template.alternative, node, &dynamic)? {
                return Ok(Some((position, *index)));
            }
        }
        Ok(None)
    }

    fn apply_next(
        &mut self,
        params: &[WithParam],
        context: &Context,
        out: &mut Emitter,
        imports_only: bool,
    ) -> XsltResult<Flow> {
        // XSLT 3.0 §6.7: `xsl:apply-imports` and `xsl:next-match` need a current template
        // rule; without one they are `XTDE0560` rather than a fresh search from the top.
        if context.rule.is_none() {
            return Err(XsltError::dynamic(
                "XTDE0560",
                "there is no current template rule for xsl:apply-imports or xsl:next-match",
            ));
        }
        let (bindings, tunnel) = self.parameter_bindings(params, context)?;
        let start = context.rule.map_or(0, |position| position + 1);
        let node = match &context.item {
            Some(Item::Node(node)) => node.clone(),
            Some(Item::Atomic(value)) => {
                let value = value.clone();
                return match self.find_atomic_rule(context, &value, start)? {
                    Some((position, index)) => {
                        let mut scoped = context.clone();
                        scoped.rule = Some(position);
                        scoped.bindings = Bindings::default();
                        scoped.tunnel = tunnel;
                        self.instantiate(index, &scoped, &bindings, out)
                    }
                    None => {
                        out.atomic(value)?;
                        Ok(Flow::Normal)
                    }
                };
            }
            _ => return Ok(Flow::Normal),
        };
        let below = if imports_only {
            let ir = Arc::clone(&self.runtime.ir);
            context
                .rule
                .and_then(|position| ir.modes.get(&context.mode).map(|mode| (position, mode)))
                .and_then(|(position, mode)| mode.rules.get(position).copied())
                .and_then(|index| ir.templates.get(index).map(|t| t.import_precedence))
        } else {
            None
        };
        match self.find_rule(context, &node, start, below)? {
            Some((position, index)) => {
                let mut scoped = context.clone();
                scoped.rule = Some(position);
                scoped.bindings = Bindings::default();
                scoped.tunnel = tunnel;
                self.instantiate(index, &scoped, &bindings, out)
            }
            None => {
                // The built-in rule that `xsl:next-match` falls back on still receives the
                // parameters the instruction supplied, tunnel ones included.
                let mut scoped = context.clone();
                scoped.tunnel = tunnel;
                self.built_in_rule(&scoped, &node, &bindings, out)
            }
        }
    }

    fn call_template(
        &mut self,
        name: &ExpandedName,
        params: &[WithParam],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let ir = Arc::clone(&self.runtime.ir);
        let Some(index) = ir.named_templates.get(name).copied() else {
            return Err(XsltError::dynamic(
                "XTSE0650",
                format!("no template named `{name}` is declared"),
            ));
        };
        let (bindings, tunnel) = self.parameter_bindings(params, context)?;
        let mut scoped = context.clone();
        scoped.bindings = Bindings::default();
        scoped.tunnel = tunnel;
        self.instantiate(index, &scoped, &bindings, out)
    }

    /// Instantiates the template at `index` with the supplied non-tunnel parameters.
    pub(crate) fn instantiate(
        &mut self,
        index: usize,
        context: &Context,
        supplied: &Bindings,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let ir = Arc::clone(&self.runtime.ir);
        let Some(template) = ir.templates.get(index) else {
            return Ok(Flow::Normal);
        };
        self.enter()?;
        let result = self.instantiate_body(template, context, supplied, out);
        self.leave();
        result
    }

    fn instantiate_body(
        &mut self,
        template: &Template,
        context: &Context,
        supplied: &Bindings,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let mut scoped = context.clone();
        // The focus the `xsl:context-item` declaration asks for is settled before the
        // parameters are bound: with `use="absent"`, XSLT 3.0 §10.1.1 evaluates "the contained
        // sequence constructor, *and any xsl:param elements*, with an absent focus".
        super::context_item::apply_context_item(template.context_item.as_deref(), &mut scoped)?;
        scoped.bindings = self.bind_parameters(&template.params, supplied, &scoped)?;
        self.runtime.current.borrow_mut().push(scoped.item.clone());
        let result = match &template.as_type {
            // XSLT 3.0 §6.7: with `as` on `xsl:template` the body's result is converted to
            // the required type before it is written, and a failure is `XTTE0505`.
            Some(required) if required.is_checked() => self.typed_body(
                &template.content,
                required,
                "XTTE0505",
                "template",
                &scoped,
                out,
            ),
            _ => self.run_sequence(&template.content, &scoped, out),
        };
        self.runtime.current.borrow_mut().pop();
        result
    }

    /// Runs a body whose declared type must be checked: the result is collected, converted and
    /// only then written to `out`.
    fn typed_body(
        &mut self,
        content: &[Instruction],
        required: &crate::typing::RequiredType,
        code: &str,
        what: &str,
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let (_, sequence) = self.run_to_sequence(content, context)?;
        let value = required.convert(
            XpathValue::from(sequence),
            code,
            &format!("the result of the {what}"),
        )?;
        for item in value.into_sequence()?.iter() {
            out.item(item)?;
        }
        Ok(Flow::Normal)
    }

    /// Binds a template's declared parameters from the supplied values, falling back to each
    /// parameter's own default.
    pub(crate) fn bind_parameters(
        &mut self,
        declared: &[ParamDecl],
        supplied: &Bindings,
        context: &Context,
    ) -> XsltResult<Bindings> {
        self.bind_parameters_over(declared, supplied, context, &Bindings::default())
    }

    /// Binds the declared parameters on top of `base`, which stays visible to their default
    /// values. `xsl:iterate` needs this: its parameters and its body see the variables in
    /// scope where the instruction is written, unlike a template's.
    ///
    /// # Errors
    ///
    /// `XTDE0700` when a required parameter has no value, plus anything a default raises.
    pub(crate) fn bind_parameters_over(
        &mut self,
        declared: &[ParamDecl],
        supplied: &Bindings,
        context: &Context,
        base: &Bindings,
    ) -> XsltResult<Bindings> {
        let mut bindings = base.clone();
        for parameter in declared {
            let source = if parameter.tunnel {
                context.tunnel.get(&parameter.name)
            } else {
                supplied.get(&parameter.name)
            };
            // XSLT 3.0 §9.3: a value a caller *supplied* converts to the declared type under
            // `XTTE0590`; the parameter's own *default* — used only when nothing was supplied —
            // converts under the distinct `XTTE0600` instead, since a default that cannot
            // satisfy its own parameter's type is the declaration's fault, not the caller's
            // (the suite's error-0600a turns on exactly this distinction).
            let (mut value, conversion_code, description) = match source {
                Some(value) => (
                    value.clone(),
                    "XTTE0590",
                    format!("the value of the parameter `{}`", parameter.name),
                ),
                // XSLT 3.0 §9.3 makes a parameter with no explicit default whose `as` does not
                // admit the empty sequence *implicitly mandatory* — "treated as if
                // required="yes" had been specified" — so an unsupplied value is `XTDE0700`,
                // the missing-argument error, not `XTTE0600`, the bad-default one.
                None if parameter.required || parameter.is_implicitly_mandatory() => {
                    return Err(XsltError::dynamic(
                        "XTDE0700",
                        format!(
                            "no value was supplied for the parameter `{}`",
                            parameter.name
                        ),
                    ));
                }
                None => {
                    let mut scoped = context.clone();
                    scoped.bindings = bindings.clone();
                    let default = self.bound_value(
                        parameter.select.as_ref(),
                        &parameter.content,
                        parameter.as_type.is_some(),
                        &scoped,
                    )?;
                    (
                        default,
                        "XTTE0600",
                        format!("the default value of the parameter `{}`", parameter.name),
                    )
                }
            };
            if let Some(required) = &parameter.as_type {
                value = required.convert(value, conversion_code, &description)?;
            }
            bindings = bindings.bind(parameter.name.clone(), value);
        }
        Ok(bindings)
    }

    /// Evaluates `xsl:with-param`, splitting tunnel parameters from ordinary ones.
    fn parameter_bindings(
        &mut self,
        params: &[WithParam],
        context: &Context,
    ) -> XsltResult<(Bindings, Bindings)> {
        let mut ordinary = Bindings::default();
        let mut tunnel = context.tunnel.clone();
        for parameter in params {
            let value = self.with_param_value(parameter, context)?;
            if parameter.tunnel {
                tunnel = tunnel.bind(parameter.name.clone(), value);
            } else {
                ordinary = ordinary.bind(parameter.name.clone(), value);
            }
        }
        Ok((ordinary, tunnel))
    }

    pub(crate) fn with_param_value(
        &mut self,
        parameter: &WithParam,
        context: &Context,
    ) -> XsltResult<XpathValue> {
        if parameter.select.is_none() && parameter.content.is_empty() {
            return Ok(XpathValue::from(Sequence::empty()));
        }
        let value = self.bound_value(
            parameter.select.as_ref(),
            &parameter.content,
            parameter.as_type.is_some(),
            context,
        )?;
        match &parameter.as_type {
            // XSLT 3.0 §10.1.1: `xsl:with-param` with `as` converts the value it supplies,
            // under the same code as the receiving `xsl:param`.
            Some(required) => required.convert(
                value,
                "XTTE0590",
                &format!("the value supplied for the parameter `{}`", parameter.name),
            ),
            None => Ok(value),
        }
    }

    /// The built-in template rules of
    /// [XSLT 3.0 §6.7](https://www.w3.org/TR/xslt-30/#built-in-rule).
    ///
    /// XSLT 3.0 §6.7.1 and §6.7.3: when the built-in rule for a document or element node
    /// recurses, "those parameters are passed on in the implicit `xsl:apply-templates`
    /// instruction", so `supplied` travels down with the recursion rather than being dropped.
    fn built_in_rule(
        &mut self,
        context: &Context,
        node: &NodeRef,
        supplied: &Bindings,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let ir = Arc::clone(&self.runtime.ir);
        let policy = ir
            .modes
            .get(&context.mode)
            .map_or(NoMatchPolicy::DeepCopyText, |mode| {
                mode.declaration.on_no_match
            });
        match policy {
            NoMatchPolicy::Fail => Err(XsltError::dynamic(
                "XTDE0555",
                "no template rule matches, and the mode declares on-no-match=\"fail\"",
            )),
            NoMatchPolicy::DeepSkip => Ok(Flow::Normal),
            NoMatchPolicy::ShallowSkip => match node.node_kind() {
                NodeKind::Document | NodeKind::Element => {
                    self.recurse_children(context, node, supplied, out, true)
                }
                _ => Ok(Flow::Normal),
            },
            NoMatchPolicy::DeepCopy => {
                out.copy_node(node)?;
                Ok(Flow::Normal)
            }
            NoMatchPolicy::ShallowCopy => match node.node_kind() {
                NodeKind::Element => {
                    let name = node
                        .node_name()
                        .unwrap_or_else(|| ExpandedName::new(None::<&str>, "element"));
                    out.start_element(name, None);
                    for binding in node.namespaces() {
                        let prefix = binding.node_name().map(|n| n.local_name().to_owned());
                        if prefix.as_deref() == Some("xml") {
                            continue;
                        }
                        out.namespace(prefix, &binding.string_value())?;
                    }
                    let flow = self.recurse_children(context, node, supplied, out, true)?;
                    out.end_element()?;
                    Ok(flow)
                }
                NodeKind::Document => self.recurse_children(context, node, supplied, out, true),
                _ => {
                    out.copy_node(node)?;
                    Ok(Flow::Normal)
                }
            },
            NoMatchPolicy::TextOnlyCopy | NoMatchPolicy::DeepCopyText => match node.node_kind() {
                NodeKind::Document | NodeKind::Element => {
                    self.recurse_children(context, node, supplied, out, false)
                }
                NodeKind::Text | NodeKind::Attribute => {
                    out.text(&node.string_value(), false);
                    Ok(Flow::Normal)
                }
                _ => Ok(Flow::Normal),
            },
        }
    }

    /// Applies the template rules to a node's children, and — when the policy says so — to its
    /// attributes first.
    fn recurse_children(
        &mut self,
        context: &Context,
        node: &NodeRef,
        supplied: &Bindings,
        out: &mut Emitter,
        include_attributes: bool,
    ) -> XsltResult<Flow> {
        if include_attributes {
            let attributes = node.attributes();
            let size = attributes.len();
            for (offset, attribute) in attributes.into_iter().enumerate() {
                let mut scoped = context.with_focus(Item::Node(attribute), offset + 1, size);
                scoped.rule = None;
                scoped.bindings = Bindings::default();
                self.apply_one(&scoped, supplied, out, 0)?;
            }
        }
        let children = node.children();
        let size = children.len();
        for (offset, child) in children.into_iter().enumerate() {
            let mut scoped = context.with_focus(Item::Node(child), offset + 1, size);
            scoped.rule = None;
            scoped.bindings = Bindings::default();
            self.apply_one(&scoped, supplied, out, 0)?;
        }
        Ok(Flow::Normal)
    }

    // --- xsl:iterate ---------------------------------------------------------------------

    fn iterate(
        &mut self,
        select: &oxixml_xpath::CompiledXPath,
        params: &[ParamDecl],
        content: &[Instruction],
        on_completion: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let items = self
            .evaluate(select, context)?
            .into_sequence()?
            .into_items();
        let size = items.len();
        // The parameters and the body of `xsl:iterate` see the variables in scope where the
        // instruction is written, so they are bound on top of the current scope rather than in
        // a fresh one (XSLT 3.0 §8.8).
        let outer = context.bindings.clone();
        let mut carried =
            self.bind_parameters_over(params, &Bindings::default(), context, &outer)?;
        for (offset, item) in items.into_iter().enumerate() {
            let mut scoped = context.with_focus(item, offset + 1, size);
            scoped.bindings = carried.clone();
            match self.run_sequence(content, &scoped, out)? {
                Flow::Normal => {}
                Flow::Break(value) => {
                    for item in value.iter() {
                        out.item(item)?;
                    }
                    return Ok(Flow::Normal);
                }
                Flow::NextIteration(values) => {
                    let mut next = outer.clone();
                    for parameter in params {
                        let supplied = values
                            .iter()
                            .find(|(name, _)| *name == parameter.name)
                            .map(|(_, value)| value.clone());
                        let carried_over = supplied.is_none();
                        let mut value = supplied
                            .or_else(|| carried.get(&parameter.name).cloned())
                            .unwrap_or_else(|| XpathValue::from(Sequence::empty()));
                        // XSLT 3.0 §9.10: an `xsl:with-param` supplies its value "in the same
                        // way as for xsl:variable and xsl:param", so a value the
                        // `xsl:next-iteration` computes is converted to the type the
                        // `xsl:param` of the `xsl:iterate` declares — `@date` reaching an
                        // `as="xs:date?"` parameter is cast, not carried as an untyped node
                        // that a later `eq` would refuse to compare (the suite's iterate-027).
                        // A parameter that simply keeps its previous value was converted when
                        // it was first bound and is left alone.
                        if let Some(required) = &parameter.as_type
                            && !carried_over
                        {
                            value = required.convert(
                                value,
                                "XTTE0590",
                                &format!(
                                    "the value supplied for the parameter `{}`",
                                    parameter.name
                                ),
                            )?;
                        }
                        next = next.bind(parameter.name.clone(), value);
                    }
                    carried = next;
                }
            }
        }
        let mut completion = context.clone();
        completion.bindings = carried;
        completion.item = None;
        self.run_sequence(on_completion, &completion, out)
    }

    // --- xsl:for-each-group --------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn for_each_group(
        &mut self,
        select: &oxixml_xpath::CompiledXPath,
        grouping: &Grouping,
        composite: bool,
        collation: Option<&crate::compile::Avt>,
        sort: &[SortKey],
        content: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let population = self
            .evaluate(select, context)?
            .into_sequence()?
            .into_items();
        let collation = match collation {
            Some(avt) => Some(self.evaluate_avt(avt, context)?),
            None => None,
        };
        let groups = self.form_groups(
            population,
            grouping,
            composite,
            collation.as_deref(),
            context,
        )?;
        let groups = if sort.is_empty() {
            groups
        } else {
            self.sort_groups(groups, sort, context)?
        };
        let size = groups.len();
        for (offset, (key, members)) in groups.into_iter().enumerate() {
            let first = members.first().cloned();
            self.runtime
                .groups
                .borrow_mut()
                .push((members.clone(), key.clone()));
            let mut scoped = context.clone();
            if let Some(item) = first {
                scoped = context.with_focus(item, offset + 1, size);
            }
            let flow = self.run_sequence(content, &scoped, out);
            self.runtime.groups.borrow_mut().pop();
            let flow = flow?;
            if !flow.is_normal() {
                return Ok(flow);
            }
        }
        Ok(Flow::Normal)
    }
}

/// Resolves a `QName` computed at run time against the namespace bindings the instruction saw.
///
/// [XSLT 3.0 §11.5.2](https://www.w3.org/TR/xslt-30/#computed-attributes) and
/// [§11.7.2](https://www.w3.org/TR/xslt-30/#computed-elements) give `xsl:attribute` and
/// `xsl:element` the *same* two failure conditions — the effective `name` is not a lexical
/// `QName`, or its prefix is not bound — but under *different* codes: `XTDE0850`/`XTDE0860` for
/// an attribute, `XTDE0820`/`XTDE0830` for an element, which `attribute` tells apart.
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
    let lexical = lexical.trim();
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
        return Err(XsltError::dynamic(
            "XTDE0835",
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

/// The checks [XSLT 3.0 §11.7.3](https://www.w3.org/TR/xslt-30/#creating-namespace-nodes) puts
/// on the namespace node `xsl:namespace` constructs.
///
/// The instruction's `name` is a prefix and its content is a URI, and each has its own error
/// code: a name that is neither empty nor an `NCName`, or that is `xmlns`, is `XTDE0920`; an
/// empty URI is `XTDE0930`; a URI outside the lexical space of `xs:anyURI`, or the reserved
/// `http://www.w3.org/2000/xmlns/`, is `XTDE0905`; and binding the `xml` prefix to anything but
/// the XML namespace — or that namespace to anything but `xml` — is `XTDE0925`.
fn check_namespace_instruction(prefix: &str, uri: &str) -> XsltResult<()> {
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
    let candidate = uri.trim();
    if uri == "http://www.w3.org/2000/xmlns/"
        || (!candidate.is_empty() && oxixml_iri::IriRef::parse(candidate).is_err())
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
fn space_out_hyphens(text: &str) -> String {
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
