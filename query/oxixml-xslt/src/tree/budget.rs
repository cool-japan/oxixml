//! What the trees of a transformation may take.

use crate::error::{XsltError, XsltResult};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

/// The nodes and the text that the trees of one transformation may hold together, and what they
/// hold now.
#[derive(Debug)]
pub(crate) struct TreeBudget {
    max_nodes: u64,
    max_text: u64,
    nodes: AtomicU64,
    text: AtomicU64,
    /// The error, once there was no room. A tree is not only built by an instruction, which
    /// would fail with it: `fn:doc-available` may just say that there is no such document.
    exceeded: OnceLock<XsltError>,
}

impl TreeBudget {
    /// A budget, or `None` where there is no limit and so nothing to count.
    pub(crate) fn new(max_nodes: Option<u64>, max_text: Option<u64>) -> Option<Arc<Self>> {
        (max_nodes.is_some() || max_text.is_some()).then(|| {
            Arc::new(Self {
                max_nodes: max_nodes.unwrap_or(u64::MAX),
                max_text: max_text.unwrap_or(u64::MAX),
                nodes: AtomicU64::new(0),
                text: AtomicU64::new(0),
                exceeded: OnceLock::new(),
            })
        })
    }

    #[cold]
    fn exceed(&self, limit: u64, what: &str, setting: &str) -> XsltError {
        self.exceeded
            .get_or_init(|| exceeded(limit, what, setting))
            .clone()
    }
}

thread_local! {
    /// The budget of the transformation that runs on this thread.
    static CURRENT: RefCell<Option<Arc<TreeBudget>>> = const { RefCell::new(None) };
}

/// The budget of the transformation that runs on this thread, if it has one.
pub(super) fn current() -> Option<Arc<TreeBudget>> {
    CURRENT.with(|current| current.borrow().clone())
}

/// The error of the transformation that runs on this thread, when its trees or its values have
/// been larger than they may be.
pub(crate) fn limit_exceeded() -> Option<XsltError> {
    CURRENT
        .with(|current| current.borrow().as_ref()?.exceeded.get().cloned())
        .or_else(values_exceeded)
}

/// The error for values that would take more than they may.
fn values_exceeded() -> Option<XsltError> {
    oxixml_infoset::memory::exceeded().map(|limit| {
        XsltError::dynamic(
            crate::error::TREE_LIMIT,
            format!(
                "the strings and sequences the transformation holds would take more than {limit} \
                 bytes, the limit set with `Parameters::with_value_limit` or \
                 `StaticOptions::with_value_limit`"
            ),
        )
    })
}

/// Puts a budget in force until it is dropped.
#[derive(Debug)]
pub(crate) struct BudgetScope {
    previous: Option<Arc<TreeBudget>>,
}

impl BudgetScope {
    /// Without a budget of its own, a transformation that `fn:transform` starts shares that of
    /// the one around it.
    pub(crate) fn enter(budget: Option<Arc<TreeBudget>>) -> Self {
        let previous = current();
        if budget.is_some() {
            CURRENT.with(|current| current.replace(budget));
        }
        Self { previous }
    }
}

impl Drop for BudgetScope {
    fn drop(&mut self) {
        CURRENT.with(|current| current.replace(self.previous.take()));
    }
}

/// What one tree has taken from the budget. It gives it back when it is dropped.
#[derive(Debug, Default)]
pub(crate) struct Account {
    budget: Option<Arc<TreeBudget>>,
    nodes: u64,
    text: u64,
}

impl Account {
    pub(crate) fn new(budget: Option<Arc<TreeBudget>>) -> Self {
        Self {
            budget,
            nodes: 0,
            text: 0,
        }
    }

    /// Takes room for one node.
    ///
    /// # Errors
    ///
    /// `OXIXML0003` when the trees would hold more nodes than they may.
    pub(crate) fn take_node(&mut self) -> XsltResult<()> {
        let Some(budget) = &self.budget else {
            return Ok(());
        };
        self.nodes += 1;
        if budget.nodes.fetch_add(1, Ordering::Relaxed) >= budget.max_nodes {
            return Err(budget.exceed(budget.max_nodes, "nodes", "with_node_limit"));
        }
        Ok(())
    }

    /// Takes room for `length` bytes of text.
    ///
    /// # Errors
    ///
    /// `OXIXML0003` when the trees would hold more text than they may.
    pub(crate) fn take_text(&mut self, length: usize) -> XsltResult<()> {
        let Some(budget) = &self.budget else {
            return Ok(());
        };
        let length = u64::try_from(length).unwrap_or(u64::MAX);
        let held = budget.text.fetch_add(length, Ordering::Relaxed);
        self.text += length;
        if held.saturating_add(length) > budget.max_text {
            return Err(budget.exceed(budget.max_text, "bytes of text", "with_text_limit"));
        }
        Ok(())
    }
}

impl Drop for Account {
    fn drop(&mut self) {
        if let Some(budget) = &self.budget {
            budget.nodes.fetch_sub(self.nodes, Ordering::Relaxed);
            budget.text.fetch_sub(self.text, Ordering::Relaxed);
        }
    }
}

#[cold]
fn exceeded(limit: u64, what: &str, setting: &str) -> XsltError {
    XsltError::dynamic(
        crate::error::TREE_LIMIT,
        format!(
            "the trees the transformation holds have more than {limit} {what}, the limit set with \
             `Parameters::{setting}`"
        ),
    )
}

/// The error for a tree that is larger than a tree can be, whatever the limits.
#[cold]
pub(crate) fn too_large() -> XsltError {
    XsltError::dynamic(
        crate::error::TREE_LIMIT,
        "a tree cannot hold more than 4,294,967,294 nodes or 4 GiB of text",
    )
}
