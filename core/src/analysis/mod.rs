pub mod ai;
pub mod array_analysis;
pub mod classloader;
pub mod collection;
pub mod engine;
pub mod inspector;
pub mod mode;
pub mod referrers;
pub mod string_analysis;
pub mod thread;
pub mod top_instances;

pub use ai::*;
pub use array_analysis::*;
pub use classloader::*;
pub use collection::*;
pub use engine::*;
pub use inspector::*;
pub use mode::{AnalysisMode, OVERVIEW_AUTO_THRESHOLD_BYTES};
pub(crate) use referrers::rank_by_referrer;
pub use referrers::*;
pub use string_analysis::*;
pub use thread::*;
pub use top_instances::*;

/// The most entries of a list that a caller's count or threshold can make long:
/// top-n results, duplicate groups, GC paths, query rows over MCP. A list this
/// ceiling cuts says so.
pub const LIST_CEILING: usize = 100_000;

/// The `count` smallest items, smallest first. It holds no more than that many
/// at a time, so a walk over every object of a heap stays small.
pub(crate) fn smallest<T: Ord>(count: usize, items: impl Iterator<Item = T>) -> Vec<T> {
    let mut kept = std::collections::BinaryHeap::new();
    for item in items {
        if kept.len() < count {
            kept.push(item);
        } else if let Some(mut largest) = kept.peek_mut() {
            if item < *largest {
                *largest = item;
            }
        }
    }
    kept.into_sorted_vec()
}

#[cfg(test)]
mod tests {
    use super::smallest;

    #[test]
    fn smallest_keeps_the_first_items_of_the_sorted_order() {
        let items = [5, 1, 4, 1, 3, 2];
        assert_eq!(smallest(3, items.into_iter()), [1, 1, 2]);
        assert_eq!(smallest(9, items.into_iter()), [1, 1, 2, 3, 4, 5]);
        assert!(smallest(0, items.into_iter()).is_empty());
    }
}
