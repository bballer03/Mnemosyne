use super::types::FoldedStacks;

pub fn apply_budget(
    mut stacks: FoldedStacks,
    min_fraction: f64,
    max_frames: usize,
) -> FoldedStacks {
    let total_weight = stacks.total_weight;
    let threshold = total_weight as f64 * min_fraction.max(0.0);
    let mut truncated_to_other = stacks.truncated_to_other;

    let mut kept = Vec::with_capacity(stacks.stacks.len());
    for stack in stacks.stacks.drain(..) {
        if threshold > 0.0 && (stack.weight as f64) < threshold {
            truncated_to_other += stack.weight;
        } else {
            kept.push(stack);
        }
    }

    // The lightest stacks go first, until the others fit.
    let mut frames = frame_count(&kept);
    if frames > max_frames {
        let mut order = (0..kept.len()).collect::<Vec<_>>();
        order.sort_by_cached_key(|&index| (kept[index].weight, kept[index].frames.join(";")));
        let mut dropped = vec![false; kept.len()];
        for index in order {
            if frames <= max_frames {
                break;
            }
            frames -= kept[index].frames.len();
            truncated_to_other += kept[index].weight;
            dropped[index] = true;
        }
        let mut dropped = dropped.into_iter();
        kept.retain(|_| dropped.next() == Some(false));
    }

    stacks.stacks = kept;
    stacks.truncated_to_other = truncated_to_other;
    stacks.frame_count = frame_count(&stacks.stacks);
    stacks.total_weight = total_weight;
    stacks
}

fn frame_count(stacks: &[crate::report::flamegraph::FoldedStack]) -> usize {
    stacks.iter().map(|stack| stack.frames.len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::flamegraph::{FlameRoot, FoldedStack, FoldedStacks};

    #[test]
    fn budget_min_fraction_folds_small_frames_into_other() {
        let stacks = FoldedStacks::new(
            FlameRoot::Dominator,
            vec![
                FoldedStack {
                    frames: vec!["<gc-root>".into(), "com.example.Big".into()],
                    weight: 1_000,
                },
                FoldedStack {
                    frames: vec!["<gc-root>".into(), "com.example.Small".into()],
                    weight: 1,
                },
            ],
            1_001,
        );

        let budgeted = apply_budget(stacks, 0.01, usize::MAX);

        assert_eq!(budgeted.stacks.len(), 1);
        assert_eq!(budgeted.truncated_to_other, 1);
        assert_eq!(budgeted.total_weight, 1_001);
    }

    #[test]
    fn budget_max_frames_caps_count() {
        let stacks = FoldedStacks::new(
            FlameRoot::Dominator,
            vec![
                FoldedStack {
                    frames: vec!["<gc-root>".into(), "com.example.A".into()],
                    weight: 500,
                },
                FoldedStack {
                    frames: vec!["<gc-root>".into(), "com.example.B".into()],
                    weight: 250,
                },
                FoldedStack {
                    frames: vec!["<gc-root>".into(), "com.example.C".into()],
                    weight: 5,
                },
            ],
            755,
        );

        let budgeted = apply_budget(stacks, 0.0, 4);

        assert!(budgeted.frame_count <= 4);
        assert_eq!(budgeted.truncated_to_other, 5);
        assert_eq!(budgeted.total_weight, 755);
    }
}
