//! Registry queries for the UI: results stay in the session and the UI asks
//! for the rows it shows. See docs/parity/specs/P2-25-run-query.md.
//!
//! A row is addressed by its path: the id of one row for each level. An id is
//! the row's place in its level before sorting and filtering, so that a path
//! names the same row however the result is arranged.

use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{Arc, Mutex},
};

use mnemosyne_core::hprof::{Heaps, ObjectGraph};
use mnemosyne_core::query::{
    run_query_on, select_oql, About, Arrange, CellValue, Column, FlagValue, KeptPaths, ObjectSet,
    Objects, PathsFound, QueryTable, Retained, Row, QUERIES,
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
    merged: KeptPaths,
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
        self.merged.clear();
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
    /// The retained sizes worked out, by row path.
    retained: HashMap<Vec<usize>, Retained>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetainedInput {
    pub result_id: String,
    /// The path of each row.
    pub rows: Vec<Vec<usize>>,
    /// Measure each retained set instead of the quick lower bound.
    #[serde(default)]
    pub precise: bool,
    pub context: Option<OperationContext>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetainedRow {
    pub path: Vec<usize>,
    pub bytes: u64,
    pub at_least: bool,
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
    /// The path of each row.
    pub rows: Vec<Vec<usize>>,
    /// The rows' second sets: see [`QueryRows::other_set`].
    #[serde(default)]
    pub dominated: bool,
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
    /// The rows are objects that open to their references.
    pub objects: bool,
    /// What a second set of a row is called, where rows have two.
    pub other_set: Option<&'static str>,
    /// The rows of the level, of which `rows` are some.
    pub total_rows: usize,
    pub totals: Map<String, Value>,
    pub rows: Vec<QueryRow>,
    /// The rows after these and their sums; absent when there are none.
    pub more: Option<Value>,
    /// Set if the file holds several heaps: which one this is, and when each
    /// starts.
    pub heaps: Option<Heaps>,
    /// How many paths to GC roots a `path2gc` result holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paths: Option<PathsFound>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryRow {
    /// The last step of the row's path.
    pub id: u32,
    pub cells: Vec<Value>,
    pub has_children: bool,
    /// The address of the one object or class the row stands for, if it does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// What the object is called beside its class and address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Field names, text value and roots of a row of an object list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<About>,
    /// The row's retained size is a lower bound.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub at_least: bool,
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
                    Objects::One => "one",
                },
                // The page's dialog has only on/off arguments; those that take
                // a value can be typed (P3-501).
                "flags": query
                    .flags
                    .iter()
                    .filter_map(|flag| {
                        let default = match flag.value {
                            FlagValue::Switch => None,
                            FlagValue::Text(default) => Some(default),
                            // The page has no input for `-name=value`.
                            FlagValue::Number | FlagValue::Pattern => return None,
                        };
                        Some(json!({ "name": flag.name, "help": flag.help, "default": default }))
                    })
                    .collect::<Vec<_>>(),
                "presets": query.presets,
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

fn row_of<'a>(
    table: &'a QueryTable,
    id: usize,
    graph: &ObjectGraph,
    dominator: &DominatorTree,
) -> Result<Cow<'a, Row>, String> {
    if id < table.len() {
        Ok(table.row(id, graph, dominator))
    } else {
        Err(format!("no row {id}: there are {}", table.len()))
    }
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
                Some(source.objects(&from.rows, from.dominated, graph, dominator)?)
            }
            None => None,
        };
        let mut base = run_query_on(&input.command, given, graph, dominator, &store.merged)?;
        base.add_retained_column();
        let mut result = Self {
            base,
            arrange: Arrange::default(),
            levels: HashMap::new(),
            orders: HashMap::new(),
            retained: HashMap::new(),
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

    /// Work out the levels down to `path`.
    fn open(
        &mut self,
        path: &[usize],
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> Result<(), String> {
        for depth in 1..=path.len() {
            let here = &path[..depth];
            if self.levels.contains_key(here) {
                continue;
            }
            let parent = self.level(&here[..depth - 1]);
            let row = row_of(parent, here[depth - 1], graph, dominator)?;
            let mut level = parent.below(&row, graph, dominator)?;
            level.add_retained_column();
            for (row, &size) in &self.retained {
                if row.split_last().is_some_and(|(_, above)| above == here) {
                    level.set_retained(row[depth], size.bytes);
                }
            }
            self.levels.insert(here.to_vec(), level);
        }
        Ok(())
    }

    /// Sort and filter the level at `path` as `shown` asks.
    fn order(
        &mut self,
        path: &[usize],
        shown: &Shown,
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> Result<(), String> {
        let arrange = shown.arrange();
        if arrange != self.arrange {
            self.orders.clear();
            self.arrange = arrange;
        }
        if !self.orders.contains_key(path) {
            let order = self.level(path).order(&self.arrange, graph, dominator)?;
            self.orders.insert(path.to_vec(), order);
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
        self.open(path, graph, dominator)?;
        self.order(path, shown, graph, dominator)?;
        let table = self.level(path);
        let order = &self.orders[path];
        let total = |places: &[u32]| {
            let places = places.iter().map(|&at| at as usize);
            sums(table.sums(places, graph, dominator))
        };
        let start = offset.min(order.len());
        let end = start.saturating_add(limit).min(order.len());
        let after = &order[end..];
        let more = (!after.is_empty()).then(|| {
            let mut more = total(after);
            more.insert("rows".into(), after.len().into());
            Value::Object(more)
        });
        let shown: Vec<(u32, Cow<'_, Row>)> = order[start..end]
            .iter()
            .map(|&id| (id, table.row(id as usize, graph, dominator)))
            .collect();
        let rows: Vec<&Row> = shown.iter().map(|(_, row)| row.as_ref()).collect();
        let mut about = table.about(&rows, graph, dominator).into_iter();
        Ok(QueryRows {
            result_id: id.to_string(),
            columns: table.columns,
            tree: table.tree,
            objects: table.walks_references(),
            other_set: table.other_set(),
            total_rows: order.len(),
            totals: total(order),
            rows: shown
                .iter()
                .map(|(id, row)| (*id, row))
                .map(|(id, row)| QueryRow {
                    id,
                    subject: row.subject(graph).map(|id| format!("0x{id:08X}")),
                    name: table.object_name(row, graph),
                    about: about.next(),
                    at_least: self
                        .retained
                        .get(&[path, &[id as usize]].concat())
                        .is_some_and(|size| size.at_least),
                    cells: row.cells.iter().map(cell).collect(),
                    has_children: table.has_children(graph, dominator, row),
                })
                .collect(),
            more,
            heaps: graph.heaps().cloned(),
            paths: table.paths,
        })
    }

    /// The retained sizes of the rows at `paths`, computing those not held.
    /// A measured size is never replaced by an estimate. [`Self::keep_retained`]
    /// keeps them, once the work is known not to have been cancelled.
    pub(crate) fn retained(
        &mut self,
        paths: &[Vec<usize>],
        precise: bool,
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> Result<Vec<RetainedRow>, String> {
        self.open_all(paths, graph, dominator)?;
        if !self.base.takes_retained() {
            return Err("this result has no retained size to calculate".to_string());
        }
        let held = |path: &Vec<usize>| {
            self.retained
                .get(path)
                .copied()
                .filter(|size| !precise || !size.at_least)
        };
        let mut wanted: HashMap<&[usize], Vec<&Vec<usize>>> = HashMap::new();
        let mut sizes = HashMap::new();
        for path in paths {
            match held(path) {
                Some(size) => {
                    sizes.insert(path, size);
                }
                None => wanted
                    .entry(&path[..path.len() - 1])
                    .or_default()
                    .push(path),
            }
        }
        for (above, mut rows) in wanted {
            rows.sort_unstable();
            rows.dedup();
            let ids: Vec<usize> = rows.iter().map(|path| path[above.len()]).collect();
            let computed = self
                .level(above)
                .retained(&ids, precise, graph, dominator)?;
            sizes.extend(rows.into_iter().zip(computed));
        }
        Ok(paths
            .iter()
            .map(|path| {
                let size = sizes[path];
                RetainedRow {
                    path: path.clone(),
                    bytes: size.bytes,
                    at_least: size.at_least,
                }
            })
            .collect())
    }

    /// Keep computed sizes, in the rows too so that they sort and filter. The
    /// order shown stays until a sort or filter is asked for again.
    pub(crate) fn keep_retained(&mut self, rows: &[RetainedRow]) {
        for row in rows {
            let Some((&at, above)) = row.path.split_last() else {
                continue;
            };
            let size = Retained {
                bytes: row.bytes,
                at_least: row.at_least,
            };
            self.retained.insert(row.path.clone(), size);
            let arrange = &self.arrange;
            let mut uses = arrange.sort.iter().chain(&arrange.filters);
            if uses.any(|words| words.starts_with("retained_size")) {
                self.orders.clear();
            }
            let level = self.levels.get_mut(above);
            let level = level.or_else(|| above.is_empty().then_some(&mut self.base));
            if let Some(level) = level {
                level.set_retained(at, size.bytes);
            }
        }
    }

    /// Work out the levels that hold the rows at `paths`.
    fn open_all(
        &mut self,
        paths: &[Vec<usize>],
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> Result<(), String> {
        if paths.is_empty() {
            return Err("no rows selected".to_string());
        }
        for path in paths {
            let (&id, above) = path.split_last().ok_or("a row needs a path")?;
            self.open(above, graph, dominator)?;
            row_of(self.level(above), id, graph, dominator)?;
        }
        Ok(())
    }

    /// The union of what the rows at `paths` stand for.
    fn objects(
        &mut self,
        paths: &[Vec<usize>],
        dominated: bool,
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> Result<ObjectSet, String> {
        self.open_all(paths, graph, dominator)?;
        let rows: Vec<Cow<'_, Row>> = paths
            .iter()
            .map(|path| {
                let above = &path[..path.len() - 1];
                self.level(above).row(path[above.len()], graph, dominator)
            })
            .collect();
        self.base
            .set_of(graph, rows.iter().map(Cow::as_ref), dominated)
    }

    pub(crate) fn selection(
        &mut self,
        paths: &[Vec<usize>],
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> Result<QuerySelection, String> {
        if let [path] = paths {
            self.open_all(paths, graph, dominator)?;
            let above = &path[..path.len() - 1];
            let one =
                self.level(above)
                    .selection(graph, dominator, path[above.len()] + 1, false)?;
            let oql = match one.oql {
                Some(oql) => Some(oql),
                None => select_oql(graph, &self.objects(paths, false, graph, dominator)?),
            };
            return Ok(QuerySelection {
                objects: one.objects,
                description: one.description,
                oql,
            });
        }
        let objects = self.objects(paths, false, graph, dominator)?;
        Ok(QuerySelection {
            objects: objects.numbers().len(),
            description: format!("{} selected rows", paths.len()),
            oql: select_oql(graph, &objects),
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

    fn expected(table: &QueryTable, graph: &ObjectGraph, dominator: &DominatorTree) -> Vec<Value> {
        table
            .rows(0..table.len(), graph, dominator)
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
        let named = |name: &str| {
            let mut queries = listed.as_array().unwrap().iter();
            queries.find(|query| query["name"] == name).unwrap()
        };
        let histogram = named("histogram");
        assert_eq!(histogram["objects"], "optional");
        assert_eq!(histogram["tree"], true);
        assert!(histogram["flags"].as_array().unwrap().len() > 3);
        assert_eq!(named("find_leaks")["flags"], json!([]));
    }

    #[test]
    fn rows_sorted_filtered_and_paged_are_those_of_run() {
        let (state, graph, dominator) = loaded();
        let first = run(&state, json!({ "command": ["histogram"], "limit": 1 })).unwrap();
        let mut table = run_query(&words(&["histogram"]), &graph, &dominator).unwrap();
        table.add_retained_column();
        assert_eq!(cells(&first), expected(&table, &graph, &dominator)[..1]);
        assert_eq!(first["totalRows"], table.len());
        assert_eq!(
            first["totals"],
            Value::Object(sums(table.totals(&graph, &dominator)))
        );
        assert_eq!(first["more"]["rows"], table.len() - 1);

        let second = rows(
            &state,
            json!({ "resultId": first["resultId"], "offset": 1, "limit": 1 }),
        )
        .unwrap();
        assert_eq!(cells(&second), expected(&table, &graph, &dominator)[1..2]);

        let shown = json!({
            "resultId": first["resultId"], "sort": "class:asc", "filters": ["class=a"]
        });
        let arranged = rows(&state, shown).unwrap();
        table
            .arrange(
                &Arrange {
                    sort: Some("class:asc".into()),
                    filters: vec!["class=a".into()],
                },
                &graph,
                &dominator,
            )
            .unwrap();
        assert_eq!(cells(&arranged), expected(&table, &graph, &dominator));
        assert_eq!(
            arranged["totals"],
            Value::Object(sums(table.totals(&graph, &dominator)))
        );
        assert_eq!(arranged["more"], Value::Null);
        // A row keeps its id however the result is sorted and filtered.
        let plain = rows(&state, json!({ "resultId": first["resultId"] })).unwrap();
        for row in arranged["rows"].as_array().unwrap() {
            let at = row["id"].as_u64().unwrap() as usize;
            assert_eq!(plain["rows"][at], *row);
        }
    }

    /// An object list makes its rows only when they are read.
    #[test]
    fn an_object_list_sorts_and_filters_to_the_same_rows_as_its_made_ones() {
        let (state, graph, dominator) = loaded();
        let command = ["list_objects", ".*"];
        let first = run(&state, json!({ "command": command })).unwrap();
        let table = run_query(&words(&command), &graph, &dominator).unwrap();
        let all = expected(&table, &graph, &dominator);
        assert_eq!(cells(&first), all);

        let sorted = rows(
            &state,
            json!({ "resultId": first["resultId"], "sort": "shallow_size:desc" }),
        )
        .unwrap();
        let mut by_size = all.clone();
        by_size.sort_by_key(|row| std::cmp::Reverse(row[2].as_u64()));
        assert_eq!(cells(&sorted), by_size);
        assert_eq!(sorted["totals"], first["totals"]);

        let name = all[0][1].clone();
        let filter = format!("class=^{}$", name.as_str().unwrap().replace('$', "\\$"));
        let kept = rows(
            &state,
            json!({ "resultId": first["resultId"], "filters": [filter] }),
        )
        .unwrap();
        let named: Vec<Value> = all.into_iter().filter(|row| row[1] == name).collect();
        assert_eq!(cells(&kept), named);
    }

    #[test]
    fn a_tree_level_and_the_objects_of_rows_are_those_of_run() {
        let (state, graph, dominator) = loaded();
        let top = run(&state, json!({ "command": ["dominator_tree"] })).unwrap();
        let table = || run_query(&words(&["dominator_tree"]), &graph, &dominator).unwrap();
        assert_eq!(cells(&top), expected(&table(), &graph, &dominator));
        let parent = top["rows"]
            .as_array()
            .unwrap()
            .iter()
            .position(|row| row["hasChildren"] == true)
            .expect("a row with rows under it");
        let level = rows(
            &state,
            json!({ "resultId": top["resultId"], "path": [parent] }),
        )
        .unwrap();
        let below = expand(
            table(),
            &[parent + 1],
            &Arrange::default(),
            &graph,
            &dominator,
        )
        .unwrap();
        assert_eq!(cells(&level), expected(&below, &graph, &dominator));

        let histogram = run(&state, json!({ "command": ["histogram"] })).unwrap();
        let listed = run(
            &state,
            json!({
                "command": ["list_objects"],
                "from": { "resultId": histogram["resultId"], "rows": [[0]] }
            }),
        )
        .unwrap();
        let histogram_table = run_query(&words(&["histogram"]), &graph, &dominator).unwrap();
        let opened = open_row(&histogram_table, 1, false, &graph, &dominator).unwrap();
        assert_eq!(cells(&listed), expected(&opened, &graph, &dominator));

        let one = call(
            &state,
            "get_query_selection",
            json!({ "input": { "resultId": histogram["resultId"], "rows": [[0]] } }),
        )
        .unwrap();
        let selection = histogram_table
            .selection(&graph, &dominator, 1, false)
            .unwrap();
        assert_eq!(one["objects"], selection.objects);
        assert_eq!(one["description"], selection.description);

        // Rows of different levels: the union counts no object twice.
        let both = call(
            &state,
            "get_query_selection",
            json!({ "input": {
                "resultId": top["resultId"], "rows": [[parent], [parent, 0], [parent]]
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
        let error = rows(&state, json!({ "resultId": id, "path": [0] })).unwrap_err();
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

    /// The search of merged paths reports how far it is; another grouping of the
    /// same set uses what it found.
    #[test]
    fn merged_paths_are_searched_once_for_a_set_and_its_exclusions() {
        let (state, ..) = loaded();
        // How many counts a run starts: one for making the set, one for a search.
        let counts = |words: &[&str]| {
            let started: Arc<std::sync::atomic::AtomicUsize> = Arc::default();
            let seen = Arc::clone(&started);
            let events: EventSink = Arc::new(move |progress| {
                if progress.unit.as_deref() == Some("objects") && progress.completed == Some(0) {
                    seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                Ok(())
            });
            let command = [&["merge_shortest_paths", ".*"], words].concat();
            let input = json!({ "input": { "command": command, "context": context() } });
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap()
                .block_on(dispatch("run_query", &input, &state, &events))
                .unwrap();
            started.load(std::sync::atomic::Ordering::Relaxed)
        };
        assert_eq!(counts(&[]), 2);
        assert_eq!(counts(&["-groupBy", "FROM_GC_ROOTS_BY_CLASS"]), 1);
        assert_eq!(counts(&["-groupBy", "FROM_OBJECTS_BY_CLASS"]), 1);
        assert_eq!(counts(&["-excludes", "java.lang.Object:none"]), 2);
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

    #[test]
    fn retained_sizes_are_kept_with_the_result_and_sort_it() {
        let (state, _, _) = loaded();
        let page = run(&state, json!({ "command": ["histogram"] })).unwrap();
        let id = page["resultId"].clone();
        assert!(page["rows"][0]["cells"][3].is_null());
        let calculate = |rows: Value, precise: bool| {
            let input =
                json!({ "resultId": id, "rows": rows, "precise": precise, "context": context() });
            call(&state, "calculate_retained", json!({ "input": input }))
                .map(|envelope| envelope["data"].clone())
        };

        let first = page["rows"][0]["id"].clone();
        let estimate = calculate(json!([[first]]), false).unwrap();
        assert_eq!(estimate[0]["atLeast"], true);
        let exact = calculate(json!([[first]]), true).unwrap();
        assert_eq!(exact[0]["atLeast"], false);
        assert!(exact[0]["bytes"].as_u64() >= estimate[0]["bytes"].as_u64());
        // A measured size is not replaced by an estimate.
        assert_eq!(calculate(json!([[first]]), false).unwrap(), exact);

        let sorted = rows(
            &state,
            json!({ "resultId": id, "sort": "retained_size:desc" }),
        )
        .unwrap();
        assert_eq!(sorted["rows"][0]["id"], first);
        assert_eq!(sorted["rows"][0]["cells"][3], exact[0]["bytes"]);
        assert!(sorted["rows"][1]["cells"][3].is_null());
        assert!(calculate(json!([[99_999]]), false).is_err());
        let listed = run(&state, json!({ "command": ["dominator_tree"] })).unwrap();
        let input = json!({ "resultId": listed["resultId"], "rows": [[0]], "context": context() });
        assert!(call(&state, "calculate_retained", json!({ "input": input })).is_err());
    }
}
