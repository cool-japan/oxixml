//! Evaluating the global variables and stylesheet parameters.
//!
//! A global is evaluated when an expression first refers to it, and its value is kept for the
//! rest of the transformation. One that nothing refers to costs nothing and raises nothing, one
//! that is declared later is simply there, and a global whose evaluation comes back to itself is
//! the circularity of [XSLT 3.0 §9.11](https://www.w3.org/TR/xslt-30/#circularity).

use super::{Context, Runtime, TemporaryOutput, Transformer};
use crate::compile::{GlobalVariable, Referent, StylesheetIr};
use crate::error::{XsltError, XsltResult};
use oxixml_infoset::memory::List;
use oxixml_infoset::{AtomicValue, ExpandedName, Item, Sequence};
use oxixml_xpath::{VariableResolver, XPathError, XPathResult, XpathValue};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// How many globals may be in evaluation one within the other before what the next one refers to
/// is evaluated first, see [`Transformer::settle_references`].
const DEEP: usize = 16;

/// The part of the native stack, one in this many, that has the same effect once it is used: what
/// lies between one global and the next may be a single expression or many functions.
const DEEP_SHARE: usize = 4;

/// The global variables and parameters of one transformation.
///
/// Every dynamic context of the transformation resolves the variables it does not bind here. It
/// is shared rather than borrowed because a function item keeps the context it was made in, and
/// may outlive the transformation.
#[derive(Default)]
pub(crate) struct Globals(HashMap<ExpandedName, Slot>);

/// The values are left out: one may be a function item, whose context shows these globals again.
impl std::fmt::Debug for Globals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

/// One global: which of the declarations it is, and what it came to once something has asked.
struct Slot {
    declaration: Option<usize>,
    value: Mutex<Option<XsltResult<XpathValue>>>,
}

impl Slot {
    fn settled(value: XpathValue) -> Self {
        Self {
            declaration: None,
            value: Mutex::new(Some(Ok(value))),
        }
    }

    fn cell(&self) -> MutexGuard<'_, Option<XsltResult<XpathValue>>> {
        // A value is put in or taken out as a whole, so a panic leaves nothing half done.
        self.value.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn value(&self) -> Option<XsltResult<XpathValue>> {
        self.cell().clone()
    }

    fn is_settled(&self) -> bool {
        self.cell().is_some()
    }
}

impl VariableResolver for Globals {
    fn variable(&self, name: &ExpandedName) -> XPathResult<Option<XpathValue>> {
        let Some(slot) = self.0.get(name) else {
            return Ok(None);
        };
        // The runtime of these globals need not be the innermost one: a function item handed to
        // a stylesheet that `fn:transform` runs still reads the variables of its own.
        let runtime = super::runtime_of(self);
        let value = match (slot.value(), &runtime) {
            (Some(value), _) => value,
            (None, Some(runtime)) => super::with_runtime(Rc::clone(runtime), || {
                Transformer {
                    runtime: Rc::clone(runtime),
                }
                .settle_global(name)
            }),
            (None, None) => Err(XsltError::dynamic(
                "XPDY0002",
                format!("the global variable `${name}` is only available inside a transformation"),
            )),
        };
        match value {
            Ok(value) => {
                #[cfg(test)]
                super::cost_tests::note_items_bound(value.len());
                Ok(Some(value))
            }
            Err(error) => {
                if let Some(runtime) = &runtime {
                    *runtime.global_failure.borrow_mut() = Some(error.clone());
                    return Err(XPathError::from(super::functions::escape(runtime, error)));
                }
                Err(XPathError::with_name(
                    ExpandedName::new(
                        error.namespace().map(str::to_owned),
                        error.code().unwrap_or("XTDE0000"),
                    ),
                    error.message().to_owned(),
                ))
            }
        }
    }
}

impl Globals {
    /// The globals `ir` declares, with the values `supplied` for some of the parameters and
    /// settled by the compilation for the static ones.
    ///
    /// # Errors
    ///
    /// `XTDE0050` or `XTDE0700` for a mandatory parameter without a value, and `XTTE0590` for a
    /// supplied value that cannot be converted to the type of its parameter.
    fn prime(ir: &StylesheetIr, supplied: &[(ExpandedName, XpathValue)]) -> XsltResult<Self> {
        // The bindings apply in order, so the last one for a name wins.
        let supplied: HashMap<&ExpandedName, &XpathValue> =
            supplied.iter().map(|(name, value)| (name, value)).collect();
        let mut slots = HashMap::with_capacity(ir.globals.len());
        for (index, global) in ir.globals.iter().enumerate() {
            let slot = match supplied.get(&global.name) {
                // A static declaration keeps the value the *compilation* settled on, whether it
                // was written as a parameter or as a variable: XSLT 3.0 §9.6 evaluates it once,
                // before anything else exists, and the shadow attributes and `use-when`
                // expressions that read it were resolved against that value.
                Some(value) if global.is_static => Slot::settled((*value).clone()),
                Some(value) if global.is_parameter => Slot::settled(supplied_value(global, value)?),
                _ => {
                    check_mandatory(global)?;
                    Slot {
                        declaration: Some(index),
                        value: Mutex::new(None),
                    }
                }
            };
            slots.insert(global.name.clone(), slot);
        }
        Ok(Self(slots))
    }
}

/// Whether `item` is a function item or holds one.
fn holds_function(item: &Item) -> bool {
    // Arrays and maps can be in each other to any depth.
    let mut pending = vec![item];
    while let Some(item) = pending.pop() {
        match item {
            Item::Function(_) => return true,
            Item::Map(map) => pending.extend(map.entries().flat_map(|(_, value)| value.iter())),
            Item::Array(array) => pending.extend(array.members().flat_map(Sequence::iter)),
            Item::Node(_) | Item::Atomic(_) => {}
        }
    }
    false
}

/// The failure of a global that `error` is, if it is one; see [`Runtime::global_failure`].
pub(crate) fn global_failure(error: &XsltError) -> Option<XsltError> {
    super::current_runtime()?
        .global_failure
        .borrow()
        .clone()
        .filter(|failure| failure.is_same_failure(error))
}

/// The value the caller supplied for a stylesheet parameter: "converted to the required type using
/// the function conversion rules", `XTTE0590` if that fails
/// ([XSLT 3.0 §9.2.1](https://www.w3.org/TR/xslt-30/#parameter-type)).
fn supplied_value(global: &GlobalVariable, value: &XpathValue) -> XsltResult<XpathValue> {
    match &global.as_type {
        Some(required) => required
            .convert(
                value.clone(),
                "XTTE0590",
                &format!("the value supplied for the parameter `{}`", global.name),
            )
            .map_err(|error| error.at(global.location.clone())),
        None => Ok(value.clone()),
    }
}

/// Rejects a stylesheet parameter that needs a value and has got none.
fn check_mandatory(global: &GlobalVariable) -> XsltResult<()> {
    let error = if global.is_parameter && global.required {
        XsltError::dynamic(
            "XTDE0050",
            format!(
                "the stylesheet parameter `{}` is required but was not supplied",
                global.name
            ),
        )
    } else if global.is_implicitly_mandatory() {
        // A stylesheet parameter that is only *implicitly* mandatory (XSLT 3.0 §9.3: no
        // explicit default, and an `as` that does not admit the empty sequence) is
        // reported under `XTDE0700`, the missing-value code the suite's error-0610d
        // asks for, rather than as a failed conversion of a default that the spec says
        // does not exist. `XTDE0050` stays for `required="yes"`, which is the only
        // shape any other case in the suite exercises.
        XsltError::dynamic(
            "XTDE0700",
            format!(
                "no value was supplied for the stylesheet parameter `{}`, whose declared type \
                 does not admit the empty sequence",
                global.name
            ),
        )
    } else {
        return Ok(());
    };
    Err(error.at(global.location.clone()))
}

impl Transformer {
    /// Makes the global variables and parameters available to every expression, which evaluates
    /// each when it first refers to it.
    ///
    /// # Errors
    ///
    /// As [`Globals::prime`].
    pub(crate) fn prime_globals(
        &mut self,
        supplied: &[(ExpandedName, XpathValue)],
        initial: Option<Item>,
    ) -> XsltResult<()> {
        let globals = Globals::prime(&self.runtime.ir, supplied)?;
        // The tree the global context item belongs to has already been space-stripped by the
        // caller; remembering it keeps `apply_to_initial` from stripping it a second time into
        // a tree of its own.
        *self.runtime.global_root.borrow_mut() = initial
            .as_ref()
            .and_then(Item::as_node)
            .map(oxixml_infoset::XdmNode::root);
        *self.runtime.global_item.borrow_mut() = initial;
        self.runtime.set_globals(Arc::new(globals));
        Ok(())
    }

    /// Ends the transformation as far as its globals are concerned: `outcome` is what it returns.
    ///
    /// A function item keeps the globals it may refer to, and the value of a global may be a
    /// function item, so the values are let go here. When there is a function item among what is
    /// returned they are all evaluated and stay with it instead.
    pub(crate) fn release_globals(&mut self, returned: Option<&Sequence>) {
        if returned.is_some_and(|items| items.iter().any(holds_function)) {
            self.settle_remaining_globals();
            return;
        }
        for slot in self.runtime.globals().0.values() {
            let value = slot.cell().take();
            drop(value);
        }
    }

    /// Evaluates every global that nothing has referred to, for a function item among the results
    /// of the transformation that may do so when there is no transformation any more. An error is
    /// left for that reference to raise.
    fn settle_remaining_globals(&mut self) {
        let ir = Arc::clone(&self.runtime.ir);
        for global in &ir.globals {
            // The error is kept where the value would be.
            let _ = self.settle_global(&global.name);
        }
    }

    /// The value of the global `name`, evaluating it if this is the first reference to it.
    ///
    /// # Errors
    ///
    /// `XTDE0640` when the global is being evaluated already, plus any dynamic error it raises,
    /// each time it is referred to.
    fn settle_global(&mut self, name: &ExpandedName) -> XsltResult<XpathValue> {
        let runtime = Rc::clone(&self.runtime);
        let globals = runtime.globals();
        let ir = Arc::clone(&runtime.ir);
        let Some(slot) = globals.0.get(name) else {
            return Err(XsltError::dynamic(
                "XPST0008",
                format!("the variable `${name}` is not bound"),
            ));
        };
        if let Some(value) = slot.value() {
            return value;
        }
        let declaration = slot.declaration.and_then(|index| ir.globals.get(index));
        let Some(global) = declaration else {
            return Err(XsltError::dynamic(
                "XPST0008",
                format!("the variable `${name}` is not declared"),
            ));
        };
        if runtime.globals_in_progress.borrow().contains(name) {
            runtime.note_dead_end();
            return Err(XsltError::dynamic(
                "XTDE0640",
                format!("the definition of the global variable `${name}` is circular"),
            ));
        }
        self.settle_references(global);
        // One of the globals evaluated ahead of it may have needed this one.
        if let Some(value) = slot.value() {
            return value;
        }
        let dead_ends = runtime.dead_ends.get();
        self.enter()?;
        let within = Isolated::enter(&runtime, name);
        let context = Context::new(runtime.global_item.borrow().clone());
        let value = self
            .global_value(global, &context)
            .map_err(|error| error.at(global.location.clone()));
        drop(within);
        self.leave();
        // What an evaluation comes to that ran into a circularity depends on where the circle was
        // entered, so it is found out again by the next reference from elsewhere.
        // The same goes for one that is evaluated ahead of its first reference and catches the
        // error of a circle: the reference may never come, or come when there is no circle.
        let caught = runtime.settling_in_order.get() && runtime.dead_ends.get() != dead_ends;
        if !caught && !matches!(&value, Err(error) if error.is("XTDE0640")) {
            *slot.cell() = Some(value.clone());
        }
        value
    }

    /// Evaluates the globals `global` refers to, and those they refer to, before `global` itself,
    /// when many are in evaluation already. A reference may lead through the functions and the
    /// templates that are called, and through all rules of the modes that are applied.
    ///
    /// Each global that is evaluated within another takes some of the native stack, of which a
    /// chain of thousands would take more than there is. In the order found here every global
    /// finds the ones it refers to evaluated. An error is left for the reference to raise, if it
    /// comes to that.
    fn settle_references(&mut self, global: &GlobalVariable) {
        let nested = self.runtime.globals_in_progress.borrow().len();
        let used = self.runtime.stack_base.abs_diff(super::stack_mark());
        if nested < DEEP && used < self.runtime.stack_budget / DEEP_SHARE {
            return;
        }
        // What is evaluated in an order found here has its references behind it already.
        if self.runtime.settling_in_order.replace(true) {
            return;
        }
        let ir = Arc::clone(&self.runtime.ir);
        let globals = self.runtime.globals();
        let own = Referent::Global(global.name.clone());
        let mut seen: HashSet<&Referent> = HashSet::from([&own]);
        // What to evaluate, each global after the ones it refers to.
        let mut order: Vec<&ExpandedName> = Vec::new();
        // Each entry is what a declaration refers to, the global it is the declaration of, and how
        // many of the references have been looked at.
        let mut path: Vec<(&[Referent], Option<&ExpandedName>, usize)> =
            vec![(&global.references, None, 0)];
        while let Some((references, declares, next)) = path.last_mut() {
            let Some(reference) = references.get(*next) else {
                order.extend(*declares);
                path.pop();
                continue;
            };
            *next += 1;
            if !seen.insert(reference) {
                continue;
            }
            match reference {
                Referent::Global(name) => {
                    // One that has its value, or is on the way to it, leads nowhere.
                    if let Some(slot) = globals.0.get(name)
                        && !slot.is_settled()
                        && !self.runtime.globals_in_progress.borrow().contains(name)
                        && let Some(declared) =
                            slot.declaration.and_then(|index| ir.globals.get(index))
                    {
                        path.push((&declared.references, Some(&declared.name), 0));
                    }
                }
                Referent::Function(name, arity) => path.extend(
                    ir.functions
                        .get(&(name.clone(), *arity))
                        .map(|function| (function.references.as_slice(), None, 0)),
                ),
                Referent::Template(name) => path.extend(
                    ir.named_templates
                        .get(name)
                        .and_then(|index| ir.templates.get(*index))
                        .map(|template| (template.references.as_slice(), None, 0)),
                ),
                Referent::Mode(mode) => path.extend(
                    ir.modes
                        .get(mode)
                        .into_iter()
                        .flat_map(|mode| &mode.rules)
                        .filter_map(|index| ir.templates.get(*index))
                        .map(|template| (template.references.as_slice(), None, 0)),
                ),
            }
        }
        for name in order {
            let _ = self.settle_global(name);
        }
        self.runtime.settling_in_order.set(false);
    }

    fn global_value(
        &mut self,
        global: &GlobalVariable,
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
        global: &GlobalVariable,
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

/// The evaluation of a global in the middle of something else, of which it sees nothing: neither
/// the current group nor the captured groups of a match, and no destination to write to.
struct Isolated {
    runtime: Rc<Runtime>,
    name: ExpandedName,
    groups: Vec<(List<Item>, Option<Sequence>)>,
    regex_groups: Vec<Vec<String>>,
    _temporary: TemporaryOutput,
}

impl Isolated {
    fn enter(runtime: &Rc<Runtime>, name: &ExpandedName) -> Self {
        runtime
            .globals_in_progress
            .borrow_mut()
            .insert(name.clone());
        Self {
            groups: runtime.groups.take(),
            regex_groups: runtime.regex_groups.take(),
            _temporary: TemporaryOutput::enter(runtime),
            runtime: Rc::clone(runtime),
            name: name.clone(),
        }
    }
}

impl Drop for Isolated {
    fn drop(&mut self) {
        self.runtime
            .globals_in_progress
            .borrow_mut()
            .remove(&self.name);
        self.runtime
            .groups
            .replace(std::mem::take(&mut self.groups));
        self.runtime
            .regex_groups
            .replace(std::mem::take(&mut self.regex_groups));
    }
}
