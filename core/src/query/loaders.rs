//! Which class loaders exist, what each defined and how they are related:
//! `class_loader_explorer`. And which class names several of them defined:
//! `duplicate_classes`.
//! See docs/parity/specs/P4-04-class-loader-explorer.md and
//! docs/parity/specs/P4-05-duplicate-classes.md.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::hprof::{ClassId, FieldValue, ObjectId};
use crate::operation::{walk, OperationPhase};
use crate::snapshot::Snapshot;

use super::links::root_name;
use super::overview::subclasses;
use super::registry::{Row, RowOf, Section};
use super::{CellValue, ObjectSet};

/// What the bootstrap loader, which the dump holds no object for, is called.
const BOOT: &str = "<system class loader>";

/// Every loader of the heap, found once; the rows under one are made when asked
/// for, so that a loader with many children costs nothing until opened.
#[derive(Debug)]
pub(super) struct Explorer {
    loaders: Vec<Loader>,
    /// Loaders are nested under their parents.
    tree: bool,
}

#[derive(Debug)]
struct Loader {
    id: ObjectId,
    number: Option<u32>,
    label: String,
    /// Places in [`Explorer::loaders`].
    parent: Option<usize>,
    children: Vec<usize>,
    /// The classes it defined, each with how many objects it has.
    classes: Vec<(String, ClassId, u64)>,
}

impl Explorer {
    /// The loader's object, if the snapshot has one.
    pub(super) fn object(&self, at: usize) -> Option<u32> {
        self.loaders[at].number
    }

    pub(super) fn label(&self, at: usize) -> &str {
        &self.loaders[at].label
    }

    pub(super) fn has_rows_under(&self, at: usize) -> bool {
        let loader = &self.loaders[at];
        let related = if self.tree {
            !loader.children.is_empty()
        } else {
            loader.parent.is_some()
        };
        related || !loader.classes.is_empty()
    }

    /// A loader's parent or, in a tree, its children, and then its classes.
    pub(super) fn rows_under(&self, explorer: &Arc<Self>, at: usize) -> Vec<Row> {
        let loader = &self.loaders[at];
        let mut rows = Vec::new();
        if self.tree {
            rows.extend(loader.children.iter().map(|&at| self.row(explorer, at)));
        } else if let Some(parent) = loader.parent {
            // Its counts are on its own row: here they would add to the total.
            let label = format!("{} (parent)", self.loaders[parent].label);
            let cells = vec![CellValue::Str(label), CellValue::Null, CellValue::Null];
            rows.push(Row::new(cells, RowOf::Loader(explorer.clone(), parent)));
        }
        rows.extend(loader.classes.iter().map(|(name, class, objects)| {
            let cells = vec![
                CellValue::Str(name.clone()),
                CellValue::Null,
                CellValue::Int(*objects as i64),
            ];
            Row::new(cells, RowOf::Class(*class))
        }));
        rows
    }

    fn row(&self, explorer: &Arc<Self>, at: usize) -> Row {
        let loader = &self.loaders[at];
        let objects: u64 = loader.classes.iter().map(|class| class.2).sum();
        let cells = vec![
            CellValue::Str(loader.label.clone()),
            CellValue::Int(loader.classes.len() as i64),
            CellValue::Int(objects as i64),
        ];
        Row::new(cells, RowOf::Loader(explorer.clone(), at))
    }

    /// Most classes first.
    fn sort(&self, places: &mut [usize]) {
        let key = |at: usize| {
            let loader = &self.loaders[at];
            (
                std::cmp::Reverse(loader.classes.len()),
                &loader.label,
                loader.id,
            )
        };
        places.sort_by(|&a, &b| key(a).cmp(&key(b)));
    }
}

/// The loader object's `parent`: of the fields of that name, the one its top
/// superclass declares, which is `java.lang.ClassLoader`'s. A subclass can have
/// its own, as the built-in loaders of Java 9 do.
fn parent_of(snapshot: &impl Snapshot, id: ObjectId) -> Option<ObjectId> {
    // The fields of the object's own class come first.
    let mut fields = snapshot.fields(snapshot.object(id)?).into_iter().rev();
    match fields.find(|(name, _)| name == "parent")? {
        (_, FieldValue::ObjectRef(to)) => to.filter(|&to| snapshot.number_of(to).is_some()),
        _ => None,
    }
}

/// The loader `number` stands for: itself, the loader of the class it is, or
/// that of its class.
fn loader_of(snapshot: &impl Snapshot, loaders: &HashSet<ClassId>, number: u32) -> ObjectId {
    let id = snapshot.object_ids().0[number as usize];
    if let Some(class) = snapshot.class(id) {
        return class.class_loader_id;
    }
    let class = snapshot.class_of(number);
    if loaders.contains(&class) {
        id
    } else {
        snapshot
            .class(class)
            .map_or(0, |class| class.class_loader_id)
    }
}

/// The classes of the heap by the loader that defined them, each with its name
/// and how many objects it has.
fn defined(
    snapshot: &impl Snapshot,
    objects: &HashMap<ClassId, u64>,
) -> HashMap<ObjectId, Vec<(String, ClassId, u64)>> {
    let mut classes: HashMap<ObjectId, Vec<(String, ClassId, u64)>> = HashMap::new();
    for class in snapshot.classes() {
        let id = class.class_obj_id;
        if snapshot.number_of(id).is_none() {
            continue;
        }
        let name = snapshot.class_name(id).unwrap_or("<unknown>").to_string();
        let count = objects.get(&id).copied().unwrap_or(0);
        classes
            .entry(class.class_loader_id)
            .or_default()
            .push((name, id, count));
    }
    classes
}

/// What a loader is called: the class of its object and its address.
fn label(snapshot: &impl Snapshot, id: ObjectId) -> String {
    match snapshot.number_of(id) {
        _ if id == 0 => BOOT.to_string(),
        Some(number) => {
            let class = snapshot.class_name(snapshot.class_of(number));
            format!("{} @ 0x{id:08X}", class.unwrap_or("<unknown>"))
        }
        None => format!("<unknown> @ 0x{id:08X}"),
    }
}

/// Each class name that two or more classes have, with a row under it for each
/// of them: its loader, and what that loader defined in all.
pub(super) fn duplicate_classes(snapshot: &impl Snapshot) -> Vec<Row> {
    let mut objects: HashMap<ClassId, u64> = HashMap::new();
    let count = snapshot.object_ids().0.len() as u32;
    for number in walk(OperationPhase::Analyzing, "objects", 0..count) {
        *objects.entry(snapshot.class_of(number)).or_default() += 1;
    }
    let classes = defined(snapshot, &objects);

    // The loader of each class of a name, and the class object.
    let mut names: BTreeMap<&str, Vec<(ObjectId, ClassId)>> = BTreeMap::new();
    let mut totals: HashMap<ObjectId, (u64, u64)> = HashMap::new();
    for (&loader, defined) in &classes {
        for (name, class, objects) in defined {
            names.entry(name).or_default().push((loader, *class));
            let total = totals.entry(loader).or_default();
            total.0 += 1;
            total.1 += objects;
        }
    }
    names.retain(|_, classes| classes.len() > 1);

    let mut roots: HashMap<ClassId, Vec<&str>> = names
        .values()
        .flatten()
        .map(|&(_, class)| (class, Vec::new()))
        .collect();
    for root in snapshot.root_records() {
        if let Some(kinds) = roots.get_mut(&root.object_id) {
            let kind = root_name(&root.root_type);
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
    }

    let mut names: Vec<_> = names.into_iter().collect();
    // Stable: names with as many classes stay in name order.
    names.sort_by_key(|(_, classes)| Reverse(classes.len()));
    names
        .into_iter()
        .map(|(name, mut found)| {
            found.sort_by_key(|&(loader, class)| {
                let (defined, objects) = totals[&loader];
                (Reverse(defined), Reverse(objects), loader, class)
            });
            let rows = found
                .iter()
                .map(|&(loader, class)| {
                    let mut label = label(snapshot, loader);
                    if !roots[&class].is_empty() {
                        label = format!("{label} ({})", roots[&class].join(", "));
                    }
                    let (defined, objects) = totals[&loader];
                    let cells = vec![
                        CellValue::Str(label),
                        CellValue::Null,
                        CellValue::Int(defined as i64),
                        CellValue::Int(objects as i64),
                    ];
                    Row::new(cells, RowOf::Value(snapshot.number_of(loader)))
                })
                .collect();
            let numbers = found
                .iter()
                .filter_map(|&(_, class)| snapshot.number_of(class))
                .collect();
            let cells = vec![
                CellValue::Str(name.to_string()),
                CellValue::Int(found.len() as i64),
                CellValue::Null,
                CellValue::Null,
            ];
            let section = Section {
                what: format!("the classes named {name}"),
                set: ObjectSet::new(numbers),
                rows,
            };
            Row::new(cells, RowOf::Section(Arc::new(section)))
        })
        .collect()
}

/// The first level: every loader, in a tree only those without a parent, and of
/// a set only the loaders its objects stand for.
pub(super) fn class_loader_explorer(
    snapshot: &impl Snapshot,
    set: Option<&ObjectSet>,
    tree: bool,
) -> Result<Vec<Row>, String> {
    // A field says which loader is another's parent.
    if !snapshot.values_available() {
        return Err("class loaders are not available: the dump's values are not kept".to_string());
    }
    let loader_classes = subclasses(snapshot, "java.lang.ClassLoader");
    let ids = snapshot.object_ids().0;

    let mut objects: HashMap<ClassId, u64> = HashMap::new();
    let mut found = BTreeSet::new();
    for number in walk(OperationPhase::Analyzing, "objects", 0..ids.len() as u32) {
        let class = snapshot.class_of(number);
        *objects.entry(class).or_default() += 1;
        if loader_classes.contains(&class) {
            found.insert(ids[number as usize]);
        }
    }

    let mut classes = defined(snapshot, &objects);
    found.extend(classes.keys().copied());

    // The parents of the parents too; each loader is looked at once.
    let mut parents: HashMap<ObjectId, ObjectId> = HashMap::new();
    let mut waiting: Vec<ObjectId> = found.iter().copied().collect();
    while let Some(id) = waiting.pop() {
        // The bootstrap loader has the address of no object, and no parent.
        let parent = (id != 0).then(|| parent_of(snapshot, id)).flatten();
        if let Some(parent) = parent.filter(|&parent| parent != 0) {
            parents.insert(id, parent);
            if found.insert(parent) {
                waiting.push(parent);
            }
        }
    }

    let places: HashMap<ObjectId, usize> = found.iter().copied().zip(0..).collect();
    let mut loaders: Vec<Loader> = found
        .iter()
        .map(|&id| {
            let number = snapshot.number_of(id);
            let label = label(snapshot, id);
            let mut classes = classes.remove(&id).unwrap_or_default();
            classes.sort_by(|a, b| (b.2, &a.0, a.1).cmp(&(a.2, &b.0, b.1)));
            Loader {
                id,
                number,
                label,
                parent: parents.get(&id).map(|parent| places[parent]),
                children: Vec::new(),
                classes,
            }
        })
        .collect();
    for at in 0..loaders.len() {
        if let Some(parent) = loaders[at].parent {
            loaders[parent].children.push(at);
        }
    }
    let mut explorer = Explorer { loaders, tree };
    for at in 0..explorer.loaders.len() {
        let mut children = std::mem::take(&mut explorer.loaders[at].children);
        explorer.sort(&mut children);
        explorer.loaders[at].children = children;
    }

    let mut first: Vec<usize> = match set {
        Some(set) => {
            let wanted: BTreeSet<ObjectId> = set
                .numbers()
                .iter()
                .map(|&number| loader_of(snapshot, &loader_classes, number))
                .collect();
            wanted
                .iter()
                .filter_map(|id| places.get(id).copied())
                .collect()
        }
        None if tree => roots(&explorer.loaders),
        None => (0..explorer.loaders.len()).collect(),
    };
    explorer.sort(&mut first);
    let explorer = Arc::new(explorer);
    Ok(first
        .into_iter()
        .map(|at| explorer.row(&explorer, at))
        .collect())
}

/// The loaders without a parent, and one of each ring of parents a damaged dump
/// may hold, so that no loader is left out of a tree.
fn roots(loaders: &[Loader]) -> Vec<usize> {
    let mut seen = vec![false; loaders.len()];
    let mut roots = Vec::new();
    let orphans = (0..loaders.len()).filter(|&at| loaders[at].parent.is_none());
    for at in orphans.chain(0..loaders.len()) {
        if seen[at] {
            continue;
        }
        roots.push(at);
        let mut waiting = vec![at];
        while let Some(at) = waiting.pop() {
            if !std::mem::replace(&mut seen[at], true) {
                waiting.extend(&loaders[at].children);
            }
        }
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::{roots, Loader};

    #[test]
    fn a_ring_of_parents_is_still_in_the_tree() {
        // 0 is alone; 1 and 2 are each other's parent; 3 is under 2.
        let loaders: Vec<Loader> = [
            (None, vec![]),
            (Some(2), vec![2]),
            (Some(1), vec![1, 3]),
            (Some(2), vec![]),
        ]
        .into_iter()
        .map(|(parent, children)| Loader {
            id: 0,
            number: None,
            label: String::new(),
            parent,
            children,
            classes: Vec::new(),
        })
        .collect();
        assert_eq!(roots(&loaders), [0, 1]);
    }
}
