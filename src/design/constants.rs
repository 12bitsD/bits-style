use std::collections::{BTreeMap, BTreeSet};

use crate::design::DesignContext;
use crate::design::literal_filter::suggest_constant_name;
use crate::model::Violation;

#[derive(Clone, Debug)]
pub struct SharedLiteral {
    pub value: String,
    pub constant_name: Option<String>,
    pub sites: Vec<(usize, usize)>,
    pub is_script: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Site {
    pub fn_id: usize,
    pub line: usize,
    pub col: usize,
}

#[derive(Default)]
pub(super) struct FileLiterals {
    pub strings: BTreeMap<String, Vec<Site>>,
    pub numbers: BTreeMap<String, Vec<Site>>,
    pub defaults: BTreeMap<(String, String), Vec<Site>>,
    pub env_vars: BTreeMap<String, Vec<Site>>,
}

struct ConstantDiag {
    message: String,
    actual: String,
    prescription: String,
}

pub(crate) fn analyze_constants(
    ctx: &mut DesignContext<'_>,
    literals: &FileLiterals,
) {
    let mut pending = Vec::new();
    queue_string_hits(&literals.strings, &mut pending);
    queue_number_hits(&literals.numbers, &mut pending);
    queue_default_hits(&literals.defaults, &mut pending);
    pending.sort_by_key(|(site, _)| *site);
    for (site, diag) in pending {
        emit_constant_warning(ctx, site, diag);
    }
}

pub(crate) fn collect_shared_literals(
    ctx: &DesignContext<'_>,
    constants: &BTreeMap<String, String>,
    literals: FileLiterals,
) -> Vec<SharedLiteral> {
    literals
        .env_vars
        .into_iter()
        .filter(|(_, sites)| !sites.is_empty())
        .map(|(value, sites)| SharedLiteral {
            constant_name: constants.get(&value).cloned(),
            value,
            sites: sites.into_iter().map(|s| (s.line, s.col)).collect(),
            is_script: ctx.language.is_script(),
        })
        .collect()
}

fn queue_string_hits(
    strings: &BTreeMap<String, Vec<Site>>,
    pending: &mut Vec<(Site, ConstantDiag)>,
) {
    for (value, sites) in strings {
        let Some(site) = repeated_site(sites) else {
            continue;
        };
        pending.push((
            site,
            ConstantDiag {
                message: format!(
                    "repeated domain string literal \"{value}\" should be a named constant"
                ),
                actual: value.clone(),
                prescription: format!(
                    "extract \"{value}\" ({} uses across {} functions) into a module-level constant (e.g. {}) as a single source of truth",
                    sites.len(),
                    distinct_fns(sites),
                    suggest_constant_name(value)
                ),
            },
        ));
    }
}

fn queue_number_hits(
    numbers: &BTreeMap<String, Vec<Site>>,
    pending: &mut Vec<(Site, ConstantDiag)>,
) {
    for (value, sites) in numbers {
        let Some(site) = repeated_site(sites) else {
            continue;
        };
        pending.push((
            site,
            ConstantDiag {
                message: format!(
                    "repeated magic number {value} should be a named constant"
                ),
                actual: value.clone(),
                prescription: format!(
                    "extract {value} ({} uses across {} functions) into a named module-level constant instead of scattering magic numbers",
                    sites.len(),
                    distinct_fns(sites)
                ),
            },
        ));
    }
}

fn queue_default_hits(
    defaults: &BTreeMap<(String, String), Vec<Site>>,
    pending: &mut Vec<(Site, ConstantDiag)>,
) {
    for ((param, value), sites) in defaults {
        let Some(site) = repeated_site(sites) else {
            continue;
        };
        pending.push((
            site,
            ConstantDiag {
                message: format!(
                    "repeated default/config value `{param}={value}` lacks a single source of truth"
                ),
                actual: format!("{param}={value}"),
                prescription: format!(
                    "define a shared default constant for `{param}` ({value}, {} uses across {} functions) instead of repeating the literal",
                    sites.len(),
                    distinct_fns(sites)
                ),
            },
        ));
    }
}

fn distinct_fns(sites: &[Site]) -> usize {
    sites.iter().map(|s| s.fn_id).collect::<BTreeSet<_>>().len()
}

fn repeated_site(sites: &[Site]) -> Option<Site> {
    (sites.len() >= 3 && distinct_fns(sites) >= 2)
        .then(|| sites.iter().min_by_key(|s| (s.line, s.col)).copied())
        .flatten()
}

fn emit_constant_warning(
    ctx: &mut DesignContext<'_>,
    site: Site,
    diag: ConstantDiag,
) {
    let mut violation = Violation::new(
        "BCS019",
        ctx.relative,
        site.line,
        site.col,
        diag.message,
        diag.actual,
        "named_module_constant",
        false,
    );
    violation.mark_taste_warning("state-gain");
    violation.prescription = Some(diag.prescription);
    ctx.violations.push(violation);
}
