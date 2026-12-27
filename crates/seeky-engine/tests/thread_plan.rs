//! What a change of the speed mode does to the text model of a running engine (SPEC-0007-R77,
//! SPEC-0012-R56): searches keep their model, and the sessions of the indexing move, also when
//! full speed ends by itself.
//!
//! Hardware-free: made-up sessions, a made-up graphics card, and a made-up power source.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::model::{Gate, Model, Step};
use common::{NoopEvents, TestDir, TestResult, config, wait_until};
use seeky_core::{
    CoreChoice, CpuTopology, GovernorMode, LogicalCpu, ModeChangeReason, PowerSource, Processor,
    ProviderKind, ProviderPolicy, SearchRequest, Workload, thread_plan,
};
use seeky_engine::indexing::{HostCpu, PowerStatus};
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
        let stand_ins = StandIns {
            cpu: Some(HostCpu::without_placing(CpuTopology::unknown(8))),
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
        let response = self.engine.search(&SearchRequest {
            query: "invoice".into(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        });
        response.is_ok_and(|response| {
            response.semantic_used
                && response
                    .hits
                    .iter()
                    .any(|hit| hit.path.ends_with("first.txt"))
        })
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
    let dir = TestDir::new(&format!("plan-places-{mode:?}"))?;
    let model = Model::new(&dir)?;
    let stand_ins = StandIns {
        cpu: Some(HostCpu::without_placing(hybrid())),
        power: Some(Arc::new(Power(Mutex::new(PowerSource::Ac)))),
        ..model.stand_ins()
    };
    let engine =
        Engine::open_with_stand_ins_for_test(config(&dir), Arc::new(NoopEvents), stand_ins)?;
    engine.index_control().set_mode(mode)?;
    let hint = engine.index_control().hint();
    assert_eq!(hint.indexing_threads, threads);
    assert_eq!(hint.indexing_placement.cores, cores);
    assert_eq!(
        hint.indexing_placement,
        thread_plan(&hybrid(), mode, Processor::Cpu).placement
    );
    engine.shutdown()?;
    Ok(())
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
    machine.set_mode(GovernorMode::FullSpeed)?;
    assert_eq!(machine.engine.index_control().mode_change_rebuilds(), 1);
    assert!(machine.finds_the_first_file());
    machine.add("second.txt", "jardim ")?;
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
        assert!(wait_until(|| control.mode().mode == GovernorMode::Default));
        assert_eq!(control.mode().reason, end);
        assert_eq!(control.hint(), economical);
        assert_eq!(control.mode_change_rebuilds(), hooks + 1);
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
