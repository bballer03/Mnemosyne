//! Top consumers: which objects, classes, class loaders and packages retain the
//! most. See docs/parity/specs/P3-04-top-consumers.md.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;

use super::registry::{loader_name, ObjectSet, Row, RowOf, Section};
use super::CellValue;
use crate::graph::DominatorTree;
use crate::hprof::ClassId;
use crate::operation::stop_asked;
use crate::snapshot::Snapshot;

/// The percent of the total that a row must retain more than, unless asked.
pub(super) const THRESHOLD: u32 = 1;

/// The top dominators of a set of objects: the ones no other of them dominates.
/// Of the whole heap they are what the root of the dominator tree dominates.
pub(super) struct Consumers<'a, S> {
    snapshot: &'a S,
    dominator: &'a DominatorTree,
    ids: crate::snapshot::ObjectIds,
    /// Largest retained first, equal sizes in address order.
    pub top: Vec<u32>,
    /// The sum of their retained sizes.
    pub total: u64,
    /// A row is listed if it retains more than this; a package also if it
    /// retains just this.
    limit: u64,
}

/// What some of the top dominators add up to.
#[derive(Default)]
struct Sum {
    objects: u64,
    shallow: u64,
    retained: u64,
    members: Vec<u32>,
}

/// A package, or a class under one.
#[derive(Default)]
struct Package {
    name: String,
    retained: u64,
    objects: u64,
    members: Vec<u32>,
    below: HashMap<String, usize>,
}

impl<'a, S: Snapshot> Consumers<'a, S> {
    pub fn new(
        snapshot: &'a S,
        dominator: &'a DominatorTree,
        input: Option<&ObjectSet>,
        percent: u32,
    ) -> Self {
        let mut top: Vec<u32> = dominator.children(0).iter().map(|&n| n - 1).collect();
        if let Some(set) = input {
            // Down from the root, a member ends its branch.
            let mut stack = std::mem::take(&mut top);
            while let Some(number) = stack.pop() {
                if stop_asked() {
                    break;
                }
                if set.numbers().binary_search(&number).is_ok() {
                    top.push(number);
                } else {
                    stack.extend(dominator.children(number + 1).iter().map(|&n| n - 1));
                }
            }
        }
        let retained = dominator.retained_sizes_by_number();
        top.sort_unstable_by_key(|&n| (Reverse(retained[n as usize]), n));
        let total = top.iter().map(|&n| retained[n as usize]).sum();
        Self {
            snapshot,
            dominator,
            ids: snapshot.object_ids(),
            top,
            total,
            limit: u64::from(percent) * total / 100,
        }
    }

    /// Also list a group that retains just the limit.
    pub fn with_those_at_limit(mut self) -> Self {
        self.limit = self.limit.saturating_sub(1);
        self
    }

    pub fn retained(&self, number: u32) -> u64 {
        self.dominator.retained_sizes_by_number()[number as usize]
    }

    /// The top dominators that are listed themselves.
    pub fn objects(&self) -> impl Iterator<Item = u32> + '_ {
        self.top
            .iter()
            .copied()
            .take_while(|&n| self.retained(n) > self.limit)
    }

    fn class_name(&self, class: ClassId) -> &str {
        self.snapshot.class_name(class).unwrap_or("<unknown>")
    }

    /// The top dominators added up by what `key` says of each; the sums over the
    /// limit, largest first.
    fn grouped(&self, mut key: impl FnMut(u32) -> u64) -> Vec<(u64, Sum)> {
        let mut sums: HashMap<u64, Sum> = HashMap::new();
        for &number in self.top.iter().take_while(|_| !stop_asked()) {
            let sum = sums.entry(key(number)).or_default();
            sum.objects += 1;
            sum.shallow += self.snapshot.shallow_size(number);
            sum.retained += self.retained(number);
            sum.members.push(number);
        }
        let mut sums: Vec<_> = sums
            .into_iter()
            .filter(|(_, sum)| sum.retained > self.limit)
            .collect();
        sums.sort_unstable_by_key(|(key, sum)| (Reverse(sum.retained), *key));
        sums
    }

    fn row(&self, name: String, what: String, sum: Sum) -> Row {
        Row {
            cells: vec![
                CellValue::Str(name),
                int(sum.objects),
                int(sum.shallow),
                int(sum.retained),
                CellValue::Share(sum.retained, self.total),
            ],
            of: RowOf::Section(Arc::new(Section {
                what,
                set: ObjectSet::new(sum.members),
                rows: Vec::new(),
            })),
        }
    }

    /// By class. A class object counts as a `java.lang.Class`.
    pub fn by_class(&self) -> Vec<Row> {
        self.grouped(|n| self.snapshot.class_of(n))
            .into_iter()
            .map(|(class, sum)| {
                let name = self.class_name(class).to_string();
                let what = format!("top dominators of class {name}");
                self.row(name, what, sum)
            })
            .collect()
    }

    /// By class loader: a class object's own loader, a loader itself, else the
    /// loader of the object's class.
    pub fn by_class_loader(&self) -> Vec<Row> {
        let mut loads: HashMap<ClassId, bool> = HashMap::new();
        let loader = |number: u32| {
            let id = self.ids.0[number as usize];
            if let Some(class) = self.snapshot.class(id) {
                return class.class_loader_id;
            }
            let class = self.snapshot.class_of(number);
            let is_loader = *loads
                .entry(class)
                .or_insert_with(|| self.extends(class, "java.lang.ClassLoader"));
            if is_loader {
                id
            } else {
                let class = self.snapshot.class(class);
                class.map_or(0, |class| class.class_loader_id)
            }
        };
        self.grouped(loader)
            .into_iter()
            .map(|(id, sum)| {
                let name = loader_name(self.snapshot, id);
                let what = format!("top dominators of the classes defined by {name}");
                self.row(name, what, sum)
            })
            .collect()
    }

    fn extends(&self, class: ClassId, name: &str) -> bool {
        let mut current = class;
        // Bounded: a damaged dump can name a class as its own superclass.
        for _ in 0..=self.snapshot.class_count() {
            match self.snapshot.class(current) {
                Some(info) if info.name.as_deref() == Some(name) => return true,
                Some(info) => current = info.super_class_id,
                None => break,
            }
        }
        false
    }

    /// The package tree, from `<all>`. An object is under the name of its class,
    /// a class object under its own.
    pub fn by_package(&self) -> Vec<Row> {
        let mut nodes = vec![Package {
            name: "<all>".to_string(),
            ..Package::default()
        }];
        // The nodes from `<all>` to each class's own.
        let mut chains: HashMap<ClassId, Vec<usize>> = HashMap::new();
        let mut own: Vec<ClassId> = Vec::with_capacity(self.top.len());
        for &number in self.top.iter().take_while(|_| !stop_asked()) {
            let id = self.ids.0[number as usize];
            let class = match self.snapshot.class(id) {
                Some(class) => class.class_obj_id,
                None => self.snapshot.class_of(number),
            };
            own.push(class);
            let chain = chains.entry(class).or_insert_with(|| {
                let mut chain = vec![0];
                for part in self.class_name(class).split('.') {
                    let above = chain[chain.len() - 1];
                    let next = nodes.len();
                    let at = *nodes[above].below.entry(part.to_string()).or_insert(next);
                    if at == next {
                        nodes.push(Package {
                            name: part.to_string(),
                            ..Package::default()
                        });
                    }
                    chain.push(at);
                }
                chain
            });
            let retained = self.retained(number);
            for &at in chain.iter() {
                nodes[at].retained += retained;
                nodes[at].objects += 1;
            }
        }
        // Only the listed ones keep their members.
        for (&number, class) in self.top.iter().zip(own) {
            for &at in &chains[&class] {
                if nodes[at].retained >= self.limit {
                    nodes[at].members.push(number);
                }
            }
        }
        self.package_rows(&mut nodes, vec![0], "")
    }

    /// The rows of the nodes `at` that reach the limit, under `above`.
    fn package_rows(&self, nodes: &mut [Package], at: Vec<usize>, above: &str) -> Vec<Row> {
        let mut at: Vec<usize> = at
            .into_iter()
            .filter(|&at| nodes[at].objects > 0 && nodes[at].retained >= self.limit)
            .collect();
        at.sort_unstable_by(|&a, &b| {
            (Reverse(nodes[a].retained), &nodes[a].name)
                .cmp(&(Reverse(nodes[b].retained), &nodes[b].name))
        });
        at.into_iter()
            .map(|at| {
                let node = std::mem::take(&mut nodes[at]);
                // `<all>` is no part of a name.
                let path = match above {
                    "" | "<all>" => node.name.clone(),
                    _ => format!("{above}.{}", node.name),
                };
                let below = node.below.into_values().collect();
                let rows = self.package_rows(nodes, below, &path);
                let what = if at == 0 {
                    "all top dominators".to_string()
                } else {
                    format!("top dominators under {path}")
                };
                Row {
                    cells: vec![
                        CellValue::Str(node.name),
                        int(node.retained),
                        CellValue::Share(node.retained, self.total),
                        int(node.objects),
                    ],
                    of: RowOf::Section(Arc::new(Section {
                        what,
                        set: ObjectSet::new(node.members),
                        rows,
                    })),
                }
            })
            .collect()
    }
}

fn int(value: u64) -> CellValue {
    CellValue::Int(value as i64)
}
