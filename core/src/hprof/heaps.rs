//! A file can hold several heap dumps: a `HEAP_DUMP` record is one, and so are
//! the segments up to a `HEAP_DUMP_END`. Strings, classes and stacks are shared
//! by all. One of them is read, chosen by number from 1.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::{TAG_HEAP_DUMP, TAG_HEAP_DUMP_SEGMENT};
use crate::errors::{CoreError, CoreResult};

/// Names the heap to read, for a process that was not told otherwise.
pub const HEAP_NUMBER_VAR: &str = "MNEMOSYNE_HEAP_NUMBER";

/// 0 until [`select_heap`] is called.
static SELECTED: AtomicU32 = AtomicU32::new(0);
/// What the last heap read in this process came from.
static LAST_READ: Mutex<Option<Heaps>> = Mutex::new(None);

/// Read heap `number` from every file from now on.
pub fn select_heap(number: u32) {
    SELECTED.store(number, Ordering::Relaxed);
}

/// The number [`select_heap`] or [`HEAP_NUMBER_VAR`] names, or 1.
pub fn selected_heap() -> CoreResult<u32> {
    let number = SELECTED.load(Ordering::Relaxed);
    if number > 0 {
        return Ok(number);
    }
    let Ok(text) = std::env::var(HEAP_NUMBER_VAR) else {
        return Ok(1);
    };
    text.parse()
        .ok()
        .filter(|&number| number > 0)
        .ok_or_else(|| CoreError::ConfigError {
            detail: format!("{HEAP_NUMBER_VAR} is not a heap number: {text:?}"),
            suggestion: Some("use a number from 1".into()),
        })
}

/// The heaps of one file, and the one that was read.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Heaps {
    read: u32,
    /// When each heap starts, in seconds after the time in the file header.
    seconds: Vec<f64>,
}

impl Heaps {
    pub(crate) fn number(&self) -> u32 {
        self.read.max(1)
    }

    /// Milliseconds from the time in the file header to this heap.
    pub(crate) fn offset_millis(&self) -> u64 {
        let at = self.number() as usize - 1;
        self.seconds
            .get(at)
            .map_or(0, |seconds| (seconds * 1000.0) as u64)
    }

    /// This, if the file holds more than one heap.
    pub(crate) fn several(&self) -> Option<&Self> {
        (self.seconds.len() > 1).then_some(self)
    }

    /// Which heap this is and what else there is, if there is a choice.
    pub fn note(&self) -> Option<String> {
        if self.seconds.len() < 2 {
            return None;
        }
        // HotSpot records no times, so they are shown only if a file has some.
        let timed = self.seconds.iter().any(|&seconds| seconds > 0.0);
        let list: Vec<_> = (1..)
            .zip(&self.seconds)
            .map(|(number, seconds)| match timed {
                true => format!("#{number} at +{seconds:.1}s"),
                false => format!("#{number}"),
            })
            .collect();
        Some(format!(
            "the file holds {} heaps ({}{}); this result is from #{}. \
             Choose with --heap-number N or {HEAP_NUMBER_VAR}=N.",
            self.seconds.len(),
            list.join(", "),
            if timed {
                ""
            } else {
                "; the file records no times"
            },
            self.read,
        ))
    }
}

/// The note of the last heap read by this process, for a command to print.
pub fn last_heap_note() -> Option<String> {
    LAST_READ.lock().ok()?.as_ref()?.note()
}

pub(crate) fn remember(heaps: &Heaps) {
    if let Ok(mut last) = LAST_READ.lock() {
        *last = Some(heaps.clone());
    }
}

/// Tells the heaps apart while the records of a file go by.
pub(crate) struct HeapCounter {
    wanted: u32,
    /// Segments of the last heap may still follow.
    open: bool,
    seconds: Vec<f64>,
}

impl HeapCounter {
    pub(crate) fn new(wanted: u32) -> Self {
        Self {
            wanted,
            open: false,
            seconds: Vec::new(),
        }
    }

    /// Whether this heap dump record is part of the wanted heap.
    pub(crate) fn dump_record(&mut self, tag: u8, microseconds: u32) -> bool {
        debug_assert!(tag == TAG_HEAP_DUMP || tag == TAG_HEAP_DUMP_SEGMENT);
        if tag == TAG_HEAP_DUMP || !self.open {
            self.seconds.push(f64::from(microseconds) / 1e6);
        }
        self.open = tag == TAG_HEAP_DUMP_SEGMENT;
        self.seconds.len() as u64 == u64::from(self.wanted)
    }

    /// Whether the wanted heap is behind. Records from here on belong to later
    /// dumps, where the same id can name something else: they may add names but
    /// not replace any.
    pub(crate) fn passed(&self) -> bool {
        let count = self.seconds.len() as u64;
        let wanted = u64::from(self.wanted);
        count > wanted || (count == wanted && !self.open)
    }

    pub(crate) fn end_record(&mut self) {
        self.open = false;
    }

    /// The heaps of the whole file. Fails if the wanted one is not among them.
    pub(crate) fn finish(self) -> CoreResult<Heaps> {
        let count = self.seconds.len();
        // A file with no heap dump at all reads as an empty heap, as before.
        if u64::from(self.wanted) > count.max(1) as u64 {
            return Err(CoreError::NoSuchHeap {
                number: self.wanted,
                count,
            });
        }
        let heaps = Heaps {
            read: self.wanted,
            seconds: self.seconds,
        };
        remember(&heaps);
        Ok(heaps)
    }
}
