//! Evaluating the global variables and stylesheet parameters.

use super::{Context, Transformer};
use crate::error::{XsltError, XsltResult};
use crate::message::Message;
use oxixml_infoset::{AtomicValue, ExpandedName, Item, Sequence};
use oxixml_xpath::XpathValue;
use std::sync::Arc;

impl Transformer {
    /// Evaluates every global variable, deferring the ones whose dependencies are not ready.
    ///
    /// # Errors
    ///
    /// `XTDE0640` when the declarations are circular, plus any dynamic error they raise.
    pub(crate) fn evaluate_globals(
        &mut self,
        supplied: &[(ExpandedName, XpathValue)],
        initial: Option<Item>,
    ) -> XsltResult<()> {
        for (name, value) in supplied {
            self.runtime
                .globals
                .borrow_mut()
                .push((name.clone(), value.clone()));
        }
        self.runtime.note_globals_changed();
        // The tree the global context item belongs to has already been space-stripped by the
        // caller; remembering it keeps `apply_to_initial` from stripping it a second time into
        // a tree of its own.
        *self.runtime.global_root.borrow_mut() = initial
            .as_ref()
            .and_then(Item::as_node)
            .map(oxixml_infoset::XdmNode::root);
        let mut pending: Vec<usize> = (0..self.runtime.ir.globals.len()).collect();
        let context = Context::new(initial);
        while !pending.is_empty() {
            let mut deferred = Vec::new();
            let mut progressed = false;
            let mut failures = Vec::new();
            let pending_names: Vec<ExpandedName> = pending
                .iter()
                .filter_map(|index| self.runtime.ir.globals.get(*index))
                .filter(|global| !global.is_static)
                .map(|global| global.name.clone())
                .collect();
            for index in pending {
                let ir = Arc::clone(&self.runtime.ir);
                let Some(global) = ir.globals.get(index) else {
                    continue;
                };
                let already_supplied = self
                    .runtime
                    .globals
                    .borrow()
                    .iter()
                    .any(|(name, _)| *name == global.name);
                // A static declaration keeps the value the *compilation* settled on, whether it
                // was written as a parameter or as a variable: XSLT 3.0 §9.6 evaluates it once,
                // before anything else exists, and the shadow attributes and `use-when`
                // expressions that read it were resolved against that value. Re-evaluating its
                // `select` here would answer from the run-time bindings instead — where an
                // ordinary global of the same name may be in scope, which is exactly what
                // `static-027` writes (`$p` is 1 statically and 0 at run time).
                if already_supplied && (global.is_parameter || global.is_static) {
                    progressed = true;
                    continue;
                }
                if global.is_parameter && global.required && !already_supplied {
                    return Err(XsltError::dynamic(
                        "XTDE0050",
                        format!(
                            "the stylesheet parameter `{}` is required but was not supplied",
                            global.name
                        ),
                    )
                    .at(global.location.clone()));
                }
                // A stylesheet parameter that is only *implicitly* mandatory (XSLT 3.0 §9.3: no
                // explicit default, and an `as` that does not admit the empty sequence) is
                // reported under `XTDE0700`, the missing-value code the suite's error-0610d
                // asks for, rather than as a failed conversion of a default that the spec says
                // does not exist. `XTDE0050` stays for `required="yes"`, which is the only
                // shape any other case in the suite exercises.
                if global.is_implicitly_mandatory() && !already_supplied {
                    return Err(XsltError::dynamic(
                        "XTDE0700",
                        format!(
                            "no value was supplied for the stylesheet parameter `{}`, whose \
                             declared type does not admit the empty sequence",
                            global.name
                        ),
                    )
                    .at(global.location.clone()));
                }
                let rehearsal = self.runtime.messages.rehearse();
                match self
                    .global_value(global, &context)
                    .map_err(|error| error.at(global.location.clone()))
                {
                    Ok(value) => {
                        self.runtime.messages.accept(rehearsal);
                        let mut globals = self.runtime.globals.borrow_mut();
                        globals.retain(|(name, _)| *name != global.name);
                        globals.push((global.name.clone(), value));
                        drop(globals);
                        self.runtime.note_globals_changed();
                        progressed = true;
                    }
                    Err(error) => {
                        // It is evaluated again, and says all this again, unless this is the
                        // error the transformation ends with.
                        let said = self.runtime.messages.discard(rehearsal);
                        // A declaration that refers to its own name never reaches here:
                        // `Compiler::check_global_self_reference` has already rejected it as
                        // the static error `XPST0008` (XSLT 3.0 §9.9). What is left is either
                        // a dependency on another declaration that has no value yet, or a
                        // failure of the declaration's own.
                        //
                        // A reference to a global that has no value yet reads as `XPST0008`
                        // naming it; a reference to a name the stylesheet never declares names
                        // no pending global, and is a failure like any other.
                        let waiting_on = if error.is("XPST0008") {
                            pending_names
                                .iter()
                                .find(|name| error.message().contains(&format!("`${name}`")))
                                .cloned()
                        } else {
                            None
                        };
                        failures.push((
                            global.name.clone(),
                            match waiting_on {
                                Some(name) => GlobalFailure::Waiting(name),
                                None => GlobalFailure::Failed(error, said),
                            },
                        ));
                        deferred.push(index);
                    }
                }
            }
            if deferred.is_empty() {
                break;
            }
            if !progressed {
                let (error, said) = unsettled_globals_error(failures);
                for message in said {
                    self.runtime.messages.say(message);
                }
                return Err(error);
            }
            pending = deferred;
        }
        Ok(())
    }

    fn global_value(
        &mut self,
        global: &crate::compile::GlobalVariable,
        context: &Context,
    ) -> XsltResult<XpathValue> {
        let value = self.global_raw_value(global, context)?;
        match &global.as_type {
            // XSLT 3.0 §9.1: a global variable's value is `XTTE0570`; the default value of a
            // stylesheet parameter that does not match is `XTTE0600`.
            Some(required) if global.is_parameter => required.convert(
                value,
                "XTTE0600",
                &format!("the default value of the parameter `{}`", global.name),
            ),
            Some(required) => required.convert(
                value,
                "XTTE0570",
                &format!("the value of the variable `{}`", global.name),
            ),
            None => Ok(value),
        }
    }

    fn global_raw_value(
        &mut self,
        global: &crate::compile::GlobalVariable,
        context: &Context,
    ) -> XsltResult<XpathValue> {
        match &global.select {
            Some(select) => self.evaluate(select, context),
            // With neither a `select` attribute nor content, a variable's value "is a zero-length
            // string", or "an empty sequence" when it has an `as` attribute (XSLT 3.0 §9.3), and
            // a parameter's implicit default is likewise "the empty sequence if there is an `as`
            // attribute, or a zero-length string if not" (§9.2.2). The static-parameter path
            // (`compile/statics.rs`) and `with_param_value` apply the same rule, and XSLT 1.0
            // §11.2 gives the same zero-length string. Only content builds a document node.
            None if global.content.is_empty() => Ok(match global.as_type {
                Some(_) => XpathValue::from(Sequence::empty()),
                None => XpathValue::from(AtomicValue::string("")),
            }),
            None if global.as_type.is_some() => {
                let (_, sequence) =
                    self.run_to_sequence(&global.content, global.base_uri.as_deref(), context)?;
                Ok(XpathValue::from(sequence))
            }
            None => {
                let tree =
                    self.run_to_tree(&global.content, global.base_uri.as_deref(), context)?;
                Ok(XpathValue::from(Sequence::from(tree.root())))
            }
        }
    }
}

/// Why a global variable or parameter has no value after a pass of
/// [`Transformer::evaluate_globals`].
enum GlobalFailure {
    /// Its evaluation read another global that had no value yet, the one named.
    Waiting(ExpandedName),
    /// Its evaluation failed for a reason of its own, with this error, after these messages.
    Failed(XsltError, Vec<Message>),
}

/// The error a pass of [`Transformer::evaluate_globals`] that settled nothing reports, given why
/// each global still without a value has none, in declaration order, with what was said before it.
///
/// It is the error the first of them would raise if it were evaluated on its own, reading every
/// global it depends on as it went — what a processor that evaluates a global on first use
/// reports. A global that failed for a reason of its own reports that error, and so does one
/// that waited on it, directly or through others: a global whose evaluation failed is no more
/// "in progress" than one never started, so `$h + 1` over a `$h` that raises `FORG0001` raises
/// `FORG0001`. Only a chain of globals that leads back to itself is a circularity, `XTDE0640`
/// ([XSLT 3.0 §9.11](https://www.w3.org/TR/xslt-30/#circularity)).
fn unsettled_globals_error(
    failures: Vec<(ExpandedName, GlobalFailure)>,
) -> (XsltError, Vec<Message>) {
    let circular = || {
        (
            XsltError::dynamic("XTDE0640", "the global variable declarations are circular"),
            Vec::new(),
        )
    };
    let mut visited = Vec::new();
    let mut at = 0;
    loop {
        match failures.get(at) {
            Some((_, GlobalFailure::Failed(..))) => break,
            Some((_, GlobalFailure::Waiting(on))) if !visited.contains(&at) => {
                visited.push(at);
                match failures.iter().position(|(name, _)| name == on) {
                    Some(next) => at = next,
                    None => return circular(),
                }
            }
            _ => return circular(),
        }
    }
    match failures.into_iter().nth(at) {
        Some((_, GlobalFailure::Failed(error, said))) => (error, said),
        _ => circular(),
    }
}
