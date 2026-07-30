//! Compiling the *declarations* that may appear at the top level of a stylesheet module.

use super::env::{StaticEnv, XsltVersion};
use super::instr::{
    optional_expression, params_and_body, required_attribute, sequence_constructor, yes,
};
use super::ir::*;
use super::{Compiler, attribute, resolve_names, tokens, xslt_local_name};
use crate::error::{XsltError, XsltResult};
use crate::names::XSLT_NAMESPACE;
use crate::output::{OutputMethod, OutputProperties, Standalone};
use crate::pattern::Pattern;
use oxixml_infoset::{NodeKind, NodeRef, XdmNode};
use std::sync::Arc;

/// Compiles one top-level declaration into the compiler's IR.
///
/// # Errors
///
/// Every static error the declaration raises.
pub(crate) fn compile_declaration(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<()> {
    if !super::instr::use_when_holds(element, env)? {
        return Ok(());
    }
    let Some(local) = xslt_local_name(element) else {
        if crate::names::is_xslt(element) {
            // A top-level element in the XSLT namespace whose name XSLT does not define.
            // XSLT 3.0 §3.9 ignores it, with its content, in forwards-compatible mode; outside
            // that mode it is `XTSE0010`.
            if env.forwards_compatible() {
                return Ok(());
            }
            return Err(XsltError::stat1c(
                "XTSE0010",
                "an element in the XSLT namespace is not a top-level declaration this processor implements",
            ));
        }
        // A simplified stylesheet: the literal result element is the body of a template that
        // matches the root.
        return simplified_stylesheet(compiler, element, env);
    };
    match local {
        "template" => template(compiler, element, env),
        "variable" | "param" => global_variable(compiler, element, env, local == "param"),
        "key" => key(compiler, element, env),
        "output" => output(compiler, element, env),
        "decimal-format" => decimal_format(compiler, element, env),
        "strip-space" => space_control(compiler, element, env, true),
        "preserve-space" => space_control(compiler, element, env, false),
        "attribute-set" => attribute_set(compiler, element, env),
        "function" => function(compiler, element, env),
        "namespace-alias" => namespace_alias(compiler, element, env),
        "mode" => mode(compiler, element, env),
        "character-map" => character_map(compiler, element, env),
        "import-schema" | "include" | "import" | "global-context-item" | "context-item" => Ok(()),
        // Documented gaps: packaging, accumulators and streaming declarations.
        "accumulator" | "use-package" | "expose" | "override" | "accept" | "merge" | "fork"
        | "source-document" => Err(XsltError::stat1c(
            "OXIXML0001",
            format!("`xsl:{local}` is not implemented"),
        )),
        // XSLT 3.0 §3.9: a top-level element the processor does not recognize is ignored,
        // together with its content, when the module states a later version than this one.
        other if env.forwards_compatible() => {
            let _ = other;
            Ok(())
        }
        other => Err(XsltError::stat1c(
            "XTSE0010",
            format!("`xsl:{other}` is not a top-level declaration this processor implements"),
        )),
    }
}

fn simplified_stylesheet(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<()> {
    let mut root_env = env.clone();
    if let Some(version) = super::xslt_attribute(element, "version") {
        root_env.set_version_text(&version);
    }
    let body = super::instr::compile_element(compiler, element, &root_env)?
        .into_iter()
        .collect::<Vec<_>>();
    let pattern = Pattern::compile("/", &root_env)?;
    let priority = pattern.default_priority();
    let index = compiler.ir.templates.len();
    compiler.ir.templates.push(Template {
        pattern: Some(Arc::new(pattern)),
        as_type: None,
        alternative: 0,
        priority,
        import_precedence: compiler.precedence,
        declaration_order: compiler.order,
        params: Arc::new(Vec::new()),
        context_item: None,
        content: Arc::new(body),
    });
    compiler
        .ir
        .modes
        .entry(ModeKey::Default)
        .or_default()
        .rules
        .push(index);
    compiler.ir.version = root_env.version();
    Ok(())
}

/// Compiles the `xsl:context-item` child of `xsl:template`, when it has one.
///
/// [XSLT 3.0 §10.1.1](https://www.w3.org/TR/xslt-30/#context-item). Where the element may
/// stand (first child element, at most one, only under `xsl:template`) and which values `use`
/// admits are settled by [`crate::validate`] before compilation starts; what is left here is
/// the interaction between the two attributes and the containing template.
///
/// # Errors
///
/// `XTSE3088` for `as` together with `use="absent"`, `XTSE0020` for an `as` that is not a
/// single `ItemType` or for a `use` other than `required` on a template rule with no name.
fn context_item(element: &NodeRef, env: &StaticEnv) -> XsltResult<Option<ContextItemDecl>> {
    let Some(declaration) = element.children().into_iter().find(|child| {
        child.node_kind() == NodeKind::Element
            || (child.node_kind() == NodeKind::Text && !child.string_value().trim().is_empty())
    }) else {
        return Ok(None);
    };
    if xslt_local_name(&declaration) != Some("context-item") {
        return Ok(None);
    }
    let env = super::element_env(&declaration, env)?;
    let usage = match attribute(&declaration, "use").as_deref().map(str::trim) {
        None | Some("optional") => ContextItemUse::Optional,
        Some("required") => ContextItemUse::Required,
        Some("absent") => ContextItemUse::Absent,
        Some(other) => {
            return Err(XsltError::stat1c(
                "XTSE0020",
                format!("`{other}` is not a value the `use` attribute of xsl:context-item takes"),
            ));
        }
    };
    // "If the containing xsl:template element has no name attribute then the only permitted
    // value is required" — an unnamed template rule always runs with the matched item in
    // focus, so neither `optional` nor `absent` can describe it.
    if attribute(element, "name").is_none() && usage != ContextItemUse::Required {
        return Err(XsltError::stat1c(
            "XTSE0020",
            "on an xsl:template with no name attribute, xsl:context-item may only say \
             use=\"required\"",
        ));
    }
    let Some(text) = attribute(&declaration, "as") else {
        return Ok(Some(ContextItemDecl {
            as_type: None,
            usage,
        }));
    };
    // [ERR XTSE3088] It is a static error if the as attribute is present when use="absent" is
    // specified.
    if usage == ContextItemUse::Absent {
        return Err(XsltError::stat1c(
            "XTSE3088",
            "xsl:context-item may not have an `as` attribute together with use=\"absent\"",
        ));
    }
    let as_type = crate::typing::RequiredType::compile(&env, &text);
    // The attribute holds an `ItemType`, not a `SequenceType`: an occurrence indicator, or a
    // type this processor cannot parse at all, is outside the permitted value space.
    if as_type.occurrence() != Some(oxixml_xpath::Occurrence::One) {
        return Err(XsltError::stat1c(
            "XTSE0020",
            format!("`{text}` is not a single item type xsl:context-item may require"),
        ));
    }
    Ok(Some(ContextItemDecl {
        as_type: Some(Arc::new(as_type)),
        usage,
    }))
}

fn template(compiler: &mut Compiler, element: &NodeRef, env: &StaticEnv) -> XsltResult<()> {
    let context_item = context_item(element, env)?.map(Arc::new);
    let (params, content) = params_and_body(compiler, element, env)?;
    let as_type = super::instr::required_type(element, env);
    let name = match attribute(element, "name") {
        Some(text) => Some(env.resolve_attribute_name(&text)?),
        None => None,
    };
    // XSLT 3.0 §3.3: a stylesheet may not declare a name in a namespace XSLT reserves, except
    // for the two names the specification itself defines there.
    if let Some(name) = &name
        && name.namespace() == Some(XSLT_NAMESPACE)
        && !matches!(name.local_name(), "initial-template" | "original")
    {
        return Err(XsltError::stat1c(
            "XTSE0080",
            format!("`{name}` is in a namespace a stylesheet may not declare a name in"),
        ));
    }
    let explicit_priority = match attribute(element, "priority") {
        Some(text) => {
            // The value space is `xs:decimal`, which has no exponent.
            let trimmed = text.trim();
            let digits = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
            let decimal = !digits.is_empty()
                && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
                && digits.matches('.').count() <= 1
                && digits.chars().any(|c| c.is_ascii_digit());
            if !decimal {
                return Err(XsltError::stat1c(
                    "XTSE0530",
                    format!("`{text}` is not a valid priority"),
                ));
            }
            Some(trimmed.parse::<f64>().map_err(|_| {
                XsltError::stat1c("XTSE0530", format!("`{text}` is not a valid priority"))
            })?)
        }
        None => None,
    };
    let (modes, all_modes) = template_modes(element, env)?;
    let content = Arc::new(content);
    let params = Arc::new(params);

    match attribute(element, "match") {
        Some(text) => {
            let pattern = Pattern::compile(&text, env)?;
            let priorities = pattern.alternative_priorities();
            let pattern = Arc::new(pattern);
            for (alternative, default) in priorities.into_iter().enumerate() {
                let index = compiler.ir.templates.len();
                compiler.ir.templates.push(Template {
                    pattern: Some(Arc::clone(&pattern)),
                    as_type: as_type.clone(),
                    alternative,
                    priority: explicit_priority.unwrap_or(default),
                    import_precedence: compiler.precedence,
                    declaration_order: compiler.order,
                    params: Arc::clone(&params),
                    context_item: context_item.clone(),
                    content: Arc::clone(&content),
                });
                for mode in &modes {
                    compiler
                        .ir
                        .modes
                        .entry(mode.clone())
                        .or_default()
                        .rules
                        .push(index);
                }
                if all_modes {
                    compiler.all_mode_rules.push(index);
                }
                if alternative == 0
                    && let Some(name) = &name
                {
                    compiler.ir.named_templates.insert(name.clone(), index);
                }
            }
        }
        None => {
            let Some(name) = name else {
                return Err(XsltError::stat1c(
                    "XTSE0500",
                    "xsl:template needs a match or a name attribute",
                ));
            };
            // XSLT 3.0 §6.3: without `match` there is no rule to place, so `mode` and
            // `priority` have nothing to say.
            for forbidden in ["mode", "priority"] {
                if attribute(element, forbidden).is_some() {
                    return Err(XsltError::stat1c(
                        "XTSE0500",
                        format!("`xsl:template` without `match` may not have `{forbidden}`"),
                    ));
                }
            }
            compiler.declare("XTSE0660", "template", name.to_string());
            let index = compiler.ir.templates.len();
            compiler.ir.templates.push(Template {
                pattern: None,
                as_type: as_type.clone(),
                alternative: 0,
                priority: explicit_priority.unwrap_or(0.0),
                import_precedence: compiler.precedence,
                declaration_order: compiler.order,
                params: Arc::clone(&params),
                context_item,
                content: Arc::clone(&content),
            });
            let replace = compiler
                .ir
                .named_templates
                .get(&name)
                .and_then(|existing| compiler.ir.templates.get(*existing))
                .is_none_or(|existing| existing.import_precedence <= compiler.precedence);
            if replace {
                compiler.ir.named_templates.insert(name, index);
            }
        }
    }
    Ok(())
}

/// The modes a template rule belongs to, and whether it was written with `mode="#all"`.
///
/// [XSLT 3.0 §6.6](https://www.w3.org/TR/xslt-30/#modes): an absent `mode` and the token
/// `#default` both name the mode `default-mode` puts in force, `#unnamed` always names the
/// unnamed mode, and `#all` names every mode the package uses.
fn template_modes(element: &NodeRef, env: &StaticEnv) -> XsltResult<(Vec<ModeKey>, bool)> {
    let Some(value) = attribute(element, "mode") else {
        return Ok((vec![super::default_mode_key(env)], false));
    };
    // XSLT 3.0 §6.6 makes every fault in this list `XTSE0550`: an empty list, a repeated
    // token, a token that is not a mode name, or `#all` alongside anything else.
    let bad = |what: &str| XsltError::stat1c("XTSE0550", what.to_owned());
    let written = tokens(&value);
    if written.is_empty() {
        return Err(bad(
            "the `mode` attribute of `xsl:template` may not be empty",
        ));
    }
    for (index, token) in written.iter().enumerate() {
        if written[..index].contains(token) {
            return Err(bad("the `mode` attribute lists a mode twice"));
        }
    }
    let mut modes = Vec::new();
    let mut all = false;
    for token in written {
        match token {
            "#default" => modes.push(super::default_mode_key(env)),
            "#unnamed" => modes.push(ModeKey::Default),
            "#all" => all = true,
            name => {
                let resolved = env
                    .resolve_attribute_name(name)
                    .map_err(|_| bad("the `mode` attribute lists something that is not a name"))?;
                modes.push(ModeKey::Named(resolved));
            }
        }
    }
    if all && !modes.is_empty() {
        return Err(bad(
            "`#all` is the only token the `mode` attribute may then carry",
        ));
    }
    if modes.is_empty() && !all {
        modes.push(super::default_mode_key(env));
    }
    Ok((modes, all))
}

fn global_variable(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
    is_parameter: bool,
) -> XsltResult<()> {
    let name = env.resolve_attribute_name(&required_attribute(element, "name")?)?;
    let precedence = compiler.precedence;
    compiler.declare("XTSE0630", "global", name.to_string());
    let required = is_parameter && yes(&attribute(element, "required"));
    let select = optional_expression(element, "select", env)?;
    // Kept for `Compiler::check_global_self_reference`, which can only judge the scope of this
    // declaration's own `select` once every global name in the package is known.
    if let Some(text) = attribute(element, "select") {
        compiler
            .global_selects
            .push((name.clone(), text, env.clone()));
    }
    let content = sequence_constructor(compiler, element, env)?;
    // As `super::instr::parameter` for a template's own `xsl:param`: a global parameter
    // declared `required="yes"` must not also carry a default (param-0111/param-0113's rule
    // applies at either scope), which is `XTSE0010` rather than a run-time surprise.
    if required && (select.is_some() || !content.is_empty()) {
        return Err(XsltError::stat1c(
            "XTSE0010",
            "xsl:param with required=\"yes\" must not also have a select attribute or a \
             non-empty sequence constructor",
        ));
    }
    let declaration = GlobalVariable {
        name: name.clone(),
        select,
        content,
        is_parameter,
        is_static: yes(&attribute(element, "static")),
        required,
        as_type: super::instr::required_type(element, env),
        import_precedence: precedence,
    };
    match compiler
        .ir
        .globals
        .iter_mut()
        .find(|existing| existing.name == name)
    {
        Some(existing) if existing.import_precedence <= precedence => *existing = declaration,
        Some(_) => {}
        None => compiler.ir.globals.push(declaration),
    }
    Ok(())
}

fn key(compiler: &mut Compiler, element: &NodeRef, env: &StaticEnv) -> XsltResult<()> {
    let name = env.resolve_attribute_name(&required_attribute(element, "name")?)?;
    let pattern = Pattern::compile(&required_attribute(element, "match")?, env)?;
    let use_expression = optional_expression(element, "use", env)?;
    let content = sequence_constructor(compiler, element, env)?;
    // XSLT 3.0 §17.1: the collation of an `xsl:key` must be one the processor recognizes.
    let collation = match attribute(element, "collation") {
        Some(uri) => {
            let uri = uri.trim().to_owned();
            if !crate::run::is_recognized_collation(&uri) {
                return Err(XsltError::stat1c(
                    "XTSE1210",
                    format!("`{uri}` is not a collation this processor recognizes"),
                ));
            }
            Some(uri)
        }
        None => env.default_collation().map(str::to_owned),
    };
    let composite = yes(&attribute(element, "composite"));
    // XSLT 3.0 §17.1: every `xsl:key` of one name must agree about its collation and about
    // `composite`.
    for existing in &compiler.ir.keys {
        if existing.name != name {
            continue;
        }
        if existing.collation != collation {
            return Err(XsltError::stat1c(
                "XTSE1220",
                format!("the xsl:key declarations named `{name}` disagree about the collation"),
            ));
        }
        if existing.composite != composite {
            return Err(XsltError::stat1c(
                "XTSE1222",
                format!("the xsl:key declarations named `{name}` disagree about `composite`"),
            ));
        }
    }
    compiler.ir.keys.push(KeyDefinition {
        name,
        pattern,
        use_expression,
        content,
        collation,
        composite,
    });
    Ok(())
}

/// Reads a serialization parameter whose value must be `yes` or `no`.
///
/// # Errors
///
/// `XTSE0020`, which [XSLT 3.0 §3.5](https://www.w3.org/TR/xslt-30/#attribute-values) makes a
/// static error for any attribute whose value is constrained to a fixed set.
fn boolean_parameter(name: &str, value: &str, version: XsltVersion) -> XsltResult<bool> {
    // XSLT 2.0 admits only `yes` and `no`; XSLT 3.0 widened these attributes to the whole
    // `xs:boolean` lexical space.
    let extended = version >= XsltVersion::V30;
    match value.trim() {
        "yes" => Ok(true),
        "no" => Ok(false),
        "true" | "1" if extended => Ok(true),
        "false" | "0" if extended => Ok(false),
        other => Err(XsltError::stat1c(
            "XTSE0020",
            format!("`{other}` is not a value for the `{name}` parameter"),
        )),
    }
}

/// Resolves a list of `QName`s written on a serialization parameter, where an unprefixed name
/// takes the default namespace declared on the element rather than no namespace.
///
/// # Errors
///
/// `XTSE0280` when a prefix is not bound.
fn resolve_output_names(
    value: &str,
    env: &StaticEnv,
) -> XsltResult<Vec<oxixml_infoset::ExpandedName>> {
    tokens(value)
        .into_iter()
        .map(|token| env.resolve_output_name(token))
        .collect()
}

/// Applies the serialization attributes an `xsl:output` or `xsl:result-document` carries.
///
/// # Errors
///
/// `XTSE1570` for an unknown method or a malformed `QName` list.
pub(crate) fn apply_output_attributes(
    properties: &mut OutputProperties,
    element: &NodeRef,
    env: &StaticEnv,
) -> XsltResult<()> {
    for attribute_node in element.attributes() {
        let Some(name) = attribute_node.node_name() else {
            continue;
        };
        if name.namespace().is_some() {
            continue;
        }
        let value = attribute_node.string_value();
        match name.local_name() {
            // Documented gaps: the `json` and `adaptive` serialization methods, the
            // `parameter-document` attribute and `build-tree="no"` all belong to the XSLT 3.0
            // raw-output and JSON facilities this processor does not implement. They are
            // reported under this crate's own code so that a caller — and the conformance
            // harness — can tell "not implemented" from "your stylesheet is wrong".
            "method" if matches!(value.trim(), "json" | "adaptive") => {
                return Err(XsltError::stat1c(
                    "OXIXML0001",
                    format!(
                        "the `{}` serialization method is not implemented",
                        value.trim()
                    ),
                ));
            }
            "parameter-document" | "build-tree" => {
                return Err(XsltError::stat1c(
                    "OXIXML0001",
                    format!(
                        "the `{}` serialization parameter is not implemented",
                        name.local_name()
                    ),
                ));
            }
            "method" => {
                let method = OutputMethod::parse(value.trim()).ok_or_else(|| {
                    XsltError::stat1c(
                        "XTSE1570",
                        format!("`{value}` is not a serialization method"),
                    )
                })?;
                properties.method = method;
                properties.method_specified = true;
            }
            "version" => properties.version = Some(value),
            "html-version" => {
                if value.trim().parse::<f64>().is_err() {
                    return Err(XsltError::stat1c(
                        "XTSE0020",
                        format!("`{value}` is not a value for the `html-version` parameter"),
                    ));
                }
                properties.html_version = Some(value);
            }
            "encoding" => properties.encoding = value,
            "omit-xml-declaration" => {
                properties.omit_xml_declaration =
                    boolean_parameter("omit-xml-declaration", &value, env.version())?;
            }
            "standalone" => {
                let extended = env.version() >= XsltVersion::V30;
                properties.standalone = match value.trim() {
                    "yes" => Standalone::Yes,
                    "no" => Standalone::No,
                    "true" | "1" if extended => Standalone::Yes,
                    "false" | "0" if extended => Standalone::No,
                    "omit" => Standalone::Omit,
                    other => {
                        return Err(XsltError::stat1c(
                            "XTSE0020",
                            format!("`{other}` is not a value for the `standalone` parameter"),
                        ));
                    }
                };
            }
            "doctype-public" => properties.doctype_public = Some(value),
            "doctype-system" => properties.doctype_system = Some(value),
            // [XSLT 3.0 §26.1](https://www.w3.org/TR/xslt-30/#serialization-parameters): an
            // unprefixed name in these lists is in the default namespace of the element the
            // attribute is written on, not in no namespace.
            "cdata-section-elements" => {
                properties
                    .cdata_section_elements
                    .extend(resolve_output_names(&value, env)?);
            }
            "suppress-indentation" => {
                properties
                    .suppress_indentation
                    .extend(resolve_output_names(&value, env)?);
            }
            "indent" => properties.indent = boolean_parameter("indent", &value, env.version())?,
            "media-type" => properties.media_type = Some(value),
            "item-separator" => properties.item_separator = Some(value),
            "normalization-form" => properties.normalization_form = Some(value),
            "byte-order-mark" => {
                properties.byte_order_mark =
                    boolean_parameter("byte-order-mark", &value, env.version())?;
            }
            "include-content-type" => {
                properties.include_content_type =
                    boolean_parameter("include-content-type", &value, env.version())?;
            }
            "escape-uri-attributes" => {
                properties.escape_uri_attributes =
                    boolean_parameter("escape-uri-attributes", &value, env.version())?;
            }
            "undeclare-prefixes" => {
                properties.undeclare_prefixes =
                    boolean_parameter("undeclare-prefixes", &value, env.version())?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn output(compiler: &mut Compiler, element: &NodeRef, env: &StaticEnv) -> XsltResult<()> {
    let name = match attribute(element, "name") {
        Some(text) => Some(env.resolve_element_name(&text)?),
        None => None,
    };
    match name.clone() {
        None => {
            let mut properties = compiler.ir.output.clone();
            apply_output_attributes(&mut properties, element, env)?;
            compiler.ir.output = properties;
        }
        Some(name) => {
            let mut properties = compiler
                .ir
                .named_outputs
                .get(&name)
                .map(|existing| (**existing).clone())
                .unwrap_or_default();
            apply_output_attributes(&mut properties, element, env)?;
            compiler.ir.named_outputs.insert(name, Arc::new(properties));
        }
    }
    // XSLT 3.0 §26.1 lets several `xsl:output` declarations contribute to one output
    // definition, but not disagree; the judgement waits until every module is compiled.
    for attribute_node in element.attributes() {
        let Some(attribute_name) = attribute_node.node_name() else {
            continue;
        };
        if attribute_name.namespace().is_some() || attribute_name.local_name() == "name" {
            continue;
        }
        compiler.output_attributes.push((
            name.clone(),
            attribute_name.local_name().to_owned(),
            attribute_node.string_value(),
            compiler.precedence,
        ));
    }
    // `use-character-maps` is resolved after all character maps have been seen.
    if let Some(value) = attribute(element, "use-character-maps") {
        let names = resolve_names(&value, env)?;
        compiler.pending_character_maps.push((
            match attribute(element, "name") {
                Some(text) => Some(env.resolve_element_name(&text)?),
                None => None,
            },
            names,
        ));
    }
    Ok(())
}

fn decimal_format(compiler: &mut Compiler, element: &NodeRef, env: &StaticEnv) -> XsltResult<()> {
    let name = match attribute(element, "name") {
        Some(text) => Some(env.resolve_attribute_name(&text)?),
        None => None,
    };
    let mut format = compiler
        .ir
        .decimal_formats
        .get(&name)
        .cloned()
        .unwrap_or_default();
    let single = |value: &str, what: &str| -> XsltResult<char> {
        let mut characters = value.chars();
        match (characters.next(), characters.next()) {
            (Some(character), None) => Ok(character),
            _ => Err(XsltError::stat1c(
                "XTSE0020",
                format!("the `{what}` of xsl:decimal-format must be one character"),
            )),
        }
    };
    for attribute_node in element.attributes() {
        let Some(attribute_name) = attribute_node.node_name() else {
            continue;
        };
        if attribute_name.namespace().is_some() {
            continue;
        }
        let value = attribute_node.string_value();
        format = match attribute_name.local_name() {
            "decimal-separator" => {
                format.with_decimal_separator(single(&value, "decimal-separator")?)
            }
            "grouping-separator" => {
                format.with_grouping_separator(single(&value, "grouping-separator")?)
            }
            "exponent-separator" => {
                format.with_exponent_separator(single(&value, "exponent-separator")?)
            }
            "infinity" => format.with_infinity(value),
            "minus-sign" => format.with_minus_sign(single(&value, "minus-sign")?),
            "NaN" => format.with_nan(value),
            "percent" => format.with_percent(single(&value, "percent")?),
            "per-mille" => format.with_per_mille(single(&value, "per-mille")?),
            "zero-digit" => format.with_zero_digit(single(&value, "zero-digit")?),
            "digit" => format.with_digit(single(&value, "digit")?),
            "pattern-separator" => {
                format.with_pattern_separator(single(&value, "pattern-separator")?)
            }
            _ => format,
        };
    }
    // XSLT 3.0 §18.3.1: two `xsl:decimal-format` declarations for the same name and the same
    // import precedence may not give the same attribute different values. The judgement is
    // deferred to `Compiler::finish`, where the whole set is known.
    for attribute_node in element.attributes() {
        let Some(attribute_name) = attribute_node.node_name() else {
            continue;
        };
        if attribute_name.namespace().is_some() || attribute_name.local_name() == "name" {
            continue;
        }
        compiler.decimal_format_attributes.push((
            name.clone(),
            attribute_name.local_name().to_owned(),
            attribute_node.string_value(),
            compiler.precedence,
        ));
    }
    compiler.ir.decimal_formats.insert(name, format);
    Ok(())
}

/// Applies the two consistency rules a decimal format must satisfy.
///
/// # Errors
///
/// `XTSE1295` when `zero-digit` is not the zero of a decimal digit family, `XTSE1300` when two
/// of the characters a picture string uses are the same
/// ([XSLT 3.0 §18.3.1](https://www.w3.org/TR/xslt-30/#defining-decimal-format)).
pub(crate) fn check_decimal_format(format: &oxixml_fn::numeric::DecimalFormat) -> XsltResult<()> {
    let zero = format.zero_digit();
    // A digit family is ten consecutive code points in category `Nd`, the first of them the
    // zero; that is what `zero-digit` must name.
    let decimal = |c: char| {
        oxixml_unicode::gc::general_category(c)
            == oxixml_unicode::gc::GeneralCategory::DecimalNumber
    };
    let digit_zero = decimal(zero)
        && (0..10).all(|offset| char::from_u32(zero as u32 + offset).is_some_and(decimal))
        && !char::from_u32((zero as u32).wrapping_sub(1)).is_some_and(decimal);
    if !digit_zero {
        return Err(XsltError::stat1c(
            "XTSE1295",
            format!("`{zero}` is not the zero digit of a decimal digit family"),
        ));
    }
    let characters = [
        format.decimal_separator(),
        format.grouping_separator(),
        format.percent(),
        format.per_mille(),
        format.zero_digit(),
        format.digit(),
        format.pattern_separator(),
        format.exponent_separator(),
    ];
    for (index, character) in characters.iter().enumerate() {
        if characters[..index].contains(character) {
            return Err(XsltError::stat1c(
                "XTSE1300",
                format!("`{character}` has two roles in the same decimal format"),
            ));
        }
    }
    Ok(())
}

fn space_control(
    compiler: &mut Compiler,
    element: &NodeRef,
    env: &StaticEnv,
    strip: bool,
) -> XsltResult<()> {
    let value = required_attribute(element, "elements")?;
    for token in tokens(&value) {
        let (test, priority) = if token == "*" {
            (SpaceTest::Any, -0.5)
        } else if let Some(prefix) = token.strip_suffix(":*") {
            (SpaceTest::AnyLocal(env.resolve_prefix(prefix)?), -0.25)
        } else if let Some(local) = token.strip_prefix("*:") {
            (SpaceTest::AnyNamespace(local.to_owned()), -0.25)
        } else {
            (SpaceTest::Name(env.resolve_element_name(token)?), 0.0)
        };
        compiler.ir.space_controls.push(SpaceControl {
            test,
            strip,
            priority,
            import_precedence: compiler.precedence,
        });
    }
    Ok(())
}

fn attribute_set(compiler: &mut Compiler, element: &NodeRef, env: &StaticEnv) -> XsltResult<()> {
    let name = env.resolve_attribute_name(&required_attribute(element, "name")?)?;
    let uses = match attribute(element, "use-attribute-sets") {
        Some(value) => resolve_names(&value, env)?,
        None => Vec::new(),
    };
    compiler
        .attribute_set_references
        .extend(uses.iter().cloned());
    let content = sequence_constructor(compiler, element, env)?;
    compiler
        .ir
        .attribute_sets
        .entry(name)
        .or_default()
        .push(AttributeSet {
            uses,
            content,
            import_precedence: compiler.precedence,
        });
    Ok(())
}

fn function(compiler: &mut Compiler, element: &NodeRef, env: &StaticEnv) -> XsltResult<()> {
    let name = env.resolve_attribute_name(&required_attribute(element, "name")?)?;
    if name.namespace().is_none() {
        return Err(XsltError::stat1c(
            "XTSE0740",
            "the name of an xsl:function must be in a namespace",
        ));
    }
    // XSLT 3.0 §3.1: a stylesheet function may not be declared in a reserved namespace.
    if name
        .namespace()
        .is_some_and(crate::names::is_reserved_namespace)
    {
        return Err(XsltError::stat1c(
            "XTSE0080",
            format!("`{name}` is in a namespace a stylesheet may not declare a name in"),
        ));
    }
    let (params, content) = params_and_body(compiler, element, env)?;
    let arity = params.len();
    let precedence = compiler.precedence;
    compiler.declare("XTSE0770", "function", format!("{name}#{arity}"));
    let existing_precedence = compiler
        .ir
        .functions
        .get(&(name.clone(), arity))
        .map(|existing| existing.import_precedence);
    if existing_precedence.is_none_or(|existing| existing <= precedence) {
        compiler.ir.functions.insert(
            (name, arity),
            UserFunction {
                as_type: super::instr::required_type(element, env),
                params,
                content,
                import_precedence: precedence,
            },
        );
    }
    Ok(())
}

fn namespace_alias(compiler: &mut Compiler, element: &NodeRef, env: &StaticEnv) -> XsltResult<()> {
    let stylesheet = required_attribute(element, "stylesheet-prefix")?;
    let result = required_attribute(element, "result-prefix")?;
    // XSLT 3.0 §11.1.5 gives an unbound prefix here its own code.
    let resolve = |prefix: &str| -> XsltResult<String> {
        if prefix == "#default" {
            return env.resolve_prefix("").or(Ok(String::new()));
        }
        env.resolve_prefix(prefix).map_err(|_| {
            XsltError::stat1c(
                "XTSE0812",
                format!("the prefix `{prefix}` of an `xsl:namespace-alias` is not bound"),
            )
        })
    };
    compiler.ir.namespace_aliases.push((
        resolve(&stylesheet)?,
        resolve(&result)?,
        compiler.precedence,
    ));
    Ok(())
}

fn mode(compiler: &mut Compiler, element: &NodeRef, env: &StaticEnv) -> XsltResult<()> {
    let key = match attribute(element, "name") {
        Some(text) if !matches!(text.trim(), "#default" | "#unnamed") => {
            ModeKey::Named(env.resolve_attribute_name(&text)?)
        }
        _ => ModeKey::Default,
    };
    // XSLT 3.0 §6.6.1: the unnamed mode is always private, and no mode declared in a
    // stylesheet (as opposed to a package's `xsl:expose`) may be abstract.
    if let Some(visibility) = attribute(element, "visibility") {
        let visibility = visibility.trim().to_owned();
        if visibility == "abstract" {
            return Err(XsltError::stat1c(
                "XTSE0020",
                "`abstract` is not a visibility an `xsl:mode` declaration may have",
            ));
        }
        if key == ModeKey::Default && visibility != "private" {
            return Err(XsltError::stat1c(
                "XTSE0020",
                format!("the unnamed mode may not be declared `{visibility}`"),
            ));
        }
    }
    // Two `xsl:mode` declarations for the same mode are only an error when they share the
    // *highest* import precedence for that mode, so the judgement waits until every module is
    // compiled; see `Compiler::check_mode_declarations`.
    compiler
        .mode_declarations
        .push((key.clone(), compiler.precedence));
    let entry = compiler.ir.modes.entry(key).or_default();
    if let Some(policy) = attribute(element, "on-no-match")
        .as_deref()
        .and_then(NoMatchPolicy::parse)
    {
        entry.declaration.on_no_match = policy;
    }
    Ok(())
}

fn character_map(compiler: &mut Compiler, element: &NodeRef, env: &StaticEnv) -> XsltResult<()> {
    let name = env.resolve_element_name(&required_attribute(element, "name")?)?;
    compiler.declare("XTSE1580", "character-map", name.to_string());
    let mut map = std::collections::BTreeMap::new();
    for child in element.children() {
        if child.node_kind() != NodeKind::Element
            || child.node_name().is_none_or(|name| {
                name.namespace() != Some(XSLT_NAMESPACE) || name.local_name() != "output-character"
            })
        {
            continue;
        }
        let character = required_attribute(&child, "character")?;
        let string = required_attribute(&child, "string")?;
        let mut characters = character.chars();
        match (characters.next(), characters.next()) {
            (Some(character), None) => {
                map.insert(character, string);
            }
            _ => {
                return Err(XsltError::stat1c(
                    "XTSE0020",
                    "the `character` of xsl:output-character must be one character",
                ));
            }
        }
    }
    if let Some(value) = attribute(element, "use-character-maps") {
        compiler
            .pending_character_map_uses
            .push((name.clone(), resolve_names(&value, env)?));
    }
    compiler.character_maps.insert(name, map);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::Tree;

    #[test]
    fn decimal_formats_take_single_characters() -> XsltResult<()> {
        let tree = Tree::parse_str(
            r#"<xsl:decimal-format xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
                 decimal-separator="," grouping-separator="." NaN="nicht"/>"#,
        )?;
        let element = tree.document_element().expect("an element");
        let env = StaticEnv::new(XsltVersion::V20);
        let mut compiler = Compiler::new(None);
        decimal_format(&mut compiler, &element, &env)?;
        let format = compiler
            .ir
            .decimal_formats
            .get(&None)
            .expect("the unnamed format");
        assert_eq!(format.decimal_separator(), ',');
        assert_eq!(format.nan(), "nicht");
        Ok(())
    }
}
