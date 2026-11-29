use std::collections::{BTreeMap, BTreeSet};

use tree_sitter::Node;

use crate::analyze::{
    find_parameters, is_function, meaningful_statements, node_text,
    parameter_name, parameter_nodes, visit,
};
use crate::design::DesignContext;
use crate::design::class_fields::{
    is_constructor, member_parts, receiver_is_self,
};

pub(crate) fn analyze_encapsulation_boundaries(
    ctx: &mut DesignContext<'_>,
    root: Node,
) {
    let mut functions = Vec::new();
    let mut members = Vec::new();
    visit(root, &mut |node| {
        if is_function(node.kind()) {
            functions.push(node);
        } else if matches!(node.kind(), "attribute" | "member_expression") {
            members.push(node);
        }
    });
    let module_owned = collect_module_owned_containers(ctx, root, &functions);
    for function in functions {
        check_external_state_surgery(ctx, function, &module_owned);
    }
    for member in members {
        check_attribute_train_wreck(ctx, member);
    }
}

fn collect_module_owned_containers(
    ctx: &DesignContext<'_>,
    root: Node,
    functions: &[Node],
) -> BTreeSet<String> {
    let mut owned = collect_top_level_bindings(ctx.source, root);
    let mut fn_counts: BTreeMap<String, usize> = BTreeMap::new();
    for &function in functions {
        let hits = scan_param_assignments(ctx, function);
        for param in hits.keys() {
            *fn_counts.entry(param.clone()).or_default() += 1;
        }
    }
    owned.extend(
        fn_counts
            .into_iter()
            .filter(|(_, count)| *count >= 3)
            .map(|(name, _)| name),
    );
    owned
}

fn collect_top_level_bindings(source: &str, root: Node) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for stmt in meaningful_statements(root) {
        let assign = unwrap_expression_statement(stmt);
        match assign.kind() {
            "assignment" => {
                if let Some(name) = assignment_target_name(source, assign) {
                    names.insert(name);
                }
            }
            "lexical_declaration" | "variable_declaration" => {
                collect_declaration_names(source, assign, &mut names);
            }
            _ => {}
        }
    }
    names
}

fn collect_declaration_names(
    source: &str,
    assign: Node,
    names: &mut BTreeSet<String>,
) {
    for decl in meaningful_statements(assign) {
        if let Some(name) = declarator_name(source, decl) {
            names.insert(name);
        }
    }
}

fn unwrap_expression_statement(stmt: Node) -> Node {
    if stmt.kind() == "expression_statement" {
        meaningful_statements(stmt)
            .into_iter()
            .next()
            .unwrap_or(stmt)
    } else {
        stmt
    }
}

fn assignment_target_name(source: &str, assign: Node) -> Option<String> {
    let left = assign.child_by_field_name("left")?;
    (left.kind() == "identifier").then(|| node_text(source, left).to_owned())
}

fn declarator_name(source: &str, decl: Node) -> Option<String> {
    let name = decl.child_by_field_name("name")?;
    (name.kind() == "identifier").then(|| node_text(source, name).to_owned())
}

fn scan_param_assignments<'a>(
    ctx: &DesignContext<'a>,
    function: Node<'a>,
) -> BTreeMap<String, (BTreeSet<String>, Node<'a>)> {
    let mut assigned: BTreeMap<String, (BTreeSet<String>, Node<'a>)> =
        BTreeMap::new();
    if is_constructor(ctx.source, function) {
        return assigned;
    }
    let Some(params_node) = find_parameters(function) else {
        return assigned;
    };
    let params = parameter_nodes(ctx.language, ctx.source, params_node);
    let param_names: BTreeSet<String> = params
        .iter()
        .filter_map(|p| parameter_name(ctx.source, *p))
        .filter(|n| !matches!(n.as_str(), "self" | "cls" | "this"))
        .collect();
    visit(function, &mut |node| {
        if let Some((param, attr)) =
            public_param_assignment(ctx, node, &param_names)
        {
            let entry = assigned
                .entry(param.to_owned())
                .or_insert_with(|| (BTreeSet::new(), node));
            entry.0.insert(attr.to_owned());
        }
    });
    assigned
}

fn check_external_state_surgery(
    ctx: &mut DesignContext<'_>,
    function: Node,
    module_owned: &BTreeSet<String>,
) {
    for (param, (fields, node)) in scan_param_assignments(ctx, function) {
        if fields.len() >= 3 && !module_owned.contains(&param) {
            emit_state_surgery(ctx, node, &param, &fields);
        }
    }
}

fn is_event_handler_prop(attr: &str) -> bool {
    attr.len() > 2
        && attr.starts_with("on")
        && attr.as_bytes()[2].is_ascii_alphabetic()
}

fn public_param_assignment<'a>(
    ctx: &DesignContext<'a>,
    node: Node<'a>,
    params: &BTreeSet<String>,
) -> Option<(&'a str, &'a str)> {
    let left = match node.kind() {
        "assignment" | "assignment_expression" | "augmented_assignment" => {
            node.child_by_field_name("left")?
        }
        "update_expression" => {
            meaningful_statements(node).into_iter().next()?
        }
        _ => return None,
    };
    let (recv, attr) = member_parts(ctx, left)?;
    let is_dunder = attr.starts_with("__") && attr.ends_with("__");
    if recv.kind() != "identifier"
        || is_dunder
        || attr.starts_with('#')
        || is_event_handler_prop(attr)
    {
        return None;
    }
    let name = node_text(ctx.source, recv);
    params.contains(name).then_some((name, attr))
}

fn emit_state_surgery(
    ctx: &mut DesignContext<'_>,
    node: Node,
    param: &str,
    fields: &BTreeSet<String>,
) {
    let pos = node.start_position();
    let list: Vec<&str> = fields.iter().take(4).map(String::as_str).collect();
    let mut violation = crate::model::Violation::new(
        "BCS018",
        ctx.relative,
        pos.row + 1,
        pos.column + 1,
        "external function rewrites multiple fields of another object (feature envy)",
        format!("{param}.{{{}}}", list.join(", ")),
        "encapsulate_state_transition_in_method",
        false,
    );
    violation.mark_taste_warning("encapsulation");
    violation.prescription = Some(format!(
        "Tell, Don't Ask: move the transition ({{{}}}) into a domain method on `{param}`'s class so it owns its invariants",
        list.join(", ")
    ));
    ctx.violations.push(violation);
}

fn is_platform_hop(attr: &str) -> bool {
    matches!(
        attr,
        "document"
            | "window"
            | "body"
            | "documentElement"
            | "dataset"
            | "style"
            | "classList"
            | "parentElement"
            | "firstChild"
    )
}

fn check_attribute_train_wreck(ctx: &mut DesignContext<'_>, member: Node) {
    if member.parent().is_some_and(|p| {
        matches!(p.kind(), "attribute" | "member_expression")
            && p.child_by_field_name("object")
                .is_some_and(|o| o.id() == member.id())
    }) {
        return;
    }
    let mut hops = 0;
    let mut current = member;
    while matches!(current.kind(), "attribute" | "member_expression") {
        let Some((object, attr)) = member_parts(ctx, current) else {
            return;
        };
        if !is_platform_hop(attr) {
            hops += 1;
        }
        current = object;
    }
    if hops >= 4
        && current.kind() == "identifier"
        && !receiver_is_self(ctx, current)
    {
        emit_train_wreck(ctx, member, hops);
    }
}

fn emit_train_wreck(ctx: &mut DesignContext<'_>, node: Node, hops: usize) {
    let pos = node.start_position();
    let expr = node_text(ctx.source, node).trim();
    let mut violation = crate::model::Violation::new(
        "BCS018",
        ctx.relative,
        pos.row + 1,
        pos.column + 1,
        "attribute chain reaches through too many object internals (train wreck)",
        format!("{hops} hops: {expr}"),
        "<=3_hops_or_explicit_capability",
        false,
    );
    violation.mark_taste_warning("encapsulation");
    violation.prescription = Some(
        "pass the required capability as an explicit parameter or expose a \
         direct method on the owning object instead of chaining through fields"
            .to_owned(),
    );
    ctx.violations.push(violation);
}
