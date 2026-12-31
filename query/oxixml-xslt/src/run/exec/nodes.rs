//! The instructions that need more than a line.
//!
//! Each has a function of its own, and none is inlined into the dispatcher: the frame of
//! [`Transformer::run_instruction`] is on the stack once for every level a stylesheet recurses,
//! and would otherwise have room for the locals of every instruction there is.

use super::super::{Context, Emitter, Transformer};
use super::Flow;
use super::instruction::{check_namespace_instruction, resolve_computed_name, space_out_hyphens};
use crate::compile::{Avt, DeferredOutput, ErrorCode, Instruction, SortKey, WithParam};
use crate::error::{XsltError, XsltResult};
use crate::location::Location;
use crate::message::Message;
use crate::names::XmlText as _;
use crate::output::OutputDefinition;
use oxixml_infoset::{ExpandedName, Item};
use oxixml_xpath::CompiledXPath;
use std::sync::Arc;

impl Transformer {
    /// `xsl:text` and text nodes with `expand-text`.
    #[inline(never)]
    pub(super) fn text_template_instruction(
        &mut self,
        template: &Avt,
        disable_escaping: bool,
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let text = self.evaluate_text_template(template, context)?;
        out.text(&text, disable_escaping && self.escaping_may_be_disabled())?;
        Ok(Flow::Normal)
    }

    /// `xsl:value-of`.
    #[inline(never)]
    pub(super) fn value_of_instruction(
        &mut self,
        select: Option<&CompiledXPath>,
        content: &[Instruction],
        separator: Option<&Avt>,
        disable_escaping: bool,
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let text = match (select, separator) {
            // XSLT 3.0 §11.4.3, with XSLT 1.0 behavior: "If no separator attribute is present, and
            // if the select attribute is present, then all items in the atomized result sequence
            // other than the first are ignored."
            (Some(select), None) if select.version().is_xpath_10() => {
                self.evaluate_first_string(select, context)?
            }
            (Some(select), None) => self.evaluate_string(select, context, " ")?,
            (Some(select), Some(separator)) => {
                let separator = self.evaluate_avt(separator, context)?;
                self.evaluate_string(select, context, &separator)?
            }
            (None, None) => self.run_to_simple_content(content, context, "")?,
            (None, Some(separator)) => {
                let separator = self.evaluate_avt(separator, context)?;
                self.run_to_simple_content(content, context, &separator)?
            }
        };
        out.text_node(&text, disable_escaping && self.escaping_may_be_disabled())?;
        Ok(Flow::Normal)
    }

    /// `xsl:sequence`.
    #[inline(never)]
    pub(super) fn sequence_instruction(
        &mut self,
        select: Option<&CompiledXPath>,
        content: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        match select {
            Some(select) => {
                let value = self.evaluate(select, context)?;
                let sequence = value.into_sequence()?;
                for item in sequence.iter() {
                    out.item(item)?;
                }
            }
            None => {
                let (_, sequence) = self.run_to_sequence(content, None, context)?;
                for item in sequence.iter() {
                    out.item(item)?;
                }
            }
        }
        Ok(Flow::Normal)
    }

    /// `xsl:copy-of`.
    #[inline(never)]
    pub(super) fn copy_of_instruction(
        &mut self,
        select: &CompiledXPath,
        copy_namespaces: bool,
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let value = self.evaluate(select, context)?;
        for item in value.into_sequence()?.iter() {
            match item {
                Item::Node(node) => out.copy_node_with(node, copy_namespaces)?,
                // XSLT 1.0 §11.3: what is neither a node-set nor a result tree fragment "is
                // converted to a string and then inserted into the result tree, as with
                // xsl:value-of".
                Item::Atomic(value) if select.version().is_xpath_10() => {
                    out.atomic_10(value, &select.atomic_string(value))?;
                }
                other => out.item(other)?,
            }
        }
        Ok(Flow::Normal)
    }

    /// `xsl:for-each`.
    #[inline(never)]
    pub(super) fn for_each_instruction(
        &mut self,
        select: &CompiledXPath,
        sort: &[SortKey],
        content: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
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

    /// `xsl:element`.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn element_instruction(
        &mut self,
        name: &Avt,
        namespace: Option<&Avt>,
        prefixes: &Arc<Vec<(String, String)>>,
        use_attribute_sets: &[ExpandedName],
        inherit_namespaces: bool,
        content: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let lexical = self.evaluate_avt(name, context)?;
        let namespace = match namespace {
            Some(avt) => Some(self.evaluate_avt(avt, context)?),
            None => None,
        };
        let (expanded, prefix) =
            resolve_computed_name(&lexical, namespace.as_deref(), prefixes, false)?;
        out.start_element_with(expanded, prefix, inherit_namespaces)?;
        self.apply_attribute_sets(use_attribute_sets, context, out)?;
        let flow = self.run_sequence(content, context, out)?;
        out.end_element()?;
        Ok(flow)
    }

    /// `xsl:attribute`.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn attribute_instruction(
        &mut self,
        name: &Avt,
        namespace: Option<&Avt>,
        prefixes: &Arc<Vec<(String, String)>>,
        select: Option<&CompiledXPath>,
        separator: Option<&Avt>,
        content: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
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

    /// `xsl:namespace`.
    #[inline(never)]
    pub(super) fn namespace_instruction(
        &mut self,
        name: &Avt,
        select: Option<&CompiledXPath>,
        content: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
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

    /// `xsl:comment`.
    #[inline(never)]
    pub(super) fn comment_instruction(
        &mut self,
        select: Option<&CompiledXPath>,
        content: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let text = match select {
            Some(select) => self.evaluate_string(select, context, " ")?,
            None => self.run_to_simple_content(content, context, " ")?,
        };
        // XSLT 3.0 §11.8 replaced the 2.0 error with a recovery: "the processor must
        // insert a space after each hyphen that is followed by another hyphen or that
        // ends the comment".
        out.comment(&space_out_hyphens(&text))?;
        Ok(Flow::Normal)
    }

    /// `xsl:processing-instruction`.
    #[inline(never)]
    pub(super) fn processing_instruction_instruction(
        &mut self,
        name: &Avt,
        select: Option<&CompiledXPath>,
        content: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let target = self.evaluate_avt(name, context)?;
        // XSLT 3.0 §11.8: the effective name must be both an `NCName` and a
        // `PITarget`, and XML 1.0 §2.6 excludes the three case variations of `xml`
        // from `PITarget`. The `NCName` half is checked where the node is built; this
        // is the half that is about the target's spelling alone.
        if target.eq_ignore_ascii_case("xml") {
            return Err(XsltError::dynamic(
                "XTDE0890",
                format!("`{target}` is not a usable processing-instruction target"),
            ));
        }
        let text = match select {
            Some(select) => self.evaluate_string(select, context, " ")?,
            None => self.run_to_simple_content(content, context, " ")?,
        };
        // XSLT 3.0 §11.9: a `?>` in the content is repaired by inserting a space
        // between the two characters, rather than reported.
        let text = text.replace("?>", "? >");
        // The whitespace the content begins with is not part of it. XML 1.0 §2.6 spells
        // a processing instruction `<?target S content?>`, and XML Infoset §2.6 defines
        // the `[content]` property as "the content of the PI, excluding the target and
        // any white space immediately following it" — so leading whitespace could not
        // survive a serialization and could not be read back. `construct-node-021` and
        // `seqtor-037a`/`-037c`/`-037d` assert exactly that.
        out.processing_instruction(&target, text.xml_trim_start())?;
        Ok(Flow::Normal)
    }

    /// `xsl:document`.
    #[inline(never)]
    pub(super) fn document_instruction(
        &mut self,
        content: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        // XSLT 3.0 §11.9: the instruction constructs a document node, which at the
        // top level of a sequence is itself the item.
        let tree = self.run_to_tree(content, None, context)?;
        out.append_node(&tree.root())?;
        Ok(Flow::Normal)
    }

    /// `xsl:message`.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn message_instruction(
        &mut self,
        select: Option<&CompiledXPath>,
        content: &[Instruction],
        terminate: &Avt,
        error_code: Option<&ErrorCode>,
        context: &Context,
        location: Option<&Location>,
    ) -> XsltResult<Flow> {
        // XSLT 3.0 §23.1 (suite: bug 30283 — "the XSLT 3.0 spec is clear that the
        // transformation must not fail"): a dynamic error evaluating the message's own
        // `select` or content — dividing by zero, or a sequence `xsl:value-of`'s string
        // reduction cannot convert, such as a map, an array or a function item — must
        // not abort the transformation. The instruction recovers, treating the message
        // text as unavailable ("the message content is undefined", as the suite's own
        // map/function-item cases put it), rather than propagating the failure.
        //
        // The message is *both* a string, which is what a message sink receives, and a
        // sequence, which [XSLT 3.0 §8.3](https://www.w3.org/TR/xslt-30/#element-catch)
        // hands a catching `xsl:catch` as `$err:value` — message-0501 reads an element
        // with a comment child back out of it, so the nodes have to be kept alongside
        // the string rather than replaced by it.
        let (text, value) = self.message_content_or_nothing(select, content, context)?;
        let terminate = self.evaluate_avt(terminate, context);
        // XSLT 3.0 §3.7: an attribute written as an attribute value template must
        // still produce one of the values the attribute permits; anything else is
        // `XTDE0030`.
        let terminate = terminate.and_then(|value| match value.xml_trim() {
            "yes" | "true" | "1" => Ok(true),
            "no" | "false" | "0" => Ok(false),
            other => Err(XsltError::dynamic(
                "XTDE0030",
                format!("`{other}` is not a value the `terminate` attribute permits"),
            )),
        });
        // The message is out even when the attribute turns out to be in error.
        self.runtime.messages.say(Message::new(
            text.clone(),
            matches!(terminate, Ok(true)),
            location.cloned(),
        ));
        let terminate = terminate?;
        if !terminate {
            return Ok(Flow::Normal);
        }
        // [XSLT 3.0 §23.1](https://www.w3.org/TR/xslt-30/#element-message): a
        // terminating message raises `XTMM9000` unless `error-code` names another error.
        let (namespace, local) = self.error_name(error_code, "XTMM9000", context);
        Err(XsltError::named(namespace, local, text).with_value(value))
    }

    /// `xsl:perform-sort`.
    #[inline(never)]
    pub(super) fn perform_sort_instruction(
        &mut self,
        select: Option<&CompiledXPath>,
        sort: &[SortKey],
        content: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        let items = match select {
            Some(select) => self
                .evaluate(select, context)?
                .into_sequence()?
                .into_items(),
            None => self.run_to_sequence(content, None, context)?.1.into_items(),
        };
        let sorted = self.sort_items(items, sort, context)?;
        for item in &sorted {
            out.item(item)?;
        }
        Ok(Flow::Normal)
    }

    /// `xsl:result-document`.
    #[inline(never)]
    pub(super) fn result_document_instruction(
        &mut self,
        href: Option<&Avt>,
        output: &Arc<OutputDefinition>,
        deferred: Option<&DeferredOutput>,
        content: &[Instruction],
        context: &Context,
    ) -> XsltResult<Flow> {
        let settled;
        let output = match deferred {
            None => output,
            Some(deferred) => {
                settled = self.settle_output(output, deferred, context)?;
                &settled
            }
        };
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
            // `href=""` — and no `href` at all — names the principal result. XSLT 3.0
            // §25.1 makes that a final result tree of its own, not content of whatever
            // tree is being built around the instruction, so a second claim on the
            // destination — by another such instruction, or by the transformation
            // writing to the principal result directly — is `XTDE1490`.
            if self.runtime.principal_claimed.replace(true) {
                return Err(XsltError::dynamic(
                    "XTDE1490",
                    "two result documents were written to the principal result destination",
                ));
            }
            *self.runtime.principal_output.borrow_mut() = Some(Arc::clone(output));
            self.runtime
                .open_result_document_uris
                .borrow_mut()
                .push(None);
            let output = &output.properties;
            let separator = output.item_separator.as_deref();
            let tree = self.principal_destination(content, context, output, separator);
            self.runtime.open_result_document_uris.borrow_mut().pop();
            *self.runtime.principal_result.borrow_mut() = Some(tree?);
            return Ok(Flow::Normal);
        }
        // XSLT 3.0 §23.1: "the href attribute is interpreted as a relative URI
        // reference, which is resolved against the base output URI". A caller that
        // declared none leaves the stylesheet's own base URI as the only thing to
        // resolve against — which locates the file the stylesheet meant, and is what
        // this processor did before a base output URI could be declared at all.
        let base = self
            .runtime
            .base_output_uri()
            .or_else(|| self.runtime.base_uri.clone());
        let resolved = match &base {
            Some(base) => crate::resolve::resolve_uri(&href, Some(base)),
            None => href,
        };
        // XSLT 3.0 §23.1: a transformation may not write a final result tree to a URI
        // it also reads a document from.
        if self.runtime.documents_read.was_read(&resolved) {
            return Err(XsltError::dynamic(
                "XTDE1500",
                format!("`{resolved}` is both read and written by this transformation"),
            ));
        }
        // XSLT 3.0 §18.9: `fn:current-output-uri()` reports this destination while
        // the instruction's content is being evaluated; pop it again — even on
        // failure — so a sibling or an enclosing instruction does not inherit it.
        self.runtime
            .open_result_document_uris
            .borrow_mut()
            .push(Some(resolved.clone()));
        // XSLT 3.0 §26: the `json` and `adaptive` methods build no final result tree,
        // so the body's *raw result* is what is serialized — `result-document-0303`
        // writes an `xsl:map`, which no tree could hold.
        let separator = output.properties.item_separator.as_deref();
        let written = if crate::serialize::builds_a_tree(&output.properties) {
            self.run_to_final_tree(content, context, separator, Some(resolved.clone()))
                .and_then(|tree| Ok((super::super::serialize(&tree, output)?, Some(tree))))
        } else {
            self.run_to_raw_result(content, context, separator)
                .and_then(|raw| crate::serialize::serialize_raw(&raw, &output.properties))
                .map(|text| (text, None))
        };
        self.runtime.open_result_document_uris.borrow_mut().pop();
        let (text, tree) = written?;
        let properties = output.settled(tree.as_ref());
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
            .held
            .borrow_mut()
            .add(resolved.len() + text.len() + properties.size());
        self.runtime
            .result_documents
            .borrow_mut()
            .push((resolved, text));
        self.runtime
            .secondary_properties
            .borrow_mut()
            .push(properties);
        if self.runtime.keeps_secondary_trees.get() {
            self.runtime.secondary_trees.borrow_mut().push(tree);
        }
        Ok(Flow::Normal)
    }

    /// `xsl:assert`.
    ///
    /// [XSLT 3.0 §23.2](https://www.w3.org/TR/xslt-30/#element-assert): the assertion fails if the
    /// test is false "or if a dynamic error occurs during evaluation of the expression", and then
    /// "the effect of the instruction is governed by the rules for evaluation of an `xsl:message`
    /// instruction with the same `select` attribute, `error-code` attribute, and contained
    /// sequence constructor, and with the value `terminate="yes"`", but for the default error
    /// code, `XTMM9001`. An assertion that says nothing sends no message.
    #[inline(never)]
    pub(super) fn assert_instruction(
        &mut self,
        test: &CompiledXPath,
        select: Option<&CompiledXPath>,
        content: &[Instruction],
        error_code: Option<&ErrorCode>,
        context: &Context,
        location: Option<&Location>,
    ) -> XsltResult<Flow> {
        match self.evaluate_boolean(test, context) {
            Ok(true) => return Ok(Flow::Normal),
            Ok(false) => {}
            // A circularity and a limit of this processor say nothing about the assertion.
            Err(error) if !crate::pattern::is_error_of_the_item(&error) => return Err(error),
            Err(_) => {
                self.runtime.global_failure.take();
            }
        }
        let (text, value) = if select.is_none() && content.is_empty() {
            (
                "an xsl:assert test was not satisfied".to_owned(),
                oxixml_infoset::Sequence::empty(),
            )
        } else {
            let (text, value) = self.message_content_or_nothing(select, content, context)?;
            self.runtime
                .messages
                .say(Message::new(text.clone(), true, location.cloned()));
            (text, value)
        };
        let (namespace, local) = self.error_name(error_code, "XTMM9001", context);
        Err(XsltError::named(namespace, local, text).with_value(value))
    }

    /// `xsl:next-iteration`.
    #[inline(never)]
    pub(super) fn next_iteration_instruction(
        &mut self,
        params: &[WithParam],
        context: &Context,
    ) -> XsltResult<Flow> {
        let mut values = Vec::with_capacity(params.len());
        for param in params {
            values.push((param.name.clone(), self.with_param_value(param, context)?));
        }
        Ok(Flow::NextIteration(values))
    }

    /// `xsl:break`.
    #[inline(never)]
    pub(super) fn break_iteration_instruction(
        &mut self,
        select: Option<&CompiledXPath>,
        content: &[Instruction],
        context: &Context,
    ) -> XsltResult<Flow> {
        let value = match select {
            Some(select) => self.evaluate(select, context)?.into_sequence()?,
            None => self.run_to_sequence(content, None, context)?.1,
        };
        Ok(Flow::Break(value))
    }

    /// `xsl:where-populated`.
    #[inline(never)]
    pub(super) fn where_populated_instruction(
        &mut self,
        select: Option<&CompiledXPath>,
        content: &[Instruction],
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
        // The operand is judged as the *sequence* XSLT 3.0 §8.4.1 describes, not as a
        // tree: its `deemed-empty` predicate is defined over items, and a map or an
        // array is one of the item kinds it names — which a tree-shaped probe could not
        // even hold (`XTDE0450`). The suite's coco-103 is exactly that case.
        let rehearsal = self.runtime.messages.rehearse();
        let mut probe = Emitter::sequence();
        let populated = self
            .emit_selected(select, content, context, &mut probe)
            .and_then(|_| probe.finish())
            .map(|(_, items)| super::super::populated::is_populated(&items));
        if matches!(populated, Ok(true)) {
            self.runtime.messages.discard(rehearsal);
            return self.emit_selected(select, content, context, out);
        }
        // That was the only time the content ran.
        self.runtime.messages.accept(rehearsal);
        populated?;
        Ok(Flow::Normal)
    }

    /// `xsl:copy`.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn shallow_copy_instruction(
        &mut self,
        select: Option<&CompiledXPath>,
        content: &[Instruction],
        use_attribute_sets: &[ExpandedName],
        copy_namespaces: bool,
        inherit_namespaces: bool,
        context: &Context,
        out: &mut Emitter,
    ) -> XsltResult<Flow> {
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
                let Some(item) = value.first().and_then(|item| item.as_item().cloned()) else {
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
        self.copy(
            content,
            use_attribute_sets,
            copy_namespaces,
            inherit_namespaces,
            &scoped,
            out,
        )
    }
}
