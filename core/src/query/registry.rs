//! Named queries: each declares what it accepts, and every result row stands
//! for a set of objects that another query can take.
//!
//! See docs/parity/specs/P1-07-query-registry.md and P1-06-object-set.md.

use std::collections::{HashMap, HashSet};

use regex::Regex;

use super::{execute_query_statement, parse_query_statement, CellValue};
use crate::graph::{DominatorTree, VIRTUAL_ROOT_ID};
use crate::hprof::{ClassId, ClassInfo};
use crate::snapshot::Snapshot;

/// One query: what it is called, what it takes and what it gives.
pub struct QuerySpec {
    pub name: &'static str,
    /// The menu the query is listed under.
    pub category: &'static str,
    pub help: &'static str,
    pub flags: &'static [FlagSpec],
    pub objects: Objects,
    pub columns: &'static [&'static str],
    rows: fn(&dyn Rows, Option<&ObjectSet>) -> Vec<Row>,
}

/// Whether a query works on objects given to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Objects {
    /// It always answers for the whole heap.
    None,
    /// The whole heap when none are given.
    Optional,
    Required,
}

/// An on/off argument.
pub struct FlagSpec {
    pub name: &'static str,
    pub help: &'static str,
}

const INCLUDE_SUBCLASSES: &str = "include_subclasses";
const INCLUDE_CLASS_INSTANCE: &str = "include_class_instance";
const INCLUDE_LOADED_INSTANCES: &str = "include_loaded_instances";

/// The flags that change which objects the values stand for.
const SET_FLAGS: &[FlagSpec] = &[
    FlagSpec {
        name: INCLUDE_SUBCLASSES,
        help: "a class name also stands for the instances of its subclasses",
    },
    FlagSpec {
        name: INCLUDE_CLASS_INSTANCE,
        help: "a class name also stands for the class object itself",
    },
    FlagSpec {
        name: INCLUDE_LOADED_INSTANCES,
        help: "a class loader also stands for the classes it defined and their instances",
    },
];

/// Every query there is.
pub const QUERIES: &[QuerySpec] = &[
    QuerySpec {
        name: "histogram",
        category: "Overview",
        help: "Count objects and their shallow size by class, for the whole heap or a set",
        flags: SET_FLAGS,
        objects: Objects::Optional,
        columns: &["class", "objects", "shallow_size"],
        rows: histogram,
    },
    QuerySpec {
        name: "list_objects",
        category: "Objects",
        help: "List the objects of a set with their shallow and retained sizes",
        flags: SET_FLAGS,
        objects: Objects::Required,
        columns: LIST_COLUMNS,
        rows: list_objects,
    },
    QuerySpec {
        name: "dominator_tree",
        category: "Dominators",
        help: "List the objects no other object dominates, largest retained first",
        flags: &[],
        objects: Objects::None,
        columns: LIST_COLUMNS,
        rows: dominator_tree,
    },
];

const LIST_COLUMNS: &[&str] = &["address", "class", "shallow_size", "retained_size"];

/// Objects by their number in the snapshot, ascending and without repeats.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObjectSet(Vec<u32>);

impl ObjectSet {
    pub fn new(mut numbers: Vec<u32>) -> Self {
        numbers.sort_unstable();
        numbers.dedup();
        Self(numbers)
    }

    pub fn numbers(&self) -> &[u32] {
        &self.0
    }
}

/// What a row stands for. A group's members are found only when asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowOf {
    Object(u32),
    Class(ClassId),
}

#[derive(Debug, Clone)]
pub struct Row {
    pub cells: Vec<CellValue>,
    of: RowOf,
}

/// The answer to one query.
pub struct QueryTable {
    pub columns: &'static [&'static str],
    pub rows: Vec<Row>,
    /// The set the query ran on; `None` is the whole heap.
    input: Option<ObjectSet>,
}

impl QueryTable {
    /// The objects `row` stands for.
    pub fn objects(&self, snapshot: &impl Snapshot, row: &Row) -> ObjectSet {
        match row.of {
            RowOf::Object(number) => ObjectSet(vec![number]),
            RowOf::Class(class_id) => ObjectSet(match &self.input {
                Some(set) => set
                    .0
                    .iter()
                    .copied()
                    .filter(|&number| snapshot.class_of(number) == class_id)
                    .collect(),
                None => (0..snapshot.object_ids().0.len() as u32)
                    .filter(|&number| snapshot.class_of(number) == class_id)
                    .collect(),
            }),
        }
    }
}

/// `list_objects` of a set already at hand, such as the one a row stands for.
fn list_set(set: ObjectSet, snapshot: &impl Snapshot, dominator: &DominatorTree) -> QueryTable {
    let source = Source {
        snapshot,
        dominator,
    };
    QueryTable {
        columns: LIST_COLUMNS,
        rows: source.list_objects(&set),
        input: Some(set),
    }
}

/// `list_objects` of what row `number` (from 1) of `table` stands for.
pub fn open_row(
    table: &QueryTable,
    number: usize,
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
) -> Result<QueryTable, String> {
    let row = number
        .checked_sub(1)
        .and_then(|at| table.rows.get(at))
        .ok_or_else(|| format!("no row {number}: there are {}", table.rows.len()))?;
    Ok(list_set(table.objects(snapshot, row), snapshot, dominator))
}

/// Run `command`: a query name, then values and `-flag`s in any order. A value
/// is an object address (`0x…`), an OQL select ending in `;`, or a regular
/// expression that must match a whole class name. The values' objects are
/// joined.
pub fn run_query(
    command: &[String],
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
) -> Result<QueryTable, String> {
    let names = || {
        QUERIES
            .iter()
            .map(|q| q.name)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (name, arguments) = command
        .split_first()
        .ok_or_else(|| format!("no query named; there are: {}", names()))?;
    let query = QUERIES
        .iter()
        .find(|query| query.name == name)
        .ok_or_else(|| format!("no query '{name}'; there are: {}", names()))?;

    let mut flags = HashSet::new();
    let mut values = Vec::new();
    for argument in arguments {
        match argument.strip_prefix('-') {
            Some(flag) => {
                if !query.flags.iter().any(|spec| spec.name == flag) {
                    return Err(format!("query '{name}' has no argument '{flag}'"));
                }
                flags.insert(flag);
            }
            None => values.push(argument.as_str()),
        }
    }
    if !values.is_empty() && query.objects == Objects::None {
        return Err(format!("query '{name}' takes no objects"));
    }
    if values.is_empty() && query.objects == Objects::Required {
        return Err(format!(
            "query '{name}' needs objects: class names, addresses or OQL selects"
        ));
    }

    let input = if values.is_empty() {
        None
    } else {
        Some(object_set(&values, &flags, snapshot, dominator)?)
    };
    let source = Source {
        snapshot,
        dominator,
    };
    Ok(QueryTable {
        columns: query.columns,
        rows: (query.rows)(&source, input.as_ref()),
        input,
    })
}

fn object_set(
    values: &[&str],
    flags: &HashSet<&str>,
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
) -> Result<ObjectSet, String> {
    let mut numbers = Vec::new();
    let mut classes: HashSet<ClassId> = HashSet::new();
    for value in values {
        let value = value.trim();
        if let Some(hex) = value.strip_prefix("0x") {
            let number = u64::from_str_radix(hex, 16)
                .ok()
                .and_then(|address| snapshot.number_of(address))
                .ok_or_else(|| format!("no object at {value}"))?;
            numbers.push(number);
        } else if let Some(oql) = value.strip_suffix(';') {
            let statement = parse_query_statement(oql).map_err(|err| err.to_string())?;
            let result = execute_query_statement(&statement, snapshot, Some(dominator))
                .map_err(|err| err.to_string())?;
            if result.columns.first().map(String::as_str) != Some("@objectId") {
                return Err(format!("'{value}' does not select objects"));
            }
            numbers.extend(result.rows.iter().filter_map(|row| match row.first() {
                Some(CellValue::Id(id)) => snapshot.number_of(*id),
                _ => None,
            }));
        } else {
            let pattern = class_name_regex(value)?;
            classes.extend(
                snapshot
                    .classes()
                    .filter(|class| class.name.as_deref().is_some_and(|n| pattern.is_match(n)))
                    .map(|class| class.class_obj_id),
            );
        }
    }

    if flags.contains(INCLUDE_SUBCLASSES) {
        let subclasses: Vec<ClassId> = snapshot
            .classes()
            .filter(|class| extends(snapshot, class, &classes))
            .map(|class| class.class_obj_id)
            .collect();
        classes.extend(subclasses);
    }
    if flags.contains(INCLUDE_CLASS_INSTANCE) {
        numbers.extend(classes.iter().filter_map(|&id| snapshot.number_of(id)));
    }
    add_instances(snapshot, &classes, &mut numbers);

    if flags.contains(INCLUDE_LOADED_INSTANCES) {
        let ids = snapshot.object_ids().0;
        let loaders: HashSet<u64> = numbers.iter().map(|&n| ids[n as usize]).collect();
        let loaded: HashSet<ClassId> = snapshot
            .classes()
            .filter(|class| loaders.contains(&class.class_loader_id))
            .map(|class| class.class_obj_id)
            .collect();
        numbers.extend(loaded.iter().filter_map(|&id| snapshot.number_of(id)));
        add_instances(snapshot, &loaded, &mut numbers);
    }
    Ok(ObjectSet::new(numbers))
}

/// A class name as a regular expression over the whole name. `$`, `[` and `]`
/// stand for themselves, as they are common in Java names.
fn class_name_regex(value: &str) -> Result<Regex, String> {
    let mut pattern = String::from("^(?:");
    let mut escaped = false;
    for c in value.chars() {
        if !escaped && matches!(c, '$' | '[' | ']') {
            pattern.push('\\');
        }
        escaped = !escaped && c == '\\';
        pattern.push(c);
    }
    pattern.push_str(")$");
    Regex::new(&pattern).map_err(|err| format!("'{value}' is not a class name pattern: {err}"))
}

/// Whether one of `class`'s superclasses is in `classes`.
fn extends(snapshot: &impl Snapshot, class: &ClassInfo, classes: &HashSet<ClassId>) -> bool {
    let mut current = class.super_class_id;
    // Bounded: a damaged dump can name a class as its own superclass.
    for _ in 0..snapshot.class_count() {
        if classes.contains(&current) {
            return true;
        }
        match snapshot.class(current) {
            Some(parent) => current = parent.super_class_id,
            None => break,
        }
    }
    false
}

fn add_instances(snapshot: &impl Snapshot, classes: &HashSet<ClassId>, numbers: &mut Vec<u32>) {
    if classes.is_empty() {
        return;
    }
    let count = snapshot.object_ids().0.len() as u32;
    numbers.extend((0..count).filter(|&n| classes.contains(&snapshot.class_of(n))));
}

/// What a query's rows are made from. `Snapshot` cannot be a trait object, so
/// the queries read it through this.
trait Rows {
    fn histogram(&self, input: Option<&ObjectSet>) -> Vec<Row>;
    fn list_objects(&self, input: &ObjectSet) -> Vec<Row>;
    fn dominator_tree(&self) -> Vec<Row>;
}

struct Source<'a, S> {
    snapshot: &'a S,
    dominator: &'a DominatorTree,
}

fn histogram(source: &dyn Rows, input: Option<&ObjectSet>) -> Vec<Row> {
    source.histogram(input)
}

fn list_objects(source: &dyn Rows, input: Option<&ObjectSet>) -> Vec<Row> {
    input.map_or_else(Vec::new, |set| source.list_objects(set))
}

fn dominator_tree(source: &dyn Rows, _: Option<&ObjectSet>) -> Vec<Row> {
    source.dominator_tree()
}

impl<S: Snapshot> Source<'_, S> {
    /// One object with its class and sizes, as a row under [`LIST_COLUMNS`].
    fn object_row(&self, number: u32, id: u64) -> Row {
        let snapshot = self.snapshot;
        let name = match snapshot.class(id) {
            Some(class) => format!("class {}", class.name.as_deref().unwrap_or("<unknown>")),
            None => snapshot
                .class_name(snapshot.class_of(number))
                .unwrap_or("<unknown>")
                .to_string(),
        };
        Row {
            cells: vec![
                CellValue::Id(id),
                CellValue::Str(name),
                CellValue::Int(snapshot.shallow_size(number) as i64),
                CellValue::Int(self.dominator.retained_size(id) as i64),
            ],
            of: RowOf::Object(number),
        }
    }
}

impl<S: Snapshot> Rows for Source<'_, S> {
    fn histogram(&self, input: Option<&ObjectSet>) -> Vec<Row> {
        let snapshot = self.snapshot;
        let mut by_class: HashMap<ClassId, (u64, u64)> = HashMap::new();
        let mut add = |number: u32| {
            let (objects, bytes) = by_class.entry(snapshot.class_of(number)).or_default();
            *objects += 1;
            *bytes += snapshot.shallow_size(number);
        };
        match input {
            Some(set) => set.0.iter().copied().for_each(&mut add),
            None => {
                (0..snapshot.object_ids().0.len() as u32).for_each(&mut add);
                // A class still in the heap has a row even with no instances.
                for class in snapshot.classes() {
                    if snapshot.number_of(class.class_obj_id).is_some() {
                        by_class.entry(class.class_obj_id).or_default();
                    }
                }
            }
        }

        let mut groups: Vec<(&str, ClassId, u64, u64)> = by_class
            .into_iter()
            .map(|(class, (objects, bytes))| {
                let name = snapshot.class_name(class).unwrap_or("<unknown>");
                (name, class, objects, bytes)
            })
            .collect();
        groups.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| (a.0, a.1).cmp(&(b.0, b.1))));
        groups
            .into_iter()
            .map(|(name, class, objects, bytes)| Row {
                cells: vec![
                    CellValue::Str(name.to_string()),
                    CellValue::Int(objects as i64),
                    CellValue::Int(bytes as i64),
                ],
                of: RowOf::Class(class),
            })
            .collect()
    }

    fn list_objects(&self, set: &ObjectSet) -> Vec<Row> {
        let ids = self.snapshot.object_ids().0;
        set.0
            .iter()
            .map(|&number| self.object_row(number, ids[number as usize]))
            .collect()
    }

    fn dominator_tree(&self) -> Vec<Row> {
        self.dominator
            .dominated_by(VIRTUAL_ROOT_ID)
            .filter_map(|id| Some(self.object_row(self.snapshot.number_of(id)?, id)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_query_has_help_and_a_result_type() {
        let mut seen = HashSet::new();
        for query in QUERIES {
            assert!(seen.insert(query.name), "two queries named {}", query.name);
            assert!(!query.help.is_empty(), "{} has no help", query.name);
            assert!(!query.category.is_empty(), "{} has no category", query.name);
            assert!(!query.columns.is_empty(), "{} has no columns", query.name);
            for flag in query.flags {
                assert!(!flag.help.is_empty(), "-{} has no help", flag.name);
            }
        }
    }

    #[test]
    fn a_class_name_must_match_whole_with_dollar_and_brackets_taken_literally() {
        let pattern = class_name_regex("a.b$C[]").unwrap();
        assert!(pattern.is_match("a.b$C[]"));
        assert!(!pattern.is_match("a.b$C[][]"));
        assert!(!class_name_regex("String")
            .unwrap()
            .is_match("java.lang.String"));
        assert!(class_name_regex(".*String")
            .unwrap()
            .is_match("java.lang.String"));
    }
}
