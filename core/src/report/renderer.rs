use crate::{
    analysis::{AnalysisMode, AnalyzeResponse, DuplicateClassGroup, ProvenanceKind},
    config::OutputFormat,
    errors::{CoreError, CoreResult},
    graph::GraphMetrics,
    hprof::{GcRootKind, OverviewSummary},
    plugin::PluginRegistry,
    report::cut_note,
};
use serde::{Deserialize, Serialize};
use serde_json::{to_string_pretty, Map, Value};
use std::borrow::Cow;
use std::fmt::Write as _;

const OVERVIEW_BANNER: &str = "Overview mode (streaming, no object graph)";
const OVERVIEW_LIMITATION_NOTE: &str =
    "Approximate shallow sizes only. Retained sizes, dominator tree, and leak suspects are not available.";
pub(crate) fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_toon_value(input: &str) -> String {
    input
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn provenance_label(kind: ProvenanceKind) -> &'static str {
    match kind {
        ProvenanceKind::Synthetic => "SYNTHETIC",
        ProvenanceKind::Partial => "PARTIAL",
        ProvenanceKind::Fallback => "FALLBACK",
        ProvenanceKind::Placeholder => "PLACEHOLDER",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportRequest {
    pub analysis: AnalyzeResponse,
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportArtifact {
    pub mime_type: String,
    pub contents: String,
}

/// Generate a textual artifact from the provided analysis output.
pub fn render_report(request: &ReportRequest) -> CoreResult<ReportArtifact> {
    if matches!(request.analysis.mode, AnalysisMode::Overview) {
        if let Some(overview) = &request.analysis.overview {
            return render_overview_report(overview, request.format.clone());
        }
    }

    let (contents, mime_type) = match &request.format {
        OutputFormat::Text => (render_text(&request.analysis), "text/plain".to_string()),
        OutputFormat::Toon => (
            render_toon(&request.analysis),
            "application/x-toon".to_string(),
        ),
        OutputFormat::Markdown => (
            render_markdown(&request.analysis),
            "text/markdown".to_string(),
        ),
        OutputFormat::Html => (render_html(&request.analysis), "text/html".to_string()),
        OutputFormat::Json => (
            render_json(&request.analysis)?,
            "application/json".to_string(),
        ),
        OutputFormat::Custom(name) => {
            // A registry-unaware caller asked for a plugin-provided format.
            // `render_report` has no way to satisfy this on its own -- see
            // `render_report_with_plugins` below, which is the
            // registry-aware entry point that actually dispatches
            // `OutputFormat::Custom`.
            return Err(CoreError::Unsupported(format!(
                "custom output format '{name}' requires a plugin registry; call render_report_with_plugins instead of render_report"
            )));
        }
    };

    Ok(ReportArtifact {
        mime_type,
        contents,
    })
}

/// Like [`render_report`], but also consults `registry` for
/// `OutputFormat::Custom(name)` requests: if a
/// [`crate::plugin::ReportFormatterPlugin`] is registered under that name,
/// its `render()` output is used; otherwise a `CoreError::Unsupported` is
/// returned naming the missing format. Every other `OutputFormat` variant
/// is delegated unchanged to `render_report`, so this wrapper is purely
/// additive -- existing callers that only ever construct the five built-in
/// formats see identical output whether they call `render_report` or this
/// function.
pub fn render_report_with_plugins(
    request: &ReportRequest,
    registry: &PluginRegistry,
) -> CoreResult<ReportArtifact> {
    if let OutputFormat::Custom(name) = &request.format {
        return match registry.find_formatter(name) {
            Some(formatter) => {
                let contents = formatter.render(&request.analysis)?;
                Ok(ReportArtifact {
                    mime_type: formatter.mime_type().to_string(),
                    contents,
                })
            }
            None => Err(CoreError::Unsupported(format!(
                "no formatter plugin registered for custom output format '{name}'"
            ))),
        };
    }

    render_report(request)
}

pub fn render_overview_report(
    summary: &OverviewSummary,
    format: OutputFormat,
) -> CoreResult<ReportArtifact> {
    let (contents, mime_type) = match &format {
        OutputFormat::Text => (render_overview_text(summary), "text/plain"),
        OutputFormat::Toon => (render_overview_toon(summary), "application/x-toon"),
        OutputFormat::Markdown => (render_overview_markdown(summary), "text/markdown"),
        OutputFormat::Html => (render_overview_html(summary), "text/html"),
        OutputFormat::Json => (render_overview_json(summary)?, "application/json"),
        OutputFormat::Custom(name) => {
            // Overview mode has no plugin-registry-aware counterpart today
            // (no `render_overview_report_with_plugins` exists) -- named
            // the same way `render_report`'s own `Custom` arm is, rather
            // than silently falling back to a built-in format.
            return Err(CoreError::Unsupported(format!(
                "custom output format '{name}' is not supported in overview mode"
            )));
        }
    };

    Ok(ReportArtifact {
        mime_type: mime_type.into(),
        contents,
    })
}

fn render_overview_json(summary: &OverviewSummary) -> CoreResult<String> {
    Ok(to_string_pretty(summary)?)
}

fn render_overview_text(summary: &OverviewSummary) -> String {
    let mut body = String::new();
    let _ = writeln!(body, "{OVERVIEW_BANNER}");
    let _ = writeln!(body, "{}", "=".repeat(OVERVIEW_BANNER.len()));
    let _ = writeln!(body, "Heap: {}", summary.heap_path);
    let _ = writeln!(
        body,
        "Bytes processed: {}",
        format_byte_count(summary.total_bytes_processed)
    );
    let _ = writeln!(body, "HPROF records: {}", summary.total_record_count);
    let _ = writeln!(body, "{OVERVIEW_LIMITATION_NOTE}");
    let _ = writeln!(body, "Retained sizes: not available in overview mode");
    let _ = writeln!(body, "Leak suspects: not available in overview mode");
    let _ = writeln!(body, "Dominator tree: not available in overview mode");

    body.push_str(
        "\nTop Classes by Approximate Shallow Bytes\n---------------------------------------\n",
    );
    if summary.class_stats.entries.is_empty() {
        body.push_str("No class aggregates captured.\n");
    } else {
        for entry in &summary.class_stats.entries {
            let _ = writeln!(
                body,
                "- {}: {} instances, {} approx shallow",
                entry.class_name,
                entry.instance_count,
                format_byte_count(entry.approx_shallow_bytes)
            );
        }
    }

    body.push_str(
        "\nLargest Single Instances (approximate shallow size, not retained)\n---------------------------------------------------------------\n",
    );
    if summary.top_instances.is_empty() {
        body.push_str("No instance-level samples captured.\n");
    } else {
        for instance in &summary.top_instances {
            let _ = writeln!(
                body,
                "- {} {}: {}",
                format_object_id(instance.object_id),
                instance.class_name,
                format_byte_count(instance.approx_retained_bytes)
            );
        }
    }

    body.push_str("\nGC Root Counts\n--------------\n");
    for (label, count) in ordered_gc_root_counts(summary) {
        let _ = writeln!(body, "- {label}: {count}");
    }

    body.push_str("\nThread Frame Sample (capped)\n---------------------------\n");
    if summary.thread_frames.is_empty() {
        body.push_str("No thread frames captured.\n");
    } else {
        for frame in &summary.thread_frames {
            let _ = writeln!(body, "- {}", format_thread_frame(frame));
        }
    }

    body.push_str("\nTruncation Flags\n----------------\n");
    let _ = writeln!(body, "- truncated: {}", yes_no(summary.truncated));
    let _ = writeln!(
        body,
        "- class table cap: {}",
        summary.options.max_class_table_size
    );
    let _ = writeln!(
        body,
        "- thread frame cap: {}",
        summary.options.max_thread_frames
    );

    body
}

fn render_overview_markdown(summary: &OverviewSummary) -> String {
    let mut doc = String::new();
    doc.push_str("# Overview mode (streaming, no object graph)\n\n");
    doc.push_str(&format!("- **Heap:** {}\n", summary.heap_path));
    doc.push_str(&format!(
        "- **Bytes processed:** {}\n",
        format_byte_count(summary.total_bytes_processed)
    ));
    doc.push_str(&format!(
        "- **HPROF records:** {}\n",
        summary.total_record_count
    ));
    doc.push_str(&format!("- **Note:** {OVERVIEW_LIMITATION_NOTE}\n"));
    doc.push_str("- **Retained sizes:** not available in overview mode\n");
    doc.push_str("- **Leak suspects:** not available in overview mode\n");
    doc.push_str("- **Dominator tree:** not available in overview mode\n");

    doc.push_str("\n## Top Classes by Approximate Shallow Bytes\n\n");
    if summary.class_stats.entries.is_empty() {
        doc.push_str("_No class aggregates captured._\n");
    } else {
        for entry in &summary.class_stats.entries {
            doc.push_str(&format!(
                "- `{}`: {} instances, {} approx shallow\n",
                entry.class_name,
                entry.instance_count,
                format_byte_count(entry.approx_shallow_bytes)
            ));
        }
    }

    doc.push_str("\n## Largest Single Instances (approximate shallow size, not retained)\n\n");
    if summary.top_instances.is_empty() {
        doc.push_str("_No instance-level samples captured._\n");
    } else {
        for instance in &summary.top_instances {
            doc.push_str(&format!(
                "- `{}` `{}`: {}\n",
                format_object_id(instance.object_id),
                instance.class_name,
                format_byte_count(instance.approx_retained_bytes)
            ));
        }
    }

    doc.push_str("\n## GC Root Counts\n\n");
    for (label, count) in ordered_gc_root_counts(summary) {
        doc.push_str(&format!("- **{label}:** {count}\n"));
    }

    doc.push_str("\n## Thread Frame Sample (capped)\n\n");
    if summary.thread_frames.is_empty() {
        doc.push_str("_No thread frames captured._\n");
    } else {
        for frame in &summary.thread_frames {
            doc.push_str(&format!("- `{}`\n", format_thread_frame(frame)));
        }
    }

    doc.push_str("\n## Truncation Flags\n\n");
    doc.push_str(&format!("- **truncated:** {}\n", yes_no(summary.truncated)));
    doc.push_str(&format!(
        "- **class table cap:** {}\n",
        summary.options.max_class_table_size
    ));
    doc.push_str(&format!(
        "- **thread frame cap:** {}\n",
        summary.options.max_thread_frames
    ));

    doc
}

fn render_overview_toon(summary: &OverviewSummary) -> String {
    let mut doc = String::new();
    doc.push_str("TOON v1\n");
    doc.push_str("section overview\n");
    push_kv(&mut doc, 2, "mode", "overview");
    push_kv(&mut doc, 2, "note", OVERVIEW_LIMITATION_NOTE);
    push_kv(&mut doc, 2, "heap", &summary.heap_path);
    push_kv(
        &mut doc,
        2,
        "bytes_processed",
        summary.total_bytes_processed,
    );
    push_kv(&mut doc, 2, "record_count", summary.total_record_count);
    push_kv(&mut doc, 2, "retained_sizes", "not_available");
    push_kv(&mut doc, 2, "leak_suspects", "not_available");
    push_kv(&mut doc, 2, "dominator_tree", "not_available");
    push_kv(&mut doc, 2, "truncated", yes_no(summary.truncated));

    doc.push_str("section top_classes\n");
    if summary.class_stats.entries.is_empty() {
        push_kv(&mut doc, 2, "status", "empty");
    } else {
        for (idx, entry) in summary.class_stats.entries.iter().enumerate() {
            doc.push_str(&format!("  class#{idx}\n"));
            push_kv(&mut doc, 4, "class_name", &entry.class_name);
            push_kv(&mut doc, 4, "instance_count", entry.instance_count);
            push_kv(
                &mut doc,
                4,
                "approx_shallow_bytes",
                entry.approx_shallow_bytes,
            );
        }
    }

    doc.push_str("section top_instances\n");
    if summary.top_instances.is_empty() {
        push_kv(&mut doc, 2, "status", "empty");
    } else {
        for (idx, instance) in summary.top_instances.iter().enumerate() {
            doc.push_str(&format!("  instance#{idx}\n"));
            push_kv(
                &mut doc,
                4,
                "object_id",
                format_object_id(instance.object_id),
            );
            push_kv(&mut doc, 4, "class_name", &instance.class_name);
            push_kv(
                &mut doc,
                4,
                "approx_shallow_bytes",
                instance.approx_retained_bytes,
            );
        }
    }

    doc.push_str("section gc_roots\n");
    for (label, count) in ordered_gc_root_counts(summary) {
        push_kv(&mut doc, 2, label, count);
    }

    doc.push_str("section thread_frames\n");
    if summary.thread_frames.is_empty() {
        push_kv(&mut doc, 2, "status", "empty");
    } else {
        for (idx, frame) in summary.thread_frames.iter().enumerate() {
            doc.push_str(&format!("  frame#{idx}\n"));
            push_kv(&mut doc, 4, "thread_serial", frame.thread_serial);
            push_kv(&mut doc, 4, "frame", format_thread_frame(frame));
        }
    }

    doc
}

fn render_overview_html(summary: &OverviewSummary) -> String {
    let top_classes = if summary.class_stats.entries.is_empty() {
        String::from("<p>No class aggregates captured.</p>")
    } else {
        let items: String = summary
            .class_stats
            .entries
            .iter()
            .map(|entry| {
                format!(
                    "<li><strong>{}</strong>: {} instances, {} approx shallow</li>",
                    escape_html(&entry.class_name),
                    entry.instance_count,
                    format_byte_count(entry.approx_shallow_bytes)
                )
            })
            .collect();
        format!("<ul>{items}</ul>")
    };

    let top_instances = if summary.top_instances.is_empty() {
        String::from("<p>No instance-level samples captured.</p>")
    } else {
        let items: String = summary
            .top_instances
            .iter()
            .map(|instance| {
                format!(
                    "<li><strong>{}</strong> {}: {}</li>",
                    escape_html(&format_object_id(instance.object_id)),
                    escape_html(&instance.class_name),
                    format_byte_count(instance.approx_retained_bytes)
                )
            })
            .collect();
        format!("<ul>{items}</ul>")
    };

    let gc_roots: String = ordered_gc_root_counts(summary)
        .into_iter()
        .map(|(label, count)| format!("<li><strong>{}</strong>: {count}</li>", escape_html(label)))
        .collect();

    let thread_frames = if summary.thread_frames.is_empty() {
        String::from("<p>No thread frames captured.</p>")
    } else {
        let items: String = summary
            .thread_frames
            .iter()
            .map(|frame| format!("<li>{}</li>", escape_html(&format_thread_frame(frame))))
            .collect();
        format!("<ul>{items}</ul>")
    };

    format!(
        r#"<section>
  <h1>{banner}</h1>
  <p><strong>Heap:</strong> {heap}</p>
  <p><strong>Bytes processed:</strong> {bytes}</p>
  <p><strong>HPROF records:</strong> {records}</p>
  <p><strong>Note:</strong> {note}</p>
  <ul>
    <li><strong>Retained sizes:</strong> not available in overview mode</li>
    <li><strong>Leak suspects:</strong> not available in overview mode</li>
    <li><strong>Dominator tree:</strong> not available in overview mode</li>
  </ul>
  <section>
    <h2>Top Classes by Approximate Shallow Bytes</h2>
    {top_classes}
  </section>
  <section>
    <h2>Largest Single Instances (approximate shallow size, not retained)</h2>
    {top_instances}
  </section>
  <section>
    <h2>GC Root Counts</h2>
    <ul>{gc_roots}</ul>
  </section>
  <section>
    <h2>Thread Frame Sample (capped)</h2>
    {thread_frames}
  </section>
  <section>
    <h2>Truncation Flags</h2>
    <ul>
      <li><strong>truncated:</strong> {truncated}</li>
      <li><strong>class table cap:</strong> {class_cap}</li>
      <li><strong>thread frame cap:</strong> {thread_cap}</li>
    </ul>
  </section>
</section>"#,
        banner = escape_html(OVERVIEW_BANNER),
        heap = escape_html(&summary.heap_path),
        bytes = format_byte_count(summary.total_bytes_processed),
        records = summary.total_record_count,
        note = escape_html(OVERVIEW_LIMITATION_NOTE),
        top_classes = top_classes,
        top_instances = top_instances,
        gc_roots = gc_roots,
        thread_frames = thread_frames,
        truncated = yes_no(summary.truncated),
        class_cap = summary.options.max_class_table_size,
        thread_cap = summary.options.max_thread_frames,
    )
}

pub(crate) fn format_byte_count(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;

    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }

    if unit == 0 {
        format!("{bytes} {}", UNITS[unit])
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

fn ordered_gc_root_counts(summary: &OverviewSummary) -> Vec<(&'static str, u64)> {
    [
        GcRootKind::JniGlobal,
        GcRootKind::JniLocal,
        GcRootKind::JavaFrame,
        GcRootKind::NativeStack,
        GcRootKind::StickyClass,
        GcRootKind::ThreadBlock,
        GcRootKind::MonitorUsed,
        GcRootKind::ThreadObject,
        GcRootKind::Unknown,
    ]
    .into_iter()
    .map(|kind| {
        (
            gc_root_kind_label(kind),
            summary.gc_root_counts.get(&kind).copied().unwrap_or(0),
        )
    })
    .collect()
}

fn gc_root_kind_label(kind: GcRootKind) -> &'static str {
    match kind {
        GcRootKind::JniGlobal => "jni_global",
        GcRootKind::JniLocal => "jni_local",
        GcRootKind::JavaFrame => "java_frame",
        GcRootKind::NativeStack => "native_stack",
        GcRootKind::StickyClass => "sticky_class",
        GcRootKind::ThreadBlock => "thread_block",
        GcRootKind::MonitorUsed => "monitor_used",
        GcRootKind::ThreadObject => "thread_object",
        GcRootKind::Unknown => "unknown",
        GcRootKind::Unreachable => "unreachable",
    }
}

fn format_object_id(object_id: u64) -> String {
    format!("0x{object_id:016X}")
}

fn format_thread_frame(frame: &crate::hprof::OverviewThreadFrame) -> String {
    let source = if frame.source_file.is_empty() {
        String::from("Unknown Source")
    } else if frame.line_number > 0 {
        format!("{}:{}", frame.source_file, frame.line_number)
    } else {
        frame.source_file.clone()
    };

    format!(
        "thread#{} {}.{}({})",
        frame.thread_serial, frame.class_name, frame.method_name, source
    )
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

fn render_json(analysis: &AnalyzeResponse) -> CoreResult<String> {
    Ok(to_string_pretty(analysis)?)
}

fn object_count(count: usize) -> String {
    format!("{count} object{}", if count == 1 { "" } else { "s" })
}

fn render_toon(analysis: &AnalyzeResponse) -> String {
    let mut doc = String::new();
    doc.push_str("TOON v1\n");

    doc.push_str("section summary\n");
    push_kv(&mut doc, 2, "heap", &analysis.summary.heap_path);
    push_kv(
        &mut doc,
        2,
        "objects",
        analysis.summary.object_count_label(),
    );
    let bytes = analysis.summary.total_size_bytes;
    push_kv(
        &mut doc,
        2,
        "bytes",
        bytes.map_or_else(|| "not available".into(), |n| n.to_string()),
    );
    push_kv(
        &mut doc,
        2,
        "size_gb",
        bytes.map_or_else(|| "not available".into(), |n| super::in_unit(n, 1 << 30)),
    );
    push_kv(&mut doc, 2, "graph_nodes", analysis.graph.node_count);
    push_kv(&mut doc, 2, "leak_count", analysis.leaks.len());

    doc.push_str("section leaks\n");
    if let Some(total) = leaks_cut_from(analysis) {
        push_kv(&mut doc, 2, "total", total);
    }
    if analysis.leaks.is_empty() {
        let status = match analysis.require_leak_suspects() {
            Ok(()) => "empty",
            Err(_) => "not_available",
        };
        push_kv(&mut doc, 2, "status", status);
    } else {
        for (idx, leak) in analysis.leaks.iter().enumerate() {
            let header = format!("  leak#{idx}");
            doc.push_str(&header);
            doc.push('\n');
            push_kv(&mut doc, 4, "id", &leak.id);
            push_kv(&mut doc, 4, "class", &leak.class_name);
            push_kv(&mut doc, 4, "kind", format!("{:?}", leak.leak_kind));
            push_kv(&mut doc, 4, "severity", format!("{:?}", leak.severity));
            push_kv(&mut doc, 4, "retained_bytes", leak.retained_size_bytes);
            push_kv(
                &mut doc,
                4,
                "retained_mb",
                super::in_unit(leak.retained_size_bytes, 1 << 20),
            );
            if let Some(shallow_size) = leak.shallow_size_bytes {
                push_kv(&mut doc, 4, "shallow_bytes", shallow_size);
                push_kv(
                    &mut doc,
                    4,
                    "shallow_mb",
                    super::in_unit(shallow_size, 1 << 20),
                );
            }
            if let Some(score) = leak.suspect_score {
                push_kv(&mut doc, 4, "suspect_score", format!("{score:.2}"));
            }
            if let Some(object_id) = leak.object_id {
                push_kv(&mut doc, 4, "object_id", object_id);
            }
            push_kv(
                &mut doc,
                4,
                "retained_objects",
                leak.retained_objects_text(),
            );
            push_kv(&mut doc, 4, "description", &leak.description);
            for (pidx, marker) in leak.provenance.iter().enumerate() {
                let detail = marker.detail.as_deref().unwrap_or("");
                push_kv(
                    &mut doc,
                    4,
                    &format!("provenance#{pidx}"),
                    format!("{}: {}", provenance_label(marker.kind), detail),
                );
            }
        }
    }

    if let Some(histogram) = &analysis.histogram {
        doc.push_str("section histogram\n");
        push_kv(&mut doc, 2, "group_by", format!("{:?}", histogram.group_by));
        push_kv(&mut doc, 2, "total_instances", histogram.total_instances);
        push_kv(
            &mut doc,
            2,
            "total_shallow_size",
            histogram.total_shallow_size,
        );
        push_kv(&mut doc, 2, "total_entries", histogram.entries.len());
        for (idx, entry) in histogram.entries.iter().take(LISTED).enumerate() {
            doc.push_str(&format!("  entry#{idx}\n"));
            push_kv(&mut doc, 4, "key", &entry.key);
            push_kv(&mut doc, 4, "instance_count", entry.instance_count);
            push_kv(&mut doc, 4, "shallow_size", entry.shallow_size);
            push_kv(&mut doc, 4, "retained_size", entry.retained_size);
        }
    }

    if let Some(unreachable) = &analysis.unreachable {
        doc.push_str("section unreachable\n");
        push_kv(&mut doc, 2, "total_count", unreachable.total_count);
        push_kv(
            &mut doc,
            2,
            "total_shallow_size",
            unreachable.total_shallow_size,
        );
        push_kv(&mut doc, 2, "total_classes", unreachable.by_class.len());
        for (idx, entry) in unreachable.by_class.iter().take(LISTED).enumerate() {
            doc.push_str(&format!("  class#{idx}\n"));
            push_kv(&mut doc, 4, "class_name", &entry.class_name);
            push_kv(&mut doc, 4, "count", entry.count);
            push_kv(&mut doc, 4, "shallow_size", entry.shallow_size);
        }
    }

    if let Some(classloaders) = &analysis.classloader_report {
        doc.push_str("section classloaders\n");
        push_kv(&mut doc, 2, "total_loaders", classloaders.loaders.len());
        for (idx, loader) in classloaders.loaders.iter().enumerate() {
            doc.push_str(&format!("  loader#{idx}\n"));
            push_kv(&mut doc, 4, "object_id", loader.object_id);
            push_kv(&mut doc, 4, "class_name", &loader.class_name);
            push_kv(&mut doc, 4, "loaded_class_count", loader.loaded_class_count);
            push_kv(&mut doc, 4, "instance_count", loader.instance_count);
            push_kv(
                &mut doc,
                4,
                "total_shallow_bytes",
                loader.total_shallow_bytes,
            );
            if let Some(retained_bytes) = loader.retained_bytes {
                push_kv(&mut doc, 4, "retained_bytes", retained_bytes);
            }
            if let Some(parent_loader) = loader.parent_loader {
                push_kv(&mut doc, 4, "parent_loader", parent_loader);
            }
        }

        if let Some(note) = classloaders.same_loader_note() {
            push_kv(&mut doc, 2, "same_loader_duplicates", note);
        }

        if !classloaders.duplicate_classes.is_empty() {
            doc.push_str("section duplicate_classes\n");
            for (idx, group) in classloaders.duplicate_classes.iter().enumerate() {
                doc.push_str(&format!("  class#{idx}\n"));
                push_kv(&mut doc, 4, "class_name", &group.class_name);
                push_kv(&mut doc, 4, "loader_count", group.loader_count);
                push_kv(&mut doc, 4, "loader_object_ids", loader_ids(group));
            }
        }

        if !classloaders.potential_leaks.is_empty() {
            doc.push_str("section classloader_leaks\n");
            for (idx, leak) in classloaders.potential_leaks.iter().enumerate() {
                doc.push_str(&format!("  leak#{idx}\n"));
                push_kv(&mut doc, 4, "object_id", leak.object_id);
                push_kv(&mut doc, 4, "class_name", &leak.class_name);
                push_kv(&mut doc, 4, "retained_bytes", leak.retained_bytes);
                push_kv(&mut doc, 4, "loaded_class_count", leak.loaded_class_count);
                push_kv(&mut doc, 4, "reason", &leak.reason);
            }
        }
    }

    if let Some(referrers) = &analysis.referrer_report {
        doc.push_str("section referrers\n");
        push_kv(
            &mut doc,
            2,
            "total_objects_considered",
            referrers.total_objects_considered,
        );
        for (idx, entry) in referrers.entries.iter().enumerate() {
            doc.push_str(&format!("  entry#{idx}\n"));
            push_kv(&mut doc, 4, "object_id", &entry.object_id);
            push_kv(&mut doc, 4, "class_name", &entry.class_name);
            push_kv(&mut doc, 4, "referrer_count", entry.referrer_count);
            if let Some(retained_size) = entry.retained_size {
                push_kv(&mut doc, 4, "retained_size", retained_size);
            }
            let top_classes = entry
                .top_referrer_classes
                .iter()
                .map(|(class_name, count)| format!("{}({count})", escape_controls(class_name)))
                .collect::<Vec<_>>()
                .join(", ");
            push_kv(&mut doc, 4, "top_referrer_classes", top_classes);
        }
    }

    doc.push_str("section dominators\n");
    if analysis.graph.dominators.is_empty() {
        push_kv(&mut doc, 2, "status", "empty");
    } else {
        if let Some(total) = analysis.graph.dominator_root_count {
            push_kv(&mut doc, 2, "total_top_level_objects", total);
        }
        for (idx, dom) in analysis.graph.dominators.iter().enumerate() {
            doc.push_str(&format!("  dominator#{idx}\n"));
            let parent = dom.immediate_dominator.as_deref().unwrap_or("<heap-root>");
            push_kv(&mut doc, 4, "name", &dom.name);
            push_kv(&mut doc, 4, "parent", parent);
            push_kv(&mut doc, 4, "immediately_dominates", dom.dominates);
        }
    }

    doc.push_str("section ai\n");
    if let Some(ai) = &analysis.ai {
        push_kv(&mut doc, 2, "source", ai.source_label());
        push_kv(&mut doc, 2, "summary", &ai.summary);
        if ai.recommendations.is_empty() {
            push_kv(&mut doc, 2, "recommendations", "none");
        } else {
            for (idx, rec) in ai.recommendations.iter().enumerate() {
                doc.push_str(&format!("  rec#{idx}\n"));
                push_kv(&mut doc, 4, "text", rec);
            }
        }
    } else {
        push_kv(&mut doc, 2, "status", "disabled");
    }

    if !analysis.provenance.is_empty() {
        doc.push_str("section provenance\n");
        for (idx, marker) in analysis.provenance.iter().enumerate() {
            doc.push_str(&format!("  marker#{idx}\n"));
            push_kv(&mut doc, 4, "kind", provenance_label(marker.kind));
            if let Some(detail) = &marker.detail {
                push_kv(&mut doc, 4, "detail", detail);
            }
        }
    }

    doc.push_str(&render_extra_reports(analysis, &OutputFormat::Toon));

    doc
}

/// The number of matching objects, if the leak list leaves some out.
fn leaks_cut_from(analysis: &AnalyzeResponse) -> Option<u64> {
    let total = analysis.leaks.first()?.suspects_total?;
    (total > analysis.leaks.len() as u64).then_some(total)
}

fn leak_note(analysis: &AnalyzeResponse) -> Option<String> {
    cut_note(
        analysis.leaks.len(),
        leaks_cut_from(analysis)?,
        "objects that match the leak filters",
    )
}

fn dominators_note(graph: &GraphMetrics) -> Option<String> {
    cut_note(
        graph.dominators.len(),
        graph.dominator_root_count? as u64,
        "top-level objects",
    )
}

/// Rows of a histogram or unreachable list in a written report.
const LISTED: usize = 10;

fn push_kv<T: std::fmt::Display>(buf: &mut String, indent: usize, key: &str, value: T) {
    for _ in 0..indent {
        buf.push(' ');
    }
    let raw = value.to_string();
    let _ = writeln!(buf, "{}={}", key, escape_toon_value(&raw));
}

/// The reports that only some flags ask for, written from their serialized
/// form so that no format drops a field. `Text` gives the Markdown layout; the
/// CLI adds it to text reports written to a file.
pub fn render_extra_reports(analysis: &AnalyzeResponse, format: &OutputFormat) -> String {
    let reports = [
        ("thread_report", "Threads", json(&analysis.thread_report)),
        ("string_report", "Strings", json(&analysis.string_report)),
        (
            "collection_report",
            "Collections",
            json(&analysis.collection_report),
        ),
        (
            "array_report",
            "Duplicate Arrays",
            json(&analysis.array_report),
        ),
        (
            "top_instances",
            "Top Instances",
            json(&analysis.top_instances),
        ),
    ];
    let mut doc = String::new();
    for (key, title, report) in reports {
        let Some(Value::Object(fields)) = report else {
            continue;
        };
        match format {
            OutputFormat::Toon => {
                doc.push_str(&format!("section {key}\n"));
                toon_fields(&mut doc, 2, &fields);
            }
            OutputFormat::Html => {
                doc.push_str(&format!("<section><h2>{title}</h2>"));
                html_fields(&mut doc, &fields);
                doc.push_str("</section>");
            }
            _ => {
                doc.push_str(&format!("\n## {title}\n\n"));
                markdown_fields(&mut doc, &fields);
            }
        }
    }
    doc
}

fn loader_ids(group: &DuplicateClassGroup) -> String {
    let ids: Vec<String> = group
        .loader_object_ids
        .iter()
        .map(|id| format!("{id:#x}"))
        .collect();
    ids.join(", ")
}

fn json<T: serde::Serialize>(report: &Option<T>) -> Option<Value> {
    report
        .as_ref()
        .and_then(|report| serde_json::to_value(report).ok())
}

fn cell(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "not available".into(),
        other => other.to_string(),
    }
}

type Table<'a> = (Vec<&'a String>, Vec<&'a Map<String, Value>>);

/// The rows of a list of records, with every column that any row has.
fn table(value: &Value) -> Option<Table<'_>> {
    let rows: Vec<_> = value
        .as_array()?
        .iter()
        .map(Value::as_object)
        .collect::<Option<_>>()?;
    let mut columns: Vec<&String> = Vec::new();
    for key in rows.iter().flat_map(|row| row.keys()) {
        if !columns.contains(&key) {
            columns.push(key);
        }
    }
    (!rows.is_empty()).then_some((columns, rows))
}

fn toon_fields(doc: &mut String, indent: usize, fields: &Map<String, Value>) {
    for (key, value) in fields {
        match table(value) {
            Some((_, rows)) => {
                for (idx, row) in rows.iter().enumerate() {
                    doc.push_str(&format!("{:indent$}{key}#{idx}\n", ""));
                    toon_fields(doc, indent + 2, row);
                }
            }
            None => push_kv(doc, indent, key, cell(value)),
        }
    }
}

/// The thread report's count is what the thread dominates; only its JSON name
/// says otherwise.
fn heading(key: &str) -> &str {
    match key {
        "thread_local_count" => "Dominated Objects",
        other => other,
    }
}

fn markdown_fields(doc: &mut String, fields: &Map<String, Value>) {
    let escape = |value: &Value| escape_controls(&cell(value)).replace('|', "\\|");
    for (key, value) in fields.iter().filter(|(_, value)| table(value).is_none()) {
        doc.push_str(&format!("- {}: {}\n", heading(key), escape(value)));
    }
    for (key, (columns, rows)) in fields
        .iter()
        .filter_map(|(key, value)| Some((key, table(value)?)))
    {
        doc.push_str(&format!("\n### {key}\n\n|"));
        for column in &columns {
            doc.push_str(&format!(" {} |", heading(column)));
        }
        doc.push_str(&format!("\n|{}\n", "---|".repeat(columns.len())));
        for row in rows {
            doc.push('|');
            for column in &columns {
                let value = row.get(*column).unwrap_or(&Value::Null);
                doc.push_str(&format!(" {} |", escape(value)));
            }
            doc.push('\n');
        }
    }
}

fn html_fields(doc: &mut String, fields: &Map<String, Value>) {
    doc.push_str("<ul>");
    for (key, value) in fields.iter().filter(|(_, value)| table(value).is_none()) {
        doc.push_str(&format!("<li>{key}: {}</li>", escape_html(&cell(value))));
    }
    doc.push_str("</ul>");
    for (key, (columns, rows)) in fields
        .iter()
        .filter_map(|(key, value)| Some((key, table(value)?)))
    {
        doc.push_str(&format!("<h3>{key}</h3><table><tr>"));
        for column in &columns {
            doc.push_str(&format!("<th>{}</th>", heading(column)));
        }
        doc.push_str("</tr>");
        for row in rows {
            doc.push_str("<tr>");
            for column in &columns {
                let value = row.get(*column).unwrap_or(&Value::Null);
                doc.push_str(&format!("<td>{}</td>", escape_html(&cell(value))));
            }
            doc.push_str("</tr>");
        }
        doc.push_str("</table>");
    }
}

/// `text` with its control characters written as `\n`, `\t`, `\r` or `\u0000`, so
/// that one value stays one row.
pub fn escape_controls(text: &str) -> Cow<'_, str> {
    if !text.chars().any(char::is_control) {
        return Cow::Borrowed(text);
    }
    let mut escaped = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        match c {
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            c if c.is_control() => escaped.push_str(&format!("\\u{:04x}", c as u32)),
            c => escaped.push(c),
        }
    }
    Cow::Owned(escaped)
}

/// The text report for a terminal that goes on to show the histogram, the class
/// loaders and the referrers as tables: those sections are left out here.
pub fn render_text_before_tables(analysis: &AnalyzeResponse) -> String {
    text_report(analysis, true)
}

fn render_text(analysis: &AnalyzeResponse) -> String {
    text_report(analysis, false)
}

fn text_report(analysis: &AnalyzeResponse, tables_follow: bool) -> String {
    let mut body = format!(
        "Mnemosyne Analysis\n=====================\nHeap: {}\nTotal Objects: {}\nUsed Heap: {}\nDetected Leaks: {}\nGraph Nodes: {}\n",
        analysis.summary.heap_path,
        analysis.summary.object_count_label(),
        analysis.summary.used_heap_label(),
        analysis
            .require_leak_suspects()
            .map_or_else(|_| "not available".into(), |()| analysis.leaks.len().to_string()),
        analysis.graph.node_count
    );

    if !analysis.leaks.is_empty() {
        body.push_str("\nLeak Details\n------------\n");
        if let Some(note) = leak_note(analysis) {
            body.push_str(&format!("{note}\n"));
        }
        for leak in &analysis.leaks {
            body.push_str(&format!(
                "[{}] {} ({:?}) → ~{}, {} retained objects\n  {}\n",
                leak.id,
                escape_controls(&leak.class_name),
                leak.severity,
                crate::report::format_size(leak.retained_size_bytes),
                leak.retained_objects_text(),
                escape_controls(&leak.description)
            ));
            for marker in &leak.provenance {
                let detail = marker.detail.as_deref().unwrap_or("");
                body.push_str(&format!(
                    "    [{}] {}\n",
                    provenance_label(marker.kind),
                    detail
                ));
            }
        }
    }

    if !analysis.graph.dominators.is_empty() {
        body.push_str("\nDominators\n----------\n");
        if let Some(note) = dominators_note(&analysis.graph) {
            body.push_str(&format!("{note}\n"));
        }
        for dom in &analysis.graph.dominators {
            let parent = dom.immediate_dominator.as_deref().unwrap_or("<heap-root>");
            body.push_str(&format!(
                "{} dominated by {} (immediately dominates {})\n",
                escape_controls(&dom.name),
                escape_controls(parent),
                object_count(dom.dominates)
            ));
        }
    }

    if let Some(histogram) = analysis.histogram.as_ref().filter(|_| !tables_follow) {
        body.push_str("\nHistogram\n---------\n");
        body.push_str(&format!("Grouped by {:?}\n", histogram.group_by));
        if let Some(note) = cut_note(
            histogram.entries.len().min(LISTED),
            histogram.entries.len() as u64,
            "groups",
        ) {
            body.push_str(&format!("{note}\n"));
        }
        for entry in histogram.entries.iter().take(LISTED) {
            body.push_str(&format!(
                "{}: {} instances, shallow {} bytes, retained {} bytes\n",
                escape_controls(&entry.key),
                entry.instance_count,
                entry.shallow_size,
                entry.retained_size
            ));
        }
    }

    if let Some(unreachable) = &analysis.unreachable {
        body.push_str("\nUnreachable Objects\n-------------------\n");
        body.push_str(&format!(
            "Total unreachable: {} objects / {} bytes\n",
            unreachable.total_count, unreachable.total_shallow_size
        ));
        if let Some(note) = cut_note(
            unreachable.by_class.len().min(LISTED),
            unreachable.by_class.len() as u64,
            "classes",
        ) {
            body.push_str(&format!("{note}\n"));
        }
        for entry in unreachable.by_class.iter().take(LISTED) {
            body.push_str(&format!(
                "{}: {} objects, {} bytes\n",
                escape_controls(&entry.class_name),
                entry.count,
                entry.shallow_size
            ));
        }
    }

    if let Some(classloaders) = analysis
        .classloader_report
        .as_ref()
        .filter(|_| !tables_follow)
    {
        body.push_str("\nClassLoader Report\n------------------\n");
        for loader in &classloaders.loaders {
            body.push_str(&format!(
                "{} [{} classes, {} instances, {} shallow bytes",
                escape_controls(&loader.class_name),
                loader.loaded_class_count,
                loader.instance_count,
                loader.total_shallow_bytes
            ));
            if let Some(retained_bytes) = loader.retained_bytes {
                body.push_str(&format!(", {retained_bytes} retained bytes"));
            }
            body.push_str("]\n");
            if let Some(parent_loader) = loader.parent_loader {
                body.push_str(&format!("  Parent loader: {parent_loader}\n"));
            }
        }

        if !classloaders.duplicate_classes.is_empty() {
            body.push_str("\nDuplicate Classes\n-----------------\n");
            for group in &classloaders.duplicate_classes {
                body.push_str(&format!(
                    "{} [{} loaders: {}]\n",
                    escape_controls(&group.class_name),
                    group.loader_count,
                    loader_ids(group)
                ));
            }
        }

        if let Some(note) = classloaders.same_loader_note() {
            body.push_str(&format!("\n{note}\n"));
        }

        if !classloaders.potential_leaks.is_empty() {
            body.push_str("\nPotential ClassLoader Leaks\n---------------------------\n");
            for leak in &classloaders.potential_leaks {
                body.push_str(&format!(
                    "{} [{}]: {}\n",
                    escape_controls(&leak.class_name),
                    leak.object_id,
                    leak.reason
                ));
            }
        }
    }

    if let Some(referrers) = analysis.referrer_report.as_ref().filter(|_| !tables_follow) {
        body.push_str("\nTop referenced objects (by incoming reference count)\n-----------------------------------------------------\n");
        body.push_str(&format!(
            "Objects considered: {}\n",
            referrers.total_objects_considered
        ));
        for entry in &referrers.entries {
            let retained = entry
                .retained_size
                .map(|bytes| bytes.to_string())
                .unwrap_or_else(|| "n/a".into());
            let top_classes: String = entry
                .top_referrer_classes
                .iter()
                .map(|(class_name, count)| format!("{}({count})", escape_controls(class_name)))
                .collect::<Vec<_>>()
                .join(", ");
            body.push_str(&format!(
                "{} {} referrers={} retained={}B top=[{}]\n",
                entry.object_id,
                escape_controls(&entry.class_name),
                entry.referrer_count,
                retained,
                top_classes
            ));
        }
    }

    if let Some(ai) = &analysis.ai {
        body.push_str("\nAI Insights\n-----------\n");
        body.push_str(&format!("Source: {}\n{}\n", ai.source_label(), ai.summary));
        for rec in &ai.recommendations {
            body.push_str(&format!("- {rec}\n"));
        }
    }

    if !analysis.provenance.is_empty() {
        body.push_str("\nProvenance\n----------\n");
        for marker in &analysis.provenance {
            let detail = marker.detail.as_deref().unwrap_or("");
            body.push_str(&format!("[{}] {}\n", provenance_label(marker.kind), detail));
        }
    }

    body
}

fn render_markdown(analysis: &AnalyzeResponse) -> String {
    let mut doc = String::new();
    doc.push_str("# Mnemosyne Analysis\n\n");
    doc.push_str(&format!("- **Heap:** {}\n", analysis.summary.heap_path));
    doc.push_str(&format!(
        "- **Total Objects:** {}\n",
        analysis.summary.object_count_label()
    ));
    doc.push_str(&format!(
        "- **Used Heap:** {}\n",
        analysis.summary.used_heap_label()
    ));
    doc.push_str(&format!(
        "- **Graph Nodes:** {}\n\n",
        analysis.graph.node_count
    ));

    doc.push_str("## Detected Leaks\n\n");
    if analysis.leaks.is_empty() {
        doc.push_str(match analysis.require_leak_suspects() {
            Ok(()) => "_No leaks detected during this run._\n",
            Err(_) => "_Leak suspects are not available for this dump._\n",
        });
    } else {
        if let Some(note) = leak_note(analysis) {
            doc.push_str(&format!("_{note}_\n"));
        }
        for leak in &analysis.leaks {
            doc.push_str(&format!(
                "- [`{}`] `{}` ({:?}): ~{}, {} retained objects — {}\n",
                leak.id,
                escape_controls(&leak.class_name),
                leak.severity,
                crate::report::format_size(leak.retained_size_bytes),
                leak.retained_objects_text(),
                escape_controls(&leak.description)
            ));
            for marker in &leak.provenance {
                let detail = marker.detail.as_deref().unwrap_or("");
                doc.push_str(&format!(
                    "  > **{}**: {}\n",
                    provenance_label(marker.kind),
                    detail
                ));
            }
        }
    }

    if !analysis.graph.dominators.is_empty() {
        doc.push_str("\n## Dominator Highlights\n");
        if let Some(note) = dominators_note(&analysis.graph) {
            doc.push_str(&format!("- {note}\n"));
        }
        for dom in &analysis.graph.dominators {
            let parent = dom.immediate_dominator.as_deref().unwrap_or("<heap-root>");
            doc.push_str(&format!(
                "- `{}` immediately dominated by `{}` (immediately dominates {})\n",
                escape_controls(&dom.name),
                escape_controls(parent),
                object_count(dom.dominates)
            ));
        }
    }

    if let Some(histogram) = &analysis.histogram {
        doc.push_str("\n## Histogram\n");
        doc.push_str(&format!("- Grouped by `{:?}`\n", histogram.group_by));
        if let Some(note) = cut_note(
            histogram.entries.len().min(LISTED),
            histogram.entries.len() as u64,
            "groups",
        ) {
            doc.push_str(&format!("- {note}\n"));
        }
        for entry in histogram.entries.iter().take(LISTED) {
            doc.push_str(&format!(
                "- `{}`: {} instances, shallow {} bytes, retained {} bytes\n",
                escape_controls(&entry.key),
                entry.instance_count,
                entry.shallow_size,
                entry.retained_size
            ));
        }
    }

    if let Some(unreachable) = &analysis.unreachable {
        doc.push_str("\n## Unreachable Objects\n");
        doc.push_str(&format!(
            "- Total unreachable: {} objects / {} bytes\n",
            unreachable.total_count, unreachable.total_shallow_size
        ));
        if let Some(note) = cut_note(
            unreachable.by_class.len().min(LISTED),
            unreachable.by_class.len() as u64,
            "classes",
        ) {
            doc.push_str(&format!("- {note}\n"));
        }
        for entry in unreachable.by_class.iter().take(LISTED) {
            doc.push_str(&format!(
                "- `{}`: {} objects, {} bytes\n",
                escape_controls(&entry.class_name),
                entry.count,
                entry.shallow_size
            ));
        }
    }

    if let Some(classloaders) = &analysis.classloader_report {
        doc.push_str("\n## ClassLoader Report\n");
        for loader in &classloaders.loaders {
            doc.push_str(&format!(
                "- `{}`: {} classes, {} instances, {} shallow bytes",
                escape_controls(&loader.class_name),
                loader.loaded_class_count,
                loader.instance_count,
                loader.total_shallow_bytes
            ));
            if let Some(retained_bytes) = loader.retained_bytes {
                doc.push_str(&format!(", {retained_bytes} retained bytes"));
            }
            doc.push('\n');
            if let Some(parent_loader) = loader.parent_loader {
                doc.push_str(&format!("  - parent loader: `{parent_loader}`\n"));
            }
        }

        if !classloaders.duplicate_classes.is_empty() {
            doc.push_str("\n### Duplicate Classes\n");
            for group in &classloaders.duplicate_classes {
                doc.push_str(&format!(
                    "- `{}`: {} loaders ({})\n",
                    escape_controls(&group.class_name),
                    group.loader_count,
                    loader_ids(group)
                ));
            }
        }

        if let Some(note) = classloaders.same_loader_note() {
            doc.push_str(&format!("\n{note}\n"));
        }

        if !classloaders.potential_leaks.is_empty() {
            doc.push_str("\n### Potential ClassLoader Leaks\n");
            for leak in &classloaders.potential_leaks {
                doc.push_str(&format!(
                    "- `{}` [`{}`]: {}\n",
                    escape_controls(&leak.class_name),
                    leak.object_id,
                    leak.reason
                ));
            }
        }
    }

    if let Some(referrers) = &analysis.referrer_report {
        doc.push_str("\n## Top Referenced Objects (by incoming reference count)\n\n");
        doc.push_str(&format!(
            "- **Objects considered:** {}\n\n",
            referrers.total_objects_considered
        ));
        if !referrers.entries.is_empty() {
            doc.push_str("| Object | Class | Referrers | Retained | Top referrer classes |\n");
            doc.push_str("|---|---|---|---|---|\n");
            for entry in &referrers.entries {
                let retained = entry
                    .retained_size
                    .map(|bytes| bytes.to_string())
                    .unwrap_or_else(|| "n/a".into());
                let top_classes: String = entry
                    .top_referrer_classes
                    .iter()
                    .map(|(class_name, count)| format!("{}({count})", escape_controls(class_name)))
                    .collect::<Vec<_>>()
                    .join(", ");
                doc.push_str(&format!(
                    "| `{}` | `{}` | {} | {} | {} |\n",
                    entry.object_id,
                    escape_controls(&entry.class_name),
                    entry.referrer_count,
                    retained,
                    top_classes
                ));
            }
        }
    }

    if let Some(ai) = &analysis.ai {
        doc.push_str("\n## AI Insights\n");
        doc.push_str(&format!("- Source: {}\n", ai.source_label()));
        doc.push_str(&format!("  {}\n", ai.summary));
        if !ai.recommendations.is_empty() {
            doc.push_str("  ### Recommendations\n");
            for rec in &ai.recommendations {
                doc.push_str(&format!("  - {rec}\n"));
            }
        }
    }

    if !analysis.provenance.is_empty() {
        doc.push_str("\n## Provenance\n\n");
        for marker in &analysis.provenance {
            let detail = marker.detail.as_deref().unwrap_or("");
            doc.push_str(&format!(
                "- **{}**: {}\n",
                provenance_label(marker.kind),
                detail
            ));
        }
    }

    doc.push_str(&render_extra_reports(analysis, &OutputFormat::Markdown));

    doc
}

fn render_html(analysis: &AnalyzeResponse) -> String {
    let mut leak_list = String::new();
    if analysis.leaks.is_empty() {
        leak_list.push_str(match analysis.require_leak_suspects() {
            Ok(()) => "<p>No leaks detected.</p>",
            Err(_) => "<p>Leak suspects are not available for this dump.</p>",
        });
    } else {
        if let Some(note) = leak_note(analysis) {
            leak_list.push_str(&format!("<p>{note}</p>"));
        }
        leak_list.push_str("<ul>");
        for leak in &analysis.leaks {
            let prov_spans: String = leak
                .provenance
                .iter()
                .map(|m| {
                    let detail = m.detail.as_deref().unwrap_or("");
                    format!(
                        " <span class=\"provenance {}\">[{}] {}</span>",
                        provenance_label(m.kind).to_lowercase(),
                        escape_html(provenance_label(m.kind)),
                        escape_html(detail),
                    )
                })
                .collect();
            leak_list.push_str(&format!(
                "<li><strong>{}</strong> [{}]: {:?} (~{}, {} retained objects){}</li>",
                escape_html(&leak.class_name),
                escape_html(&leak.id),
                leak.severity,
                crate::report::format_size(leak.retained_size_bytes),
                leak.retained_objects_text(),
                prov_spans
            ));
        }
        leak_list.push_str("</ul>");
    }

    let ai_block = analysis.ai.as_ref().map(|ai| {
            let recs = if ai.recommendations.is_empty() {
                String::from("<p>No explicit recommendations.</p>")
            } else {
                let items: String = ai
                    .recommendations
                    .iter()
                    .map(|rec| format!("<li>{}</li>", escape_html(rec)))
                    .collect();
                format!("<ul>{items}</ul>")
            };
            format!(
                "<section><h2>AI Insights</h2><p><strong>Source:</strong> {source}</p><p>{summary}</p>{recs}</section>",
                source = escape_html(&ai.source_label()),
                summary = escape_html(&ai.summary),
                recs = recs,
            )
        }).unwrap_or_default();

    let provenance_block = if analysis.provenance.is_empty() {
        String::new()
    } else {
        let items: String = analysis
            .provenance
            .iter()
            .map(|m| {
                let detail = m.detail.as_deref().unwrap_or("");
                format!(
                    "<li class=\"provenance-{}\">[{}] {}</li>",
                    provenance_label(m.kind).to_lowercase(),
                    escape_html(provenance_label(m.kind)),
                    escape_html(detail),
                )
            })
            .collect();
        format!("<section class=\"provenance\"><h2>Provenance</h2><ul>{items}</ul></section>")
    };

    let histogram_block = analysis.histogram.as_ref().map(|histogram| {
        let note = cut_note(histogram.entries.len().min(LISTED), histogram.entries.len() as u64, "groups")
            .map(|note| format!("<p>{note}</p>"))
            .unwrap_or_default();
        let items: String = histogram
            .entries
            .iter()
            .take(LISTED)
            .map(|entry| {
                format!(
                    "<li><strong>{}</strong>: {} instances, shallow {} bytes, retained {} bytes</li>",
                    escape_html(&entry.key),
                    entry.instance_count,
                    entry.shallow_size,
                    entry.retained_size
                )
            })
            .collect();
        format!(
            "<section><h2>Histogram</h2><p><strong>Grouped by:</strong> {:?}</p>{}<ul>{}</ul></section>",
            histogram.group_by,
            note,
            items
        )
    }).unwrap_or_default();

    let unreachable_block = analysis.unreachable.as_ref().map(|unreachable| {
        let note = cut_note(unreachable.by_class.len().min(LISTED), unreachable.by_class.len() as u64, "classes")
            .map(|note| format!("<p>{note}</p>"))
            .unwrap_or_default();
        let items: String = unreachable
            .by_class
            .iter()
            .take(LISTED)
            .map(|entry| {
                format!(
                    "<li><strong>{}</strong>: {} objects, {} bytes</li>",
                    escape_html(&entry.class_name),
                    entry.count,
                    entry.shallow_size
                )
            })
            .collect();
        format!(
            "<section><h2>Unreachable Objects</h2><p><strong>Total:</strong> {} objects / {} bytes</p>{}<ul>{}</ul></section>",
            unreachable.total_count,
            unreachable.total_shallow_size,
            note,
            items
        )
    }).unwrap_or_default();

    let classloader_block = analysis
        .classloader_report
        .as_ref()
        .map(|classloaders| {
            let loaders: String = classloaders
                .loaders
                .iter()
                .map(|loader| {
                    let retained = loader
                        .retained_bytes
                        .map(|bytes| format!(", {bytes} retained bytes"))
                        .unwrap_or_default();
                    let parent = loader
                        .parent_loader
                        .map(|id| format!(" <span class=\"parent-loader\">parent {id}</span>"))
                        .unwrap_or_default();
                    format!(
                    "<li><strong>{}</strong>: {} classes, {} instances, {} shallow bytes{}{}</li>",
                    escape_html(&loader.class_name),
                    loader.loaded_class_count,
                    loader.instance_count,
                    loader.total_shallow_bytes,
                    retained,
                    parent
                )
                })
                .collect();
            let duplicate_block = if classloaders.duplicate_classes.is_empty() {
                String::new()
            } else {
                let duplicates: String = classloaders
                    .duplicate_classes
                    .iter()
                    .map(|group| {
                        format!(
                            "<li><strong>{}</strong> — {} loaders ({})</li>",
                            escape_html(&group.class_name),
                            group.loader_count,
                            loader_ids(group)
                        )
                    })
                    .collect();
                format!("<section><h3>Duplicate Classes</h3><ul>{duplicates}</ul></section>")
            };
            let note = classloaders
                .same_loader_note()
                .map(|note| format!("<p>{}</p>", escape_html(&note)))
                .unwrap_or_default();
            let leak_block = if classloaders.potential_leaks.is_empty() {
                String::new()
            } else {
                let leaks: String = classloaders
                    .potential_leaks
                    .iter()
                    .map(|leak| {
                        format!(
                            "<li><strong>{}</strong> [{}]: {}</li>",
                            escape_html(&leak.class_name),
                            leak.object_id,
                            escape_html(&leak.reason)
                        )
                    })
                    .collect();
                format!("<section><h3>Potential ClassLoader Leaks</h3><ul>{leaks}</ul></section>")
            };
            format!("<section><h2>ClassLoader Report</h2><ul>{loaders}</ul>{duplicate_block}{note}{leak_block}</section>")
        })
        .unwrap_or_default();

    let referrer_block = analysis
        .referrer_report
        .as_ref()
        .map(|referrers| {
            let rows: String = referrers
                .entries
                .iter()
                .map(|entry| {
                    let retained = entry
                        .retained_size
                        .map(|bytes| bytes.to_string())
                        .unwrap_or_else(|| "n/a".into());
                    let top_classes: String = entry
                        .top_referrer_classes
                        .iter()
                        .map(|(class_name, count)| {
                            format!("{}({count})", escape_html(class_name))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!(
                        "<li><strong>{}</strong> ({}): {} referrers, {} retained bytes — top: {}</li>",
                        escape_html(&entry.object_id),
                        escape_html(&entry.class_name),
                        entry.referrer_count,
                        retained,
                        top_classes
                    )
                })
                .collect();
            format!(
                "<section><h2>Top Referenced Objects</h2><p><strong>Objects considered:</strong> {}</p><ul>{}</ul></section>",
                referrers.total_objects_considered, rows
            )
        })
        .unwrap_or_default();

    format!(
        r#"<section>
  <h1>Mnemosyne Analysis</h1>
  <p><strong>Heap:</strong> {heap}</p>
  <p><strong>Total Objects:</strong> {objects}</p>
  <p><strong>Used Heap:</strong> {size}</p>
    <p><strong>Leak Count:</strong> {leaks}</p>
    <p><strong>Graph Nodes:</strong> {nodes}</p>
    <div><strong>Leaks:</strong> {leak_list}</div>
            {histogram_block}
            {unreachable_block}
            {classloader_block}
            {referrer_block}
            {extra_block}
      {ai_block}
            {provenance_block}
</section>"#,
        heap = escape_html(&analysis.summary.heap_path),
        objects = analysis.summary.object_count_label(),
        size = analysis.summary.used_heap_label(),
        leaks = analysis.leaks.len(),
        nodes = analysis.graph.node_count,
        leak_list = leak_list,
        histogram_block = histogram_block,
        unreachable_block = unreachable_block,
        classloader_block = classloader_block,
        referrer_block = referrer_block,
        extra_block = render_extra_reports(analysis, &OutputFormat::Html),
        provenance_block = provenance_block
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_classloader_response() -> AnalyzeResponse {
        use crate::analysis::{
            ClassLoaderInfo, ClassLoaderLeakCandidate, ClassLoaderReport, ProvenanceMarker,
        };
        use crate::graph::GraphMetrics;
        use crate::hprof::HeapSummary;
        use std::time::{Duration, SystemTime};

        AnalyzeResponse {
            mode: crate::analysis::AnalysisMode::Deep,
            overview: None,
            summary: HeapSummary {
                heap_path: "test.hprof".into(),
                total_objects: Some(100),
                total_size_bytes: Some(1024),
                file_size_bytes: None,
                classes: Vec::new(),
                generated_at: SystemTime::now(),
                header: None,
                total_records: 0,
                record_stats: Vec::new(),
            },
            leaks: Vec::new(),
            recommendations: Vec::new(),
            elapsed: Duration::from_millis(42),
            graph: GraphMetrics::default(),
            ai: None,
            histogram: None,
            unreachable: None,
            thread_report: None,
            classloader_report: Some(ClassLoaderReport {
                loaders: vec![ClassLoaderInfo {
                    object_id: 5000,
                    class_name: "com.example.PluginClassLoader".into(),
                    loaded_class_count: 2,
                    instance_count: 3,
                    total_shallow_bytes: 448,
                    retained_bytes: Some(512),
                    parent_loader: Some(42),
                    unique_class_count: 2,
                    ancestor_chain: vec![42],
                }],
                potential_leaks: vec![ClassLoaderLeakCandidate {
                    object_id: 7000,
                    class_name: "com.example.LeakyPluginClassLoader".into(),
                    retained_bytes: 10 * 1024 * 1024,
                    loaded_class_count: 1,
                    reason: "Retains 10.00 MB but loads only 1 classes".into(),
                }],
                duplicate_classes: vec![DuplicateClassGroup {
                    class_name: "com.example.Twice".into(),
                    loader_object_ids: vec![0, 5000],
                    loader_count: 2,
                    class_count: 2,
                }],
                same_loader_duplicates: vec![DuplicateClassGroup {
                    class_name: "com.example.Anonymous".into(),
                    loader_object_ids: vec![0],
                    loader_count: 1,
                    class_count: 7,
                }],
            }),
            collection_report: None,
            string_report: None,
            array_report: None,
            top_instances: None,
            referrer_report: None,
            plugin_results: Vec::new(),
            provenance: vec![ProvenanceMarker::bare(ProvenanceKind::Partial)],
        }
    }

    #[test]
    fn render_report_custom_format_without_registry_is_unsupported() {
        // A registry-unaware caller asking `render_report` for a custom
        // format has no way to satisfy it -- must fail clearly, not
        // silently fall back to a built-in format or panic.
        let request = ReportRequest {
            analysis: sample_classloader_response(),
            format: OutputFormat::Custom("demo-pipe-summary".into()),
        };
        let err = render_report(&request).unwrap_err();
        assert!(matches!(err, CoreError::Unsupported(_)));
    }

    #[test]
    fn render_report_with_plugins_dispatches_to_registered_formatter() {
        // M15 Slice 15.F validation gate: a `ReportFormatterPlugin` test
        // implementation's output is selectable via the existing
        // `OutputFormat`/`render_report` mechanism (extended, not
        // replaced -- see `render_report_with_plugins`).
        use crate::plugin::test_support::DemoPipeSummaryFormatter;

        let mut registry = PluginRegistry::new();
        registry.register_formatter(Box::new(DemoPipeSummaryFormatter));

        let analysis = sample_classloader_response();
        let expected = format!(
            "objects={}|leaks={}",
            analysis.summary.object_count_label(),
            analysis.leaks.len()
        );
        let request = ReportRequest {
            analysis,
            format: OutputFormat::Custom("demo-pipe-summary".into()),
        };

        let artifact = render_report_with_plugins(&request, &registry).unwrap();
        assert_eq!(artifact.mime_type, "text/plain");
        assert_eq!(artifact.contents, expected);
    }

    #[test]
    fn render_report_with_plugins_unregistered_custom_name_is_unsupported() {
        let registry = PluginRegistry::new();
        let request = ReportRequest {
            analysis: sample_classloader_response(),
            format: OutputFormat::Custom("does-not-exist".into()),
        };
        let err = render_report_with_plugins(&request, &registry).unwrap_err();
        assert!(matches!(err, CoreError::Unsupported(_)));
    }

    #[test]
    fn render_report_with_plugins_matches_render_report_for_builtin_formats() {
        // Non-custom formats must be delegated unchanged -- registering a
        // formatter plugin must not alter output for the five built-in
        // formats.
        let mut registry = PluginRegistry::new();
        registry.register_formatter(Box::new(
            crate::plugin::test_support::DemoPipeSummaryFormatter,
        ));

        for format in [
            OutputFormat::Text,
            OutputFormat::Toon,
            OutputFormat::Markdown,
            OutputFormat::Html,
            OutputFormat::Json,
        ] {
            let request = ReportRequest {
                analysis: sample_classloader_response(),
                format: format.clone(),
            };
            let plain = render_report(&request).unwrap();
            let via_registry = render_report_with_plugins(&request, &registry).unwrap();
            assert_eq!(plain.mime_type, via_registry.mime_type);
            assert_eq!(plain.contents, via_registry.contents);
        }
    }

    #[test]
    fn html_escaping_prevents_xss() {
        let input = r#"<script>alert("xss")</script> & 'quotes'"#;
        let escaped = escape_html(input);
        assert!(!escaped.contains('<'));
        assert!(!escaped.contains('>'));
        assert!(!escaped.contains('"'));
        assert!(escaped.contains("&amp;"));
        assert!(escaped.contains("&lt;"));
        assert!(escaped.contains("&gt;"));
        assert!(escaped.contains("&quot;"));
        assert!(escaped.contains("&#x27;"));
    }

    #[test]
    fn toon_escaping_handles_control_chars() {
        let input = "line1\nline2\r\nwith\\backslash";
        let escaped = escape_toon_value(input);
        assert!(!escaped.contains('\n'));
        assert!(!escaped.contains('\r'));
        assert_eq!(escaped, "line1\\nline2\\r\\nwith\\\\backslash");
    }

    #[test]
    fn text_report_renders_provenance() {
        use crate::analysis::{
            LeakInsight, LeakKind, LeakSeverity, ProvenanceKind, ProvenanceMarker,
        };
        use crate::graph::GraphMetrics;
        use crate::hprof::HeapSummary;
        use std::time::{Duration, SystemTime};

        let response = AnalyzeResponse {
            mode: crate::analysis::AnalysisMode::Deep,
            overview: None,
            summary: HeapSummary {
                heap_path: "test.hprof".into(),
                total_objects: Some(100),
                total_size_bytes: Some(1024),
                file_size_bytes: None,
                classes: Vec::new(),
                generated_at: SystemTime::now(),
                header: None,
                total_records: 0,
                record_stats: Vec::new(),
            },
            leaks: vec![LeakInsight {
                id: "test::leak".into(),
                class_name: "TestClass".into(),
                leak_kind: LeakKind::Cache,
                severity: LeakSeverity::High,
                retained_size_bytes: 512,
                shallow_size_bytes: None,
                suspect_score: None,
                object_id: None,
                retained_objects: Some(5),
                suspects_total: None,
                description: "test leak".into(),
                provenance: vec![ProvenanceMarker::new(
                    ProvenanceKind::Synthetic,
                    "test provenance",
                )],
            }],
            recommendations: Vec::new(),
            elapsed: Duration::from_millis(42),
            graph: GraphMetrics::default(),
            ai: None,
            histogram: None,
            unreachable: None,
            thread_report: None,
            classloader_report: None,
            collection_report: None,
            string_report: None,
            array_report: None,
            top_instances: None,
            referrer_report: None,
            plugin_results: Vec::new(),
            provenance: vec![ProvenanceMarker::new(
                ProvenanceKind::Partial,
                "response provenance",
            )],
        };

        let text = render_text(&response);
        assert!(text.contains("Used Heap: 1.00 KiB"), "small heap size");
        assert!(text.contains("[SYNTHETIC]"), "leak provenance missing");
        assert!(
            text.contains("test provenance"),
            "leak provenance detail missing"
        );
        assert!(text.contains("[PARTIAL]"), "response provenance missing");
        assert!(
            text.contains("response provenance"),
            "response provenance detail missing"
        );
    }

    #[test]
    fn dominator_counts_are_not_called_descendants() {
        let mut response = sample_referrer_response();
        response.graph.dominators = [1, 2]
            .map(|dominates| crate::graph::DominatorNode {
                name: "Node".into(),
                class_name: "Node".into(),
                object_id: "0x1".into(),
                dominates,
                immediate_dominator: None,
                retained_size: 24,
                shallow_size: 16,
            })
            .into();

        for text in [render_text(&response), render_markdown(&response)] {
            assert!(text.contains("(immediately dominates 1 object)"), "{text}");
            assert!(text.contains("(immediately dominates 2 objects)"), "{text}");
        }
        assert!(render_toon(&response).contains("immediately_dominates=2\n"));
    }

    #[test]
    fn a_cut_dominator_list_says_how_many_objects_there_are() {
        let mut response = sample_referrer_response();
        response.graph.dominators = vec![Default::default(); 2];

        response.graph.dominator_root_count = Some(5);
        for text in [render_text(&response), render_markdown(&response)] {
            assert!(text.contains("Showing 2 of 5 top-level objects."), "{text}");
        }
        assert!(render_toon(&response).contains("total_top_level_objects=5\n"));

        response.graph.dominator_root_count = Some(2);
        for text in [render_text(&response), render_markdown(&response)] {
            assert!(!text.contains("top-level objects"), "{text}");
        }
    }

    #[test]
    fn toon_report_renders_provenance() {
        use crate::analysis::{
            LeakInsight, LeakKind, LeakSeverity, ProvenanceKind, ProvenanceMarker,
        };
        use crate::graph::GraphMetrics;
        use crate::hprof::HeapSummary;
        use std::time::{Duration, SystemTime};

        let response = AnalyzeResponse {
            mode: crate::analysis::AnalysisMode::Deep,
            overview: None,
            summary: HeapSummary {
                heap_path: "test.hprof".into(),
                total_objects: Some(100),
                total_size_bytes: Some(1024),
                file_size_bytes: None,
                classes: Vec::new(),
                generated_at: SystemTime::now(),
                header: None,
                total_records: 0,
                record_stats: Vec::new(),
            },
            leaks: vec![LeakInsight {
                id: "test::leak".into(),
                class_name: "TestClass".into(),
                leak_kind: LeakKind::Cache,
                severity: LeakSeverity::High,
                retained_size_bytes: 512,
                shallow_size_bytes: None,
                suspect_score: None,
                object_id: None,
                retained_objects: Some(5),
                suspects_total: None,
                description: "test leak".into(),
                provenance: vec![ProvenanceMarker::new(
                    ProvenanceKind::Synthetic,
                    "synth detail",
                )],
            }],
            recommendations: Vec::new(),
            elapsed: Duration::from_millis(42),
            graph: GraphMetrics::default(),
            ai: None,
            histogram: None,
            unreachable: None,
            thread_report: None,
            classloader_report: None,
            collection_report: None,
            string_report: None,
            array_report: None,
            top_instances: None,
            referrer_report: None,
            plugin_results: Vec::new(),
            provenance: vec![ProvenanceMarker::new(
                ProvenanceKind::Partial,
                "response detail",
            )],
        };

        let toon = render_toon(&response);
        assert!(
            toon.contains("SYNTHETIC: synth detail"),
            "leak provenance missing in TOON"
        );
        assert!(
            toon.contains("section provenance"),
            "response provenance section missing in TOON"
        );
        assert!(
            toon.contains("kind=PARTIAL"),
            "response provenance kind missing in TOON"
        );
    }

    #[test]
    fn html_report_renders_provenance() {
        use crate::analysis::{
            LeakInsight, LeakKind, LeakSeverity, ProvenanceKind, ProvenanceMarker,
        };
        use crate::graph::GraphMetrics;
        use crate::hprof::HeapSummary;
        use std::time::{Duration, SystemTime};

        let response = AnalyzeResponse {
            mode: crate::analysis::AnalysisMode::Deep,
            overview: None,
            summary: HeapSummary {
                heap_path: "test.hprof".into(),
                total_objects: Some(100),
                total_size_bytes: Some(1024),
                file_size_bytes: None,
                classes: Vec::new(),
                generated_at: SystemTime::now(),
                header: None,
                total_records: 0,
                record_stats: Vec::new(),
            },
            leaks: vec![LeakInsight {
                id: "test::leak".into(),
                class_name: "TestClass".into(),
                leak_kind: LeakKind::Cache,
                severity: LeakSeverity::High,
                retained_size_bytes: 512,
                shallow_size_bytes: None,
                suspect_score: None,
                object_id: None,
                retained_objects: Some(5),
                suspects_total: None,
                description: "test leak".into(),
                provenance: vec![ProvenanceMarker::new(
                    ProvenanceKind::Synthetic,
                    "html synth detail",
                )],
            }],
            recommendations: Vec::new(),
            elapsed: Duration::from_millis(42),
            graph: GraphMetrics::default(),
            ai: None,
            histogram: None,
            unreachable: None,
            thread_report: None,
            classloader_report: None,
            collection_report: None,
            string_report: None,
            array_report: None,
            top_instances: None,
            referrer_report: None,
            plugin_results: Vec::new(),
            provenance: vec![ProvenanceMarker::new(
                ProvenanceKind::Partial,
                "html response detail",
            )],
        };

        let html = render_html(&response);
        assert!(
            html.contains("provenance synthetic"),
            "leak provenance class missing in HTML"
        );
        assert!(
            html.contains("[SYNTHETIC]"),
            "leak provenance label missing in HTML"
        );
        assert!(
            html.contains("provenance-partial"),
            "response provenance class missing in HTML"
        );
    }

    #[test]
    fn reports_render_classloader_sections() {
        let response = sample_classloader_response();

        let text = render_text(&response);
        assert!(text.contains("ClassLoader Report"));
        assert!(text.contains("com.example.PluginClassLoader"));
        assert!(text.contains("Potential ClassLoader Leaks"));

        let markdown = render_markdown(&response);
        assert!(markdown.contains("## ClassLoader Report"));
        assert!(markdown.contains("com.example.PluginClassLoader"));
        assert!(markdown.contains("### Potential ClassLoader Leaks"));

        let html = render_html(&response);
        assert!(html.contains("<h2>ClassLoader Report</h2>"));
        assert!(html.contains("com.example.PluginClassLoader"));
        assert!(html.contains("Potential ClassLoader Leaks"));

        let toon = render_toon(&response);
        assert!(toon.contains("section classloaders"));
        assert!(toon.contains("class_name=com.example.PluginClassLoader"));
        assert!(toon.contains("section classloader_leaks"));

        for report in [text, markdown, html, toon] {
            assert!(report.contains("com.example.Twice"));
            assert!(report.contains("0x0, 0x1388"));
            assert!(report.contains("several times (7 classes)"));
        }
    }

    fn sample_referrer_response() -> AnalyzeResponse {
        use crate::analysis::{ProvenanceMarker, ReferrerEntry, ReferrerReport};
        use crate::graph::GraphMetrics;
        use crate::hprof::HeapSummary;
        use std::time::{Duration, SystemTime};

        AnalyzeResponse {
            mode: crate::analysis::AnalysisMode::Deep,
            overview: None,
            summary: HeapSummary {
                heap_path: "test.hprof".into(),
                total_objects: Some(100),
                total_size_bytes: Some(1024),
                file_size_bytes: None,
                classes: Vec::new(),
                generated_at: SystemTime::now(),
                header: None,
                total_records: 0,
                record_stats: Vec::new(),
            },
            leaks: Vec::new(),
            recommendations: Vec::new(),
            elapsed: Duration::from_millis(42),
            graph: GraphMetrics::default(),
            ai: None,
            histogram: None,
            unreachable: None,
            thread_report: None,
            classloader_report: None,
            collection_report: None,
            string_report: None,
            array_report: None,
            top_instances: None,
            referrer_report: Some(ReferrerReport {
                entries: vec![ReferrerEntry {
                    object_id: "0x00001000".into(),
                    class_name: "com.example.SharedCache".into(),
                    retained_size: Some(512 * 1024 * 1024),
                    referrer_count: 184,
                    top_referrer_classes: vec![
                        ("com.example.ConnectionPool".into(), 120),
                        ("com.example.RequestHandler".into(), 64),
                    ],
                }],
                total_objects_considered: 4200,
            }),
            plugin_results: Vec::new(),
            provenance: vec![ProvenanceMarker::bare(ProvenanceKind::Partial)],
        }
    }

    #[test]
    fn reports_render_referrer_sections() {
        let response = sample_referrer_response();

        let text = render_text(&response);
        assert!(text.contains("Top referenced objects"));
        assert!(text.contains("com.example.SharedCache"));
        assert!(text.contains("com.example.ConnectionPool(120)"));

        let markdown = render_markdown(&response);
        assert!(markdown.contains("## Top Referenced Objects"));
        assert!(markdown.contains("com.example.SharedCache"));
        assert!(markdown.contains("com.example.ConnectionPool(120)"));

        let html = render_html(&response);
        assert!(html.contains("<h2>Top Referenced Objects</h2>"));
        assert!(html.contains("com.example.SharedCache"));
        assert!(html.contains("184 referrers"));

        let toon = render_toon(&response);
        assert!(toon.contains("section referrers"));
        assert!(toon.contains("class_name=com.example.SharedCache"));
        assert!(toon.contains("referrer_count=184"));
    }

    #[test]
    fn analyze_response_json_back_compat_omits_referrer_report_when_none() {
        let response = sample_classloader_response();
        assert!(response.referrer_report.is_none());

        let value = serde_json::to_value(&response).expect("response should serialize");
        assert!(
            !value.as_object().unwrap().contains_key("referrer_report"),
            "referrer_report must be omitted from JSON when None (additive-field regression gate)"
        );
    }
}
