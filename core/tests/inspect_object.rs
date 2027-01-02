//! Integration tests for M8 Slice 8.C: the object inspector
//! (`core::analysis::inspector::{inspect_object, ObjectInspection}`).
//!
//! Complements the module's own unit tests (`core/src/analysis/inspector.rs`)
//! with parse-then-inspect coverage against real HPROF binaries, mirroring
//! the fixture-construction pattern used by `core/tests/gc_path_all_paths.rs`
//! / `core/tests/analyze_by_referrer.rs`.

use mnemosyne_core::{
    analysis::{inspect_object, ObjectRef},
    build_dominator_tree,
    hprof::test_fixtures::build_graph_fixture,
    parse_hprof, parse_hprof_file_with_options,
    report::inspect::{render, Format},
    ParseOptions,
};

fn obj_ref(object_id: &str, class_name: &str) -> ObjectRef {
    ObjectRef {
        object_id: object_id.into(),
        class_name: class_name.into(),
    }
}

/// `build_graph_fixture()` is: GC root 0x1000 (`com.example.BigCache`, one
/// field `entries` -> 0x2000) -> 0x2000 (`java.lang.Object`, no fields).
const ROOT_OBJECT_ID: u64 = 0x1000;
const CHILD_OBJECT_ID: u64 = 0x2000;

#[test]
fn inspects_known_object_with_correct_size_refs_and_dominator_context() {
    let bytes = build_graph_fixture();
    let graph = parse_hprof(&bytes).expect("fixture must parse");
    let dominator = build_dominator_tree(&graph);

    let inspection = inspect_object(&graph, Some(&dominator), ROOT_OBJECT_ID)
        .expect("root object must be found");

    assert_eq!(inspection.object_id, "0x00001000");
    assert_eq!(inspection.class_name, "com.example.BigCache");
    assert_eq!(
        inspection.references_out,
        vec![obj_ref("0x00002000", "java.lang.Object")]
    );
    assert_eq!(inspection.referrers_in, Vec::<ObjectRef>::new());
    // The GC root's immediate dominator is the virtual super-root, which is
    // not a real object.
    assert_eq!(inspection.dominator_parent, None);
    assert_eq!(
        inspection.dominator_children,
        vec![obj_ref("0x00002000", "java.lang.Object")]
    );
    assert!(inspection.retained_size.unwrap() > 0);
}

#[test]
fn child_object_reports_parent_as_dominator_and_root_as_referrer() {
    let bytes = build_graph_fixture();
    let graph = parse_hprof(&bytes).expect("fixture must parse");
    let dominator = build_dominator_tree(&graph);

    let inspection = inspect_object(&graph, Some(&dominator), CHILD_OBJECT_ID)
        .expect("child object must be found");

    assert_eq!(inspection.class_name, "java.lang.Object");
    assert_eq!(
        inspection.referrers_in,
        vec![obj_ref("0x00001000", "com.example.BigCache")]
    );
    assert_eq!(inspection.references_out, Vec::<ObjectRef>::new());
    assert_eq!(
        inspection.dominator_parent,
        Some(obj_ref("0x00001000", "com.example.BigCache"))
    );
    assert!(inspection.dominator_children.is_empty());
}

#[test]
fn fields_are_read_from_the_dump() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut file, &build_graph_fixture()).unwrap();
    let path = file.path().to_string_lossy().into_owned();
    let graph = parse_hprof_file_with_options(&path, ParseOptions::default()).unwrap();

    let inspection = inspect_object(&graph, None, ROOT_OBJECT_ID).unwrap();

    let fields = inspection.fields.expect("fields must be Some");
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].name, "entries");
    assert_eq!(fields[0].type_name, "java.lang.Object");
    assert_eq!(fields[0].value, "0x00002000");
    assert_eq!(inspection.fields_unavailable, None);
}

#[test]
fn a_changed_dump_gives_not_available() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut file, &build_graph_fixture()).unwrap();
    let path = file.path().to_string_lossy().into_owned();
    let graph = parse_hprof_file_with_options(&path, ParseOptions::default()).unwrap();
    std::io::Write::write_all(&mut file, b"changed").unwrap();

    let inspection = inspect_object(&graph, None, ROOT_OBJECT_ID).unwrap();

    assert_eq!(inspection.fields, None);
    assert_eq!(
        inspection.fields_unavailable.as_deref(),
        Some("not available: dump file missing or changed")
    );
}

#[test]
fn unknown_object_id_returns_none() {
    let bytes = build_graph_fixture();
    let graph = parse_hprof(&bytes).unwrap();
    let dominator = build_dominator_tree(&graph);

    assert!(inspect_object(&graph, Some(&dominator), 0xDEAD_BEEF).is_none());
}

#[test]
fn text_renderer_shows_class_resolved_refs_and_dominator_context() {
    let bytes = build_graph_fixture();
    let graph = parse_hprof(&bytes).unwrap();
    let dominator = build_dominator_tree(&graph);
    let inspection = inspect_object(&graph, Some(&dominator), CHILD_OBJECT_ID).unwrap();

    let text = render(&inspection, Format::Text).unwrap();

    assert!(text.contains("Object 0x00002000  (java.lang.Object)"));
    assert!(text.contains("Dominator parent: 0x00001000 (com.example.BigCache)"));
    assert!(text.contains("Referrers in (1): 0x00001000 (com.example.BigCache)"));
    assert!(text.contains("References out (0): (none)"));
}

#[test]
fn json_renderer_round_trips_object_inspection() {
    let bytes = build_graph_fixture();
    let graph = parse_hprof(&bytes).unwrap();
    let dominator = build_dominator_tree(&graph);
    let inspection = inspect_object(&graph, Some(&dominator), ROOT_OBJECT_ID).unwrap();

    let rendered = render(&inspection, Format::Json).unwrap();
    let value: serde_json::Value = serde_json::from_str(&rendered).unwrap();

    assert_eq!(value["object_id"], "0x00001000");
    assert!(value["fields"].as_array().unwrap().len() == 1);
}
