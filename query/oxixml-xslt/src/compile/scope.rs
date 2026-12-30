//! Which variables are in scope where: [XSLT 3.0 §9.9](https://www.w3.org/TR/xslt-30/#scope-of-variables).

use crate::compile::ir::ModeKey;
use crate::error::ERROR_NAMESPACE;
use oxixml_infoset::ExpandedName;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

/// The variables [XSLT 3.0 §8.3](https://www.w3.org/TR/xslt-30/#element-catch) declares in an
/// `xsl:catch`, all in the namespace of the error codes.
const CATCH_VARIABLES: [&str; 6] = [
    "code",
    "description",
    "value",
    "module",
    "line-number",
    "column-number",
];

/// What a declaration refers to, as far as the globals that evaluating it may need can be told
/// from it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Referent {
    /// A global variable or parameter.
    Global(ExpandedName),
    /// A function of this name and arity, which need not be one of the stylesheet's.
    Function(ExpandedName, usize),
    /// A template that is called by its name.
    Template(ExpandedName),
    /// The template rules of a mode.
    Mode(ModeKey),
}

/// The variable bindings visible to the expressions of one element.
#[derive(Debug, Clone, Default)]
pub(crate) struct VariableScope {
    /// The global variables and parameters of the package, `None` until every module is read.
    globals: Option<Arc<HashSet<ExpandedName>>>,
    /// The global variable the element is within the declaration of, where that is not visible.
    declaring: Option<ExpandedName>,
    /// What the declaration the element is within refers to, once it is recorded.
    references: Option<Rc<RefCell<Vec<Referent>>>>,
    /// The local ones, innermost first.
    locals: Option<Rc<Local>>,
}

#[derive(Debug)]
struct Local {
    name: ExpandedName,
    outer: Option<Rc<Self>>,
}

/// Frees a chain with a loop: a sequence constructor binds one variable after another without
/// limit, and the drop glue would recurse once for each.
impl Drop for Local {
    fn drop(&mut self) {
        let mut outer = self.outer.take();
        while let Some(mut local) = outer.and_then(Rc::into_inner) {
            outer = local.outer.take();
        }
    }
}

impl VariableScope {
    /// Makes the global variables known, after which a reference to a variable that is not in
    /// scope can be told from one to a global declared later.
    pub(crate) fn set_globals(&mut self, globals: Arc<HashSet<ExpandedName>>) {
        self.globals = Some(globals);
    }

    /// Enters the declaration of the global variable `name`: a global is visible "everywhere …
    /// except within the `xsl:variable` or `xsl:param` element itself".
    pub(crate) fn declare_global(&mut self, name: ExpandedName) {
        self.declaring = Some(name);
        self.record_references();
    }

    /// Begins to record what the declaration of a global, a function or a template refers to.
    pub(crate) fn record_references(&mut self) {
        self.references = Some(Rc::default());
    }

    /// Whether references are recorded.
    pub(crate) const fn records_references(&self) -> bool {
        self.references.is_some()
    }

    /// Records a reference, if references are recorded.
    pub(crate) fn refer_to(&self, reference: Referent) {
        if let Some(references) = &self.references {
            references.borrow_mut().push(reference);
        }
    }

    /// What was referred to since [`VariableScope::record_references`], in the order of the first
    /// mention.
    pub(crate) fn references(&self) -> Vec<Referent> {
        let mut found: Vec<Referent> = self
            .references
            .iter()
            .flat_map(|references| references.take())
            .collect();
        let mut seen = HashSet::new();
        found.retain(|reference| seen.insert(reference.clone()));
        found
    }

    /// Adds a local variable or parameter.
    pub(crate) fn bind(&mut self, name: ExpandedName) {
        self.locals = Some(Rc::new(Local {
            name,
            outer: self.locals.take(),
        }));
    }

    /// Adds the variables of an `xsl:catch`.
    pub(crate) fn bind_catch_variables(&mut self) {
        for local in CATCH_VARIABLES {
            self.bind(ExpandedName::new(Some(ERROR_NAMESPACE), local));
        }
    }

    /// Whether `name` is in scope, or may be, as long as the global variables are not known.
    pub(crate) fn admits(&self, name: &ExpandedName) -> bool {
        let Some(globals) = &self.globals else {
            return true;
        };
        let mut local = self.locals.as_deref();
        while let Some(binding) = local {
            if binding.name == *name {
                return true;
            }
            local = binding.outer.as_deref();
        }
        let visible = globals.contains(name) && self.declaring.as_ref() != Some(name);
        if visible {
            self.refer_to(Referent::Global(name.clone()));
        }
        visible
    }
}
