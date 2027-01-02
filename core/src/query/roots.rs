//! The GC roots by type and class.
//!
//! See docs/parity/specs/P2-22-gc-roots.md.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::links::root_name;
use super::registry::{RowOf, Section};
use super::{CellValue, ObjectSet, Row};
use crate::snapshot::Snapshot;

/// A row of the objects `numbers`, which are `name`.
fn cells(snapshot: &impl Snapshot, name: &str, numbers: &[u32]) -> Vec<CellValue> {
    let shallow: u64 = numbers
        .iter()
        .map(|&number| snapshot.shallow_size(number))
        .sum();
    vec![
        CellValue::Null,
        CellValue::Str(name.to_string()),
        CellValue::Int(numbers.len() as i64),
        CellValue::Int(shallow as i64),
        CellValue::Null,
    ]
}

/// Most objects first, then by name; two classes of one name, by their objects.
fn most_first(rows: &mut [(String, Vec<u32>, Row)]) {
    rows.sort_by(|a, b| {
        let count = b.1.len().cmp(&a.1.len());
        count.then_with(|| (&a.0, &a.1).cmp(&(&b.0, &b.1)))
    });
}

/// A row for each type of root, over a row for each class of its objects. An
/// object of several types is counted under each.
pub(super) fn gc_roots(snapshot: &impl Snapshot) -> Vec<Row> {
    let mut types: BTreeMap<&'static str, Vec<u32>> = BTreeMap::new();
    for root in snapshot.root_records() {
        if let Some(number) = snapshot.number_of(root.object_id) {
            types
                .entry(root_name(&root.root_type))
                .or_default()
                .push(number);
        }
    }
    let mut rows = Vec::new();
    for (kind, numbers) in types {
        // An object has a record for each frame that holds it.
        let set = ObjectSet::new(numbers);
        let mut classes: HashMap<u64, Vec<u32>> = HashMap::new();
        for &number in set.numbers() {
            classes
                .entry(snapshot.class_of(number))
                .or_default()
                .push(number);
        }
        let mut below: Vec<_> = classes
            .into_iter()
            .map(|(class, numbers)| {
                let name = snapshot.class_name(class).unwrap_or("<unknown>");
                let row = Row::new(
                    cells(snapshot, name, &numbers),
                    RowOf::Roots(Arc::new(Section {
                        what: format!("GC roots of type {kind} that are instances of {name}"),
                        set: ObjectSet::new(numbers.clone()),
                        rows: Vec::new(),
                    })),
                );
                (name.to_string(), numbers, row)
            })
            .collect();
        most_first(&mut below);
        let row = Row::new(
            cells(snapshot, kind, set.numbers()),
            RowOf::Section(Arc::new(Section {
                what: format!("GC roots of type {kind}"),
                set: set.clone(),
                rows: below.into_iter().map(|(.., row)| row).collect(),
            })),
        );
        rows.push((kind.to_string(), set.numbers().to_vec(), row));
    }
    most_first(&mut rows);
    rows.into_iter().map(|(.., row)| row).collect()
}
