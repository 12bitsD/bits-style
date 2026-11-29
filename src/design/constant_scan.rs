use std::collections::BTreeMap;
use std::ops::Range;

use tree_sitter::Node;

use crate::analyze::{is_function, meaningful_statements, node_text, visit};
use crate::design::DesignContext;
use crate::design::constants::{FileLiterals, Site};
use crate::design::literal_context::{LiteralContext, classify_literal};
use crate::design::literal_filter::{
    is_candidate_string, is_cross_file_string, is_domain_magnitude,
    unquote_string,
};

pub(super) fn is_upper_snake(name: &str) -> bool {
    name.len() >= 2
        && name.chars().any(|c| c.is_ascii_uppercase())
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

pub(super) fn collect_module_constants(
    ctx: &DesignContext<'_>,
    root: Node,
) -> (BTreeMap<String, String>, Vec<Range<usize>>) {
    let mut values = BTreeMap::new();
    let mut ranges = Vec::new();
    for stmt in meaningful_statements(root) {
        let target_stmt = if stmt.kind() == "export_statement" {
            meaningful_statements(stmt)
                .into_iter()
                .next()
                .unwrap_or(stmt)
        } else {
            stmt
        };
        if let Some((name, rhs)) = constant_binding(ctx.source, target_stmt) {
            ranges.push(rhs.byte_range());
            if matches!(rhs.kind(), "string" | "template_string")
                && let Some(val) = unquote_string(ctx.source, rhs)
            {
                values.insert(val, name);
            }
        }
    }
    (values, ranges)
}

fn constant_binding<'a>(
    source: &str,
    stmt: Node<'a>,
) -> Option<(String, Node<'a>)> {
    let assign = if stmt.kind() == "expression_statement" {
        meaningful_statements(stmt).into_iter().next()?
    } else {
        stmt
    };
    match assign.kind() {
        "assignment" => {
            let left = assign.child_by_field_name("left")?;
            let right = assign.child_by_field_name("right")?;
            let name = node_text(source, left);
            (left.kind() == "identifier" && is_upper_snake(name))
                .then(|| (name.to_owned(), right))
        }
        "lexical_declaration" | "variable_declaration" => {
            if !node_text(source, assign).trim_start().starts_with("const ") {
                return None;
            }
            let decl = meaningful_statements(assign).into_iter().next()?;
            let name_node = decl.child_by_field_name("name")?;
            let rhs = decl.child_by_field_name("value")?;
            let name = node_text(source, name_node);
            is_upper_snake(name).then(|| (name.to_owned(), rhs))
        }
        _ => None,
    }
}

pub(super) fn scan_file_literals(
    ctx: &DesignContext<'_>,
    root: Node,
    annotations: &[Range<usize>],
    const_ranges: &[Range<usize>],
) -> FileLiterals {
    let mut out = FileLiterals::default();
    visit(root, &mut |node| {
        if is_inside_ranges(node, const_ranges) {
            return;
        }
        let Some(fn_id) = enclosing_function_id(node) else {
            return;
        };
        let pos = node.start_position();
        let site = Site {
            fn_id,
            line: pos.row + 1,
            col: pos.column + 1,
        };
        record_node_literal(ctx, node, annotations, (site, &mut out));
    });
    out
}

fn is_inside_ranges(node: Node, ranges: &[Range<usize>]) -> bool {
    let range = node.byte_range();
    ranges
        .iter()
        .any(|r| r.start <= range.start && range.end <= r.end)
}

fn record_node_literal(
    ctx: &DesignContext<'_>,
    node: Node,
    annotations: &[Range<usize>],
    target: (Site, &mut FileLiterals),
) {
    match node.kind() {
        "string" | "template_string" | "raw_string_literal" => {
            record_string(ctx, node, annotations, target);
        }
        "integer" | "float" | "number" => {
            record_number(ctx, node, annotations, target);
        }
        "member_expression" => {
            let (site, out) = target;
            if let Some(env_name) = js_dot_env_name(ctx, node) {
                out.env_vars.entry(env_name.clone()).or_default().push(site);
                out.strings.entry(env_name).or_default().push(site);
            }
        }
        _ => {}
    }
}

fn record_string(
    ctx: &DesignContext<'_>,
    node: Node,
    annotations: &[Range<usize>],
    target: (Site, &mut FileLiterals),
) {
    let (site, out) = target;
    let Some(val) = unquote_string(ctx.source, node) else {
        return;
    };
    let lc = classify_literal(ctx, node, annotations);
    if !lc.allowed || !is_candidate_string(&val, lc.value_position_only) {
        return;
    }
    if lc.is_env_read && is_cross_file_string(&val) {
        out.env_vars.entry(val.clone()).or_default().push(site);
    }
    out.strings.entry(val).or_default().push(site);
}

fn js_dot_env_name(ctx: &DesignContext<'_>, node: Node) -> Option<String> {
    if !ctx.language.is_script() {
        return None;
    }
    let object = node.child_by_field_name("object")?;
    let prop = node.child_by_field_name("property")?;
    if prop.kind() != "property_identifier" {
        return None;
    }
    let recv = node_text(ctx.source, object).trim();
    matches!(recv, "process.env" | "Deno.env")
        .then(|| node_text(ctx.source, prop).to_owned())
        .filter(|name| is_cross_file_string(name))
}

fn enclosing_function_id(node: Node) -> Option<usize> {
    let mut current = node.parent();
    while let Some(p) = current {
        if is_function(p.kind()) {
            return Some(p.id());
        }
        current = p.parent();
    }
    None
}

fn parse_number(raw: &str) -> Option<f64> {
    let clean = raw.trim().replace('_', "");
    if let Some(hex) = clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
    {
        return u64::from_str_radix(hex, 16).ok().map(|v| v as f64);
    }
    if let Some(oct) = clean
        .strip_prefix("0o")
        .or_else(|| clean.strip_prefix("0O"))
    {
        return u64::from_str_radix(oct, 8).ok().map(|v| v as f64);
    }
    clean.parse::<f64>().ok()
}

fn record_number(
    ctx: &DesignContext<'_>,
    node: Node,
    annotations: &[Range<usize>],
    target: (Site, &mut FileLiterals),
) {
    let (site, out) = target;
    let raw = node_text(ctx.source, node).trim();
    let Some(num) = parse_number(raw) else {
        return;
    };
    if num.abs() < 3.0 || !num.is_finite() {
        return;
    }
    let lc: LiteralContext = classify_literal(ctx, node, annotations);
    if !lc.allowed {
        return;
    }
    let key = if num.fract() == 0.0 {
        format!("{}", num as i64)
    } else {
        num.to_string()
    };
    if let Some(param) = lc.config_key {
        out.defaults.entry((param, key)).or_default().push(site);
        return;
    }
    if !lc.math_or_index && is_domain_magnitude(num, raw) {
        out.numbers.entry(key).or_default().push(site);
    }
}
