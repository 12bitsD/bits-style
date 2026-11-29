use std::collections::{BTreeMap, BTreeSet};

use tree_sitter::Node;

use crate::analyze::node_text;
use crate::design::DesignContext;
use crate::design::class_fields::is_constructor;
use crate::design::classes::{
    ClassDiag, ClassRecord, collect_constructor_eager_call,
    count_body_statements, emit_class_warning, method_arity,
    method_uses_receiver,
};
use crate::language::Language;

const LIFECYCLE_CALLS: &[&str] = &[
    "connect",
    "start",
    "load",
    "setup",
    "initialize",
    "init",
    "open",
    "run",
    "listen",
    "bootstrap",
];

pub(super) fn is_exception_or_data(record: &ClassRecord<'_>) -> bool {
    if record.name.ends_with("Error") || record.name.ends_with("Exception") {
        return true;
    }
    record.bases.iter().any(|b| {
        b.ends_with("Error")
            || b.ends_with("Exception")
            || matches!(
                b.as_str(),
                "Exception"
                    | "BaseException"
                    | "NamedTuple"
                    | "TypedDict"
                    | "Protocol"
            )
    })
}

fn is_interface_marker(base: &str) -> bool {
    matches!(base, "ABC" | "ABCMeta" | "object" | "Protocol")
        || base.starts_with("Generic[")
        || base.starts_with("Protocol[")
}

pub(super) fn check_inheritance_depth(
    ctx: &mut DesignContext<'_>,
    record: &ClassRecord<'_>,
    base_map: &BTreeMap<&str, &[String]>,
) {
    if is_exception_or_data(record) {
        return;
    }
    let mut depth = 0;
    let mut current = record.name.as_str();
    let mut seen = BTreeSet::new();
    while seen.insert(current) {
        let Some(bases) = base_map.get(current) else {
            break;
        };
        let Some(first) = bases.first() else {
            break;
        };
        if first.ends_with("Error")
            || first.ends_with("Exception")
            || is_interface_marker(first)
        {
            return;
        }
        depth += 1;
        current = first.as_str();
    }
    if depth >= 3 {
        emit_class_warning(
            ctx,
            record.name_node,
            ClassDiag {
                message: "inheritance hierarchy exceeds two levels; \
                          prefer composition",
                actual: format!("{} (depth={depth})", record.name),
                prescription: "flatten the hierarchy with composition; keep \
                               implementation inheritance to <= 2 is-a levels",
            },
        );
    }
}

pub(super) fn check_pseudo_oo_methods(
    ctx: &mut DesignContext<'_>,
    record: &ClassRecord<'_>,
    subclassed: &BTreeSet<&str>,
) {
    if !record.bases.is_empty() || subclassed.contains(record.name.as_str()) {
        return;
    }
    for &method in &record.methods {
        if let Some(name_node) = pseudo_oo_method(ctx, method) {
            let name = node_text(ctx.source, name_node);
            emit_class_warning(
                ctx,
                name_node,
                ClassDiag {
                    message: "instance method never uses self/this and belongs outside the class (pseudo-OO)",
                    actual: format!("{}.{name}", record.name),
                    prescription: "extract as a module-level function, or move it onto the object it actually manipulates (or mark @staticmethod if intentional)",
                },
            );
        }
    }
}

fn pseudo_oo_method<'a>(
    ctx: &DesignContext<'a>,
    method: Node<'a>,
) -> Option<Node<'a>> {
    if is_constructor(ctx.source, method)
        || method
            .parent()
            .is_some_and(|p| p.kind() == "decorated_definition")
    {
        return None;
    }
    let name_node = method.child_by_field_name("name")?;
    let name = node_text(ctx.source, name_node);
    if name.starts_with("__") && name.ends_with("__") {
        return None;
    }
    let arity = method_arity(ctx, method)?;
    let stmts = count_body_statements(ctx.language, method);
    if arity < 2 || stmts < 3 || method_uses_receiver(ctx, method) {
        return None;
    }
    Some(name_node)
}

pub(super) fn is_docstring(language: Language, stmt: Node) -> bool {
    language == Language::Python
        && stmt.kind() == "expression_statement"
        && stmt.named_child(0).is_some_and(|c| c.kind() == "string")
}

pub(super) fn check_constructor_contract(
    ctx: &mut DesignContext<'_>,
    record: &ClassRecord<'_>,
) {
    let Some(ctor) = record
        .methods
        .iter()
        .find(|m| is_constructor(ctx.source, **m))
    else {
        return;
    };
    if let Some((node, attr)) =
        collect_constructor_eager_call(ctx, *ctor, LIFECYCLE_CALLS)
    {
        emit_class_warning(
            ctx,
            node,
            ClassDiag {
                message: "constructor performs eager lifecycle/IO side effects",
                actual: format!("{}.__init__ -> self.{attr}()", record.name),
                prescription: "keep the constructor inert; move IO/startup into a `@classmethod open/create` factory or context manager (`__enter__`/`__aenter__`)",
            },
        );
    }
    check_two_phase_init(ctx, record);
}

fn check_two_phase_init(ctx: &mut DesignContext<'_>, record: &ClassRecord<'_>) {
    for &method in &record.methods {
        let Some(name_node) = method.child_by_field_name("name") else {
            continue;
        };
        let name = node_text(ctx.source, name_node);
        if matches!(name, "init" | "initialize" | "setup") {
            emit_class_warning(
                ctx,
                name_node,
                ClassDiag {
                    message: "class requires two-phase initialization \
                              after construction",
                    actual: format!("{}.{}()", record.name, name),
                    prescription: "establish invariants inside \
                                   `__init__`/`constructor` so instances are \
                                   valid immediately; use a classmethod \
                                   factory for deferred IO",
                },
            );
        }
    }
}
