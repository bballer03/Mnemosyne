use crate::report::{cut_note, format_size};
use std::fmt::Write as _;

use crate::{
    analysis::LeakSeverity,
    diff::{ObjectDelta, ObjectDeltaKind, ObjectDiffReport},
    hprof::{ClassLevelDelta, HeapDiff},
};

use super::{
    binary_unit_label, bucket_label, dominator_chain_label, identity_strategy_label, risk_label,
};

pub fn render_text(diff: &HeapDiff) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "Heap diff: {} -> {}", diff.before, diff.after);
    let _ = writeln!(
        out,
        "  Delta size: {}",
        diff.delta_bytes
            .map_or_else(|| "not available".into(), format_signed_size)
    );
    let _ = writeln!(
        out,
        "  Delta objects: {}",
        diff.delta_objects
            .map_or_else(|| "not available".into(), format_signed_count)
    );

    if diff.changed_classes.is_none() {
        let _ = writeln!(out, "  Changed classes: not available");
    } else if diff.changed_classes.as_ref().is_some_and(Vec::is_empty) {
        let _ = writeln!(out, "  No class changed its shallow size.");
    } else {
        let _ = writeln!(out, "  Top changes:");
        let shown = diff.changed_classes.as_ref().map_or(0, Vec::len);
        let total = diff.changed_class_total.unwrap_or(0);
        if let Some(note) = cut_note(shown, total, "changed classes") {
            let _ = writeln!(out, "    {note}");
        }
        for entry in diff.changed_classes.iter().flatten() {
            let delta = entry.after_bytes as i64 - entry.before_bytes as i64;
            let _ = writeln!(
                out,
                "    - {}: {} (before {} -> after {})",
                entry.name,
                format_signed_size(delta),
                format_size(entry.before_bytes),
                format_size(entry.after_bytes)
            );
        }
    }

    if let Some(class_diff) = &diff.class_diff {
        if !class_diff.is_empty() {
            let _ = writeln!(out, "  Class-level retained deltas:");
            out.push_str(&render_class_diff_table(class_diff));
            out.push('\n');
            let shown = class_diff.len().min(CLASS_ROWS_SHOWN);
            let total = diff.class_diff_total.unwrap_or(class_diff.len() as u64);
            if let Some(note) = cut_note(shown, total, "changed classes") {
                let _ = writeln!(out, "  {note}");
            }
        }
    }

    if let Some(object_diff) = &diff.object_diff {
        out.push_str(&render_object_diff_text(object_diff));
        out.push('\n');
    }

    out.trim_end_matches('\n').to_string()
}

const CLASS_ROWS_SHOWN: usize = 10;

fn render_class_diff_table(class_diff: &[ClassLevelDelta]) -> String {
    let rows: Vec<[String; 4]> = class_diff
        .iter()
        .take(CLASS_ROWS_SHOWN)
        .map(|entry| {
            let instance_delta = entry.after_instances as i64 - entry.before_instances as i64;
            let retained_delta =
                entry.after_retained_bytes as i64 - entry.before_retained_bytes as i64;
            [
                entry.class_name.clone(),
                format_signed_count(instance_delta),
                format!(
                    "{} -> {}",
                    format_size(entry.before_shallow_bytes),
                    format_size(entry.after_shallow_bytes)
                ),
                format_signed_size(retained_delta),
            ]
        })
        .collect();

    let headers = ["Class", "Instances", "Shallow", "Retained Delta"];
    let class_width = std::iter::once(headers[0].len())
        .chain(rows.iter().map(|row| row[0].len()))
        .max()
        .unwrap_or(headers[0].len());
    let instances_width = std::iter::once(headers[1].len())
        .chain(rows.iter().map(|row| row[1].len()))
        .max()
        .unwrap_or(headers[1].len());
    let shallow_width = std::iter::once(headers[2].len())
        .chain(rows.iter().map(|row| row[2].len()))
        .max()
        .unwrap_or(headers[2].len());
    let retained_width = std::iter::once(headers[3].len())
        .chain(rows.iter().map(|row| row[3].len()))
        .max()
        .unwrap_or(headers[3].len());

    let mut table = String::new();
    let _ = writeln!(
        table,
        "{:<class_width$} | {:>instances_width$} | {:>shallow_width$} | {:>retained_width$}",
        headers[0], headers[1], headers[2], headers[3],
    );
    let _ = writeln!(
        table,
        "{}-+-{}-+-{}-+-{}",
        "-".repeat(class_width),
        "-".repeat(instances_width),
        "-".repeat(shallow_width),
        "-".repeat(retained_width),
    );

    for row in rows {
        let _ = writeln!(
            table,
            "{:<class_width$} | {:>instances_width$} | {:>shallow_width$} | {:>retained_width$}",
            row[0], row[1], row[2], row[3],
        );
    }

    table.trim_end_matches('\n').to_string()
}

fn render_object_diff_text(report: &ObjectDiffReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "object diff (strategy={}, bucket={}, threshold={}):",
        identity_strategy_label(report.strategy),
        bucket_label(report.retained_bucket_bits),
        binary_unit_label(report.retained_change_threshold),
    );

    let _ = writeln!(
        out,
        "  added ({}):",
        listed_of(report.added.len(), report.totals.added_total)
    );
    for delta in &report.added {
        let _ = writeln!(out, "{}", format_object_delta_line(delta));
    }

    let _ = writeln!(
        out,
        "  removed ({}):",
        listed_of(report.removed.len(), report.totals.removed_total)
    );
    for delta in &report.removed {
        let _ = writeln!(out, "{}", format_object_delta_line(delta));
    }

    let _ = writeln!(
        out,
        "  retained_changed ({}):",
        listed_of(
            report.retained_changed.len(),
            report.totals.retained_changed_total
        )
    );
    for delta in &report.retained_changed {
        let _ = writeln!(out, "{}", format_object_delta_line(delta));
    }

    let _ = writeln!(
        out,
        "  match quality: collision_rate={:.3}  false_match_risk={}  false_split_risk={}",
        report.match_quality.collision_rate,
        risk_label(report.match_quality.estimated_false_match_risk),
        risk_label(report.match_quality.estimated_false_split_risk),
    );
    let _ = write!(
        out,
        "    notes: \"{}\"",
        report.match_quality.notes.join("; ")
    );

    out.trim_end_matches('\n').to_string()
}

fn listed_of(shown: usize, total: u64) -> String {
    if total > shown as u64 {
        format!("{shown} of {total} shown")
    } else {
        shown.to_string()
    }
}

fn format_object_delta_line(delta: &ObjectDelta) -> String {
    let base = match delta.kind {
        ObjectDeltaKind::Added => format!(
            "    {:<32} {:+} bytes  count={}  dom={}",
            delta.class_name,
            delta.after_retained_bytes as i64,
            delta.after_count,
            dominator_chain_label(&delta.dominator_chain),
        ),
        ObjectDeltaKind::Removed => format!(
            "    {:<32} {:+} bytes  count={}  dom={}",
            delta.class_name,
            -(delta.before_retained_bytes as i64),
            delta.before_count,
            dominator_chain_label(&delta.dominator_chain),
        ),
        ObjectDeltaKind::RetainedChanged => format!(
            "    {:<32} {:+} bytes  count={}->{}  dom={}",
            delta.class_name,
            delta.after_retained_bytes as i64 - delta.before_retained_bytes as i64,
            delta.before_count,
            delta.after_count,
            dominator_chain_label(&delta.dominator_chain),
        ),
    };

    match delta.leak_severity {
        // M10-B leak-progression cross-reference: `--cross-reference-leaks`
        // only ever populates `leak_severity` on `added`/`retained_changed`
        // deltas (see `run_diff`'s object-mode path), so this suffix never
        // appears on a `removed` line in practice. Same bracketed
        // inline-annotation style as `[SYNTHETIC]` etc. in
        // `core::report::renderer`.
        Some(severity) => format!("{base}  [LEAK: {}]", leak_severity_label(severity)),
        None => base,
    }
}

fn leak_severity_label(severity: LeakSeverity) -> &'static str {
    match severity {
        LeakSeverity::Low => "LOW",
        LeakSeverity::Medium => "MEDIUM",
        LeakSeverity::High => "HIGH",
        LeakSeverity::Critical => "CRITICAL",
    }
}

fn format_signed_size(delta_bytes: i64) -> String {
    let sign = if delta_bytes < 0 { '-' } else { '+' };
    format!("{sign}{}", format_size(delta_bytes.unsigned_abs()))
}

fn format_signed_count(delta: i64) -> String {
    format!("{delta:+}")
}
