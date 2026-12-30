//! Dependency-neutral progress observation and cooperative cancellation.

use std::cell::{Cell, RefCell};
use std::future::{poll_fn, Future};
use std::pin::pin;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, OnceLock,
};

use serde::{Deserialize, Serialize};
use std::time::Instant;

/// Named phases shared by core operations and host progress events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OperationPhase {
    Accepted,
    Opening,
    Parsing,
    BuildingGraph,
    ComputingDominators,
    Analyzing,
    Rendering,
    Committing,
    Cancelling,
    Cancelled,
    Complete,
    Failed,
}

/// Generic progress payload emitted by dependency-neutral core operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationProgressSnapshot {
    pub phase: OperationPhase,
    pub completed: Option<u64>,
    pub total: Option<u64>,
    pub unit: Option<String>,
    pub indeterminate: bool,
    pub elapsed_ms: u64,
}

/// Cloneable cooperative cancellation signal shared across operation layers.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
}

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Whether `other` is this signal, not one like it.
    pub(crate) fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.cancelled, &other.cancelled)
    }
}

/// Receives bounded progress updates and exposes cooperative cancellation.
pub trait OperationObserver: Send + Sync {
    fn progress(&self, event: OperationProgressSnapshot);
    fn is_cancelled(&self) -> bool;
}

/// The observer of a caller that has none of its own: it is the one the thread
/// is [`cancellable`] under, and nothing outside that. So never pass it to
/// [`cancellable`] itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopOperationObserver;

impl OperationObserver for NoopOperationObserver {
    fn progress(&self, event: OperationProgressSnapshot) {
        if let Some(observer) = CANCEL.with(|cancel| cancel.borrow().clone()) {
            observer.progress(event);
        }
    }

    fn is_cancelled(&self) -> bool {
        stop_asked()
    }
}

/// The observer of work that cannot give up half way: it passes progress on as
/// [`NoopOperationObserver`] does, and never cancels.
pub(crate) struct Unstoppable;

impl OperationObserver for Unstoppable {
    fn progress(&self, event: OperationProgressSnapshot) {
        NoopOperationObserver.progress(event);
    }

    fn is_cancelled(&self) -> bool {
        false
    }
}

static PROCESS_OBSERVER: OnceLock<Box<dyn OperationObserver>> = OnceLock::new();

/// Watch every operation of this process, also those its caller does not
/// observe. It only sees progress: it cannot cancel. The first one stays.
pub fn observe_process(observer: Box<dyn OperationObserver>) {
    let _ = PROCESS_OBSERVER.set(observer);
}

thread_local! {
    static CANCEL: RefCell<Option<Arc<dyn OperationObserver>>> = const { RefCell::new(None) };
}

/// Run `work` so that its long loops stop once `observer` cancels, on this
/// thread. A cancelled operation is an error: what `work` had made by then may
/// be partial and is dropped.
pub fn cancellable<T>(
    observer: Arc<dyn OperationObserver>,
    work: impl FnOnce() -> T,
) -> Result<T, crate::CoreError> {
    let restore = watch(observer.clone());
    let made = work();
    drop(restore);
    finished(&*observer, made)
}

/// [`cancellable`] for a future, on whichever threads it is polled.
pub async fn cancellable_future<T>(
    observer: Arc<dyn OperationObserver>,
    work: impl Future<Output = T>,
) -> Result<T, crate::CoreError> {
    let mut work = pin!(work);
    let made = poll_fn(|context| {
        let _restore = watch(observer.clone());
        work.as_mut().poll(context)
    })
    .await;
    finished(&*observer, made)
}

/// Puts back the thread's observer of before.
struct Restore(Option<Arc<dyn OperationObserver>>);

impl Drop for Restore {
    fn drop(&mut self) {
        CANCEL.with(|cancel| *cancel.borrow_mut() = self.0.take());
    }
}

fn watch(observer: Arc<dyn OperationObserver>) -> Restore {
    Restore(CANCEL.with(|cancel| cancel.borrow_mut().replace(observer)))
}

fn finished<T>(observer: &dyn OperationObserver, made: T) -> Result<T, crate::CoreError> {
    if observer.is_cancelled() {
        return Err(crate::CoreError::OperationCancelled);
    }
    Ok(made)
}

/// What a long loop asks to know whether to stop. Outside [`cancellable`] it is
/// always false.
pub(crate) fn stop_asked() -> bool {
    CANCEL.with(|cancel| {
        cancel
            .borrow()
            .as_ref()
            .is_some_and(|observer| observer.is_cancelled())
    })
}

/// `first` here and `second` on another thread. A cancel stops both; only
/// `first` reports progress, as two counts would go back and forth.
pub(crate) fn both<A, B: Send>(
    first: impl FnOnce() -> A,
    second: impl FnOnce() -> B + Send,
) -> (A, B) {
    let observer = CANCEL.with(|cancel| cancel.borrow().clone());
    std::thread::scope(|scope| {
        let second = scope.spawn(move || {
            let _cancel = observer.map(watch);
            MUTED.set(true);
            second()
        });
        let first = first();
        let second = second
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        (first, second)
    })
}

/// `items` until a cancel: what a long walk goes over. The walk's result is
/// then partial, and [`cancellable`] drops it.
pub(crate) fn until_stopped<T>(items: impl Iterator<Item = T>) -> impl Iterator<Item = T> {
    items.take_while(|_| !stop_asked())
}

/// Give an event to the operation's observer and to the process's.
pub(crate) fn report(observer: &dyn OperationObserver, event: OperationProgressSnapshot) {
    if MUTED.get() {
        return;
    }
    if let Some(process) = PROCESS_OBSERVER.get() {
        process.progress(event.clone());
    }
    observer.progress(event);
}

/// Report a stage that has a fixed number of steps.
pub(crate) fn report_step(
    observer: &dyn OperationObserver,
    phase: OperationPhase,
    started: Instant,
    done: u64,
    total: u64,
) {
    report(
        observer,
        OperationProgressSnapshot {
            phase,
            completed: Some(done),
            total: Some(total),
            unit: Some("steps".to_string()),
            indeterminate: false,
            elapsed_ms: started.elapsed().as_millis() as u64,
        },
    );
}

thread_local! {
    static STAGES: Cell<Option<(Instant, u64, u64)>> = const { Cell::new(None) };
}

/// The progress of work that is `total` stages long, on this thread: none done
/// now, one more at each [`stage_done`] while the value lives. The loops inside
/// report nothing.
pub(crate) fn stages(total: u64) -> Stages {
    let inner = quiet();
    STAGES.set(Some((Instant::now(), 0, total)));
    report_step(
        &NoopOperationObserver,
        OperationPhase::Analyzing,
        Instant::now(),
        0,
        total,
    );
    Stages { _inner: inner }
}

pub(crate) struct Stages {
    _inner: Quiet,
}

impl Drop for Stages {
    fn drop(&mut self) {
        STAGES.set(None);
    }
}

/// Nothing outside [`stages`], and nothing after a cancel.
pub(crate) fn stage_done() {
    if let Some((started, done, total)) = STAGES.get().filter(|_| !stop_asked()) {
        STAGES.set(Some((started, done + 1, total)));
        report_step(
            &NoopOperationObserver,
            OperationPhase::Analyzing,
            started,
            done + 1,
            total,
        );
    }
}

thread_local! {
    static QUIET: Cell<bool> = const { Cell::new(false) };
    /// Set on the second thread of [`both`], which reports nothing.
    static MUTED: Cell<bool> = const { Cell::new(false) };
}

/// While it lives, walks on this thread report nothing: what is around them
/// reports its own progress, and two counts in one stage would go back.
pub(crate) struct Quiet(bool);

pub(crate) fn quiet() -> Quiet {
    Quiet(QUIET.replace(true))
}

impl Drop for Quiet {
    fn drop(&mut self) {
        QUIET.set(self.0);
    }
}

/// The progress of one long loop, at most about a hundred events. A loop inside
/// it reports nothing.
pub(crate) struct Progress {
    phase: OperationPhase,
    unit: &'static str,
    total: u64,
    done: u64,
    next: u64,
    started: Instant,
    inner: Quiet,
}

impl Progress {
    pub(crate) fn new(phase: OperationPhase, unit: &'static str, total: usize) -> Self {
        let progress = Self {
            phase,
            unit,
            total: total as u64,
            done: 0,
            next: (total as u64 / 100).max(1),
            started: Instant::now(),
            inner: quiet(),
        };
        progress.send(0);
        progress
    }

    pub(crate) fn step(&mut self) {
        self.done += 1;
        if self.done >= self.next && self.done < self.total {
            self.next += (self.total / 100).max(1);
            self.send(self.done);
        }
    }

    /// The loop is over, also when it found what it looked for early. Not
    /// after a cancel.
    pub(crate) fn finish(self) {
        if !stop_asked() {
            self.send(self.total);
        }
    }

    fn send(&self, done: u64) {
        // `inner.0`: there is a loop around this one.
        if self.inner.0 {
            return;
        }
        report(
            &NoopOperationObserver,
            OperationProgressSnapshot {
                phase: self.phase,
                completed: Some(done),
                total: Some(self.total),
                unit: Some(self.unit.to_string()),
                indeterminate: false,
                elapsed_ms: self.started.elapsed().as_millis() as u64,
            },
        );
    }
}

/// [`until_stopped`] that reports how many of `items` are done.
pub(crate) fn walk<I: ExactSizeIterator>(
    phase: OperationPhase,
    unit: &'static str,
    mut items: I,
) -> impl Iterator<Item = I::Item> {
    let mut progress = Some(Progress::new(phase, unit, items.len()));
    let mut first = true;
    std::iter::from_fn(move || {
        if stop_asked() {
            return None;
        }
        // An item is done when the next one is asked for.
        if !std::mem::replace(&mut first, false) {
            progress.as_mut()?.step();
        }
        let item = items.next();
        if item.is_none() {
            progress.take()?.finish();
        }
        item
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Observer(CancellationToken);

    impl OperationObserver for Observer {
        fn progress(&self, _event: OperationProgressSnapshot) {}

        fn is_cancelled(&self) -> bool {
            self.0.is_cancelled()
        }
    }

    #[test]
    fn a_cancelled_operation_gives_no_result_and_stops_asking_afterwards() {
        let token = CancellationToken::new();
        let observer = Arc::new(Observer(token.clone()));
        let done = cancellable(observer.clone(), || {
            assert!(!stop_asked());
            1
        });
        assert_eq!(done.ok(), Some(1));

        let cancelled = cancellable(observer, || {
            token.cancel();
            assert!(stop_asked());
            "partial"
        });
        assert!(matches!(
            cancelled,
            Err(crate::CoreError::OperationCancelled)
        ));
        assert!(!stop_asked());
    }

    #[derive(Default)]
    struct Seen(std::sync::Mutex<Vec<(u64, u64)>>);

    impl OperationObserver for Seen {
        fn progress(&self, event: OperationProgressSnapshot) {
            let counts = (event.completed.unwrap(), event.total.unwrap());
            self.0.lock().unwrap().push(counts);
        }

        fn is_cancelled(&self) -> bool {
            false
        }
    }

    #[test]
    fn a_walk_reports_rising_counts_to_its_total_and_no_walk_inside_it() {
        let seen = Arc::new(Seen::default());
        let sum: usize = cancellable(seen.clone(), || {
            walk(OperationPhase::Analyzing, "objects", 0..1000usize)
                .map(|n| n + walk(OperationPhase::Analyzing, "objects", 0..3usize).count())
                .sum()
        })
        .unwrap();
        assert_eq!(sum, 499_500 + 3000);
        let counts = seen.0.lock().unwrap().clone();
        assert_eq!(counts.first(), Some(&(0, 1000)));
        assert_eq!(counts.last(), Some(&(1000, 1000)));
        assert_eq!(counts.len(), 101);
        assert!(counts.windows(2).all(|two| two[0].0 < two[1].0));
    }

    #[tokio::test]
    async fn a_cancelled_future_gives_no_result() {
        let token = CancellationToken::new();
        let observer = Arc::new(Observer(token.clone()));
        let cancelled = cancellable_future(observer, async {
            tokio::task::yield_now().await;
            token.cancel();
            assert!(stop_asked());
            until_stopped(0..3).count()
        })
        .await;
        assert!(matches!(
            cancelled,
            Err(crate::CoreError::OperationCancelled)
        ));
        assert!(!stop_asked());
    }
}
