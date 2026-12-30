use std::fmt::Write as _;

use crate::analysis::{ObjectInspection, ObjectRef};
use crate::report::format_size;

pub fn render_text(inspection: &ObjectInspection) -> String {
    let mut out = String::new();

    let _ = writeln!(
        out,
        "Object {}  ({})",
        inspection.object_id, inspection.class_name
    );

    let retained_label = inspection
        .retained_size
        .map(format_size)
        .unwrap_or_else(|| "n/a".to_string());
    let _ = writeln!(
        out,
        "  Shallow: {}   Retained: {}",
        format_size(inspection.shallow_size),
        retained_label
    );

    let dominator_parent_label = inspection
        .dominator_parent
        .as_ref()
        .map(format_ref)
        .unwrap_or_else(|| "(none - direct GC root)".to_string());
    let _ = writeln!(out, "  Dominator parent: {dominator_parent_label}");
    let _ = writeln!(
        out,
        "  Dominator children: {}",
        inspection.dominator_children_total
    );

    let _ = writeln!(
        out,
        "  References out ({}): {}",
        inspection.references_out_total,
        join_or_none(&inspection.references_out, inspection.references_out_total)
    );
    let _ = writeln!(
        out,
        "  Referrers in ({}): {}",
        inspection.referrers_in_total,
        join_or_none(&inspection.referrers_in, inspection.referrers_in_total)
    );

    if let Some(reason) = &inspection.fields_unavailable {
        let _ = writeln!(out, "  Fields: {reason}");
    }
    if let Some(fields) = &inspection.fields {
        let _ = writeln!(out, "  Fields:");
        for field in fields {
            let _ = writeln!(
                out,
                "    {}: {} = {}",
                field.name, field.type_name, field.value
            );
        }
    }

    out.trim_end_matches('\n').to_string()
}

fn join_or_none(entries: &[ObjectRef], total: usize) -> String {
    if total == 0 {
        return "(none)".to_string();
    }
    let mut parts: Vec<String> = entries.iter().map(format_ref).collect();
    if total > entries.len() {
        parts.push(format!(
            "[{} of {total} shown, --all-references shows all]",
            entries.len()
        ));
    }
    parts.join(", ")
}

fn format_ref(reference: &ObjectRef) -> String {
    format!("{} ({})", reference.object_id, reference.class_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::FieldValueEntry;

    fn obj_ref(object_id: &str, class_name: &str) -> ObjectRef {
        ObjectRef {
            object_id: object_id.into(),
            class_name: class_name.into(),
        }
    }

    fn sample_inspection() -> ObjectInspection {
        ObjectInspection {
            object_id: "0x00001000".into(),
            class_name: "com.example.CacheEntry".into(),
            shallow_size: 48,
            retained_size: Some(1_258_291), // ~1.20 MB
            fields: Some(vec![FieldValueEntry {
                name: "key".into(),
                type_name: "com.example.Key".into(),
                value: "0x00002000".into(),
            }]),
            fields_unavailable: None,
            references_out_total: 1,
            references_out: vec![obj_ref("0x00003000", "java.lang.String")],
            referrers_in_total: 1,
            referrers_in: vec![obj_ref("0x00004000", "com.example.Cache")],
            dominator_parent: Some(obj_ref("0x00004000", "com.example.Cache")),
            dominator_children_total: 2,
            dominator_children: vec![
                obj_ref("0x00005000", "com.example.Item"),
                obj_ref("0x00005001", "com.example.Item"),
            ],
        }
    }

    #[test]
    fn renders_all_sections_when_fields_present() {
        let text = render_text(&sample_inspection());

        assert!(text.contains("Object 0x00001000  (com.example.CacheEntry)"));
        assert!(text.contains("Shallow: 48 B"));
        assert!(text.contains("Retained: 1.20 MB"));
        assert!(text.contains("Dominator parent: 0x00004000 (com.example.Cache)"));
        assert!(text.contains("Dominator children: 2"));
        assert!(text.contains("References out (1): 0x00003000 (java.lang.String)"));
        assert!(text.contains("Referrers in (1): 0x00004000 (com.example.Cache)"));
        assert!(text.contains("Fields:"));
        assert!(text.contains("key: com.example.Key = 0x00002000"));
    }

    #[test]
    fn omits_fields_section_when_absent() {
        let mut inspection = sample_inspection();
        inspection.fields = None;

        let text = render_text(&inspection);

        assert!(!text.contains("Fields"));
    }

    #[test]
    fn empty_refs_and_missing_dominator_parent_render_placeholders() {
        let inspection = ObjectInspection {
            object_id: "0x00001000".into(),
            class_name: "com.example.Root".into(),
            shallow_size: 8,
            retained_size: None,
            fields: None,
            fields_unavailable: None,
            references_out_total: 0,
            references_out: Vec::new(),
            referrers_in_total: 0,
            referrers_in: Vec::new(),
            dominator_parent: None,
            dominator_children_total: 0,
            dominator_children: Vec::new(),
        };

        let text = render_text(&inspection);

        assert!(text.contains("Retained: n/a"));
        assert!(text.contains("Dominator parent: (none - direct GC root)"));
        assert!(text.contains("Dominator children: 0"));
        assert!(text.contains("References out (0): (none)"));
        assert!(text.contains("Referrers in (0): (none)"));
    }
}
