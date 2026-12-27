//! Asks the system for a place for a thread.

use ort::environment::ThreadManager;
use seeky_core::{CoreChoice, ThreadPlacement, ThreadPlacer};
use std::sync::Arc;
use std::thread::JoinHandle;

/// Asks the system of this computer, for the calling thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemPlacer;

impl ThreadPlacer for SystemPlacer {
    fn place(&self, placement: ThreadPlacement) -> bool {
        place_current_thread(placement)
    }

    fn current_core(&self) -> Option<CoreChoice> {
        current_thread_core()
    }
}

#[cfg(windows)]
#[allow(unsafe_code)] // Audited settings of the calling thread only (SPEC-0001-R6).
fn place_current_thread(placement: ThreadPlacement) -> bool {
    use seeky_core::ThreadQuality;
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadInformation, SetThreadPriority, SetThreadSelectedCpuSets,
        THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
        ThreadPowerThrottling,
    };

    const SPEED: u32 = THREAD_POWER_THROTTLING_EXECUTION_SPEED;
    // The control mask says what this thread decides, the state mask how.
    // Below normal and never idle: an idle thread that holds a lock could stop
    // a search.
    let (control, state, priority) = match placement.quality {
        ThreadQuality::System => (0, 0, THREAD_PRIORITY_NORMAL),
        ThreadQuality::Eco => (SPEED, SPEED, THREAD_PRIORITY_BELOW_NORMAL),
        ThreadQuality::High => (SPEED, 0, THREAD_PRIORITY_NORMAL),
    };
    let throttling = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: control,
        StateMask: state,
    };
    let size = u32::try_from(size_of_val(&throttling)).unwrap_or_default();
    // An empty list takes an earlier selection back.
    let ids = if placement.cpu_sets && placement.cores != CoreChoice::Any {
        super::topology::cpu_topology().ids(placement.cores)
    } else {
        Vec::new()
    };
    // SAFETY: `GetCurrentThread` gives a pseudo-handle that is always valid for
    // the calling thread and is not closed. Each call only reads a live local
    // whose size or length it is given, and keeps no pointer. An empty `ids`
    // passes a count of 0, so its pointer is not read.
    let (throttled, prioritized, selected) = unsafe {
        let thread = GetCurrentThread();
        (
            SetThreadInformation(
                thread,
                ThreadPowerThrottling,
                (&raw const throttling).cast(),
                size,
            )
            .is_ok(),
            SetThreadPriority(thread, priority).is_ok(),
            SetThreadSelectedCpuSets(thread, &ids).as_bool(),
        )
    };
    throttled && prioritized && selected
}

#[cfg(not(windows))]
fn place_current_thread(placement: ThreadPlacement) -> bool {
    placement == ThreadPlacement::default()
}

#[cfg(windows)]
#[allow(unsafe_code)] // Audited read of the processor of the calling thread (SPEC-0001-R6).
fn current_thread_core() -> Option<CoreChoice> {
    use windows::Win32::System::Threading::GetCurrentProcessorNumberEx;

    // SAFETY: the call takes no argument and fills a structure that the binding
    // owns and returns by value.
    let processor = unsafe { GetCurrentProcessorNumberEx() };
    super::topology::cpu_topology().kind_of(processor.Group, processor.Number)
}

#[cfg(not(windows))]
fn current_thread_core() -> Option<CoreChoice> {
    None
}

/// Makes the threads of a session, each of which asks for its place before its
/// first work.
pub(crate) struct PlacedThreads {
    placer: Arc<dyn ThreadPlacer>,
    placement: ThreadPlacement,
}

impl PlacedThreads {
    pub(crate) fn new(placer: Arc<dyn ThreadPlacer>, placement: ThreadPlacement) -> Self {
        Self { placer, placement }
    }
}

impl ThreadManager for PlacedThreads {
    type Thread = JoinHandle<()>;

    fn create(&self, work: impl FnOnce() + Send + 'static) -> ort::Result<Self::Thread> {
        let placer = Arc::clone(&self.placer);
        let placement = self.placement;
        std::thread::Builder::new()
            .name("seeky-ort".to_string())
            .spawn(move || {
                // A refused wish is no error: the work runs on any core.
                placer.place(placement);
                work();
            })
            .map_err(|error| ort::Error::new(format!("no session thread: {}", error.kind())))
    }

    fn join(thread: Self::Thread) -> ort::Result<()> {
        thread
            .join()
            .map_err(|_| ort::Error::new("a session thread panicked"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::ThreadQuality;
    use std::sync::Mutex;
    use std::thread::ThreadId;

    type Log = Arc<Mutex<Vec<(&'static str, ThreadId)>>>;

    struct FakePlacer {
        log: Log,
        asked: Arc<Mutex<Vec<ThreadPlacement>>>,
    }

    impl ThreadPlacer for FakePlacer {
        fn place(&self, placement: ThreadPlacement) -> bool {
            self.asked.lock().expect("asked").push(placement);
            self.log
                .lock()
                .expect("log")
                .push(("place", std::thread::current().id()));
            false
        }

        fn current_core(&self) -> Option<CoreChoice> {
            None
        }
    }

    const ECO: ThreadPlacement = ThreadPlacement {
        cores: CoreChoice::Efficient,
        quality: ThreadQuality::Eco,
        cpu_sets: false,
    };

    #[test]
    fn a_session_thread_asks_for_its_place_first() {
        let log = Log::default();
        let asked = Arc::default();
        let threads = PlacedThreads::new(
            Arc::new(FakePlacer {
                log: Arc::clone(&log),
                asked: Arc::clone(&asked),
            }),
            ECO,
        );
        let work_log = Arc::clone(&log);
        let thread = threads
            .create(move || {
                assert_eq!(std::thread::current().name(), Some("seeky-ort"));
                work_log
                    .lock()
                    .expect("log")
                    .push(("work", std::thread::current().id()));
            })
            .expect("thread");
        let id = thread.thread().id();
        <PlacedThreads as ThreadManager>::join(thread).expect("join");
        assert_ne!(id, std::thread::current().id());
        assert_eq!(*log.lock().expect("log"), [("place", id), ("work", id)]);
        assert_eq!(*asked.lock().expect("asked"), [ECO]);
    }

    #[test]
    fn the_default_placement_asks_for_nothing_and_succeeds() {
        let default = ThreadPlacement::default();
        assert_eq!(default.cores, CoreChoice::Any);
        assert_eq!(default.quality, ThreadQuality::System);
        assert!(!default.cpu_sets);
        // On its own thread, so that the thread of the test keeps its settings.
        std::thread::spawn(move || assert!(SystemPlacer.place(default)))
            .join()
            .expect("thread");
    }

    /// The priority and the selected CPU sets of the calling thread.
    #[cfg(windows)]
    #[allow(unsafe_code)] // Audited reads of the calling thread, only in tests (SPEC-0001-R6).
    fn settings_of_this_thread() -> (i32, Vec<u32>) {
        use windows::Win32::System::Threading::{
            GetCurrentThread, GetThreadPriority, GetThreadSelectedCpuSets,
        };

        let mut ids = vec![0_u32; 1024];
        let mut count = 0_u32;
        // SAFETY: the pseudo-handle of the calling thread is always valid; the
        // calls write only into `ids`, whose length they are given, and `count`.
        let (priority, read) = unsafe {
            let thread = GetCurrentThread();
            (
                GetThreadPriority(thread),
                GetThreadSelectedCpuSets(thread, Some(&mut ids), &raw mut count),
            )
        };
        assert!(read.as_bool());
        ids.truncate(usize::try_from(count).expect("count"));
        ids.sort_unstable();
        (priority, ids)
    }

    #[cfg(windows)]
    #[test]
    fn a_later_default_placement_releases_the_thread() {
        std::thread::spawn(|| {
            let topology = crate::cpu::cpu_topology();
            let mut expected = topology.ids(CoreChoice::Performance);
            expected.sort_unstable();
            assert!(!expected.is_empty());
            let selecting = ThreadPlacement {
                cores: CoreChoice::Performance,
                quality: ThreadQuality::Eco,
                cpu_sets: true,
            };
            assert!(SystemPlacer.place(selecting));
            assert_eq!(settings_of_this_thread(), (-1, expected.clone()));
            // The empty slice clears the selection.
            assert!(SystemPlacer.place(ThreadPlacement::default()));
            assert_eq!(settings_of_this_thread(), (0, Vec::new()));
            // Without `cpu_sets`, or without a choice of cores, none is set.
            assert!(SystemPlacer.place(selecting));
            assert!(SystemPlacer.place(ThreadPlacement {
                quality: ThreadQuality::High,
                cpu_sets: false,
                ..selecting
            }));
            assert_eq!(settings_of_this_thread(), (0, Vec::new()));
            assert!(SystemPlacer.place(selecting));
            assert!(SystemPlacer.place(ThreadPlacement {
                cores: CoreChoice::Any,
                ..selecting
            }));
            assert_eq!(settings_of_this_thread(), (-1, Vec::new()));
        })
        .join()
        .expect("thread");
    }

    #[cfg(all(windows, feature = "hw-tests"))]
    #[test]
    #[allow(clippy::print_stderr)] // A skipped or passed hardware check says so.
    fn an_eco_thread_runs_on_efficient_cores() {
        use std::time::{Duration, Instant};

        if !crate::cpu::cpu_topology().is_hybrid() {
            eprintln!("skipped: all cores of this processor are of one kind");
            return;
        }
        let (efficient, samples) = std::thread::spawn(|| {
            assert!(SystemPlacer.place(ECO));
            let start = Instant::now();
            let (mut efficient, mut samples, mut value) = (0_u32, 0_u32, 1_u64);
            while start.elapsed() < Duration::from_secs(1) {
                for step in 0..100_000_u64 {
                    value = std::hint::black_box(value.wrapping_mul(31).wrapping_add(step));
                }
                samples += 1;
                efficient += u32::from(SystemPlacer.current_core() == Some(CoreChoice::Efficient));
            }
            (efficient, samples)
        })
        .join()
        .expect("thread");
        eprintln!("{efficient} of {samples} samples on efficient cores");
        assert!(
            u64::from(efficient) * 100 >= u64::from(samples) * 80,
            "{efficient} of {samples}"
        );
    }
}
