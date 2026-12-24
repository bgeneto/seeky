//! Whether the CPU would index faster than the accelerator (SPEC-0012-R67).
//!
//! A graphics card that other programs fill does not fail, it becomes slow. So
//! the indexing session is timed on the batches it runs anyway, and from time to
//! time some of them run on the CPU instead. There is no timer: without a batch
//! nothing happens here.

use crate::Result;
use crate::embedder::{MICRO_BATCH_SIZE, MICRO_BATCH_TOKENS};
use crate::session::{NamedTensor, SessionRunner, TensorValues};
use seeky_core::{InferError, TensorSpec};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Smaller batches say little about the speed of large ones.
pub(crate) const MIN_BATCH_TOKENS: usize = 512;
const WARM_UP_RUNS: u32 = 3;
const WARM_UP_TIME: Duration = Duration::from_secs(10);
const WINDOW_RUNS: usize = 3;
const WINDOW_TIME: Duration = Duration::from_secs(10);
/// A window without a batch for this long may tell of a card that is free again.
const WINDOW_AGE: Duration = Duration::from_secs(300);
const CPU_PARTS: usize = 3;
/// The change lasts until the next start, so a small difference is not enough.
const CLEARLY_FASTER: f64 = 1.25;
const MAX_UNFINISHED: u32 = 3;
/// Run time on the accelerator after which its first win is confirmed: a program
/// that was busy during the comparison made the CPU look slow.
const CONFIRM_TIME: Duration = Duration::from_secs(300);

/// A monotonic clock that a test can set.
pub(crate) type Clock = Arc<dyn Fn() -> Duration + Send + Sync>;

pub(crate) fn system_clock() -> Clock {
    let start = std::time::Instant::now();
    Arc::new(move || start.elapsed())
}

/// What the process knows about one model, variant, and number of threads. It
/// outlives the sessions, which rests, pauses, and memory pressure rebuild.
#[derive(Debug, Default)]
pub(crate) struct Pace {
    window: Vec<f64>,
    window_time: Duration,
    last_run: Duration,
    cpu: Option<f64>,
    /// Comparisons with a result, and the run time since the last one.
    compared: u32,
    since_compared: Duration,
    unfinished: u32,
}

impl Pace {
    /// A comparison measured the speed of the CPU.
    fn measured(&mut self, cpu: f64) {
        self.cpu = Some(cpu);
        self.compared += 1;
        self.since_compared = Duration::ZERO;
        self.unfinished = 0;
    }

    /// Add one run of the accelerator. Its speed, when the CPU has to be compared
    /// with it now.
    fn ran(&mut self, speed: f64, took: Duration, now: Duration) -> Option<f64> {
        if self.unfinished >= MAX_UNFINISHED {
            return None;
        }
        if now.saturating_sub(self.last_run) >= WINDOW_AGE.saturating_add(took) {
            self.clear();
        }
        self.last_run = now;
        self.since_compared = self.since_compared.saturating_add(took);
        self.window.push(speed);
        self.window_time = self.window_time.saturating_add(took);
        if self.window.len() < WINDOW_RUNS || self.window_time < WINDOW_TIME {
            return None;
        }
        let accelerator = median(&self.window);
        self.clear();
        let unconfirmed = self.compared == 1 && self.since_compared >= CONFIRM_TIME;
        let compare = self
            .cpu
            .is_none_or(|cpu| unconfirmed || clearly_faster(cpu, accelerator));
        compare.then_some(accelerator)
    }

    fn clear(&mut self) {
        self.window.clear();
        self.window_time = Duration::ZERO;
    }
}

fn clearly_faster(cpu: f64, accelerator: f64) -> bool {
    cpu >= accelerator * CLEARLY_FASTER
}

fn median(speeds: &[f64]) -> f64 {
    let mut sorted = speeds.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted.get(sorted.len() / 2).copied().unwrap_or_default()
}

fn speed(tokens: usize, took: Duration) -> f64 {
    tokens as f64 / took.as_secs_f64().max(1e-6)
}

/// The paces of all models of the process.
pub(crate) struct Paces {
    clock: Clock,
    by_session: Mutex<HashMap<String, Arc<Mutex<Pace>>>>,
}

impl Paces {
    pub(crate) fn new(clock: Clock) -> Self {
        Self {
            clock,
            by_session: Mutex::default(),
        }
    }

    /// Forget all speeds, also those of live sessions: the user asked for a new
    /// try (SPEC-0012 §5.6).
    pub(crate) fn forget(&self) {
        if let Ok(by_session) = self.by_session.lock() {
            for pace in by_session.values() {
                if let Ok(mut pace) = pace.lock() {
                    *pace = Pace::default();
                }
            }
        }
    }

    /// The watch of a new session. `key` names what decides the speed of the CPU.
    pub(crate) fn watch(&self, key: String) -> Option<PaceWatch> {
        let pace = Arc::clone(self.by_session.lock().ok()?.entry(key).or_default());
        Some(PaceWatch {
            pace,
            clock: Arc::clone(&self.clock),
            warm_runs: 0,
            warm_time: Duration::ZERO,
            shrink_arena: false,
            comparison: None,
        })
    }
}

struct Comparison {
    accelerator: f64,
    /// A batch was sent to the CPU, also if its session could not be created.
    started: bool,
    cpu: Option<Box<dyn SessionRunner>>,
    warm: bool,
    parts: Vec<f64>,
}

impl Comparison {
    fn of(accelerator: f64) -> Self {
        Self {
            accelerator,
            started: false,
            cpu: None,
            warm: false,
            parts: Vec::with_capacity(CPU_PARTS),
        }
    }
}

/// What a batch on the CPU session showed.
pub(crate) enum Compared {
    /// The outputs of the batch; the accelerator stays, or it is not decided yet.
    Outputs(Vec<NamedTensor>),
    /// The outputs of the batch, and the CPU session that serves from now on.
    CpuTakesOver(Vec<NamedTensor>, Box<dyn SessionRunner>),
    /// The CPU session cannot serve; the batch has to run on the accelerator.
    Failed,
}

/// Times one indexing session.
pub(crate) struct PaceWatch {
    pace: Arc<Mutex<Pace>>,
    clock: Clock,
    warm_runs: u32,
    warm_time: Duration,
    shrink_arena: bool,
    comparison: Option<Comparison>,
}

impl PaceWatch {
    pub(crate) fn now(&self) -> Duration {
        (self.clock)()
    }

    pub(crate) fn comparing(&self) -> bool {
        self.comparison.is_some()
    }

    /// Memory is short: a CPU session of a comparison gives its scratch memory
    /// back after each run, as every other session does.
    pub(crate) fn set_shrink_arena(&mut self, shrink: bool) {
        self.shrink_arena = shrink;
        if let Some(session) = self.comparison.as_mut().and_then(|it| it.cpu.as_mut()) {
            session.set_shrink_arena(shrink);
        }
    }

    /// A batch of `tokens` ran on the accelerator since `started`.
    pub(crate) fn ran(&mut self, tokens: usize, started: Duration) {
        let now = self.now();
        let took = now.saturating_sub(started);
        if self.warm_runs < WARM_UP_RUNS && self.warm_time < WARM_UP_TIME {
            self.warm_runs += 1;
            self.warm_time = self.warm_time.saturating_add(took);
            return;
        }
        let Ok(mut pace) = self.pace.lock() else {
            return;
        };
        if let Some(accelerator) = pace.ran(speed(tokens, took), took, now) {
            self.comparison = Some(Comparison::of(accelerator));
        }
    }

    /// Run one batch on the CPU session, in parts of the size of the CPU.
    pub(crate) fn compare(
        &mut self,
        create: &dyn Fn() -> Result<Box<dyn SessionRunner>>,
        inputs: &[NamedTensor],
        outputs: &[TensorSpec],
    ) -> Compared {
        let result = self.run_parts(create, inputs, outputs);
        let Ok(rows) = result else {
            self.abandon();
            return Compared::Failed;
        };
        let Some(comparison) = self.comparison.as_ref() else {
            return Compared::Outputs(rows);
        };
        if comparison.parts.len() < CPU_PARTS {
            return Compared::Outputs(rows);
        }
        let cpu = median(&comparison.parts);
        let takes_over = clearly_faster(cpu, comparison.accelerator);
        tracing::info!(
            event = "provider.compared",
            accelerator_tokens_per_s = comparison.accelerator.round(),
            cpu_tokens_per_s = cpu.round(),
            cpu_takes_over = takes_over,
            "indexing was timed on the accelerator and on the CPU"
        );
        if let Ok(mut pace) = self.pace.lock() {
            pace.measured(cpu);
        }
        let session = self.comparison.take().and_then(|comparison| comparison.cpu);
        match session {
            Some(session) if takes_over => Compared::CpuTakesOver(rows, session),
            _ => Compared::Outputs(rows),
        }
    }

    fn run_parts(
        &mut self,
        create: &dyn Fn() -> Result<Box<dyn SessionRunner>>,
        inputs: &[NamedTensor],
        outputs: &[TensorSpec],
    ) -> Result<Vec<NamedTensor>> {
        let clock = Arc::clone(&self.clock);
        let comparison = self.comparison.as_mut().ok_or(InferError::Cancelled)?;
        comparison.started = true;
        let session = match comparison.cpu.as_mut() {
            Some(session) => session,
            None => {
                let mut session = create()?;
                session.set_shrink_arena(self.shrink_arena);
                comparison.cpu.insert(session)
            }
        };
        let mut run = |part: &[NamedTensor]| -> Result<Vec<NamedTensor>> {
            let started = clock();
            let rows = session.run(part, outputs)?;
            let took = clock().saturating_sub(started);
            let tokens = batch_tokens(part).unwrap_or(0);
            if !comparison.warm {
                comparison.warm = true;
            } else if tokens >= MIN_BATCH_TOKENS && comparison.parts.len() < CPU_PARTS {
                comparison.parts.push(speed(tokens, took));
            }
            Ok(rows)
        };
        let (rows, len) = batch_shape(inputs).unwrap_or((1, 1));
        // As the CPU would get them if it took over (ADR-0056).
        let part_rows = (MICRO_BATCH_TOKENS / len.max(1)).clamp(1, MICRO_BATCH_SIZE);
        if rows <= part_rows {
            return run(inputs);
        }
        let mut joined: Vec<NamedTensor> = Vec::new();
        for start in (0..rows).step_by(part_rows) {
            let part = take_rows(inputs, start, part_rows.min(rows - start));
            join_rows(&mut joined, run(&part)?)?;
        }
        Ok(joined)
    }

    /// End a comparison without a result.
    pub(crate) fn abandon(&mut self) {
        if let Some(comparison) = self.comparison.take()
            && comparison.started
            && let Ok(mut pace) = self.pace.lock()
        {
            pace.unfinished += 1;
        }
    }
}

impl Drop for PaceWatch {
    fn drop(&mut self) {
        self.abandon();
    }
}

/// Rows and length of a batch of token ids; `None` for any other input.
fn batch_shape(inputs: &[NamedTensor]) -> Option<(usize, usize)> {
    let [rows, len] = *inputs.first()?.shape.as_slice() else {
        return None;
    };
    inputs
        .iter()
        .all(|input| input.shape == [rows, len] && matches!(input.values, TensorValues::I64(_)))
        .then_some((rows, len))
}

/// The padded tokens of a batch of token ids.
pub(crate) fn batch_tokens(inputs: &[NamedTensor]) -> Option<usize> {
    batch_shape(inputs).map(|(rows, len)| rows * len)
}

fn take_rows(inputs: &[NamedTensor], start: usize, count: usize) -> Vec<NamedTensor> {
    inputs
        .iter()
        .map(|input| {
            let len = input.shape.get(1).copied().unwrap_or(1);
            let values = match &input.values {
                TensorValues::I64(values) => values
                    .get(start * len..(start + count) * len)
                    .unwrap_or_default()
                    .to_vec(),
                TensorValues::F32(_) | TensorValues::F16(_) => Vec::new(),
            };
            NamedTensor::i64(&input.name, vec![count, len], values)
        })
        .collect()
}

/// Append the rows of `part` to `joined`.
fn join_rows(joined: &mut Vec<NamedTensor>, part: Vec<NamedTensor>) -> Result<()> {
    if joined.is_empty() {
        *joined = part;
        return Ok(());
    }
    let mismatch = || InferError::ShapeMismatch {
        expected: "the same outputs for each part".to_string(),
        got: "different ones".to_string(),
    };
    if joined.len() != part.len() {
        return Err(mismatch());
    }
    for (whole, next) in joined.iter_mut().zip(part) {
        if whole.name != next.name || whole.shape.get(1..) != next.shape.get(1..) {
            return Err(mismatch());
        }
        match (&mut whole.values, next.values) {
            (TensorValues::F32(whole), TensorValues::F32(next))
            | (TensorValues::F16(whole), TensorValues::F16(next)) => whole.extend(next),
            (TensorValues::I64(whole), TensorValues::I64(next)) => whole.extend(next),
            _ => return Err(mismatch()),
        }
        if let (Some(rows), Some(more)) = (whole.shape.first_mut(), next.shape.first()) {
            *rows += more;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeRunner, Micros, TimedRunner};
    use proptest::prelude::*;
    use seeky_core::{ProviderKind, TensorDtype, TensorRole, Workload};
    use std::sync::atomic::AtomicU64;

    const SECOND: Duration = Duration::from_secs(1);

    /// Feed runs of one second at `speeds`; the speeds that asked for a comparison.
    fn feed(pace: &mut Pace, now: &mut Duration, speeds: &[f64]) -> Vec<f64> {
        speeds
            .iter()
            .filter_map(|speed| {
                *now += SECOND;
                pace.ran(*speed, SECOND, *now)
            })
            .collect()
    }

    // SPEC-0012-R67
    #[test]
    fn a_fast_accelerator_is_compared_twice() {
        let (mut pace, mut now) = (Pace::default(), Duration::ZERO);
        assert_eq!(feed(&mut pace, &mut now, &[100.0; 9]), [0.0; 0]);
        assert_eq!(feed(&mut pace, &mut now, &[100.0]), [100.0]);
        pace.measured(40.0);
        assert_eq!(feed(&mut pace, &mut now, &[100.0; 299]), [0.0; 0]);
        assert_eq!(feed(&mut pace, &mut now, &[100.0]), [100.0]);
        pace.measured(40.0);
        assert_eq!(feed(&mut pace, &mut now, &[100.0; 36_000]), [0.0; 0]);
    }

    // SPEC-0012-R67: an hour of fast batches does not hide a card that a game
    // has filled.
    #[test]
    fn a_card_that_becomes_slow_later_is_compared_again() {
        let (mut pace, mut now) = (Pace::default(), Duration::ZERO);
        pace.measured(40.0);
        pace.measured(40.0);
        assert_eq!(feed(&mut pace, &mut now, &[100.0; 3_600]), [0.0; 0]);
        assert_eq!(feed(&mut pace, &mut now, &[10.0; 20])[0], 10.0);
    }

    // SPEC-0012-R67: a notebook that sleeps in the middle of a batch.
    #[test]
    fn one_very_long_run_does_not_cause_a_change() {
        let mut pace = Pace {
            cpu: Some(40.0),
            ..Pace::default()
        };
        let hours = Duration::from_secs(8 * 3_600);
        let mut now = SECOND;
        assert_eq!(pace.ran(100.0, SECOND, now), None);
        now += hours;
        assert_eq!(pace.ran(0.01, hours, now), None, "one run is no window");
        now += SECOND;
        assert_eq!(pace.ran(100.0, SECOND, now), None);
        assert!(pace.window.is_empty(), "the window was judged");
    }

    // SPEC-0012-R67
    #[test]
    fn an_old_window_starts_again() {
        let (mut pace, mut now) = (Pace::default(), Duration::ZERO);
        feed(&mut pace, &mut now, &[1.0; 9]);
        now += WINDOW_AGE;
        assert_eq!(feed(&mut pace, &mut now, &[100.0]), [0.0; 0]);
        assert_eq!(feed(&mut pace, &mut now, &[100.0; 9]), [100.0]);
    }

    proptest! {
        // SPEC-0012-R67
        #[test]
        fn the_cpu_takes_over_only_when_it_is_clearly_faster(
            cpu in 1.0f64..1_000.0,
            accelerator in prop::collection::vec(1.0f64..1_000.0, 10..40),
        ) {
            let (mut pace, mut now) = (Pace { cpu: Some(cpu), ..Pace::default() }, Duration::ZERO);
            for speed in feed(&mut pace, &mut now, &accelerator) {
                prop_assert!(cpu >= speed * CLEARLY_FASTER);
                // The median: not one odd run decided.
                let slower = accelerator.iter().filter(|run| **run <= speed).count();
                prop_assert!(slower >= WINDOW_RUNS.div_ceil(2));
            }
        }
    }

    fn output() -> Vec<TensorSpec> {
        vec![TensorSpec {
            name: "sentence_embedding".to_string(),
            dtype: TensorDtype::F32,
            role: TensorRole::Embeddings,
        }]
    }

    fn batch(rows: usize, len: usize) -> Vec<NamedTensor> {
        let ids = (0..rows * len).map(|id| (id % 89) as i64).collect();
        vec![
            NamedTensor::i64("input_ids", vec![rows, len], ids),
            NamedTensor::i64("attention_mask", vec![rows, len], vec![1; rows * len]),
        ]
    }

    fn cpu(micros: &Micros, tokens_per_ms: u64) -> Result<Box<dyn SessionRunner>> {
        Ok(Box::new(TimedRunner {
            micros: micros.clone(),
            tokens_per_ms: Arc::new(AtomicU64::new(tokens_per_ms)),
            inner: FakeRunner::embedding(ProviderKind::Cpu, Workload::Indexing, 4),
        }))
    }

    /// A watch that compares an accelerator of `tokens_per_ms`.
    fn comparing(paces: &Paces, tokens_per_ms: f64) -> PaceWatch {
        let mut watch = paces.watch("model".to_string()).expect("watch");
        watch.comparison = Some(Comparison::of(tokens_per_ms * 1_000.0));
        watch
    }

    // SPEC-0012-R67
    #[test]
    fn a_split_batch_keeps_its_rows() {
        let micros = Micros::default();
        let paces = Paces::new(micros.clock());
        for (rows, len) in [(1, 9_000), (3, 5_000), (17, 512), (128, 256), (5, 100)] {
            let inputs = batch(rows, len);
            let whole = cpu(&micros, 40)
                .and_then(|mut session| session.run(&inputs, &output()))
                .expect("whole");
            match comparing(&paces, 100.0).compare(&|| cpu(&micros, 40), &inputs, &output()) {
                Compared::Outputs(parts) => assert_eq!(parts, whole, "{rows} x {len}"),
                _ => panic!("the accelerator is faster"),
            }
        }
    }

    // SPEC-0012-R67: 1.2 times is not worth a change until the next start.
    #[test]
    fn a_close_result_keeps_the_accelerator() {
        let micros = Micros::default();
        let paces = Paces::new(micros.clock());
        for (cpu_speed, takes_over) in [(48, false), (51, true)] {
            let result = comparing(&paces, 40.0).compare(
                &|| cpu(&micros, cpu_speed),
                &batch(128, 256),
                &output(),
            );
            assert_eq!(
                matches!(result, Compared::CpuTakesOver(..)),
                takes_over,
                "{cpu_speed} tokens per ms against 40"
            );
        }
    }

    // SPEC-0012-R67
    #[test]
    fn comparisons_without_a_result_are_limited() {
        let paces = Paces::new(Micros::default().clock());
        let no_memory = || Err(InferError::Cancelled);
        for _ in 0..MAX_UNFINISHED {
            let mut watch = comparing(&paces, 1.0);
            let failed = watch.compare(&no_memory, &batch(4, 256), &output());
            assert!(matches!(failed, Compared::Failed));
            assert!(!watch.comparing());
        }
        let watch = paces.watch("model".to_string()).expect("watch");
        let mut pace = watch.pace.lock().expect("pace");
        let mut now = Duration::ZERO;
        assert_eq!(feed(&mut pace, &mut now, &[1.0; 60]), [0.0; 0]);
    }

    // SPEC-0012-R67: weeks in the tray bring harmless ends of a comparison.
    #[test]
    fn a_result_forgets_the_comparisons_without_one() {
        let micros = Micros::default();
        let paces = Paces::new(micros.clock());
        let no_memory = || Err(InferError::Cancelled);
        for _ in 0..3 {
            for _ in 1..MAX_UNFINISHED {
                comparing(&paces, 1.0).compare(&no_memory, &batch(4, 256), &output());
            }
            let result =
                comparing(&paces, 100.0).compare(&|| cpu(&micros, 40), &batch(128, 256), &output());
            assert!(matches!(result, Compared::Outputs(_)));
        }
        let watch = paces.watch("model".to_string()).expect("watch");
        assert_eq!(watch.pace.lock().expect("pace").unfinished, 0);
    }

    // SPEC-0012-R67: short memory before and during a comparison.
    #[test]
    fn a_comparison_obeys_memory_pressure() {
        struct Shrinks(Arc<Mutex<Vec<bool>>>, Box<dyn SessionRunner>);
        impl SessionRunner for Shrinks {
            fn run(
                &mut self,
                inputs: &[NamedTensor],
                outputs: &[TensorSpec],
            ) -> Result<Vec<NamedTensor>> {
                self.1.run(inputs, outputs)
            }
            fn reconfigure(&mut self, limits: crate::session::SessionLimits) -> Result<()> {
                self.1.reconfigure(limits)
            }
            fn set_shrink_arena(&mut self, shrink: bool) {
                self.0.lock().expect("shrinks").push(shrink);
            }
        }
        let micros = Micros::default();
        let paces = Paces::new(micros.clock());
        let shrinks = Arc::new(Mutex::new(Vec::new()));
        let create = || -> Result<Box<dyn SessionRunner>> {
            Ok(Box::new(Shrinks(Arc::clone(&shrinks), cpu(&micros, 40)?)))
        };
        let mut watch = comparing(&paces, 100.0);
        watch.set_shrink_arena(true);
        watch.compare(&create, &batch(4, 256), &output());
        watch.set_shrink_arena(false);
        assert_eq!(*shrinks.lock().expect("shrinks"), [true, false]);
    }

    // SPEC-0012-R67, ADR-0056: larger batches are slower on the CPU.
    #[test]
    fn the_cpu_is_timed_on_batches_of_its_own_size() {
        struct Sizes(Arc<Mutex<Vec<usize>>>, Box<dyn SessionRunner>);
        impl SessionRunner for Sizes {
            fn run(
                &mut self,
                inputs: &[NamedTensor],
                outputs: &[TensorSpec],
            ) -> Result<Vec<NamedTensor>> {
                self.0.lock().expect("sizes").push(inputs[0].shape[0]);
                self.1.run(inputs, outputs)
            }
            fn reconfigure(&mut self, limits: crate::session::SessionLimits) -> Result<()> {
                self.1.reconfigure(limits)
            }
        }
        let micros = Micros::default();
        let paces = Paces::new(micros.clock());
        for (rows, len, parts) in [
            (100, 64, vec![32, 32, 32, 4]),
            (40, 512, vec![16, 16, 8]),
            (2, 9_000, vec![1, 1]),
        ] {
            let sizes = Arc::new(Mutex::new(Vec::new()));
            let create = || -> Result<Box<dyn SessionRunner>> {
                Ok(Box::new(Sizes(Arc::clone(&sizes), cpu(&micros, 40)?)))
            };
            comparing(&paces, 100.0).compare(&create, &batch(rows, len), &output());
            assert_eq!(*sizes.lock().expect("sizes"), parts, "{rows} x {len}");
        }
    }
}
