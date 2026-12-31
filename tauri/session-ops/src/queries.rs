//! Registry queries for the UI: results stay in the session and the UI asks
//! for the rows it shows. See docs/parity/specs/P2-25-run-query.md.
//!
//! A row is addressed by its path: one row number (from 1) for each level of
//! the arranged result, as `run --expand` counts them.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use mnemosyne_core::hprof::ObjectGraph;
use mnemosyne_core::query::{
    run_query_on, Arrange, CellValue, Column, ObjectSet, Objects, QueryTable, Row, QUERIES,
};
use mnemosyne_core::snapshot::Snapshot;
use mnemosyne_core::DominatorTree;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::{OperationContext, OperationRegistry};

pub(crate) const DEFAULT_PAGE: usize = 500;
const STORE_ERROR: &str = "Query result lock poisoned";

/// The results held for the open heap, and the queries that run on it now.
#[derive(Default)]
pub struct QueryStore {
    results: Mutex<HashMap<String, Arc<Mutex<QueryResult>>>>,
    running: Mutex<Vec<String>>,
}

impl QueryStore {
    pub(crate) fn get(&self, id: &str) -> Result<Arc<Mutex<QueryResult>>, String> {
        self.results
            .lock()
            .map_err(|_| STORE_ERROR)?
            .get(id)
            .cloned()
            .ok_or_else(|| closed(id))
    }

    pub(crate) fn keep(&self, id: String, result: QueryResult) {
        if let Ok(mut results) = self.results.lock() {
            results.insert(id, Arc::new(Mutex::new(result)));
        }
    }

    pub fn close(&self, id: &str) -> Result<(), String> {
        self.results
            .lock()
            .map_err(|_| STORE_ERROR)?
            .remove(id)
            .map(drop)
            .ok_or_else(|| closed(id))
    }

    #[cfg(all(test, feature = "test-fixtures"))]
    fn is_empty(&self) -> bool {
        self.results.lock().is_ok_and(|results| results.is_empty())
    }

    /// Drop every result: their rows number the objects of one heap.
    pub(crate) fn clear(&self) {
        if let Ok(mut results) = self.results.lock() {
            results.clear();
        }
    }

    pub(crate) fn started(&self, context: &OperationContext) {
        if let Ok(mut running) = self.running.lock() {
            running.push(context.operation_id.clone());
        }
    }

    pub(crate) fn ended(&self, context: &OperationContext) {
        if let Ok(mut running) = self.running.lock() {
            running.retain(|id| *id != context.operation_id);
        }
    }

    /// Ask running queries to stop, as they read the heap that is to be
    /// replaced and the replacement waits for them.
    pub(crate) fn cancel_running(&self, operations: &OperationRegistry) {
        if let Ok(running) = self.running.lock() {
            for id in running.iter() {
                operations.cancel(id);
            }
        }
    }
}

fn closed(id: &str) -> String {
    format!("No query result {id}: it was closed or its heap was unloaded")
}

/// One result, and the levels and orders already worked out for it.
pub struct QueryResult {
    base: QueryTable,
    arrange: Arrange,
    /// The levels under rows, by path. The top level is `base`.
    levels: HashMap<Vec<usize>, QueryTable>,
    /// The rows each level shows, in order, by path.
    orders: HashMap<Vec<usize>, Vec<u32>>,
}

/// The sort and filters of a request, as `run` takes them.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    pub sort: Option<String>,
    #[serde(default)]
    pub filters: Vec<String>,
}

impl Shown {
    fn arrange(&self) -> Arrange {
        Arrange {
            sort: self.sort.clone(),
            filters: self.filters.clone(),
        }
    }
}

/// Selected rows of a result.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectedRows {
    pub result_id: String,
    #[serde(flatten)]
    pub shown: Shown,
    /// The path of each row.
    pub rows: Vec<Vec<usize>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunQueryInput {
    /// The words of `run`: the query, its objects and its `-flag`s.
    pub command: Vec<String>,
    /// Rows of an earlier result whose objects the query also takes.
    pub from: Option<SelectedRows>,
    #[serde(flatten)]
    pub shown: Shown,
    pub limit: Option<usize>,
    pub context: Option<OperationContext>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryRowsInput {
    pub result_id: String,
    /// The row whose level is asked for; empty for the top level.
    #[serde(default)]
    pub path: Vec<usize>,
    #[serde(flatten)]
    pub shown: Shown,
    #[serde(default)]
    pub offset: usize,
    pub limit: Option<usize>,
    pub context: Option<OperationContext>,
}

/// Some rows of one level of a result.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryRows {
    pub result_id: String,
    pub columns: &'static [Column],
    pub tree: bool,
    /// The rows of the level, of which `rows` are some.
    pub total_rows: usize,
    pub totals: Map<String, Value>,
    pub rows: Vec<QueryRow>,
    /// The rows after these and their sums; absent when there are none.
    pub more: Option<Value>,
    /// What the dump holds that the answer leaves out.
    pub note: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryRow {
    pub cells: Vec<Value>,
    pub has_children: bool,
}

#[derive(Debug, Serialize)]
pub struct QuerySelection {
    pub objects: usize,
    pub description: String,
    /// An OQL select of exactly these objects, where there is one.
    pub oql: Option<String>,
}

/// Every query of the registry, with what it takes and gives.
pub fn list_queries() -> Value {
    QUERIES
        .iter()
        .map(|query| {
            json!({
                "name": query.name,
                "category": query.category,
                "help": query.help,
                "objects": match query.objects {
                    Objects::None => "none",
                    Objects::Optional => "optional",
                    Objects::Required => "required",
                },
                "flags": query
                    .flags
                    .iter()
                    .map(|flag| json!({ "name": flag.name, "help": flag.help }))
                    .collect::<Vec<_>>(),
                "columns": query.columns,
                "tree": query.has_levels(),
            })
        })
        .collect()
}

fn sums(sums: Vec<(&str, i64)>) -> Map<String, Value> {
    sums.into_iter()
        .map(|(name, sum)| (name.to_string(), sum.into()))
        .collect()
}

/// A cell on the wire. Addresses are written as filters and `run` read them.
fn cell(cell: &CellValue) -> Value {
    match cell {
        CellValue::Id(id) => format!("0x{id:08X}").into(),
        CellValue::Str(value) => value.as_str().into(),
        CellValue::Int(value) => (*value).into(),
        CellValue::Bool(value) => (*value).into(),
        CellValue::Null => Value::Null,
        CellValue::Share(part, whole) => json!([part, whole]),
    }
}

/// The place in its level's rows of row `number` (from 1).
fn place(order: &[u32], number: usize) -> Result<usize, String> {
    number
        .checked_sub(1)
        .and_then(|at| order.get(at))
        .map(|&at| at as usize)
        .ok_or_else(|| format!("no row {number}: there are {}", order.len()))
}

impl QueryResult {
    /// Run `input`'s command, on the rows of `from` if it names some.
    pub(crate) fn run(
        input: &RunQueryInput,
        store: &QueryStore,
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> Result<(String, Self, QueryRows), String> {
        let given = match &input.from {
            Some(from) => {
                let source = store.get(&from.result_id)?;
                let mut source = source.lock().map_err(|_| STORE_ERROR)?;
                Some(source.objects(&from.rows, &from.shown, graph, dominator)?)
            }
            None => None,
        };
        let mut result = Self {
            base: run_query_on(&input.command, given, graph, dominator)?,
            arrange: Arrange::default(),
            levels: HashMap::new(),
            orders: HashMap::new(),
        };
        let id = Uuid::new_v4().to_string();
        let page = result.rows(
            &id,
            &[],
            &input.shown,
            0,
            input.limit.unwrap_or(DEFAULT_PAGE),
            graph,
            dominator,
        )?;
        Ok((id, result, page))
    }

    /// Forget what was worked out, as after a cancel it is only part.
    pub(crate) fn forget(&mut self) {
        self.levels.clear();
        self.orders.clear();
    }

    fn level(&self, path: &[usize]) -> &QueryTable {
        self.levels.get(path).unwrap_or(&self.base)
    }

    /// Work out the levels down to `path` and their orders.
    fn open(
        &mut self,
        path: &[usize],
        shown: &Shown,
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> Result<(), String> {
        let arrange = shown.arrange();
        // Row numbers, and so paths, are those of the rows as shown.
        if arrange != self.arrange {
            self.forget();
            self.arrange = arrange;
        }
        for depth in 0..=path.len() {
            let here = &path[..depth];
            if self.orders.contains_key(here) {
                continue;
            }
            if let Some((&number, above)) = here.split_last() {
                let parent = self.level(above);
                let row = &parent.rows[place(&self.orders[above], number)?];
                let level = parent.below(row, graph, dominator)?;
                self.levels.insert(here.to_vec(), level);
            }
            let order = self.level(here).order(&self.arrange)?;
            self.orders.insert(here.to_vec(), order);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn rows(
        &mut self,
        id: &str,
        path: &[usize],
        shown: &Shown,
        offset: usize,
        limit: usize,
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> Result<QueryRows, String> {
        self.open(path, shown, graph, dominator)?;
        let table = self.level(path);
        let order = &self.orders[path];
        let row = |&at: &u32| &table.rows[at as usize];
        let start = offset.min(order.len());
        let end = start.saturating_add(limit).min(order.len());
        let after = &order[end..];
        let more = (!after.is_empty()).then(|| {
            let mut more = sums(table.sums(after.iter().map(row)));
            more.insert("rows".into(), after.len().into());
            Value::Object(more)
        });
        Ok(QueryRows {
            result_id: id.to_string(),
            columns: table.columns,
            tree: table.tree,
            total_rows: order.len(),
            totals: sums(table.sums(order.iter().map(row))),
            rows: order[start..end]
                .iter()
                .map(row)
                .map(|row| QueryRow {
                    cells: row.cells.iter().map(cell).collect(),
                    has_children: table.has_children(graph, dominator, row),
                })
                .collect(),
            more,
            note: graph.heap_note(),
        })
    }

    /// The rows at `paths`.
    fn selected(
        &mut self,
        paths: &[Vec<usize>],
        shown: &Shown,
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> Result<Vec<&Row>, String> {
        if paths.is_empty() {
            return Err("no rows selected".to_string());
        }
        for path in paths {
            let (_, above) = path.split_last().ok_or("a row needs a row number")?;
            self.open(above, shown, graph, dominator)?;
        }
        paths
            .iter()
            .map(|path| {
                let (&number, above) = path.split_last().ok_or("a row needs a row number")?;
                Ok(&self.level(above).rows[place(&self.orders[above], number)?])
            })
            .collect()
    }

    /// The union of what the rows at `paths` stand for.
    fn objects(
        &mut self,
        paths: &[Vec<usize>],
        shown: &Shown,
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> Result<ObjectSet, String> {
        self.selected(paths, shown, graph, dominator)?;
        // Once more, now that no level changes, to borrow the whole result.
        let rows = paths.iter().map(|path| {
            let above = &path[..path.len() - 1];
            &self.level(above).rows[self.orders[above][path[above.len()] - 1] as usize]
        });
        Ok(self.base.objects_of(graph, rows))
    }

    pub(crate) fn selection(
        &mut self,
        paths: &[Vec<usize>],
        shown: &Shown,
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> Result<QuerySelection, String> {
        if let [path] = paths {
            self.selected(paths, shown, graph, dominator)?;
            let above = &path[..path.len() - 1];
            let at = self.orders[above][path[above.len()] - 1] as usize;
            let one = self.level(above).selection(graph, at + 1)?;
            return Ok(QuerySelection {
                objects: one.objects,
                description: one.description,
                oql: one.oql,
            });
        }
        let objects = self.objects(paths, shown, graph, dominator)?;
        Ok(QuerySelection {
            objects: objects.numbers().len(),
            description: format!("{} selected rows", paths.len()),
            oql: None,
        })
    }
}

#[cfg(all(test, feature = "test-fixtures"))]
mod tests {
    use std::sync::{Arc, OnceLock};

    use mnemosyne_core::build_dominator_tree;
    use mnemosyne_core::hprof::test_fixtures::build_graph_fixture;
    use mnemosyne_core::query::{expand, open_row, run_query};
    use serde_json::{json, Value};

    use super::*;
    use crate::{dispatch, EventSink, HeapSession};

    fn loaded() -> (HeapSession, ObjectGraph, DominatorTree) {
        let graph = mnemosyne_core::parse_hprof(&build_graph_fixture()).expect("fixture");
        let dominator = build_dominator_tree(&graph);
        let state = HeapSession::new();
        *state.graph.write().unwrap() = Some(graph.clone());
        *state.dominator.write().unwrap() = Some(dominator.clone());
        (state, graph, dominator)
    }

    fn call(state: &HeapSession, command: &str, args: Value) -> Result<Value, String> {
        let events: EventSink = Arc::new(|_| Ok(()));
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(dispatch(command, &args, state, &events))
    }

    fn context() -> Value {
        json!({ "workspaceId": "w", "revision": 1, "operationId": Uuid::new_v4().to_string() })
    }

    fn run(state: &HeapSession, mut input: Value) -> Result<Value, String> {
        input["context"] = context();
        call(state, "run_query", json!({ "input": input })).map(|envelope| envelope["data"].clone())
    }

    fn rows(state: &HeapSession, mut input: Value) -> Result<Value, String> {
        input["context"] = context();
        call(state, "get_query_rows", json!({ "input": input }))
            .map(|envelope| envelope["data"].clone())
    }

    fn cells(page: &Value) -> Vec<Value> {
        page["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["cells"].clone())
            .collect()
    }

    fn expected(table: &QueryTable) -> Vec<Value> {
        table
            .rows
            .iter()
            .map(|row| row.cells.iter().map(cell).collect::<Vec<_>>().into())
            .collect()
    }

    fn words(command: &[&str]) -> Vec<String> {
        command.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn every_query_is_listed_with_its_arguments() {
        let (state, ..) = loaded();
        let listed = call(&state, "list_queries", json!({})).unwrap();
        assert_eq!(listed.as_array().unwrap().len(), QUERIES.len());
        assert_eq!(listed[0]["name"], "histogram");
        assert_eq!(listed[0]["objects"], "optional");
        assert_eq!(listed[0]["tree"], true);
        assert!(listed[0]["flags"].as_array().unwrap().len() > 3);
    }

    #[test]
    fn rows_sorted_filtered_and_paged_are_those_of_run() {
        let (state, graph, dominator) = loaded();
        let first = run(&state, json!({ "command": ["histogram"], "limit": 1 })).unwrap();
        let mut table = run_query(&words(&["histogram"]), &graph, &dominator).unwrap();
        assert_eq!(cells(&first), expected(&table)[..1]);
        assert_eq!(first["totalRows"], table.rows.len());
        assert_eq!(first["totals"], Value::Object(sums(table.totals())));
        assert_eq!(first["more"]["rows"], table.rows.len() - 1);

        let second = rows(
            &state,
            json!({ "resultId": first["resultId"], "offset": 1, "limit": 1 }),
        )
        .unwrap();
        assert_eq!(cells(&second), expected(&table)[1..2]);

        let shown = json!({
            "resultId": first["resultId"], "sort": "class:asc", "filters": ["class=a"]
        });
        let arranged = rows(&state, shown).unwrap();
        table
            .arrange(&Arrange {
                sort: Some("class:asc".into()),
                filters: vec!["class=a".into()],
            })
            .unwrap();
        assert_eq!(cells(&arranged), expected(&table));
        assert_eq!(arranged["totals"], Value::Object(sums(table.totals())));
        assert_eq!(arranged["more"], Value::Null);
    }

    #[test]
    fn a_tree_level_and_the_objects_of_rows_are_those_of_run() {
        let (state, graph, dominator) = loaded();
        let top = run(&state, json!({ "command": ["dominator_tree"] })).unwrap();
        let table = || run_query(&words(&["dominator_tree"]), &graph, &dominator).unwrap();
        assert_eq!(cells(&top), expected(&table()));
        let parent = top["rows"]
            .as_array()
            .unwrap()
            .iter()
            .position(|row| row["hasChildren"] == true)
            .expect("a row with rows under it")
            + 1;
        let level = rows(
            &state,
            json!({ "resultId": top["resultId"], "path": [parent] }),
        )
        .unwrap();
        let below = expand(table(), &[parent], &Arrange::default(), &graph, &dominator).unwrap();
        assert_eq!(cells(&level), expected(&below));

        let histogram = run(&state, json!({ "command": ["histogram"] })).unwrap();
        let listed = run(
            &state,
            json!({
                "command": ["list_objects"],
                "from": { "resultId": histogram["resultId"], "rows": [[1]] }
            }),
        )
        .unwrap();
        let histogram_table = run_query(&words(&["histogram"]), &graph, &dominator).unwrap();
        let opened = open_row(&histogram_table, 1, &graph, &dominator).unwrap();
        assert_eq!(cells(&listed), expected(&opened));

        let one = call(
            &state,
            "get_query_selection",
            json!({ "input": { "resultId": histogram["resultId"], "rows": [[1]] } }),
        )
        .unwrap();
        let selection = histogram_table.selection(&graph, 1).unwrap();
        assert_eq!(one["objects"], selection.objects);
        assert_eq!(one["description"], selection.description);

        // Rows of different levels: the union counts no object twice.
        let both = call(
            &state,
            "get_query_selection",
            json!({ "input": {
                "resultId": top["resultId"], "rows": [[parent], [parent, 1], [parent]]
            } }),
        )
        .unwrap();
        assert_eq!(both["objects"], 2);
        assert_eq!(both["description"], "3 selected rows");
    }

    #[test]
    fn what_is_unknown_or_closed_is_a_plain_error() {
        let (state, ..) = loaded();
        let error = run(&state, json!({ "command": ["nothing"] })).unwrap_err();
        assert!(error.starts_with("no query 'nothing'"), "{error}");
        let error = run(&state, json!({ "command": ["histogram", "-nothing"] })).unwrap_err();
        assert_eq!(error, "query 'histogram' has no argument 'nothing'");

        let id = run(&state, json!({ "command": ["histogram"] })).unwrap()["resultId"].clone();
        let error = rows(&state, json!({ "resultId": id, "path": [1] })).unwrap_err();
        assert_eq!(error, "this result is not a tree");
        let error = rows(&state, json!({ "resultId": id, "sort": "x" })).unwrap_err();
        assert!(error.starts_with("no column 'x'"), "{error}");

        call(&state, "close_query_result", json!({ "resultId": id })).unwrap();
        let error = rows(&state, json!({ "resultId": id })).unwrap_err();
        assert!(error.starts_with("No query result"), "{error}");

        let id = run(&state, json!({ "command": ["histogram"] })).unwrap()["resultId"].clone();
        call(&state, "unload_heap", json!({})).unwrap();
        assert!(state.queries.is_empty());
        let error = rows(&state, json!({ "resultId": id })).unwrap_err();
        assert_eq!(error, "No heap loaded");
    }

    #[test]
    fn a_cancelled_run_keeps_nothing() {
        let (state, ..) = loaded();
        let state = Arc::new(state);
        let cancel = Arc::clone(&state);
        let seen: Arc<OnceLock<()>> = Arc::default();
        let events: EventSink = Arc::new(move |progress| {
            seen.get_or_init(|| {
                cancel.operations.cancel(&progress.context.operation_id);
            });
            Ok(())
        });
        let input = json!({ "input": { "command": ["histogram"], "context": context() } });
        let error = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(dispatch("run_query", &input, &state, &events))
            .unwrap_err();
        assert!(error.starts_with("operation_cancelled"), "{error}");
        assert!(state.queries.is_empty());
    }
}
