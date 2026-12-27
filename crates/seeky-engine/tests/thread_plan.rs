//! What a change of the speed mode does to a running engine (SPEC-0007-R77, SPEC-0012-R56):
//! searches keep their model, and the sessions and threads of the indexing move, also when full
//! speed ends by itself.
//!
//! Hardware-free: made-up sessions, a made-up graphics card, power source, and processor.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::model::{Gate, Model, Step};
use common::ocr::{CountingOcrEngine, ocr_lane};
use common::{NoopEvents, TestDir, TestResult, config, wait_until};
use seeky_core::{
    CoreChoice, CpuTopology, GovernorMode, LogicalCpu, ModeChangeReason, OcrEngine, PowerSource,
    Processor, ProviderKind, ProviderPolicy, RelPath, SearchHit, SearchRequest, ThreadPlacement,
    ThreadPlacer, Workload, thread_plan,
};
use seeky_engine::indexing::{
    ChangeKind, FileChangeEvent, HostCpu, OcrRunConfig, PowerStatus, ReconcileScope,
};
use seeky_engine::{Engine, StandIns};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

const CARD: ProviderKind = ProviderKind::WebGpu;
const CPU: ProviderKind = ProviderKind::Cpu;

struct Power(Mutex<PowerSource>);

impl PowerStatus for Power {
    fn current(&self) -> PowerSource {
        *self.0.lock().unwrap()
    }
}

/// The threads of the indexing; a walker has no name of its own.
const INDEXING_THREADS: [&str; 6] = [
    "seeky-index-fast",
    "seeky-index-semantic",
    "seeky-index-ingest",
    "seeky-reconcile",
    "walk",
    "seeky-extract",
];
const SEMANTIC: &str = "seeky-index-semantic";

/// Every place that a thread asked for, with the name of the thread.
#[derive(Default)]
struct Asks {
    places: Mutex<Vec<(String, ThreadPlacement)>>,
    /// The kind of core that every thread is told it runs on; none at first.
    core: Mutex<Option<CoreChoice>>,
}

impl ThreadPlacer for Asks {
    fn place(&self, placement: ThreadPlacement) -> bool {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("walk").to_string();
        self.places.lock().unwrap().push((name, placement));
        true
    }

    fn current_core(&self) -> Option<CoreChoice> {
        *self.core.lock().unwrap()
    }
}

impl Asks {
    fn last(&self, thread: &str) -> Option<ThreadPlacement> {
        let asks = self.places.lock().unwrap();
        let mut latest_first = asks.iter().rev();
        latest_first
            .find(|(name, _)| name == thread)
            .map(|(_, placement)| *placement)
    }

    fn wait_for(&self, threads: &[&str], placement: ThreadPlacement) {
        assert!(
            wait_until(|| threads
                .iter()
                .all(|thread| self.last(thread) == Some(placement))),
            "{placement:?} for {threads:?}: {:?}",
            self.places.lock().unwrap()
        );
    }

    fn threads(&self) -> Vec<String> {
        let asks = self.places.lock().unwrap();
        asks.iter().map(|(name, _)| name.clone()).collect()
    }
}

fn placement_of(mode: GovernorMode) -> ThreadPlacement {
    thread_plan(&hybrid(), mode, Processor::Cpu).placement
}

/// A file of many windows whose first one is being computed.
struct LongFile {
    gate: Arc<Gate>,
    indexing: JoinHandle<()>,
}

struct Machine {
    engine: Arc<Engine>,
    model: Model,
    folder: PathBuf,
    power: Arc<Power>,
    asks: Arc<Asks>,
    _dir: TestDir,
}

impl Machine {
    /// An engine whose model runs on the CPU, with one file indexed.
    fn open(name: &str) -> Result<Self, Box<dyn std::error::Error>> {
        Self::open_on(name, false)
    }

    /// [`Self::open`], also on a computer with a dedicated graphics card.
    fn open_on(name: &str, card: bool) -> Result<Self, Box<dyn std::error::Error>> {
        let dir = TestDir::new(name)?;
        let model = Model::new(&dir)?;
        let stand_ins = if card {
            model.stand_ins_with_a_card()
        } else {
            model.stand_ins()
        };
        let power = Arc::new(Power(Mutex::new(PowerSource::Ac)));
        let asks = Arc::new(Asks::default());
        let stand_ins = StandIns {
            cpu: Some(HostCpu {
                topology: hybrid(),
                placer: Arc::clone(&asks) as Arc<dyn ThreadPlacer>,
            }),
            power: Some(Arc::clone(&power) as Arc<dyn PowerStatus>),
            ..stand_ins
        };
        let engine =
            Engine::open_with_stand_ins_for_test(config(&dir), Arc::new(NoopEvents), stand_ins)?;
        let folder = dir.join("folder");
        std::fs::create_dir_all(&folder)?;
        let machine = Self {
            engine: Arc::new(engine),
            model,
            folder,
            power,
            asks,
            _dir: dir,
        };
        // Another language than the question: only the model can bring them together.
        machine.add("first.txt", "fatura ")?;
        machine.wait_for_vectors();
        Ok(machine)
    }

    /// [`Self::open`] on a computer with a dedicated card that the user chose in Settings.
    /// In the default mode the card serves the searches, and the CPU the indexing.
    fn open_with_a_card(name: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let machine = Self::open_on(name, true)?;
        machine
            .engine
            .set_provider_policy(ProviderPolicy::Explicit(CARD))?;
        machine.add("second.txt", "jardim ")?;
        machine.wait_for_vectors();
        assert_eq!(machine.model.loads(CARD, Workload::Query), 1);
        assert_eq!(machine.model.loads(CARD, Workload::Indexing), 0);
        Ok(machine)
    }

    fn close(self) -> TestResult {
        let engine = Arc::into_inner(self.engine).expect("every file is indexed");
        engine.shutdown()?;
        Ok(())
    }

    fn add(&self, name: &str, text: &str) -> TestResult {
        std::fs::write(self.folder.join(name), text)?;
        self.engine.index_path(&self.folder)?;
        Ok(())
    }

    /// Adds a file of many windows and returns with `provider` at work on its first one.
    fn start_a_long_file(
        &self,
        name: &str,
        provider: ProviderKind,
    ) -> Result<LongFile, Box<dyn std::error::Error>> {
        let gate = self.model.hold(Step::Run, provider, Workload::Indexing);
        // Each file has its own words, or the cache would answer for it.
        let words: String = (0..40_000)
            .map(|number| format!("viagem {number} {name} "))
            .collect();
        std::fs::write(self.folder.join(name), words)?;
        let (engine, folder) = (Arc::clone(&self.engine), self.folder.clone());
        let indexing = std::thread::spawn(move || {
            engine.index_path(&folder).unwrap();
        });
        gate.wait_until_reached();
        Ok(LongFile { gate, indexing })
    }

    /// Writes a file and hands the change to the ingest, as the watcher does.
    fn submit(&self, name: &str) -> TestResult {
        std::fs::write(self.folder.join(name), format!("jardim {name}"))?;
        self.engine.submit_index_change_for_test(FileChangeEvent {
            root_id: self.engine.list_roots()?[0].id.clone(),
            rel_path: RelPath(name.into()),
            kind: ChangeKind::Created,
            observed_at_ms: 0,
            file_key: None,
        });
        Ok(())
    }

    /// Puts off a reconcile with a pause, and resumes in `mode`: the thread of the reconcile
    /// and the walkers go to work, and both lanes on the new file.
    fn reconcile_in(&self, mode: GovernorMode, new_file: &str) -> TestResult {
        self.set_mode(GovernorMode::Paused)?;
        std::fs::write(self.folder.join(new_file), format!("clima {new_file}"))?;
        let _deferred = self.engine.index_control().reconcile(ReconcileScope::All);
        self.set_mode(mode)
    }

    fn set_mode(&self, mode: GovernorMode) -> TestResult {
        self.engine.index_control().set_mode(mode)?;
        Ok(())
    }

    fn wait_for_vectors(&self) {
        assert!(
            wait_until(|| {
                let status = self.engine.index_control().status();
                let text = status.coverage.iter().find(|coverage| coverage.active);
                text.is_some_and(|text| {
                    text.files_total > 0 && text.files_complete == text.files_total
                }) && status
                    .lanes
                    .iter()
                    .all(|lane| lane.pending + lane.in_flight == 0)
            }),
            "{:?}",
            self.engine.index_control().status()
        );
    }

    fn texts(&self, provider: ProviderKind) -> usize {
        self.model.texts(provider, Workload::Indexing)
    }

    /// Whether a search by meaning finds the first file.
    fn finds_the_first_file(&self) -> bool {
        self.first_file().is_some()
    }

    /// The first file, as a search by meaning finds it.
    fn first_file(&self) -> Option<SearchHit> {
        let response = self.engine.search(&SearchRequest {
            query: "invoice".into(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        });
        let response = response.ok().filter(|response| response.semantic_used)?;
        let mut hits = response.hits.into_iter();
        hits.find(|hit| hit.path.ends_with("first.txt"))
    }
}

// SPEC-0007-R77: in the default mode indexing gets a few efficient cores.
#[test]
fn default_mode_places_indexing_threads() -> TestResult {
    assert_indexing_is_planned(GovernorMode::Default, 4, CoreChoice::Efficient)
}

// SPEC-0007-R77, R3: at full speed indexing gets every physical core, the performance cores
// among them.
#[test]
fn full_speed_places_indexing_threads() -> TestResult {
    assert_indexing_is_planned(GovernorMode::FullSpeed, 10, CoreChoice::Performance)
}

/// The hint of a running engine on a computer with 2 performance cores of 2 threads each and
/// 8 efficient cores.
fn assert_indexing_is_planned(mode: GovernorMode, threads: usize, cores: CoreChoice) -> TestResult {
    let machine = Machine::open(&format!("plan-places-{mode:?}"))?;
    // A file that is being read keeps full speed in force: without work it ends by itself.
    let file = machine.start_a_long_file("long.txt", CPU)?;
    machine.set_mode(mode)?;
    let hint = machine.engine.index_control().hint();
    file.gate.open();
    file.indexing.join().unwrap();
    assert_eq!(hint.indexing_threads, threads);
    assert_eq!(hint.indexing_placement.cores, cores);
    assert_eq!(hint.indexing_placement, placement_of(mode));
    machine.close()
}

fn hybrid() -> CpuTopology {
    let cpu = |id, core, class| LogicalCpu {
        id,
        group: 0,
        number: id as u8,
        core,
        class,
    };
    let performance = (0..4).map(|id| cpu(id, id / 2, 1));
    let efficient = (4..12).map(|id| cpu(id, id - 2, 0));
    CpuTopology::new(performance.chain(efficient).collect())
}

// SPEC-0012-R56: when the providers stay the same, the model stays; only its indexing session
// is built again, with the limits of the mode.
#[test]
fn a_mode_change_keeps_the_search_session() -> TestResult {
    let machine = Machine::open("plan-keeps-model")?;
    let loads = |workload| machine.model.loads(CPU, workload);
    let [queries, indexing] = [Workload::Query, Workload::Indexing].map(loads);
    // A file that is being read keeps full speed in force: without work it ends by itself.
    let file = machine.start_a_long_file("long.txt", CPU)?;
    machine.set_mode(GovernorMode::FullSpeed)?;
    assert_eq!(machine.engine.index_control().mode_change_rebuilds(), 1);
    assert!(machine.finds_the_first_file());
    file.gate.open();
    file.indexing.join().unwrap();
    machine.wait_for_vectors();
    assert_eq!(loads(Workload::Query), queries, "the same search session");
    assert!(loads(Workload::Indexing) > indexing);
    machine.close()
}

// SPEC-0012-R56: full speed takes the card at the next window of a long file, and the old
// model serves searches until the new one is ready.
#[test]
fn a_search_is_served_while_the_model_changes() -> TestResult {
    let machine = Machine::open_with_a_card("plan-serves-searches")?;
    let file = machine.start_a_long_file("long.txt", CPU)?;
    let load = machine.model.hold(Step::Load, CARD, Workload::Query);
    machine.set_mode(GovernorMode::FullSpeed)?;
    file.gate.open();
    load.wait_until_reached();
    // The new model is half loaded. A search does not wait for it.
    let loads = machine.model.loads(CARD, Workload::Query);
    assert!(machine.finds_the_first_file());
    assert_eq!(machine.model.loads(CARD, Workload::Query), loads);
    load.open();
    file.indexing.join().unwrap();
    machine.wait_for_vectors();
    assert!(machine.texts(CARD) > 1, "the rest of the file");
    machine.close()
}

// SPEC-0007-R77: nobody asks for the end of full speed when the backlog is drained or the
// power is lost. The indexing leaves the card all the same.
#[test]
fn full_speed_that_ends_by_itself_moves_the_lane() -> TestResult {
    let machine = Machine::open_with_a_card("plan-ends-by-itself")?;
    let control = machine.engine.index_control();
    let economical = control.hint();
    for (number, end) in [
        ModeChangeReason::BacklogDrained,
        ModeChangeReason::PowerLost,
    ]
    .into_iter()
    .enumerate()
    {
        let file = machine.start_a_long_file(&format!("long-{number}.txt"), CPU)?;
        let on_the_card = machine.model.hold(Step::Run, CARD, Workload::Indexing);
        machine.set_mode(GovernorMode::FullSpeed)?;
        assert_ne!(control.hint(), economical);
        file.gate.open();
        on_the_card.wait_until_reached();
        let hooks = control.mode_change_rebuilds();
        let cpu_sessions = machine.model.loads(CPU, Workload::Indexing);
        if end == ModeChangeReason::PowerLost {
            *machine.power.0.lock().unwrap() = PowerSource::Battery;
            assert!(wait_until(|| control.mode().mode == GovernorMode::Default));
        }
        on_the_card.open();
        // The mode reads as changed a moment before the change is complete; the hook marks
        // its end.
        assert!(wait_until(|| control.mode_change_rebuilds() == hooks + 1));
        assert_eq!(control.mode().mode, GovernorMode::Default);
        assert_eq!(control.mode().reason, end);
        assert_eq!(control.hint(), economical);
        // On battery the semantic lane rests.
        *machine.power.0.lock().unwrap() = PowerSource::Ac;
        file.indexing.join().unwrap();
        machine.wait_for_vectors();

        let card = machine.texts(CARD);
        let cpu = machine.texts(CPU);
        machine.add(&format!("after-{number}.txt"), &format!("clima {number} "))?;
        machine.wait_for_vectors();
        assert_eq!(machine.texts(CARD), card, "{end:?}: the card is left");
        assert!(machine.texts(CPU) > cpu, "{end:?}");
        assert!(machine.model.loads(CPU, Workload::Indexing) > cpu_sessions);
    }
    machine.close()
}

// SPEC-0012-R56: a model that cannot load for the new mode leaves the old one at work, and
// is not asked again before the next change.
#[test]
fn a_failed_model_change_keeps_the_old_model() -> TestResult {
    let machine = Machine::open_with_a_card("plan-failed-change")?;
    let file = machine.start_a_long_file("long.txt", CPU)?;
    machine.model.refuse(Workload::Query);
    machine.set_mode(GovernorMode::FullSpeed)?;
    file.gate.open();
    file.indexing.join().unwrap();
    machine.wait_for_vectors();
    assert_eq!(machine.model.loads(CARD, Workload::Query), 2, "one try");
    assert_eq!(machine.texts(CARD), 0);
    assert!(machine.finds_the_first_file());
    machine.close()
}

// SPEC-0007-R77: every thread of the indexing runs where the mode in force puts it, from the
// next piece of work on.
#[test]
fn a_mode_change_moves_the_lane() -> TestResult {
    let machine = Machine::open("plan-moves-threads")?;
    let economical = placement_of(GovernorMode::Default);
    let fast = placement_of(GovernorMode::FullSpeed);
    machine.reconcile_in(GovernorMode::Default, "second.txt")?;
    machine.submit("third.txt")?;
    machine.asks.wait_for(&INDEXING_THREADS, economical);
    machine.wait_for_vectors();

    // A long file keeps full speed in force while the other threads work.
    let file = machine.start_a_long_file("long.txt", CPU)?;
    machine.reconcile_in(GovernorMode::FullSpeed, "fourth.txt")?;
    machine.submit("fifth.txt")?;
    let others: Vec<&str> = INDEXING_THREADS
        .into_iter()
        .filter(|thread| *thread != SEMANTIC)
        .collect();
    machine.asks.wait_for(&others, fast);
    file.gate.open();
    // The long file has more windows, and each one asks again.
    machine.asks.wait_for(&[SEMANTIC], fast);
    file.indexing.join().unwrap();
    machine.wait_for_vectors();
    let control = machine.engine.index_control();
    assert!(wait_until(|| control.mode().mode == GovernorMode::Default));

    machine.reconcile_in(GovernorMode::Default, "sixth.txt")?;
    machine.submit("seventh.txt")?;
    machine.asks.wait_for(&INDEXING_THREADS, economical);
    machine.wait_for_vectors();
    machine.close()
}

// SPEC-0007-R78: the lanes of a running engine find their work on performance cores. The
// efficient cores are then named to the threads, and to a session that existed already.
#[test]
fn work_on_performance_cores_names_the_efficient_ones() -> TestResult {
    let machine = Machine::open("plan-checks-cores")?;
    let control = machine.engine.index_control();
    let sessions = || machine.model.loads(CPU, Workload::Indexing);
    let before = sessions();
    *machine.asks.core.lock().unwrap() = Some(CoreChoice::Performance);
    // Each file is one sample of the fast lane at least.
    for number in 0..70 {
        let path = machine.folder.join(format!("{number}.txt"));
        std::fs::write(path, format!("clima {number}"))?;
    }
    machine.engine.index_path(&machine.folder)?;
    machine.wait_for_vectors();
    let named = control.hint().indexing_placement;
    assert!(named.cpu_sets);
    assert_eq!(control.efficient_core_share_percent(), Some(0));

    machine.add("after.txt", "jardim ")?;
    machine.wait_for_vectors();
    assert_eq!(machine.asks.last(SEMANTIC), Some(named));
    assert!(sessions() > before, "the indexing session was built again");
    assert_eq!(control.mode_change_rebuilds(), 0, "the mode did not change");
    machine.close()
}

// SPEC-0007-R77: a search, a preview, and the writer of the store are never placed.
#[test]
fn query_threads_are_never_placed() -> TestResult {
    let machine = Machine::open("plan-queries")?;
    for mode in [GovernorMode::Default, GovernorMode::FullSpeed] {
        machine.set_mode(mode)?;
        let hit = machine.first_file().expect("found by meaning");
        assert!(machine.engine.preview_info(&hit.doc_id)?.is_some());
    }
    // Neither the thread of this test, which searched, nor the writer of the store is there.
    let threads = machine.asks.threads();
    assert!(!threads.is_empty());
    for thread in threads {
        assert!(INDEXING_THREADS.contains(&thread.as_str()), "{thread}");
    }
    machine.close()
}

// SPEC-0007-R77: a search that comes during the load of the model into the empty slot waits
// for it, so the lane loads at normal speed, and takes its place again, also after a failure.
#[test]
fn the_load_that_a_search_can_wait_for_runs_at_normal_speed() -> TestResult {
    let machine = Machine::open("plan-first-load")?;
    let economical = placement_of(GovernorMode::Default);
    for (name, loads) in [("loads.txt", true), ("fails.txt", false)] {
        // Empties the slot and loads nothing.
        machine
            .engine
            .set_provider_policy(ProviderPolicy::Explicit(CPU))?;
        if !loads {
            machine.model.refuse(Workload::Query);
        }
        let gate = machine.model.hold(Step::Load, CPU, Workload::Query);
        machine.submit(name)?;
        gate.wait_until_reached();
        assert_eq!(
            machine.asks.last(SEMANTIC),
            Some(ThreadPlacement::default())
        );
        gate.open();
        machine.asks.wait_for(&[SEMANTIC], economical);
    }
    machine.close()
}

// SPEC-0012-R9, R56: the switch for the card reaches a file that is being read: its next window
// runs where the switch says.
#[test]
fn turning_the_switch_off_moves_a_long_file_off_the_card() -> TestResult {
    let machine = Machine::open_with_a_card("plan-switch-off")?;
    machine.engine.set_use_gpu_for_background_indexing(true)?;
    let file = machine.start_a_long_file("long.txt", CARD)?;
    let on_the_cpu = machine.model.hold(Step::Run, CPU, Workload::Indexing);
    machine.engine.set_use_gpu_for_background_indexing(false)?;
    file.gate.open();
    on_the_cpu.wait_until_reached();
    assert_eq!(
        machine.engine.index_control().mode().mode,
        GovernorMode::Default
    );
    let on_the_card = machine.texts(CARD);
    on_the_cpu.open();
    file.indexing.join().unwrap();
    machine.wait_for_vectors();
    assert_eq!(machine.texts(CARD), on_the_card, "the rest is on the CPU");
    machine.close()
}

fn an_ocr_engine() -> Arc<dyn OcrEngine> {
    Arc::new(CountingOcrEngine::new("made up"))
}

// SPEC-0012-R9, R56: what the card may do changes when the computer is unplugged or plugged
// in, so the OCR engine of the time before goes, also in the same mode.
#[test]
fn losing_the_power_moves_ocr_off_the_card() -> TestResult {
    let dir = TestDir::new("plan-ocr-power")?;
    let model = Model::new(&dir)?;
    let power = Arc::new(Power(Mutex::new(PowerSource::Ac)));
    let ocr = ocr_lane(OcrRunConfig::default());
    ocr.set_engine_factory(Arc::new(|| Some(an_ocr_engine())));
    let stand_ins = StandIns {
        ocr: Some(Arc::clone(&ocr)),
        power: Some(Arc::clone(&power) as Arc<dyn PowerStatus>),
        ..model.stand_ins()
    };
    let engine =
        Engine::open_with_stand_ins_for_test(config(&dir), Arc::new(NoopEvents), stand_ins)?;
    let folder = dir.join("folder");
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("first.txt"), "fatura ")?;
    engine.index_path(&folder)?;
    let change = FileChangeEvent {
        root_id: engine.list_roots()?[0].id.clone(),
        rel_path: RelPath("first.txt".into()),
        kind: ChangeKind::Modified,
        observed_at_ms: 0,
        file_key: None,
    };

    for source in [PowerSource::Battery, PowerSource::Ac] {
        ocr.install(an_ocr_engine());
        *power.0.lock().unwrap() = source;
        // A lane reads the power source when it wakes, at most once a second.
        assert!(
            wait_until(|| {
                engine.submit_index_change_for_test(change.clone());
                ocr.active_provider().is_none()
            }),
            "{source:?}: the engine stays loaded"
        );
        let control = engine.index_control();
        assert_eq!(control.mode().mode, GovernorMode::Default);
        assert_eq!(control.mode_change_rebuilds(), 0, "the mode did not change");
    }
    engine.shutdown()?;
    Ok(())
}

// SPEC-0012-R55: the switch for the card also reaches an OCR engine that is loading.
#[test]
fn the_switch_reaches_an_ocr_engine_that_is_loading() -> TestResult {
    assert_reaches_a_loading_ocr_engine("switch", |engine| {
        let before = engine.use_gpu_for_background_indexing();
        engine.set_use_gpu_for_background_indexing(!before)?;
        Ok(())
    })
}

// SPEC-0012-R55: so does the choice of the provider.
#[test]
fn the_provider_choice_reaches_an_ocr_engine_that_is_loading() -> TestResult {
    assert_reaches_a_loading_ocr_engine("provider", |engine| {
        engine.set_provider_policy(ProviderPolicy::Explicit(CPU))?;
        Ok(())
    })
}

fn assert_reaches_a_loading_ocr_engine(
    name: &str,
    change: impl FnOnce(&Engine) -> TestResult,
) -> TestResult {
    let dir = TestDir::new(&format!("plan-ocr-{name}"))?;
    let model = Model::new(&dir)?;
    let ocr = ocr_lane(OcrRunConfig::default());
    let load = Arc::new(Gate::default());
    let gate = Arc::clone(&load);
    ocr.set_engine_factory(Arc::new(move || {
        gate.reach();
        Some(an_ocr_engine())
    }));
    let stand_ins = StandIns {
        ocr: Some(Arc::clone(&ocr)),
        ..model.stand_ins()
    };
    let engine =
        Engine::open_with_stand_ins_for_test(config(&dir), Arc::new(NoopEvents), stand_ins)?;
    let engine = Arc::new(engine);
    // Only a load holds the slot: the install makes the lane ready, and after the release the
    // next page loads.
    ocr.install(an_ocr_engine());
    ocr.release_now();
    let folder = dir.join("folder");
    std::fs::create_dir_all(&folder)?;
    std::fs::write(
        folder.join("scan.html"),
        r#"<html><body><img src="scan.png" alt=""></body></html>"#,
    )?;
    let in_the_back = Arc::clone(&engine);
    let indexing = std::thread::spawn(move || {
        in_the_back.index_path(&folder).unwrap();
    });
    load.wait_until_reached();
    change(&engine)?;
    load.open();
    indexing.join().unwrap();
    assert!(
        wait_until(|| ocr.active_provider().is_none()),
        "the engine that was chosen before the change stays loaded"
    );
    Arc::into_inner(engine)
        .expect("every file is indexed")
        .shutdown()?;
    Ok(())
}

// SPEC-0012-R56: a paused indexing has its own policy for the CPU, a running one has none. Both
// give the same sessions, so a model that was loaded while paused stays after the resume.
#[test]
fn a_model_that_was_loaded_while_paused_stays_after_the_resume() -> TestResult {
    let machine = Machine::open("plan-resume-keeps")?;
    // Empties the slot and loads nothing.
    machine
        .engine
        .set_provider_policy(ProviderPolicy::Explicit(CPU))?;
    machine.set_mode(GovernorMode::Paused)?;
    let loads = || machine.model.loads(CPU, Workload::Query);
    let empty = loads();
    assert!(machine.finds_the_first_file());
    assert_eq!(loads(), empty + 1, "the search loads the model");
    machine.set_mode(GovernorMode::Default)?;
    machine.add("second.txt", "jardim ")?;
    machine.wait_for_vectors();
    assert_eq!(loads(), empty + 1, "no second model");
    machine.close()
}

// SPEC-0007-R77: the slot can empty while a new model loads beside the old one. A search then
// waits for the next load, so that one runs at normal speed.
#[test]
fn a_model_change_into_an_emptied_slot_runs_at_normal_speed() -> TestResult {
    let machine = Machine::open_with_a_card("plan-emptied-slot")?;
    let economical = placement_of(GovernorMode::Default);
    let beside = machine.model.hold(Step::Load, CARD, Workload::Query);
    machine.engine.set_use_gpu_for_background_indexing(true)?;
    machine.submit("third.txt")?;
    beside.wait_until_reached();
    assert_eq!(machine.asks.last(SEMANTIC), Some(economical));
    let into_the_slot = machine.model.hold(Step::Load, CPU, Workload::Query);
    machine
        .engine
        .set_provider_policy(ProviderPolicy::Explicit(CPU))?;
    beside.open();
    into_the_slot.wait_until_reached();
    let during_the_load = machine.asks.last(SEMANTIC);
    into_the_slot.open();
    assert_eq!(during_the_load, Some(ThreadPlacement::default()));
    machine.asks.wait_for(&[SEMANTIC], economical);
    machine.wait_for_vectors();
    machine.close()
}

// SPEC-0012-R56: a long file leaves a model that was dropped for the provider or the
// calibration at its next window.
#[test]
fn a_long_file_leaves_a_dropped_model() -> TestResult {
    let machine = Machine::open("plan-dropped-model")?;
    let loads = || machine.model.loads(CPU, Workload::Query);
    for (name, drops) in [("policy.txt", "policy"), ("calibration.txt", "calibration")] {
        let file = machine.start_a_long_file(name, CPU)?;
        let before = loads();
        if drops == "policy" {
            machine
                .engine
                .set_provider_policy(ProviderPolicy::Explicit(CPU))?;
        } else {
            machine.engine.discard_calibration()?;
        }
        file.gate.open();
        file.indexing.join().unwrap();
        machine.wait_for_vectors();
        assert_eq!(loads(), before + 1, "{drops}: the file takes a new model");
    }
    machine.close()
}
