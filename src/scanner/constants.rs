use std::collections::{BTreeMap, BTreeSet};

use crate::design::SharedLiteral;
use crate::model::Violation;

use super::policy::ScanBundle;

type FileLiteral<'a> = (&'a str, &'a SharedLiteral);

pub(super) fn check_cross_file_constants(bundle: &mut ScanBundle<'_>) {
    let mut by_value: BTreeMap<(bool, &str), Vec<FileLiteral<'_>>> =
        BTreeMap::new();
    for scan in bundle.scans {
        for literal in &scan.shared_literals {
            by_value
                .entry((literal.is_script, literal.value.as_str()))
                .or_default()
                .push((scan.relative.as_str(), literal));
        }
    }
    let local_hits: BTreeSet<(String, String)> = bundle
        .violations
        .iter()
        .filter(|v| v.rule_id == "BCS019")
        .filter_map(|v| {
            v.actual.as_str().map(|a| (v.file.clone(), a.to_owned()))
        })
        .collect();
    for ((_, value), entries) in by_value {
        if entries.len() < 2 {
            continue;
        }
        emit_shared_literal(bundle, value, &entries, &local_hits);
    }
}

fn emit_shared_literal(
    bundle: &mut ScanBundle<'_>,
    value: &str,
    entries: &[FileLiteral<'_>],
    local_hits: &BTreeSet<(String, String)>,
) {
    let total_uses: usize =
        entries.iter().map(|(_, lit)| lit.sites.len()).sum();
    if total_uses < 2 {
        return;
    }
    let shared_def = entries.iter().find_map(|(file, lit)| {
        lit.constant_name.as_deref().map(|name| (*file, name))
    });
    let file_names: Vec<&str> = entries.iter().map(|(f, _)| *f).collect();
    let joined = file_names.join(", ");
    for (file, literal) in entries {
        if local_hits.contains(&((*file).to_owned(), value.to_owned())) {
            continue;
        }
        let Some(&(line, col)) = literal.sites.first() else {
            continue;
        };
        let mut violation = Violation::new(
            "BCS019",
            file,
            line,
            col,
            "environment variable name is read inline across multiple files",
            format!(
                "\"{value}\" in {} files ({total_uses} uses)",
                entries.len()
            ),
            "shared_env_constant",
            false,
        );
        violation.mark_taste_warning("state-gain");
        violation.prescription = Some(build_shared_prescription(
            value, total_uses, &joined, shared_def,
        ));
        bundle.violations.push(violation);
    }
}

fn build_shared_prescription(
    value: &str,
    total_uses: usize,
    files: &str,
    shared_def: Option<(&str, &str)>,
) -> String {
    if let Some((def_file, const_name)) = shared_def {
        return format!(
            "reuse `{const_name}` from `{def_file}` (or move it to a shared constants module) instead of repeating \"{value}\" across {files}"
        );
    }
    format!(
        "extract \"{value}\" ({total_uses} uses across {files}) into a shared constants module (e.g. `{value}`) and import it everywhere"
    )
}
