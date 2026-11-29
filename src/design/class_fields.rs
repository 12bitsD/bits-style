use std::collections::{BTreeMap, BTreeSet};

use tree_sitter::Node;

use crate::analyze::{is_function, meaningful_statements, node_text, visit};
use crate::design::DesignContext;
use crate::language::Language;
use crate::model::Violation;

const CONTAINER_MUTATORS: &[&str] = &[
    "append",
    "extend",
    "insert",
    "add",
    "update",
    "setdefault",
    "pop",
    "remove",
    "discard",
    "clear",
    "push",
    "splice",
    "unshift",
];

pub(super) fn receiver_is_self(ctx: &DesignContext<'_>, node: Node) -> bool {
    matches!(node.kind(), "this" | "super")
        || (node.kind() == "identifier"
            && matches!(node_text(ctx.source, node), "self" | "cls"))
}

pub(super) fn member_parts<'a>(
    ctx: &DesignContext<'a>,
    node: Node<'a>,
) -> Option<(Node<'a>, &'a str)> {
    let object = node.child_by_field_name("object")?;
    let attr = node
        .child_by_field_name("attribute")
        .or_else(|| node.child_by_field_name("property"))?;
    Some((object, node_text(ctx.source, attr)))
}

pub(super) fn is_constructor(source: &str, function: Node) -> bool {
    function.child_by_field_name("name").is_some_and(|n| {
        matches!(node_text(source, n), "__init__" | "constructor")
    })
}

pub(crate) fn analyze_state_boundaries(
    ctx: &mut DesignContext<'_>,
    root: Node,
) {
    if ctx.language != Language::Python {
        return;
    }
    let mut classes = Vec::new();
    visit(root, &mut |node| {
        if node.kind() == "class_definition" {
            classes.push(node);
        }
    });
    for class in classes {
        check_shared_class_mutables(ctx, class);
    }
}

fn is_mutable_literal(source: &str, rhs: Node) -> bool {
    if matches!(
        rhs.kind(),
        "list" | "dictionary" | "set" | "array" | "object"
    ) {
        return true;
    }
    if matches!(rhs.kind(), "call" | "call_expression" | "new_expression")
        && let Some(func) = rhs
            .child_by_field_name("function")
            .or_else(|| rhs.child_by_field_name("constructor"))
    {
        let name = node_text(source, func);
        return matches!(
            name,
            "list"
                | "dict"
                | "set"
                | "defaultdict"
                | "deque"
                | "Array"
                | "Map"
                | "Set"
        );
    }
    false
}

fn check_shared_class_mutables(ctx: &mut DesignContext<'_>, class: Node) {
    let Some(body) = class.child_by_field_name("body") else {
        return;
    };
    let mut mutables = BTreeMap::new();
    for stmt in meaningful_statements(body) {
        if let Some((name, node)) = class_mutable_entry(ctx.source, stmt) {
            mutables.insert(name, node);
        }
    }
    if mutables.is_empty() {
        return;
    }
    let init_owned = collect_init_attributes(ctx, body);
    let mut hits = Vec::new();
    visit(body, &mut |node| {
        if let Some(attr) = mutated_self_attribute(ctx, node)
            && mutables.contains_key(attr)
            && !init_owned.contains(attr)
        {
            hits.push((node, attr.to_owned()));
        }
    });
    for (node, attr) in hits {
        emit_shared_mutable(ctx, node, &attr);
    }
}

fn class_mutable_entry<'a>(
    source: &str,
    stmt: Node<'a>,
) -> Option<(String, Node<'a>)> {
    let assign = if stmt.kind() == "expression_statement" {
        meaningful_statements(stmt).into_iter().next()?
    } else {
        stmt
    };
    if assign.kind() != "assignment" {
        return None;
    }
    if assign
        .child_by_field_name("type")
        .is_some_and(|ty| node_text(source, ty).contains("ClassVar"))
    {
        return None;
    }
    let left = assign.child_by_field_name("left")?;
    let right = assign.child_by_field_name("right")?;
    if left.kind() != "identifier" || !is_mutable_literal(source, right) {
        return None;
    }
    let name = node_text(source, left);
    let is_constant = name.chars().all(|c| !c.is_ascii_lowercase());
    if is_constant || matches!(name, "__slots__" | "_fields_") {
        return None;
    }
    Some((name.to_owned(), left))
}

fn collect_init_attributes(
    ctx: &DesignContext<'_>,
    body: Node,
) -> BTreeSet<String> {
    let mut owned = BTreeSet::new();
    let mut inits = Vec::new();
    visit(body, &mut |node| {
        if is_function(node.kind())
            && node
                .child_by_field_name("name")
                .is_some_and(|n| node_text(ctx.source, n) == "__init__")
        {
            inits.push(node);
        }
    });
    for init in inits {
        visit(init, &mut |node| {
            if matches!(node.kind(), "assignment" | "augmented_assignment")
                && let Some(target) = node.child_by_field_name("left")
                && let Some((recv, attr)) = member_parts(ctx, target)
                && receiver_is_self(ctx, recv)
            {
                owned.insert(attr.to_owned());
            }
        });
    }
    owned
}

fn mutated_self_attribute<'a>(
    ctx: &DesignContext<'a>,
    node: Node<'a>,
) -> Option<&'a str> {
    if matches!(node.kind(), "assignment" | "augmented_assignment")
        && let Some(left) = node.child_by_field_name("left")
    {
        let target = if left.kind() == "subscript" {
            left.child_by_field_name("value")?
        } else {
            left
        };
        let (recv, attr) = member_parts(ctx, target)?;
        if receiver_is_self(ctx, recv) {
            return (node.kind() == "augmented_assignment"
                || left.kind() == "subscript")
                .then_some(attr);
        }
    }
    if matches!(node.kind(), "call" | "call_expression")
        && let Some(callee) = node.child_by_field_name("function")
        && let Some((container, method)) = member_parts(ctx, callee)
        && CONTAINER_MUTATORS.contains(&method)
        && let Some((recv, attr)) = member_parts(ctx, container)
        && receiver_is_self(ctx, recv)
    {
        return Some(attr);
    }
    None
}

fn emit_shared_mutable(ctx: &mut DesignContext<'_>, node: Node, attr: &str) {
    let pos = node.start_position();
    let mut violation = Violation::new(
        "BCS018",
        ctx.relative,
        pos.row + 1,
        pos.column + 1,
        "instance method mutates a class-level mutable attribute shared across all instances",
        format!("self.{attr}"),
        "instance_owned_state_in_init",
        false,
    );
    violation.mark_high_confidence_violation();
    violation.category = Some("encapsulation".to_owned());
    violation.prescription = Some(format!(
        "initialize `self.{attr}` with a fresh container in `__init__` instead of mutating the class attribute `{attr}`"
    ));
    ctx.violations.push(violation);
}
