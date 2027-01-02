//! Tauri commands: thin wrappers over `mnemosyne_desktop_session::host`, which
//! the local server calls too. Only the file dialog, the start-up argument, the
//! log path and the event emitter are the desktop's own.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use mnemosyne_core::analysis::ObjectInspection;
use mnemosyne_core::diff::ObjectDiffReport;
use mnemosyne_core::snapshot::SnapshotManifest;
use mnemosyne_core::workflow::WorkflowDescription;
use mnemosyne_core::{FixResponse, GcPathResult, HistogramResult, SourceMapResult};
use mnemosyne_desktop_session::host::{
    self, DesktopAnalysisInput, DesktopCiCheckInput, DesktopFlamegraphInput,
    DesktopReportExportInput, DiffObjectsBridgeInput, ExplainLeakResult, HeapLoadSummary,
    HeapQueryInput, HeapQueryResult, ObjectReferencesResult, ObjectReferrersResult,
    PickHeapFileResult, SaveSnapshotInput,
};
use mnemosyne_desktop_session::queries::{
    QueryRows, QueryRowsInput, QuerySelection, RetainedInput, RetainedRow, RunQueryInput,
    SelectedRows,
};
use mnemosyne_desktop_session::{
    startup_heap_path_from_args, CancelOperationResult, EventSink, HeapSession, OperationContext,
    OperationEnvelope, SnapshotWorkspaceHydrate,
};
use serde_json::Value;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

static STARTUP_HEAP_TAKEN: AtomicBool = AtomicBool::new(false);

fn event_sink(app: AppHandle) -> EventSink {
    Arc::new(move |progress| {
        app.emit(host::OPERATION_PROGRESS_EVENT, progress)
            .map_err(|_| ())
    })
}

#[tauri::command(rename_all = "camelCase")]
pub async fn pick_heap_file(
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<PickHeapFileResult, String> {
    tracing::info!("pick_heap_file: opening native file dialog");
    let picked = app
        .dialog()
        .file()
        .add_filter("Heap dumps", &["hprof", "bin", "gz"])
        .blocking_pick_file();

    let Some(file_path) = picked else {
        tracing::info!("pick_heap_file: cancelled");
        return Ok(PickHeapFileResult::Cancelled);
    };

    match file_path.into_path() {
        Ok(path) => host::register_source(&state, path),
        Err(error) => {
            tracing::warn!(error = %error, "pick_heap_file: path conversion failed");
            Ok(PickHeapFileResult::Unavailable)
        }
    }
}

#[tauri::command(rename_all = "camelCase")]
pub fn take_startup_heap_file(state: State<'_, HeapSession>) -> Result<PickHeapFileResult, String> {
    if STARTUP_HEAP_TAKEN.swap(true, Ordering::AcqRel) {
        return Ok(PickHeapFileResult::Cancelled);
    }
    let path = startup_heap_path_from_args(std::env::args_os().skip(1))?;
    host::take_startup_heap_file(&state, path)
}

/// Absolute path to the desktop host log file (for Support / Validation Console).
/// Path is the log location itself — not a heap path.
#[tauri::command(rename_all = "camelCase")]
pub fn get_desktop_log_path() -> String {
    crate::logging::log_file_path()
        .to_string_lossy()
        .into_owned()
}

#[tauri::command(rename_all = "camelCase")]
pub async fn run_desktop_analysis(
    input: DesktopAnalysisInput,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<Value>, String> {
    host::run_desktop_analysis(input, &event_sink(app), &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn run_ci_check(
    input: DesktopCiCheckInput,
    state: State<'_, HeapSession>,
) -> Result<Value, String> {
    host::run_ci_check(input, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn generate_desktop_flamegraph(
    input: DesktopFlamegraphInput,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<Value>, String> {
    host::generate_desktop_flamegraph(input, &event_sink(app), &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn export_desktop_report(
    input: DesktopReportExportInput,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<Value>, String> {
    host::export_desktop_report(input, &event_sink(app), &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub fn cancel_operation(
    operation_id: String,
    state: State<'_, HeapSession>,
) -> CancelOperationResult {
    host::cancel_operation(operation_id, &state)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn load_heap_from_source(
    source_id: String,
    context: Option<OperationContext>,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<HeapLoadSummary>, String> {
    host::load_heap_from_source(source_id, context, &event_sink(app), &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub fn choose_heap(
    source_id: String,
    number: u32,
    state: State<'_, HeapSession>,
) -> Result<(), String> {
    host::choose_heap(source_id, number, &state)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn load_heap(
    path: String,
    context: Option<OperationContext>,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<HeapLoadSummary>, String> {
    host::load_heap(path, context, &event_sink(app), &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub fn unload_heap(state: State<'_, HeapSession>) -> Result<(), String> {
    host::unload_heap(&state)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_references(
    object_id: String,
    state: State<'_, HeapSession>,
) -> Result<ObjectReferencesResult, String> {
    host::get_references(object_id, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_referrers(
    object_id: String,
    state: State<'_, HeapSession>,
) -> Result<ObjectReferrersResult, String> {
    host::get_referrers(object_id, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn query_heap(
    input: HeapQueryInput,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<HeapQueryResult>, String> {
    host::query_heap(input, &event_sink(app), &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_queries() -> serde_json::Value {
    host::list_queries()
}

// Declared async so that they run off the main thread.
#[tauri::command(rename_all = "camelCase")]
pub async fn run_query(
    input: RunQueryInput,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<QueryRows>, String> {
    host::run_query(input, &event_sink(app), &state)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_query_rows(
    input: QueryRowsInput,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<QueryRows>, String> {
    host::get_query_rows(input, &event_sink(app), &state)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn calculate_retained(
    input: RetainedInput,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<Vec<RetainedRow>>, String> {
    host::calculate_retained(input, &event_sink(app), &state)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_query_selection(
    input: SelectedRows,
    state: State<'_, HeapSession>,
) -> Result<QuerySelection, String> {
    host::get_query_selection(input, &state)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn close_query_result(
    result_id: String,
    state: State<'_, HeapSession>,
) -> Result<(), String> {
    host::close_query_result(result_id, &state)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn regroup_histogram(
    group_by: String,
    state: State<'_, HeapSession>,
) -> Result<HistogramResult, String> {
    host::regroup_histogram(group_by, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_class_instances(
    class_key: String,
    offset: Option<usize>,
    limit: Option<usize>,
    state: State<'_, HeapSession>,
) -> Result<Value, String> {
    host::list_class_instances(class_key, offset, limit, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_dominator_children(
    parent_object_id: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
    min_retained_bytes: Option<u64>,
    state: State<'_, HeapSession>,
) -> Result<Value, String> {
    host::get_dominator_children(parent_object_id, offset, limit, min_retained_bytes, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn explain_leak(
    leak_id: String,
    heap_path: String,
    state: State<'_, HeapSession>,
) -> Result<ExplainLeakResult, String> {
    host::explain_leak(leak_id, heap_path, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn inspect_object(
    object_id: String,
    context: Option<OperationContext>,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<ObjectInspection>, String> {
    host::inspect_object(object_id, context, &event_sink(app), &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn find_all_gc_paths(
    object_id: String,
    max_paths: Option<usize>,
    context: Option<OperationContext>,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<GcPathResult>, String> {
    host::find_all_gc_paths(object_id, max_paths, context, &event_sink(app), &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn find_gc_path(
    object_id: String,
    heap_path: String,
    context: Option<OperationContext>,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<mnemosyne_core::GcPathResult>, String> {
    host::find_gc_path(object_id, heap_path, context, &event_sink(app), &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn map_to_code(
    leak_id: Option<String>,
    class_name: String,
    project_root: String,
    state: State<'_, HeapSession>,
) -> Result<SourceMapResult, String> {
    host::map_to_code(leak_id, class_name, project_root, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn diff_objects(
    input: DiffObjectsBridgeInput,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<ObjectDiffReport>, String> {
    host::diff_objects(input, &event_sink(app), &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn propose_fix(
    leak_id: String,
    heap_path: String,
    project_root: Option<String>,
    state: State<'_, HeapSession>,
) -> Result<FixResponse, String> {
    host::propose_fix(leak_id, heap_path, project_root, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn describe_workflow(kind: String) -> Result<WorkflowDescription, String> {
    host::describe_workflow(kind).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn start_workflow(
    state: State<'_, HeapSession>,
    kind: String,
    heap_path: Option<String>,
    object_id: Option<String>,
    before_heap_path: Option<String>,
    after_heap_path: Option<String>,
    before_snapshot_key: Option<String>,
    after_snapshot_key: Option<String>,
) -> Result<Value, String> {
    host::start_workflow(
        &state,
        kind,
        heap_path,
        object_id,
        before_heap_path,
        after_heap_path,
        before_snapshot_key,
        after_snapshot_key,
    )
    .await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn next_step(
    state: State<'_, HeapSession>,
    workflow_id: String,
    input: Option<Value>,
) -> Result<Value, String> {
    host::next_step(&state, workflow_id, input).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_workflow(
    state: State<'_, HeapSession>,
    workflow_id: String,
) -> Result<Value, String> {
    host::get_workflow(&state, workflow_id).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn close_workflow(
    state: State<'_, HeapSession>,
    workflow_id: String,
) -> Result<Value, String> {
    host::close_workflow(&state, workflow_id).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn create_ai_session(
    source_id: Option<String>,
    state: State<'_, HeapSession>,
) -> Result<Value, String> {
    host::create_ai_session(source_id, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn resume_ai_session(
    session_id: String,
    state: State<'_, HeapSession>,
) -> Result<Value, String> {
    host::resume_ai_session(session_id, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_ai_session(
    session_id: String,
    state: State<'_, HeapSession>,
) -> Result<Value, String> {
    host::get_ai_session(session_id, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn close_ai_session(
    session_id: String,
    state: State<'_, HeapSession>,
) -> Result<Value, String> {
    host::close_ai_session(session_id, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn chat_session(
    session_id: String,
    question: String,
    focus_leak_id: Option<String>,
    state: State<'_, HeapSession>,
) -> Result<Value, String> {
    host::chat_session(session_id, question, focus_leak_id, &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_snapshots(
    state: State<'_, HeapSession>,
) -> Result<Vec<SnapshotManifest>, String> {
    host::list_snapshots(&state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn save_snapshot(
    input: SaveSnapshotInput,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<SnapshotManifest>, String> {
    host::save_snapshot(input, &event_sink(app), &state).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn remove_snapshot(state: State<'_, HeapSession>, key: String) -> Result<Value, String> {
    host::remove_snapshot(&state, key).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn open_snapshot(
    key: String,
    context: Option<OperationContext>,
    app: AppHandle,
    state: State<'_, HeapSession>,
) -> Result<OperationEnvelope<SnapshotWorkspaceHydrate>, String> {
    host::open_snapshot(key, context, &event_sink(app), &state).await
}
