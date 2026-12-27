//! A small text model for tests without hardware: a folder that the real loader accepts, and
//! sessions that place a text by the topics of its words.

use super::{TestDir, artifact, write_manifest_fixture};
use seeky_core::{InferError, ProviderKind, Workload};
use seeky_engine::{MakeRegistry, StandIns};
use seeky_infer::ModelRegistry;
use seeky_infer::made_up::MadeUpSession;
use serde_json::json;
use std::error::Error;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Two words for each topic. A search for one of them finds the other only by meaning.
pub const TOPICS: [[&str; 2]; 4] = [
    ["invoice", "fatura"],
    ["garden", "jardim"],
    ["journey", "viagem"],
    ["weather", "clima"],
];

pub const ACCELERATORS: [ProviderKind; 5] = [
    ProviderKind::OpenVino,
    ProviderKind::Qnn,
    ProviderKind::VitisAi,
    ProviderKind::CoreMl,
    ProviderKind::WebGpu,
];

/// What the accelerators do. The CPU always works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accelerators {
    /// They compute with fewer digits than the CPU, as some devices do.
    Work,
    DoNotLoad,
    GiveOtherVectors,
    /// They fail when they are asked for vectors.
    Fail,
}

/// What a session does when a test can stop it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Load,
    /// Computing vectors.
    Run,
}

/// Stops the thread that reaches it until the test lets it go.
#[derive(Default)]
pub struct Gate {
    /// Whether it was reached, and whether it is open.
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

impl Gate {
    /// Long enough for a busy computer; it only keeps a failed test from hanging.
    const LIMIT: Duration = Duration::from_secs(120);

    pub fn reach(&self) {
        let mut state = self.state.lock().unwrap();
        state.0 = true;
        self.changed.notify_all();
        let _open = self
            .changed
            .wait_timeout_while(state, Self::LIMIT, |state| !state.1)
            .unwrap();
    }

    pub fn wait_until_reached(&self) {
        let state = self.state.lock().unwrap();
        let (state, _) = self
            .changed
            .wait_timeout_while(state, Self::LIMIT, |state| !state.0)
            .unwrap();
        assert!(state.0, "nothing reached the gate");
    }

    pub fn open(&self) {
        self.state.lock().unwrap().1 = true;
        self.changed.notify_all();
    }
}

struct State {
    accelerators: Accelerators,
    /// The sessions that were made, or asked for.
    loads: Vec<(ProviderKind, Workload)>,
    /// No session of this kind of work loads.
    refused: Option<Workload>,
    held: Vec<(Step, ProviderKind, Workload, Arc<Gate>)>,
    /// Who computed the vectors of how many texts.
    texts: Vec<(ProviderKind, Workload, usize)>,
    /// Which accelerators did something wrong.
    faults: Vec<ProviderKind>,
}

pub struct Model {
    dir: PathBuf,
    state: Arc<Mutex<State>>,
}

impl Model {
    pub fn new(test_dir: &TestDir) -> Result<Self, Box<dyn Error>> {
        let dir = write_manifest_fixture(test_dir)?;
        let mut words =
            serde_json::Map::from_iter([("[UNK]".into(), json!(0)), ("[PAD]".into(), json!(1))]);
        for (topic, pair) in TOPICS.iter().enumerate() {
            for (index, word) in pair.iter().enumerate() {
                words.insert((*word).into(), json!(2 + topic + index * TOPICS.len()));
            }
        }
        let tokenizer = json!({
            "version": "1.0",
            "normalizer": {"type": "Lowercase"},
            "pre_tokenizer": {"type": "Whitespace"},
            "model": {"type": "WordLevel", "vocab": words, "unk_token": "[UNK]"}
        });
        std::fs::write(dir.join("tokenizer.json"), tokenizer.to_string())?;
        let parity = [
            ("query", "invoice garden garden"),
            ("passage", "viagem clima clima clima"),
        ];
        let parity = parity.map(|(kind, text)| {
            let ids: Vec<i64> = text
                .split(' ')
                .map(|word| words[word].as_i64().unwrap())
                .collect();
            json!({"id": kind, "kind": kind, "text": text, "expected": vector(&ids)}).to_string()
        });
        std::fs::write(dir.join("parity_text.jsonl"), parity.join("\n"))?;

        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("model.json"))?)?;
        let component = &mut manifest["components"][0];
        component["tokenizer"]["files"][0] = artifact(&dir, "tokenizer.json");
        component["parity"]["vectors_file"] = artifact(&dir, "parity_text.jsonl");
        // One variant for all, as in the models that Seeky ships.
        component["variants"][0]["providers"] =
            json!(["cpu", "openvino", "qnn", "vitisai", "coreml", "webgpu"]);
        std::fs::write(dir.join("model.json"), manifest.to_string())?;
        let state = State {
            accelerators: Accelerators::Work,
            loads: Vec::new(),
            refused: None,
            held: Vec::new(),
            texts: Vec::new(),
            faults: Vec::new(),
        };
        Ok(Self {
            dir,
            state: Arc::new(Mutex::new(state)),
        })
    }

    pub fn accelerators(&self, accelerators: Accelerators) {
        self.state.lock().unwrap().accelerators = accelerators;
    }

    /// For how many texts of this kind of work the provider computed a vector.
    pub fn texts(&self, provider: ProviderKind, workload: Workload) -> usize {
        let state = self.state.lock().unwrap();
        let texts = state.texts.iter();
        texts
            .filter(|(by, work, _)| (*by, *work) == (provider, workload))
            .map(|(_, _, count)| count)
            .sum()
    }

    /// How many sessions of this kind were made or asked for.
    pub fn loads(&self, provider: ProviderKind, workload: Workload) -> usize {
        let state = self.state.lock().unwrap();
        let loads = state.loads.iter();
        loads.filter(|load| **load == (provider, workload)).count()
    }

    /// From now on no session of this kind of work loads, on any provider.
    pub fn refuse(&self, workload: Workload) {
        self.state.lock().unwrap().refused = Some(workload);
    }

    /// Stops the next session of this kind at `step`, until the gate opens.
    pub fn hold(&self, step: Step, provider: ProviderKind, workload: Workload) -> Arc<Gate> {
        let gate = Arc::new(Gate::default());
        let held = (step, provider, workload, Arc::clone(&gate));
        self.state.lock().unwrap().held.push(held);
        gate
    }

    pub fn failed(&self, provider: ProviderKind) -> bool {
        self.state.lock().unwrap().faults.contains(&provider)
    }

    pub fn stand_ins(&self) -> StandIns {
        self.stand_ins_for(None)
    }

    /// The model on a computer with a dedicated graphics card.
    pub fn stand_ins_with_a_card(&self) -> StandIns {
        let plugin = self.dir.with_extension("plugin");
        std::fs::write(&plugin, b"made up").unwrap();
        self.stand_ins_for(Some(plugin))
    }

    fn stand_ins_for(&self, plugin: Option<PathBuf>) -> StandIns {
        let state = Arc::clone(&self.state);
        let cache = self.dir.with_extension("cache");
        let make: MakeRegistry = Box::new(move |events| {
            let state = Arc::clone(&state);
            let sessions = move |provider, workload| session(&state, provider, workload);
            let registry =
                ModelRegistry::with_made_up_sessions(cache.clone(), events, Arc::new(sessions));
            match &plugin {
                Some(plugin) => registry.with_made_up_card(plugin),
                None => registry,
            }
        });
        StandIns {
            models: Some((self.dir.clone(), make)),
            ..StandIns::default()
        }
    }
}

fn session(
    state: &Arc<Mutex<State>>,
    provider: ProviderKind,
    workload: Workload,
) -> Result<MadeUpSession, InferError> {
    let accelerated = provider != ProviderKind::Cpu;
    pause(state, Step::Load, provider, workload);
    let mut now = state.lock().unwrap();
    now.loads.push((provider, workload));
    if now.refused == Some(workload) {
        return Err(InferError::ProviderUnavailable { provider });
    }
    if accelerated && now.accelerators == Accelerators::DoNotLoad {
        now.faults.push(provider);
        return Err(InferError::ProviderUnavailable { provider });
    }
    drop(now);
    let state = Arc::clone(state);
    Ok(Box::new(move |texts| {
        pause(&state, Step::Run, provider, workload);
        let mut state = state.lock().unwrap();
        let mut vectors: Vec<Vec<f32>> = texts.iter().map(|ids| vector(ids)).collect();
        if accelerated {
            match state.accelerators {
                Accelerators::Work | Accelerators::DoNotLoad => {
                    let values = vectors.iter_mut().flatten();
                    values.for_each(|value| *value = (*value * 64.0).round() / 64.0);
                }
                Accelerators::GiveOtherVectors => {
                    state.faults.push(provider);
                    vectors.iter_mut().for_each(|vector| vector.rotate_right(1));
                }
                Accelerators::Fail => {
                    state.faults.push(provider);
                    return Err(InferError::Runtime { provider, code: 1 });
                }
            }
        }
        state.texts.push((provider, workload, texts.len()));
        Ok(vectors)
    }))
}

/// Waits at the gate that a test put on this step, if it did.
fn pause(state: &Mutex<State>, step: Step, provider: ProviderKind, workload: Workload) {
    let gate = {
        let held = &mut state.lock().unwrap().held;
        let at = held
            .iter()
            .position(|(on, by, work, _)| (*on, *by, *work) == (step, provider, workload));
        at.map(|at| held.remove(at).3)
    };
    if let Some(gate) = gate {
        gate.reach();
    }
}

/// How often each topic appears, with length 1. A text without a topic is near none of them.
fn vector(ids: &[i64]) -> Vec<f32> {
    let mut counts = [0.0_f32; TOPICS.len()];
    for id in ids.iter().filter_map(|id| usize::try_from(id - 2).ok()) {
        counts[id % TOPICS.len()] += 1.0;
    }
    if counts.iter().all(|count| *count == 0.0) {
        counts = [1.0; TOPICS.len()];
    }
    let length = counts.iter().map(|count| count * count).sum::<f32>().sqrt();
    counts.iter().map(|count| count / length).collect()
}
