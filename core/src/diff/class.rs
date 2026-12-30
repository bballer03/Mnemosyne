use crate::operation::{stage_done, until_stopped};
use crate::snapshot::Snapshot;
use crate::{
    graph::group_retained_sizes,
    hprof::{ClassDelta, ClassLevelDelta},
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

/// The [`stage_done`] calls of [`compute_class_level_diff`].
pub(crate) const CLASS_DIFF_STAGES: u64 = 4;

pub fn compute_class_level_diff(
    before_graph: &impl Snapshot,
    after_graph: &impl Snapshot,
) -> ClassLevelDiff {
    let before = collect_class_level_stats(before_graph);
    let after = collect_class_level_stats(after_graph);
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
    let mut stats: HashMap<String, ClassLevelStats> = HashMap::new();

    for obj in until_stopped(graph.objects()) {
        let class_name = graph
            .class_name(obj.class_id())
            .unwrap_or("<unknown>")
            .to_string();
        let entry = stats.entry(class_name).or_default();
        entry.instances += 1;
        entry.shallow_bytes += obj.shallow_size();
    }
    stage_done();

    let names: Vec<String> = stats.keys().cloned().collect();
    let group_by_name: HashMap<&str, usize> = names
        .iter()
        .enumerate()
        .map(|(group, name)| (name.as_str(), group))
        .collect();
    let retained = group_retained_sizes(graph, names.len(), |object| {
        let name = graph.class_name(object.class_id()).unwrap_or("<unknown>");
        group_by_name.get(name).copied()
    });
    for (name, retained_bytes) in names.iter().zip(retained) {
        if let Some(entry) = stats.get_mut(name) {
            entry.retained_bytes = retained_bytes;
        }
    }
    stage_done();

    stats
}
