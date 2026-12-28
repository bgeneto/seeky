//! Where each thread of the indexing spends its wall time: the own time of the
//! spans of the engine, added up by thread name and span name. Own time is the
//! time of a span without the spans that the same thread opened inside it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde::Serialize;
use tracing::span::Id;
use tracing::{Metadata, Subscriber};
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt as _};
use tracing_subscriber::registry::{LookupSpan, Registry};

/// The time of one span name on the threads of one name.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Stage {
    pub(crate) thread: String,
    pub(crate) span: &'static str,
    /// How often the span was open inside the window.
    pub(crate) count: u64,
    pub(crate) ms: f64,
}

/// An open span of one thread.
struct Frame {
    id: u64,
    span: &'static str,
    entered: Duration,
    /// The part of the window that the spans inside it took.
    inside: Duration,
}

/// The open spans of one thread. Only the end of the window looks at them from
/// another thread.
struct Thread {
    name: String,
    open: Mutex<Vec<Frame>>,
}

type Totals = BTreeMap<(String, &'static str), (u64, Duration)>;

struct Shared {
    now: Box<dyn Fn() -> Duration + Send + Sync>,
    begin: OnceLock<Duration>,
    end: OnceLock<Duration>,
    threads: Mutex<Vec<Arc<Thread>>>,
    totals: Mutex<Totals>,
}

thread_local! {
    /// The open spans of this thread, and the timing that they belong to.
    static THREAD: RefCell<Option<(Weak<Shared>, Arc<Thread>)>> = const { RefCell::new(None) };
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The own times of the spans between [`Self::begin`] and [`Self::end`].
#[derive(Clone)]
pub(crate) struct Stages(Arc<Shared>);

impl Stages {
    pub(crate) fn new() -> Self {
        let start = Instant::now();
        Self::with_clock(move || start.elapsed())
    }

    fn with_clock(now: impl Fn() -> Duration + Send + Sync + 'static) -> Self {
        Self(Arc::new(Shared {
            now: Box::new(now),
            begin: OnceLock::new(),
            end: OnceLock::new(),
            threads: Mutex::default(),
            totals: Mutex::default(),
        }))
    }

    /// What has to be installed for the spans to arrive here.
    pub(crate) fn subscriber(&self) -> impl Subscriber + Send + Sync + use<> {
        let ours =
            |metadata: &Metadata<'_>| metadata.is_span() && metadata.target().starts_with("seeky");
        Registry::default().with(Timing(Arc::clone(&self.0)).with_filter(filter_fn(ours)))
    }

    pub(crate) fn begin(&self) {
        let _ = self.0.begin.set((self.0.now)());
    }

    /// End the window, count the spans that are still open up to here, and
    /// give the times: by thread, the longest first.
    pub(crate) fn end(&self) -> Vec<Stage> {
        let now = (self.0.now)();
        let _ = self.0.end.set(now);
        for thread in lock(&self.0.threads).iter() {
            let mut open = lock(&thread.open);
            let mut child = Duration::ZERO;
            // From the innermost one, which its parent has to leave out. A span
            // that closes later finds no frame and adds nothing.
            for mut frame in open.drain(..).rev() {
                frame.inside += child;
                child = self.0.add(&thread.name, &frame, now).unwrap_or_default();
            }
        }
        let mut stages: Vec<Stage> = lock(&self.0.totals)
            .iter()
            .map(|((thread, span), (count, own))| Stage {
                thread: thread.clone(),
                span,
                count: *count,
                ms: own.as_secs_f64() * 1_000.0,
            })
            .collect();
        stages.sort_by(|a, b| a.thread.cmp(&b.thread).then(b.ms.total_cmp(&a.ms)));
        stages
    }
}

impl Shared {
    /// Add the own time of a span that is open until `left`, and give the part
    /// of the window that it covers, `None` when it has no part in it.
    fn add(&self, thread: &str, frame: &Frame, left: Duration) -> Option<Duration> {
        let begin = *self.begin.get()?;
        let left = self.end.get().map_or(left, |end| left.min(*end));
        let inside = left.checked_sub(frame.entered.max(begin))?;
        let mut totals = lock(&self.totals);
        let total = totals.entry((thread.to_owned(), frame.span)).or_default();
        total.0 += 1;
        total.1 += inside.saturating_sub(frame.inside);
        Some(inside)
    }

    /// The open spans of the calling thread.
    fn thread(self: &Arc<Self>) -> Arc<Thread> {
        THREAD.with_borrow_mut(|known| {
            if let Some((shared, thread)) = known
                && shared.as_ptr() == Arc::as_ptr(self)
            {
                return Arc::clone(thread);
            }
            let thread = Arc::new(Thread {
                name: std::thread::current()
                    .name()
                    .unwrap_or("unnamed")
                    .to_owned(),
                open: Mutex::default(),
            });
            lock(&self.threads).push(Arc::clone(&thread));
            *known = Some((Arc::downgrade(self), Arc::clone(&thread)));
            thread
        })
    }
}

struct Timing(Arc<Shared>);

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Timing {
    fn on_enter(&self, id: &Id, context: Context<'_, S>) {
        let Some(span) = context.span(id) else {
            return;
        };
        let frame = Frame {
            id: id.into_u64(),
            span: span.name(),
            entered: (self.0.now)(),
            inside: Duration::ZERO,
        };
        lock(&self.0.thread().open).push(frame);
    }

    fn on_exit(&self, id: &Id, _: Context<'_, S>) {
        let now = (self.0.now)();
        let thread = self.0.thread();
        let mut open = lock(&thread.open);
        let Some(at) = open.iter().rposition(|frame| frame.id == id.into_u64()) else {
            return;
        };
        let frame = open.remove(at);
        if let Some(inside) = self.0.add(&thread.name, &frame, now)
            && let Some(parent) = at.checked_sub(1)
        {
            open[parent].inside += inside;
        }
    }
}

/// The times as lines for a reader, with the share of `wall_seconds`.
pub(crate) fn table(stages: &[Stage], wall_seconds: f64) -> String {
    let mut lines = vec![format!(
        "{:<24} {:<28} {:>7} {:>10} {:>6}",
        "thread", "span", "count", "ms", "wall"
    )];
    lines.extend(stages.iter().map(|stage| {
        let share = stage.ms / (wall_seconds * 1_000.0).max(f64::EPSILON) * 100.0;
        format!(
            "{:<24} {:<28} {:>7} {:>10.1} {share:>5.1}%",
            stage.thread, stage.span, stage.count, stage.ms
        )
    }));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tracing::{Dispatch, debug_span, dispatcher};

    /// A timing on a clock that only the test moves, in milliseconds.
    fn timing() -> (Stages, Arc<AtomicU64>, Dispatch) {
        let now = Arc::new(AtomicU64::new(0));
        let clock = Arc::clone(&now);
        let stages =
            Stages::with_clock(move || Duration::from_millis(clock.load(Ordering::SeqCst)));
        let dispatch = Dispatch::new(stages.subscriber());
        (stages, now, dispatch)
    }

    fn times(stages: &[Stage]) -> Vec<(&str, &str, u64, f64)> {
        stages
            .iter()
            .map(|stage| (stage.thread.as_str(), stage.span, stage.count, stage.ms))
            .collect()
    }

    /// Run `work` on a thread of this name, with the spans going to `dispatch`.
    fn on_thread(name: &str, dispatch: &Dispatch, work: impl FnOnce() + Send) {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name(name.to_owned())
                .spawn_scoped(scope, || dispatcher::with_default(dispatch, work))
                .expect("thread");
        });
    }

    #[test]
    fn a_span_leaves_out_the_time_of_the_spans_inside_it() {
        let (stages, now, dispatch) = timing();
        let at = |ms| now.store(ms, Ordering::SeqCst);
        stages.begin();
        on_thread("lane", &dispatch, || {
            let outer = debug_span!("outer").entered();
            at(10);
            for end in [30, 35] {
                debug_span!("inner").in_scope(|| {
                    debug_span!("deepest").in_scope(|| at(end - 1));
                    at(end);
                });
            }
            at(50);
            drop(outer);
        });
        // The longest first.
        assert_eq!(
            times(&stages.end()),
            [
                ("lane", "outer", 1, 25.0),
                ("lane", "deepest", 2, 23.0),
                ("lane", "inner", 2, 2.0),
            ]
        );
    }

    #[test]
    fn a_span_over_a_border_counts_its_part_inside() {
        let (stages, now, dispatch) = timing();
        let at = |ms| now.store(ms, Ordering::SeqCst);
        on_thread("lane", &dispatch, || {
            debug_span!("before").in_scope(|| at(5));
            let life = debug_span!("life").entered();
            debug_span!("early").in_scope(|| at(8));
            let across = debug_span!("across").entered();
            at(10);
            stages.begin();
            at(30);
            drop(across);
            let resting = debug_span!("resting").entered();
            at(60);
            // The window ends while two spans are open.
            let found = stages.end();
            assert_eq!(
                times(&found),
                [
                    ("lane", "resting", 1, 30.0),
                    ("lane", "across", 1, 20.0),
                    ("lane", "life", 1, 0.0),
                ]
            );
            at(90);
            drop(resting);
            drop(life);
            debug_span!("after").in_scope(|| at(95));
            assert_eq!(stages.end(), found);
        });
    }

    #[test]
    fn threads_are_added_up_apart() {
        let (stages, now, dispatch) = timing();
        stages.begin();
        for (thread, takes) in [("semantic", 5), ("fast", 7), ("fast", 2)] {
            on_thread(thread, &dispatch, || {
                debug_span!("work").in_scope(|| now.fetch_add(takes, Ordering::SeqCst));
            });
        }
        assert_eq!(
            times(&stages.end()),
            [("fast", "work", 2, 9.0), ("semantic", "work", 1, 5.0)]
        );
    }

    #[test]
    fn the_table_gives_the_share_of_the_wall_time() {
        let stage = Stage {
            thread: "lane".into(),
            span: "index.claim",
            count: 3,
            ms: 500.0,
        };
        let table = table(&[stage], 2.0);
        let row = table.lines().nth(1).expect("row");
        assert!(row.starts_with("lane") && row.ends_with("25.0%"), "{table}");
    }
}
