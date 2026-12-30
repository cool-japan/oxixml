//! Keeping the recursion over a stylesheet within the native stack.
//!
//! The compiler and the interpreter call themselves for every level of a sequence constructor, and
//! how many levels fit depends on the thread and the build far more than on the stylesheet. So
//! what is used of the stack is measured, against the size that the host has declared.

use crate::error::{NESTING_LIMIT, XsltError, XsltResult};
use oxixml_xpath::EvaluationLimits;

/// Fails when two thirds of the stack are used. The rest is for what is done at one level: an
/// expression can nest as well.
///
/// # Errors
///
/// `OXIXML0005`.
pub(crate) fn check_compilation() -> XsltResult<()> {
    let (used, size) = (
        EvaluationLimits::stack_used(),
        EvaluationLimits::stack_size(),
    );
    if used <= size / 3 * 2 {
        return Ok(());
    }
    Err(XsltError::stat1c(
        NESTING_LIMIT,
        format!(
            "the elements of the stylesheet nest more deeply than can be compiled on a thread \
             with {size} bytes of stack; a larger one is declared with \
             `StaticOptions::with_stack_size`"
        ),
    ))
}
