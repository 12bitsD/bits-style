use std::ops::Range;

use tree_sitter::Node;

use crate::analyze::node_text;
use crate::design::DesignContext;
use crate::design::literal_filter::{
    is_config_param_name, is_env_receiver, is_receiver_root,
};

#[derive(Default)]
pub(super) struct LiteralContext {
    pub allowed: bool,
    pub value_position_only: bool,
    pub config_key: Option<String>,
    pub math_or_index: bool,
    pub is_env_read: bool,
}

pub(super) fn classify_literal(
    ctx: &DesignContext<'_>,
    node: Node,
    annotations: &[Range<usize>],
) -> LiteralContext {
    let range = node.byte_range();
    if annotations
        .iter()
        .any(|r| r.start <= range.start && range.end <= r.end)
    {
        return LiteralContext::default();
    }
    let mut out = LiteralContext {
        allowed: true,
        ..LiteralContext::default()
    };
    let mut current = node;
    let mut depth = 0;
    while let Some(parent) = current.parent() {
        inspect_parent(ctx, node, parent, &mut out);
        if !out.allowed || depth >= 4 {
            break;
        }
        current = parent;
        depth += 1;
    }
    out
}

fn inspect_parent(
    ctx: &DesignContext<'_>,
    child: Node,
    parent: Node,
    out: &mut LiteralContext,
) {
    let source = ctx.source;
    match parent.kind() {
        "pair" => {
            if parent
                .child_by_field_name("key")
                .is_some_and(|k| k.id() == child.id())
            {
                out.allowed = false;
            } else {
                out.value_position_only = true;
            }
        }
        "subscript" | "subscript_expression" => {
            inspect_subscript(ctx, child, parent, out)
        }
        "call" | "call_expression" => inspect_call(ctx, child, parent, out),
        "keyword_argument"
        | "default_parameter"
        | "typed_default_parameter"
        | "assignment_pattern" => inspect_binding(source, parent, out),
        "comparison_operator" | "binary_operator" | "binary_expression" => {
            inspect_operator(source, child, parent, out);
        }
        "unary_operator" | "unary_expression" | "update_expression" => {
            out.math_or_index = true;
        }
        "return_statement" => out.value_position_only = true,
        "assignment" | "variable_declarator" if is_rhs_child(child, parent) => {
            out.value_position_only = true;
        }
        _ => {}
    }
}

fn inspect_binding(source: &str, parent: Node, out: &mut LiteralContext) {
    let name = parent
        .child_by_field_name("name")
        .or_else(|| parent.child_by_field_name("left"));
    if let Some(name_node) = name {
        let key = node_text(source, name_node).trim();
        if is_config_param_name(key) {
            out.config_key = Some(key.to_owned());
        }
    }
}

fn is_rhs_child(child: Node, parent: Node) -> bool {
    parent
        .child_by_field_name("right")
        .is_some_and(|r| r.id() == child.id())
        || parent
            .child_by_field_name("value")
            .is_some_and(|v| v.id() == child.id())
}

fn inspect_subscript(
    ctx: &DesignContext<'_>,
    child: Node,
    parent: Node,
    out: &mut LiteralContext,
) {
    let recv = parent
        .child_by_field_name("value")
        .or_else(|| parent.child_by_field_name("object"));
    let is_index = parent
        .child_by_field_name("subscript")
        .is_some_and(|s| s.id() == child.id())
        || parent
            .child_by_field_name("index")
            .is_some_and(|i| i.id() == child.id());
    if !is_index {
        return;
    }
    if recv.is_some_and(|r| is_env_receiver(ctx.language, ctx.source, r)) {
        out.value_position_only = true;
        out.is_env_read = true;
    } else {
        out.math_or_index = true;
    }
}

fn inspect_call(
    ctx: &DesignContext<'_>,
    child: Node,
    parent: Node,
    out: &mut LiteralContext,
) {
    let source = ctx.source;
    let Some(callee) = parent.child_by_field_name("function") else {
        return;
    };
    let callee_text = node_text(source, callee).trim();
    if matches!(
        callee_text,
        "range" | "int" | "float" | "hex" | "ord" | "chr" | "len"
    ) {
        out.math_or_index = true;
    }
    if let Some(key) = positional_config_callee(callee_text) {
        out.config_key = Some(key.to_owned());
    }
    if matches!(callee_text, "getattr" | "hasattr" | "setattr" | "delattr")
        && first_arg(parent).is_some_and(|a| is_receiver_root(source, a))
    {
        out.allowed = false;
        return;
    }
    if callee_text.ends_with("getenv") {
        out.is_env_read = true;
        out.value_position_only = true;
    }
    if let Some((recv, method)) = callee_parts(source, callee)
        && matches!(method, "get" | "pop" | "setdefault")
        && first_arg(parent).is_some_and(|a| a.id() == child.id())
    {
        if !is_env_receiver(ctx.language, source, recv) {
            out.allowed = false;
        } else {
            out.value_position_only = true;
            out.is_env_read = true;
        }
    }
}

fn positional_config_callee(callee: &str) -> Option<&'static str> {
    if callee.ends_with("sleep") || callee.ends_with("wait_for") {
        return Some("timeout_seconds");
    }
    if matches!(callee, "setTimeout" | "setInterval") {
        return Some("delay_ms");
    }
    if callee.ends_with("chmod") {
        return Some("file_mode");
    }
    None
}

fn callee_parts<'a>(
    source: &'a str,
    callee: Node<'a>,
) -> Option<(Node<'a>, &'a str)> {
    let recv = callee.child_by_field_name("object")?;
    let attr = callee
        .child_by_field_name("attribute")
        .or_else(|| callee.child_by_field_name("property"))?;
    Some((recv, node_text(source, attr)))
}

fn first_arg(call: Node) -> Option<Node> {
    call.child_by_field_name("arguments")?.named_child(0)
}

fn inspect_operator(
    source: &str,
    child: Node,
    parent: Node,
    out: &mut LiteralContext,
) {
    let op = parent
        .child_by_field_name("operator")
        .map(|o| node_text(source, o))
        .map_or_else(|| extract_operator_token(parent), str::to_owned);
    let op = op.as_str();
    if matches!(op, "in" | "not in") {
        let left = parent.named_child(0);
        let right = parent
            .named_child(parent.named_child_count().saturating_sub(1) as u32);
        if left.is_some_and(|l| l.id() == child.id())
            && !right.is_some_and(|r| {
                is_env_receiver(crate::language::Language::Python, source, r)
            })
        {
            out.allowed = false;
        }
        return;
    }
    if matches!(op, "==" | "!=" | "===" | "!==") {
        out.value_position_only = true;
    } else if matches!(
        op,
        "*" | "/" | "%" | "<<" | ">>" | "&" | "|" | "^" | "//" | "**"
    ) {
        out.math_or_index = true;
    }
}

fn extract_operator_token(parent: Node<'_>) -> String {
    for i in 0..parent.child_count() {
        if let Some(c) = parent.child(i)
            && !c.is_named()
            && c.kind() != ","
        {
            return c.kind().to_owned();
        }
    }
    String::new()
}
