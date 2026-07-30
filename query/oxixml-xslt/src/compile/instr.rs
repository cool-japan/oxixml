//! Compiling a *sequence constructor* — the content of a template, of `xsl:for-each`, of a
//! literal result element — into [`Instruction`]s.
//!
//! [XSLT 3.0 §5.6](https://www.w3.org/TR/xslt-30/#sequence-constructors) defines the content
//! model: text nodes become literal text, elements in the XSLT namespace become instructions,
//! everything else becomes a literal result element whose attributes are attribute value
//! templates.

use super::env::{Avt, StaticEnv, XsltVersion};
use super::ir::*;
use super::{Compiler, attribute, element_env, resolve_names, tokens, xslt_local_name};
use crate::error::{XsltError, XsltResult};
use crate::names::{XSLT_NAMESPACE, is_available_instruction};
use crate::pattern::Pattern;
use crate::typing::RequiredType;
use oxixml_infoset::{ExpandedName, NodeKind, NodeRef, XdmNode};
use oxixml_qname::XML_NAMESPACE;
use oxixml_xpath::CompiledXPath;
use std::sync::Arc;

/// Compiles the `as` attribute of `element`, when it has one.
pub(crate) fn required_type(element: &NodeRef, env: &StaticEnv) -> Option<Arc<RequiredType>> {
    attribute(element, "as").map(|text| Arc::new(RequiredType::compile(env, &text)))
}

/// Compiles the children of `parent` into a sequence constructor.
///
/// # Errors
///
/// Every static error the instructions raise.
pub(crate) fn sequence_constructor(
    compiler: &mut Compiler,
    parent: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Vec<Instruction>> {
    let mut out = Vec::new();
    for child in parent.children() {
        match child.node_kind() {
            NodeKind::Text => {
                let text = child.string_value();
                if text.trim().is_empty() && !preserves_space(parent) {
                    continue;
                }
                out.push(text_instruction(&text, env, false)?);
            }
            NodeKind::Element => {
                if let Some(instruction) = compile_element(compiler, &child, env)? {
                    out.push(instruction);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Compiles one text node of a sequence constructor, honouring `expand-text`.
///
/// # Errors
///
/// Any static error an embedded expression raises.
fn text_instruction(
    text: &str,
    env: &StaticEnv,
    disable_escaping: bool,
) -> XsltResult<Instruction> {
    if !env.expands_text() || !text.contains(['{', '}']) {
        return Ok(Instruction::Text {
            text: text.to_owned(),
            disable_escaping,
        });
    }
    let template = env.compile_avt(text)?;
    match template.constant() {
        Some(constant) => Ok(Instruction::Text {
            text: constant.to_owned(),
            disable_escaping,
        }),
        None => Ok(Instruction::TextTemplate {
            template,
            disable_escaping,
        }),
    }
}

/// Whether whitespace-only text children of this element are significant — `xsl:text` keeps
/// them, and so does any element carrying `xml:space="preserve"`.
fn preserves_space(element: &NodeRef) -> bool {
    if xslt_local_name(element) == Some("text") {
        return true;
    }
    element.attributes().into_iter().any(|attribute| {
        attribute.node_name().is_some_and(|name| {
            name.namespace() == Some(XML_NAMESPACE) && name.local_name() == "space"
        }) && attribute.string_value() == "preserve"
    })
}

/// Compiles one element of a sequence constructor. Returns `None` for an element that
/// contributes nothing (a stray `xsl:sort`, say, which its parent has already collected).
pub(crate) fn compile_element(
    compiler: &mut Compiler,
    element: &NodeRef,
    parent_env: &StaticEnv,
) -> XsltResult<Option<Instruction>> {
    let env = element_env(element, parent_env)?;
    if !use_when_holds(element, &env)? {
        return Ok(None);
    }
    // XSLT 3.0 §3.9: "[ERR XTDE0160] It is a dynamic error if an element has an effective
    // version of V (with V < 3.0) when the implementation does not support backwards
    // compatible behavior for XSLT version V." §3.9.2 settles V = 2.0 for every 3.0 processor
    // ("no differences are defined for XSLT 2.0 behavior … will therefore produce the same
    // results"), so only an effective version of 1.0 is at stake, and §27.4 leaves it to the
    // processor whether it claims the XSLT 1.0 compatibility feature — which
    // `StaticOptions::with_backwards_compatibility` chooses. Under the strict reading the
    // element's whole subtree collapses into the raising instruction: nothing inside it can be
    // evaluated without evaluating it, and the error stays *dynamic*, so a 1.0 branch that is
    // never taken still costs nothing.
    if env.version() == XsltVersion::V10 && !compiler.backwards_compatibility {
        let name = element
            .node_name()
            .map_or_else(|| "element".to_owned(), |name| name.to_string());
        return Ok(Some(Instruction::BackwardsCompatible { name }));
    }
    let Some(local) = xslt_local_name(element) else {
        if crate::names::is_xslt(element) {
            // An element in the XSLT namespace that XSLT does not define is never a literal
            // result element: it is an unknown instruction, and runs its `xsl:fallback`.
            let name = element
                .node_name()
                .unwrap_or_else(|| ExpandedName::new(Some(XSLT_NAMESPACE), "unknown"));
            let fallback = fallback_children(compiler, element, &env)?;
            // An unrecognized XSLT element inside a sequence constructor stays a static
            // error even in forwards-compatible mode: `error-0010bb`, whose module states
            // version 22.0, expects `XTSE0010` and notes that the earlier draft's `XTDE1450`
            // was withdrawn. Only `use-when` and unrecognized *top-level* declarations are
            // relaxed there.
            if fallback.is_empty() {
                return Err(XsltError::stat1c(
                    "XTSE0010",
                    format!("`{name}` is not an XSLT element this processor implements"),
                ));
            }
            return Ok(Some(Instruction::Unknown { name, fallback }));
        }
        // XSLT 3.0 §3.7: an element whose prefix an `extension-element-prefixes` attribute in
        // scope names is an *extension instruction*, not a literal result element. This
        // processor implements no extension instructions, so evaluating one runs its
        // `xsl:fallback` children, and `XTDE1450` if it has none.
        if is_extension_instruction(element) {
            let name = element
                .node_name()
                .unwrap_or_else(|| ExpandedName::new(None::<&str>, "unknown"));
            let fallback = fallback_children(compiler, element, &env)?;
            return Ok(Some(Instruction::Unknown { name, fallback }));
        }
        return Ok(Some(literal_element(compiler, element, &env)?));
    };
    // The streaming, merging, packaging and dynamic-evaluation instructions are documented
    // gaps. Reporting them under this crate's own code — rather than as a stylesheet error —
    // lets a caller, and the conformance harness, tell "not implemented" from "not valid".
    if UNIMPLEMENTED_INSTRUCTIONS.contains(&local)
        && fallback_children(compiler, element, &env)?.is_empty()
    {
        return Err(XsltError::stat1c(
            "OXIXML0001",
            format!("`xsl:{local}` is not implemented"),
        ));
    }
    let instruction = match local {
        "text" => {
            let text: String = element
                .children()
                .iter()
                .filter(|child| child.node_kind() == NodeKind::Text)
                .map(XdmNode::string_value)
                .collect();
            let disable_escaping = yes(&attribute(element, "disable-output-escaping"));
            text_instruction(&text, &env, disable_escaping)?
        }
        "value-of" => Instruction::ValueOf {
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
            separator: optional_avt(element, "separator", &env)?,
            disable_escaping: yes(&attribute(element, "disable-output-escaping")),
        },
        "sequence" => Instruction::Sequence {
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "copy-of" => Instruction::CopyOf {
            select: required_expression(element, "select", &env)?,
            copy_namespaces: !no(&attribute(element, "copy-namespaces")),
        },
        "copy" => Instruction::Copy {
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
            use_attribute_sets: used_attribute_sets(compiler, element, &env)?,
            copy_namespaces: !no(&attribute(element, "copy-namespaces")),
        },
        "apply-templates" => Instruction::ApplyTemplates {
            select: optional_expression(element, "select", &env)?,
            mode: mode_reference(element, &env)?,
            sort: sort_keys(compiler, element, &env)?,
            params: with_params(compiler, element, &env)?,
        },
        "apply-imports" => Instruction::ApplyImports {
            params: with_params(compiler, element, &env)?,
        },
        "next-match" => Instruction::NextMatch {
            params: with_params(compiler, element, &env)?,
        },
        "call-template" => {
            let name = required_attribute(element, "name")?;
            let name = env.resolve_attribute_name(&name)?;
            let params = with_params(compiler, element, &env)?;
            // Whether the template knows each of these parameters, and whether this call site
            // in turn supplies everything the template requires, is only known once every
            // declaration is compiled; `Compiler::check_call_template_params` decides both.
            let supplied = params
                .iter()
                .filter(|param| !param.tunnel)
                .map(|param| param.name.clone())
                .collect();
            compiler.call_template_params.push((name.clone(), supplied));
            Instruction::CallTemplate { name, params }
        }
        "for-each" => Instruction::ForEach {
            select: required_expression(element, "select", &env)?,
            sort: sort_keys(compiler, element, &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "for-each-group" => Instruction::ForEachGroup {
            select: required_expression(element, "select", &env)?,
            grouping: grouping(element, &env)?,
            composite: yes(&attribute(element, "composite")),
            collation: optional_avt(element, "collation", &env)?,
            sort: sort_keys(compiler, element, &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "if" => Instruction::If {
            test: required_expression(element, "test", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "choose" => choose(compiler, element, &env)?,
        "variable" | "param" => Instruction::Variable(Box::new(VariableDecl {
            name: env.resolve_attribute_name(&required_attribute(element, "name")?)?,
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
            as_type: required_type(element, &env),
        })),
        "element" => Instruction::Element {
            name: required_avt(element, "name", &env)?,
            namespace: optional_avt(element, "namespace", &env)?,
            prefixes: prefix_snapshot(&env),
            use_attribute_sets: used_attribute_sets(compiler, element, &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "attribute" => Instruction::Attribute {
            name: required_avt(element, "name", &env)?,
            namespace: optional_avt(element, "namespace", &env)?,
            prefixes: prefix_snapshot(&env),
            select: optional_expression(element, "select", &env)?,
            separator: optional_avt(element, "separator", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "namespace" => Instruction::Namespace {
            name: required_avt(element, "name", &env)?,
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "comment" => Instruction::Comment {
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "processing-instruction" => Instruction::ProcessingInstruction {
            name: required_avt(element, "name", &env)?,
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "document" => Instruction::Document {
            content: sequence_constructor(compiler, element, &env)?,
        },
        "number" => Instruction::Number(Box::new(number(element, &env)?)),
        "message" => Instruction::Message {
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
            terminate: match optional_avt(element, "terminate", &env)? {
                Some(avt) => avt,
                None => Avt::literal("no"),
            },
            error_code: error_code(element, &env)?,
        },
        "analyze-string" => analyze_string(compiler, element, &env)?,
        "perform-sort" => Instruction::PerformSort {
            select: optional_expression(element, "select", &env)?,
            sort: sort_keys(compiler, element, &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "result-document" => result_document(compiler, element, &env)?,
        "try" => try_catch(compiler, element, &env)?,
        "assert" => Instruction::Assert {
            test: required_expression(element, "test", &env)?,
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
            error_code: error_code(element, &env)?,
        },
        "iterate" => iterate(compiler, element, &env)?,
        "next-iteration" => Instruction::NextIteration {
            params: with_params(compiler, element, &env)?,
        },
        "break" => Instruction::Break {
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "on-empty" => Instruction::OnEmpty {
            expect_empty: true,
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "on-non-empty" => Instruction::OnEmpty {
            expect_empty: false,
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "where-populated" => Instruction::WherePopulated {
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "map" => Instruction::Map {
            content: sequence_constructor(compiler, element, &env)?,
        },
        "map-entry" => Instruction::MapEntry {
            key: required_expression(element, "key", &env)?,
            select: optional_expression(element, "select", &env)?,
            content: sequence_constructor(compiler, element, &env)?,
        },
        "fallback" => Instruction::Fallback,
        "sort"
        | "with-param"
        | "matching-substring"
        | "non-matching-substring"
        | "when"
        | "otherwise"
        | "on-completion"
        | "catch"
        | "param-not-here" => return Ok(None),
        other => {
            let fallback = fallback_children(compiler, element, &env)?;
            // XSLT 3.0 §3.9: in forwards-compatible mode an unrecognized XSLT instruction is
            // compiled rather than rejected, and only fails — `XTDE1450` — if it is actually
            // evaluated with no `xsl:fallback` to stand in for it.
            if fallback.is_empty() && !is_available_instruction(other) && !env.forwards_compatible()
            {
                return Err(XsltError::stat1c(
                    "XTSE0010",
                    format!("`xsl:{other}` is not an instruction this processor implements"),
                ));
            }
            Instruction::Unknown {
                name: ExpandedName::new(Some(XSLT_NAMESPACE), other),
                fallback,
            }
        }
    };
    Ok(Some(instruction))
}

/// The XSLT instructions and declarations this processor documents as gaps.
const UNIMPLEMENTED_INSTRUCTIONS: &[&str] = &[
    "accept",
    "accumulator",
    "accumulator-rule",
    "evaluate",
    "expose",
    "fork",
    "merge",
    "merge-action",
    "merge-key",
    "merge-source",
    "override",
    "package",
    "source-document",
    "use-package",
];

/// A snapshot of the namespace bindings in scope, for resolving a `QName` computed at run time.
fn prefix_snapshot(env: &StaticEnv) -> std::sync::Arc<Vec<(String, String)>> {
    std::sync::Arc::new(
        env.namespaces()
            .map(|(prefix, uri)| (prefix.to_owned(), uri.to_owned()))
            .collect(),
    )
}

fn literal_element(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    let name = element.node_name().ok_or_else(|| {
        XsltError::stat1c("XTSE0010", "a literal result element must have a name")
    })?;
    let excluded = excluded_prefixes(element, env)?;
    let mut namespaces = Vec::new();
    for namespace in element.namespaces() {
        let prefix = namespace.node_name().map(|n| n.local_name().to_owned());
        let uri = namespace.string_value();
        if uri == XSLT_NAMESPACE || uri == XML_NAMESPACE || prefix.as_deref() == Some("xml") {
            continue;
        }
        if excluded.contains(&uri) {
            continue;
        }
        namespaces.push((prefix, uri));
    }

    let mut attributes = Vec::new();
    let mut use_attribute_sets = Vec::new();
    for attribute in element.attributes() {
        let Some(attribute_name) = attribute.node_name() else {
            continue;
        };
        if attribute_name.namespace() == Some(XSLT_NAMESPACE) {
            if attribute_name.local_name() == "use-attribute-sets" {
                use_attribute_sets = resolve_names(&attribute.string_value(), env)?;
            }
            continue;
        }
        let prefix = prefix_of(element, attribute_name.namespace());
        attributes.push((
            attribute_name,
            prefix,
            env.compile_avt(&attribute.string_value())?,
        ));
    }

    compiler
        .attribute_set_references
        .extend(use_attribute_sets.iter().cloned());
    Ok(Instruction::Literal(Box::new(LiteralElement {
        prefix: prefix_of(element, name.namespace()),
        name,
        namespaces,
        attributes,
        use_attribute_sets,
        content: sequence_constructor(compiler, element, env)?,
    })))
}

/// The prefix bound to `namespace` on `element`, preferring the one actually written.
fn prefix_of(element: &NodeRef, namespace: Option<&str>) -> Option<String> {
    let namespace = namespace?;
    element.namespaces().into_iter().find_map(|binding| {
        (binding.string_value() == namespace)
            .then(|| binding.node_name().map(|n| n.local_name().to_owned()))
            .flatten()
    })
}

/// The namespaces `exclude-result-prefixes` and `extension-element-prefixes` remove from a
/// literal result element.
fn excluded_prefixes(element: &NodeRef, env: &StaticEnv) -> XsltResult<Vec<String>> {
    let mut excluded = Vec::new();
    let mut collect = |value: &str| -> XsltResult<()> {
        for token in tokens(value) {
            match token {
                "#all" => {
                    for (_, uri) in env.namespaces() {
                        excluded.push(uri.to_owned());
                    }
                }
                "#default" => {
                    if let Ok(uri) = env.resolve_prefix("") {
                        excluded.push(uri);
                    }
                }
                prefix => excluded.push(env.resolve_prefix(prefix)?),
            }
        }
        Ok(())
    };
    for name in ["exclude-result-prefixes", "extension-element-prefixes"] {
        if let Some(value) = attribute(element, name) {
            collect(&value)?;
        }
        if let Some(value) = super::xslt_attribute(element, name) {
            collect(&value)?;
        }
    }
    // Inherited from ancestors, which the specification makes cumulative.
    let mut ancestor = element.parent();
    while let Some(node) = ancestor {
        if node.node_kind() == NodeKind::Element {
            for name in ["exclude-result-prefixes", "extension-element-prefixes"] {
                if let Some(value) = super::xslt_attribute(&node, name) {
                    collect(&value)?;
                }
                if crate::names::is_xslt(&node)
                    && let Some(value) = attribute(&node, name)
                {
                    collect(&value)?;
                }
            }
        }
        ancestor = node.parent();
    }
    Ok(excluded)
}

fn choose(compiler: &mut Compiler, element: &NodeRef, env: &StaticEnv) -> XsltResult<Instruction> {
    let mut branches = Vec::new();
    for child in element.children() {
        if child.node_kind() != NodeKind::Element {
            continue;
        }
        let child_env = element_env(&child, env)?;
        // A branch may carry `use-when`, which decides at compile time whether it exists at
        // all — `version-001` guards a branch that names an instruction of a later version.
        if !use_when_holds(&child, &child_env)? {
            continue;
        }
        match xslt_local_name(&child) {
            Some("when") => branches.push((
                Some(required_expression(&child, "test", &child_env)?),
                sequence_constructor(compiler, &child, &child_env)?,
            )),
            Some("otherwise") => {
                branches.push((None, sequence_constructor(compiler, &child, &child_env)?))
            }
            _ => {}
        }
    }
    if branches.is_empty() {
        return Err(XsltError::stat1c(
            "XTSE0010",
            "xsl:choose must have at least one xsl:when",
        ));
    }
    Ok(Instruction::Choose { branches })
}

fn analyze_string(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    let mut matching = None;
    let mut non_matching = None;
    for child in element.children() {
        if child.node_kind() != NodeKind::Element {
            continue;
        }
        let child_env = element_env(&child, env)?;
        match xslt_local_name(&child) {
            Some("matching-substring") => {
                matching = Some(sequence_constructor(compiler, &child, &child_env)?);
            }
            Some("non-matching-substring") => {
                non_matching = Some(sequence_constructor(compiler, &child, &child_env)?);
            }
            _ => {}
        }
    }
    Ok(Instruction::AnalyzeString {
        select: required_expression(element, "select", env)?,
        regex: required_avt(element, "regex", env)?,
        flags: match optional_avt(element, "flags", env)? {
            Some(avt) => avt,
            None => Avt::literal(""),
        },
        matching,
        non_matching,
    })
}

fn result_document(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    let mut output = compiler.ir.output.clone();
    if let Some(format) = attribute(element, "format")
        && !format.contains('{')
    {
        // XSLT 3.0 §23.1: `format` names an output definition; a value that is not an EQName,
        // or that names no `xsl:output`, is `XTDE1460`. The specification allows a processor
        // to report it statically when no curly brackets are involved, which is what the
        // pending list below does once every `xsl:output` has been seen.
        let name = env.resolve_element_name(&format).map_err(|_| {
            XsltError::stat1c(
                "XTDE1460",
                format!("`{format}` is not a usable output definition name"),
            )
        })?;
        match compiler.ir.named_outputs.get(&name) {
            Some(named) => output = (**named).clone(),
            None => compiler.result_document_formats.push((name, format)),
        }
    }
    crate::compile::decl::apply_output_attributes(&mut output, element, env)?;
    Ok(Instruction::ResultDocument {
        href: optional_avt(element, "href", env)?,
        output: std::sync::Arc::new(output),
        content: sequence_constructor(compiler, element, env)?,
    })
}

/// Compiles `xsl:try` and the `xsl:catch` clauses that follow its content.
fn try_catch(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Instruction> {
    let mut content = Vec::new();
    let mut catches = Vec::new();
    for child in element.children() {
        if child.node_kind() == NodeKind::Element && xslt_local_name(&child) == Some("catch") {
            let child_env = crate::compile::element_env(&child, env)?;
            let errors = match attribute(&child, "errors") {
                Some(list) => catch_tests(&list, &child_env)?,
                None => vec![CatchTest::Any],
            };
            catches.push(CatchClause {
                errors,
                select: optional_expression(&child, "select", &child_env)?,
                content: sequence_constructor(compiler, &child, &child_env)?,
            });
            continue;
        }
        match child.node_kind() {
            NodeKind::Text => {
                let text = child.string_value();
                if !text.trim().is_empty() || preserves_space(element) {
                    content.push(Instruction::Text {
                        text,
                        disable_escaping: false,
                    });
                }
            }
            NodeKind::Element => {
                if let Some(instruction) = compile_element(compiler, &child, env)? {
                    content.push(instruction);
                }
            }
            _ => {}
        }
    }
    Ok(Instruction::Try {
        select: optional_expression(element, "select", env)?,
        content,
        catches,
    })
}

/// Parses the name tests of an `xsl:catch/@errors` list.
///
/// # Errors
///
/// `XTSE0280` when a prefix is not bound.
fn catch_tests(list: &str, env: &StaticEnv) -> XsltResult<Vec<CatchTest>> {
    let mut tests = Vec::new();
    for token in list.split_whitespace() {
        tests.push(match token {
            "*" => CatchTest::Any,
            _ => match token.split_once(':') {
                Some((prefix, "*")) => CatchTest::AnyLocal(Some(catch_namespace(prefix, env)?)),
                Some(("*", local)) => CatchTest::AnyNamespace(local.to_owned()),
                Some((prefix, local)) => CatchTest::Name(ExpandedName::new(
                    Some(catch_namespace(prefix, env)?),
                    local,
                )),
                // An unprefixed name in `errors` is in the `err:` namespace, which is where
                // every error the specification defines lives.
                None => CatchTest::Name(ExpandedName::new(
                    Some(crate::error::ERROR_NAMESPACE),
                    token,
                )),
            },
        });
    }
    Ok(tests)
}

/// Resolves a prefix inside `xsl:catch/@errors`, where `err` is bound to the error namespace
/// even when the stylesheet does not declare it.
fn catch_namespace(prefix: &str, env: &StaticEnv) -> XsltResult<String> {
    match env.resolve_prefix(prefix) {
        Ok(uri) => Ok(uri),
        Err(error) if prefix == "err" => {
            let _ = error;
            Ok(crate::error::ERROR_NAMESPACE.to_owned())
        }
        Err(error) => Err(error),
    }
}

fn iterate(compiler: &mut Compiler, element: &NodeRef, env: &StaticEnv) -> XsltResult<Instruction> {
    let mut params = Vec::new();
    let mut on_completion = Vec::new();
    let mut content = Vec::new();
    for child in element.children() {
        match child.node_kind() {
            NodeKind::Text => {
                let text = child.string_value();
                if !text.trim().is_empty() {
                    content.push(text_instruction(&text, env, false)?);
                }
            }
            NodeKind::Element => {
                let child_env = element_env(&child, env)?;
                match xslt_local_name(&child) {
                    Some("param") => params.push(parameter(compiler, &child, &child_env)?),
                    Some("on-completion") => {
                        on_completion = sequence_constructor(compiler, &child, &child_env)?;
                    }
                    _ => {
                        if let Some(instruction) = compile_element(compiler, &child, env)? {
                            content.push(instruction);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(Instruction::Iterate {
        select: required_expression(element, "select", env)?,
        params,
        content,
        on_completion,
    })
}

fn grouping(element: &NodeRef, env: &StaticEnv) -> XsltResult<Grouping> {
    if let Some(text) = attribute(element, "group-by") {
        return Ok(Grouping::By(env.compile_expression(&text)?));
    }
    if let Some(text) = attribute(element, "group-adjacent") {
        return Ok(Grouping::Adjacent(env.compile_expression(&text)?));
    }
    if let Some(text) = attribute(element, "group-starting-with") {
        return Ok(Grouping::StartingWith(Pattern::compile(&text, env)?));
    }
    if let Some(text) = attribute(element, "group-ending-with") {
        return Ok(Grouping::EndingWith(Pattern::compile(&text, env)?));
    }
    Err(XsltError::stat1c(
        "XTSE1080",
        "xsl:for-each-group needs one of group-by, group-adjacent, group-starting-with or \
         group-ending-with",
    ))
}

fn number(element: &NodeRef, env: &StaticEnv) -> XsltResult<NumberSpec> {
    // XSLT 3.0 §12.1: `start-at` is a whitespace-separated list of integers; written without
    // curly brackets, anything else is the static error `XTSE0020`.
    if let Some(value) = attribute(element, "start-at")
        && !value.contains('{')
        && (value.split_whitespace().next().is_none()
            || value
                .split_whitespace()
                .any(|token| token.parse::<i64>().is_err()))
    {
        return Err(XsltError::stat1c(
            "XTSE0020",
            format!("`{value}` is not a list of integers for `start-at`"),
        ));
    }
    let level = match attribute(element, "level").as_deref() {
        Some("multiple") => NumberLevel::Multiple,
        Some("any") => NumberLevel::Any,
        Some("single") | None => NumberLevel::Single,
        Some(other) => {
            return Err(XsltError::stat1c(
                "XTSE0020",
                format!("`{other}` is not a valid xsl:number level"),
            ));
        }
    };
    Ok(NumberSpec {
        value: optional_expression(element, "value", env)?,
        select: optional_expression(element, "select", env)?,
        level,
        count: match attribute(element, "count") {
            Some(text) => Some(Pattern::compile(&text, env)?),
            None => None,
        },
        from: match attribute(element, "from") {
            Some(text) => Some(Pattern::compile(&text, env)?),
            None => None,
        },
        format: {
            check_literal_language(element)?;
            match optional_avt(element, "format", env)? {
                Some(avt) => avt,
                None => Avt::literal("1"),
            }
        },
        letter_value: optional_avt(element, "letter-value", env)?,
        grouping_separator: optional_avt(element, "grouping-separator", env)?,
        grouping_size: optional_avt(element, "grouping-size", env)?,
        ordinal: optional_avt(element, "ordinal", env)?,
        start_at: optional_avt(element, "start-at", env)?,
        language: optional_avt(element, "lang", env)?,
    })
}

/// Rejects a `lang` attribute written literally whose value is not an `xs:language`.
///
/// XSLT 3.0 §3.5 makes a fixed-value-space attribute written without curly brackets a static
/// error when it lies outside that space, which is `XTSE0020`. A value template is only known
/// at run time and is checked there instead, under `XTDE0030`.
fn check_literal_language(element: &NodeRef) -> XsltResult<()> {
    let Some(value) = attribute(element, "lang") else {
        return Ok(());
    };
    if value.contains('{') || crate::names::is_language(value.trim()) {
        return Ok(());
    }
    Err(XsltError::stat1c(
        "XTSE0020",
        format!("`{value}` is not a value for the `lang` attribute"),
    ))
}

pub(crate) fn sort_keys(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Vec<SortKey>> {
    let mut keys = Vec::new();
    for child in element.children() {
        if child.node_kind() != NodeKind::Element || xslt_local_name(&child) != Some("sort") {
            continue;
        }
        let child_env = element_env(&child, env)?;
        keys.push(SortKey {
            select: optional_expression(&child, "select", &child_env)?,
            content: sequence_constructor(compiler, &child, &child_env)?,
            order: match optional_avt(&child, "order", &child_env)? {
                Some(avt) => avt,
                None => Avt::literal("ascending"),
            },
            data_type: match optional_avt(&child, "data-type", &child_env)? {
                Some(avt) => avt,
                None => Avt::literal("text"),
            },
            case_order: optional_avt(&child, "case-order", &child_env)?,
            language: {
                check_literal_language(&child)?;
                optional_avt(&child, "lang", &child_env)?
            },
            collation: optional_avt(&child, "collation", &child_env)?,
            stable: !no(&attribute(&child, "stable")),
        });
        // XSLT 3.0 §3.5: a `stable` written without curly brackets must lie inside its fixed
        // value space, which makes anything else the static error `XTSE0020`. A value template
        // is only known at run time and is left alone.
        if let Some(value) = attribute(&child, "stable")
            && !value.contains('{')
            && !matches!(value.trim(), "yes" | "no" | "true" | "false" | "1" | "0")
        {
            return Err(XsltError::stat1c(
                "XTSE0020",
                format!("`{value}` is not a value for the `stable` attribute"),
            ));
        }
    }
    Ok(keys)
}

pub(crate) fn with_params(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Vec<WithParam>> {
    let mut params = Vec::new();
    for child in element.children() {
        if child.node_kind() != NodeKind::Element || xslt_local_name(&child) != Some("with-param") {
            continue;
        }
        let child_env = element_env(&child, env)?;
        params.push(WithParam {
            name: child_env.resolve_attribute_name(&required_attribute(&child, "name")?)?,
            select: optional_expression(&child, "select", &child_env)?,
            content: sequence_constructor(compiler, &child, &child_env)?,
            tunnel: yes(&attribute(&child, "tunnel")),
            as_type: required_type(&child, &child_env),
        });
    }
    Ok(params)
}

pub(crate) fn parameter(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<ParamDecl> {
    let required = yes(&attribute(element, "required"));
    let select = optional_expression(element, "select", env)?;
    let content = sequence_constructor(compiler, element, env)?;
    // [XSLT 3.0 §9.2](https://www.w3.org/TR/xslt-30/#element-param) / the suite's param-0111 and
    // param-0113: `required="yes"` promises the caller must supply a value, which a `select`
    // attribute or a non-empty sequence constructor contradicts by giving a default — a static
    // error, `XTSE0010`, rather than deferred to whatever dynamic error an unsupplied value
    // would otherwise raise.
    if required && (select.is_some() || !content.is_empty()) {
        return Err(XsltError::stat1c(
            "XTSE0010",
            "xsl:param with required=\"yes\" must not also have a select attribute or a \
             non-empty sequence constructor",
        ));
    }
    Ok(ParamDecl {
        name: env.resolve_attribute_name(&required_attribute(element, "name")?)?,
        select,
        content,
        required,
        tunnel: yes(&attribute(element, "tunnel")),
        as_type: required_type(element, env),
    })
}

/// Collects the parameters that lead a template or function body, and the body itself.
pub(crate) fn params_and_body(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<(Vec<ParamDecl>, Vec<Instruction>)> {
    let mut params = Vec::new();
    let mut body = Vec::new();
    for child in element.children() {
        match child.node_kind() {
            NodeKind::Text => {
                let text = child.string_value();
                if text.trim().is_empty() {
                    continue;
                }
                body.push(Instruction::Text {
                    text,
                    disable_escaping: false,
                });
            }
            NodeKind::Element => {
                let child_env = element_env(&child, env)?;
                if xslt_local_name(&child) == Some("param") && body.is_empty() {
                    params.push(parameter(compiler, &child, &child_env)?);
                    continue;
                }
                // `xsl:context-item` is a declaration about the template's focus, not an
                // instruction (XSLT 3.0 §10.1.1); `decl::context_item` reads it from the
                // template element directly. Only the one in the position the content model
                // allows — first, before any parameter or body — is passed over here, so that
                // a misplaced one still reaches `compile_element` and is rejected.
                if xslt_local_name(&child) == Some("context-item")
                    && xslt_local_name(element) == Some("template")
                    && params.is_empty()
                    && body.is_empty()
                {
                    continue;
                }
                if let Some(instruction) = compile_element(compiler, &child, env)? {
                    body.push(instruction);
                }
            }
            _ => {}
        }
    }
    Ok((params, body))
}

fn fallback_children(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Vec<Instruction>> {
    let mut out = Vec::new();
    for child in element.children() {
        if child.node_kind() != NodeKind::Element || xslt_local_name(&child) != Some("fallback") {
            continue;
        }
        let child_env = element_env(&child, env)?;
        out.extend(sequence_constructor(compiler, &child, &child_env)?);
    }
    Ok(out)
}

fn mode_reference(element: &NodeRef, env: &StaticEnv) -> XsltResult<ModeRef> {
    match attribute(element, "mode").as_deref().map(str::trim) {
        // An absent `mode`, or `#default`, selects the mode `default-mode` puts in force —
        // the unnamed mode when no `default-mode` is in scope (XSLT 3.0 §6.6.1).
        None | Some("#default") => Ok(super::default_mode_reference(env)),
        Some("#current") => Ok(ModeRef::Current),
        Some("#unnamed") => Ok(ModeRef::Default),
        Some(name) => Ok(ModeRef::Named(env.resolve_attribute_name(name)?)),
    }
}

/// Reads an `error-code` attribute together with the namespaces that resolve its prefix.
///
/// # Errors
///
/// Any static error the attribute value template raises.
fn error_code(element: &NodeRef, env: &StaticEnv) -> XsltResult<Option<ErrorCode>> {
    let Some(template) = optional_avt(element, "error-code", env)? else {
        return Ok(None);
    };
    let namespaces = env
        .namespaces()
        .map(|(prefix, uri)| (prefix.to_owned(), uri.to_owned()))
        .collect();
    Ok(Some(ErrorCode {
        template,
        namespaces,
    }))
}

fn attribute_sets(element: &NodeRef, env: &StaticEnv) -> XsltResult<Vec<ExpandedName>> {
    match attribute(element, "use-attribute-sets") {
        Some(value) => resolve_names(&value, env),
        None => Ok(Vec::new()),
    }
}

/// Reads `use-attribute-sets` and records the reference, so that a name no
/// `xsl:attribute-set` declares can be reported once every declaration is known.
fn used_attribute_sets(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<Vec<ExpandedName>> {
    let names = attribute_sets(element, env)?;
    compiler
        .attribute_set_references
        .extend(names.iter().cloned());
    Ok(names)
}

// --- small attribute helpers ------------------------------------------------------------

pub(crate) fn yes(value: &Option<String>) -> bool {
    matches!(
        value.as_deref().map(str::trim),
        Some("yes") | Some("true") | Some("1")
    )
}

pub(crate) fn no(value: &Option<String>) -> bool {
    matches!(
        value.as_deref().map(str::trim),
        Some("no") | Some("false") | Some("0")
    )
}

pub(crate) fn required_attribute(element: &NodeRef, name: &str) -> XsltResult<String> {
    attribute(element, name).ok_or_else(|| {
        let owner = element
            .node_name()
            .map(|name| name.local_name().to_owned())
            .unwrap_or_default();
        XsltError::stat1c(
            "XTSE0010",
            format!("`xsl:{owner}` requires the `{name}` attribute"),
        )
    })
}

pub(crate) fn optional_expression(
    element: &NodeRef,
    name: &str,
    env: &StaticEnv,
) -> XsltResult<Option<CompiledXPath>> {
    match attribute(element, name) {
        Some(text) => Ok(Some(env.compile_expression(&text)?)),
        None => Ok(None),
    }
}

pub(crate) fn required_expression(
    element: &NodeRef,
    name: &str,
    env: &StaticEnv,
) -> XsltResult<CompiledXPath> {
    env.compile_expression(&required_attribute(element, name)?)
}

pub(crate) fn optional_avt(
    element: &NodeRef,
    name: &str,
    env: &StaticEnv,
) -> XsltResult<Option<Avt>> {
    match attribute(element, name) {
        Some(text) => Ok(Some(env.compile_avt(&text)?)),
        None => Ok(None),
    }
}

pub(crate) fn required_avt(element: &NodeRef, name: &str, env: &StaticEnv) -> XsltResult<Avt> {
    env.compile_avt(&required_attribute(element, name)?)
}

/// Whether `element` is an extension instruction: some ancestor-or-self carries an
/// `extension-element-prefixes` attribute — spelled `xsl:extension-element-prefixes` on a
/// literal result element — that names the prefix the element's own name uses.
fn is_extension_instruction(element: &NodeRef) -> bool {
    let Some(name) = element.node_name() else {
        return false;
    };
    let Some(namespace) = name.namespace() else {
        return false;
    };
    let mut current = Some(element.clone());
    while let Some(node) = current {
        let declared = attribute(&node, "extension-element-prefixes")
            .filter(|_| crate::names::is_xslt(&node))
            .or_else(|| crate::compile::xslt_attribute(&node, "extension-element-prefixes"));
        if let Some(declared) = declared {
            for token in declared.split_whitespace() {
                let bound = node.namespaces().into_iter().find(|binding| {
                    let prefix = binding
                        .node_name()
                        .map(|found| found.local_name().to_owned())
                        .unwrap_or_default();
                    if token == "#default" {
                        prefix.is_empty()
                    } else {
                        prefix == token
                    }
                });
                if bound.is_some_and(|binding| binding.string_value() == namespace) {
                    return true;
                }
            }
        }
        current = node.parent();
    }
    false
}

/// Evaluates a `use-when` attribute, which decides at compile time whether the element is part
/// of the stylesheet at all.
///
/// [XSLT 3.0 §3.13](https://www.w3.org/TR/xslt-30/#conditional-inclusion) evaluates the
/// expression in a static context with no context item and no variables, and discards the
/// element — with everything inside it — when the effective boolean value is false. That is
/// how a stylesheet guards a construct a later version defines: the guarded element never
/// reaches the compiler, so it cannot be a static error.
///
/// # Errors
///
/// Any static error the expression raises.
pub(crate) fn use_when_holds(element: &NodeRef, env: &StaticEnv) -> XsltResult<bool> {
    let text = match attribute(element, "use-when").filter(|_| crate::names::is_xslt(element)) {
        Some(text) => text,
        None => match crate::compile::xslt_attribute(element, "use-when") {
            Some(text) => text,
            None => return Ok(true),
        },
    };
    let compiled = env.compile_expression(&text)?;
    let dynamic = compiled.context();
    Ok(compiled.evaluate_to_boolean_in(&dynamic).unwrap_or(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boolean_attributes_are_parsed_loosely() {
        assert!(yes(&Some("yes".to_owned())));
        assert!(yes(&Some(" true ".to_owned())));
        assert!(!yes(&Some("no".to_owned())));
        assert!(!yes(&None));
        assert!(no(&Some("no".to_owned())));
        assert!(!no(&None));
    }
}
