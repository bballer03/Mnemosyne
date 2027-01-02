//! `extract_list_values` and `hash_set_values`: the objects one list, queue or
//! set holds, in its own order, nulls left out.
//! See docs/parity/specs/P4-13-14-extract-values.md.

use std::collections::{HashMap, HashSet};

use crate::hprof::ObjectId;
use crate::snapshot::Snapshot;

use super::super::ObjectSet;
use super::entries::{self, labelled};
use super::{Custom, Layout, Reader, VIEWS};

/// A list of copies can be of any length; a longer result is refused.
const MOST_COPIES: u64 = 10_000_000;

/// What the query asks for.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Wanted {
    /// A list or a queue; a set too, as it is a collection of values.
    List,
    Set,
}

/// Whether the collection class named is what is wanted, by its name.
fn is_wanted(class: &str, wanted: Wanted) -> bool {
    let name = class.rsplit(['.', '$']).next().unwrap_or(class);
    // Every set, its views and its wrappers say so; `SetFromMap` is one.
    let set = name.contains("Set") || class.ends_with("$SetFromMap");
    match wanted {
        Wanted::Set => set,
        Wanted::List => {
            set || ["List", "Queue", "Deque", "Vector", "Collection", "Values"]
                .iter()
                .any(|kind| name.contains(kind))
        }
    }
}

type Items = Option<Vec<Option<ObjectId>>>;

/// What a view of a map holds, if not its keys.
#[derive(Clone, Copy)]
enum Part {
    Entries,
    Values,
}

fn part_of(class: &str) -> Option<Part> {
    let name = class.rsplit(['.', '$']).next().unwrap_or(class);
    if name.contains("EntrySet") {
        Some(Part::Entries)
    } else if name.contains("Values") || name == "ValueCollection" {
        Some(Part::Values)
    } else {
        None
    }
}

impl<S: Snapshot> Reader<'_, S> {
    /// The elements of the collection, `None` if they cannot be read.
    fn items(&mut self, number: u32, layout: Layout, views: usize) -> Items {
        if matches!(layout, Layout::View(_)) {
            if let Some(part) = self.known_as(number).and_then(part_of) {
                return self.of_map(number, layout, part);
            }
        }
        Some(match layout {
            Layout::Empty => Vec::new(),
            Layout::View(field) => {
                let under = self.reference(number, field)??;
                let layout = self.layout_of(under)?;
                if views == VIEWS {
                    return None;
                }
                return self.items(under, layout, views + 1);
            }
            Layout::Sized(size, Some("root.elementData")) => {
                let from = self.count(number, "offset")?;
                let size = self.count(number, size)?;
                self.part(number, "root.elementData", from, size)?
            }
            Layout::Sized(size, Some("items")) => {
                let size = self.count(number, size)?;
                let from = self.count(number, "takeIndex")?;
                self.ring(number, "items", from, size)?
            }
            Layout::Sized(size, Some(array @ ("elementData" | "queue" | "q.queue"))) => {
                let size = self.count(number, size)?;
                self.part(number, array, 0, size)?
            }
            Layout::Deque => {
                let head = self.count(number, "head")?;
                let tail = self.count(number, "tail")?;
                let length = self.length(number, "elements")?;
                let size = (tail + length).checked_sub(head)? % length.max(1);
                self.ring(number, "elements", head, size)?
            }
            Layout::Used(array) | Layout::Length(array) => self.part(number, array, 0, u64::MAX)?,
            Layout::Fields(capacity) => {
                let none = self.no_element(number);
                let mut found = vec![self.element(number, "e0")?];
                if capacity > 1 && self.reference(number, "e1")? != none {
                    found.push(self.element(number, "e1")?);
                }
                found
            }
            Layout::Single("element") => vec![self.element(number, "element")?],
            Layout::Copies => {
                let copies = self.count(number, "n")?;
                if copies > MOST_COPIES {
                    return None;
                }
                vec![self.element(number, "element")?; copies as usize]
            }
            Layout::Chain(first) => {
                let first = self.reference(number, first)?;
                self.linked(first, None)?
            }
            // Before Java 7 a `LinkedList` is a ring through a node of its own.
            Layout::Linked if !self.has(number, "first") => {
                let header = self.reference(number, "header")??;
                let first = self.reference(header, "next")?;
                self.linked(first, Some(header))?
            }
            Layout::Linked => {
                let first = self.reference(number, "first")?;
                self.linked(first, None)?
            }
            // The sets, and the maps under their views.
            _ => {
                let entries = self.entries_as(number, layout, views)??;
                entries.into_iter().map(|(key, _)| key).collect()
            }
        })
    }

    /// The entries or the values of the map under a view of it. As MAT: a map
    /// of keys and values in turn has both for its entries, and an enum map
    /// its values.
    fn of_map(&mut self, mut number: u32, mut layout: Layout, part: Part) -> Items {
        for _ in 0..VIEWS {
            let Layout::View(field) = layout else {
                break;
            };
            number = self.reference(number, field)??;
            layout = self.layout_of(number)?;
        }
        let entries = match (part, layout) {
            (Part::Entries, Layout::Pairs(..)) => {
                let entries = self.entries_as(number, layout, 0)??;
                return Some(entries.into_iter().flat_map(|(k, v)| [k, v]).collect());
            }
            (Part::Entries, Layout::Sized(_, Some("vals"))) | (Part::Values, _) => {
                self.entries_as(number, layout, 0)??
            }
            (Part::Entries, _) => {
                let nodes = self.nodes(number, layout)?;
                return Some(nodes.into_iter().map(Some).collect());
            }
        };
        Some(entries.into_iter().map(|(_, value)| value).collect())
    }

    /// The object in the field, null for none.
    fn element(&self, number: u32, field: &str) -> Option<Option<ObjectId>> {
        Some(self.reference(number, field)?.map(|at| self.id(at)))
    }

    /// At most `size` slots of the array at `path`, from slot `from`.
    fn part(&self, number: u32, path: &str, from: u64, size: u64) -> Items {
        let Some(array) = self.reference(number, path)? else {
            return Some(Vec::new());
        };
        self.array_length(array)?;
        let from = usize::try_from(from).ok()?;
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        Some(
            self.snapshot
                .elements(array)
                .skip(from)
                .take(size)
                .collect(),
        )
    }

    /// `size` slots of the array at `path`, from slot `from` and round.
    fn ring(&self, number: u32, path: &str, from: u64, size: u64) -> Items {
        let slots = self.part(number, path, 0, u64::MAX)?;
        let size = usize::try_from(size).ok().filter(|&n| n <= slots.len())?;
        let from = usize::try_from(from).ok()?;
        Some(
            slots
                .iter()
                .cycle()
                .skip(from)
                .take(size)
                .copied()
                .collect(),
        )
    }

    /// What the nodes from `first` hold, by `next`, up to `end`.
    fn linked(&self, first: Option<u32>, end: Option<u32>) -> Items {
        let (mut next, mut found) = (first, Vec::new());
        // A damaged chain may go round.
        let mut seen = HashSet::new();
        while let Some(node) = next.filter(|&node| Some(node) != end && seen.insert(node)) {
            let held = ["item", "val", "value", "element"]
                .iter()
                .find_map(|field| self.reference(node, field))?;
            found.push(held.map(|at| self.id(at)));
            next = self.reference(node, "next")?;
        }
        Some(found)
    }
}

/// The numbers of the objects the one object of `set` holds, as `name` asks.
pub(crate) fn values<'a, S: Snapshot>(
    snapshot: &'a S,
    set: &ObjectSet,
    wanted: Wanted,
    custom: Option<Custom<'a>>,
) -> Result<Vec<u32>, String> {
    // A collection says its size and array in fields.
    if !snapshot.values_available() {
        return Err("collections are not available: the dump's values are not kept".to_string());
    }
    let number = set.numbers()[0];
    let custom = custom.map(|custom| {
        (
            super::super::overview::subclasses(snapshot, custom.class),
            custom,
        )
    });
    let mut reader = Reader {
        snapshot,
        layouts: HashMap::new(),
        custom,
    };
    let what = || labelled(snapshot, number);
    let mine = reader
        .custom
        .as_ref()
        .filter(|(classes, _)| classes.contains(&snapshot.class_of(number)));
    let items = if let Some((_, custom)) = mine {
        custom.array.and_then(|array| {
            let mut found: Vec<entries::Entry> = Vec::new();
            let table = reader.reference(number, array)?;
            if let Some(table) = table {
                reader.array_length(table)?;
                entries::chains(snapshot, table, custom.entry.as_ref(), |_, entry| {
                    found.push(entry)
                });
            }
            Some(found.into_iter().map(|(key, _)| key).collect())
        })
    } else {
        let kind = match wanted {
            Wanted::List => "list",
            Wanted::Set => "set",
        };
        let array = wanted == Wanted::List && reader.array_length(number).is_some();
        if array {
            Some(snapshot.elements(number).collect())
        } else {
            let layout = reader
                .layout_of(number)
                .filter(|_| {
                    reader
                        .known_as(number)
                        .is_some_and(|name| is_wanted(name, wanted))
                })
                .ok_or_else(|| format!("{} is not a {kind}", what()))?;
            reader.items(number, layout, 0)
        }
    };
    let items = items.ok_or_else(|| {
        format!(
            "the values of {} are not available: it cannot be read",
            what()
        )
    })?;
    // An element the dump does not hold has no row.
    Ok(items
        .into_iter()
        .flatten()
        .filter_map(|id| snapshot.number_of(id))
        .collect())
}
