//! The host commands by name, with JSON arguments under the same camelCase keys
//! the Tauri webview sends.

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::{host, EventSink, HeapSession};

fn arg<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
    serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|error| format!("invalid argument `{name}`: {error}"))
}

fn json(value: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

/// Run one command. The file dialog, start-up argument, log path and
/// `load_heap` (which takes any path) are left to each host.
pub async fn dispatch(
    command: &str,
    args: &Value,
    state: &HeapSession,
    events: &EventSink,
) -> Result<Value, String> {
    match command {
        "run_desktop_analysis" => {
            json(host::run_desktop_analysis(arg(args, "input")?, events, state).await?)
        }
        "run_ci_check" => json(host::run_ci_check(arg(args, "input")?, state).await?),
        "generate_desktop_flamegraph" => {
            json(host::generate_desktop_flamegraph(arg(args, "input")?, events, state).await?)
        }
        "export_desktop_report" => {
            json(host::export_desktop_report(arg(args, "input")?, events, state).await?)
        }
        "cancel_operation" => json(host::cancel_operation(arg(args, "operationId")?, state)),
        "load_heap_from_source" => json(
            host::load_heap_from_source(
                arg(args, "sourceId")?,
                arg(args, "context")?,
                events,
                state,
            )
            .await?,
        ),
        "choose_heap" => json(host::choose_heap(
            arg(args, "sourceId")?,
            arg(args, "number")?,
            state,
        )?),
        "unload_heap" => json(host::unload_heap(state)?),
        "get_references" => json(host::get_references(arg(args, "objectId")?, state).await?),
        "get_referrers" => json(host::get_referrers(arg(args, "objectId")?, state).await?),
        "query_heap" => json(host::query_heap(arg(args, "input")?, events, state).await?),
        "list_queries" => json(host::list_queries()),
        "run_query" => json(host::run_query(arg(args, "input")?, events, state)?),
        "get_query_rows" => json(host::get_query_rows(arg(args, "input")?, events, state)?),
        "calculate_retained" => json(host::calculate_retained(
            arg(args, "input")?,
            events,
            state,
        )?),
        "get_query_selection" => json(host::get_query_selection(arg(args, "input")?, state)?),
        "close_query_result" => json(host::close_query_result(arg(args, "resultId")?, state)?),
        "regroup_histogram" => json(host::regroup_histogram(arg(args, "groupBy")?, state).await?),
        "list_class_instances" => json(
            host::list_class_instances(
                arg(args, "classKey")?,
                arg(args, "offset")?,
                arg(args, "limit")?,
                state,
            )
            .await?,
        ),
        "get_dominator_children" => json(
            host::get_dominator_children(
                arg(args, "parentObjectId")?,
                arg(args, "offset")?,
                arg(args, "limit")?,
                arg(args, "minRetainedBytes")?,
                state,
            )
            .await?,
        ),
        "explain_leak" => {
            json(host::explain_leak(arg(args, "leakId")?, arg(args, "heapPath")?, state).await?)
        }
        "inspect_object" => json(
            host::inspect_object(arg(args, "objectId")?, arg(args, "context")?, events, state)
                .await?,
        ),
        "find_all_gc_paths" => json(
            host::find_all_gc_paths(
                arg(args, "objectId")?,
                arg(args, "maxPaths")?,
                arg(args, "context")?,
                events,
                state,
            )
            .await?,
        ),
        "find_gc_path" => json(
            host::find_gc_path(
                arg(args, "objectId")?,
                arg(args, "heapPath")?,
                arg(args, "context")?,
                events,
                state,
            )
            .await?,
        ),
        "map_to_code" => json(
            host::map_to_code(
                arg(args, "leakId")?,
                arg(args, "className")?,
                arg(args, "projectRoot")?,
                state,
            )
            .await?,
        ),
        "diff_objects" => json(host::diff_objects(arg(args, "input")?, events, state).await?),
        "propose_fix" => json(
            host::propose_fix(
                arg(args, "leakId")?,
                arg(args, "heapPath")?,
                arg(args, "projectRoot")?,
                state,
            )
            .await?,
        ),
        "describe_workflow" => json(host::describe_workflow(arg(args, "kind")?).await?),
        "start_workflow" => json(
            host::start_workflow(
                state,
                arg(args, "kind")?,
                arg(args, "heapPath")?,
                arg(args, "objectId")?,
                arg(args, "beforeHeapPath")?,
                arg(args, "afterHeapPath")?,
                arg(args, "beforeSnapshotKey")?,
                arg(args, "afterSnapshotKey")?,
            )
            .await?,
        ),
        "next_step" => {
            json(host::next_step(state, arg(args, "workflowId")?, arg(args, "input")?).await?)
        }
        "get_workflow" => json(host::get_workflow(state, arg(args, "workflowId")?).await?),
        "close_workflow" => json(host::close_workflow(state, arg(args, "workflowId")?).await?),
        "create_ai_session" => json(host::create_ai_session(arg(args, "sourceId")?, state).await?),
        "resume_ai_session" => json(host::resume_ai_session(arg(args, "sessionId")?, state).await?),
        "get_ai_session" => json(host::get_ai_session(arg(args, "sessionId")?, state).await?),
        "close_ai_session" => json(host::close_ai_session(arg(args, "sessionId")?, state).await?),
        "chat_session" => json(
            host::chat_session(
                arg(args, "sessionId")?,
                arg(args, "question")?,
                arg(args, "focusLeakId")?,
                state,
            )
            .await?,
        ),
        "list_snapshots" => json(host::list_snapshots(state).await?),
        "save_snapshot" => json(host::save_snapshot(arg(args, "input")?, events, state).await?),
        "remove_snapshot" => json(host::remove_snapshot(state, arg(args, "key")?).await?),
        "open_snapshot" => json(
            host::open_snapshot(arg(args, "key")?, arg(args, "context")?, events, state).await?,
        ),
        _ => Err(format!("`{command}` is not available in this host")),
    }
}
