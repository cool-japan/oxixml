//! The instructions that nest, each compiled by a function of its own.
//!
//! The functions that lead from an element to its children are on the stack once for every level
//! a stylesheet nests, so what an instruction needs besides its content is kept out of the
//! dispatcher in [`super::instr`], whose frame would otherwise have room for every one of them.

use super::Compiler;
use super::env::{Avt, StaticEnv};
use super::instr::*;
use super::ir::*;
use crate::error::XsltResult;
use oxixml_infoset::NodeRef;
use oxixml_xpath::CompiledXPath;
use std::sync::Arc;

/// `xsl:value-of`.
#[inline(never)]
pub(super) fn value_of(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::ValueOf {
        select: optional_expression(element, "select", env)?,
        content: sequence_constructor(compiler, element, env)?,
        separator: optional_avt(element, "separator", env)?,
        disable_escaping: yes(&env.shadowed_attribute(element, "disable-output-escaping")?),
    })
}

/// `xsl:sequence`.
#[inline(never)]
pub(super) fn sequence(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::Sequence {
        select: optional_expression(element, "select", env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:copy`.
#[inline(never)]
pub(super) fn copy(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::Copy {
        select: optional_expression(element, "select", env)?,
        content: sequence_constructor(compiler, element, env)?,
        use_attribute_sets: used_attribute_sets(compiler, element, env)?,
        copy_namespaces: !no(&env.shadowed_attribute(element, "copy-namespaces")?),
        inherit_namespaces: !no(&env.shadowed_attribute(element, "inherit-namespaces")?),
    })
}

/// `xsl:apply-templates`.
#[inline(never)]
pub(super) fn apply_templates(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    let select = optional_expression(element, "select", env)?;
    let mode = mode_reference(element, env)?;
    if let ModeRef::Named(name) = &mode {
        compiler
            .referenced_modes
            .push(super::ir::ModeKey::Named(name.clone()));
    }
    // `#current` is a mode by way of which the instruction was reached.
    if let Some(mode) = match &mode {
        ModeRef::Default => Some(super::ir::ModeKey::Default),
        ModeRef::Named(name) => Some(super::ir::ModeKey::Named(name.clone())),
        ModeRef::Current => None,
    } {
        env.variables().refer_to(super::Referent::Mode(mode));
    }
    Ok(Instruction::ApplyTemplates {
        select,
        mode,
        sort: sort_keys(compiler, element, env)?,
        params: with_params(compiler, element, env)?,
        tail: false,
    })
}

/// `xsl:call-template`.
#[inline(never)]
pub(super) fn call_template(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    let name = required_setting(element, "name", env)?;
    let name = env.resolve_attribute_name(&name)?;
    let params = with_params(compiler, element, env)?;
    // Whether the template knows each of these parameters, and whether this call site
    // in turn supplies everything the template requires, is only known once every
    // declaration is compiled; `Compiler::check_call_template_params` decides both.
    let supplied = params
        .iter()
        .filter(|param| !param.tunnel)
        .map(|param| param.name.clone())
        .collect();
    env.variables()
        .refer_to(super::Referent::Template(name.clone()));
    compiler.template_calls.push(super::TemplateCall {
        template: name.clone(),
        supplied,
        xslt10: env.xslt10_behavior(),
        location: env.locate(element),
    });
    Ok(Instruction::CallTemplate {
        name,
        params,
        tail: false,
    })
}

/// `xsl:for-each`.
#[inline(never)]
pub(super) fn for_each(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::ForEach {
        select: required_expression(element, "select", env)?,
        sort: sort_keys(compiler, element, env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:for-each-group`.
#[inline(never)]
pub(super) fn for_each_group(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::ForEachGroup {
        select: required_expression(element, "select", env)?,
        grouping: grouping(element, env)?,
        composite: yes(&env.shadowed_attribute(element, "composite")?),
        collation: collation_avt(element, env)?,
        sort: sort_keys(compiler, element, env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:if`.
#[inline(never)]
pub(super) fn if_instruction(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::If {
        test: required_expression(element, "test", env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:variable` and `xsl:param`.
#[inline(never)]
pub(super) fn variable(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::Variable(Box::new(VariableDecl {
        name: env.resolve_attribute_name(&required_setting(element, "name", env)?)?,
        select: optional_expression(element, "select", env)?,
        content: sequence_constructor(compiler, element, env)?,
        as_type: required_type(element, env)?,
        base_uri: env.base_uri().map(Arc::from),
        location: env.locate(element),
    })))
}

/// `xsl:element`.
#[inline(never)]
pub(super) fn element_instruction(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::Element {
        name: required_avt(element, "name", env)?,
        namespace: optional_avt(element, "namespace", env)?,
        prefixes: env.prefixes(),
        use_attribute_sets: used_attribute_sets(compiler, element, env)?,
        inherit_namespaces: !no(&env.shadowed_attribute(element, "inherit-namespaces")?),
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:attribute`.
#[inline(never)]
pub(super) fn attribute(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::Attribute {
        name: required_avt(element, "name", env)?,
        namespace: optional_avt(element, "namespace", env)?,
        prefixes: env.prefixes(),
        select: optional_expression(element, "select", env)?,
        separator: optional_avt(element, "separator", env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:namespace`.
#[inline(never)]
pub(super) fn namespace(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::Namespace {
        name: required_avt(element, "name", env)?,
        select: optional_expression(element, "select", env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:comment`.
#[inline(never)]
pub(super) fn comment(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::Comment {
        select: optional_expression(element, "select", env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:processing-instruction`.
#[inline(never)]
pub(super) fn processing_instruction(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::ProcessingInstruction {
        name: required_avt(element, "name", env)?,
        select: optional_expression(element, "select", env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:document`.
#[inline(never)]
pub(super) fn document(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::Document {
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:message`.
#[inline(never)]
pub(super) fn message(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    let (select, content) = message_content(compiler, element, env)?;
    Ok(Instruction::Message {
        select,
        content,
        terminate: match optional_avt(element, "terminate", env)? {
            Some(avt) => avt,
            None => Avt::literal("no"),
        },
        error_code: error_code(element, env)?,
    })
}

/// The `select` attribute and the content of an `xsl:message` or `xsl:assert`.
///
/// They may have both: the effect is then "the same as if a single `xsl:copy-of` instruction with
/// this `select` attribute were added to the start of the sequence constructor"
/// ([XSLT 3.0 §23.1](https://www.w3.org/TR/xslt-30/#element-message)).
fn message_content(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<(Option<CompiledXPath>, Vec<Instruction>)> {
    let select = optional_expression(element, "select", env)?;
    let mut content = sequence_constructor(compiler, element, env)?;
    if select.is_none() || content.is_empty() {
        return Ok((select, content));
    }
    content.insert(
        0,
        Instruction::Sequence {
            select,
            content: Vec::new(),
        },
    );
    Ok((None, content))
}

/// `xsl:perform-sort`.
#[inline(never)]
pub(super) fn perform_sort(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::PerformSort {
        select: optional_expression(element, "select", env)?,
        sort: sort_keys(compiler, element, env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:assert`.
#[inline(never)]
pub(super) fn assert_instruction(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    let test = required_expression(element, "test", env)?;
    let (select, content) = message_content(compiler, element, env)?;
    Ok(Instruction::Assert {
        test,
        select,
        content,
        error_code: error_code(element, env)?,
    })
}

/// `xsl:break`.
#[inline(never)]
pub(super) fn break_instruction(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::Break {
        select: optional_expression(element, "select", env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:where-populated`.
#[inline(never)]
pub(super) fn where_populated(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::WherePopulated {
        select: optional_expression(element, "select", env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:map`.
#[inline(never)]
pub(super) fn map(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::Map {
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:map-entry`.
#[inline(never)]
pub(super) fn map_entry(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    Ok(Instruction::MapEntry {
        key: required_expression(element, "key", env)?,
        select: optional_expression(element, "select", env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// `xsl:on-empty`, and `xsl:on-non-empty` when `expect_empty` is false.
#[inline(never)]
pub(super) fn on_empty(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
    expect_empty: bool,
) -> XsltResult<Instruction> {
    Ok(Instruction::OnEmpty {
        expect_empty,
        select: optional_expression(element, "select", env)?,
        content: sequence_constructor(compiler, element, env)?,
    })
}
