//! The operators from `or` to `=>`, and how tightly each binds.

use crate::ast::{BinaryOp, GeneralOp, NodeOp, ValueOp};
use crate::version::XPathVersion;

/// The levels of [XPath 3.1 §A.4](https://www.w3.org/TR/xpath-31/#id-precedence-order), from the
/// loosest to the tightest. [`Level::Relational`] is XPath 1.0's: its §3.4 lets a comparison be an
/// operand of another, and has `<` bind more tightly than `=`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Level {
    Or,
    And,
    Comparison,
    Relational,
    Concat,
    Range,
    Additive,
    Multiplicative,
    Union,
    IntersectExcept,
    InstanceOf,
    TreatAs,
    CastableAs,
    CastAs,
    Arrow,
    /// The operand of the tightest operator.
    Unary,
}

impl Level {
    /// The next tighter level, which is what an operand of this one is made of.
    pub(super) const fn next(self) -> Self {
        match self {
            Self::Or => Self::And,
            Self::And => Self::Comparison,
            Self::Comparison => Self::Relational,
            Self::Relational => Self::Concat,
            Self::Concat => Self::Range,
            Self::Range => Self::Additive,
            Self::Additive => Self::Multiplicative,
            Self::Multiplicative => Self::Union,
            Self::Union => Self::IntersectExcept,
            Self::IntersectExcept => Self::InstanceOf,
            Self::InstanceOf => Self::TreatAs,
            Self::TreatAs => Self::CastableAs,
            Self::CastableAs => Self::CastAs,
            Self::CastAs => Self::Arrow,
            Self::Arrow | Self::Unary => Self::Unary,
        }
    }

    /// Whether operators of this level may follow one another, as in `1 + 2 + 3`. The grammar
    /// has the others at most once: `1 to 2 to 3` is not an expression, and `1 = 1 = 1` is one in
    /// [XPath 1.0](https://www.w3.org/TR/1999/REC-xpath-19991116/#booleans) alone.
    pub(super) const fn repeats(self, version: XPathVersion) -> bool {
        if matches!(self, Self::Comparison) {
            return version.is_xpath_10();
        }
        !matches!(
            self,
            Self::Range | Self::InstanceOf | Self::TreatAs | Self::CastableAs | Self::CastAs
        )
    }
}

/// An operator that stands behind its left operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Operator {
    Or,
    And,
    General(GeneralOp),
    Value(ValueOp),
    Node(NodeOp),
    Binary(BinaryOp),
    InstanceOf,
    TreatAs,
    CastableAs,
    CastAs,
    Arrow,
}

impl Operator {
    pub(super) const fn level(self, version: XPathVersion) -> Level {
        match self {
            Self::General(
                GeneralOp::Less
                | GeneralOp::LessEqual
                | GeneralOp::Greater
                | GeneralOp::GreaterEqual,
            ) if version.is_xpath_10() => Level::Relational,
            Self::Or => Level::Or,
            Self::And => Level::And,
            Self::General(_) | Self::Value(_) | Self::Node(_) => Level::Comparison,
            Self::Binary(op) => match op {
                BinaryOp::Concat => Level::Concat,
                BinaryOp::Range => Level::Range,
                BinaryOp::Add | BinaryOp::Subtract => Level::Additive,
                BinaryOp::Multiply
                | BinaryOp::Divide
                | BinaryOp::IntegerDivide
                | BinaryOp::Modulus => Level::Multiplicative,
                BinaryOp::Union => Level::Union,
                BinaryOp::Intersect | BinaryOp::Except => Level::IntersectExcept,
            },
            Self::InstanceOf => Level::InstanceOf,
            Self::TreatAs => Level::TreatAs,
            Self::CastableAs => Level::CastableAs,
            Self::CastAs => Level::CastAs,
            Self::Arrow => Level::Arrow,
        }
    }

    /// The version the operator came with and what to call it, `None` for one XPath 1.0 has.
    pub(super) const fn since(self) -> Option<(XPathVersion, &'static str)> {
        match self {
            Self::Node(_) => Some((XPathVersion::XPath20, "a node comparison")),
            Self::Value(_) => Some((XPathVersion::XPath20, "a value comparison")),
            Self::Binary(BinaryOp::Concat) => Some((
                XPathVersion::XPath30,
                "the string concatenation operator `||`",
            )),
            Self::Binary(BinaryOp::Range) => {
                Some((XPathVersion::XPath20, "the range operator `to`"))
            }
            Self::Binary(BinaryOp::IntegerDivide) => {
                Some((XPathVersion::XPath20, "the operator `idiv`"))
            }
            Self::Binary(BinaryOp::Intersect | BinaryOp::Except) => {
                Some((XPathVersion::XPath20, "the operator `intersect`/`except`"))
            }
            Self::InstanceOf => Some((XPathVersion::XPath20, "the `instance of` operator")),
            Self::TreatAs => Some((XPathVersion::XPath20, "the `treat as` operator")),
            Self::CastableAs => Some((XPathVersion::XPath20, "the `castable as` operator")),
            Self::CastAs => Some((XPathVersion::XPath20, "the `cast as` operator")),
            Self::Arrow => Some((XPathVersion::XPath31, "the arrow operator `=>`")),
            Self::Or | Self::And | Self::General(_) | Self::Binary(_) => None,
        }
    }
}
