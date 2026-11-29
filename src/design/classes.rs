use std::collections::{BTreeMap, BTreeSet};

use tree_sitter::Node;

use crate::analyze::{
    find_parameters, is_function, meaningful_statements, node_text,
    parameter_nodes, visit,
};
use crate::design::DesignContext;
use crate::design::class_fields::{
    is_constructor, member_parts, receiver_is_self,
};
use crate::language::Language;

pub(super) struct ClassDiag {
    pub message: &'static str,
    pub actual: String,
    pub prescription: &'static str,
}

pub(super) fn emit_class_warning(
    ctx: &mut DesignContext<'_>,
    node: Node,
    diag: ClassDiag,
) {
    let pos = node.start_position();
    let mut violation = crate::model::Violation::new(
        "BCS018",
        ctx.relative,
        pos.row + 1,
        pos.column + 1,
        diag.message,
        diag.actual,
        "cohesive_encapsulated_class",
        false,
    );
    violation.mark_taste_warning("encapsulation");
    violation.prescription = Some(diag.prescription.to_owned());
    ctx.violations.push(violation);
}

pub(super) struct ClassRecord<'a> {
    pub name_node: Node<'a>,
    pub name: String,
    pub bases: Vec<String>,
    pub methods: Vec<Node<'a>>,
    pub decorated: bool,
}

pub(crate) fn analyze_classes(ctx: &mut DesignContext<'_>, root: Node) {
    if !(ctx.language == Language::Python || ctx.language.is_script()) {
        return;
    }
    let records = collect_classes(ctx, root);
    let subclassed: BTreeSet<&str> = records
        .iter()
        .flat_map(|r| r.bases.iter().map(String::as_str))
        .collect();
    let base_map: BTreeMap<&str, &[String]> = records
        .iter()
        .map(|r| (r.name.as_str(), r.bases.as_slice()))
        .collect();
    for record in &records {
        super::class_lifecycle::check_inheritance_depth(ctx, record, &base_map);
        check_anemic_accessors(ctx, record);
        super::class_lifecycle::check_pseudo_oo_methods(
            ctx,
            record,
            &subclassed,
        );
        super::class_lifecycle::check_constructor_contract(ctx, record);
    }
}

fn collect_classes<'a>(
    ctx: &DesignContext<'a>,
    root: Node<'a>,
) -> Vec<ClassRecord<'a>> {
    let mut records = Vec::new();
    visit(root, &mut |node| {
        if let Some(record) = extract_class(ctx, node) {
            records.push(record);
        }
    });
    records
}

fn extract_class<'a>(
    ctx: &DesignContext<'a>,
    node: Node<'a>,
) -> Option<ClassRecord<'a>> {
    let (class_node, decorated) = if node.kind() == "decorated_definition" {
        (node.child_by_field_name("definition")?, true)
    } else if matches!(node.kind(), "class_definition" | "class_declaration") {
        (node, false)
    } else {
        return None;
    };
    let name_node = class_node.child_by_field_name("name")?;
    let body = class_node.child_by_field_name("body")?;
    let mut methods = Vec::new();
    for child in meaningful_statements(body) {
        if is_function(child.kind()) {
            methods.push(child);
        } else if child.kind() == "decorated_definition"
            && let Some(def) = child.child_by_field_name("definition")
            && is_function(def.kind())
        {
            methods.push(def);
        }
    }
    Some(ClassRecord {
        name_node,
        name: node_text(ctx.source, name_node).to_owned(),
        bases: extract_bases(ctx, class_node),
        methods,
        decorated,
    })
}

fn extract_bases(ctx: &DesignContext<'_>, class_node: Node) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(args) = class_node.child_by_field_name("superclasses") {
        for arg in meaningful_statements(args) {
            let text = node_text(ctx.source, arg).trim();
            if !text.contains('=') {
                out.push(text.to_owned());
            }
        }
    }
    if let Some(heritage) = meaningful_statements(class_node)
        .into_iter()
        .find(|n| n.kind() == "class_heritage")
    {
        let text = node_text(ctx.source, heritage);
        for part in text.split(',') {
            let base = part
                .trim()
                .trim_start_matches("extends")
                .trim_start_matches("implements")
                .trim();
            if !base.is_empty() {
                out.push(base.to_owned());
            }
        }
    }
    out
}

fn check_anemic_accessors(
    ctx: &mut DesignContext<'_>,
    record: &ClassRecord<'_>,
) {
    if record.decorated || super::class_lifecycle::is_exception_or_data(record)
    {
        return;
    }
    let mut accessors = 0;
    for &method in &record.methods {
        if is_constructor(ctx.source, method) {
            continue;
        }
        if !is_trivial_accessor(ctx, method) {
            return;
        }
        accessors += 1;
    }
    if accessors >= 3 {
        let prescription = if ctx.language == Language::Python {
            "replace getter/setter boilerplate with `@dataclass(frozen=True)` \
             for plain data, or move invariants into domain methods"
        } else {
            "replace getX/setX boilerplate with an explicit `interface`/`type` \
             for plain data, or encapsulate invariants in domain methods"
        };
        emit_class_warning(
            ctx,
            record.name_node,
            ClassDiag {
                message: "class exposes raw state through getter/setter \
                          boilerplate without domain behavior",
                actual: format!("{} ({accessors} accessors)", record.name),
                prescription,
            },
        );
    }
}

fn is_trivial_accessor(ctx: &DesignContext<'_>, method: Node) -> bool {
    if method
        .parent()
        .is_some_and(|p| p.kind() == "decorated_definition")
    {
        return false;
    }
    let Some(name_node) = method.child_by_field_name("name") else {
        return false;
    };
    let name = node_text(ctx.source, name_node);
    let is_named = name.starts_with("get_")
        || name.starts_with("set_")
        || (name.len() > 3
            && (name.starts_with("get") || name.starts_with("set"))
            && name.as_bytes()[3].is_ascii_uppercase());
    if !is_named || is_js_getter_setter_kind(method) {
        return false;
    }
    let Some(body) = method.child_by_field_name("body") else {
        return false;
    };
    let stmts: Vec<Node> = meaningful_statements(body)
        .into_iter()
        .filter(|s| !super::class_lifecycle::is_docstring(ctx.language, *s))
        .collect();
    let [stmt] = stmts.as_slice() else {
        return false;
    };
    matches_trivial_read(ctx, *stmt) || matches_trivial_write(ctx, *stmt)
}

fn is_js_getter_setter_kind(method: Node) -> bool {
    (0..method.child_count()).any(|i| {
        method
            .child(i)
            .is_some_and(|c| matches!(c.kind(), "get" | "set"))
    })
}

fn matches_trivial_read(ctx: &DesignContext<'_>, stmt: Node) -> bool {
    let expr = if stmt.kind() == "return_statement" {
        meaningful_statements(stmt).into_iter().next()
    } else {
        (stmt.kind() == "expression_statement").then_some(stmt)
    };
    let Some(expr) = expr else {
        return false;
    };
    member_parts(ctx, expr).is_some_and(|(recv, _)| receiver_is_self(ctx, recv))
}

fn matches_trivial_write(ctx: &DesignContext<'_>, stmt: Node) -> bool {
    let assign = if stmt.kind() == "expression_statement" {
        meaningful_statements(stmt).into_iter().next()
    } else {
        Some(stmt)
    };
    let target = assign
        .filter(|n| matches!(n.kind(), "assignment" | "assignment_expression"))
        .and_then(|n| n.child_by_field_name("left"));
    target
        .and_then(|t| member_parts(ctx, t))
        .is_some_and(|(recv, _)| receiver_is_self(ctx, recv))
}

pub(super) fn collect_constructor_eager_call<'a>(
    ctx: &DesignContext<'_>,
    ctor: Node<'a>,
    allowed: &[&str],
) -> Option<(Node<'a>, String)> {
    let body = ctor.child_by_field_name("body")?;
    let mut found = None;
    visit(body, &mut |node| {
        if found.is_none()
            && matches!(node.kind(), "call" | "call_expression")
            && let Some(callee) = node.child_by_field_name("function")
            && let Some((recv, attr)) = member_parts(ctx, callee)
            && receiver_is_self(ctx, recv)
            && allowed.contains(&attr)
        {
            found = Some((node, attr.to_owned()));
        }
    });
    found
}

pub(super) fn method_uses_receiver(
    ctx: &DesignContext<'_>,
    method: Node,
) -> bool {
    let Some(body) = method.child_by_field_name("body") else {
        return false;
    };
    let mut uses = false;
    visit(body, &mut |node| {
        if receiver_is_self(ctx, node) {
            uses = true;
        }
    });
    uses
}

pub(super) fn method_arity(
    ctx: &DesignContext<'_>,
    method: Node,
) -> Option<usize> {
    let params =
        parameter_nodes(ctx.language, ctx.source, find_parameters(method)?);
    Some(params.len())
}

pub(super) fn count_body_statements(language: Language, method: Node) -> usize {
    let Some(body) = method.child_by_field_name("body") else {
        return 0;
    };
    meaningful_statements(body)
        .into_iter()
        .filter(|s| !super::class_lifecycle::is_docstring(language, *s))
        .count()
}
