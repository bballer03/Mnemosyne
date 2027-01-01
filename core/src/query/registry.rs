//! Named queries: each declares what it accepts, and every result row stands
//! for a set of objects that another query can take.
//!
//! See docs/parity/specs/P1-07-query-registry.md, P1-06-object-set.md and
//! P1-08-result-types.md.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use regex::Regex;
use serde::Serialize;

use super::consumers::{self, Consumers};
use super::{execute_query_statement, leaks, parse_query_statement, CellValue};
use crate::graph::{retained_set, DominatorTree, VIRTUAL_ROOT_ID};
use crate::hprof::{ClassId, ClassInfo};
use crate::operation::{quiet, stop_asked, walk, OperationPhase};
use crate::snapshot::Snapshot;

use super::overview;
use super::reference_leak::{self, Merged};

/// One query: what it is called, what it takes and what it gives.
pub struct QuerySpec {
    pub name: &'static str,
    /// The menu the query is listed under.
    pub category: &'static str,
    pub help: &'static str,
    pub flags: &'static [FlagSpec],
    pub objects: Objects,
    pub columns: &'static [Column],
    /// A row can be opened into the rows under it.
    pub tree: bool,
    rows: fn(&dyn Rows, Option<&ObjectSet>) -> Vec<Row>,
}

impl QuerySpec {
    /// Whether a result of this query can be a tree, with rows to open.
    pub fn has_levels(&self) -> bool {
        self.tree || self.flags.iter().any(|flag| flag.name == BY_PACKAGE)
    }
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

/// One column of a result. The cells stay raw values until shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Column {
    pub name: &'static str,
    #[serde(rename = "type")]
    pub kind: ColumnKind,
    /// The values of different rows can be added up.
    pub total: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKind {
    Text,
    Address,
    Count,
    Bytes,
    /// A part of a whole, as [`CellValue::Share`].
    Share,
}

pub(super) const fn column(name: &'static str, kind: ColumnKind, total: bool) -> Column {
    Column { name, kind, total }
}

/// An on/off argument.
pub struct FlagSpec {
    pub name: &'static str,
    pub help: &'static str,
    pub value: FlagValue,
}

/// What an argument takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FlagValue {
    /// Nothing: it is on or off.
    Switch,
    /// A whole number, as `-name=N`.
    Number,
    /// A pattern, as `-name=TEXT`.
    Pattern,
}

/// An argument that is on or off.
const fn flag(name: &'static str, help: &'static str) -> FlagSpec {
    FlagSpec {
        name,
        help,
        value: FlagValue::Switch,
    }
}

const THRESHOLD: &str = "threshold";
const THRESHOLD_FLAGS: &[FlagSpec] = &[FlagSpec {
    name: THRESHOLD,
    help: "a suspect retains more than this percent of the heap (default 20)",
    value: FlagValue::Number,
}];

const SKIP: &str = "skip";
const SKIP_FLAGS: &[FlagSpec] = &[FlagSpec {
    name: SKIP,
    help: "the dominator named is the first whose name (X @ 0x..., class X @ 0x...) does not match this pattern (default: the JDK's packages)",
    value: FlagValue::Pattern,
}];

const INCLUDE_SUBCLASSES: &str = "include_subclasses";
const INCLUDE_CLASS_INSTANCE: &str = "include_class_instance";
const INCLUDE_LOADED_INSTANCES: &str = "include_loaded_instances";
const RETAINED: &str = "retained";
const MIN_RETAINED_SIZE: &str = "min_retained_size";
const BY_SUPERCLASS: &str = "by_superclass";
const BY_CLASS_LOADER: &str = "by_class_loader";
const BY_PACKAGE: &str = "by_package";
const BY_CLASS: &str = "by_class";

/// The flags that say what rows are grouped by.
const GROUPINGS: [&str; 4] = [BY_SUPERCLASS, BY_CLASS_LOADER, BY_PACKAGE, BY_CLASS];

/// What the bootstrap loader, which is no object, is called.
const BOOTSTRAP: &str = "<bootstrap>";

const INCLUDE_SUBCLASSES_FLAG: FlagSpec = flag(
    INCLUDE_SUBCLASSES,
    "a class name also stands for the instances of its subclasses",
);
const INCLUDE_CLASS_INSTANCE_FLAG: FlagSpec = flag(
    INCLUDE_CLASS_INSTANCE,
    "a class name also stands for the class object itself",
);
const INCLUDE_LOADED_INSTANCES_FLAG: FlagSpec = flag(
    INCLUDE_LOADED_INSTANCES,
    "a class loader also stands for the classes it defined and their instances",
);
const RETAINED_FLAG: FlagSpec = flag(
    RETAINED,
    "take the retained set: the objects and all they alone keep alive",
);

const TOP_CONSUMERS: &str = "top_consumers";
const CONSUMER_FLAGS: &[FlagSpec] = &[
    flag(BY_CLASS, "add up the biggest objects by class"),
    flag(
        BY_CLASS_LOADER,
        "add up the biggest objects by the loader of their class",
    ),
    flag(
        BY_PACKAGE,
        "a tree of packages with what their objects retain",
    ),
    FlagSpec {
        name: THRESHOLD,
        help: "list what retains more than this percent of the total (default 1)",
        value: FlagValue::Number,
    },
    INCLUDE_SUBCLASSES_FLAG,
    INCLUDE_CLASS_INSTANCE_FLAG,
    INCLUDE_LOADED_INSTANCES_FLAG,
    RETAINED_FLAG,
];

/// The columns of `top_consumers` by class and by class loader. Each of the top
/// dominators is counted in one row.
const CONSUMER_GROUP_COLUMNS: &[Column] = &[
    column("name", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("retained_size", ColumnKind::Bytes, true),
    column("retained_share", ColumnKind::Share, false),
];

const PACKAGE_COLUMNS: &[Column] = &[
    column("package", ColumnKind::Text, false),
    column("retained_size", ColumnKind::Bytes, true),
    column("retained_share", ColumnKind::Share, false),
    column("top_dominators", ColumnKind::Count, true),
];

/// The flags that change which objects the values stand for.
const SET_FLAGS: &[FlagSpec] = &[
    INCLUDE_SUBCLASSES_FLAG,
    INCLUDE_CLASS_INSTANCE_FLAG,
    INCLUDE_LOADED_INSTANCES_FLAG,
    RETAINED_FLAG,
];

const HISTOGRAM_FLAGS: &[FlagSpec] = &[
    INCLUDE_SUBCLASSES_FLAG,
    INCLUDE_CLASS_INSTANCE_FLAG,
    INCLUDE_LOADED_INSTANCES_FLAG,
    RETAINED_FLAG,
    flag(MIN_RETAINED_SIZE, "add the size each row retains at least"),
    flag(
        BY_SUPERCLASS,
        "a tree by inheritance: a class counts its subclasses' objects too",
    ),
    flag(
        BY_CLASS_LOADER,
        "a tree of class loaders and the classes each defined",
    ),
    flag(BY_PACKAGE, "a tree of packages and their classes"),
];

const HISTOGRAM_COLUMNS: &[Column] = &[
    column("class", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
];

/// The classes' retained sets overlap, so these have no total.
const HISTOGRAM_MIN_RETAINED_COLUMNS: &[Column] = &[
    column("class", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("min_retained_size", ColumnKind::Bytes, false),
];

/// `histogram -retained` under its own name.
const SHOW_RETAINED_SET: &str = "show_retained_set";

const OVERVIEW_COLUMNS: &[Column] = &[
    column("used_heap", ColumnKind::Bytes, false),
    column("objects", ColumnKind::Count, false),
    column("classes", ColumnKind::Count, false),
    column("class_loaders", ColumnKind::Count, false),
    column("gc_roots", ColumnKind::Count, false),
    column("unreachable_objects", ColumnKind::Count, false),
    column("unreachable_size", ColumnKind::Bytes, false),
    column("unreachable_fate", ColumnKind::Text, false),
    column("jvm_version", ColumnKind::Text, false),
    column("taken", ColumnKind::Text, false),
    column("identifier_size", ColumnKind::Text, false),
    column("compressed_references", ColumnKind::Text, false),
    column("heap", ColumnKind::Text, false),
];

/// What the row after the biggest objects is called.
const REMAINDER: &str = "Remainder";

/// Every query there is.
pub const QUERIES: &[QuerySpec] = &[
    QuerySpec {
        name: "heap_dump_overview",
        category: "Overview",
        help: "Say what the dump is: its sizes, counts and the JVM that wrote it",
        flags: &[],
        objects: Objects::None,
        columns: OVERVIEW_COLUMNS,
        tree: false,
        rows: heap_dump_overview,
    },
    QuerySpec {
        name: "biggest_objects",
        category: "Overview",
        help: "List the few objects that retain the most, and what is left",
        flags: &[],
        objects: Objects::None,
        columns: TREE_COLUMNS,
        tree: false,
        rows: biggest_objects,
    },
    QuerySpec {
        name: "histogram",
        category: "Overview",
        help: "Count objects and their shallow size by class, for the whole heap or a set",
        flags: HISTOGRAM_FLAGS,
        objects: Objects::Optional,
        columns: HISTOGRAM_COLUMNS,
        tree: false,
        rows: histogram,
    },
    QuerySpec {
        name: "list_objects",
        category: "Objects",
        help: "List the objects of a set with their shallow and retained sizes",
        flags: SET_FLAGS,
        objects: Objects::Required,
        columns: LIST_COLUMNS,
        tree: false,
        rows: list_objects,
    },
    QuerySpec {
        name: SHOW_RETAINED_SET,
        category: "Dominators",
        help: "Count by class what would be freed if a set of objects went away",
        flags: SET_FLAGS,
        objects: Objects::Required,
        columns: HISTOGRAM_COLUMNS,
        tree: false,
        rows: histogram,
    },
    QuerySpec {
        name: "dominator_tree",
        category: "Dominators",
        help: "List the objects no other object dominates, largest retained first",
        flags: &[],
        objects: Objects::None,
        columns: TREE_COLUMNS,
        tree: true,
        rows: dominator_tree,
    },
    QuerySpec {
        name: TOP_CONSUMERS,
        category: "Leaks",
        help: "List what retains the most: objects, classes, class loaders or packages",
        flags: CONSUMER_FLAGS,
        objects: Objects::Optional,
        columns: TREE_COLUMNS,
        tree: false,
        rows: top_consumers,
    },
    QuerySpec {
        name: "find_leaks",
        category: "Leaks",
        help: "List the leak suspects: what retains most of the heap and where it piles up",
        flags: THRESHOLD_FLAGS,
        objects: Objects::None,
        columns: LEAK_COLUMNS,
        tree: false,
        rows: find_leaks,
    },
    QuerySpec {
        name: "reference_leak",
        category: "Leaks",
        help:
            "List references whose referent they keep alive themselves, so that it is never cleared",
        flags: SET_FLAGS,
        objects: Objects::Required,
        columns: reference_leak::COLUMNS,
        tree: true,
        rows: reference_leaks,
    },
    QuerySpec {
        name: "big_drops_in_dominator_tree",
        category: "Leaks",
        help: "List where a large structure splits into many small parts",
        flags: SKIP_FLAGS,
        objects: Objects::None,
        columns: DROP_COLUMNS,
        tree: true,
        rows: big_drops,
    },
];

const DROP_COLUMNS: &[Column] = &[
    column("accumulation_point", ColumnKind::Address, false),
    column("accumulation_class", ColumnKind::Text, false),
    column("retained_size", ColumnKind::Bytes, true),
    column("children", ColumnKind::Count, true),
    column("dominator", ColumnKind::Address, false),
    column("dominator_class", ColumnKind::Text, false),
    column("dominator_retained_size", ColumnKind::Bytes, false),
];

const LEAK_COLUMNS: &[Column] = &[
    column("suspect", ColumnKind::Text, false),
    column("address", ColumnKind::Address, false),
    column("objects", ColumnKind::Count, true),
    column("retained_size", ColumnKind::Bytes, true),
    column("retained_share", ColumnKind::Share, false),
    column("accumulation_point", ColumnKind::Address, false),
    column("accumulation_class", ColumnKind::Text, false),
    column("accumulation_retained_size", ColumnKind::Bytes, false),
    column("accumulation_share", ColumnKind::Share, false),
];

/// The retained sizes of any set of objects overlap, so they have no total.
const LIST_COLUMNS: &[Column] = &[
    column("address", ColumnKind::Address, false),
    column("class", ColumnKind::Text, false),
    column("shallow_size", ColumnKind::Bytes, true),
    column("retained_size", ColumnKind::Bytes, false),
];

/// The rows of one level of the tree retain different objects. `retained_share`
/// is the retained size out of the whole heap's size.
const TREE_COLUMNS: &[Column] = &[
    column("address", ColumnKind::Address, false),
    column("class", ColumnKind::Text, false),
    column("shallow_size", ColumnKind::Bytes, true),
    column("retained_size", ColumnKind::Bytes, true),
    column("retained_share", ColumnKind::Share, false),
];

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
#[derive(Debug, Clone)]
pub(super) enum RowOf {
    Object(u32),
    Class(ClassId),
    Group(Arc<Group>),
    Section(Arc<Section>),
    /// An object with its rows already found.
    Node(u32, Arc<Vec<Row>>),
    /// Objects at one place of merged paths; the places under it are found
    /// when asked for, so a long path is no deep structure.
    Paths(Arc<Merged>, Arc<Vec<u32>>),
}

/// A row that stands for objects found when it was made.
#[derive(Debug)]
pub(super) struct Section {
    pub what: String,
    pub set: ObjectSet,
    /// The rows under it in a tree.
    pub rows: Vec<Row>,
}

/// A row of a grouped histogram with rows under it.
#[derive(Debug)]
pub(super) struct Group {
    /// What the row stands for, as [`Selection::description`] says it.
    what: String,
    /// The class whose own objects the row counts besides its rows'.
    own: Option<ClassId>,
    rows: Vec<Row>,
}

/// The classes counted by a row of a histogram.
fn classes_under(row: &Row) -> HashSet<ClassId> {
    let (mut classes, mut rows) = (HashSet::new(), vec![row]);
    while let Some(row) = rows.pop() {
        match &row.of {
            RowOf::Class(class) => {
                classes.insert(*class);
            }
            RowOf::Group(group) => {
                classes.extend(group.own);
                rows.extend(&group.rows);
            }
            RowOf::Object(_) | RowOf::Section(_) | RowOf::Node(..) | RowOf::Paths(..) => {}
        }
    }
    classes
}

/// Histogram rows in their order: largest shallow size first, then by name.
fn largest_first(rows: &mut [Row]) {
    rows.sort_by(|a, b| {
        number(&b.cells[2])
            .partial_cmp(&number(&a.cells[2]))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| text(&a.cells[0]).cmp(&text(&b.cells[0])))
    });
}

/// The row over `rows`, counting `own`'s objects too.
fn group_row(name: String, what: String, own: Option<Row>, mut rows: Vec<Row>) -> Row {
    let (mut objects, mut bytes) = (0, 0);
    for row in rows.iter().chain(&own) {
        if let [_, CellValue::Int(n), CellValue::Int(size)] = row.cells[..] {
            objects += n;
            bytes += size;
        }
    }
    largest_first(&mut rows);
    let own = own.and_then(|row| match row.of {
        RowOf::Class(class) => Some(class),
        _ => None,
    });
    Row {
        cells: vec![
            CellValue::Str(name),
            CellValue::Int(objects),
            CellValue::Int(bytes),
        ],
        of: RowOf::Group(Arc::new(Group { what, own, rows })),
    }
}

/// Class rows as a tree of packages. The names share their first `from` bytes.
fn by_package(classes: Vec<Row>, from: usize) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut packages: HashMap<String, Vec<Row>> = HashMap::new();
    for row in classes {
        let name = text(&row.cells[0]);
        match name[from..].find('.') {
            Some(dot) => packages
                .entry(name[..from + dot].to_string())
                .or_default()
                .push(row),
            None => rows.push(row),
        }
    }
    for (package, classes) in packages {
        let below = by_package(classes, package.len() + 1);
        let what = format!("instances of the classes in package {package}");
        rows.push(group_row(package, what, None, below));
    }
    largest_first(&mut rows);
    rows
}

#[derive(Debug, Clone)]
pub struct Row {
    pub cells: Vec<CellValue>,
    pub(super) of: RowOf,
}

/// The set a row stands for, told before any query runs on it.
#[derive(Debug, Clone, Serialize)]
pub struct Selection {
    pub objects: usize,
    /// What the set is, such as "instances of java.lang.String".
    pub description: String,
    /// The query and the row, from 1, that it was taken from.
    pub query: &'static str,
    pub row: usize,
    /// An OQL select of exactly these objects, ending in `;` so that it is a
    /// value of [`run_query`]. `None` where the language has none.
    pub oql: Option<String>,
}

/// The answer to one query.
pub struct QueryTable {
    /// The query's name.
    query: &'static str,
    pub columns: &'static [Column],
    pub tree: bool,
    pub rows: Vec<Row>,
    /// The set the query ran on; `None` is the whole heap.
    input: Option<ObjectSet>,
}

/// How to sort and filter the rows of a result, as the user wrote it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Arrange {
    /// `column`, `column:asc` or `column:desc`. Numbers sort descending and
    /// text ascending, ignoring case, unless the direction is given.
    pub sort: Option<String>,
    /// `column=criteria`, at most one for each column.
    pub filters: Vec<String>,
}

/// The column `name` stands for: its name, or `#` and its number from 0.
fn column_at(columns: &[Column], name: &str) -> Result<usize, String> {
    match name.strip_prefix('#') {
        Some(number) => number.parse().ok().filter(|&at| at < columns.len()),
        None => columns.iter().position(|column| column.name == name),
    }
    .ok_or_else(|| {
        let names: Vec<_> = columns.iter().map(|column| column.name).collect();
        format!("no column '{name}'; there are: {}", names.join(", "))
    })
}

/// A cell as a number; `None` if it is not one.
fn number(cell: &CellValue) -> Option<f64> {
    match *cell {
        CellValue::Int(value) => Some(value as f64),
        CellValue::Share(part, whole) => Some(part as f64 / whole.max(1) as f64),
        _ => None,
    }
}

/// A cell of a text or address column as it is shown.
fn text(cell: &CellValue) -> String {
    match cell {
        CellValue::Str(value) => value.clone(),
        CellValue::Id(id) => format!("0x{id:08X}"),
        _ => String::new(),
    }
}

/// What one column's values must be.
enum Filter {
    /// Found anywhere in the text.
    Text(Regex),
    /// From `low` to `high`, both included unless `open`; `invert` keeps the
    /// numbers outside, and `keep_empty` says what happens to a cell with none.
    Number {
        low: f64,
        high: f64,
        open: bool,
        invert: bool,
        keep_empty: bool,
    },
}

impl Filter {
    /// `n`, `>n`, `>=n`, `<n`, `<=n`, `!=n`, `<>n`, `lo..hi`, `lo..` or
    /// `..hi`; `!` or `U\` before a number or range inverts it. A share takes a
    /// fraction, or a percentage ending in `%`.
    fn parse(kind: ColumnKind, criteria: &str) -> Result<Self, String> {
        if matches!(kind, ColumnKind::Text | ColumnKind::Address) {
            return Regex::new(criteria)
                .map(Self::Text)
                .map_err(|err| format!("'{criteria}' is not a regular expression: {err}"));
        }
        let bad = || format!("'{criteria}' is not a number filter, such as >10, 5..20 or !=0");
        let value = |written: &str| {
            let (written, scale) = match written.strip_suffix('%') {
                Some(percent) if kind == ColumnKind::Share => (percent, 100.0),
                _ => (written, 1.0),
            };
            written
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .map(|n| n / scale)
                .ok_or_else(bad)
        };
        let mut rest = criteria.trim();
        let (mut invert, mut keep_empty) = (false, false);
        if let Some(inner) = rest.strip_prefix("U\\") {
            (rest, invert) = (inner, true);
        } else if !rest.starts_with("!=") {
            if let Some(inner) = rest.strip_prefix('!') {
                (rest, invert, keep_empty) = (inner, true, true);
            }
        }
        let (mut low, mut high, mut open) = (f64::NEG_INFINITY, f64::INFINITY, false);
        if let Some(n) = rest.strip_prefix(">=") {
            low = value(n)?;
        } else if let Some(n) = rest.strip_prefix("<=") {
            high = value(n)?;
        } else if let Some(n) = rest.strip_prefix("!=").or_else(|| rest.strip_prefix("<>")) {
            low = value(n)?;
            (high, invert) = (low, !invert);
        } else if let Some(n) = rest.strip_prefix('>') {
            (low, open) = (value(n)?, true);
        } else if let Some(n) = rest.strip_prefix('<') {
            (high, open) = (value(n)?, true);
        } else if let Some((from, to)) = rest.split_once("..") {
            if from.is_empty() && to.is_empty() {
                return Err(bad());
            }
            if !from.is_empty() {
                low = value(from)?;
            }
            if !to.is_empty() {
                high = value(to)?;
            }
        } else {
            low = value(rest)?;
            high = low;
        }
        Ok(Self::Number {
            low,
            high,
            open,
            invert,
            keep_empty,
        })
    }

    fn keeps(&self, cell: &CellValue) -> bool {
        match *self {
            Self::Text(ref pattern) => pattern.is_match(&text(cell)),
            Self::Number {
                low,
                high,
                open,
                invert,
                keep_empty,
            } => match number(cell) {
                Some(n) => {
                    let inside = if open {
                        n > low && n < high
                    } else {
                        n >= low && n <= high
                    };
                    inside != invert
                }
                None => keep_empty,
            },
        }
    }
}

/// An [`Arrange`] read for one table's columns.
struct Ordered {
    filters: Vec<(usize, Filter)>,
    /// The column, whether it holds words, and whether it descends.
    sort: Option<(usize, bool, bool)>,
}

impl Ordered {
    fn parse(columns: &[Column], arrange: &Arrange) -> Result<Self, String> {
        let mut filters: Vec<(usize, Filter)> = Vec::new();
        for filter in &arrange.filters {
            let (name, criteria) = filter
                .split_once('=')
                .ok_or_else(|| format!("'{filter}' is not column=criteria"))?;
            let at = column_at(columns, name)?;
            if filters.iter().any(|&(other, _)| other == at) {
                return Err(format!("two filters for column '{name}'"));
            }
            filters.push((at, Filter::parse(columns[at].kind, criteria)?));
        }
        let sort = match &arrange.sort {
            Some(sort) => {
                let (name, direction) = match sort.split_once(':') {
                    Some((name, direction)) => (name, Some(direction)),
                    None => (sort.as_str(), None),
                };
                let at = column_at(columns, name)?;
                let words = matches!(columns[at].kind, ColumnKind::Text | ColumnKind::Address);
                let descending = match direction {
                    Some("asc") => false,
                    Some("desc") => true,
                    None => !words,
                    Some(other) => return Err(format!("'{other}' is not asc or desc")),
                };
                Some((at, words, descending))
            }
            None => None,
        };
        Ok(Self { filters, sort })
    }

    fn keeps(&self, row: &Row) -> bool {
        self.filters
            .iter()
            .all(|(at, filter)| filter.keeps(&row.cells[*at]))
    }

    /// Sort `items`, which are rows or places in `rows`. Both sorts are
    /// stable, so equal rows stay in the query's order.
    fn sort<T: Placed>(&self, items: &mut [T], rows: &[Row]) {
        match self.sort {
            Some((at, true, descending)) => {
                items.sort_by_cached_key(|item| text(&item.row(rows).cells[at]).to_lowercase());
                if descending {
                    items.reverse();
                }
            }
            Some((at, false, descending)) => items.sort_by(|a, b| {
                let order = number(&a.row(rows).cells[at])
                    .partial_cmp(&number(&b.row(rows).cells[at]))
                    .unwrap_or(std::cmp::Ordering::Equal);
                if descending {
                    order.reverse()
                } else {
                    order
                }
            }),
            None => {}
        }
    }
}

/// What [`Ordered`] can sort: a row, or its place in a table's rows.
trait Placed {
    fn row<'a>(&'a self, rows: &'a [Row]) -> &'a Row;
}

impl Placed for Row {
    fn row<'a>(&'a self, _: &'a [Row]) -> &'a Row {
        self
    }
}

impl Placed for u32 {
    fn row<'a>(&'a self, rows: &'a [Row]) -> &'a Row {
        &rows[*self as usize]
    }
}

/// Some rows of a table, and what comes after them.
pub struct Page<'a> {
    pub rows: &'a [Row],
    /// Rows after these.
    pub more: usize,
    /// The sums of the totalled columns over those `more` rows.
    pub more_totals: Vec<(&'static str, i64)>,
}

impl QueryTable {
    /// At most `limit` rows, after the first `offset`.
    pub fn page(&self, offset: usize, limit: usize) -> Page<'_> {
        let start = offset.min(self.rows.len());
        let end = start.saturating_add(limit).min(self.rows.len());
        let after = &self.rows[end..];
        Page {
            rows: &self.rows[start..end],
            more: after.len(),
            more_totals: if after.is_empty() {
                Vec::new()
            } else {
                self.sums(after)
            },
        }
    }

    /// The sums of the totalled columns over all rows.
    pub fn totals(&self) -> Vec<(&'static str, i64)> {
        self.sums(&self.rows)
    }

    /// The sums of the totalled columns over `rows` of this table.
    pub fn sums<'a>(
        &self,
        rows: impl IntoIterator<Item = &'a Row, IntoIter: Clone>,
    ) -> Vec<(&'static str, i64)> {
        let rows = rows.into_iter();
        self.columns
            .iter()
            .enumerate()
            .filter(|(_, column)| column.total)
            .map(|(at, column)| {
                let sum = rows.clone().filter_map(|row| match row.cells[at] {
                    CellValue::Int(value) => Some(value),
                    _ => None,
                });
                (column.name, sum.sum())
            })
            .collect()
    }

    /// Drop the rows the filters do not keep and sort the rest. A bad column or
    /// filter changes nothing.
    pub fn arrange(&mut self, arrange: &Arrange) -> Result<(), String> {
        let ordering = Ordered::parse(self.columns, arrange)?;
        self.rows.retain(|row| !stop_asked() && ordering.keeps(row));
        ordering.sort(&mut self.rows, &[]);
        Ok(())
    }

    /// The places in `rows` of what [`Self::arrange`] would leave, in its
    /// order. The table stays as it is.
    pub fn order(&self, arrange: &Arrange) -> Result<Vec<u32>, String> {
        let ordering = Ordered::parse(self.columns, arrange)?;
        let mut order: Vec<u32> = (0..self.rows.len() as u32)
            .take_while(|_| !stop_asked())
            .filter(|&at| ordering.keeps(&self.rows[at as usize]))
            .collect();
        ordering.sort(&mut order, &self.rows);
        Ok(order)
    }

    /// The rows under `row` of a tree, not arranged.
    pub fn below(
        &self,
        row: &Row,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
    ) -> Result<QueryTable, String> {
        if !self.tree {
            return Err("this result is not a tree".to_string());
        }
        let source = Source {
            snapshot,
            dominator,
            threshold: None,
            skip: None,
            part: None,
        };
        let rows = match &row.of {
            &RowOf::Object(parent) => {
                source.dominator_level(snapshot.object_ids().0[parent as usize])
            }
            RowOf::Group(group) => group.rows.clone(),
            RowOf::Node(_, rows) => rows.to_vec(),
            RowOf::Section(section) => section.rows.clone(),
            RowOf::Paths(merged, nodes) => merged.rows_under(snapshot, merged, nodes),
            RowOf::Class(_) => Vec::new(),
        };
        Ok(QueryTable {
            query: self.query,
            columns: self.columns,
            tree: self.tree,
            rows,
            input: self.input.clone(),
        })
    }

    /// Whether `row` of a tree has rows under it.
    pub fn has_children(
        &self,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
        row: &Row,
    ) -> bool {
        match &row.of {
            RowOf::Object(number) if self.tree => {
                let id = snapshot.object_ids().0[*number as usize];
                dominator.dominated_by(id).len() > 0
            }
            RowOf::Group(group) => !group.rows.is_empty(),
            RowOf::Node(_, rows) => !rows.is_empty(),
            RowOf::Section(section) => !section.rows.is_empty(),
            RowOf::Paths(merged, nodes) => merged.has_rows_under(nodes),
            _ => false,
        }
    }

    /// What row `number` (from 1) stands for.
    pub fn selection(&self, snapshot: &impl Snapshot, number: usize) -> Result<Selection, String> {
        let row = row_at(self, number)?;
        let objects = self.objects(snapshot, row).0.len();
        let (description, oql) = match &row.of {
            RowOf::Group(group) => (group.what.clone(), None),
            RowOf::Section(section) => (section.what.clone(), None),
            RowOf::Paths(..) => (
                "objects on the paths to the leaking referents".to_string(),
                None,
            ),
            &RowOf::Object(at) | &RowOf::Node(at, _) => {
                let id = snapshot.object_ids().0[at as usize];
                let (kind, name) = match snapshot.class(id) {
                    Some(class) => ("class ", class.name.as_deref()),
                    None => ("", snapshot.class_name(snapshot.class_of(at))),
                };
                let name = name.unwrap_or("<unknown>");
                let oql = snapshot
                    .class_name(snapshot.class_of(at))
                    .and_then(select_from)
                    .map(|select| format!("{select} WHERE @objectId = {id};"));
                (format!("{kind}{name} @ 0x{id:08X}"), oql)
            }
            &RowOf::Class(class) => {
                let name = snapshot.class_name(class);
                // A select by name takes every instance of every class of that
                // name, so it is this set only if the row holds them all.
                let oql = name
                    .filter(|name| {
                        let named: HashSet<ClassId> = snapshot
                            .classes()
                            .filter(|c| c.name.as_deref() == Some(*name))
                            .map(|c| c.class_obj_id)
                            .collect();
                        let count = (0..snapshot.object_ids().0.len() as u32)
                            .filter(|&n| named.contains(&snapshot.class_of(n)))
                            .count();
                        count == objects
                    })
                    .and_then(select_from)
                    .map(|select| format!("{select};"));
                let name = name.unwrap_or("<unknown>");
                let among = if self.input.is_some() && oql.is_none() {
                    " among the query's objects"
                } else {
                    ""
                };
                (format!("instances of {name}{among}"), oql)
            }
        };
        Ok(Selection {
            objects,
            description,
            query: self.query,
            row: number,
            oql,
        })
    }

    /// The objects `row` stands for.
    pub fn objects(&self, snapshot: &impl Snapshot, row: &Row) -> ObjectSet {
        self.objects_of(snapshot, [row])
    }

    /// The objects that any of `rows` of this table or its levels stands for.
    pub fn objects_of<'a>(
        &self,
        snapshot: &impl Snapshot,
        rows: impl IntoIterator<Item = &'a Row>,
    ) -> ObjectSet {
        let (mut numbers, mut classes) = (Vec::new(), HashSet::new());
        for row in rows {
            match &row.of {
                &RowOf::Object(number) | &RowOf::Node(number, _) => numbers.push(number),
                RowOf::Section(section) => numbers.extend(&section.set.0),
                RowOf::Paths(_, nodes) => numbers.extend(nodes.iter()),
                _ => classes.extend(classes_under(row)),
            }
        }
        if !classes.is_empty() {
            let member = |&number: &u32| classes.contains(&snapshot.class_of(number));
            match &self.input {
                Some(set) => numbers.extend(set.0.iter().copied().filter(member)),
                None => numbers.extend((0..snapshot.object_ids().0.len() as u32).filter(member)),
            }
        }
        ObjectSet::new(numbers)
    }
}

/// `SELECT * FROM` a class by its exact name; `None` if the name cannot be
/// quoted or would be read as a pattern.
fn select_from(name: &str) -> Option<String> {
    let quote = ['"', '\''].into_iter().find(|&q| !name.contains(q))?;
    (!name.contains('*')).then(|| format!("SELECT * FROM {quote}{name}{quote}"))
}

/// `list_objects` of a set already at hand, such as the one a row stands for.
fn list_set(set: ObjectSet, snapshot: &impl Snapshot, dominator: &DominatorTree) -> QueryTable {
    let source = Source {
        snapshot,
        dominator,
        threshold: None,
        skip: None,
        part: None,
    };
    QueryTable {
        query: "list_objects",
        columns: LIST_COLUMNS,
        tree: false,
        rows: source.list_objects(&set),
        input: Some(set),
    }
}

fn row_at(table: &QueryTable, number: usize) -> Result<&Row, String> {
    number
        .checked_sub(1)
        .and_then(|at| table.rows.get(at))
        .ok_or_else(|| format!("no row {number}: there are {}", table.rows.len()))
}

/// The level under a row of a tree. `path` holds one row number (from 1) for
/// each level, starting at `table`; an empty path leaves the table as it is.
/// Each level is arranged like `table` was, so row numbers are as shown.
pub fn expand(
    mut table: QueryTable,
    path: &[usize],
    arrange: &Arrange,
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
) -> Result<QueryTable, String> {
    if !path.is_empty() && !table.tree {
        return Err("this result is not a tree".to_string());
    }
    for &number in path {
        table = table.below(row_at(&table, number)?, snapshot, dominator)?;
        table.arrange(arrange)?;
    }
    Ok(table)
}

/// `list_objects` of what row `number` (from 1) of `table` stands for.
pub fn open_row(
    table: &QueryTable,
    number: usize,
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
) -> Result<QueryTable, String> {
    let row = row_at(table, number)?;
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
    run_query_on(command, None, snapshot, dominator)
}

/// [`run_query`] with `given` objects, such as those of selected rows, joined
/// to the values' objects.
pub fn run_query_on(
    command: &[String],
    given: Option<ObjectSet>,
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
    let mut threshold = None;
    let mut skip = None;
    for argument in arguments {
        match argument.strip_prefix('-') {
            Some(flag) => {
                let (flag, number) = match flag.split_once('=') {
                    Some((flag, number)) => (flag, Some(number)),
                    None => (flag, None),
                };
                let spec = query
                    .flags
                    .iter()
                    .find(|spec| spec.name == flag)
                    .ok_or_else(|| format!("query '{name}' has no argument '{flag}'"))?;
                match (spec.value, number) {
                    (FlagValue::Switch, None) => {
                        flags.insert(flag);
                    }
                    (FlagValue::Switch, Some(_)) => return Err(format!("-{flag} takes no value")),
                    (FlagValue::Number, Some(number)) => {
                        let percent = number.parse().ok().filter(|p| (1..=100).contains(p));
                        threshold = Some(percent.ok_or_else(|| {
                            format!("-{flag} takes a whole number from 1 to 100, not '{number}'")
                        })?);
                    }
                    (FlagValue::Number, None) => {
                        return Err(format!("-{flag} takes a number: -{flag}=N"));
                    }
                    (FlagValue::Pattern, Some(pattern)) => {
                        skip = Some(class_name_regex(pattern)?);
                    }
                    (FlagValue::Pattern, None) => {
                        return Err(format!("-{flag} takes a pattern: -{flag}=TEXT"));
                    }
                }
            }
            None => values.push(argument.as_str()),
        }
    }
    let no_objects = values.is_empty() && given.is_none();
    if !no_objects && query.objects == Objects::None {
        return Err(format!("query '{name}' takes no objects"));
    }
    if no_objects && query.objects == Objects::Required {
        return Err(format!(
            "query '{name}' needs objects: class names, addresses or OQL selects"
        ));
    }

    let groupings: Vec<&str> = GROUPINGS
        .into_iter()
        .filter(|&grouping| flags.contains(grouping))
        .collect();
    if groupings.len() > 1 {
        return Err("group the rows one way at a time".to_string());
    }
    if !groupings.is_empty() && flags.contains(MIN_RETAINED_SIZE) {
        return Err(format!(
            "-{MIN_RETAINED_SIZE} is not available for grouped rows"
        ));
    }
    if query.name == SHOW_RETAINED_SET {
        flags.insert(RETAINED);
    }
    let input = if no_objects {
        None
    } else {
        let given = given.map_or_else(Vec::new, |set| set.0);
        Some(object_set(given, &values, &flags, snapshot, dominator)?)
    };
    let source = Source {
        snapshot,
        dominator,
        threshold,
        skip,
        part: groupings.first().copied(),
    };
    let mut columns = query.columns;
    if query.name == TOP_CONSUMERS {
        columns = match source.part {
            Some(BY_PACKAGE) => PACKAGE_COLUMNS,
            Some(_) => CONSUMER_GROUP_COLUMNS,
            None => columns,
        };
    }
    let mut rows = (query.rows)(&source, input.as_ref());
    if flags.contains(MIN_RETAINED_SIZE) {
        columns = HISTOGRAM_MIN_RETAINED_COLUMNS;
        source.add_min_retained_sizes(&mut rows, input.as_ref());
    }
    // `top_consumers` makes its groups itself; only its packages are a tree.
    let tree = if query.name == TOP_CONSUMERS {
        source.part == Some(BY_PACKAGE)
    } else if let Some(&grouping) = groupings.first() {
        rows = source.group(rows, grouping);
        true
    } else {
        query.tree
    };
    Ok(QueryTable {
        query: query.name,
        columns,
        tree,
        rows,
        input,
    })
}

fn object_set(
    mut numbers: Vec<u32>,
    values: &[&str],
    flags: &HashSet<&str>,
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
) -> Result<ObjectSet, String> {
    let mut classes: HashSet<ClassId> = HashSet::new();
    // Each select walks the heap: with several, their counts would go back.
    let _scans = (values.len() > 1).then(quiet);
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
    let set = ObjectSet::new(numbers);
    Ok(if flags.contains(RETAINED) {
        ObjectSet(retained_set(snapshot, &set.0))
    } else {
        set
    })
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
    numbers.extend(
        (0..count)
            .take_while(|_| !stop_asked())
            .filter(|&n| classes.contains(&snapshot.class_of(n))),
    );
}

/// What a query's rows are made from. `Snapshot` cannot be a trait object, so
/// the queries read it through this.
trait Rows {
    fn histogram(&self, input: Option<&ObjectSet>) -> Vec<Row>;
    fn list_objects(&self, input: &ObjectSet) -> Vec<Row>;
    fn dominator_tree(&self) -> Vec<Row>;
    fn top_consumers(&self, input: Option<&ObjectSet>) -> Vec<Row>;
    fn find_leaks(&self) -> Vec<Row>;
    fn big_drops(&self) -> Vec<Row>;
    fn reference_leaks(&self, input: &ObjectSet) -> Vec<Row>;
    fn heap_dump_overview(&self) -> Vec<Row>;
    fn biggest_objects(&self) -> Vec<Row>;
}

struct Source<'a, S> {
    snapshot: &'a S,
    dominator: &'a DominatorTree,
    /// `-threshold`, if given.
    threshold: Option<u32>,
    /// `-skip`, if given.
    skip: Option<Regex>,
    /// The grouping flag, if one is given.
    part: Option<&'a str>,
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

fn top_consumers(source: &dyn Rows, input: Option<&ObjectSet>) -> Vec<Row> {
    source.top_consumers(input)
}

fn find_leaks(source: &dyn Rows, _: Option<&ObjectSet>) -> Vec<Row> {
    source.find_leaks()
}

fn big_drops(source: &dyn Rows, _: Option<&ObjectSet>) -> Vec<Row> {
    source.big_drops()
}

fn reference_leaks(source: &dyn Rows, input: Option<&ObjectSet>) -> Vec<Row> {
    input.map_or_else(Vec::new, |set| source.reference_leaks(set))
}

fn heap_dump_overview(source: &dyn Rows, _: Option<&ObjectSet>) -> Vec<Row> {
    source.heap_dump_overview()
}

fn biggest_objects(source: &dyn Rows, _: Option<&ObjectSet>) -> Vec<Row> {
    source.biggest_objects()
}

/// What the class loader at `id` is called: 0 is the bootstrap loader.
pub(super) fn loader_name(snapshot: &impl Snapshot, id: u64) -> String {
    match snapshot.number_of(id).filter(|_| id != 0) {
        Some(number) => {
            let class = snapshot.class_name(snapshot.class_of(number));
            format!("{} @ 0x{id:08X}", class.unwrap_or("<unknown>"))
        }
        None if id == 0 => BOOTSTRAP.to_string(),
        None => format!("<unknown> @ 0x{id:08X}"),
    }
}

/// A row that stands for no object.
fn plain_row(what: &str, cells: Vec<CellValue>) -> Row {
    Row {
        cells,
        of: RowOf::Group(Arc::new(Group {
            what: what.to_string(),
            own: None,
            rows: Vec::new(),
        })),
    }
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

impl<S: Snapshot> Source<'_, S> {
    /// Add to histogram rows what each retains at least. In the histogram of
    /// the whole heap a class's row counts its class object with its objects,
    /// as MAT's does; in that of a set, only the set's objects.
    fn add_min_retained_sizes(&self, rows: &mut [Row], input: Option<&ObjectSet>) {
        let groups: HashMap<ClassId, usize> = rows
            .iter()
            .enumerate()
            .filter_map(|(at, row)| match row.of {
                RowOf::Class(class) => Some((class, at)),
                RowOf::Object(_)
                | RowOf::Group(_)
                | RowOf::Section(_)
                | RowOf::Node(..)
                | RowOf::Paths(..) => None,
            })
            .collect();
        let ids = self.snapshot.object_ids().0;
        let sizes = self.dominator.min_retained_sizes(rows.len(), |number| {
            let own = input
                .is_none_or(|set| set.0.binary_search(&number).is_ok())
                .then(|| groups.get(&self.snapshot.class_of(number)).copied())
                .flatten();
            // The row of the class that this object is, if it has one.
            let class = match input {
                None => groups.get(&ids[number as usize]).copied(),
                Some(_) => None,
            };
            [own, class.filter(|&class| Some(class) != own)]
        });
        for (row, size) in rows.iter_mut().zip(sizes) {
            row.cells.push(CellValue::Int(size as i64));
        }
    }

    /// Turn the class rows of a histogram into the tree `grouping` names.
    fn group(&self, classes: Vec<Row>, grouping: &str) -> Vec<Row> {
        match grouping {
            BY_PACKAGE => by_package(classes, 0),
            BY_CLASS_LOADER => self.by_class_loader(classes),
            _ => self.by_superclass(classes),
        }
    }

    fn by_class_loader(&self, classes: Vec<Row>) -> Vec<Row> {
        let mut loaders: HashMap<u64, Vec<Row>> = HashMap::new();
        for row in classes {
            let loader = match row.of {
                RowOf::Class(class) => self.snapshot.class(class).map(|c| c.class_loader_id),
                _ => None,
            };
            loaders.entry(loader.unwrap_or(0)).or_default().push(row);
        }
        let mut rows: Vec<Row> = loaders
            .into_iter()
            .map(|(id, classes)| {
                let name = loader_name(self.snapshot, id);
                let what = format!("instances of the classes defined by {name}");
                group_row(name, what, None, classes)
            })
            .collect();
        largest_first(&mut rows);
        rows
    }

    /// Each class under its superclass, which is there even if none of the
    /// objects are its own.
    fn by_superclass(&self, classes: Vec<Row>) -> Vec<Row> {
        let snapshot = self.snapshot;
        let superclass = |class: ClassId| {
            let above = snapshot.class(class)?.super_class_id;
            snapshot.class(above).map(|_| above)
        };
        let mut own: HashMap<ClassId, Row> = classes
            .into_iter()
            .filter_map(|row| match row.of {
                RowOf::Class(class) => Some((class, row)),
                _ => None,
            })
            .collect();

        let mut parents: HashMap<ClassId, Option<ClassId>> = HashMap::new();
        for &class in own.keys() {
            let (mut current, mut chain) = (class, HashSet::new());
            while !parents.contains_key(&current) {
                chain.insert(current);
                // A damaged dump can name a class as its own superclass.
                let above = superclass(current).filter(|above| !chain.contains(above));
                parents.insert(current, above);
                match above {
                    Some(above) => current = above,
                    None => break,
                }
            }
        }

        // Rows are made from the bottom up: a class after all its subclasses.
        let mut waiting: HashMap<ClassId, usize> = HashMap::new();
        for &above in parents.values().flatten() {
            *waiting.entry(above).or_default() += 1;
        }
        let mut ready: Vec<ClassId> = parents
            .keys()
            .copied()
            .filter(|class| !waiting.contains_key(class))
            .collect();
        ready.sort_unstable();
        let mut below: HashMap<ClassId, Vec<Row>> = HashMap::new();
        let mut top = Vec::new();
        while let Some(class) = ready.pop() {
            let name = snapshot.class_name(class).unwrap_or("<unknown>");
            let row = match below.remove(&class) {
                Some(rows) => {
                    let what = format!("instances of {name} and its subclasses");
                    group_row(name.to_string(), what, own.remove(&class), rows)
                }
                None => match own.remove(&class) {
                    Some(row) => row,
                    None => continue,
                },
            };
            match parents[&class] {
                Some(above) => {
                    below.entry(above).or_default().push(row);
                    let left = waiting.entry(above).or_default();
                    *left -= 1;
                    if *left == 0 {
                        ready.push(above);
                    }
                }
                None => top.push(row),
            }
        }
        largest_first(&mut top);
        top
    }

    /// The objects `parent` immediately dominates, as tree rows.
    fn dominator_level(&self, parent: u64) -> Vec<Row> {
        // The top level's retained sizes add up to the whole heap.
        let heap: u64 = self
            .dominator
            .dominated_by(VIRTUAL_ROOT_ID)
            .map(|id| self.dominator.retained_size(id))
            .sum();
        self.dominator
            .dominated_by(parent)
            .take_while(|_| !stop_asked())
            .filter_map(|id| {
                let mut row = self.object_row(self.snapshot.number_of(id)?, id);
                let retained = self.dominator.retained_size(id);
                row.cells.push(CellValue::Share(retained, heap));
                Some(row)
            })
            .collect()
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
            Some(set) => set
                .0
                .iter()
                .copied()
                .take_while(|_| !stop_asked())
                .for_each(&mut add),
            None => {
                let count = snapshot.object_ids().0.len() as u32;
                walk(OperationPhase::Analyzing, "objects", 0..count).for_each(&mut add);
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
        walk(OperationPhase::Rendering, "rows", set.0.iter())
            .map(|&number| self.object_row(number, ids[number as usize]))
            .collect()
    }

    fn dominator_tree(&self) -> Vec<Row> {
        self.dominator_level(VIRTUAL_ROOT_ID)
    }

    fn top_consumers(&self, input: Option<&ObjectSet>) -> Vec<Row> {
        let percent = self.threshold.unwrap_or(consumers::THRESHOLD);
        let found = Consumers::new(self.snapshot, self.dominator, input, percent);
        match self.part {
            Some(BY_CLASS) => found.by_class(),
            Some(BY_CLASS_LOADER) => found.by_class_loader(),
            Some(BY_PACKAGE) => found.by_package(),
            _ => {
                let ids = self.snapshot.object_ids().0;
                found
                    .objects()
                    .map(|number| {
                        let mut row = self.object_row(number, ids[number as usize]);
                        let retained = found.retained(number);
                        row.cells.push(CellValue::Share(retained, found.total));
                        row
                    })
                    .collect()
            }
        }
    }

    fn find_leaks(&self) -> Vec<Row> {
        let percent = self.threshold.unwrap_or(leaks::FIND_LEAKS_THRESHOLD);
        leaks::table(self.snapshot, self.dominator, percent)
    }

    fn big_drops(&self) -> Vec<Row> {
        // The default pattern is a valid one.
        let default = || class_name_regex(leaks::SKIP_PATTERN).ok();
        match self.skip.clone().or_else(default) {
            Some(skip) => leaks::big_drops(self.snapshot, self.dominator, &skip),
            None => Vec::new(),
        }
    }

    fn reference_leaks(&self, input: &ObjectSet) -> Vec<Row> {
        reference_leak::table(self.snapshot, self.dominator, input)
    }

    fn heap_dump_overview(&self) -> Vec<Row> {
        vec![plain_row("the whole heap", overview::facts(self.snapshot))]
    }

    fn biggest_objects(&self) -> Vec<Row> {
        let (top, heap) = overview::biggest(self.dominator);
        let mut left = heap;
        let mut rows: Vec<Row> = top
            .into_iter()
            .filter_map(|(id, retained)| {
                let mut row = self.object_row(self.snapshot.number_of(id)?, id);
                row.cells.push(CellValue::Share(retained, heap));
                left -= retained;
                Some(row)
            })
            .collect();
        if left > 0 {
            let cells = vec![
                CellValue::Null,
                CellValue::Str(REMAINDER.to_string()),
                CellValue::Null,
                CellValue::Int(left as i64),
                CellValue::Share(left, heap),
            ];
            rows.push(plain_row(REMAINDER, cells));
        }
        rows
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
    fn number_filters_keep_what_they_say() {
        let kept = |kind, criteria: &str| {
            let filter = Filter::parse(kind, criteria).unwrap();
            [1, 5, 10]
                .into_iter()
                .filter(|&n| filter.keeps(&CellValue::Int(n)))
                .collect::<Vec<_>>()
        };
        for (criteria, expected) in [
            ("5", &[5][..]),
            (">5", &[10]),
            (">=5", &[5, 10]),
            ("<5", &[1]),
            ("<=5", &[1, 5]),
            ("!=5", &[1, 10]),
            ("<>5", &[1, 10]),
            ("1..5", &[1, 5]),
            ("5..", &[5, 10]),
            ("..5", &[1, 5]),
            ("!5..", &[1]),
            ("U\\1..5", &[10]),
        ] {
            assert_eq!(kept(ColumnKind::Count, criteria), expected, "{criteria}");
        }
        for bad in ["", "..", "many", ">", "5%", "1,000", "nan"] {
            assert!(Filter::parse(ColumnKind::Count, bad).is_err(), "{bad}");
        }
        let share = Filter::parse(ColumnKind::Share, ">5%").unwrap();
        assert!(share.keeps(&CellValue::Share(6, 100)));
        assert!(!share.keeps(&CellValue::Share(5, 100)));
        assert!(!share.keeps(&CellValue::Null));
        let outside = Filter::parse(ColumnKind::Share, "!0..1").unwrap();
        assert!(outside.keeps(&CellValue::Null));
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

    #[test]
    fn a_number_argument_must_be_a_whole_percent() {
        let graph = crate::hprof::ObjectGraph::new(8);
        let dominator = crate::graph::build_dominator_tree(&graph);
        let run = |argument: &str| {
            let command = ["find_leaks".to_string(), argument.to_string()];
            run_query(&command, &graph, &dominator).map(|table| table.rows.len())
        };
        assert_eq!(run("-threshold=100"), Ok(0));
        for bad in [
            "-threshold",
            "-threshold=0",
            "-threshold=101",
            "-threshold=2.5",
        ] {
            assert!(run(bad).is_err(), "{bad}");
        }
    }
}
