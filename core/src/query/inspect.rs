//! What one object is: the facts, fields and classes behind `object_info`.
//!
//! See docs/parity/specs/P2-13-inspector.md.

use std::collections::HashMap;
use std::sync::Arc;

use super::links::root_name;
use super::names::shown_name;
use super::registry::{Heading, Row, RowOf};
use super::synth::synth_to_string;
use super::CellValue;
use crate::analysis::string_analysis::TEXT_CLASSES;
use crate::graph::DominatorTree;
use crate::hprof::{
    field_value_size, read_field_value, ClassId, ClassInfo, FieldValue, ObjectId, ObjectKind,
};
use crate::snapshot::Snapshot;

const NOT_AVAILABLE: &str = "not available";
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

/// A `float` or `double` as Java writes it: from a thousandth to ten million in
/// full, otherwise with an exponent, and always with a digit after the point.
pub(super) fn decimal<T>(value: T) -> String
where
    T: std::fmt::LowerExp + Into<f64> + std::str::FromStr + PartialEq + Copy,
{
    let wide: f64 = value.into();
    if wide.is_nan() {
        return "NaN".to_string();
    }
    if wide.is_infinite() {
        let minus = if wide < 0.0 { "-" } else { "" };
        return format!("{minus}Infinity");
    }
    let mut text = format!("{value:e}");
    // Where one digit is enough, Java writes the nearest two if they are too.
    if !text.contains('.') {
        let two = format!("{value:.1e}");
        if two.parse::<T>().is_ok_and(|read| read == value) {
            text = two;
        }
    }
    let (minus, text) = match text.strip_prefix('-') {
        Some(text) => ("-", text),
        None => ("", text.as_str()),
    };
    let Some((mantissa, exponent)) = text.split_once('e') else {
        return format!("{minus}{text}");
    };
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    // A zero that `.1e` padded counts for nothing.
    let digits = match digits.trim_end_matches('0') {
        "" => "0",
        digits => digits,
    };
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let pointed = |digits: &str, before: usize| {
        let (whole, part) = digits.split_at(before);
        let part = if part.is_empty() { "0" } else { part };
        format!("{whole}.{part}")
    };
    let places = exponent.unsigned_abs() as usize;
    let body = match exponent {
        0..=6 => pointed(
            &format!("{digits:0<width$}", width = places + 1),
            places + 1,
        ),
        -3..=-1 => format!("0.{}{digits}", "0".repeat(places - 1)),
        _ => format!("{}E{exponent}", pointed(digits, 1)),
    };
    format!("{minus}{body}")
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
    // Last, so that the rows before it keep their places.
    if let Some(name) = shown_name(snapshot, id) {
        rows.push(row("name", "", text(name), None));
    }
    rows
}

#[cfg(test)]
mod decimal_tests {
    use super::decimal;

    #[test]
    fn as_java() {
        assert_eq!(decimal(0.0_f64), "0.0");
        assert_eq!(decimal(-0.0_f64), "-0.0");
        assert_eq!(decimal(1e-3_f64), "0.001");
        assert_eq!(decimal(9.99e-4_f64), "9.99E-4");
        assert_eq!(decimal(9999999.0_f64), "9999999.0");
        assert_eq!(decimal(1e7_f64), "1.0E7");
        assert_eq!(decimal(-1.25e-7_f64), "-1.25E-7");
        assert_eq!(decimal(f64::from_bits(1)), "4.9E-324");
        assert_eq!(decimal(f32::from_bits(1)), "1.4E-45");
        assert_eq!(decimal(0.1_f32), "0.1");
        assert_eq!(decimal(f64::MAX), "1.7976931348623157E308");
        assert_eq!(decimal(f64::NEG_INFINITY), "-Infinity");
    }
}
