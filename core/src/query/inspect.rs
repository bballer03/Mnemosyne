//! What one object is: the facts, fields and classes behind `object_info`.
//!
//! See docs/parity/specs/P2-13-inspector.md.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use super::links::root_name;
use super::registry::{Heading, ObjectSet, Row, RowOf};
use super::synth::synth_to_string;
use super::CellValue;
use crate::analysis::string_analysis::{char_array_text, extract_string_value, TEXT_CLASSES};
use crate::graph::DominatorTree;
use crate::hprof::{
    field_value_size, read_field_value, ClassId, ClassInfo, FieldValue, ObjectId, ObjectKind,
};
use crate::snapshot::Snapshot;

const NOT_AVAILABLE: &str = "not available";
/// The HPROF type of a field that holds a reference.
const OBJECT_FIELD: u8 = 2;
/// Subclasses are listed this many levels down.
const SUBCLASS_LEVELS: usize = 3;

fn text(value: impl Into<String>) -> CellValue {
    CellValue::Str(value.into())
}

/// The cells are name, type, value and address.
fn row(name: impl Into<String>, kind: &str, value: CellValue, object: Option<ObjectId>) -> Row {
    let address = object.map_or(CellValue::Null, CellValue::Id);
    Row::new(
        vec![text(name), text(kind), value, address],
        RowOf::Value(None),
    )
}

/// A row that names the object at `id`, and stands for it if there is one.
fn naming(
    snapshot: &impl Snapshot,
    name: impl Into<String>,
    kind: &str,
    value: CellValue,
    id: ObjectId,
) -> Row {
    let mut row = row(name, kind, value, Some(id));
    row.of = RowOf::Value(snapshot.number_of(id));
    row
}

fn class_name(snapshot: &impl Snapshot, class: ClassId) -> &str {
    snapshot.class_name(class).unwrap_or("<unknown>")
}

/// As Java writes a `float` or `double`, but for the exponent's `e`.
pub(super) fn decimal(value: impl std::fmt::Debug) -> String {
    let text = format!("{value:?}");
    text.replace("inf", "Infinity")
}

/// A field or element: a value, or the object it references.
fn value_row(snapshot: &impl Snapshot, name: String, value: &FieldValue) -> Row {
    let (kind, value) = match *value {
        FieldValue::Boolean(v) => ("boolean", v.to_string()),
        FieldValue::Byte(v) => ("byte", v.to_string()),
        FieldValue::Char(v) => (
            "char",
            match char::from_u32(u32::from(v)) {
                Some(c) if !c.is_control() => c.to_string(),
                _ => format!("\\u{v:04x}"),
            },
        ),
        FieldValue::Short(v) => ("short", v.to_string()),
        FieldValue::Int(v) => ("int", v.to_string()),
        FieldValue::Long(v) => ("long", v.to_string()),
        FieldValue::Float(v) => ("float", decimal(v)),
        FieldValue::Double(v) => ("double", decimal(v)),
        FieldValue::ObjectRef(None) => ("ref", "null".to_string()),
        FieldValue::ObjectRef(Some(id)) => {
            return naming(snapshot, name, "ref", text(label(snapshot, id)), id)
        }
    };
    row(name, kind, text(value), None)
}

/// The class of the object at `id`, or its text if it has one.
fn label(snapshot: &impl Snapshot, id: ObjectId) -> String {
    if let Some(class) = snapshot.class(id) {
        return format!("class {}", class_name(snapshot, class.class_obj_id));
    }
    let Some(object) = snapshot.object(id) else {
        return "no object at this address".to_string();
    };
    match own_text(snapshot, id) {
        Some(value) => format!("\"{value}\""),
        None => class_name(snapshot, object.class_id()).to_string(),
    }
}

/// The text of a string or `char[]`.
fn own_text(snapshot: &impl Snapshot, id: ObjectId) -> Option<String> {
    let class = snapshot.class_name(snapshot.object(id)?.class_id())?;
    if !(class == "char[]" || TEXT_CLASSES.contains(&class)) || snapshot.class(id).is_some() {
        return None;
    }
    match synth_to_string(snapshot, id) {
        CellValue::Str(value) => Some(value),
        _ => None,
    }
}

/// The classes whose value is the field `value`.
const BOXED: [&str; 8] = [
    "java.lang.Boolean",
    "java.lang.Byte",
    "java.lang.Character",
    "java.lang.Short",
    "java.lang.Integer",
    "java.lang.Long",
    "java.lang.Float",
    "java.lang.Double",
];

/// One row for each object of `set`, for copying and saving (P2-23): its
/// address, its whole text, and, where the set is one primitive array that is
/// no `char[]`, that array's elements as the dump holds them, in hexadecimal.
pub(super) fn object_values(snapshot: &impl Snapshot, set: &ObjectSet) -> Vec<Row> {
    let alone = set.numbers().len() == 1;
    set.numbers()
        .iter()
        .map(|&number| {
            let id = snapshot.object_ids().0[number as usize];
            let (value, bytes) = value_of(snapshot, id, alone);
            let cells = vec![
                CellValue::Id(id),
                text(value),
                bytes.map_or(CellValue::Null, CellValue::Str),
            ];
            Row::new(cells, RowOf::Object(number))
        })
        .collect()
}

/// The fields through which objects of `set` can reference others, by class:
/// a row for each class name and field, with how many objects of the set are of
/// that class. For a class in the set the fields are its static ones. The names
/// are what `-f` and `-x` of the retained sets take.
pub(super) fn reference_fields(snapshot: &impl Snapshot, set: &ObjectSet) -> Vec<Row> {
    let mut instances: HashMap<ClassId, u64> = HashMap::new();
    let mut found: BTreeMap<(String, String), u64> = BTreeMap::new();
    let ids = snapshot.object_ids().0;
    for &number in set.numbers() {
        let id = ids[number as usize];
        if let Some(class) = snapshot.class(id) {
            for (field, value) in snapshot.statics(class.class_obj_id) {
                if matches!(value, FieldValue::ObjectRef(_)) {
                    let name = class_name(snapshot, class.class_obj_id).to_string();
                    *found.entry((name, field.clone())).or_default() += 1;
                }
            }
        } else {
            *instances.entry(snapshot.class_of(number)).or_default() += 1;
        }
    }
    for (&class_id, &objects) in &instances {
        let mut fields = BTreeSet::new();
        let mut class = snapshot.class(class_id);
        while let Some(info) = class {
            let references = info.instance_fields.iter();
            let references = references.filter(|field| field.field_type == OBJECT_FIELD);
            fields.extend(references.filter_map(|field| field.name.as_deref()));
            class = snapshot.class(info.super_class_id);
        }
        // Classes of one name, from different loaders, are one to `-x`.
        for field in fields {
            let name = class_name(snapshot, class_id).to_string();
            *found.entry((name, field.to_string())).or_default() += objects;
        }
    }
    found
        .into_iter()
        .map(|((class, field), objects)| {
            let cells = vec![text(class), text(field), CellValue::Int(objects as i64)];
            Row::new(cells, RowOf::Value(None))
        })
        .collect()
}

/// The text of the object at `id`, and its bytes if `binary` and it has them.
fn value_of(snapshot: &impl Snapshot, id: ObjectId, binary: bool) -> (String, Option<String>) {
    let missing = || (NOT_AVAILABLE.to_string(), None);
    if let Some(class) = snapshot.class(id) {
        let name = class_name(snapshot, class.class_obj_id);
        return (format!("class {name} @ 0x{id:08X}"), None);
    }
    let Some(object) = snapshot.object(id) else {
        return missing();
    };
    let name = class_name(snapshot, object.class_id());
    if TEXT_CLASSES.contains(&name) || name == "char[]" {
        let value = extract_string_value(snapshot, id).or_else(|| char_array_text(snapshot, id));
        return value.map_or_else(missing, |value| (value, None));
    }
    if BOXED.contains(&name) {
        let value = snapshot.field(object, "value");
        return value.map_or_else(missing, |value| (plain(&value), None));
    }
    let labelled = format!("{name} @ 0x{id:08X}");
    let ObjectKind::PrimitiveArray { length, .. } = object.kind() else {
        return (labelled, None);
    };
    let data = object.field_data();
    let bytes = (binary && (length == 0 || !data.is_empty()))
        .then(|| data.iter().map(|byte| format!("{byte:02x}")).collect());
    (labelled, bytes)
}

/// A primitive value as Java writes it.
fn plain(value: &FieldValue) -> String {
    match *value {
        FieldValue::Boolean(v) => v.to_string(),
        FieldValue::Byte(v) => v.to_string(),
        FieldValue::Char(v) => String::from_utf16_lossy(&[v]),
        FieldValue::Short(v) => v.to_string(),
        FieldValue::Int(v) => v.to_string(),
        FieldValue::Long(v) => v.to_string(),
        FieldValue::Float(v) => decimal(v),
        FieldValue::Double(v) => decimal(v),
        FieldValue::ObjectRef(to) => to.map_or("null".to_string(), |id| format!("0x{id:08X}")),
    }
}

/// How many elements an array has.
fn array_length(kind: ObjectKind) -> Option<usize> {
    match kind {
        ObjectKind::Instance => None,
        ObjectKind::ObjectArray { length } | ObjectKind::PrimitiveArray { length, .. } => {
            Some(length as usize)
        }
    }
}

/// Element `at` of the array with this number, which is below its length.
pub(super) fn element_row(snapshot: &impl Snapshot, number: u32, at: usize) -> Row {
    let name = format!("[{at}]");
    let id = snapshot.object_ids().0[number as usize];
    let object = snapshot.object(id);
    let value = match object.map(|object| (object, object.kind())) {
        Some((_, ObjectKind::ObjectArray { .. })) => {
            snapshot.element(number, at).map(FieldValue::ObjectRef)
        }
        Some((object, ObjectKind::PrimitiveArray { element_type, .. })) => {
            let id_size = snapshot.identifier_size();
            field_value_size(element_type, id_size)
                .map(usize::from)
                .and_then(|width| object.field_data().get(at * width..(at + 1) * width))
                .and_then(|bytes| read_field_value(bytes, element_type, id_size))
        }
        _ => None,
    };
    match value {
        Some(value) => value_row(snapshot, name, &value),
        None => row(name, "", text(NOT_AVAILABLE), None),
    }
}

/// A section: a row that opens to `rows`, with their number as its value.
fn section(name: &str, rows: Vec<Row>) -> Row {
    let mut head = row(name, "", CellValue::Int(rows.len() as i64), None);
    head.of = RowOf::Heading(Heading::Rows(Arc::new(rows)));
    head
}

fn unavailable(name: &str) -> Row {
    row(name, "", text(NOT_AVAILABLE), None)
}

/// The fields of an instance, its own first, or the elements of an array. A
/// class object has none in the dump.
fn attributes(snapshot: &impl Snapshot, number: u32, id: ObjectId) -> Row {
    const NAME: &str = "attributes";
    let Some(object) = snapshot.object(id) else {
        return unavailable(NAME);
    };
    if snapshot.class(id).is_some() {
        return section(NAME, Vec::new());
    }
    if let Some(length) = array_length(object.kind()) {
        if length > 0 && !snapshot.values_available() {
            return unavailable(NAME);
        }
        let mut head = row(NAME, "", CellValue::Int(length as i64), None);
        head.of = RowOf::Heading(Heading::Elements(number, length));
        return head;
    }
    if !snapshot.values_available() {
        return unavailable(NAME);
    }
    let fields = snapshot.fields(object);
    section(
        NAME,
        fields
            .into_iter()
            .map(|(name, value)| value_row(snapshot, name, &value))
            .collect(),
    )
}

/// The class and its superclasses, the class first.
fn lineage<S: Snapshot>(snapshot: &S, class: ClassId) -> Vec<&ClassInfo> {
    let mut classes = Vec::new();
    let mut next = snapshot.class(class);
    while let Some(class) = next {
        classes.push(class);
        // A damaged dump could name a class as its own superclass.
        next = snapshot
            .class(class.super_class_id)
            .filter(|up| !classes.iter().any(|c| c.class_obj_id == up.class_obj_id));
    }
    classes
}

fn class_row(snapshot: &impl Snapshot, name: impl Into<String>, class: ClassId) -> Row {
    let value = text(class_name(snapshot, class));
    naming(snapshot, name, "class", value, class)
}

/// The superclasses from the top, the class, then its subclasses.
fn hierarchy(snapshot: &impl Snapshot, class: ClassId) -> Vec<Row> {
    let mut rows: Vec<Row> = lineage(snapshot, class)
        .iter()
        .rev()
        .map(|c| {
            let name = if c.class_obj_id == class {
                "class"
            } else {
                "superclass"
            };
            class_row(snapshot, name, c.class_obj_id)
        })
        .collect();
    let mut under: HashMap<ClassId, Vec<ClassId>> = HashMap::new();
    for c in snapshot.classes() {
        under
            .entry(c.super_class_id)
            .or_default()
            .push(c.class_obj_id);
    }
    for classes in under.values_mut() {
        classes.sort_by_key(|&c| (class_name(snapshot, c), c));
    }
    let direct = |of: ClassId| under.get(&of).map(Vec::as_slice).unwrap_or_default();
    // Depth first: each class comes with its own subclasses.
    let mut open: Vec<(ClassId, ClassId, usize)> =
        direct(class).iter().rev().map(|&c| (c, class, 1)).collect();
    while let Some((c, parent, level)) = open.pop() {
        let name = if level == 1 {
            "subclass".to_string()
        } else {
            format!("subclass of {}", class_name(snapshot, parent))
        };
        rows.push(class_row(snapshot, name, c));
        if level < SUBCLASS_LEVELS {
            open.extend(direct(c).iter().rev().map(|&down| (down, c, level + 1)));
        }
    }
    rows
}

/// The rows of `object_info` for the object with this number.
pub(super) fn object_info(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    number: u32,
) -> Vec<Row> {
    let id = snapshot.object_ids().0[number as usize];
    let its_class = snapshot.class_of(number);
    // A class object is described as the class it is.
    let (class, what) = match snapshot.class(id) {
        Some(info) => (
            info.class_obj_id,
            format!("class {}", class_name(snapshot, id)),
        ),
        None => (its_class, class_name(snapshot, its_class).to_string()),
    };
    let info = snapshot.class(class);
    let mut rows = vec![naming(snapshot, "object", "", text(what), id)];
    rows.push(class_row(snapshot, "class", its_class));
    rows.push(match info {
        Some(info) if info.super_class_id != 0 => {
            class_row(snapshot, "superclass", info.super_class_id)
        }
        Some(_) => row("superclass", "", CellValue::Null, None),
        None => unavailable("superclass"),
    });
    rows.push(match info.map(|info| info.class_loader_id) {
        Some(0) => row("class_loader", "", text("<bootstrap>"), None),
        Some(loader) => naming(
            snapshot,
            "class_loader",
            "ref",
            text(label(snapshot, loader)),
            loader,
        ),
        None => unavailable("class_loader"),
    });
    let shallow = snapshot.shallow_size(number);
    rows.push(row(
        "shallow_size",
        "",
        CellValue::Int(shallow as i64),
        None,
    ));
    let retained = dominator.retained_sizes_by_number()[number as usize];
    rows.push(row(
        "retained_size",
        "",
        CellValue::Int(retained as i64),
        None,
    ));
    let mut roots: Vec<&str> = Vec::new();
    for root in snapshot.root_records().filter(|root| root.object_id == id) {
        let kind = root_name(&root.root_type);
        if !roots.contains(&kind) {
            roots.push(kind);
        }
    }
    let roots = if roots.is_empty() {
        "not a GC root".to_string()
    } else {
        roots.join(", ")
    };
    rows.push(row("gc_roots", "", text(roots), None));
    if snapshot.class(id).is_some() {
        let instances = (0..snapshot.object_count() as u32)
            .filter(|&n| snapshot.class_of(n) == id)
            .count();
        rows.push(row("instances", "", CellValue::Int(instances as i64), None));
    }

    rows.push(attributes(snapshot, number, id));
    rows.push(section(
        "statics",
        lineage(snapshot, class)
            .iter()
            // A class lists its own statics; an instance, every class's.
            .take(if snapshot.class(id).is_some() {
                1
            } else {
                usize::MAX
            })
            .flat_map(|c| snapshot.statics(c.class_obj_id))
            .map(|(name, value)| value_row(snapshot, name.clone(), value))
            .collect(),
    ));
    rows.push(section("class_hierarchy", hierarchy(snapshot, class)));
    let value = match own_text(snapshot, id) {
        Some(value) => text(value),
        None => {
            let class = class_name(snapshot, its_class);
            let has_text = class == "char[]" || TEXT_CLASSES.contains(&class);
            if has_text && snapshot.class(id).is_none() && !snapshot.values_available() {
                text(NOT_AVAILABLE)
            } else {
                CellValue::Null
            }
        }
    };
    rows.push(row("value", "", value, None));
    rows
}
