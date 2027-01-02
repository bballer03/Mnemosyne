use crate::operation::{stage_done, until_stopped};
use crate::snapshot::Snapshot;
use crate::{
    graph::retained_by_number,
    hprof::{ClassDelta, ClassId, ClassLevelDelta},
};
use std::collections::HashMap;

const CHANGED_CLASSES_LISTED: usize = 10;
const CLASS_DELTAS_LISTED: usize = 20;

pub struct ClassLevelDiff {
    /// The classes whose shallow size changed, biggest change first, cut.
    pub changed: Vec<ClassDelta>,
    pub changed_total: u64,
    /// The classes whose instances or sizes changed, biggest retained change
    /// first, cut.
    pub deltas: Vec<ClassLevelDelta>,
    pub deltas_total: u64,
}

/// The [`stage_done`] calls of [`ClassStats::of`].
pub(crate) const CLASS_STATS_STAGES: u64 = 2;
/// The [`stage_done`] calls of [`compute_class_level_diff`].
pub(crate) const CLASS_DIFF_STAGES: u64 = 2 * CLASS_STATS_STAGES;

pub fn compute_class_level_diff(
    before_graph: &impl Snapshot,
    after_graph: &impl Snapshot,
) -> ClassLevelDiff {
    diff_class_stats(ClassStats::of(before_graph), ClassStats::of(after_graph))
}

/// What a class diff needs of one dump, so the dump itself can be dropped.
pub(crate) struct ClassStats(HashMap<String, ClassLevelStats>);

impl ClassStats {
    pub(crate) fn of(graph: &impl Snapshot) -> Self {
        Self(collect_class_level_stats(graph))
    }
}

pub(crate) fn diff_class_stats(before: ClassStats, after: ClassStats) -> ClassLevelDiff {
    let (before, after) = (before.0, after.0);
    let mut merged: HashMap<String, ClassLevelDelta> = HashMap::new();

    for (class_name, stats) in before {
        merged.insert(
            class_name.clone(),
            ClassLevelDelta {
                class_name,
                before_instances: stats.instances,
                after_instances: 0,
                before_shallow_bytes: stats.shallow_bytes,
                after_shallow_bytes: 0,
                before_retained_bytes: stats.retained_bytes,
                after_retained_bytes: 0,
            },
        );
    }

    for (class_name, stats) in after {
        let entry = merged.entry(class_name.clone()).or_insert(ClassLevelDelta {
            class_name,
            before_instances: 0,
            after_instances: 0,
            before_shallow_bytes: 0,
            after_shallow_bytes: 0,
            before_retained_bytes: 0,
            after_retained_bytes: 0,
        });
        entry.after_instances = stats.instances;
        entry.after_shallow_bytes = stats.shallow_bytes;
        entry.after_retained_bytes = stats.retained_bytes;
    }

    let mut changed: Vec<ClassDelta> = merged
        .values()
        .filter(|entry| entry.before_shallow_bytes != entry.after_shallow_bytes)
        .map(|entry| ClassDelta {
            name: entry.class_name.clone(),
            before_bytes: entry.before_shallow_bytes,
            after_bytes: entry.after_shallow_bytes,
        })
        .collect();
    changed.sort_by(|a, b| {
        let delta_a = a.after_bytes.abs_diff(a.before_bytes);
        let delta_b = b.after_bytes.abs_diff(b.before_bytes);
        delta_b.cmp(&delta_a).then_with(|| a.name.cmp(&b.name))
    });
    let changed_total = changed.len() as u64;
    changed.truncate(CHANGED_CLASSES_LISTED);

    let mut deltas: Vec<ClassLevelDelta> = merged
        .into_values()
        .filter(|entry| {
            entry.before_instances != entry.after_instances
                || entry.before_shallow_bytes != entry.after_shallow_bytes
                || entry.before_retained_bytes != entry.after_retained_bytes
        })
        .collect();

    deltas.sort_by(|a, b| {
        let delta_a = (a.after_retained_bytes as i128 - a.before_retained_bytes as i128).abs();
        let delta_b = (b.after_retained_bytes as i128 - b.before_retained_bytes as i128).abs();
        delta_b
            .cmp(&delta_a)
            .then_with(|| a.class_name.cmp(&b.class_name))
    });
    let deltas_total = deltas.len() as u64;
    deltas.truncate(CLASS_DELTAS_LISTED);
    ClassLevelDiff {
        changed,
        changed_total,
        deltas,
        deltas_total,
    }
}

#[derive(Default)]
struct ClassLevelStats {
    instances: u64,
    shallow_bytes: u64,
    retained_bytes: u64,
}

fn collect_class_level_stats(graph: &impl Snapshot) -> HashMap<String, ClassLevelStats> {
    // Classes of one name are one row. Names are looked up once per class.
    let mut group_by_class: HashMap<ClassId, u32> = HashMap::new();
    let mut group_by_name: HashMap<&str, u32> = HashMap::new();
    let mut names: Vec<&str> = Vec::new();
    let mut stats: Vec<ClassLevelStats> = Vec::new();
    let count = graph.object_ids().0.len() as u32;
    let mut groups: Vec<u32> = Vec::with_capacity(count as usize);
    for number in until_stopped(0..count) {
        let class_id = graph.class_of(number);
        let group = *group_by_class.entry(class_id).or_insert_with(|| {
            let name = graph.class_name(class_id).unwrap_or("<unknown>");
            *group_by_name.entry(name).or_insert_with(|| {
                names.push(name);
                stats.push(ClassLevelStats::default());
                names.len() as u32 - 1
            })
        });
        let entry = &mut stats[group as usize];
        entry.instances += 1;
        entry.shallow_bytes += graph.shallow_size(number);
        groups.push(group);
    }
    stage_done();

    let retained = retained_by_number(
        graph,
        names.len(),
        groups.into_iter().map(|group| Some(group as usize)),
    );
    for (entry, retained_bytes) in stats.iter_mut().zip(retained) {
        entry.retained_bytes = retained_bytes;
    }
    stage_done();

    names.into_iter().map(str::to_string).zip(stats).collect()
}
