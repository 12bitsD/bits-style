use std::sync::OnceLock;

use regex::Regex;
use tree_sitter::Node;

use crate::analyze::node_text;
use crate::design::literal_lexicon::{
    FIELD_SUFFIXES, PLAIN_EXTENSIONS, STOP_WORDS,
};
use crate::language::Language;

pub(super) fn unquote_string(source: &str, node: Node) -> Option<String> {
    let mut out = String::new();
    let mut has_content = false;
    for i in 0..node.named_child_count() {
        let child = node.named_child(i as u32)?;
        match child.kind() {
            "string_content" | "string_fragment" => {
                out.push_str(node_text(source, child));
                has_content = true;
            }
            "interpolation" | "template_substitution" | "escape_sequence" => {
                return None;
            }
            _ => {}
        }
    }
    if !has_content {
        let raw = node_text(source, node).trim();
        if raw.len() < 2 {
            return Some(String::new());
        }
        return Some(raw[1..raw.len() - 1].to_owned());
    }
    Some(out)
}

fn has_pascal_shape(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase()
        && chars.all(|c| c.is_ascii_alphanumeric())
        && s.chars().any(|c| c.is_ascii_lowercase())
}

fn is_lower_field_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !s.ends_with('_')
}

fn is_trivial_literal(s: &str) -> bool {
    s.len() < 3
        || is_selector_or_extension(s)
        || s.chars().any(char::is_whitespace)
        || s.chars().any(char::is_control)
        || !s.chars().any(char::is_alphanumeric)
        || s.contains(['\\', '{', '}'])
        || STOP_WORDS.contains(&s)
        || has_pascal_shape(s)
}

fn is_field_shaped_name(s: &str) -> bool {
    FIELD_SUFFIXES
        .iter()
        .any(|suf| s.len() > suf.len() && s.ends_with(suf))
}

pub(super) fn is_candidate_string(s: &str, value_position_only: bool) -> bool {
    let trimmed = s.trim();
    if is_trivial_literal(trimmed) {
        return false;
    }
    if is_lower_field_name(trimmed) {
        if is_field_shaped_name(trimmed) {
            return false;
        }
        let is_error_token = trimmed.contains('_') || trimmed.len() >= 9;
        return value_position_only && is_error_token;
    }
    trimmed.chars().any(|c| {
        matches!(
            c,
            '_' | '-' | '/' | '\\' | '.' | ':' | '%' | '~' | '=' | '['
        )
    }) || trimmed.chars().any(|c| c.is_ascii_uppercase())
}

pub(super) fn suggest_constant_name(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_uppercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    format!("`{trimmed} = \"{value}\"`")
}

pub(super) fn is_cross_file_string(s: &str) -> bool {
    !s.is_empty()
        && s.len() >= 4
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && s.chars().any(|c| c.is_ascii_uppercase())
        && !STOP_WORDS.contains(&s)
}

pub(super) fn is_power_of_two_or_mask(n: f64) -> bool {
    if n <= 0.0 || n.fract() != 0.0 {
        return false;
    }
    let v = n as u64;
    v.is_power_of_two() || (v + 1).is_power_of_two()
}

pub(super) fn is_domain_magnitude(num: f64, raw: &str) -> bool {
    let abs = num.abs();
    if abs < 15.0
        || is_power_of_two_or_mask(abs)
        || matches!(abs, 10.0 | 80.0 | 100.0 | 443.0 | 1000.0 | 10000.0)
    {
        return false;
    }
    let is_mode = raw.starts_with("0o")
        || raw.starts_with("0O")
        || matches!(abs as u64, 256 | 384 | 420 | 448 | 493 | 511);
    if is_mode {
        return true;
    }
    if (100.0..=599.0).contains(&abs) {
        return false;
    }
    abs >= 100.0 || (4000.0..=4999.0).contains(&abs)
}

fn is_selector_or_extension(s: &str) -> bool {
    s.starts_with('#')
        || s.starts_with("[data-")
        || PLAIN_EXTENSIONS.contains(&s)
        || (s.starts_with('.') && s.contains('-') && !s.contains('/'))
}

pub(super) fn is_config_param_name(name: &str) -> bool {
    static CONFIG: OnceLock<Regex> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            Regex::new(
                r"(timeout|port|limit|max_|min_|ttl|_ms$|_seconds$|_bytes$|_size$|_retries$|_delay|_interval|_days$|_hours$|_minutes$|_chars$|_width$|_lines$|_frames$|_depth$|_rate|per_second)",
            )
            .unwrap()
        })
        .is_match(name)
}

pub(super) fn is_env_receiver(
    language: Language,
    source: &str,
    node: Node,
) -> bool {
    let text = node_text(source, node).trim();
    if matches!(
        text,
        "environ"
            | "env"
            | "env_map"
            | "environment"
            | "os.environ"
            | "process.env"
    ) {
        return true;
    }
    language == Language::Python && text == "os"
}

pub(super) fn is_receiver_root(source: &str, node: Node) -> bool {
    node.kind() == "this"
        || (node.kind() == "identifier"
            && matches!(node_text(source, node), "self" | "cls" | "this"))
}
