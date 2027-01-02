//! Named queries: each declares what it accepts, and every result row stands
//! for a set of objects that another query can take.
//!
//! See docs/parity/specs/P1-07-query-registry.md, P1-06-object-set.md and
//! P1-08-result-types.md.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use regex::Regex;
use serde::Serialize;

use super::consumers::{self, Consumers};
use super::names::label_name;
use super::{
    execute_query_statement, leaks, parse_query_statement, CellValue,
    MAX_MULTI_CLASS_FROM_LIST_SIZE,
};
use crate::graph::{retained_set, DominatorTree, VIRTUAL_ROOT_ID};
use crate::hprof::{ClassId, ClassInfo, ObjectId};
use crate::operation::{stop_asked, walk, OperationPhase, Progress};
use crate::snapshot::Snapshot;

use super::basics;
use super::collections;
use super::component_report::{self, Report};
use super::finalizers;
use super::inspect;
use super::links::{self, About};
use super::loaders::{self, Explorer};
use super::merged_paths::{self, Merge, Place};
use super::overview;
use super::paths::{self, Exclude, Grouping, KeptPaths, PathTree};
use super::reference_leak::{self, Merged};
use super::reference_statistics;
use super::roots;
use super::selection;
use super::threads;

/// One query: what it is called, what it takes and what it gives.
pub struct QuerySpec {
    pub name: &'static str,
    /// The menu the query is listed under.
    pub category: &'static str,
    pub help: &'static str,
    pub flags: &'static [FlagSpec],
    pub objects: Objects,
    /// The named argument sets that menus offer.
    pub presets: &'static [Preset],
    pub columns: &'static [Column],
    /// A row can be opened into the rows under it.
    pub tree: bool,
    rows: fn(&dyn Rows, Option<&ObjectSet>) -> Body,
}

impl QuerySpec {
    /// Whether a result of this query can be a tree, with rows to open.
    pub fn has_levels(&self) -> bool {
        self.tree || self.flags.iter().any(|flag| flag.name == BY_PACKAGE)
    }
}

/// A menu entry that runs a query with fixed arguments.
#[derive(Debug, Serialize)]
pub struct Preset {
    pub label: &'static str,
    pub arguments: &'static [&'static str],
}

const fn preset(label: &'static str, arguments: &'static [&'static str]) -> Preset {
    Preset { label, arguments }
}

const REFERENCE_PRESETS: &[Preset] = &[
    preset("outgoing references", &[]),
    preset("incoming references", &["-inbound"]),
];

// Weak references include the two lists the JVM keeps of objects to finalize.
macro_rules! weak {
    () => {
        "java.lang.ref.WeakReference:referent java.lang.ref.Finalizer:unfinalized java.lang.Runtime:<Unfinalized>"
    };
}
macro_rules! soft {
    () => {
        "java.lang.ref.SoftReference:referent"
    };
}
macro_rules! phantom {
    () => {
        "java.lang.ref.PhantomReference:referent"
    };
}

const PATH_PRESETS: &[Preset] = &[
    preset("With all references", &["-excludes", ""]),
    preset("Exclude weak references", &["-excludes", weak!()]),
    preset("Exclude soft references", &["-excludes", soft!()]),
    preset("Exclude phantom references", &["-excludes", phantom!()]),
    preset(
        "Exclude soft and weak references",
        &["-excludes", concat!(weak!(), " ", soft!())],
    ),
    preset(
        "Exclude phantom and weak references",
        &["-excludes", concat!(weak!(), " ", phantom!())],
    ),
    preset(
        "Exclude phantom and soft references",
        &["-excludes", concat!(soft!(), " ", phantom!())],
    ),
    // What the query leaves out when it is not told otherwise.
    preset("Exclude phantom, weak and soft", &[]),
    preset(
        "Exclude all Reference subclasses",
        &["-excludes", "java.lang.ref.Reference:referent"],
    ),
];

/// Whether a query works on objects given to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Objects {
    /// It always answers for the whole heap.
    None,
    /// The whole heap when none are given.
    Optional,
    Required,
    /// Exactly one object.
    One,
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

/// An argument of a query.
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
    /// The next argument, as `-name value`, and it may be given again. Holds
    /// what it is when left out.
    Text(&'static str),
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

const TOP_COMPONENT_FLAGS: &[FlagSpec] = &[FlagSpec {
    name: THRESHOLD,
    help: "report on the class loaders that retain this percent of the heap (default 1)",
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
const INBOUND: &str = "inbound";
const MIN_RETAINED_SIZE: &str = "min_retained_size";
const BY_CLASS: &str = "by_class";
const BY_SUPERCLASS: &str = "by_superclass";
const BY_CLASS_LOADER: &str = "by_class_loader";
const BY_PACKAGE: &str = "by_package";

const EXCLUDES: &str = "excludes";
const NUMBER_OF_PATHS: &str = "numberOfPaths";
const PATH2GC: &str = "path2gc";
const MERGE_PATHS: &str = "merge_shortest_paths";
const GROUP_BY: &str = "groupBy";
/// The dominators `immediate_dominators` looks past unless told otherwise.
const SKIPPED_BY_DEFAULT: &str = r"java\..*|javax\..*|com\.sun\..*|sun\..*|jdk\..*";
/// The flags that make a histogram or a dominator tree a tree of groups.
const GROUPINGS: [&str; 4] = [BY_CLASS, BY_SUPERCLASS, BY_CLASS_LOADER, BY_PACKAGE];

/// What the bootstrap loader, which is no object, is called.
pub(super) const BOOTSTRAP: &str = "<bootstrap>";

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

const LIST_FLAGS: &[FlagSpec] = &[
    INCLUDE_SUBCLASSES_FLAG,
    INCLUDE_CLASS_INSTANCE_FLAG,
    INCLUDE_LOADED_INSTANCES_FLAG,
    RETAINED_FLAG,
    flag(
        INBOUND,
        "open a row to the objects that reference it, not those it references",
    ),
];

const REFERENCE_FLAGS: &[FlagSpec] = &[
    INCLUDE_SUBCLASSES_FLAG,
    INCLUDE_CLASS_INSTANCE_FLAG,
    INCLUDE_LOADED_INSTANCES_FLAG,
    RETAINED_FLAG,
    flag(
        INBOUND,
        "follow the references to the objects, not those they hold",
    ),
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

/// `seen` says that a row's objects were in a row of the same class above.
const CLASS_REFERENCES_COLUMNS: &[Column] = &[
    column("class", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("seen", ColumnKind::Text, false),
];

/// The classes' retained sets overlap, so these have no total.
const HISTOGRAM_MIN_RETAINED_COLUMNS: &[Column] = &[
    column("class", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("min_retained_size", ColumnKind::Bytes, false),
];

/// A histogram whose retained sizes are worked out row by row, when asked for.
const HISTOGRAM_RETAINED_COLUMNS: &[Column] = &[
    column("class", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("retained_size", ColumnKind::Bytes, false),
];

/// What the objects behind a row keep alive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retained {
    pub bytes: u64,
    /// A quick lower bound, not the size of the retained set.
    pub at_least: bool,
}

const LIST_OBJECTS: &str = "list_objects";

const SAMPLE_OBJECTS: &str = "sample_objects";
const SELECT_BY_FIELD: &str = "select_objects_by_field";
const SAMPLE: &str = "sample";
const NUMBER: &str = "number";

const SAMPLE_FLAGS: &[FlagSpec] = &[
    INCLUDE_SUBCLASSES_FLAG,
    INCLUDE_CLASS_INSTANCE_FLAG,
    INCLUDE_LOADED_INSTANCES_FLAG,
    custom(
        SAMPLE,
        "FIRST, LAST, RANDOM (if left out), LARGEST_RETAINED, LARGEST_SHALLOW, \
         SMALLEST_RETAINED or SMALLEST_SHALLOW",
    ),
    custom(NUMBER, "how many objects to take (default 10000)"),
];

const SELECT_BY_FIELD_FLAGS: &[FlagSpec] = &[
    INCLUDE_SUBCLASSES_FLAG,
    INCLUDE_CLASS_INSTANCE_FLAG,
    INCLUDE_LOADED_INSTANCES_FLAG,
    custom(
        FIELD,
        "the field to read, or a path such as a.b.c; required",
    ),
];

const UNREACHABLE_OBJECTS: &str = "unreachable_objects";

const UNREACHABLE_COLUMNS: &[Column] = &[
    column("class", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
];

const SYSTEM_PROPERTIES: &str = "system_properties";

const SYSTEM_PROPERTY_COLUMNS: &[Column] = &[
    column("collection", ColumnKind::Text, false),
    column("key", ColumnKind::Text, false),
    column("value", ColumnKind::Text, false),
];

const FINALIZER_OVERVIEW: &str = "finalizer_overview";
const THREAD_OVERVIEW: &str = "thread_overview";
const THREAD_DETAILS: &str = "thread_details";
const THREAD_STACK: &str = "thread_stack";

const THREAD_COLUMNS: &[Column] = &[
    column("object", ColumnKind::Text, false),
    column("name", ColumnKind::Text, false),
    column("shallow_size", ColumnKind::Bytes, true),
    column("retained_size", ColumnKind::Bytes, true),
    column("max_locals_retained", ColumnKind::Bytes, false),
    column("context_class_loader", ColumnKind::Text, false),
    column("is_daemon", ColumnKind::Text, false),
    column("priority", ColumnKind::Count, false),
    column("state", ColumnKind::Text, false),
    column("state_value", ColumnKind::Text, false),
];

const THREAD_DETAIL_COLUMNS: &[Column] = &[
    column("name", ColumnKind::Text, false),
    column("value", ColumnKind::Text, false),
];

const THREAD_STACK_COLUMNS: &[Column] = &[column("stack", ColumnKind::Text, false)];

const CLASS_LOADER_EXPLORER: &str = "class_loader_explorer";
const TREE: &str = "tree";
const LOADER_FLAGS: &[FlagSpec] = &[flag(TREE, "nest class loaders under their parents")];

/// A level of loaders, or of one loader's classes, adds up.
const LOADER_COLUMNS: &[Column] = &[
    column("class_name", ColumnKind::Text, false),
    column("defined_classes", ColumnKind::Count, true),
    column("instances", ColumnKind::Count, true),
];

const DUPLICATE_CLASSES: &str = "duplicate_classes";

/// `count` is how many classes have the name; the other two say what one
/// loader defined in all, so that they do not add up.
const DUPLICATE_COLUMNS: &[Column] = &[
    column("class_name", ColumnKind::Text, false),
    column("count", ColumnKind::Count, true),
    column("defined_classes", ColumnKind::Count, false),
    column("instances", ColumnKind::Count, false),
];

const CLASS_REFERENCES: &str = "class_references";

const COLLECTIONS_BY_SIZE: &str = "collections_grouped_by_size";
const FILL_RATIO: &str = "collection_fill_ratio";
const ARRAYS_BY_SIZE: &str = "arrays_grouped_by_size";
const ARRAY_FILL_RATIO: &str = "array_fill_ratio";
const FIND_STRINGS: &str = "find_strings";
const GROUP_BY_VALUE: &str = "group_by_value";
const PATTERN: &str = "pattern";
const FIELD: &str = "field";
const COLLISION_RATIO: &str = "map_collision_ratio";
const CONSTANT_ARRAYS: &str = "primitive_arrays_with_a_constant_value";
const CHAR_WASTE: &str = "waste_in_char_arrays";
const MINIMUM_WASTE: &str = "minimumWaste";
const HASH_ENTRIES: &str = "hash_entries";
const LIST_VALUES: &str = "extract_list_values";
const REFERENCES_STATISTICS: &str = "references_statistics";
/// Each query for one strength of reference, with the class it takes.
const STRENGTHS: [(&str, &str); 4] = [
    ("soft_references_statistics", "java.lang.ref.SoftReference"),
    ("weak_references_statistics", "java.lang.ref.WeakReference"),
    (
        "phantom_references_statistics",
        "java.lang.ref.PhantomReference",
    ),
    ("finalizer_references_statistics", "java.lang.ref.Finalizer"),
];
const REFERENT_ATTRIBUTE: &str = "referent_attribute";
const REFERENT_FLAGS: &[FlagSpec] = &[
    INCLUDE_SUBCLASSES_FLAG,
    INCLUDE_CLASS_INSTANCE_FLAG,
    INCLUDE_LOADED_INSTANCES_FLAG,
    RETAINED_FLAG,
    custom(
        REFERENT_ATTRIBUTE,
        "the field that holds the referent; referent if left out",
    ),
];
const SET_VALUES: &str = "hash_set_values";

const SET_VALUES_FLAGS: &[FlagSpec] = &[
    custom(
        CUSTOM_CLASS,
        "a set class of your own to read by the fields below, with its subclasses",
    ),
    custom(
        ARRAY_ATTRIBUTE,
        "the field of -collection that holds its table",
    ),
    custom(KEY_ATTRIBUTE, "the field of an entry that holds its value"),
];

const SEGMENTS: &str = "segments";
const KEY_ATTRIBUTE: &str = "key_attribute";
const VALUE_ATTRIBUTE: &str = "value_attribute";
const CUSTOM_CLASS: &str = "collection";
const SIZE_ATTRIBUTE: &str = "size_attribute";
const ARRAY_ATTRIBUTE: &str = "array_attribute";

const fn custom(name: &'static str, help: &'static str) -> FlagSpec {
    FlagSpec {
        name,
        help,
        value: FlagValue::Text(""),
    }
}

const CUSTOM_CLASS_FLAG: FlagSpec = custom(
    CUSTOM_CLASS,
    "a collection class of your own to read by the fields below, with its subclasses",
);
const SIZE_ATTRIBUTE_FLAG: FlagSpec = custom(
    SIZE_ATTRIBUTE,
    "the field of -collection that holds its size; dots follow references",
);

const BY_SIZE_FLAGS: &[FlagSpec] = &[
    INCLUDE_SUBCLASSES_FLAG,
    CUSTOM_CLASS_FLAG,
    SIZE_ATTRIBUTE_FLAG,
];

const SEGMENTS_FLAG: FlagSpec = FlagSpec {
    name: SEGMENTS,
    help: "ranges for each 1.0 of fill ratio (default 5)",
    value: FlagValue::Number,
};

const COLLISION_FLAGS: &[FlagSpec] = &[
    INCLUDE_SUBCLASSES_FLAG,
    SEGMENTS_FLAG,
    custom(
        CUSTOM_CLASS,
        "a map class of your own to read by the fields below, with its subclasses",
    ),
    custom(
        SIZE_ATTRIBUTE,
        "the field of -collection that holds its size; dots follow references",
    ),
    custom(
        ARRAY_ATTRIBUTE,
        "the field of -collection that holds its table",
    ),
];

const ENTRIES_FLAGS: &[FlagSpec] = &[
    INCLUDE_SUBCLASSES_FLAG,
    custom(
        CUSTOM_CLASS,
        "a map class of your own to read by the fields below, with its subclasses",
    ),
    custom(
        ARRAY_ATTRIBUTE,
        "the field of -collection that holds its table",
    ),
    custom(KEY_ATTRIBUTE, "the field of an entry that holds its key"),
    custom(
        VALUE_ATTRIBUTE,
        "the field of an entry that holds its value",
    ),
];

const ENTRIES_COLUMNS: &[Column] = &[
    column("collection", ColumnKind::Text, false),
    column("key", ColumnKind::Text, false),
    column("value", ColumnKind::Text, false),
];

const ARRAY_FILL_FLAGS: &[FlagSpec] = &[INCLUDE_SUBCLASSES_FLAG, SEGMENTS_FLAG];

const FILL_FLAGS: &[FlagSpec] = &[
    INCLUDE_SUBCLASSES_FLAG,
    SEGMENTS_FLAG,
    CUSTOM_CLASS_FLAG,
    SIZE_ATTRIBUTE_FLAG,
    custom(
        ARRAY_ATTRIBUTE,
        "the field of -collection that holds its backing array",
    ),
];

/// A group's least retained size counts what no other of the group dominates,
/// so the groups' do not add up.
const BY_SIZE_COLUMNS: &[Column] = &[
    column("length", ColumnKind::Count, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("min_retained_size", ColumnKind::Bytes, false),
];

const COLLISION_COLUMNS: &[Column] = &[
    column("collision_ratio", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("min_retained_size", ColumnKind::Bytes, false),
];

/// An array's size goes by its length and the type of its elements.
const ARRAYS_BY_SIZE_COLUMNS: &[Column] = &[
    column("length", ColumnKind::Count, false),
    column("instance_size", ColumnKind::Bytes, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("min_retained_size", ColumnKind::Bytes, false),
];

const CONSTANT_ARRAY_COLUMNS: &[Column] = &[
    column("class_name", ColumnKind::Text, false),
    column("length", ColumnKind::Count, false),
    column("value", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("min_retained_size", ColumnKind::Bytes, false),
];

const FOUND_COLUMNS: &[Column] = &[
    column("address", ColumnKind::Address, false),
    column("class", ColumnKind::Text, false),
    column("value", ColumnKind::Text, false),
    column("shallow_size", ColumnKind::Bytes, true),
    column("retained_size", ColumnKind::Bytes, false),
];

/// `average_retained_size` is the mean of what each object retains alone.
const GROUPED_VALUE_COLUMNS: &[Column] = &[
    column("value", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("average_retained_size", ColumnKind::Bytes, false),
    column("min_retained_size", ColumnKind::Bytes, false),
];

const FILL_COLUMNS: &[Column] = &[
    column("fill_ratio", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("wasted_size", ColumnKind::Bytes, true),
    column("min_retained_size", ColumnKind::Bytes, false),
];

const OBJECT_INFO: &str = "object_info";

/// `value` is a field's value, a size, or how many rows a section opens to.
const INFO_COLUMNS: &[Column] = &[
    column("name", ColumnKind::Text, false),
    column("type", ColumnKind::Text, false),
    column("value", ColumnKind::Text, false),
    column("address", ColumnKind::Address, false),
];

const OBJECT_VALUES: &str = "object_values";

const VALUE_COLUMNS: &[Column] = &[
    column("address", ColumnKind::Address, false),
    column("value", ColumnKind::Text, false),
    column("bytes_hex", ColumnKind::Text, false),
];

const REFERENCE_FIELDS: &str = "reference_fields";

const FIELD_NAME_COLUMNS: &[Column] = &[
    column("class", ColumnKind::Text, false),
    column("field", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
];

/// The arguments of `reference_fields`: those that change what the set holds.
const REFERENCE_FIELD_FLAGS: &[FlagSpec] = &[
    INCLUDE_SUBCLASSES_FLAG,
    INCLUDE_CLASS_INSTANCE_FLAG,
    INCLUDE_LOADED_INSTANCES_FLAG,
];

/// `histogram -retained` under its own name.
const SHOW_RETAINED_SET: &str = "show_retained_set";
const CUSTOMIZED_RETAINED_SET: &str = "customized_retained_set";

const THROUGH: &str = "f";
const EXCLUDED: &str = "x";
const THROUGH_FLAGS: &[FlagSpec] = &[
    FlagSpec {
        name: THROUGH,
        help: "keep the objects: count only what hangs from these fields of them",
        value: FlagValue::Text(""),
    },
    INCLUDE_SUBCLASSES_FLAG,
    INCLUDE_CLASS_INSTANCE_FLAG,
    INCLUDE_LOADED_INSTANCES_FLAG,
];
const EXCLUDED_FLAGS: &[FlagSpec] = &[
    FlagSpec {
        name: EXCLUDED,
        help: "references that do not count, as class:field,field or 0xaddress:field; no field means all",
        value: FlagValue::Text(""),
    },
    INCLUDE_SUBCLASSES_FLAG,
    INCLUDE_CLASS_INSTANCE_FLAG,
    INCLUDE_LOADED_INSTANCES_FLAG,
];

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

const GC_ROOTS: &str = "gc_roots";
const ROOT_COLUMNS: &[Column] = &[
    column("address", ColumnKind::Address, false),
    column("class", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, false),
    column("retained_size", ColumnKind::Bytes, false),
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
        presets: &[],
        columns: OVERVIEW_COLUMNS,
        tree: false,
        rows: heap_dump_overview,
    },
    QuerySpec {
        name: UNREACHABLE_OBJECTS,
        category: "Overview",
        help: "Count the objects no GC root reaches, by class",
        flags: &[],
        objects: Objects::None,
        presets: &[],
        columns: UNREACHABLE_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: SYSTEM_PROPERTIES,
        category: "Overview",
        help: "List the system properties of the JVM that wrote the dump",
        flags: &[],
        objects: Objects::None,
        presets: &[],
        columns: SYSTEM_PROPERTY_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: GC_ROOTS,
        category: "Overview",
        help: "List what the heap is reached from, by type of GC root and class",
        flags: &[],
        objects: Objects::None,
        presets: &[],
        columns: ROOT_COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: "biggest_objects",
        category: "Overview",
        help: "List the few objects that retain the most, and what is left",
        flags: &[],
        objects: Objects::None,
        presets: &[],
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
        presets: &[],
        columns: HISTOGRAM_COLUMNS,
        tree: false,
        rows: histogram,
    },
    QuerySpec {
        name: LIST_OBJECTS,
        category: "Objects",
        help: "List the objects of a set with their shallow and retained sizes",
        flags: LIST_FLAGS,
        objects: Objects::Required,
        presets: REFERENCE_PRESETS,
        columns: LIST_COLUMNS,
        tree: true,
        rows: list_objects,
    },
    QuerySpec {
        name: SAMPLE_OBJECTS,
        category: "Objects",
        help: "Take a few objects of a big set: the first, the largest, or at random",
        flags: SAMPLE_FLAGS,
        objects: Objects::Required,
        presets: &[],
        columns: LIST_COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: SELECT_BY_FIELD,
        category: "Objects",
        help: "List the objects that a set's objects hold in one field",
        flags: SELECT_BY_FIELD_FLAGS,
        objects: Objects::Required,
        presets: &[],
        columns: LIST_COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: COLLECTIONS_BY_SIZE,
        category: "Collections",
        help: "Group collections and object arrays by how many elements they hold",
        flags: BY_SIZE_FLAGS,
        objects: Objects::Optional,
        presets: &[],
        columns: BY_SIZE_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: FILL_RATIO,
        category: "Collections",
        help: "Group collections and object arrays by how full they are, with the space wasted",
        flags: FILL_FLAGS,
        objects: Objects::Optional,
        presets: &[],
        columns: FILL_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: ARRAYS_BY_SIZE,
        category: "Collections",
        help: "Group arrays, primitive ones too, by their length and size",
        flags: &[INCLUDE_SUBCLASSES_FLAG],
        objects: Objects::Optional,
        presets: &[],
        columns: ARRAYS_BY_SIZE_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: CONSTANT_ARRAYS,
        category: "Collections",
        help: "Group the primitive arrays that hold one value only, as unused buffers do",
        flags: &[],
        objects: Objects::Optional,
        presets: &[],
        columns: CONSTANT_ARRAY_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: CHAR_WASTE,
        category: "Strings",
        help: "Find the char[] much longer than the strings that use them (Java 8 and older)",
        flags: &[custom(
            MINIMUM_WASTE,
            "how many characters no string may use before an array is listed (default 50)",
        )],
        objects: Objects::None,
        presets: &[],
        columns: LIST_COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: FIND_STRINGS,
        category: "Strings",
        help: "Find the strings, or other objects with text, that a pattern matches as a whole",
        flags: &[
            INCLUDE_SUBCLASSES_FLAG,
            custom(
                PATTERN,
                "the regular expression, which must match the whole text (needed)",
            ),
        ],
        objects: Objects::Optional,
        presets: &[],
        columns: FOUND_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: GROUP_BY_VALUE,
        category: "Strings",
        help: "Group objects by their text, or by what a field holds, to find what repeats",
        flags: &[
            INCLUDE_SUBCLASSES_FLAG,
            custom(
                FIELD,
                "group by what this field holds; dots follow references",
            ),
        ],
        objects: Objects::Required,
        presets: &[],
        columns: GROUPED_VALUE_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: ARRAY_FILL_RATIO,
        category: "Collections",
        help: "Group object arrays and collections by how full they are, in ranges up to 1",
        flags: ARRAY_FILL_FLAGS,
        objects: Objects::Optional,
        presets: &[],
        columns: FILL_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: COLLISION_RATIO,
        category: "Collections",
        help: "Group maps and hash sets by how badly their keys collide",
        flags: COLLISION_FLAGS,
        objects: Objects::Optional,
        presets: &[],
        columns: COLLISION_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: HASH_ENTRIES,
        category: "Collections",
        help: "List the key and value of each entry of maps and hash sets",
        flags: ENTRIES_FLAGS,
        objects: Objects::Optional,
        presets: &[],
        columns: ENTRIES_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: LIST_VALUES,
        category: "Collections",
        help: "List the values of one list, queue or set, in its order",
        flags: &[],
        objects: Objects::One,
        presets: &[],
        columns: LIST_COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: SET_VALUES,
        category: "Collections",
        help: "List the values of one set",
        flags: SET_VALUES_FLAGS,
        objects: Objects::One,
        presets: &[],
        columns: LIST_COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: CLASS_REFERENCES,
        category: "Objects",
        help: "Group by class what a set of objects references, level by level",
        flags: REFERENCE_FLAGS,
        objects: Objects::Required,
        presets: REFERENCE_PRESETS,
        columns: CLASS_REFERENCES_COLUMNS,
        tree: true,
        rows: class_references,
    },
    QuerySpec {
        name: OBJECT_INFO,
        category: "Objects",
        help: "Say what one object is: its class, sizes, fields, statics and text",
        flags: &[],
        objects: Objects::One,
        presets: &[],
        columns: INFO_COLUMNS,
        tree: true,
        rows: object_info,
    },
    QuerySpec {
        name: OBJECT_VALUES,
        category: "Objects",
        help: "Give each object's whole value as text, and one primitive array's bytes",
        flags: &[],
        objects: Objects::Required,
        presets: &[],
        columns: VALUE_COLUMNS,
        tree: false,
        rows: object_values,
    },
    QuerySpec {
        name: REFERENCE_FIELDS,
        category: "Objects",
        help: "Name the fields through which the objects of a set can reference others",
        flags: REFERENCE_FIELD_FLAGS,
        objects: Objects::Required,
        presets: &[],
        columns: FIELD_NAME_COLUMNS,
        tree: false,
        rows: reference_fields,
    },
    QuerySpec {
        name: SHOW_RETAINED_SET,
        category: "Dominators",
        help: "Count by class what would be freed if a set of objects went away",
        flags: THROUGH_FLAGS,
        objects: Objects::Required,
        presets: &[],
        columns: HISTOGRAM_COLUMNS,
        tree: false,
        rows: histogram,
    },
    QuerySpec {
        name: CUSTOMIZED_RETAINED_SET,
        category: "Dominators",
        help: "Count by class what a set of objects alone keeps if some references did not count",
        flags: EXCLUDED_FLAGS,
        objects: Objects::Required,
        presets: &[],
        columns: HISTOGRAM_COLUMNS,
        tree: false,
        rows: histogram,
    },
    QuerySpec {
        name: IMMEDIATE_DOMINATORS,
        category: "Dominators",
        help: "Count by class the objects that directly keep a set of objects",
        flags: IMMEDIATE_FLAGS,
        objects: Objects::Required,
        presets: &[],
        columns: IMMEDIATE_COLUMNS,
        tree: false,
        rows: dominator_tree,
    },
    QuerySpec {
        name: DOMINATOR_TREE,
        category: "Dominators",
        help: "List the objects no other object dominates, largest retained first",
        flags: DOMINATOR_FLAGS,
        objects: Objects::None,
        presets: &[],
        columns: TREE_COLUMNS,
        tree: true,
        rows: dominator_tree,
    },
    QuerySpec {
        name: SHOW_DOMINATOR_TREE,
        category: "Dominators",
        help: "Show the dominator tree under the objects of a set that none of the set dominates",
        flags: DOMINATOR_FLAGS,
        objects: Objects::Required,
        presets: &[],
        columns: TREE_COLUMNS,
        tree: true,
        rows: dominator_tree,
    },
    QuerySpec {
        name: PATH2GC,
        category: "Paths",
        help: "Show why an object is alive: the shortest paths from it to GC roots",
        flags: PATH_FLAGS,
        objects: Objects::One,
        presets: PATH_PRESETS,
        columns: PATH_COLUMNS,
        tree: true,
        rows: dominator_tree,
    },
    QuerySpec {
        name: MERGE_PATHS,
        category: "Paths",
        help: "Show what keeps a set of objects alive: one shortest path to each, merged",
        flags: MERGE_FLAGS,
        objects: Objects::Required,
        presets: &[],
        columns: merged_paths::OBJECT_COLUMNS,
        tree: true,
        rows: dominator_tree,
    },
    QuerySpec {
        name: TOP_CONSUMERS,
        category: "Leaks",
        help: "List what retains the most: objects, classes, class loaders or packages",
        flags: CONSUMER_FLAGS,
        objects: Objects::Optional,
        presets: &[],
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
        presets: &[],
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
        presets: &[],
        columns: reference_leak::COLUMNS,
        tree: true,
        rows: reference_leaks,
    },
    QuerySpec {
        name: REFERENCES_STATISTICS,
        category: "References",
        help: "Say what the referents of these references are and what only they keep alive",
        flags: REFERENT_FLAGS,
        objects: Objects::Required,
        presets: &[],
        columns: reference_statistics::COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: STRENGTHS[0].0,
        category: "References",
        help: "Say what the soft references keep alive",
        flags: &[],
        objects: Objects::None,
        presets: &[],
        columns: reference_statistics::COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: STRENGTHS[1].0,
        category: "References",
        help: "Say what the weak references keep alive",
        flags: &[],
        objects: Objects::None,
        presets: &[],
        columns: reference_statistics::COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: STRENGTHS[2].0,
        category: "References",
        help: "Say what the phantom references keep alive",
        flags: &[],
        objects: Objects::None,
        presets: &[],
        columns: reference_statistics::COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: STRENGTHS[3].0,
        category: "References",
        help: "Say what the finalizer references keep alive",
        flags: &[],
        objects: Objects::None,
        presets: &[],
        columns: reference_statistics::COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: "component_report",
        category: "Leaks",
        help: "Say what a set of objects keeps alive and whether it wastes it",
        flags: SET_FLAGS,
        objects: Objects::Required,
        presets: &[],
        columns: component_report::COLUMNS,
        tree: true,
        rows: component_report,
    },
    QuerySpec {
        name: "component_report_top",
        category: "Leaks",
        help: "Report on the component of each class loader that retains much of the heap",
        flags: TOP_COMPONENT_FLAGS,
        objects: Objects::None,
        presets: &[],
        columns: component_report::COLUMNS,
        tree: true,
        rows: component_report_top,
    },
    QuerySpec {
        name: "big_drops_in_dominator_tree",
        category: "Leaks",
        help: "List where a large structure splits into many small parts",
        flags: SKIP_FLAGS,
        objects: Objects::None,
        presets: &[],
        columns: DROP_COLUMNS,
        tree: true,
        rows: big_drops,
    },
    QuerySpec {
        name: FINALIZER_OVERVIEW,
        category: "Threads",
        help: "Say whether finalization is stuck: what runs, what waits and the finalizer thread",
        flags: &[],
        objects: Objects::None,
        presets: &[],
        columns: finalizers::COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: THREAD_OVERVIEW,
        category: "Threads",
        help: "List the threads with their stacks, and what each frame holds",
        flags: &[],
        objects: Objects::Optional,
        presets: &[],
        columns: THREAD_COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: THREAD_DETAILS,
        category: "Threads",
        help: "Say what each of some threads is and where it was",
        flags: &[],
        objects: Objects::Required,
        presets: &[],
        columns: THREAD_DETAIL_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: THREAD_STACK,
        category: "Threads",
        help: "Write the stack of each of some threads",
        flags: &[],
        objects: Objects::Required,
        presets: &[],
        columns: THREAD_STACK_COLUMNS,
        tree: false,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: CLASS_LOADER_EXPLORER,
        category: "Class Loaders",
        help: "List the class loaders, what each defined and how they are related",
        flags: LOADER_FLAGS,
        objects: Objects::Optional,
        presets: &[],
        columns: LOADER_COLUMNS,
        tree: true,
        rows: made_by_the_caller,
    },
    QuerySpec {
        name: DUPLICATE_CLASSES,
        category: "Class Loaders",
        help: "List the class names that more than one class has, and their loaders",
        flags: &[],
        objects: Objects::None,
        presets: &[],
        columns: DUPLICATE_COLUMNS,
        tree: true,
        rows: made_by_the_caller,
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

const DOMINATOR_TREE: &str = "dominator_tree";
const SHOW_DOMINATOR_TREE: &str = "show_dominator_tree";

pub(super) const UNKNOWN: &str = "<unknown>";

const IMMEDIATE_DOMINATORS: &str = "immediate_dominators";

/// The row of the objects that no other object dominates.
const ROOT: &str = "<ROOT>";

const IMMEDIATE_FLAGS: &[FlagSpec] = &[FlagSpec {
    name: SKIP,
    value: FlagValue::Text(SKIPPED_BY_DEFAULT),
    help: "look past dominators whose class matches this pattern; empty skips none",
}];

const PATH_FLAGS: &[FlagSpec] = &[
    FlagSpec {
        name: EXCLUDES,
        value: FlagValue::Text(paths::DEFAULT_EXCLUDES),
        help: "references not to follow, as class:field,field; a class stands for its \
               subclasses too, and without fields for all of its references; empty \
               leaves out none",
    },
    FlagSpec {
        name: NUMBER_OF_PATHS,
        value: FlagValue::Text("30"),
        help: "how many paths to find at most, shortest first",
    },
];

/// A path's rows are not parts of one whole, so they have no totals.
/// The values of `-groupBy`.
const MERGE_GROUPINGS: [(&str, Grouping); 3] = [
    ("FROM_GC_ROOTS", Grouping::Roots),
    ("FROM_GC_ROOTS_BY_CLASS", Grouping::RootsByClass),
    ("FROM_OBJECTS_BY_CLASS", Grouping::ObjectsByClass),
];

const MERGE_FLAGS: &[FlagSpec] = &[
    FlagSpec {
        name: EXCLUDES,
        value: FlagValue::Text(paths::DEFAULT_EXCLUDES),
        help: "references not to follow, as class:field,field; a class stands for its \
               subclasses too, and without fields for all of its references; empty \
               leaves out none",
    },
    FlagSpec {
        name: GROUP_BY,
        value: FlagValue::Text("FROM_GC_ROOTS"),
        help: "FROM_GC_ROOTS (a row for each object), FROM_GC_ROOTS_BY_CLASS or \
               FROM_OBJECTS_BY_CLASS (the set's objects at the top)",
    },
];

const PATH_COLUMNS: &[Column] = &[
    column("address", ColumnKind::Address, false),
    column("class", ColumnKind::Text, false),
    column("shallow_size", ColumnKind::Bytes, false),
    column("retained_size", ColumnKind::Bytes, false),
];

const IMMEDIATE_COLUMNS: &[Column] = &[
    column("class", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("dominated_objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("dominated_shallow_size", ColumnKind::Bytes, true),
];

const DOMINATOR_FLAGS: &[FlagSpec] = &[
    FlagSpec {
        name: BY_CLASS,
        value: FlagValue::Switch,
        help: "group the objects by class, and what they dominate likewise",
    },
    FlagSpec {
        name: BY_CLASS_LOADER,
        value: FlagValue::Switch,
        help: "class loaders, then their classes, then the objects",
    },
    FlagSpec {
        name: BY_PACKAGE,
        value: FlagValue::Switch,
        help: "packages, then their classes, then the objects",
    },
];

/// A grouped dominator tree: a group has no address and counts its objects.
const GROUPED_TREE_COLUMNS: &[Column] = &[
    column("address", ColumnKind::Address, false),
    column("class", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("retained_size", ColumnKind::Bytes, true),
    column("retained_share", ColumnKind::Share, false),
];

/// The `class` cell of the row of a class object.
pub(super) fn class_object_name(class: &ClassInfo) -> String {
    format!("class {}", class.name.as_deref().unwrap_or(UNKNOWN))
}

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
    /// An object a stack frame holds, or one it references: it opens to what
    /// it references.
    Local(u32),
    Object(u32),
    /// A fact or field of `object_info`, and the object it names.
    Value(Option<u32>),
    /// A row of `object_info` that opens to more of them.
    Heading(Heading),
    Class(ClassId),
    /// GC roots of one type and class: it opens to the objects, which open to
    /// what they reference.
    Roots(Arc<Section>),
    Group(Arc<Group>),
    Section(Arc<Section>),
    /// An object with its rows already found.
    Node(u32, Arc<Vec<Row>>),
    /// Objects at one place of merged paths; the places under it are found
    /// when asked for, so a long path is no deep structure.
    Paths(Arc<Merged>, Arc<Vec<u32>>),
    Members(Arc<Members>),
    Dominators(Arc<Dominators>),
    Keepers(Arc<Keepers>),
    /// A place in the paths to GC roots.
    Path(Arc<PathTree>, usize),
    /// A place in the merged shortest paths of a set.
    Merged(Arc<Merge>, Arc<Place>),
    /// A class loader, by its place among them all.
    Loader(Arc<Explorer>, usize),
}

/// A row of `immediate_dominators`: dominators of one class and the members of
/// the set they dominate.
#[derive(Debug)]
pub(super) struct Keepers {
    /// `None` for the row of the objects nothing dominates.
    class: Option<ClassId>,
    /// Numbers, ascending.
    dominators: Vec<u32>,
    dominated: Vec<u32>,
}

/// A group of a dominator tree.
#[derive(Debug)]
pub(super) struct Dominators {
    what: String,
    under: Under,
}

/// What is under a group of a dominator tree.
#[derive(Debug)]
enum Under {
    /// These are the group's objects. The rows group by class what they
    /// dominate.
    ByClass(Vec<u32>),
    /// The rows are the group's objects, these, largest retained first.
    Objects(Vec<u32>),
    /// The groups it holds.
    Groups(Vec<Row>),
}

impl Dominators {
    fn add_to(&self, numbers: &mut Vec<u32>) {
        match &self.under {
            Under::ByClass(own) | Under::Objects(own) => numbers.extend(own),
            Under::Groups(rows) => {
                for row in rows {
                    if let RowOf::Dominators(group) = &row.of {
                        group.add_to(numbers);
                    }
                }
            }
        }
    }
}

/// A row of `object_info` that opens to more of them.
#[derive(Debug, Clone)]
pub(super) enum Heading {
    Rows(Arc<Vec<Row>>),
    /// The elements of the array with this number, and how many it has.
    Elements(u32, usize),
}

/// A row of `class_references`: objects of one class, and the row above.
#[derive(Debug)]
pub(super) struct Members {
    class: ClassId,
    /// Their numbers, ascending.
    numbers: Vec<u32>,
    /// The rows under it are the objects that reference these.
    inbound: bool,
    above: Option<Arc<Members>>,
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
    /// Set for a class loader's row: its retained size counts the loader, if it
    /// is an object, and its classes' class objects, besides their instances.
    loader: Option<Option<u32>>,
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
            RowOf::Object(_)
            | RowOf::Value(_)
            | RowOf::Heading(_)
            | RowOf::Section(_)
            | RowOf::Roots(_)
            | RowOf::Node(..)
            | RowOf::Paths(..)
            | RowOf::Members(_)
            | RowOf::Loader(..)
            | RowOf::Local(_)
            | RowOf::Dominators(_)
            | RowOf::Keepers(_)
            | RowOf::Path(..)
            | RowOf::Merged(..) => {}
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
        of: RowOf::Group(Arc::new(Group {
            what,
            own,
            loader: None,
            rows,
        })),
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

impl Row {
    pub(super) fn new(cells: Vec<CellValue>, of: RowOf) -> Self {
        Self { cells, of }
    }

    /// The one object or class the row stands for, if it stands for one.
    pub fn subject(&self, snapshot: &impl Snapshot) -> Option<ObjectId> {
        let address = |number: u32| snapshot.object_ids().0[number as usize];
        let only = |numbers: &[u32]| match *numbers {
            [number] => Some(address(number)),
            _ => None,
        };
        match &self.of {
            &RowOf::Object(number)
            | &RowOf::Node(number, _)
            | &RowOf::Local(number)
            | &RowOf::Value(Some(number)) => Some(address(number)),
            &RowOf::Class(class) => snapshot.number_of(class).map(|_| class),
            RowOf::Members(members) => only(&members.numbers),
            RowOf::Section(section) | RowOf::Roots(section) => only(&section.set.0),
            RowOf::Paths(_, nodes) => only(nodes),
            RowOf::Merged(_, place) => only(&place.nodes),
            RowOf::Loader(explorer, at) => explorer.object(*at).map(address),
            RowOf::Dominators(group) => match &group.under {
                Under::ByClass(own) | Under::Objects(own) => only(own),
                Under::Groups(_) => None,
            },
            RowOf::Keepers(row) => row.class.filter(|&id| snapshot.number_of(id).is_some()),
            RowOf::Path(tree, at) => Some(address(tree.nodes[*at].number)),
            RowOf::Group(_) | RowOf::Heading(_) | RowOf::Value(None) => None,
        }
    }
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
    body: Body,
    /// The set the query ran on; `None` is the whole heap.
    input: Option<ObjectSet>,
    /// Set for an object list: its rows open to the objects they reference.
    walk: Option<Walk>,
    /// Set for a level of objects of a dominator tree: the number of the
    /// object that dominates them, where one object does.
    dominated: Option<Option<u32>>,
    /// Set for a level of paths to GC roots: the number of the object it is
    /// under, `None` at the top.
    referrers_of: Option<Option<u32>>,
    /// How many paths to GC roots the result holds.
    pub paths: Option<paths::PathsFound>,
    /// Set for a level of merged paths with a row for each object: the number
    /// of the object it is under, `None` at the top.
    merged_under: Option<Option<u32>>,
    /// What the query left out of its rows, if anything.
    pub note: Option<String>,
}

/// How the rows of an object list open.
#[derive(Debug, Clone, Copy)]
struct Walk {
    /// To the objects that reference a row's, not those it references.
    inbound: bool,
    /// The number of the object these rows are under; `None` at the top.
    parent: Option<u32>,
}

/// A table's rows: made already, or the objects that are one row each. An
/// object list can have a row for every object of the dump, so its rows are
/// made only when they are read.
enum Body {
    Made(Vec<Row>),
    Objects(Vec<u32>),
    /// The elements of the array with this number, and how many it has: a row
    /// each, made when read.
    Elements(u32, usize),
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

    /// Whether the rows stay as they are.
    fn is_none(&self) -> bool {
        self.filters.is_empty() && self.sort.is_none()
    }

    fn keeps(&self, row: &Row) -> bool {
        self.filters
            .iter()
            .all(|(at, filter)| filter.keeps(&row.cells[*at]))
    }

    /// Whether the filters keep the row of the object with a number.
    fn object_filter<'a, S: Snapshot>(
        &'a self,
        columns: &'static [Column],
        source: &Source<'a, S>,
    ) -> impl Fn(u32) -> bool + 'a {
        let snapshot = source.snapshot;
        // Class names are few: each is matched once.
        let classes = self
            .filters
            .iter()
            .find(|&&(at, _)| columns[at].name == "class")
            .map(|(_, filter)| {
                let names = source.class_names();
                let matches = |name: &String| filter.keeps(&CellValue::Str(name.clone()));
                let kept: Vec<bool> = names.names.iter().map(matches).collect();
                (names, kept)
            });
        let ids = snapshot.object_ids();
        let retained = source.dominator.retained_sizes_by_number();
        let heap = source.dominator.retained_size(VIRTUAL_ROOT_ID);
        move |number| {
            let whole = |value: u64| CellValue::Int(value as i64);
            self.filters
                .iter()
                .all(|(at, filter)| match columns[*at].name {
                    "address" => filter.keeps(&CellValue::Id(ids.0[number as usize])),
                    "class" => classes
                        .as_ref()
                        .is_some_and(|(names, kept)| kept[names.of(snapshot, number)]),
                    "objects" => filter.keeps(&CellValue::Int(1)),
                    "shallow_size" => filter.keeps(&whole(snapshot.shallow_size(number))),
                    "retained_share" => {
                        filter.keeps(&CellValue::Share(retained[number as usize], heap))
                    }
                    _ => filter.keeps(&whole(retained[number as usize])),
                })
        }
    }

    /// Sort `items`, each standing for the object `number` gives, as [`Self::sort`]
    /// sorts their rows.
    fn sort_objects<S: Snapshot>(
        &self,
        columns: &'static [Column],
        source: &Source<S>,
        items: &mut [u32],
        number: impl Fn(u32) -> u32,
    ) {
        let Some((at, words, descending)) = self.sort else {
            return;
        };
        let snapshot = source.snapshot;
        let down = |value: u64| if descending { !value } else { value };
        match columns[at].name {
            // Every object is one object.
            "objects" => {}
            "address" => {
                let ids = snapshot.object_ids();
                // As text, so it is reversed below; the numbers sort the same.
                sort_by_key(items, |item| ids.0[number(item) as usize]);
            }
            "class" => {
                let names = source.class_names();
                let mut sorted: Vec<(String, usize)> = names
                    .names
                    .iter()
                    .enumerate()
                    .map(|(at, name)| (name.to_lowercase(), at))
                    .collect();
                sorted.sort();
                let mut ranks = vec![0; sorted.len()];
                let mut rank = 0;
                for (place, (name, at)) in sorted.iter().enumerate() {
                    if place > 0 && sorted[place - 1].0 != *name {
                        rank += 1;
                    }
                    ranks[*at] = rank;
                }
                sort_by_key(items, |item| ranks[names.of(snapshot, number(item))]);
            }
            "shallow_size" => sort_by_key(items, |item| down(snapshot.shallow_size(number(item)))),
            _ => {
                let retained = source.dominator.retained_sizes_by_number();
                sort_by_key(items, |item| down(retained[number(item) as usize]));
            }
        }
        if words && descending {
            items.reverse();
        }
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

/// Sort `items` by `key`, smallest first and otherwise as they are: a radix
/// sort, which is quick on millions and stops between passes if asked.
fn sort_by_key(items: &mut [u32], key: impl Fn(u32) -> u64) {
    let mut from: Vec<(u64, u32)> = items
        .iter()
        .take_while(|_| !stop_asked())
        .map(|&item| (key(item), item))
        .collect();
    let mut to = vec![(0, 0); from.len()];
    for shift in (0..u64::BITS).step_by(16) {
        if stop_asked() || from.is_empty() {
            return;
        }
        let digit = |key: u64| usize::from((key >> shift) as u16);
        let mut places = vec![0usize; 1 << 16];
        for &(key, _) in &from {
            places[digit(key)] += 1;
        }
        if places[digit(from[0].0)] == from.len() {
            continue;
        }
        let mut before = 0;
        for place in &mut places {
            before += std::mem::replace(place, before);
        }
        for &pair in &from {
            to[places[digit(pair.0)]] = pair;
            places[digit(pair.0)] += 1;
        }
        std::mem::swap(&mut from, &mut to);
    }
    for (item, (_, sorted)) in items.iter_mut().zip(from) {
        *item = sorted;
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
pub struct Page {
    /// Their places, for [`QueryTable::rows`].
    pub rows: Range<usize>,
    /// Rows after these.
    pub more: usize,
    /// The sums of the totalled columns over those `more` rows.
    pub more_totals: Vec<(&'static str, i64)>,
}

impl QueryTable {
    fn new(
        query: &'static str,
        columns: &'static [Column],
        tree: bool,
        body: Body,
        input: Option<ObjectSet>,
    ) -> Self {
        Self {
            query,
            columns,
            tree,
            body,
            input,
            walk: None,
            dominated: None,
            referrers_of: None,
            paths: None,
            merged_under: None,
            note: None,
        }
    }

    /// Whether the rows are objects that open to their references.
    pub fn walks_references(&self) -> bool {
        self.walk.is_some()
    }

    /// What is said of each of `rows`, rows of this object list, besides its
    /// cells. Empty for any other table.
    pub fn about(
        &self,
        rows: &[&Row],
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
    ) -> Vec<About> {
        let referrers_of = self.referrers_of;
        let (parent, inbound) = match (self.walk, self.dominated, referrers_of) {
            (Some(walk), ..) => (walk.parent, walk.inbound),
            (None, Some(parent), _) => (parent, false),
            (None, None, Some(under)) => (under, true),
            // The object above a row of merged paths references it.
            (None, None, None) => match self.merged_under {
                Some(above) => (above, false),
                None => return Vec::new(),
            },
        };
        let numbers: Vec<u32> = rows
            .iter()
            .filter_map(|row| match row.of {
                RowOf::Object(number) => Some(number),
                RowOf::Path(ref tree, at) => Some(tree.nodes[at].number),
                RowOf::Merged(_, ref place) => Some(place.nodes[0]),
                _ => None,
            })
            .collect();
        let mut about = links::about(snapshot, parent, inbound, &numbers);
        // A row of a dominator tree opens to what it dominates, and a group's
        // row is no object.
        if self.dominated.is_some() {
            let ids = snapshot.object_ids().0;
            for (about, &number) in about.iter_mut().zip(&numbers) {
                about.children = dominator.dominated_by(ids[number as usize]).len();
            }
        }
        // A row of a path opens to the next steps of the paths through it.
        for (about, row) in about.iter_mut().zip(rows) {
            match &row.of {
                RowOf::Path(tree, at) => about.children = tree.nodes[*at].next.len(),
                RowOf::Merged(merge, place) => {
                    about.children = merge.tree.children(place.nodes[0]).len()
                }
                _ => {}
            }
        }
        about
    }

    /// Whether rows of this table can have a name: those with an address.
    pub fn names_objects(&self) -> bool {
        self.columns.iter().any(|column| column.name == "address")
    }

    /// What the one object `row` shows the address of is called, beside its
    /// class: a thread's name, a string's text. Classes have none.
    pub fn object_name(&self, row: &Row, snapshot: &impl Snapshot) -> Option<String> {
        let at = self
            .columns
            .iter()
            .position(|column| column.name == "address")?;
        match row.cells.get(at)? {
            &CellValue::Id(id) => label_name(snapshot, id),
            _ => None,
        }
    }

    /// Whether the rows also say how they are linked and whether they are
    /// roots: those of paths to GC roots that stand for one object each.
    pub fn names_links(&self) -> bool {
        let of_roots = self.walk.is_some() && self.columns == ROOT_COLUMNS;
        self.referrers_of.is_some() || self.merged_under.is_some() || of_roots
    }

    /// Whether this is a result of `path2gc` or a level of one.
    pub fn is_paths(&self) -> bool {
        self.paths.is_some()
    }

    /// How many rows the table has.
    pub fn len(&self) -> usize {
        match &self.body {
            Body::Made(rows) => rows.len(),
            Body::Objects(objects) => objects.len(),
            &Body::Elements(_, length) => length,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The row at place `at`, which is below [`Self::len`].
    pub fn row(
        &self,
        at: usize,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
    ) -> Cow<'_, Row> {
        match &self.body {
            Body::Made(rows) => Cow::Borrowed(&rows[at]),
            Body::Objects(objects) => {
                let number = objects[at];
                let source = Source::new(snapshot, dominator);
                Cow::Owned(source.row_under(self.columns, number))
            }
            &Body::Elements(number, _) => Cow::Owned(inspect::element_row(snapshot, number, at)),
        }
    }

    /// The rows at `places`.
    pub fn rows<'a, S: Snapshot>(
        &'a self,
        places: Range<usize>,
        snapshot: &'a S,
        dominator: &'a DominatorTree,
    ) -> impl Iterator<Item = Cow<'a, Row>> + 'a {
        places.map(move |at| self.row(at, snapshot, dominator))
    }

    /// At most `limit` rows, after the first `offset`.
    pub fn page(
        &self,
        offset: usize,
        limit: usize,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
    ) -> Page {
        let start = offset.min(self.len());
        let end = start.saturating_add(limit).min(self.len());
        let more = self.len() - end;
        Page {
            rows: start..end,
            more,
            more_totals: if more == 0 {
                Vec::new()
            } else {
                self.sums(end..self.len(), snapshot, dominator)
            },
        }
    }

    /// The sums of the totalled columns over all rows.
    pub fn totals(
        &self,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
    ) -> Vec<(&'static str, i64)> {
        self.sums(0..self.len(), snapshot, dominator)
    }

    /// The sums of the totalled columns over the rows at `places`.
    pub fn sums(
        &self,
        places: impl IntoIterator<Item = usize, IntoIter: Clone>,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
    ) -> Vec<(&'static str, i64)> {
        let places = places.into_iter();
        self.columns
            .iter()
            .enumerate()
            .filter(|(_, column)| column.total)
            .map(|(at, column)| {
                let sum = match &self.body {
                    // None of the columns of `object_info` is summed.
                    Body::Elements(..) => 0,
                    Body::Made(rows) => places
                        .clone()
                        .filter_map(|place| match rows[place].cells[at] {
                            CellValue::Int(value) => Some(value),
                            _ => None,
                        })
                        .sum(),
                    // Each row is one object.
                    Body::Objects(_) if column.name == "objects" => places.clone().count() as i64,
                    Body::Objects(objects) => {
                        let retained = dominator.retained_sizes_by_number();
                        places
                            .clone()
                            .map(|place| {
                                let number = objects[place];
                                (match column.name {
                                    "shallow_size" => snapshot.shallow_size(number),
                                    _ => retained[number as usize],
                                }) as i64
                            })
                            .sum()
                    }
                };
                (column.name, sum)
            })
            .collect()
    }

    /// Drop the rows the filters do not keep and sort the rest. A bad column or
    /// filter changes nothing.
    pub fn arrange(
        &mut self,
        arrange: &Arrange,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
    ) -> Result<(), String> {
        let ordering = Ordered::parse(self.columns, arrange)?;
        let source = Source::new(snapshot, dominator);
        // Sorting or filtering the elements of an array needs them all.
        if let Body::Elements(number, length) = self.body {
            if !ordering.is_none() {
                self.body = Body::Made(all_elements(snapshot, number, length));
            }
        }
        match &mut self.body {
            Body::Elements(..) => {}
            Body::Made(rows) => {
                rows.retain(|row| !stop_asked() && ordering.keeps(row));
                ordering.sort(rows, &[]);
            }
            Body::Objects(objects) => {
                if !ordering.filters.is_empty() {
                    let keeps = ordering.object_filter(self.columns, &source);
                    objects.retain(|&number| !stop_asked() && keeps(number));
                }
                ordering.sort_objects(self.columns, &source, objects, |number| number);
            }
        }
        Ok(())
    }

    /// The places of the rows that [`Self::arrange`] would leave, in its
    /// order. The table stays as it is.
    pub fn order(
        &self,
        arrange: &Arrange,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
    ) -> Result<Vec<u32>, String> {
        let ordering = Ordered::parse(self.columns, arrange)?;
        let source = Source::new(snapshot, dominator);
        let places = (0..self.len() as u32).take_while(|_| !stop_asked());
        let of_made = |places: &mut dyn Iterator<Item = u32>, rows: &[Row]| {
            let mut order: Vec<u32> = places
                .filter(|&at| ordering.keeps(&rows[at as usize]))
                .collect();
            ordering.sort(&mut order, rows);
            order
        };
        let mut places = places;
        Ok(match &self.body {
            Body::Made(rows) => of_made(&mut places, rows),
            &Body::Elements(number, length) if !ordering.is_none() => {
                of_made(&mut places, &all_elements(snapshot, number, length))
            }
            Body::Elements(..) => places.collect(),
            Body::Objects(objects) => {
                let mut order: Vec<u32> = if ordering.filters.is_empty() {
                    places.collect()
                } else {
                    let keeps = ordering.object_filter(self.columns, &source);
                    places.filter(|&at| keeps(objects[at as usize])).collect()
                };
                ordering.sort_objects(self.columns, &source, &mut order, |at| objects[at as usize]);
                order
            }
        })
    }

    /// The rows made already: every table's but an object list's.
    fn made(&self) -> &[Row] {
        match &self.body {
            Body::Made(rows) => rows,
            Body::Objects(_) | Body::Elements(..) => &[],
        }
    }

    /// Set the last cell, the retained size, of the histogram row at `at`.
    pub fn set_retained(&mut self, at: usize, bytes: u64) {
        if let Body::Made(rows) = &mut self.body {
            if let Some(cell) = rows[at].cells.last_mut() {
                *cell = CellValue::Int(bytes as i64);
            }
        }
    }

    /// Give a class histogram a `retained_size` column, its cells empty until
    /// [`Self::retained`] fills them. Any other table stays as it is.
    pub fn add_retained_column(&mut self) {
        if self.columns != HISTOGRAM_COLUMNS && self.columns != HISTOGRAM_RETAINED_COLUMNS {
            return;
        }
        self.columns = HISTOGRAM_RETAINED_COLUMNS;
        if let Body::Made(rows) = &mut self.body {
            for row in rows {
                row.cells
                    .resize(HISTOGRAM_RETAINED_COLUMNS.len(), CellValue::Null);
            }
        }
    }

    /// Whether the table has the column [`Self::add_retained_column`] gives.
    pub fn takes_retained(&self) -> bool {
        self.columns == HISTOGRAM_RETAINED_COLUMNS
    }

    /// The retained size of the objects of each of `rows`, by place in the
    /// table. `precise` measures each retained set; else class rows have the
    /// estimate of `-min_retained_size` and a group the same of its objects.
    pub fn retained(
        &self,
        rows: &[usize],
        precise: bool,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
    ) -> Result<Vec<Retained>, String> {
        let source = Source::new(snapshot, dominator);
        let row = |at: usize| {
            self.made()
                .get(at)
                .ok_or_else(|| format!("no row {at}: there are {}", self.len()))
        };
        let mut sizes = vec![None; rows.len()];
        if !precise {
            // One walk of the dominator tree serves all the class rows.
            let (mut places, mut classes) = (Vec::new(), Vec::new());
            for (place, &at) in rows.iter().enumerate() {
                if matches!(row(at)?.of, RowOf::Class(_)) {
                    let mut copy = row(at)?.clone();
                    copy.cells.truncate(HISTOGRAM_COLUMNS.len());
                    places.push(place);
                    classes.push(copy);
                }
            }
            source.add_min_retained_sizes(&mut classes, self.input.as_ref());
            for (place, class) in places.into_iter().zip(classes) {
                if let [_, CellValue::Int(objects), _, CellValue::Int(bytes)] = class.cells[..] {
                    sizes[place] = Some(Retained {
                        bytes: bytes as u64,
                        // Of the whole heap, the class object is counted too.
                        at_least: self.input.is_none() || objects > 1,
                    });
                }
            }
        }
        let others = rows.iter().zip(sizes).map(|(&at, size)| {
            if let Some(size) = size {
                return Ok(size);
            }
            let mut set = self.objects_of(snapshot, [row(at)?]);
            // Of the whole heap, a class counts its class object too, and a class
            // loader its classes' and itself, as MAT's retained sizes do.
            if self.input.is_none() {
                let (classes, loader) = match &row(at)?.of {
                    RowOf::Class(_) => (classes_under(row(at)?), None),
                    RowOf::Group(group) => match group.loader {
                        Some(loader) => (classes_under(row(at)?), loader),
                        None => (HashSet::new(), None),
                    },
                    _ => (HashSet::new(), None),
                };
                let objects = classes.iter().filter_map(|&id| snapshot.number_of(id));
                set = ObjectSet::new(set.0.into_iter().chain(objects).chain(loader).collect());
            }
            Ok(if precise {
                let retained = retained_set(snapshot, &set.0);
                Retained {
                    bytes: retained
                        .iter()
                        .map(|&number| snapshot.shallow_size(number))
                        .sum(),
                    at_least: false,
                }
            } else {
                let member = |number| set.0.binary_search(&number).is_ok();
                Retained {
                    bytes: dominator
                        .min_retained_sizes(1, |number| [member(number).then_some(0), None])[0],
                    at_least: set.0.len() > 1,
                }
            })
        });
        others.collect()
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
        let source = Source::new(snapshot, dominator);
        if let (Some(walk), &RowOf::Object(parent)) = (self.walk, &row.of) {
            let mut level = QueryTable::new(
                self.query,
                self.columns,
                self.tree,
                Body::Objects(links::referenced(snapshot, parent, walk.inbound)),
                self.input.clone(),
            );
            level.walk = Some(Walk {
                parent: Some(parent),
                ..walk
            });
            return Ok(level);
        }
        if let RowOf::Heading(Heading::Elements(number, length)) = row.of {
            return Ok(QueryTable::new(
                self.query,
                self.columns,
                self.tree,
                Body::Elements(number, length),
                self.input.clone(),
            ));
        }
        let objects = |numbers: Vec<u32>, parent: Option<u32>| {
            let mut level = QueryTable::new(
                self.query,
                self.columns,
                self.tree,
                Body::Objects(numbers),
                self.input.clone(),
            );
            level.dominated = Some(parent);
            level
        };
        if let RowOf::Roots(roots) = &row.of {
            let mut level = QueryTable::new(
                self.query,
                self.columns,
                self.tree,
                Body::Objects(roots.set.0.clone()),
                self.input.clone(),
            );
            level.walk = Some(Walk {
                inbound: false,
                parent: None,
            });
            return Ok(level);
        }
        if let RowOf::Path(tree, at) = &row.of {
            let rows = tree.nodes[*at]
                .next
                .iter()
                .map(|&next| source.path_row(tree, next))
                .collect();
            let mut level = QueryTable::new(
                self.query,
                self.columns,
                self.tree,
                Body::Made(rows),
                self.input.clone(),
            );
            level.referrers_of = Some(Some(tree.nodes[*at].number));
            level.paths = self.paths;
            return Ok(level);
        }
        if let RowOf::Merged(merge, place) = &row.of {
            let rows = merge.rows_under(snapshot, dominator, place);
            let mut level = QueryTable::new(
                self.query,
                self.columns,
                true,
                Body::Made(rows),
                self.input.clone(),
            );
            level.merged_under = self.merged_under.map(|_| Some(place.nodes[0]));
            level.paths = self.paths;
            return Ok(level);
        }
        let mut rows = match &row.of {
            RowOf::Heading(Heading::Rows(rows)) => rows.to_vec(),
            RowOf::Heading(Heading::Elements(..)) | RowOf::Value(_) => Vec::new(),
            &RowOf::Object(parent) => {
                return Ok(objects(source.dominated(parent).collect(), Some(parent)));
            }
            RowOf::Dominators(group) => match &group.under {
                Under::Objects(own) => return Ok(objects(own.clone(), None)),
                Under::Groups(rows) => rows.clone(),
                Under::ByClass(own) => {
                    let under = own.iter().flat_map(|&number| source.dominated(number));
                    source.dominators_by_class(under)
                }
            },
            RowOf::Group(group) => group.rows.clone(),
            RowOf::Node(_, rows) => rows.to_vec(),
            RowOf::Section(section) => section.rows.clone(),
            RowOf::Roots(_) => Vec::new(), // answered above
            RowOf::Paths(merged, nodes) => {
                let rows = merged.rows_under(snapshot, merged, nodes);
                if self.columns == component_report::COLUMNS {
                    let rows = rows.into_iter();
                    rows.map(component_report::from_reference_leak).collect()
                } else {
                    rows
                }
            }
            RowOf::Members(above) => {
                let set = referenced_by_any(snapshot, &above.numbers, above.inbound);
                source.by_class(&set, above.inbound, Some(above))
            }
            RowOf::Class(_) | RowOf::Keepers(_) | RowOf::Path(..) | RowOf::Merged(..) => Vec::new(),
            RowOf::Loader(explorer, at) => explorer.rows_under(explorer, *at),
            &RowOf::Local(number) => threads::referenced_rows(snapshot, dominator, number),
        };
        if self.columns == finalizers::COLUMNS {
            // Rows that `threads` made have fewer cells.
            rows.iter_mut()
                .for_each(|row| row.cells.resize(self.columns.len(), CellValue::Null));
        }
        Ok(QueryTable::new(
            self.query,
            self.columns,
            self.tree,
            Body::Made(rows),
            self.input.clone(),
        ))
    }

    /// Whether `row` of a tree has rows under it.
    pub fn has_children(
        &self,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
        row: &Row,
    ) -> bool {
        match &row.of {
            &RowOf::Object(number) if self.walk.is_some() => {
                let inbound = self.walk.is_some_and(|walk| walk.inbound);
                links::any(snapshot, number, inbound)
            }
            RowOf::Object(number) if self.tree => source_dominates(snapshot, dominator, *number),
            RowOf::Group(group) => !group.rows.is_empty(),
            RowOf::Path(tree, at) => !tree.nodes[*at].next.is_empty(),
            RowOf::Merged(merge, place) => merge.has_rows_under(place),
            RowOf::Dominators(group) => match &group.under {
                Under::ByClass(own) => own
                    .iter()
                    .any(|&number| source_dominates(snapshot, dominator, number)),
                Under::Objects(own) => !own.is_empty(),
                Under::Groups(rows) => !rows.is_empty(),
            },
            &RowOf::Local(number) => links::any(snapshot, number, false),
            RowOf::Node(_, rows) => !rows.is_empty(),
            RowOf::Section(section) => !section.rows.is_empty(),
            RowOf::Roots(_) => true,
            RowOf::Paths(merged, nodes) => merged.has_rows_under(nodes),
            RowOf::Loader(explorer, at) => explorer.has_rows_under(*at),
            RowOf::Heading(Heading::Rows(rows)) => !rows.is_empty(),
            &RowOf::Heading(Heading::Elements(_, length)) => length > 0,
            RowOf::Members(members) => members.numbers.iter().any(|&number| {
                if members.inbound {
                    snapshot.incoming_numbers(number).next().is_some()
                } else {
                    snapshot.outgoing_numbers(number).next().is_some()
                }
            }),
            _ => false,
        }
    }

    /// What row `number` (from 1) stands for.
    pub fn selection(
        &self,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
        number: usize,
        dominated: bool,
    ) -> Result<Selection, String> {
        let row = row_at(self, number, snapshot, dominator)?;
        let row = row.as_ref();
        let objects = self.set_of(snapshot, [row], dominated)?.0.len();
        let (description, oql) = match &row.of {
            RowOf::Keepers(keepers) => {
                let name = |id| snapshot.class_name(id).unwrap_or(UNKNOWN);
                let what = match (keepers.class, dominated) {
                    (Some(class), false) => {
                        format!(
                            "instances of {} that directly dominate the query's objects",
                            name(class)
                        )
                    }
                    (Some(class), true) => {
                        format!(
                            "the query's objects dominated by instances of {}",
                            name(class)
                        )
                    }
                    (None, false) => "no object".to_string(),
                    (None, true) => "the query's objects that nothing dominates".to_string(),
                };
                (what, None)
            }
            RowOf::Group(group) => (group.what.clone(), None),
            RowOf::Merged(_, place) => {
                let first = place.nodes[0];
                let name = snapshot
                    .class_name(snapshot.class_of(first))
                    .unwrap_or(UNKNOWN);
                let what = match (dominated, place.nodes.len()) {
                    (false, 1) => {
                        format!("{name} @ 0x{:08X}", snapshot.object_ids().0[first as usize])
                    }
                    (false, _) => format!("instances of {name} on the paths"),
                    (true, _) => format!("the query's objects reached through {name}"),
                };
                (what, None)
            }
            RowOf::Dominators(group) => (group.what.clone(), None),
            RowOf::Section(section) | RowOf::Roots(section) => (section.what.clone(), None),
            RowOf::Paths(..) => (
                "objects on the paths to the leaking referents".to_string(),
                None,
            ),
            RowOf::Members(members) => {
                let name = |of: &Members| snapshot.class_name(of.class).unwrap_or(UNKNOWN);
                let mut what = format!("instances of {}", name(members));
                let (link, mut above) = match members.inbound {
                    false => ("referenced by", &members.above),
                    true => ("referencing", &members.above),
                };
                while let Some(row) = above {
                    what = format!("{what} {link} instances of {}", name(row));
                    above = &row.above;
                }
                (what, None)
            }
            RowOf::Value(None) | RowOf::Heading(_) => ("no object".to_string(), None),
            RowOf::Loader(explorer, at) => (explorer.label(*at).to_string(), None),
            RowOf::Object(_)
            | RowOf::Node(..)
            | RowOf::Local(_)
            | RowOf::Value(Some(_))
            | RowOf::Path(..) => {
                let at = match &row.of {
                    &RowOf::Object(at)
                    | &RowOf::Node(at, _)
                    | &RowOf::Local(at)
                    | &RowOf::Value(Some(at)) => at,
                    RowOf::Path(tree, node) => tree.nodes[*node].number,
                    _ => unreachable!("matched above"),
                };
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

    /// What the second set of a row is called, where rows have two.
    pub fn other_set(&self) -> Option<&'static str> {
        match self.query {
            IMMEDIATE_DOMINATORS => Some("Dominated objects"),
            MERGE_PATHS => Some("Referenced objects"),
            _ => None,
        }
    }

    /// [`Self::objects_of`] `rows`, or with `dominated` their second sets.
    pub fn set_of<'a>(
        &self,
        snapshot: &impl Snapshot,
        rows: impl IntoIterator<Item = &'a Row>,
        dominated: bool,
    ) -> Result<ObjectSet, String> {
        if !dominated {
            return Ok(self.objects_of(snapshot, rows));
        }
        let mut numbers = Vec::new();
        for row in rows {
            match &row.of {
                RowOf::Keepers(keepers) => numbers.extend(&keepers.dominated),
                RowOf::Merged(merge, place) => numbers.extend(merge.referenced(place).0),
                _ => {
                    return Err(format!(
                        "only a row of {IMMEDIATE_DOMINATORS} or {MERGE_PATHS} has a second set"
                    ))
                }
            }
        }
        Ok(ObjectSet::new(numbers))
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
                &RowOf::Object(number)
                | &RowOf::Node(number, _)
                | &RowOf::Local(number)
                | &RowOf::Value(Some(number)) => numbers.push(number),
                RowOf::Value(None) | RowOf::Heading(_) => {}
                RowOf::Members(members) => numbers.extend(&members.numbers),
                RowOf::Section(section) | RowOf::Roots(section) => {
                    numbers.extend(&section.set.0);
                }
                RowOf::Paths(_, nodes) => numbers.extend(nodes.iter()),
                RowOf::Loader(explorer, at) => numbers.extend(explorer.object(*at)),
                RowOf::Path(tree, at) => numbers.push(tree.nodes[*at].number),
                RowOf::Merged(_, place) => numbers.extend(&place.nodes),
                RowOf::Dominators(group) => group.add_to(&mut numbers),
                RowOf::Keepers(keepers) => numbers.extend(&keepers.dominators),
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

fn source_dominates(snapshot: &impl Snapshot, dominator: &DominatorTree, number: u32) -> bool {
    let id = snapshot.object_ids().0[number as usize];
    dominator.dominated_by(id).len() > 0
}

fn all_elements(snapshot: &impl Snapshot, number: u32, length: usize) -> Vec<Row> {
    (0..length)
        .take_while(|_| !stop_asked())
        .map(|at| inspect::element_row(snapshot, number, at))
        .collect()
}

/// The most objects [`select_oql`] names one by one.
const OQL_MOST_OBJECTS: usize = 1_000;

/// An OQL select of exactly the objects of `set`, ending in `;`: by class name
/// where the set is every instance of its classes, else object by object.
/// `None` for an empty set, or one the language cannot name: more classes than
/// `FROM` takes, a name it cannot quote, or too many objects to write out.
pub fn select_oql(snapshot: &impl Snapshot, set: &ObjectSet) -> Option<String> {
    let mut names = Vec::new();
    for &number in set.numbers() {
        let name = snapshot.class_name(snapshot.class_of(number))?;
        if !names.contains(&name) {
            if names.len() == MAX_MULTI_CLASS_FROM_LIST_SIZE {
                return None;
            }
            names.push(name);
        }
    }
    let mut select = select_from(names.first()?)?;
    for name in &names[1..] {
        let quoted = select_from(name)?;
        select = format!("{select}, {}", quoted.strip_prefix("SELECT * FROM ")?);
    }
    let all = (0..snapshot.object_ids().0.len() as u32)
        .filter(|&number| {
            let name = snapshot.class_name(snapshot.class_of(number));
            name.is_some_and(|name| names.contains(&name))
        })
        .count();
    if all == set.numbers().len() {
        return Some(format!("{select};"));
    }
    if set.numbers().len() > OQL_MOST_OBJECTS {
        return None;
    }
    let wanted: Vec<String> = set
        .numbers()
        .iter()
        .map(|&number| format!("@objectId = {}", snapshot.object_ids().0[number as usize]))
        .collect();
    Some(format!("{select} WHERE {};", wanted.join(" OR ")))
}

/// `SELECT * FROM` a class by its exact name; `None` if the name cannot be
/// quoted or would be read as a pattern.
fn select_from(name: &str) -> Option<String> {
    let quote = ['"', '\''].into_iter().find(|&q| !name.contains(q))?;
    (!name.contains('*')).then(|| format!("SELECT * FROM {quote}{name}{quote}"))
}

/// `list_objects` of a set already at hand, such as the one a row stands for.
fn list_set(set: ObjectSet, snapshot: &impl Snapshot, dominator: &DominatorTree) -> QueryTable {
    let source = Source::new(snapshot, dominator);
    let body = source.list_objects(&set);
    let mut table = QueryTable::new("list_objects", LIST_COLUMNS, true, body, Some(set));
    table.walk = Some(Walk {
        inbound: false,
        parent: None,
    });
    table
}

fn row_at<'a>(
    table: &'a QueryTable,
    number: usize,
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
) -> Result<Cow<'a, Row>, String> {
    number
        .checked_sub(1)
        .filter(|&at| at < table.len())
        .map(|at| table.row(at, snapshot, dominator))
        .ok_or_else(|| format!("no row {number}: there are {}", table.len()))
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
        let row = row_at(&table, number, snapshot, dominator)?;
        table = table.below(&row, snapshot, dominator)?;
        table.arrange(arrange, snapshot, dominator)?;
    }
    Ok(table)
}

/// `list_objects` of what row `number` (from 1) of `table` stands for, or with
/// `dominated` of its second set.
pub fn open_row(
    table: &QueryTable,
    number: usize,
    dominated: bool,
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
) -> Result<QueryTable, String> {
    let row = row_at(table, number, snapshot, dominator)?;
    let set = table.set_of(snapshot, [row.as_ref()], dominated)?;
    Ok(list_set(set, snapshot, dominator))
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
    run_query_on(command, None, snapshot, dominator, &KeptPaths::default())
}

/// [`run_query`] with `given` objects, such as those of selected rows, joined
/// to the values' objects, for a caller that keeps merged paths between runs.
pub fn run_query_on(
    command: &[String],
    given: Option<ObjectSet>,
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    kept: &KeptPaths,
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
    let mut skipped = SKIPPED_BY_DEFAULT;
    let mut excludes = Vec::new();
    let mut through = HashSet::new();
    let mut ignored = Vec::new();
    let mut wanted = None;
    let mut group_by = None;
    let mut threshold = None;
    let mut own = HashMap::new();
    let mut skip = None;
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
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
                    (FlagValue::Text(_), None) => {
                        let value = arguments
                            .next()
                            .ok_or_else(|| format!("-{flag} needs a value"))?;
                        match spec.name {
                            SKIP => skipped = value,
                            EXCLUDES => excludes.push(value.as_str()),
                            THROUGH => through
                                .extend(value.split([',', ' ']).filter(|field| !field.is_empty())),
                            EXCLUDED => ignored.extend(value.split_whitespace()),
                            GROUP_BY => group_by = Some(value.as_str()),
                            CUSTOM_CLASS | SIZE_ATTRIBUTE | ARRAY_ATTRIBUTE | KEY_ATTRIBUTE
                            | VALUE_ATTRIBUTE | PATTERN | FIELD | MINIMUM_WASTE
                            | REFERENT_ATTRIBUTE | SAMPLE | NUMBER => {
                                own.insert(spec.name, value.as_str());
                            }
                            _ => wanted = Some(value.as_str()),
                        }
                    }
                    (FlagValue::Text(_), Some(_)) => {
                        return Err(format!("-{flag} takes its value as the next argument"));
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
    if no_objects && matches!(query.objects, Objects::Required | Objects::One) {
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
    // With fields or exclusions the set is made from the objects themselves.
    if (query.name == SHOW_RETAINED_SET && through.is_empty())
        || (query.name == CUSTOMIZED_RETAINED_SET && ignored.is_empty())
    {
        flags.insert(RETAINED);
    }
    let input = if no_objects {
        None
    } else {
        let given = given.map_or_else(Vec::new, |set| set.0);
        Some(object_set(given, &values, &flags, snapshot, dominator)?)
    };
    let input = match input {
        Some(set) if !through.is_empty() => Some(ObjectSet(paths::retained_through(
            snapshot, &set.0, through,
        ))),
        Some(set) if !ignored.is_empty() => {
            Some(ObjectSet(retained_ignoring(snapshot, &set.0, &ignored)?))
        }
        input => input,
    };
    if query.objects == Objects::One && input.as_ref().is_some_and(|set| set.0.len() != 1) {
        return Err(format!("query '{name}' needs exactly one object"));
    }
    let keeper_skip = (query.name == IMMEDIATE_DOMINATORS)
        .then(|| class_name_regex(skipped))
        .transpose()?;
    let given_excludes = &excludes;
    let path_options = matches!(query.name, PATH2GC | MERGE_PATHS)
        .then(|| path_options(&excludes, wanted))
        .transpose()?;
    let merge_grouping = match group_by {
        None => Grouping::Roots,
        Some(given) => {
            MERGE_GROUPINGS
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(given))
                .ok_or_else(|| {
                    let names = MERGE_GROUPINGS.map(|(name, _)| name).join(", ");
                    format!("-{GROUP_BY} takes one of {names}, not '{given}'")
                })?
                .1
        }
    };
    let source = Source {
        snapshot,
        dominator,
        threshold,
        skip,
        part: groupings.first().copied(),
    };
    let shows_tree = matches!(query.name, DOMINATOR_TREE | SHOW_DOMINATOR_TREE);
    let mut columns = query.columns;
    if query.name == TOP_CONSUMERS {
        columns = match source.part {
            Some(BY_PACKAGE) => PACKAGE_COLUMNS,
            Some(_) => CONSUMER_GROUP_COLUMNS,
            None => columns,
        };
    }
    let mut note = None;
    let mut body = match query.name {
        ARRAYS_BY_SIZE => Body::Made(collections::arrays_by_size(
            snapshot,
            dominator,
            input.as_ref(),
        )),
        CONSTANT_ARRAYS => Body::Made(collections::constant_arrays::constant_arrays(
            snapshot,
            dominator,
            input.as_ref(),
        )?),
        name if name == REFERENCES_STATISTICS || STRENGTHS.iter().any(|s| s.0 == name) => {
            let references = match STRENGTHS.iter().find(|s| s.0 == name) {
                Some(&(_, class)) => reference_statistics::instances(snapshot, dominator, class),
                None => input.as_ref().map_or_else(Vec::new, |set| set.0.clone()),
            };
            let attribute = own.get(REFERENT_ATTRIBUTE).copied().unwrap_or("referent");
            let (rows, missing) =
                reference_statistics::table(snapshot, dominator, &references, attribute)?;
            note = missing;
            Body::Made(rows)
        }
        CHAR_WASTE => {
            let minimum = own.get(MINIMUM_WASTE).map_or(Ok(50), |given| {
                given
                    .parse()
                    .map_err(|_| format!("-{MINIMUM_WASTE} takes a whole number, not '{given}'"))
            })?;
            Body::Objects(collections::char_waste::wasting_arrays(snapshot, minimum)?)
        }
        FIND_STRINGS => {
            let pattern = own.get(PATTERN).filter(|pattern| !pattern.is_empty());
            let pattern = pattern.ok_or_else(|| format!("{FIND_STRINGS} needs -{PATTERN}"))?;
            Body::Made(collections::strings::find_strings(
                snapshot,
                dominator,
                input.as_ref(),
                pattern,
            )?)
        }
        GROUP_BY_VALUE => Body::Made(match input.as_ref() {
            Some(set) => collections::strings::group_by_value(
                snapshot,
                dominator,
                set,
                own.get(FIELD).copied(),
            )?,
            None => Vec::new(),
        }),
        COLLISION_RATIO => {
            let custom = custom_collection(query.name, &own)?;
            let (rows, left_out) = collections::collision_ratio(
                snapshot,
                dominator,
                input.as_ref(),
                threshold.unwrap_or(5),
                custom,
            )?;
            note = left_out;
            Body::Made(rows)
        }
        LIST_VALUES | SET_VALUES => {
            let custom = custom_collection(query.name, &own)?;
            let wanted = if query.name == LIST_VALUES {
                collections::values::Wanted::List
            } else {
                collections::values::Wanted::Set
            };
            // These take one object, so there is a set.
            let none = ObjectSet::new(Vec::new());
            let set = input.as_ref().unwrap_or(&none);
            let values = collections::values::values(snapshot, set, wanted, custom)?;
            Body::Objects(values)
        }
        HASH_ENTRIES => {
            let custom = custom_collection(query.name, &own)?;
            let (rows, left_out) =
                collections::entries::hash_entries(snapshot, input.as_ref(), custom)?;
            note = left_out;
            Body::Made(rows)
        }
        COLLECTIONS_BY_SIZE | FILL_RATIO | ARRAY_FILL_RATIO => {
            let custom = custom_collection(query.name, &own)?;
            let (rows, left_out) = if query.name == COLLECTIONS_BY_SIZE {
                collections::grouped_by_size(snapshot, dominator, input.as_ref(), custom)?
            } else {
                let top = if query.name == FILL_RATIO {
                    collections::COLLECTION_TOP
                } else {
                    collections::ARRAY_TOP
                };
                let segments = threshold.unwrap_or(5);
                collections::fill_ratio(snapshot, dominator, input.as_ref(), top, segments, custom)?
            };
            note = left_out;
            Body::Made(rows)
        }
        SAMPLE_OBJECTS => {
            // These take objects, so there is a set.
            let none = ObjectSet::new(Vec::new());
            Body::Objects(selection::sample(
                snapshot,
                dominator,
                input.as_ref().unwrap_or(&none),
                own.get(SAMPLE).copied(),
                own.get(NUMBER).copied(),
            )?)
        }
        SELECT_BY_FIELD => {
            let field = own.get(FIELD).filter(|field| !field.is_empty());
            let field = field.ok_or_else(|| format!("{SELECT_BY_FIELD} needs -{FIELD}"))?;
            let none = ObjectSet::new(Vec::new());
            let (objects, left_out) =
                selection::by_field(snapshot, input.as_ref().unwrap_or(&none), field)?;
            note = left_out;
            Body::Objects(objects)
        }
        FINALIZER_OVERVIEW => Body::Made(finalizers::overview(snapshot, dominator)?),
        UNREACHABLE_OBJECTS => Body::Made(basics::unreachable_objects(snapshot)?),
        SYSTEM_PROPERTIES => Body::Made(basics::system_properties(snapshot)?),
        THREAD_OVERVIEW => Body::Made(threads::thread_overview(
            snapshot,
            dominator,
            input.as_ref(),
        )?),
        THREAD_DETAILS | THREAD_STACK => {
            // These take objects, so there is a set.
            let none = ObjectSet::new(Vec::new());
            let set = input.as_ref().unwrap_or(&none);
            let names: Vec<&str> = THREAD_COLUMNS.iter().map(|column| column.name).collect();
            Body::Made(if name.as_str() == THREAD_STACK {
                threads::thread_stack(snapshot, set)?
            } else {
                threads::thread_details(snapshot, dominator, set, &names)?
            })
        }
        GC_ROOTS => Body::Made(roots::gc_roots(snapshot)),
        DUPLICATE_CLASSES => Body::Made(loaders::duplicate_classes(snapshot)),
        CLASS_LOADER_EXPLORER => Body::Made(loaders::class_loader_explorer(
            snapshot,
            input.as_ref(),
            flags.contains(TREE),
        )?),
        _ => (query.rows)(&source, input.as_ref()),
    };
    // A set says which loaders to list; each row's classes stay whole.
    let input = input.filter(|_| query.name != CLASS_LOADER_EXPLORER);
    // Only a histogram takes these flags, and its rows are made.
    if let Body::Made(rows) = &mut body {
        if flags.contains(MIN_RETAINED_SIZE) {
            columns = HISTOGRAM_MIN_RETAINED_COLUMNS;
            source.add_min_retained_sizes(rows, input.as_ref());
        }
    }
    let mut dominated = None;
    if shows_tree {
        let top = match &input {
            Some(set) => source.top_of(set),
            None => source.top_dominators().collect(),
        };
        match groupings.first() {
            None => {
                body = Body::Objects(top);
                dominated = Some(None);
            }
            Some(&grouping) => {
                columns = GROUPED_TREE_COLUMNS;
                body = Body::Made(source.group_dominators(top.into_iter(), grouping));
            }
        }
    }
    if let (CLASS_REFERENCES, Some(set)) = (query.name, &input) {
        body = Body::Made(source.by_class(set, flags.contains(INBOUND), None));
    }
    if let (Some(skip), Some(set)) = (&keeper_skip, &input) {
        body = Body::Made(source.keepers(set, skip));
    }
    let mut found = None;
    let mut merged_under = None;
    if let (MERGE_PATHS, Some((excludes, _)), Some(set)) = (query.name, &path_options, &input) {
        // What was typed, or the default, whatever its spacing.
        let words = excludes_given(given_excludes).flat_map(str::split_whitespace);
        let words = words.collect::<Vec<_>>().join(" ");
        let tree = kept.get_or_search(&set.0, &words, || {
            let excluded = excluded_classes(snapshot, excludes);
            paths::merge(snapshot, dominator, &set.0, &excluded)
        });
        found = Some(paths::PathsFound {
            count: tree.reached,
            more: false,
            excluding: tree.excluding,
            of: Some(tree.of),
        });
        let merge = Arc::new(Merge {
            tree,
            grouping: merge_grouping,
        });
        body = Body::Made(merge.top(snapshot, dominator));
        if merge_grouping == Grouping::Roots {
            merged_under = Some(None);
        } else {
            columns = merged_paths::CLASS_COLUMNS;
        }
    } else if let (Some((excludes, wanted)), Some(set)) = (&path_options, &input) {
        let excluded = excluded_classes(snapshot, excludes);
        let tree = paths::search(snapshot, set.0[0], &excluded, *wanted);
        body = Body::Made(vec![source.path_row(&tree, 0)]);
        found = Some(tree.found);
    }
    // `top_consumers` makes its groups itself; only its packages are a tree.
    // A dominator tree is grouped above.
    let tree = if query.name == TOP_CONSUMERS {
        source.part == Some(BY_PACKAGE)
    } else if let (Some(&grouping), false, Body::Made(rows)) =
        (groupings.first(), shows_tree, &mut body)
    {
        *rows = source.group(std::mem::take(rows), grouping);
        true
    } else {
        query.tree || !groupings.is_empty()
    };
    let mut table = QueryTable::new(query.name, columns, tree, body, input);
    table.dominated = dominated;
    table.paths = found;
    table.referrers_of = found.filter(|found| found.of.is_none()).map(|_| None);
    table.merged_under = merged_under;
    table.note = note;
    if matches!(
        query.name,
        LIST_OBJECTS | LIST_VALUES | SET_VALUES | SAMPLE_OBJECTS | SELECT_BY_FIELD
    ) {
        table.walk = Some(Walk {
            inbound: flags.contains(INBOUND),
            parent: None,
        });
    }
    // Its rows open to the strings that use each array.
    if query.name == CHAR_WASTE {
        table.walk = Some(Walk {
            inbound: true,
            parent: None,
        });
    }
    Ok(table)
}

/// The values of `-excludes`, or the default when there are none.
fn excludes_given<'a>(values: &'a [&'a str]) -> impl Iterator<Item = &'a str> {
    let default: &[&str] = match values {
        [] => &[paths::DEFAULT_EXCLUDES],
        _ => values,
    };
    default.iter().copied()
}

/// `-excludes` and `-numberOfPaths` as given, or what they are when left out.
fn path_options(excludes: &[&str], wanted: Option<&str>) -> Result<(Vec<Exclude>, usize), String> {
    let excludes = excludes_given(excludes)
        .flat_map(str::split_whitespace)
        .map(exclusion)
        .collect::<Result<_, String>>()?;
    let wanted = wanted.unwrap_or("30");
    let wanted = wanted
        .parse()
        .ok()
        .filter(|&paths| paths > 0)
        .ok_or_else(|| format!("-{NUMBER_OF_PATHS} needs a number from 1, not '{wanted}'"))?;
    Ok((excludes, wanted))
}

/// One `class[:field,field]`.
fn exclusion(entry: &str) -> Result<Exclude, String> {
    let (class, fields) = match entry.split_once(':') {
        Some((class, fields)) => (class, Some(fields)),
        None => (entry, None),
    };
    Ok(Exclude {
        class: class_name_regex(class)?,
        fields: fields.map(|fields| fields.split(',').map(str::to_string).collect()),
    })
}

/// The customized retained set of `members`: `entries` name classes or
/// addresses whose references do not count. Each must name something.
fn retained_ignoring(
    snapshot: &impl Snapshot,
    members: &[u32],
    entries: &[&str],
) -> Result<Vec<u32>, String> {
    let mut classes = Vec::new();
    let mut objects: HashMap<u32, Option<HashSet<&str>>> = HashMap::new();
    for &entry in entries {
        if let Some(hex) = entry.strip_prefix("0x") {
            let (address, fields) = match hex.split_once(':') {
                Some((address, fields)) => (address, Some(fields.split(',').collect())),
                None => (hex, None),
            };
            let number = u64::from_str_radix(address, 16)
                .ok()
                .and_then(|address| snapshot.number_of(address))
                .ok_or_else(|| format!("-{EXCLUDED}: no object at 0x{address}"))?;
            objects.insert(number, fields);
        } else {
            let class = exclusion(entry)?;
            let named = |info: &ClassInfo| {
                let name = info.name.as_deref();
                name.is_some_and(|name| class.class.is_match(name))
            };
            if !snapshot.classes().any(named) {
                return Err(format!("-{EXCLUDED}: no class matches '{entry}'"));
            }
            classes.push(class);
        }
    }
    let classes = excluded_classes(snapshot, &classes);
    Ok(paths::retained_without(
        snapshot, members, &classes, &objects,
    ))
}

/// The fields left out for each class an entry names, or one of its
/// superclasses; `None` leaves out all.
fn excluded_classes<'a>(
    snapshot: &impl Snapshot,
    excludes: &'a [Exclude],
) -> HashMap<u64, Option<HashSet<&'a str>>> {
    let mut excluded: HashMap<u64, Option<HashSet<&str>>> = HashMap::new();
    for exclude in excludes {
        let named: HashSet<ClassId> = snapshot
            .classes()
            .filter(|class| {
                let name = class.name.as_deref();
                name.is_some_and(|name| exclude.class.is_match(name))
            })
            .map(|class| class.class_obj_id)
            .collect();
        if named.is_empty() {
            continue;
        }
        for class in snapshot.classes() {
            if !named.contains(&class.class_obj_id) && !extends(snapshot, class, &named) {
                continue;
            }
            let fields = excluded
                .entry(class.class_obj_id)
                .or_insert_with(|| Some(HashSet::new()));
            match (&exclude.fields, fields) {
                (Some(more), Some(fields)) => fields.extend(more.iter().map(String::as_str)),
                (None, fields) => *fields = None,
                (Some(_), None) => {}
            }
        }
    }
    excluded
}

/// The user's own collection class, if the arguments name one.
fn custom_collection<'a>(
    query: &str,
    given: &HashMap<&str, &'a str>,
) -> Result<Option<collections::Custom<'a>>, String> {
    if given.is_empty() {
        return Ok(None);
    }
    let named = |name: &str| given.get(name).copied().filter(|value| !value.is_empty());
    let array = named(ARRAY_ATTRIBUTE);
    if query == HASH_ENTRIES {
        return match (
            named(CUSTOM_CLASS),
            array,
            named(KEY_ATTRIBUTE),
            named(VALUE_ATTRIBUTE),
        ) {
            (Some(class), Some(array), Some(key), Some(value)) => Ok(Some(collections::Custom {
                class,
                // Entries are read from the table itself.
                size: "",
                array: Some(array),
                entry: Some(collections::entries::Names { key, value }),
            })),
            _ => Err(format!(
                "give -{CUSTOM_CLASS}, -{ARRAY_ATTRIBUTE}, -{KEY_ATTRIBUTE} and \
                 -{VALUE_ATTRIBUTE} together, or none"
            )),
        };
    }
    if query == SET_VALUES {
        return match (named(CUSTOM_CLASS), array, named(KEY_ATTRIBUTE)) {
            (Some(class), Some(array), Some(key)) => Ok(Some(collections::Custom {
                class,
                size: "",
                array: Some(array),
                entry: Some(collections::entries::Names { key, value: key }),
            })),
            _ => Err(format!(
                "give -{CUSTOM_CLASS}, -{ARRAY_ATTRIBUTE} and -{KEY_ATTRIBUTE} together, or none"
            )),
        };
    }
    let wants_array = matches!(query, FILL_RATIO | COLLISION_RATIO);
    match (named(CUSTOM_CLASS), named(SIZE_ATTRIBUTE)) {
        (Some(class), Some(size)) if !wants_array || array.is_some() => {
            Ok(Some(collections::Custom {
                class,
                size,
                array,
                entry: None,
            }))
        }
        _ if wants_array => Err(format!(
            "give -{CUSTOM_CLASS}, -{SIZE_ATTRIBUTE} and -{ARRAY_ATTRIBUTE} together, or none"
        )),
        _ => Err(format!(
            "give -{CUSTOM_CLASS} and -{SIZE_ATTRIBUTE} together, or neither"
        )),
    }
}

fn object_set(
    mut numbers: Vec<u32>,
    values: &[&str],
    flags: &HashSet<&str>,
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
) -> Result<ObjectSet, String> {
    let mut classes: HashSet<ClassId> = HashSet::new();
    // Each select walks the heap: with several, their counts would go back,
    // so the values are counted instead.
    let mut several =
        (values.len() > 1).then(|| Progress::new(OperationPhase::Analyzing, "steps", values.len()));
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
        if let Some(progress) = &mut several {
            progress.step();
        }
    }
    if let Some(progress) = several {
        progress.finish();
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
        walk(OperationPhase::Analyzing, "objects", 0..count)
            .filter(|&n| classes.contains(&snapshot.class_of(n))),
    );
}

/// What a query's rows are made from. `Snapshot` cannot be a trait object, so
/// the queries read it through this.
trait Rows {
    fn histogram(&self, input: Option<&ObjectSet>) -> Vec<Row>;
    fn list_objects(&self, input: &ObjectSet) -> Body;
    fn top_consumers(&self, input: Option<&ObjectSet>) -> Vec<Row>;
    fn find_leaks(&self) -> Vec<Row>;
    fn big_drops(&self) -> Vec<Row>;
    fn reference_leaks(&self, input: &ObjectSet) -> Vec<Row>;
    fn component_report(&self, input: &ObjectSet) -> Vec<Row>;
    fn component_report_top(&self) -> Vec<Row>;
    fn heap_dump_overview(&self) -> Vec<Row>;
    fn biggest_objects(&self) -> Vec<Row>;
    fn object_info(&self, input: Option<&ObjectSet>) -> Body;
    fn object_values(&self, input: &ObjectSet) -> Vec<Row>;
    fn reference_fields(&self, input: &ObjectSet) -> Vec<Row>;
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

fn histogram(source: &dyn Rows, input: Option<&ObjectSet>) -> Body {
    Body::Made(source.histogram(input))
}

fn list_objects(source: &dyn Rows, input: Option<&ObjectSet>) -> Body {
    input.map_or_else(|| Body::Objects(Vec::new()), |set| source.list_objects(set))
}

fn object_info(rows: &dyn Rows, set: Option<&ObjectSet>) -> Body {
    rows.object_info(set)
}

fn object_values(rows: &dyn Rows, set: Option<&ObjectSet>) -> Body {
    Body::Made(set.map_or_else(Vec::new, |set| rows.object_values(set)))
}

fn reference_fields(rows: &dyn Rows, set: Option<&ObjectSet>) -> Body {
    Body::Made(set.map_or_else(Vec::new, |set| rows.reference_fields(set)))
}

/// The rows are made by [`run_query_on`], which can say why there are none.
fn made_by_the_caller(_: &dyn Rows, _: Option<&ObjectSet>) -> Body {
    Body::Made(Vec::new())
}

/// The rows are made by [`run_query_on`], which knows the direction.
fn class_references(_: &dyn Rows, _: Option<&ObjectSet>) -> Body {
    Body::Made(Vec::new())
}

/// The rows are made by [`run_query_on`], which knows the grouping.
fn dominator_tree(_: &dyn Rows, _: Option<&ObjectSet>) -> Body {
    Body::Made(Vec::new())
}

fn top_consumers(source: &dyn Rows, input: Option<&ObjectSet>) -> Body {
    Body::Made(source.top_consumers(input))
}

fn find_leaks(source: &dyn Rows, _: Option<&ObjectSet>) -> Body {
    Body::Made(source.find_leaks())
}

fn big_drops(source: &dyn Rows, _: Option<&ObjectSet>) -> Body {
    Body::Made(source.big_drops())
}

fn reference_leaks(source: &dyn Rows, input: Option<&ObjectSet>) -> Body {
    Body::Made(input.map_or_else(Vec::new, |set| source.reference_leaks(set)))
}

fn component_report(source: &dyn Rows, input: Option<&ObjectSet>) -> Body {
    Body::Made(input.map_or_else(Vec::new, |set| source.component_report(set)))
}

fn component_report_top(source: &dyn Rows, _: Option<&ObjectSet>) -> Body {
    Body::Made(source.component_report_top())
}

fn heap_dump_overview(source: &dyn Rows, _: Option<&ObjectSet>) -> Body {
    Body::Made(source.heap_dump_overview())
}

fn biggest_objects(source: &dyn Rows, _: Option<&ObjectSet>) -> Body {
    Body::Made(source.biggest_objects())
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

/// The objects that any of `numbers` references, or that reference any.
fn referenced_by_any(snapshot: &impl Snapshot, numbers: &[u32], inbound: bool) -> ObjectSet {
    let mut found = vec![false; snapshot.object_ids().0.len()];
    for &number in walk(OperationPhase::Analyzing, "objects", numbers.iter()) {
        if inbound {
            snapshot
                .incoming_numbers(number)
                .for_each(|at| found[at as usize] = true);
        } else {
            snapshot
                .outgoing_numbers(number)
                .for_each(|at| found[at as usize] = true);
        }
    }
    let numbers = found.iter().enumerate().filter(|(_, &found)| found);
    ObjectSet(numbers.map(|(at, _)| at as u32).collect())
}

/// A row that stands for no object.
fn plain_row(what: &str, cells: Vec<CellValue>) -> Row {
    Row {
        cells,
        of: RowOf::Group(Arc::new(Group {
            what: what.to_string(),
            own: None,
            loader: None,
            rows: Vec::new(),
        })),
    }
}

/// The class name of every object row, each once.
struct ClassNames {
    names: Vec<String>,
    /// The name of the instances of each class, by place in `names`.
    instances: HashMap<ClassId, usize>,
    /// The name of each class object, by its number.
    classes: HashMap<u32, usize>,
}

impl ClassNames {
    fn of(&self, snapshot: &impl Snapshot, number: u32) -> usize {
        match self.classes.get(&number) {
            Some(&at) => at,
            None => {
                let instances = self.instances.get(&snapshot.class_of(number));
                instances.copied().unwrap_or(0)
            }
        }
    }
}

impl<'a, S: Snapshot> Source<'a, S> {
    /// For a query without arguments, or to make more rows of a table.
    fn new(snapshot: &'a S, dominator: &'a DominatorTree) -> Self {
        Self {
            snapshot,
            dominator,
            threshold: None,
            skip: None,
            part: None,
        }
    }

    /// `set` as one row of `class_references` for each class, under `above`.
    fn by_class(&self, set: &ObjectSet, inbound: bool, above: Option<&Arc<Members>>) -> Vec<Row> {
        let mut numbers: HashMap<ClassId, Vec<u32>> = HashMap::new();
        for &number in &set.0 {
            if stop_asked() {
                break;
            }
            let class = self.snapshot.class_of(number);
            numbers.entry(class).or_default().push(number);
        }
        let mut rows = self.histogram(Some(set));
        for row in &mut rows {
            let RowOf::Class(class) = row.of else {
                continue;
            };
            let numbers = numbers.remove(&class).unwrap_or_default();
            let mut earlier = Vec::new();
            let mut higher = above;
            while let Some(members) = higher {
                if members.class == class {
                    earlier.push(&members.numbers);
                }
                higher = members.above.as_ref();
            }
            let seen = numbers
                .iter()
                .filter(|number| {
                    earlier
                        .iter()
                        .any(|in_it| in_it.binary_search(number).is_ok())
                })
                .count();
            let seen = match seen {
                0 => "",
                all if all == numbers.len() => "seen above",
                _ => "partly",
            };
            row.cells.push(CellValue::Str(seen.to_string()));
            row.of = RowOf::Members(Arc::new(Members {
                class,
                numbers,
                inbound,
                above: above.cloned(),
            }));
        }
        rows
    }

    /// The rows of `immediate_dominators`: for each member of `set` the nearest
    /// dominator whose class `skip` does not match, grouped by that class.
    fn keepers(&self, set: &ObjectSet, skip: &Regex) -> Vec<Row> {
        const UNSEEN: u32 = u32::MAX;
        let snapshot = self.snapshot;
        let count = snapshot.object_ids().0.len();
        // By node of the tree: node 0 is the root, node `i + 1` object `i`.
        let mut parent = vec![UNSEEN; count + 1];
        for node in 0..=count as u32 {
            for &child in self.dominator.children(node) {
                parent[child as usize] = node;
            }
        }
        // By node: the nearest node from it upwards that is not skipped. Kept
        // so that a long chain is walked once.
        let mut kept = vec![UNSEEN; count + 1];
        kept[0] = 0;
        let mut skipped: HashMap<ClassId, bool> = HashMap::new();
        let mut counted = vec![false; count];
        let mut rows: HashMap<Option<ClassId>, (Vec<u32>, Vec<u32>)> = HashMap::new();
        let mut chain = Vec::new();
        let members = walk(OperationPhase::Analyzing, "objects", set.0.iter().copied());
        for number in members {
            let mut node = parent[number as usize + 1];
            // No GC root leads to it.
            if node == UNSEEN {
                continue;
            }
            while kept[node as usize] == UNSEEN {
                let class = snapshot.class_of(node - 1);
                let skips = *skipped.entry(class).or_insert_with(|| {
                    skip.is_match(snapshot.class_name(class).unwrap_or(UNKNOWN))
                });
                if !skips {
                    break;
                }
                chain.push(node);
                node = parent[node as usize];
            }
            let keeper = match kept[node as usize] {
                UNSEEN => node,
                keeper => keeper,
            };
            kept[node as usize] = keeper;
            for node in chain.drain(..) {
                kept[node as usize] = keeper;
            }
            let dominator = keeper.checked_sub(1);
            let class = dominator.map(|number| snapshot.class_of(number));
            let (dominators, dominated) = rows.entry(class).or_default();
            dominated.push(number);
            if let Some(number) = dominator {
                if !std::mem::replace(&mut counted[number as usize], true) {
                    dominators.push(number);
                }
            }
        }

        let shallow = |numbers: &[u32]| {
            numbers
                .iter()
                .map(|&number| snapshot.shallow_size(number) as i64)
                .sum::<i64>()
        };
        let mut rows: Vec<(i64, &str, Option<ClassId>, Row)> = rows
            .into_iter()
            .map(|(class, (mut dominators, dominated))| {
                dominators.sort_unstable();
                let name = class.map_or(ROOT, |id| snapshot.class_name(id).unwrap_or(UNKNOWN));
                let size = shallow(&dominated);
                let cells = vec![
                    CellValue::Str(name.to_string()),
                    // The root is counted as one dominator.
                    CellValue::Int(class.map_or(1, |_| dominators.len() as i64)),
                    CellValue::Int(dominated.len() as i64),
                    CellValue::Int(shallow(&dominators)),
                    CellValue::Int(size),
                ];
                let of = RowOf::Keepers(Arc::new(Keepers {
                    class,
                    dominators,
                    dominated,
                }));
                (size, name, class, Row { cells, of })
            })
            .collect();
        rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| (a.1, a.2).cmp(&(b.1, b.2))));
        rows.into_iter().map(|row| row.3).collect()
    }

    /// What the `class` cells of [`Self::object_row`] can say.
    fn path_row(&self, tree: &Arc<PathTree>, at: usize) -> Row {
        let number = tree.nodes[at].number;
        let mut row = self.row_under(PATH_COLUMNS, number);
        row.of = RowOf::Path(Arc::clone(tree), at);
        row
    }

    fn class_names(&self) -> ClassNames {
        let snapshot = self.snapshot;
        let mut names = vec![UNKNOWN.to_string()];
        let mut instances = HashMap::new();
        let mut classes = HashMap::new();
        for class in snapshot.classes() {
            if let Some(number) = snapshot.number_of(class.class_obj_id) {
                classes.insert(number, names.len());
                names.push(class_object_name(class));
            }
        }
        // The classes that objects have, which can name classes not loaded.
        // A cancel leaves this part done: the answer is thrown away.
        for number in (0..snapshot.object_ids().0.len() as u32).take_while(|_| !stop_asked()) {
            let class = snapshot.class_of(number);
            instances.entry(class).or_insert_with(|| {
                snapshot.class_name(class).map_or(0, |name| {
                    names.push(name.to_string());
                    names.len() - 1
                })
            });
        }
        ClassNames {
            names,
            instances,
            classes,
        }
    }

    /// One object with its class and sizes, as a row under [`LIST_COLUMNS`].
    fn object_row(&self, number: u32, id: u64) -> Row {
        let snapshot = self.snapshot;
        let name = match snapshot.class(id) {
            Some(class) => class_object_name(class),
            None => snapshot
                .class_name(snapshot.class_of(number))
                .unwrap_or(UNKNOWN)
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
                _ => None,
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
                let mut row = group_row(name, what, None, classes);
                if let RowOf::Group(group) = &mut row.of {
                    if let Some(group) = Arc::get_mut(group) {
                        group.loader = Some(self.snapshot.number_of(id).filter(|_| id != 0));
                    }
                }
                row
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

    /// The row of one object under `columns`: a list's, or a dominator tree's.
    fn row_under(&self, columns: &[Column], number: u32) -> Row {
        let id = self.snapshot.object_ids().0[number as usize];
        let mut row = self.object_row(number, id);
        if columns
            .iter()
            .any(|column| column.kind == ColumnKind::Share)
        {
            let heap = self.dominator.retained_size(VIRTUAL_ROOT_ID);
            let retained = self.dominator.retained_size(id);
            row.cells.push(CellValue::Share(retained, heap));
        }
        if columns == GROUPED_TREE_COLUMNS || columns == ROOT_COLUMNS {
            row.cells.insert(2, CellValue::Int(1));
        }
        row
    }

    /// The numbers of the objects no other object dominates, largest retained
    /// first.
    fn top_dominators(&self) -> impl Iterator<Item = u32> + '_ {
        self.nodes(0)
    }

    /// The objects of `set` that no other object of it dominates, largest
    /// retained first.
    fn top_of(&self, set: &ObjectSet) -> Vec<u32> {
        let mut member = vec![false; self.snapshot.object_ids().0.len()];
        for &number in &set.0 {
            member[number as usize] = true;
        }
        // Down the tree from its top, never below a member. Each object is
        // seen once, however long the chains are.
        let mut waiting: Vec<u32> = self.top_dominators().collect();
        let mut top = Vec::new();
        while let Some(number) = waiting.pop() {
            if stop_asked() {
                break;
            }
            if member[number as usize] {
                top.push(number);
            } else {
                waiting.extend(self.dominated(number));
            }
        }
        let sizes = self.dominator.retained_sizes_by_number();
        top.sort_unstable_by_key(|&number| (std::cmp::Reverse(sizes[number as usize]), number));
        top
    }

    /// The same of the objects the object `number` immediately dominates.
    fn dominated(&self, number: u32) -> impl Iterator<Item = u32> + '_ {
        self.nodes(number + 1)
    }

    fn nodes(&self, node: u32) -> impl Iterator<Item = u32> + '_ {
        let children = self.dominator.children(node).iter();
        children
            .take_while(|_| !stop_asked())
            .map(|&child| child - 1)
    }

    /// The row over a group of a dominator tree.
    fn dominators_row(&self, name: String, what: String, under: Under) -> Row {
        let (mut objects, mut shallow, mut retained) = (0, 0, 0);
        let mut add = |number: u32| {
            objects += 1;
            shallow += self.snapshot.shallow_size(number);
            retained += self.dominator.retained_sizes_by_number()[number as usize];
        };
        match &under {
            Under::ByClass(own) | Under::Objects(own) => own.iter().copied().for_each(add),
            Under::Groups(rows) => {
                let mut numbers = Vec::new();
                for row in rows {
                    if let RowOf::Dominators(group) = &row.of {
                        group.add_to(&mut numbers);
                    }
                }
                numbers.into_iter().for_each(&mut add);
            }
        }
        let heap = self.dominator.retained_size(VIRTUAL_ROOT_ID);
        Row {
            cells: vec![
                CellValue::Null,
                CellValue::Str(name),
                CellValue::Int(objects),
                CellValue::Int(shallow as i64),
                CellValue::Int(retained as i64),
                CellValue::Share(retained, heap),
            ],
            of: RowOf::Dominators(Arc::new(Dominators { what, under })),
        }
    }

    /// The top level of a dominator tree of `objects` grouped as `grouping`
    /// names. `objects` are largest retained first.
    fn group_dominators(&self, objects: impl Iterator<Item = u32>, grouping: &str) -> Vec<Row> {
        match grouping {
            BY_PACKAGE => {
                let mut names: HashMap<&str, Vec<u32>> = HashMap::new();
                for number in objects {
                    // A class object is filed under the class it describes.
                    let id = self.snapshot.object_ids().0[number as usize];
                    let name = match self.snapshot.class(id) {
                        Some(class) => class.name.as_deref(),
                        None => self.snapshot.class_name(self.snapshot.class_of(number)),
                    };
                    names
                        .entry(name.unwrap_or(UNKNOWN))
                        .or_default()
                        .push(number);
                }
                let classes = names.into_iter().map(|(name, own)| {
                    let what = format!("objects and class objects of {name}");
                    (
                        name,
                        self.dominators_row(name.to_string(), what, Under::Objects(own)),
                    )
                });
                self.dominators_by_package(classes.collect(), 0)
            }
            BY_CLASS_LOADER => self.dominators_by_loader(objects),
            _ => self.dominators_by_class(objects),
        }
    }

    fn dominators_by_class(&self, objects: impl Iterator<Item = u32>) -> Vec<Row> {
        let mut rows: Vec<Row> = self
            .of_each_class(objects)
            .into_iter()
            .map(|(class, own)| {
                let name = self.snapshot.class_name(class).unwrap_or(UNKNOWN);
                let what = format!("instances of {name} in the dominator tree");
                self.dominators_row(name.to_string(), what, Under::ByClass(own))
            })
            .collect();
        largest_retained_first(&mut rows);
        rows
    }

    fn of_each_class(&self, objects: impl Iterator<Item = u32>) -> HashMap<ClassId, Vec<u32>> {
        let mut classes: HashMap<ClassId, Vec<u32>> = HashMap::new();
        for number in objects {
            let class = self.snapshot.class_of(number);
            classes.entry(class).or_default().push(number);
        }
        classes
    }

    /// Loaders, their classes, and the objects. A class object counts for its
    /// class's loader, a loader for itself, anything else for its class's.
    fn dominators_by_loader(&self, objects: impl Iterator<Item = u32>) -> Vec<Row> {
        let snapshot = self.snapshot;
        let loader_classes: HashSet<ClassId> = snapshot
            .classes()
            .filter(|class| class.name.as_deref() == Some("java.lang.ClassLoader"))
            .map(|class| class.class_obj_id)
            .collect();
        let mut is_loader: HashMap<ClassId, bool> = HashMap::new();
        let mut loaders: HashMap<u64, Vec<u32>> = HashMap::new();
        for number in objects {
            let id = snapshot.object_ids().0[number as usize];
            let loader = match snapshot.class(id) {
                Some(class) => class.class_loader_id,
                None => {
                    let of = snapshot.class_of(number);
                    let own = *is_loader.entry(of).or_insert_with(|| {
                        loader_classes.contains(&of)
                            || snapshot
                                .class(of)
                                .is_some_and(|class| extends(snapshot, class, &loader_classes))
                    });
                    match snapshot.class(of) {
                        _ if own => id,
                        Some(class) => class.class_loader_id,
                        None => 0,
                    }
                }
            };
            loaders.entry(loader).or_default().push(number);
        }
        let mut rows: Vec<Row> = loaders
            .into_iter()
            .map(|(id, own)| {
                let loader = loader_name(self.snapshot, id);
                let mut classes: Vec<Row> = self
                    .of_each_class(own.into_iter())
                    .into_iter()
                    .map(|(class, own)| {
                        let name = snapshot.class_name(class).unwrap_or(UNKNOWN);
                        let what = format!("instances of {name} under {loader}");
                        self.dominators_row(name.to_string(), what, Under::Objects(own))
                    })
                    .collect();
                largest_retained_first(&mut classes);
                let what = format!("objects of the class loader {loader}");
                self.dominators_row(loader, what, Under::Groups(classes))
            })
            .collect();
        largest_retained_first(&mut rows);
        rows
    }

    /// `classes`, by name, under the packages their names give from byte `from`.
    fn dominators_by_package(&self, classes: Vec<(&str, Row)>, from: usize) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut packages: HashMap<&str, Vec<(&str, Row)>> = HashMap::new();
        for (name, row) in classes {
            match name[from..].find('.') {
                Some(dot) => packages
                    .entry(&name[..from + dot])
                    .or_default()
                    .push((name, row)),
                None => rows.push(row),
            }
        }
        for (package, classes) in packages {
            let below = self.dominators_by_package(classes, package.len() + 1);
            let what = format!("objects of the classes in package {package}");
            rows.push(self.dominators_row(package.to_string(), what, Under::Groups(below)));
        }
        largest_retained_first(&mut rows);
        rows
    }
}

/// Dominator tree groups in their order: largest retained first, then by name.
fn largest_retained_first(rows: &mut [Row]) {
    rows.sort_by(|a, b| {
        number(&b.cells[4])
            .partial_cmp(&number(&a.cells[4]))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| text(&a.cells[1]).cmp(&text(&b.cells[1])))
    });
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

    fn object_info(&self, input: Option<&ObjectSet>) -> Body {
        // `run_query_on` lets only a set of one object through.
        Body::Made(match input.map(ObjectSet::numbers) {
            Some(&[number]) => inspect::object_info(self.snapshot, self.dominator, number),
            _ => Vec::new(),
        })
    }

    fn object_values(&self, set: &ObjectSet) -> Vec<Row> {
        inspect::object_values(self.snapshot, set)
    }

    fn reference_fields(&self, set: &ObjectSet) -> Vec<Row> {
        inspect::reference_fields(self.snapshot, set)
    }

    fn list_objects(&self, set: &ObjectSet) -> Body {
        Body::Objects(set.0.clone())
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
        reference_leak::table(
            self.snapshot,
            self.dominator,
            input,
            reference_leak::MAX_PATHS,
        )
    }

    fn component_report(&self, input: &ObjectSet) -> Vec<Row> {
        Report::new(self.snapshot, self.dominator).sections(input)
    }

    fn component_report_top(&self) -> Vec<Row> {
        let percent = self.threshold.unwrap_or(consumers::THRESHOLD);
        component_report::top_components(self.snapshot, self.dominator, percent)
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
    fn every_preset_gives_only_arguments_its_query_takes() {
        for query in QUERIES {
            let mut labels = HashSet::new();
            for preset in query.presets {
                assert!(labels.insert(preset.label), "{}", query.name);
                let mut words = preset.arguments.iter();
                while let Some(word) = words.next() {
                    let name = word.strip_prefix('-').unwrap();
                    let flag = query.flags.iter().find(|flag| flag.name == name);
                    match flag.map(|flag| flag.value) {
                        Some(FlagValue::Switch) => {}
                        Some(FlagValue::Text(_)) => assert!(words.next().is_some()),
                        _ => panic!("{}: {word}", query.name),
                    }
                }
            }
        }
    }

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
            run_query(&command, &graph, &dominator).map(|table| table.len())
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

    #[test]
    fn a_row_says_when_its_objects_were_in_a_row_of_its_class_above() {
        let graph =
            crate::hprof::parse_hprof(&crate::hprof::test_fixtures::build_graph_fixture()).unwrap();
        let dominator = crate::build_dominator_tree(&graph);
        let source = Source::new(&graph, &dominator);
        let count = graph.object_ids().0.len() as u32;
        let class = Snapshot::class_of(&graph, 0);
        let other = (1..count)
            .find(|&number| Snapshot::class_of(&graph, number) != class)
            .unwrap();
        let above = |class, numbers| {
            Arc::new(Members {
                class,
                numbers,
                inbound: false,
                above: None,
            })
        };
        let seen = |set: Vec<u32>, higher: &Arc<Members>| {
            let rows = source.by_class(&ObjectSet::new(set), false, Some(higher));
            rows.iter()
                .map(|row| text(&row.cells[3]).to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(seen(vec![0], &above(class, vec![0])), ["seen above"]);
        assert_eq!(seen(vec![0], &above(class, vec![other])), [""]);
        // A row further up counts too, and a row of another class does not.
        let higher = Arc::new(Members {
            class: Snapshot::class_of(&graph, other),
            numbers: vec![0],
            inbound: false,
            above: Some(above(class, vec![0])),
        });
        assert_eq!(seen(vec![0], &higher), ["seen above"]);
        let second = (1..count).find(|&number| Snapshot::class_of(&graph, number) == class);
        if let Some(second) = second {
            assert_eq!(seen(vec![0, second], &higher), ["partly"]);
        }
    }
}
