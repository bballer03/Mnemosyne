//! Dependency-neutral progress observation and cooperative cancellation.

use std::cell::RefCell;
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

/// `items` until a cancel: what a long walk goes over. The walk's result is
/// then partial, and [`cancellable`] drops it.
pub(crate) fn until_stopped<T>(items: impl Iterator<Item = T>) -> impl Iterator<Item = T> {
    items.take_while(|_| !stop_asked())
}

/// Give an event to the operation's observer and to the process's.
pub(crate) fn report(observer: &dyn OperationObserver, event: OperationProgressSnapshot) {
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
